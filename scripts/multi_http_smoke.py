"""Real HTTP multi-identity regression; only a new disposable local database.

This is not production authentication. Tokens exist only in a private temporary
roster and in this process's memory, never in the report or command arguments.
"""
import http.client
import json
import os
from pathlib import Path
import secrets
import subprocess
import tempfile
import time
from urllib.parse import urlsplit
from concurrent.futures import ThreadPoolExecutor

URL = os.environ["DAO_MULTI_HTTP_DATABASE_URL"]
parsed = urlsplit(URL)
assert parsed.scheme in ("postgresql", "postgres")
assert parsed.hostname in ("localhost", "127.0.0.1")
assert parsed.path == "/dao_multi_http_test" and not parsed.query and not parsed.fragment
PORT = int(os.environ.get("DAO_MULTI_HTTP_PORT", "8083"))
BINARY = os.environ.get("DAO_MULTI_HTTP_BINARY", "target/debug/dao-web")
CHAR = "/api/v1/character"
FARM = "/api/v1/farm"
MARKET = "/api/v1/market?item_code=rice"
ORDER = "/api/v1/market/command"
PRIVATE = [
    CHAR, FARM, "/api/v1/estate", "/api/v1/storage", "/api/v1/storage/ledger",
    MARKET, "/api/v1/market/overview", "/api/v1/market/refresh?item_code=rice",
    "/api/v1/market/trades", "/api/v1/market/shipments",
    "/api/v1/cultivation", "/api/v1/ward", "/api/v1/titles",
    "/api/v1/sect", "/api/v1/land", "/api/v1/carrier",
]


def call(path, token=None, body=None, expected=200, method=None, extra=None):
    conn = http.client.HTTPConnection("127.0.0.1", PORT, timeout=15)
    try:
        headers = dict(extra or {})
        if token is not None:
            headers["Authorization"] = "Bearer " + token
        if body is not None:
            headers["Content-Type"] = "application/json"
        raw = json.dumps(body).encode() if body is not None else None
        conn.request(method or ("POST" if body is not None else "GET"), path, raw, headers)
        res = conn.getresponse()
        data = res.read()
        assert res.status == expected, (path, res.status, expected)
        if expected == 200 and path.startswith("/api/"):
            return json.loads(data)
    finally:
        conn.close()


def write_roster(path, pairs):
    fd = os.open(path, os.O_CREAT | os.O_WRONLY | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w", encoding="ascii") as f:
        for actor, token in pairs:
            f.write(actor + " " + token + "\n")


def start(path, log):
    env = os.environ.copy()
    env.pop("DAO_DEV_TOKEN", None)
    env.update(DAO_DEV_ROSTER_FILE=str(path), DAO_DATABASE_URL=URL,
               DAO_PORT=str(PORT), DAO_NPC_ENABLED="0", DAO_DISASTER_ENABLED="0")
    process = subprocess.Popen([BINARY], env=env, stdout=log, stderr=subprocess.STDOUT)
    try:
        for _ in range(100):
            assert process.poll() is None, "local roster server exited"
            try:
                call("/readyz")
                return process
            except (OSError, AssertionError, http.client.HTTPException):
                time.sleep(0.1)
        raise AssertionError("local roster server not ready")
    except BaseException:
        stop(process)
        raise


def stop(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


def buy(key, price=1):
    return {"request_id": key, "action": {"kind": "buy", "item_code": "rice",
                                         "quantity": 1, "limit_minor": price}}


def cancel(key, order):
    return {"request_id": key, "action": {"kind": "cancel", "order_id": order}}


def exercise(a, b, c):
    invalid = secrets.token_hex(32)
    for endpoint in PRIVATE:
        call(endpoint, expected=401)
        call(endpoint, invalid, expected=401)
    call(CHAR, c, expected=404)
    with ThreadPoolExecutor(max_workers=2) as pool:
        ca, cb = list(pool.map(lambda token: call(CHAR, token, method="POST"), [a, b]))
    assert ca["character_id"] != cb["character_id"]
    assert ca["balance_minor"] == cb["balance_minor"] == 10000
    assert ca == call(CHAR, a, method="POST")
    assert cb == call(CHAR, b, method="POST")
    assert ca == call(CHAR, a, extra={"X-Subject": "local-playtest:bob",
                                     "X-Character-Id": str(cb["character_id"])})
    for endpoint in PRIVATE:
        call(endpoint, a)
        call(endpoint, b)
    fa, fb = call(FARM, a), call(FARM, b)
    pa, pb = fa["plots"][0]["plot_id"], fb["plots"][0]["plot_id"]
    assert pa != pb
    plant = {"request_id": "multi-shared-plant-0001", "plot_id": pa,
             "action": {"kind": "plant", "crop": "rice"}}
    call(FARM + "/command", b, plant, expected=404)
    call(FARM + "/command", a, {**plant, "subject": "local-playtest:bob"}, expected=422)
    ra = call(FARM + "/command", a, plant)
    assert call(FARM + "/command", a, plant) == ra
    assert call(FARM, b)["labor_used"] == 0
    rb = call(FARM + "/command", b, {**plant, "plot_id": pb})
    assert ra["planting_id"] != rb["planting_id"]
    assert call(FARM, a)["labor_used"] == call(FARM, b)["labor_used"] == 1

    cmd = buy("multi-shared-bid-00001")
    ra, rb = call(ORDER, a, cmd), call(ORDER, b, cmd)
    assert ra["order_id"] != rb["order_id"]
    assert call(ORDER, a, cmd) == ra and call(ORDER, b, cmd) == rb
    for token, own, other in [(a, ra, rb), (b, rb, ra)]:
        book = call(MARKET, token)
        assert [x["order_id"] for x in book["own_open"]] == [own["order_id"]]
        assert any(x["order_id"] == other["order_id"] and not x["mine"] for x in book["bids"])
        assert (book["available_minor"], book["reserved_minor"]) == (9999, 1)
        call(ORDER, token, cancel("multi-other-cancel-0001", other["order_id"]), expected=404)
    call(ORDER, a, cancel("multi-own-cancel-00001", ra["order_id"]))
    assert call(MARKET, b)["reserved_minor"] == 1
    call(ORDER, b, cancel("multi-own-cancel-00001", rb["order_id"]))
    assert call(MARKET, a)["reserved_minor"] == call(MARKET, b)["reserved_minor"] == 0

    lot = next(x["batch_id"] for x in call("/api/v1/storage", b)["batches"]
               if x["item_code"] == "rice")
    sale = {"request_id": "multi-real-sell-00001", "action": {
        "kind": "sell", "batch_id": lot, "quantity": 1, "limit_minor": 100}}
    call(ORDER, a, sale, expected=409)
    bid = call(ORDER, a, buy("multi-real-buy-000001", 150))
    assert bid["filled_units"] == 0
    receipt = call(ORDER, b, sale)
    assert receipt["filled_units"] == 1
    assert call(ORDER, b, sale) == receipt
    ta, tb = call("/api/v1/market/trades", a), call("/api/v1/market/trades", b)
    assert len(ta) == len(tb) == 1 and ta[0]["trade_id"] == tb[0]["trade_id"]
    assert call(MARKET, a)["own_open"] == call(MARKET, b)["own_open"] == []
    return call(CHAR, a), call(CHAR, b)


def main():
    a, b, c = [secrets.token_hex(32) for _ in range(3)]
    with tempfile.TemporaryDirectory(prefix="dao-local-roster-") as directory:
        root = Path(directory)
        roster = root / "roster.txt"
        with (root / "server.log").open("w+", encoding="utf-8") as log:
            write_roster(roster, [("alice", a), ("bob", b), ("charlie", c)])
            server = start(roster, log)
            try:
                ca, cb = exercise(a, b, c)
            finally:
                stop(server)
            rotated = secrets.token_hex(32)
            write_roster(roster, [("alice", rotated), ("bob", b)])
            server = start(roster, log)
            try:
                call(CHAR, a, expected=401)
                call(CHAR, c, expected=401)
                assert ca == call(CHAR, rotated) == call(CHAR, rotated, method="POST")
                assert cb == call(CHAR, b)
                print("MULTI_HTTP_COMPLETE private_reads=16 actors=2 matched_trade=1 "
                      "ownership=ok replay=ok restart=ok rotation=ok")
            finally:
                stop(server)


if __name__ == "__main__":
    main()
