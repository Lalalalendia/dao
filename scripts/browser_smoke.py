"""Real Chromium against local DAO and fresh PostgreSQL.
Only the browser is automated: all domain actions go through the running
web server. One lost response is injected AFTER real server commit.
No screenshot recognition, mocked game state, or production credentials.
"""
import json
import os
import re
import subprocess
from pathlib import Path
from playwright.sync_api import sync_playwright, expect

BASE = "http://127.0.0.1:" + os.environ.get("DAO_PORT", "8080")
TOKEN = os.environ["DAO_DEV_TOKEN"]
OUT = Path(os.environ.get("DAO_BROWSER_REPORT", "target/browser"))
OUT.mkdir(parents=True, exist_ok=True)
PAGES = ["/", "/world", "/farm", "/storage", "/market", "/npc",
         "/cultivation", "/disasters", "/titles", "/sects", "/land", "/carrier"]
START = 22000 * 86400


def fixture_sql(sql):
    # Use the CI's explicit disposable service ID, not arbitrary URL/host.
    # No runtime time-changing route or command is introduced.
    container = os.environ["DAO_BROWSER_DB_CONTAINER"]
    assert re.fullmatch(r"[a-f0-9]{64}", container), "expected disposable service container ID"
    result = subprocess.run(
        ["docker", "exec", "-i", container, "psql", "-X", "-U", "dao",
         "-d", "dao_browser_test", "-v", "ON_ERROR_STOP=1", "-A", "-t", "-q"],
        input=sql, text=True, capture_output=True, check=False, timeout=30,
    )
    if result.returncode:
        # All SQL here is synthetic fixture data, not user credentials.
        raise RuntimeError(f"Browser fixture SQL failed ({result.returncode}): {result.stderr.strip()}")
    return result.stdout.strip()


def setup_clock():
    # The server already migrated the schema, but neither a human nor an
    # NPC can have been provisioned; refuse to change existing worlds.
    fixture_sql(f"""
      BEGIN;
      LOCK TABLE dao.characters IN SHARE ROW EXCLUSIVE MODE;
      CREATE TEMP TABLE browser_world_guard (
        fresh boolean NOT NULL CONSTRAINT fresh_disposable_world_required CHECK(fresh)
      ) ON COMMIT DROP;
      INSERT INTO browser_world_guard
      SELECT current_database() = 'dao_browser_test'
        AND NOT EXISTS(SELECT 1 FROM dao.characters)
        AND to_regnamespace('browser_fixture') IS NULL;
      CREATE SCHEMA browser_fixture;
      CREATE TABLE browser_fixture.clock(id integer PRIMARY KEY CHECK(id=1),second bigint NOT NULL);
      INSERT INTO browser_fixture.clock VALUES(1,{START});
      CREATE OR REPLACE FUNCTION dao.game_second() RETURNS bigint
      LANGUAGE sql VOLATILE AS 'SELECT second FROM browser_fixture.clock WHERE id=1';
      COMMIT;
    """)
    assert fixture_sql("SELECT dao.game_second();") == str(START)
    print("BROWSER_OK isolated database clock installed")


def advance_clock(at):
    assert isinstance(at, int) and at >= START
    result = fixture_sql(f"UPDATE browser_fixture.clock SET second={at} WHERE id=1 AND second<={at} RETURNING second;")
    assert result == str(at), (at, result)
    assert fixture_sql("SELECT dao.game_second();") == str(at)


def run(browser):
    context = browser.new_context(viewport={"width": 1280, "height": 900}, locale="ru-RU")
    page = context.new_page()
    page.set_default_timeout(12000)
    js_errors = []
    unexpected_http = []
    page.on("pageerror", lambda error: js_errors.append(str(error)))
    page.on("response", lambda r: unexpected_http.append((r.status, r.url))
            if r.status >= 500 else None)
    page.on("dialog", lambda dialog: dialog.accept())

    def api(path):
        response = context.request.get(BASE + path, headers={"Authorization": "Bearer " + TOKEN})
        assert response.ok, (path, response.status, response.text())
        return response.json()

    def goto(path):
        response = page.goto(BASE + path, wait_until="load")
        assert response and response.ok, path
        expect(page.locator("h1")).to_be_visible()

    def open_private(path, button="#open", status=None):
        goto(path)
        page.locator("#token").fill(TOKEN)
        page.locator(button).click()
        if status:
            expect(page.locator("#status")).to_contain_text(status)
        expect(page.locator(button)).to_be_enabled()

    def stock(item):
        return next((x["usable_units"] for x in api("/api/v1/storage")["stock"]
                     if x["item_code"] == item), 0)

    # Local player entry: verify the real server before remembering a token.
    goto("/")
    page.locator("#login-token").fill("not-a-valid-local-playtest-token-0000")
    page.locator("#login").click()
    expect(page.locator("#login-status")).to_contain_text("Неверный")
    assert page.evaluate("() => sessionStorage.getItem('dao:local-playtest:v1') === null")
    page.locator("#login-token").fill(TOKEN)
    page.locator("#login").click()
    expect(page.locator("#login-status")).to_contain_text("ещё не создано")
    page.locator("#provision").click()
    expect(page.locator("#character-panel")).to_be_visible()
    expect(page.locator("#character-plots")).to_have_text("4")
    expect(page.locator("#character-seeds")).to_have_text("17")
    assert page.evaluate("() => sessionStorage.getItem('dao:local-playtest:v1') !== null")
    assert page.evaluate("() => localStorage.getItem('dao:local-playtest:v1') === null")
    first = api("/api/v1/character")

    # A new tab without an opener must not inherit the entered token.
    separate = context.new_page()
    try:
        separate.goto(BASE + "/farm", wait_until="load")
        expect(separate.locator("#token")).to_be_visible()
        expect(separate.locator(".plot")).to_have_count(0)
    finally:
        separate.close()

    session_pages = {
        "/farm": "Хозяйство обновлено",
        "/storage": "Склад обновлён",
        "/market": "Биржа обновлена",
        "/cultivation": "Данные обновлены",
        "/disasters": "Защита обновлена",
        "/titles": "Титулы обновлены",
        "/sects": "Данные обновлены",
        "/land": "Данные обновлены",
        "/carrier": "Данные обновлены",
    }
    for path, status in session_pages.items():
        goto(path)
        expect(page.locator("#local-logout")).to_be_visible()
        expect(page.locator("#token")).to_be_hidden()
        expect(page.locator("#status")).to_contain_text(status)
    goto("/world")
    expect(page.locator("#token")).to_be_hidden()
    expect(page.locator("#map .own")).to_have_count(1)
    goto("/")
    expect(page.locator("#character-name")).to_have_text(f"Хозяйство #{first['character_id']}")
    goto("/farm")
    expect(page.locator(".plot")).to_have_count(4)
    goto("/storage")
    expect(page.locator("#status")).to_contain_text("Склад обновлён")
    page.locator("#local-logout").click()
    expect(page).to_have_url(BASE + "/")
    expect(page.locator("#login-panel")).to_be_visible()
    expect(page.locator("#character-panel")).to_be_hidden()
    assert page.evaluate("() => sessionStorage.getItem('dao:local-playtest:v1') === null")
    page.go_back(wait_until="load")
    expect(page).to_have_url(BASE + "/farm")
    expect(page.locator("#token")).to_be_visible()
    expect(page.locator(".plot")).to_have_count(0)
    # Simulate a revoked/stale cached token, but use real server rejection.
    page.evaluate("() => sessionStorage.setItem('dao:local-playtest:v1', 'invalid-roster-token-for-test-000001')")
    page.goto(BASE + "/market", wait_until="domcontentloaded")
    expect(page).to_have_url(BASE + "/")
    expect(page.locator("#login-panel")).to_be_visible()
    assert page.evaluate("() => sessionStorage.getItem('dao:local-playtest:v1') === null")
    assert first == api("/api/v1/character")
    print("BROWSER_OK local entry, 10 private pages, tab isolation, logout, history and real 401")

    # The direct per-page mode is still supported; provisioning is idempotent.
    goto("/")
    for path in PAGES[1:]:
        assert page.locator(f'a[href="{path}"]').count() >= 1, path
    page.locator('a[href="/farm"]').click()
    expect(page).to_have_url(BASE + "/farm")
    page.locator("#token").fill(TOKEN)
    page.locator("#create").click()
    expect(page.locator("#status")).to_contain_text("Хозяйство обновлено")
    expect(page.locator(".plot")).to_have_count(4)
    initial = api("/api/v1/character")
    assert initial["plots"] == 4 and initial["balance_minor"] == 10000
    assert stock("rice_seed") == 6

    # Deliver the real POST to Axum, then lose the HTTP response. The
    # retry must use the exact same request key and not consume a seed twice.
    attempts = []
    committed_receipts = []

    def lost_response(route):
        if route.request.method != "POST":
            route.continue_()
            return
        attempts.append(route.request.post_data_json)
        if len(attempts) == 1:
            committed = route.fetch()
            assert committed.ok, committed.text()
            committed_receipts.append(committed.json())
            # At this point the actual server transaction has committed,
            # but the browser's original POST still has no response.
            route.abort("failed")
        else:
            route.continue_()

    page.route("**/api/v1/farm/command", lost_response)
    page.locator(".plot").first.locator("select").select_option("rice")
    # Visibility of the retry control alone is NOT a completion barrier.
    # Pump the browser's network events until the intercepted request
    # actually fails, then wait for the UI's definitive failure state.
    with page.expect_event("requestfailed", predicate=lambda req:
                           req.method == "POST" and req.url.endswith("/api/v1/farm/command")):
        page.locator(".plot").first.get_by_role("button", name="Посеять").click()
    expect(page.locator("#status")).to_contain_text("Повторите тот же запрос.")
    expect(page.locator("#retry")).to_be_visible()
    expect(page.locator("#retry")).to_be_enabled()
    assert len(attempts) == len(committed_receipts) == 1, (attempts, committed_receipts)
    assert attempts[0]["action"] == {"kind": "plant", "crop": "rice"}, attempts[0]
    assert committed_receipts[0]["kind"] == "plant"
    assert committed_receipts[0]["inventory_delta"] == -1
    seeds_after_commit = stock("rice_seed")
    labor_after_commit = api("/api/v1/farm")["labor_used"]
    assert (seeds_after_commit, labor_after_commit) == (5, 1), (
        "committed planting must consume exactly one seed and labor", seeds_after_commit, labor_after_commit)
    print("BROWSER_OK committed planting observed after network failure")
    with page.expect_response(lambda response:
                              response.request.method == "POST" and
                              response.url.endswith("/api/v1/farm/command")) as replay:
        page.locator("#retry").click()
    assert replay.value.ok, replay.value.text()
    assert replay.value.json() == committed_receipts[0], "replay receipt differs from committed receipt"
    expect(page.locator("#status")).to_contain_text("Посев выполнен")
    expect(page.locator("#retry")).to_be_hidden()
    assert len(attempts) == 2 and attempts[0] == attempts[1]
    assert stock("rice_seed") == seeds_after_commit
    assert api("/api/v1/farm")["labor_used"] == labor_after_commit
    expect(page.locator(".soil.growing")).to_have_count(1)
    page.unroute("**/api/v1/farm/command", lost_response)
    print("BROWSER_OK farm provision, planting and lost-response replay")

    # Actual seed processing and read-only ledger through the UI.
    open_private("/storage", "#connect", "Склад обновлён")
    page.locator("#make").click()
    expect(page.locator("#status")).to_contain_text("Получено 4 семян")
    expect(page.locator("#make")).to_be_disabled()
    assert stock("rice") == 3 and stock("rice_seed") == 9
    assert api("/api/v1/storage")["labor_used"] == 2
    page.locator("#journal").click()
    expect(page.locator("#movements tr").first).to_be_visible()
    print("BROWSER_OK stock, seed conversion and ledger")

    # NPC worker is disabled in this deterministic browser fixture.
    # All market orders below are genuine and have no counterparties.
    market_reads = []
    def record_market_read(req):
        if req.method == "GET" and "/api/v1/" in req.url:
            market_reads.append(req.url.split("/api/v1/", 1)[1])
    page.on("request", record_market_read)
    open_private("/market", "#open", "Биржа обновлена")
    expect(page.locator("#overview tr")).to_have_count(12)
    page.remove_listener("request", record_market_read)
    assert market_reads == ["market/refresh?item_code=rice"], market_reads
    print("BROWSER_OK market screen loaded in exactly one authenticated API request")
    rice = next(x for x in api("/api/v1/market/overview")["items"] if x["item_code"] == "rice")
    assert rice["stock_units"] == 3
    page.locator('#overview tr[data-item="wheat"] button').click()
    expect(page.locator("#item")).to_have_value("wheat")
    expect(page.locator("#buybtn")).to_be_enabled()
    batch_text = page.locator("#batch option").all_text_contents()
    assert batch_text and all("Пшеница" in x for x in batch_text), batch_text
    page.locator("#bqty").fill("2")
    page.locator("#bprice").fill("1.50")
    page.locator("#buybtn").click()
    expect(page.locator("#status")).to_contain_text("исполнено 0")
    expect(page.locator("#own tr")).to_have_count(1)
    assert api("/api/v1/character")["balance_minor"] == 9700
    assert api("/api/v1/market?item_code=wheat")["reserved_minor"] == 300
    wheat = next(x for x in api("/api/v1/market/overview")["items"] if x["item_code"] == "wheat")
    assert wheat["bid_units"] == 0 and wheat["best_bid_minor"] is None
    page.locator("#own").get_by_role("button", name="Отмена").click()
    expect(page.locator("#own tr")).to_have_count(0)
    assert api("/api/v1/character")["balance_minor"] == 10000
    expect(page.locator("#sellbtn")).to_be_enabled()
    page.locator("#sellbtn").click()
    expect(page.locator("#own tr")).to_have_count(1)
    assert stock("wheat") == 4
    page.locator("#own").get_by_role("button", name="Отмена").click()
    expect(page.locator("#own tr")).to_have_count(0)
    assert stock("wheat") == 5
    # On a rejected replacement token, no old private rows or enabled
    # trading controls remain in the DOM.
    page.locator("#token").fill("bad")
    page.locator("#open").click()
    expect(page.locator("#status")).to_contain_text("Неверный токен")
    expect(page.locator("#overview tr")).to_have_count(0)
    expect(page.locator("#buybtn")).to_be_disabled()
    expect(page.locator("#sellbtn")).to_be_disabled()
    expect(page.locator("#money")).to_have_text("Баланс: —")
    page.locator("#token").fill(TOKEN)
    page.locator("#open").click()
    expect(page.locator("#overview tr")).to_have_count(12)
    print("BROWSER_OK market overview, item lots, order reserve/cancel, auth clearing")

    # Profession and a real voluntary training consume existing stock.
    open_private("/cultivation", "#open", "Данные обновлены")
    page.locator("#choose").select_option("farmer")
    page.locator("#confirm").click()
    expect(page.locator("#primary")).to_have_text("Земледелец")
    page.locator("#train").click()
    expect(page.locator("#xp")).to_have_text("Опыт: 1 / 8")
    assert api("/api/v1/cultivation")["xp"] == 1
    assert stock("rice") == 2 and stock("wheat") == 4
    print("BROWSER_OK profession and training")

    # Rent with original materials; no more labor budget is created.
    open_private("/land", "#open", "Данные обновлены")
    page.locator("#rent").click()
    expect(page.locator("#summary")).to_contain_text("доступно всего 8")
    assert api("/api/v1/character")["plots"] == 8
    assert api("/api/v1/character")["balance_minor"] == 9860
    assert stock("wood") == 1 and stock("ore") == 1
    assert next((x["usable_units"] for x in api("/api/v1/storage")["stock"] if x["item_code"] == "tool"), 0) == 0
    open_private("/farm", "#connect", "Хозяйство обновлено")
    expect(page.locator(".plot")).to_have_count(8)
    expect(page.get_by_text("Аренда до", exact=False)).to_have_count(4)
    open_private("/land", "#open", "Данные обновлены")
    page.locator("#leases").get_by_role("button", name="Вернуть").click()
    expect(page.locator("#summary")).to_contain_text("доступно всего 4")
    assert api("/api/v1/character")["balance_minor"] == 9860
    print("BROWSER_OK rent, farm expansion, return without refund")

    # Real sect founding and voluntary donation.
    open_private("/sects", "#open", "Данные обновлены")
    page.locator("#name").fill("Browser Hall")
    page.locator("#create").click()
    expect(page.locator("#sectName")).to_contain_text("Browser Hall")
    assert api("/api/v1/sect")["home"]["treasury_minor"] == 1000
    page.locator("#money").fill("1")
    page.locator("#donate").click()
    expect(page.locator("#status")).to_contain_text("Операция выполнена")
    expect(page.locator("#donate")).to_be_enabled()
    assert api("/api/v1/sect")["home"]["treasury_minor"] == 1100
    assert api("/api/v1/character")["balance_minor"] == 8760
    print("BROWSER_OK sect founding and donation")

    # Complete the original crop lifecycle at exact server-side boundaries.
    # Only the clock is advanced; all production and expiry remain real.
    open_private("/farm", "#connect", "Хозяйство обновлено")
    planted = next(p for p in api("/api/v1/farm")["plots"] if p["planting"])["planting"]
    assert planted["yield_units"] == 10  # before profession was chosen
    assert planted["mature_at"] == START + 1800
    before = stock("rice")
    advance_clock(planted["mature_at"])
    page.locator("#refresh").click()
    expect(page.locator(".soil.ready")).to_have_count(1)
    page.locator(".plot").first.get_by_role("button", name="Собрать", exact=True).click()
    expect(page.locator("#status")).to_contain_text("Собрано 10")
    assert stock("rice") == before + 10
    expect(page.locator(".soil.ready")).to_have_count(0)
    assert api("/api/v1/farm")["plots"][0]["planting"] is None
    rice_lots = api("/api/v1/storage")["batches"]
    assert any(b["item_code"] == "rice" and b["quantity"] == 10
               and b["created_at"] == planted["mature_at"]
               and b["expires_at"] == planted["mature_at"] + 14 * 86400
               for b in rice_lots)
    page.locator(".plot").first.get_by_role("button", name="Посеять").click()
    expect(page.locator(".soil.growing")).to_have_count(1)
    planted = api("/api/v1/farm")["plots"][0]["planting"]
    assert planted["yield_units"] == 12  # farmer bonus sampled on planting
    before = stock("rice")
    advance_clock(planted["expires_at"])
    page.locator("#refresh").click()
    expect(page.locator(".soil.spoiled")).to_have_count(1)
    labor_before = api("/api/v1/farm")["labor_used"]
    page.locator(".plot").first.get_by_role("button", name="Очистить", exact=True).click()
    expect(page.locator("#status")).to_contain_text("Грядка очищена")
    assert stock("rice") == before
    assert api("/api/v1/farm")["labor_used"] == labor_before
    expect(page.locator(".soil.spoiled")).to_have_count(0)
    assert api("/api/v1/farm")["plots"][0]["planting"] is None
    # Expired seed/crop history never creates a new harvest batch.
    print("BROWSER_OK maturity, harvest age, profession snapshot, spoilage and free clear")

    # Authenticated read paths and real public pages, after commands.
    # Responsive layout is checked after load with actual populated state,
    # at desktop and a 360 CSS-pixel narrow mobile viewport.
    private = {
        "/farm": ("#connect", "Хозяйство обновлено"),
        "/storage": ("#connect", "Склад обновлён"),
        "/market": ("#open", "Биржа обновлена"),
        "/cultivation": ("#open", "Данные обновлены"),
        "/disasters": ("#open", "Защита обновлена"),
        "/titles": ("#open", "Титулы обновлены"),
        "/sects": ("#open", "Данные обновлены"),
        "/land": ("#open", "Данные обновлены"),
        "/carrier": ("#open", "Данные обновлены"),
    }
    sizes = [("desktop", 1280, 900), ("mobile", 360, 800)]
    measurements = []
    for mode, width, height in sizes:
        page.set_viewport_size({"width": width, "height": height})
        for path in PAGES:
            if path in private:
                open_private(path, *private[path])
            else:
                goto(path)
                if path == "/world":
                    expect(page.locator("#map .cell")).to_have_count(400)
                    page.locator("#token").fill(TOKEN)
                    page.locator("#find").click()
                    expect(page.locator("#map .own")).to_have_count(1)
                if path == "/npc":
                    expect(page.locator("#refresh")).to_be_enabled()
            if path == "/titles":
                expect(page.locator("#slots article")).to_have_count(3)
            if path == "/carrier":
                expect(page.locator("#summary")).to_contain_text("рейсы: 0/2")
            if path == "/storage":
                page.locator("#journal").click()
                expect(page.locator("#movements tr").first).to_be_visible()
            # Scroll tables internally, never the entire document.
            measured = page.evaluate("""() => ({
              viewport: document.documentElement.clientWidth,
              document: document.documentElement.scrollWidth,
              overflow: [...document.querySelectorAll('main,main > section,main > .grid')].filter(e => e.getBoundingClientRect().right > document.documentElement.clientWidth + 1).map(e => e.tagName+'#'+e.id)
            })""")
            name = path.strip("/") or "home"
            page.screenshot(path=str(OUT / f"{mode}-{name}.png"), full_page=True, animations="disabled")
            measurements.append({"page": path, "mode": mode, **measured})
            (OUT / "layout.json").write_text(json.dumps(measurements, indent=2), encoding="utf-8")
            print(f"BROWSER_LAYOUT {mode} {path} {measured['document']}/{measured['viewport']}")
            assert measured["document"] <= measured["viewport"] + 1, (path, mode, measured)
            assert not measured["overflow"], (path, mode, measured)
    assert not js_errors, js_errors
    assert not unexpected_http, unexpected_http
    # Final database-side accounting is independent of UI observations.
    assert fixture_sql("""SELECT
       starter_reserve_minor+market_treasury_minor+land_treasury_minor+carrier_escrow_minor+
       (SELECT COALESCE(sum(balance_minor),0) FROM dao.wallets)+
       (SELECT COALESCE(sum(reserved_minor),0) FROM dao.market_orders)+
       (SELECT COALESCE(sum(treasury_minor),0) FROM dao.sects)
       FROM dao.world WHERE id=1;""") == "10000000"
    assert fixture_sql("""WITH m AS(
       SELECT batch_id,character_id,item_code,sum(delta) AS q FROM dao.inventory_movements GROUP BY 1,2,3
       ) SELECT count(*) FROM m FULL JOIN dao.inventory_batches b
       ON b.id=m.batch_id AND b.character_id=m.character_id AND b.item_code=m.item_code
       WHERE COALESCE(m.q,0)<>COALESCE(b.quantity,0);""") == "0"
    print("BROWSER_OK final money and personal stock reconciliation")
    print(f"BROWSER_COMPLETE pages={len(PAGES)} layouts={len(measurements)} js_errors=0 server_errors=0")
    context.close()


setup_clock()
with sync_playwright() as playwright:
    browser = playwright.chromium.launch(headless=True)
    try:
        run(browser)
    except Exception:
        # Keep a screenshot even when a command assertion fails before the
        # responsive layout loop. Do not dump credentials or browser storage.
        for context in browser.contexts:
            for index, page in enumerate(context.pages):
                try:
                    page.screenshot(path=str(OUT / f"failure-{index}.png"), full_page=True, timeout=5000)
                except Exception:
                    pass
        raise
    finally:
        browser.close()
