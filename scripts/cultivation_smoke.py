"""Local HTTP progression regression after the existing market smoke."""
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


assert b'id="progress"' in call("/cultivation", token=None)
call("/api/v1/cultivation", token=None, expected=401)
before = call("/api/v1/cultivation")
assert before["profession"] is None and before["xp"] == 0 and before["stage"] == 0
cmd = {"request_id": "http-cult-choose-000001", "action": {"kind": "choose", "profession": "alchemist"}}
call("/api/v1/cultivation/command", cmd, token=None, expected=401)
call("/api/v1/cultivation/command", {**cmd, "xp": 200}, expected=422)
r = call("/api/v1/cultivation/command", cmd)
assert r["profession"] == "alchemist" and r == call("/api/v1/cultivation/command", cmd)
call("/api/v1/cultivation/command", {"request_id": "http-cult-choose-000002", "action": {"kind": "choose", "profession": "miner"}}, expected=409)
r = call("/api/v1/cultivation/command", {"request_id": "http-cult-train-000001", "action": {"kind": "train", "accelerated": False}})
assert r["xp"] == 1 and r["labor"] == 1
call("/api/v1/cultivation/command", {"request_id": "http-cult-break-000001", "action": {"kind": "breakthrough"}}, expected=409)
after = call("/api/v1/cultivation")
assert after["labor_used"] == before["labor_used"] + 1 and after["training_used"] == 1
print("Cultivation HTTP: private view, server-authoritative XP, immutable profession, training and breakthrough gate verified")
