"""Local community HTTP checks after all prior smoke scripts."""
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


assert b'id="home"' in call("/sects", token=None)
assert call("/api/v1/sects", token=None) == []
call("/api/v1/sect", token=None, expected=401)
assert call("/api/v1/sect")["home"] is None
cmd = {"request_id": "http-sect-create-0001", "action": {"kind": "create", "name": "Jade Hall"}}
call("/api/v1/sect", cmd, token=None, expected=401)
call("/api/v1/sect", {**cmd, "treasury_minor": 12000}, expected=422)
before = call("/api/v1/character")["balance_minor"]
r = call("/api/v1/sect", cmd)
assert r["money_minor"] == 1000 and r == call("/api/v1/sect", cmd)
assert call("/api/v1/character")["balance_minor"] == before - 1000
v = call("/api/v1/sect")
assert v["home"]["leader"] and v["home"]["treasury_minor"] == 1000
assert v["home"]["summary"]["members"] == 1
rows = call("/api/v1/sects", token=None)
assert len(rows) == 1 and set(rows[0]) == {"sect_id", "name", "region", "members", "dormant"}
don = {"request_id": "http-sect-money-00001", "action": {"kind": "donate_money", "amount_minor": 500}}
assert call("/api/v1/sect", don) == call("/api/v1/sect", don)
assert call("/api/v1/sect")["donation_remaining_minor"] == 0
call("/api/v1/sect", {"request_id": "http-sect-money-00002", "action": {"kind": "donate_money", "amount_minor": 1}}, expected=409)
call("/api/v1/sect", {"request_id": "http-sect-withdraw-01", "action": {"kind": "withdraw_money", "amount_minor": 100}}, expected=422)
assert call("/api/v1/sect")["home"]["treasury_minor"] == 1500
p = call("/api/v1/sect")["home"]["projects"]
assert p == {"ward_until":None,"ward_possible":False,"repairable":[],"completed":0,"score":0}
work = {"request_id":"http-sect-ward-000001","action":{"kind":"build_ward"}}
call("/api/v1/sect", work, token=None, expected=401)
call("/api/v1/sect", work, expected=409)
call("/api/v1/sect", {"request_id":"http-sect-repair-0001","action":{"kind":"repair_route","event_id":1}}, expected=409)
call("/api/v1/sect", {"request_id":"http-sect-fake-pay-01","action":{"kind":"build_ward","wage_minor":1000}}, expected=422)
for kind in ("leave", "discard_expired"):
    call("/api/v1/sect", {"request_id":"http-sect-extra-"+kind,"action":{"kind":kind,"extra":1}}, expected=422)
assert call("/api/v1/sect")["home"]["treasury_minor"] == 1500
assert call("/api/v1/sect-rank", token=None) == []
call("/api/v1/sect", {"request_id": "http-sect-leave-00001", "action": {"kind": "leave"}})
assert call("/api/v1/sect")["home"] is None
assert call("/api/v1/sects", token=None)[0]["dormant"]
call("/api/v1/sect", {"request_id": "http-sect-rejoin-0001", "action": {"kind": "join", "sect_id": r["sect_id"]}}, expected=409)
print("Sect HTTP: private assets, public summaries, founding debit, donation replay, no cash withdrawal and rejoin cooldown verified")
