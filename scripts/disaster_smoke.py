"""Disaster page and private ward smoke, after cultivation smoke."""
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


assert b'id="events"' in call("/disasters", token=None)
assert call("/api/v1/disasters", token=None)["events"] == []
call("/api/v1/ward", token=None, expected=401)
assert call("/api/v1/ward")["protected_until"] is None
cmd = {"request_id": "http-disaster-ward-001"}
call("/api/v1/ward", cmd, token=None, expected=401)
call("/api/v1/ward", {**cmd, "starts_at": 0}, expected=422)
before = call("/api/v1/storage")
r = call("/api/v1/ward", cmd)
assert r["ends_at"] - r["starts_at"] == 604800
assert r == call("/api/v1/ward", cmd)
assert call("/api/v1/ward")["protected_until"] == r["ends_at"]
call("/api/v1/ward", {"request_id": "http-disaster-ward-002"}, expected=409)
after = call("/api/v1/storage")
def qty(v, item):
    return next((s["usable_units"] for s in v["stock"] if s["item_code"] == item), 0)
assert after["labor_used"] == before["labor_used"] + 2
for item, cost in [("wood", 2), ("ore", 1), ("tool", 1)]:
    assert qty(after, item) == qty(before, item) - cost
print("Disaster HTTP: public warnings, private ward, immutable interval, idempotency and exact material debit verified")
