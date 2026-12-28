"""Closed-loop localhost HTTP benchmark, isolated development identity.
This is NOT a multi-account authentication/load test. No production URL.
All requests go through the running release Axum server, real PostgreSQL.
"""
import csv
import http.client
import json
import math
import os
import statistics
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

PORT = int(os.environ.get("DAO_PORT", "8080"))
TOKEN = os.environ["DAO_DEV_TOKEN"]
OUT = Path(os.environ.get("DAO_HTTP_PERF_REPORT", "target/perf-http.csv"))
OUT.parent.mkdir(parents=True, exist_ok=True)
LEVELS = (1, 8, 32)
SAMPLES = 256
GETS = {
    "health": "/healthz",
    "character": "/api/v1/character",
    "farm": "/api/v1/farm",
    "storage": "/api/v1/storage",
    "ledger": "/api/v1/storage/ledger",
    "market_book": "/api/v1/market?item_code=rice",
    "market_overview": "/api/v1/market/overview",
    "market_refresh": "/api/v1/market/refresh?item_code=rice",
    "market_trades": "/api/v1/market/trades",
    "shipments": "/api/v1/market/shipments",
    "world_tiles": "/api/v1/world/tiles?x=0&y=25&width=20&height=20",
    "cultivation": "/api/v1/cultivation",
    "leaderboard": "/api/v1/leaderboard",
    "sect": "/api/v1/sect",
    "land": "/api/v1/land",
    "carrier": "/api/v1/carrier",
}
POST = "/api/v1/market/command"
HEADERS = {"Authorization": "Bearer " + TOKEN, "Content-Type": "application/json"}


def connection():
    return http.client.HTTPConnection("127.0.0.1", PORT, timeout=30)


def request(conn, method, path, body=None):
    raw = None if body is None else json.dumps(body).encode()
    conn.request(method, path, body=raw, headers=HEADERS)
    response = conn.getresponse()
    content = response.read()
    assert response.status == 200, (method, path, response.status, content[:300])
    return content


def get(conn, name):
    return json.loads(request(conn, "GET", GETS[name]))


def post(conn, command):
    return json.loads(request(conn, "POST", POST, command))


def pct(sorted_values, n):
    return sorted_values[math.ceil(len(sorted_values) * n / 100) - 1]


def measure(writer, phase, clients, operation, count=SAMPLES):
    def worker(i):
        result = []
        conn = connection()
        try:
            # Warm a persistent HTTP connection outside the timed samples.
            request(conn, "GET", "/healthz")
            for j in range(i, count, clients):
                t = time.perf_counter_ns()
                size = operation(conn, j)
                us = max(1, (time.perf_counter_ns() - t) // 1000)
                result.append((us, size))
        finally:
            conn.close()
        return result

    start = time.perf_counter()
    with ThreadPoolExecutor(max_workers=clients) as pool:
        results = [sample for group in pool.map(worker, range(clients)) for sample in group]
    elapsed = time.perf_counter() - start
    assert len(results) == count
    times = sorted(x[0] for x in results)
    row = [1, phase, clients, count, 0, f"{1000*elapsed:.3f}", f"{count/elapsed:.2f}",
           f"{statistics.mean(times):.2f}", pct(times, 50), pct(times, 95), pct(times, 99),
           times[0], times[-1], sum(x[1] for x in results)]
    writer.writerow(row)
    print("PERF_HTTP " + ",".join(map(str, row)), flush=True)


def buy(key):
    return {"request_id": key, "action": {"kind": "buy", "item_code": "rice",
            "quantity": 1, "limit_minor": 1}}


def cancel(conn, key, order):
    return post(conn, {"request_id": key, "action": {"kind": "cancel", "order_id": order}})


def main():
    conn = connection()
    try:
        # Fixture is a new local server. No NPC/disaster worker here;
        # populated multi-account behavior is the separate storage test.
        character = json.loads(request(conn, "POST", "/api/v1/character"))
        assert character["plots"] == 4 and character["balance_minor"] == 10000
        before = get(conn, "market_book")
        assert before["reserved_minor"] == 0 and before["own_open"] == []
        command = buy("http-perf-initial-buy-0001")
        receipt = post(conn, command)
        assert receipt["filled_units"] == 0
        cancel(conn, "http-perf-initial-cancel-0001", receipt["order_id"])
        for path in GETS.values():
            request(conn, "GET", path)
        with OUT.open("w", newline="", encoding="utf-8") as file:
            writer = csv.writer(file)
            writer.writerow(["actors", "phase", "clients", "samples", "errors", "wall_ms",
                "ops_per_second", "mean_us", "p50_us", "p95_us", "p99_us", "min_us", "max_us", "response_bytes"])
            for name, path in GETS.items():
                for clients in LEVELS:
                    measure(writer, name, clients, lambda c, j, path=path: len(request(c, "GET", path)))
                    file.flush()
            # Exact replay against a previously cancelled order, including
            # same-subject contention. No additional reservation or receipt.
            def replay(c, j):
                result = request(c, "POST", POST, command)
                assert json.loads(result) == receipt
                return len(result)
            for clients in LEVELS:
                measure(writer, "market_exact_replay", clients, replay)
                file.flush()
            # Fresh writes use sequential pairs for a single actor, rather
            # than saturating its deliberate per-character open-order cap.
            def pair(c, j):
                r = post(c, buy(f"http-perf-buy-{j:08}"))
                assert r["filled_units"] == 0
                end = cancel(c, f"http-perf-cancel-{j:08}", r["order_id"])
                assert end["order_id"] == r["order_id"]
                return 0  # Pair size not counted; both bodies are validated.
            measure(writer, "market_create_cancel_pair", 1, pair, count=128)
            file.flush()
        after = get(conn, "market_book")
        assert after["own_open"] == before["own_open"] == []
        assert after["available_minor"] == before["available_minor"] == 10000
        assert after["reserved_minor"] == 0
        assert get(conn, "market_trades") == []
        print("PERF_COMPLETE HTTP actors=1 errors=0 cash=10000 open_orders=0", flush=True)
    finally:
        conn.close()


if __name__ == "__main__":
    main()
