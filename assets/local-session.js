/* Development-only, opt-in browser-tab session. Not production auth.
 * The server still checks the bearer token for every private request.
 */
(() => {
    "use strict";
    const KEY = "dao:local-playtest:v1";
    const allowed = ["127.0.0.1", "localhost", "[::1]"].includes(location.hostname);
    const valid = value => typeof value === "string" && /^[!-~]{32,}$/.test(value);
    function read() {
        if (!allowed) return "";
        try {
            const value = sessionStorage.getItem(KEY);
            return valid(value) ? value : "";
        } catch { return ""; }
    }
    let bound = read();
    let leaving = false;
    function save(value) {
        if (!allowed || !valid(value)) throw Error("Локальная сессия недоступна.");
        try { sessionStorage.setItem(KEY, value); }
        catch { throw Error("Вкладка не позволяет хранить сессию. Используйте ручной ввод в разделе."); }
        if (read() !== value) throw Error("Не удалось сохранить сессию вкладки.");
        bound = value;
    }
    function clear() {
        if (allowed) {
            try { sessionStorage.removeItem(KEY); } catch {}
        }
        bound = "";
    }
    function leave() {
        if (leaving) return;
        leaving = true;
        document.documentElement.style.visibility = "hidden";
        location.replace("/");
    }
    function signOut() {
        clear();
        leave();
    }
    async function privateFetch(path, options = {}) {
        if (typeof path !== "string" || !path.startsWith("/api/v1/"))
            throw Error("Недопустимый локальный маршрут.");
        const headers = new Headers(options.headers);
        if (leaving) throw Error("Сессия вкладки завершена.");
        if (bound && (read() !== bound ||
            (headers.has("Authorization") && headers.get("Authorization") !== "Bearer " + bound))) {
            leave();
            throw Error("Сессия вкладки изменилась.");
        }
        const used = bound;
        const response = await fetch(path, {...options, headers, cache:"no-store",
            credentials:"omit", redirect:"error"});
        // An older request must never clear a newer identity's session.
        if (used && headers.get("Authorization") === "Bearer " + used) {
            if (read() !== used) {
                leave();
                throw Error("Сессия вкладки изменилась.");
            }
            if (response.status === 401) {
                signOut();
                throw Error("Локальный токен больше недействителен.");
            }
        }
        return response;
    }
    function mount(openId) {
        if (!bound) return false;
        const input = document.getElementById("token");
        const open = document.getElementById(openId);
        if (!input || !open) return false;
        input.value = "";
        input.disabled = true;
        const field = input.closest("label") || input;
        field.hidden = true;
        field.style.display = "none";
        const logout = document.createElement("button");
        logout.type = "button";
        logout.id = "local-logout";
        logout.textContent = "Выйти из вкладки";
        logout.addEventListener("click", signOut);
        open.parentElement.append(logout);
        open.click();
        return true;
    }
    // Never restore a cached private DOM or stale pending command from history.
    // Re-load and re-check the token even if the browser used its back/forward cache.
    window.addEventListener("pagehide", () => {
        document.documentElement.style.visibility = "hidden";
    });
    window.addEventListener("pageshow", event => {
        if (event.persisted) location.reload();
    });
    window.DaoLocal = Object.freeze({token: () => bound, save, clear, signOut, mount, privateFetch});
})();
