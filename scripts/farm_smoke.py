"""HTTP regression against the disposable DAO CI server."""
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


assert b'id="plots"' in call("/farm", token=None)
call("/api/v1/farm", token=None, expected=401)
initial = call("/api/v1/farm")
assert len(initial["plots"]) == 4 and initial["labor_used"] == 0
plot = initial["plots"][0]["plot_id"]
cmd = {"request_id": "http-farm-plant-000001", "plot_id": plot,
       "action": {"kind": "plant", "crop": "rice"}}
call("/api/v1/farm/command", cmd, token=None, expected=401)
call("/api/v1/farm/command", {**cmd, "client_time": 0}, expected=422)
result = call("/api/v1/farm/command", cmd)
assert result["inventory_delta"] == -1
assert result == call("/api/v1/farm/command", cmd)
call("/api/v1/farm/command", {**cmd, "action": {"kind": "plant", "crop": "herb"}}, expected=409)
call("/api/v1/farm/command", {**cmd, "request_id": "http-farm-plant-000002"}, expected=409)
early = {"request_id": "http-farm-early-000001", "plot_id": plot,
         "action": {"kind": "harvest", "planting_id": result["planting_id"]}}
call("/api/v1/farm/command", early, expected=409)
call("/api/v1/farm/command", {**early, "plot_id": 9223372036854775807}, expected=404)
view = call("/api/v1/farm")
assert view["labor_used"] == 1
assert view["plots"][0]["planting"]["state"] == "growing"
assert view["plots"][0]["planting"]["mature_at"] - view["plots"][0]["planting"]["planted_at"] == 1800
assert view["plots"][0]["planting"]["expires_at"] - view["plots"][0]["planting"]["mature_at"] == 86400
assert next(x["quantity"] for x in view["stock"] if x["item_code"] == "rice_seed") == 5
print("Farm HTTP: authenticated view, seed debit, idempotency, early-harvest rejection and inaccessible plot verified")
