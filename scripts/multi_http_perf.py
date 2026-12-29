"""Release-mode multi-identity HTTP benchmark, isolated localhost PostgreSQL.

Fresh world, 986 human accounts and 14 real NPCs. Seed a resting rice book
through HTTP. Measure mixed reads and nonmatching create/cancel pairs; do
not mistake this for the mature seven-day storage fixture or a real-user test.
"""
import csv
import http.client
import json
import math
import os
from pathlib import Path
import secrets
import statistics
import subprocess
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from urllib.parse import unquote, urlsplit

N = 986
URL = os.environ["DAO_MULTI_PERF_DATABASE_URL"]
DB = urlsplit(URL)
assert DB.scheme in ("postgresql", "postgres")
assert DB.hostname in ("127.0.0.1", "localhost")
assert DB.path == "/dao_multi_perf_test" and not DB.query and not DB.fragment
PORT = int(os.environ.get("DAO_MULTI_PERF_PORT", "8084"))
BINARY = os.environ.get("DAO_MULTI_PERF_BINARY", "target/release/dao-web")
OUT = Path(os.environ.get("DAO_MULTI_PERF_REPORT", "target/multi-http"))
OUT.mkdir(parents=True, exist_ok=True)
CHAR = "/api/v1/character"
BOOK = "/api/v1/market?item_code=rice"
ORDER = "/api/v1/market/command"
READS = [
    ("market_refresh", "/api/v1/market/refresh?item_code=rice"),
    ("farm", "/api/v1/farm"),
    ("storage", "/api/v1/storage"),
    ("character", CHAR),
    ("world_tiles", "/api/v1/world/tiles?x=0&y=25&width=20&height=20"),
    ("leaderboard", "/api/v1/leaderboard"),
]
PLAN = (0, 0, 1, 0, 2, 3, 0, 1, 4, 5)
SECONDS = 10
LEVELS = (32, 64, 128)


def sql(query):
    env = {k: v for k, v in os.environ.items() if not k.startswith("PG")}
    env.update(PGHOST=DB.hostname, PGPORT=str(DB.port or 5432),
               PGDATABASE=DB.path[1:], PGUSER=unquote(DB.username or ""),
               PGPASSWORD=unquote(DB.password or ""), PGCONNECT_TIMEOUT="5",
               PGSSLMODE="disable")
    result = subprocess.run(["psql", "-XAtq", "-v", "ON_ERROR_STOP=1"],
                            input=query, text=True, env=env, capture_output=True,
                            timeout=60, check=True)
    return result.stdout.strip()


def connection():
    return http.client.HTTPConnection("127.0.0.1", PORT, timeout=30)


def request(conn, method, path, token=None, body=None):
    headers = {"Accept": "application/json"}
    if token is not None:
        headers["Authorization"] = "Bearer " + token
    raw = None
    if body is not None:
        headers["Content-Type"] = "application/json"
        raw = json.dumps(body).encode()
    conn.request(method, path, body=raw, headers=headers)
    r = conn.getresponse()
    content = r.read()
    # Do not log request headers, tokens or response bodies on errors.
    assert r.status == 200, (method, path, r.status)
    return (json.loads(content) if path.startswith("/api/") else None), len(content)


def stop(server):
    if server.poll() is None:
        server.terminate()
        try:
            server.wait(timeout=10)
        except subprocess.TimeoutExpired:
            server.kill()
            server.wait()


def start(roster, log):
    env = os.environ.copy()
    env.pop("DAO_DEV_TOKEN", None)
    env.update(DAO_DEV_ROSTER_FILE=str(roster), DAO_DATABASE_URL=URL,
               DAO_PORT=str(PORT), DAO_NPC_ENABLED="1", DAO_DISASTER_ENABLED="1")
    server = subprocess.Popen([BINARY], env=env, stdout=log, stderr=subprocess.STDOUT)
    try:
        for _ in range(300):
            assert server.poll() is None, "release server exited"
            conn = connection()
            try:
                request(conn, "GET", "/readyz")
                return server
            except (OSError, AssertionError, http.client.HTTPException):
                time.sleep(0.1)
            finally:
                conn.close()
        raise AssertionError("release server not ready")
    except BaseException:
        stop(server)
        raise


def buy(key):
    return {"request_id": key, "action": {"kind": "buy", "item_code": "rice",
            "quantity": 1, "limit_minor": 1}}


def cancel(key, order_id):
    return {"request_id": key, "action": {"kind": "cancel", "order_id": order_id}}


def post(conn, token, body):
    receipt, size = request(conn, "POST", ORDER, token, body)
    assert receipt["request_id"] == body["request_id"]
    assert receipt["filled_units"] == receipt["trades"] == 0
    return receipt, size


def setup_actor(entry):
    i, token = entry
    conn = connection()
    try:
        character, _ = request(conn, "POST", CHAR, token)
        assert character["plots"] == 4 and character["balance_minor"] == 10000
        assert character["fresh_seed_units"] == 17
        stock, _ = request(conn, "GET", "/api/v1/storage", token)
        lot = next(x["batch_id"] for x in stock["batches"] if x["item_code"] == "rice")
        bid, _ = post(conn, token, buy(f"mh-seed-buy-{i:04d}"))
        ask, _ = post(conn, token, {"request_id": f"mh-seed-sell-{i:04d}",
                    "action": {"kind": "sell", "batch_id": lot,
                               "quantity": 1, "limit_minor": 100000}})
        assert bid["action"] == "buy" and ask["action"] == "sell"
        return (character["character_id"], bid["order_id"], ask["order_id"])
    finally:
        conn.close()


def check_book(book, actor):
    _, bid, ask = actor
    assert {x["order_id"] for x in book["own_open"]} == {bid, ask}
    assert (book["available_minor"], book["reserved_minor"]) == (9999, 1)


def record(writer, phase, clients, samples, wall):
    assert samples, (phase, clients)
    times = sorted(x[0] for x in samples)
    pct = lambda p: times[math.ceil(len(times)*p/100)-1]
    row = [N, clients, phase, len(times), 0, f"{1000*wall:.3f}",
           f"{len(times)/wall:.2f}", f"{statistics.mean(times):.2f}",
           pct(50), pct(95), pct(99), times[0], times[-1], sum(x[1] for x in samples)]
    writer.writerow(row)
    print("MULTI_HTTP_PERF " + ",".join(map(str, row)), flush=True)


def phase(clients, tokens, actors, writer):
    writers = clients // 4
    timing = [0.0, 0.0]

    def release():
        timing[0] = time.perf_counter() + 0.05
        timing[1] = timing[0] + SECONDS

    barrier = threading.Barrier(clients + 1, action=release, timeout=60)

    def worker(w):
        indices = list(range(w, N, clients))
        conn = connection()
        samples = {name: [] for name, _ in READS}
        for name in ("market_create", "market_cancel", "market_pair"):
            samples[name] = []
        seen = set()
        cycles = 0
        try:
            request(conn, "GET", "/healthz")
            barrier.wait()
            while time.perf_counter() < timing[0]:
                time.sleep(0.001)
            while time.perf_counter() < timing[1] or cycles == 0:
                i = indices[cycles % len(indices)]
                token = tokens[i]
                seen.add(i)
                t = time.perf_counter_ns()
                if w < writers:
                    r, n = post(conn, token, buy(f"mh-load-buy-{clients}-{w}-{cycles:08d}"))
                    mid = time.perf_counter_ns()
                    end, m = post(conn, token, cancel(
                        f"mh-load-cancel-{clients}-{w}-{cycles:08d}", r["order_id"]))
                    finish = time.perf_counter_ns()
                    assert r["action"] == "buy" and end["action"] == "cancel"
                    assert end["order_id"] == r["order_id"]
                    samples["market_create"].append(((mid-t)//1000, n))
                    samples["market_cancel"].append(((finish-mid)//1000, m))
                    samples["market_pair"].append(((finish-t)//1000, n+m))
                else:
                    name, path = READS[PLAN[(w+cycles) % len(PLAN)]]
                    data, n = request(conn, "GET", path, token)
                    if name == "character":
                        assert data["character_id"] == actors[i][0]
                        assert data["balance_minor"] == 9999
                    elif name == "market_refresh":
                        check_book(data["book"], actors[i])
                    elif name == "farm":
                        assert len(data["plots"]) == 4
                    samples[name].append(((time.perf_counter_ns()-t)//1000, n))
                cycles += 1
            return samples, seen
        except BaseException:
            barrier.abort()
            raise
        finally:
            conn.close()

    with ThreadPoolExecutor(max_workers=clients) as pool:
        jobs = [pool.submit(worker, w) for w in range(clients)]
        # The action sets a common deadline after every connection is warm.
        barrier.wait()
        result = [j.result() for j in jobs]
        wall = time.perf_counter() - timing[0]

    merged = {name: [] for name in result[0][0]}
    seen = set()
    for samples, touched in result:
        seen.update(touched)
        for name, values in samples.items():
            merged[name].extend(values)
    pairs = len(merged["market_pair"])
    reads = sum(len(merged[name]) for name, _ in READS)
    assert len(merged["market_create"]) == len(merged["market_cancel"]) == pairs
    assert reads >= clients-writers and pairs >= writers
    for name, samples in merged.items():
        record(writer, name, clients, samples, wall)
    print(f"MULTI_HTTP_MIX clients={clients} distinct_accounts={len(seen)} "
          f"reads={reads} pairs={pairs} requests={reads+2*pairs} "
          f"wall_ms={1000*wall:.3f} errors=0", flush=True)
    return dict(clients=clients, distinct_accounts=len(seen), reads=reads,
                pairs=pairs, wall_ms=1000*wall, errors=0)


def cleanup_actor(entry):
    i, token, actor = entry
    conn = connection()
    try:
        book, _ = request(conn, "GET", BOOK, token)
        check_book(book, actor)
        for kind, order in zip(("bid", "ask"), actor[1:]):
            r, _ = post(conn, token, cancel(f"mh-clean-{kind}-{i:04d}", order))
            assert r["order_id"] == order and r["action"] == "cancel"
        book, _ = request(conn, "GET", BOOK, token)
        assert book["own_open"] == []
        assert (book["available_minor"], book["reserved_minor"]) == (10000, 0)
        stock, _ = request(conn, "GET", "/api/v1/storage", token)
        rice = next(x for x in stock["stock"] if x["item_code"] == "rice")
        assert (rice["usable_units"], rice["reserved_units"]) == (8, 0)
        character, _ = request(conn, "GET", CHAR, token)
        assert character["character_id"] == actor[0]
        trades, _ = request(conn, "GET", "/api/v1/market/trades", token)
        assert not trades
    finally:
        conn.close()


def main():
    # Never populate an existing DAO schema, even under the test DB name.
    assert sql("SELECT current_database()='dao_multi_perf_test' "
               "AND to_regnamespace('dao') IS NULL "
               "AND to_regclass('public._sqlx_migrations') IS NULL;") == "t"
    tokens = [secrets.token_hex(32) for _ in range(N)]
    with tempfile.TemporaryDirectory(prefix="dao-http-perf-") as directory:
        roster = Path(directory) / "roster.txt"
        fd = os.open(roster, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
        with os.fdopen(fd, "w", encoding="ascii") as f:
            for i, token in enumerate(tokens):
                f.write(f"actor-{i:04d} {token}\n")
        with (OUT / "server.log").open("w", encoding="utf-8") as log:
            server = start(roster, log)
            try:
                t = time.perf_counter()
                with ThreadPoolExecutor(max_workers=16) as pool:
                    actors = list(pool.map(setup_actor, enumerate(tokens)))
                assert len({x[0] for x in actors}) == N
                assert len({o for x in actors for o in x[1:]}) == 2*N
                conn = connection()
                try:
                    npcs, _ = request(conn, "GET", "/api/v1/npcs")
                    assert len(npcs) == 14
                finally:
                    conn.close()
                print(f"MULTI_HTTP_DATASET humans={N} npcs=14 human_resting_orders={2*N} "
                      f"setup_ms={1000*(time.perf_counter()-t):.3f} pool=8", flush=True)
                with (OUT / "mixed.csv").open("w", newline="", encoding="utf-8") as f:
                    writer = csv.writer(f)
                    writer.writerow(["actors", "clients", "phase", "samples", "errors",
                        "wall_ms", "ops_per_second", "mean_us", "p50_us", "p95_us",
                        "p99_us", "min_us", "max_us", "response_bytes"])
                    results = [phase(c, tokens, actors, writer) for c in LEVELS]
                with ThreadPoolExecutor(max_workers=16) as pool:
                    list(pool.map(cleanup_actor, [(i, t, a) for i, (t, a) in
                                                   enumerate(zip(tokens, actors))]))
            finally:
                stop(server)
    # No concurrent server writes during the final independent SQL audit.
    audit = json.loads(sql(Path(__file__).with_name("multi_http_perf_audit.sql").read_text()))
    pairs = sum(r["pairs"] for r in results)
    expected = dict(humans=N, npcs=14, grants=1000, money=10_000_000,
                    starter_reserve=0, human_orders=2*N+pairs,
                    human_commands=4*N+2*pairs, human_open=0, human_trades=0,
                    human_bad_wallet=0, bad_plots=0, bad_cash=0, bad_goods=0,
                    bad_escrow=0, bad_held_goods=0, bad_npc_turns=0)
    assert audit == expected, (audit, expected)
    (OUT / "summary.json").write_text(json.dumps({"phases": results, "audit": audit},
                                                indent=2)+"\n", encoding="utf-8")
    print(f"MULTI_HTTP_LOAD_COMPLETE humans={N} npcs=14 pairs={pairs} "
          "ownership=ok cash=ok inventory=ok orders=ok errors=0", flush=True)


if __name__ == "__main__":
    main()
