"""Lease HTTP against the isolated land world; local demo is fresh."""
import json
import os
import urllib.error
import urllib.request

BASE = "http://127.0.0.1:" + os.environ.get("DAO_PORT", "8082")
TOKEN = os.environ["DAO_DEV_TOKEN"]


def call(path, body=None, token=TOKEN, expected=200, method=None):
    headers = {"Authorization": "Bearer " + token} if token else {}
    data = None
    if body is not None:
        headers["Content-Type"] = "application/json"
        data = json.dumps(body).encode()
    request = urllib.request.Request(BASE + path, data=data, headers=headers, method=method)
    try:
        with urllib.request.urlopen(request, timeout=10) as response:
            status, content = response.status, response.read()
    except urllib.error.HTTPError as error:
        status, content = error.code, error.read()
    assert status == expected, (path, status, expected, content)
    return json.loads(content) if status == 200 and path.startswith("/api") else content


assert b'id="leases"' in call("/land", token=None)
call("/api/v1/land", token=None, expected=401)
call("/api/v1/land", expected=404)
assert call("/api/v1/character", method="POST")["plots"] == 4
v = call("/api/v1/land")
assert v["starter_plots"] == v["active_plots"] == 4 and v["leases"] == []
cmd = {"request_id":"http-land-rent-000001","action":{"kind":"rent"}}
call("/api/v1/land", cmd, token=None, expected=401)
call("/api/v1/land", {**cmd,"action":{"kind":"rent","fee_minor":0}}, expected=422)
r = call("/api/v1/land", cmd)
assert r["fee_minor"] == 140 and r["ends_at"]-r["occurred_at"] == 14*86400
assert r == call("/api/v1/land", cmd)
assert call("/api/v1/character")["balance_minor"] == 9860
v = call("/api/v1/farm")
assert len(v["plots"]) == 8 and v["labor_used"] == 2
assert sum(p["lease_ends_at"] is not None for p in v["plots"]) == 4
call("/api/v1/land", {"request_id":"http-land-renew-00001","action":{"kind":"renew","lease_id":r["lease_id"]}}, expected=409)
ret = {"request_id":"http-land-return-0001","action":{"kind":"return","lease_id":r["lease_id"]}}
assert call("/api/v1/land", ret) == call("/api/v1/land", ret)
assert call("/api/v1/character")["plots"] == 4
assert call("/api/v1/character")["balance_minor"] == 9860
assert call("/api/v1/land")["leases"][0]["release_reason"] == "returned"
print("Land HTTP: private lease, strict JSON, exact rent, active plot count, no refund and replay verified")
