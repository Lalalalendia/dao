"""Real Chromium against local DAO and fresh PostgreSQL.
Only the browser is automated: all domain actions go through the running
web server. One lost response is injected AFTER real server commit.
No screenshot recognition, mocked game state, or production credentials.
"""
import json
import os
from pathlib import Path
from playwright.sync_api import sync_playwright, expect

BASE = "http://127.0.0.1:" + os.environ.get("DAO_PORT", "8080")
TOKEN = os.environ["DAO_DEV_TOKEN"]
OUT = Path(os.environ.get("DAO_BROWSER_REPORT", "target/browser"))
OUT.mkdir(parents=True, exist_ok=True)
PAGES = ["/", "/world", "/farm", "/storage", "/market", "/npc",
         "/cultivation", "/disasters", "/titles", "/sects", "/land", "/carrier"]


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
        return next(x["usable_units"] for x in api("/api/v1/storage")["stock"]
                    if x["item_code"] == item)

    # Real first character provision through the browser.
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

    def lost_response(route):
        if route.request.method != "POST":
            route.continue_()
            return
        attempts.append(route.request.post_data_json)
        if len(attempts) == 1:
            committed = route.fetch()
            assert committed.ok, committed.text()
            route.abort("failed")
        else:
            route.continue_()

    page.route("**/api/v1/farm/command", lost_response)
    page.locator(".plot").first.get_by_role("button", name="Посеять").click()
    expect(page.locator("#retry")).to_be_visible()
    assert stock("rice_seed") == 5
    assert api("/api/v1/farm")["labor_used"] == 1
    page.locator("#retry").click()
    expect(page.locator("#status")).to_contain_text("Посев выполнен")
    expect(page.locator("#retry")).to_be_hidden()
    assert len(attempts) == 2 and attempts[0] == attempts[1]
    assert stock("rice_seed") == 5
    assert api("/api/v1/farm")["labor_used"] == 1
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
    open_private("/market", "#open", "Биржа обновлена")
    expect(page.locator("#overview tr")).to_have_count(12)
    assert api("/api/v1/market/overview")["items"][0]["stock_units"] == 3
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
            assert measured["document"] <= measured["viewport"] + 1, (path, mode, measured)
            assert not measured["overflow"], (path, mode, measured)
            print(f"BROWSER_LAYOUT {mode} {path} {measured['document']}/{measured['viewport']}")
    (OUT / "layout.json").write_text(json.dumps(measurements, indent=2), encoding="utf-8")
    assert not js_errors, js_errors
    assert not unexpected_http, unexpected_http
    print(f"BROWSER_COMPLETE pages={len(PAGES)} layouts={len(measurements)} js_errors=0 server_errors=0")
    context.close()


with sync_playwright() as playwright:
    browser = playwright.chromium.launch(headless=True)
    try:
        run(browser)
    finally:
        browser.close()
