"""Local freight board and strict claim API."""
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


assert b'id="offers"' in call("/carrier", token=None)
call("/api/v1/carrier", token=None, expected=401)
v = call("/api/v1/carrier")
assert v["active"] == 0 and v["active_limit"] == 2 and v["earned_minor"] == 0 and v["jobs"] == []
cmd = {"request_id": "http-carrier-unknown1", "trade_id": 9223372036854775807}
call("/api/v1/carrier", cmd, token=None, expected=401)
call("/api/v1/carrier", {**cmd, "wage_minor": 100000}, expected=422)
call("/api/v1/carrier", cmd, expected=409)
call("/api/v1/carrier", {**cmd, "trade_id": 0}, expected=400)
print("Carrier HTTP: private board, strict JSON and unavailable job rejection verified")
