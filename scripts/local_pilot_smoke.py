"""CI-only lifecycle test. Creates a fresh, uniquely named pilot and its volume."""
import http.client
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "local_pilot.py"


def port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def call(web, path, token=None, body=None, method=None, status=200):
    conn = http.client.HTTPConnection("127.0.0.1", web, timeout=5)
    try:
        headers = {"Authorization": "Bearer " + token} if token else {}
        data = None
        if body is not None:
            data = json.dumps(body).encode()
            headers["Content-Type"] = "application/json"
        conn.request(method or ("POST" if body is not None else "GET"), path, data, headers)
        res = conn.getresponse()
        raw = res.read()
        assert res.status == status, (path, res.status, status)
        return json.loads(raw) if status == 200 and path.startswith("/api/") else None
    finally:
        conn.close()


def main():
    with tempfile.TemporaryDirectory(prefix="dao-pilot-ci-") as root:
        directory = Path(root) / "pilot"
        web, db = port(), port()
        while web == db:
            db = port()
        cmd = [sys.executable, str(SCRIPT), "--state", str(directory)]
        def cli(*args, expected=0):
            r = subprocess.run(cmd + list(args), cwd=ROOT, timeout=360,
                               capture_output=True, text=True)
            assert r.returncode == expected, ("launcher", args[0], r.returncode, r.stdout, r.stderr)
            return r.stdout
        server = None
        name = None
        log = Path(root) / "server.log"
        def start():
            nonlocal server
            with log.open("a", encoding="utf-8") as out:
                server = subprocess.Popen(cmd + ["run", "--binary", "target/debug/dao-web"],
                                          cwd=ROOT, stdout=out, stderr=subprocess.STDOUT)
            deadline = time.monotonic() + 120
            while time.monotonic() < deadline:
                assert server.poll() is None, ("launcher exited", server.returncode)
                if "PILOT_READY" in log.read_text(encoding="utf-8", errors="replace"):
                    try:
                        call(web, "/readyz")
                        return
                    except (OSError, AssertionError, http.client.HTTPException):
                        pass
                time.sleep(0.25)
            raise AssertionError("pilot startup timeout")
        def stop():
            nonlocal server
            if server and server.poll() is None:
                server.send_signal(signal.SIGINT)
                assert server.wait(timeout=30) == 0
            server = None
        try:
            cli("init", "--players", "2", "--web-port", str(web), "--db-port", str(db))
            manifest = json.loads((directory / "state.json").read_text())
            name = "dao-pilot-" + manifest["id"]
            original = (directory / "roster.txt").read_bytes()
            # Reinit is refused; tokens are unchanged.
            cli("init", expected=1)
            assert (directory / "roster.txt").read_bytes() == original
            assert "stopped" in cli("status")
            a, b = [line.split()[1] for line in original.decode("ascii").splitlines()]
            start()
            assert "running" in cli("status")
            cli("stop-db", expected=1)  # refuses to stop a live pilot
            assert len(call(web, "/api/v1/npcs")) == 14
            call(web, "/api/v1/character", a, status=404)
            first = call(web, "/api/v1/character", a, method="POST")
            second = call(web, "/api/v1/character", b, method="POST")
            assert first["character_id"] != second["character_id"]
            plot = call(web, "/api/v1/farm", a)["plots"][0]["plot_id"]
            plant = {"request_id": "pilot-persist-plant-0001", "plot_id": plot,
                     "action": {"kind": "plant", "crop": "rice"}}
            receipt = call(web, "/api/v1/farm/command", a, plant)
            assert call(web, "/api/v1/farm", b)["labor_used"] == 0
            stop()
            cli("stop-db")
            assert "stopped" in cli("status")
            assert not (directory / "running.lock").exists()
            # Restart the exact same container, volume, roster and identities.
            log.write_text("", encoding="utf-8")
            start()
            assert (directory / "roster.txt").read_bytes() == original
            assert call(web, "/api/v1/character", a)["character_id"] == first["character_id"]
            assert call(web, "/api/v1/character", b)["character_id"] == second["character_id"]
            assert call(web, "/api/v1/farm", a)["plots"][0]["planting"]["planting_id"] == receipt["planting_id"]
            assert call(web, "/api/v1/farm/command", a, plant) == receipt
            assert len(call(web, "/api/v1/npcs")) == 14
            stop()
            cli("stop-db")
            print("LOCAL_PILOT_COMPLETE identities=2 npcs=14 restart=ok persisted_planting=ok "
                  "replay=ok init_guard=ok stop_guard=ok")
        finally:
            if server and server.poll() is None:
                server.send_signal(signal.SIGINT)
                try:
                    server.wait(timeout=30)
                except subprocess.TimeoutExpired:
                    server.kill()
                    server.wait()
            # Only this disposable CI test cleans its own uniquely labeled resources.
            # The user-facing launcher never removes data.
            if name:
                for kind, resource in [("container", name), ("volume", name + "-data")]:
                    inspect = subprocess.run(["docker", kind, "inspect", resource],
                                             capture_output=True, text=True)
                    if inspect.returncode == 0:
                        data = json.loads(inspect.stdout)[0]
                        labels = data.get("Config", {}).get("Labels") if kind == "container" else data.get("Labels")
                        assert (labels or {}).get("org.dao.local-pilot") == manifest["id"]
                        subprocess.run(["docker", kind, "rm", resource], check=False,
                                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


if __name__ == "__main__":
    main()
