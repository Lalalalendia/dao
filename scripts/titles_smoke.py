"""Titles HTTP checks after all prior smoke scripts."""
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


assert b'id="slots"' in call("/titles", token=None)
call("/api/v1/titles", token=None, expected=401)
v = call("/api/v1/titles")
assert v["hidden_count"] == 5 and not v["earned"]
assert len(v["slots"]) == 3 and all(s["code"] is None for s in v["slots"])
cmd = {"request_id": "http-title-locked-0001", "slot": 1, "code": "farmer"}
call("/api/v1/titles", cmd, token=None, expected=401)
call("/api/v1/titles", cmd, expected=409)
call("/api/v1/titles", {**cmd, "tier": 3}, expected=422)
call("/api/v1/titles", {**cmd, "slot": 4}, expected=400)
r = call("/api/v1/titles", {"request_id":"http-title-empty-00001","slot":1,"code":None})
assert r["code"] is None
assert r == call("/api/v1/titles", {"request_id":"http-title-empty-00001","slot":1,"code":None})
rows = call("/api/v1/leaderboard", token=None)
assert len(rows) <= 100
assert all("subject" not in r and "balance_minor" not in r and "email" not in r and r["score"] > 0 for r in rows)
call("/api/v1/leaderboard?profession=invalid", token=None, expected=400)
print("Titles HTTP: hidden titles, auth, slot bounds, locked award, replay and public rank privacy verified")
