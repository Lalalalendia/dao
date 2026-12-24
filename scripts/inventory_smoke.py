"""Warehouse API regression; follows farm_smoke.py on the same disposable local character."""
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


assert b'id="recipe"' in call("/storage", token=None)
call("/api/v1/storage", token=None, expected=401)
call("/api/v1/storage/ledger", token=None, expected=401)
call("/api/v1/storage?after_id=-1", expected=400)
before = call("/api/v1/storage")
assert before["labor_used"] == 1
assert len(before["batches"]) == 12
cmd = {"request_id": "http-inventory-seeds-0001", "action": {"kind": "make_seeds", "crop": "rice", "runs": 1}}
call("/api/v1/storage/command", cmd, token=None, expected=401)
call("/api/v1/storage/command", {**cmd, "client_time": 0}, expected=422)
result = call("/api/v1/storage/command", cmd)
assert (result["input_units"], result["output_units"]) == (5, 4)
assert result == call("/api/v1/storage/command", cmd)
call("/api/v1/storage/command", {**cmd, "action": {"kind": "discard_expired"}}, expected=409)
call("/api/v1/storage/command", {**cmd, "request_id": "http-inventory-seeds-0002"}, expected=409)
after = call("/api/v1/storage")
stock = {s["item_code"]: s["usable_units"] for s in after["stock"]}
assert (stock["rice"], stock["rice_seed"], after["labor_used"]) == (3, 9, 2)
lot = next(b for b in after["batches"] if b["batch_id"] == result["output_batch_id"])
assert lot["expires_at"] - lot["created_at"] == 15552000
log = call("/api/v1/storage/ledger")
assert sum(m["delta"] for m in log["movements"] if m["item_code"] == "rice") == 3
assert sum(m["delta"] for m in log["movements"] if m["item_code"] == "rice_seed") == 9
clear = call("/api/v1/storage/command", {"request_id": "http-inventory-discard-01", "action": {"kind": "discard_expired"}})
assert clear["discarded_batches"] == 0 and clear["discarded_units"] == 0
assert call("/api/v1/storage")["labor_used"] == 2
print("Warehouse HTTP: authentication, exact conversion, replay, insufficient-stock rollback, expiry and movement journal verified")
