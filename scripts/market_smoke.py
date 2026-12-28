"""Regional book HTTP smoke against the local demo, after inventory smoke."""
import json
import os
import urllib.error
import urllib.request

BASE = "http://127.0.0.1:" + os.environ.get("DAO_PORT", "8080")
TOKEN = os.environ["DAO_DEV_TOKEN"]


def call(path, body=None, token=TOKEN, expected=200):
    headers = {"Authorization": "Bearer " + token} if token else {}
    data = None
    if body is not None:
        headers["Content-Type"] = "application/json"
        data = json.dumps(body).encode()
    request = urllib.request.Request(BASE + path, data=data, headers=headers)
    try:
        with urllib.request.urlopen(request, timeout=10) as response:
            status, content = response.status, response.read()
    except urllib.error.HTTPError as error:
        status, content = error.code, error.read()
    assert status == expected, (path, status, expected, content)
    return json.loads(content) if status == 200 and path.startswith("/api") else content


assert b'id="buy"' in call("/market", token=None)
call("/api/v1/market?item_code=rice", token=None, expected=401)
call("/api/v1/market/trades", token=None, expected=401)
call("/api/v1/market/overview", token=None, expected=401)
overview=call("/api/v1/market/overview")
assert len(overview["items"]) == 12
assert len({i["item_code"] for i in overview["items"]}) == 12
call("/api/v1/market/refresh?item_code=rice", token=None, expected=401)
call("/api/v1/market/refresh?item_code=PC", expected=400)
call("/api/v1/market/refresh?item_code=rice&owner_id=123", expected=400)
refresh = call("/api/v1/market/refresh?item_code=rice")
assert set(refresh) == {"book","warehouse","overview","trades","delivery"}
assert refresh["book"]["server_unix_seconds"] == refresh["warehouse"]["server_unix_seconds"] == refresh["overview"]["server_unix_seconds"]
assert refresh["book"]["available_minor"] == 10000
assert len(refresh["overview"]["items"]) == 12
call("/api/v1/market?item_code=PC", expected=400)
book = call("/api/v1/market?item_code=rice")
assert book["available_minor"] == 10000 and book["reserved_minor"] == 0
cmd = {"request_id": "http-market-buy-000001", "action": {"kind": "buy", "item_code": "rice", "quantity": 2, "limit_minor": 150}}
call("/api/v1/market/command", cmd, token=None, expected=401)
call("/api/v1/market/command", {**cmd, "client_time": 0}, expected=422)
r = call("/api/v1/market/command", cmd)
assert r["filled_units"] == 0 and r == call("/api/v1/market/command", cmd)
book = call("/api/v1/market?item_code=rice")
assert (book["available_minor"], book["reserved_minor"]) == (9700, 300)
assert any(o["order_id"] == r["order_id"] and o["mine"] for o in book["bids"])
stock = call("/api/v1/storage")
lot = next(x for x in stock["batches"] if x["item_code"] == "rice")
ask = call("/api/v1/market/command", {"request_id": "http-market-sell-00001",
    "action": {"kind": "sell", "batch_id": lot["batch_id"], "quantity": 2, "limit_minor": 100}})
assert ask["filled_units"] == 0  # Self-trade forbidden.
rice_overview=next(i for i in call("/api/v1/market/overview")["items"] if i["item_code"]=="rice")
assert rice_overview == {"item_code":"rice","stock_units":1,"bid_units":0,"best_bid_minor":None,"ask_units":0,"best_ask_minor":None}
refresh = call("/api/v1/market/refresh?item_code=rice")
assert refresh["book"]["reserved_minor"] == 300
assert len(refresh["book"]["own_open"]) == 2
assert next(x for x in refresh["overview"]["items"] if x["item_code"] == "rice") == rice_overview
assert next(x for x in refresh["warehouse"]["stock"] if x["item_code"] == "rice")["usable_units"] == 1
stock = call("/api/v1/storage")
rice = next(x for x in stock["stock"] if x["item_code"] == "rice")
assert (rice["usable_units"], rice["reserved_units"]) == (1, 2)
for i, order in enumerate([r, ask]):
    cancel = {"request_id": f"http-market-cancel-{i:04}", "action": {"kind": "cancel", "order_id": order["order_id"]}}
    receipt = call("/api/v1/market/command", cancel)
    assert receipt == call("/api/v1/market/command", cancel)
book = call("/api/v1/market?item_code=rice")
assert (book["available_minor"], book["reserved_minor"]) == (10000, 0)
assert book["own_open"] == []
rice = next(x for x in call("/api/v1/storage")["stock"] if x["item_code"] == "rice")
assert (rice["usable_units"], rice["reserved_units"]) == (3, 0)
assert call("/api/v1/market/trades") == []
print("Market HTTP: auth, reserve/cancel, same-ID replay, self-trade denial and stock reservation verified")

assert call("/api/v1/market/shipments", token=None, expected=401) is not None
assert call("/api/v1/market/shipments") == []
assert all(x["available_at"] is None for x in call("/api/v1/storage")["batches"])
print("Logistics HTTP: private shipments and transit metadata verified")
