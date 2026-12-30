#!/usr/bin/env python3
"""Persistent, loopback-only DAO human pilot. Never accepts an external DB URL."""
import argparse
from contextlib import contextmanager
import http.client
import json
import os
from pathlib import Path
import re
import secrets
import socket
import stat
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
LABEL = "org.dao.local-pilot"
IMAGE = "postgres:16"
DB = "dao_local_playtest"
USER = "dao_pilot"
PGDATA = "/var/lib/postgresql/data"


class PilotError(Exception):
    pass


def require(ok, message):
    if not ok:
        raise PilotError(message)


def private_file(path, content):
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "w", encoding="ascii", newline="\n") as f:
        f.write(content)


def read_private(path):
    info = path.lstat()
    require(stat.S_ISREG(info.st_mode), f"Not a regular pilot file: {path.name}")
    if os.name == "posix":
        require(info.st_uid == os.getuid() and not info.st_mode & 0o077,
                f"Private permissions required: {path.name} (chmod 600)")
    return path.read_text(encoding="ascii")


def clean_env():
    return {k: v for k, v in os.environ.items()
            if not k.startswith(("DAO_", "COMPOSE_"))}


class Docker:
    def __init__(self):
        # Do not let a remote daemon silently host the pilot.
        require(not os.environ.get("DOCKER_HOST") and not os.environ.get("DOCKER_CONTEXT"),
                "Unset DOCKER_HOST and DOCKER_CONTEXT; use a local Docker context.")
        self.context = self._call(["context", "show"]).strip()
        require(bool(self.context), "Docker context unavailable.")
        host = self._call(["context", "inspect", self.context,
                           "--format", "{{.Endpoints.docker.Host}}"]).strip()
        require(host.startswith(("unix://", "npipe://")), "Only a local Docker socket is supported.")

    @staticmethod
    def _call(args, timeout=60):
        try:
            r = subprocess.run(["docker", *args], env=clean_env(), text=True,
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                               timeout=timeout, check=False)
        except (OSError, subprocess.TimeoutExpired) as e:
            raise PilotError(f"Docker {args[0]} unavailable or timed out.") from e
        # The daemon response may contain local credentials; never echo it.
        require(r.returncode == 0, f"Docker {args[0]} failed. Check local Docker and port availability.")
        return r.stdout

    def call(self, *args, timeout=60):
        return self._call(["--context", self.context, *args], timeout)

    def verify(self, state):
        require(state["context"] == self.context, "Different Docker context; refusing to attach.")
        c = json.loads(self.call("container", "inspect", state["name"]))[0]
        v = json.loads(self.call("volume", "inspect", state["volume"]))[0]
        require(c["Config"]["Labels"].get(LABEL) == state["id"] and
                (v.get("Labels") or {}).get(LABEL) == state["id"],
                "Docker resources do not belong to this pilot.")
        require(c["Config"]["Image"] == IMAGE and
                any(m["Type"] == "volume" and m["Name"] == state["volume"] and
                    m["Destination"] == PGDATA and m["RW"] for m in c["Mounts"]),
                "Unexpected image or database volume.")
        bindings = c["HostConfig"]["PortBindings"]
        require(bindings == {"5432/tcp": [{"HostIp": "127.0.0.1",
                                            "HostPort": str(state["db_port"])}]},
                "Unexpected database port binding.")
        require(c["HostConfig"]["NetworkMode"] != "host", "Host networking is forbidden.")
        env = dict(row.split("=", 1) for row in c["Config"]["Env"] if "=" in row)
        require(env.get("POSTGRES_DB") == DB and env.get("POSTGRES_USER") == USER and
                secrets.compare_digest(env.get("POSTGRES_PASSWORD", ""), state["password"]),
                "Database credentials do not match pilot state.")
        return c


def load(directory):
    require(directory.is_dir() and not directory.is_symlink(), "Pilot state is missing or not a directory.")
    if os.name == "posix":
        info = directory.stat()
        require(info.st_uid == os.getuid() and not info.st_mode & 0o077,
                "Pilot directory must be private (chmod 700).")
    s = json.loads(read_private(directory / "state.json"))
    require(set(s) == {"id", "context", "db_port", "web_port", "players"},
            "Invalid pilot manifest.")
    require(isinstance(s["id"], str) and re.fullmatch(r"[a-f0-9]{16}", s["id"]),
            "Invalid pilot identity.")
    for p in ("db_port", "web_port"):
        require(type(s[p]) is int and 1024 <= s[p] <= 65535, "Invalid pilot port.")
    require(s["db_port"] != s["web_port"] and type(s["players"]) is int and
            2 <= s["players"] <= 5, "Invalid pilot configuration.")
    s["name"] = "dao-pilot-" + s["id"]
    s["volume"] = s["name"] + "-data"
    rows = read_private(directory / "postgres.env").splitlines()
    require(len(rows) == 3 and rows[0] == "POSTGRES_USER=" + USER and
            rows[1] == "POSTGRES_DB=" + DB and rows[2].startswith("POSTGRES_PASSWORD="),
            "Invalid database credential file.")
    s["password"] = rows[2].split("=", 1)[1]
    require(re.fullmatch(r"[a-f0-9]{64}", s["password"]), "Invalid database password.")
    roster = [line.split() for line in read_private(directory / "roster.txt").splitlines()]
    require(len(roster) == s["players"] and all(len(r) == 2 for r in roster),
            "Invalid pilot roster.")
    require([r[0] for r in roster] == [f"player-{i:02d}" for i in range(1, s["players"] + 1)]
            and all(re.fullmatch(r"[a-f0-9]{64}", r[1]) for r in roster)
            and len({r[1] for r in roster}) == len(roster), "Invalid pilot roster.")
    return s


def init(args):
    directory = args.state
    require(not directory.exists(), "Pilot state already exists; use run, never reinitialize.")
    require(args.db_port != args.web_port, "Database and web ports must differ.")
    docker = Docker()
    directory.mkdir(mode=0o700, parents=True, exist_ok=False)
    identity = secrets.token_hex(8)
    state = dict(id=identity, context=docker.context, db_port=args.db_port,
                 web_port=args.web_port, players=args.players)
    private_file(directory / "state.json", json.dumps(state, indent=2) + "\n")
    private_file(directory / "postgres.env", f"POSTGRES_USER={USER}\nPOSTGRES_DB={DB}\n"
                 f"POSTGRES_PASSWORD={secrets.token_hex(32)}\n")
    private_file(directory / "roster.txt", "".join(
        f"player-{i:02d} {secrets.token_hex(32)}\n" for i in range(1, args.players + 1)))
    s = load(directory)
    # No drop, remove, prune, overwrite or adoption of an existing DB.
    docker.call("volume", "create", "--label", f"{LABEL}={identity}", s["volume"])
    docker.call("create", "--name", s["name"], "--label", f"{LABEL}={identity}",
                "--env-file", str(directory / "postgres.env"),
                "--publish", f"127.0.0.1:{s['db_port']}:5432",
                "--mount", f"type=volume,source={s['volume']},target={PGDATA}",
                IMAGE, timeout=300)
    docker.verify(s)
    print(f"Pilot initialized: {s['players']} identities, dedicated PostgreSQL volume.", flush=True)
    print(f"Read individual tokens locally in {directory / 'roster.txt'}; never share the full file.", flush=True)


@contextmanager
def exclusive(directory):
    path = directory / "running.lock"
    try:
        private_file(path, str(os.getpid()) + "\n")
    except FileExistsError as e:
        raise PilotError("Pilot lock exists. Stop the active launcher; inspect stale locks manually.") from e
    try:
        yield
    finally:
        path.unlink()


def wait_database(docker, s):
    deadline = time.monotonic() + 90
    while time.monotonic() < deadline:
        try:
            docker.call("exec", s["name"], "pg_isready", "-h", "127.0.0.1",
                        "-U", USER, "-d", DB, timeout=5)
            return
        except PilotError:
            time.sleep(0.5)
    raise PilotError("Dedicated PostgreSQL did not become ready.")


def ready(port):
    c = http.client.HTTPConnection("127.0.0.1", port, timeout=2)
    try:
        c.request("GET", "/readyz")
        r = c.getresponse()
        r.read()
        return r.status == 200
    except (OSError, http.client.HTTPException):
        return False
    finally:
        c.close()


def stop_child(child):
    if child.poll() is None:
        child.terminate()
        try:
            child.wait(timeout=10)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait()


def run(args):
    s = load(args.state)
    docker = Docker()
    with exclusive(args.state):
        container = docker.verify(s)
        # Bind test prevents knowingly starting a second server on this port.
        with socket.socket() as sock:
            try:
                sock.bind(("127.0.0.1", s["web_port"]))
            except OSError as e:
                raise PilotError("Pilot web port already occupied.") from e
        if args.binary:
            binary = args.binary.resolve(strict=True)
        else:
            subprocess.run(["cargo", "build", "--release", "--locked", "-p", "dao-web"],
                           cwd=ROOT, env=clean_env(), check=True)
            binary = ROOT / "target" / "release" / ("dao-web.exe" if os.name == "nt" else "dao-web")
        require(binary.is_file(), "DAO web binary not found.")
        if not container["State"]["Running"]:
            docker.call("start", s["name"])
        docker.verify(s)
        wait_database(docker, s)
        env = clean_env()
        env.update(DAO_DATABASE_URL=f"postgresql://{USER}:{s['password']}@127.0.0.1:{s['db_port']}/{DB}",
                   DAO_DEV_ROSTER_FILE=str(args.state / "roster.txt"),
                   DAO_PORT=str(s["web_port"]), DAO_NPC_ENABLED="1", DAO_DISASTER_ENABLED="1")
        print("Starting local DAO with NPCs and disasters; no clock override.", flush=True)
        child = subprocess.Popen([str(binary)], cwd=ROOT, env=env)
        try:
            deadline = time.monotonic() + 90
            while time.monotonic() < deadline:
                require(child.poll() is None, "DAO exited before readiness.")
                if ready(s["web_port"]):
                    break
                time.sleep(0.25)
            else:
                raise PilotError("DAO did not become ready.")
            print(f"PILOT_READY http://127.0.0.1:{s['web_port']}/ (Ctrl+C stops the web server)", flush=True)
            require(child.wait() == 0, "DAO web server exited with an error.")
        except KeyboardInterrupt:
            print("Stopping web server; PostgreSQL and game state are preserved.", flush=True)
        finally:
            stop_child(child)


def status(args):
    s = load(args.state)
    c = Docker().verify(s)
    print(f"Pilot {s['id']}: PostgreSQL {'running' if c['State']['Running'] else 'stopped'}, "
          f"{s['players']} identities, web http://127.0.0.1:{s['web_port']}/, "
          f"launcher lock {'present' if (args.state / 'running.lock').exists() else 'absent'}.")


def stop_db(args):
    s = load(args.state)
    docker = Docker()
    with exclusive(args.state):
        c = docker.verify(s)
        if c["State"]["Running"]:
            docker.call("stop", s["name"], timeout=60)
        print("PostgreSQL stopped. Container, volume, tokens and game state retained.", flush=True)


def port(value):
    p = int(value)
    if not 1024 <= p <= 65535:
        raise argparse.ArgumentTypeError("Port must be 1024..65535")
    return p


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--state", type=Path, default=ROOT / ".dao-pilot")
    sub = parser.add_subparsers(dest="command", required=True)
    setup = sub.add_parser("init")
    setup.add_argument("--players", type=int, choices=range(2, 6), default=3)
    setup.add_argument("--db-port", type=port, default=55432)
    setup.add_argument("--web-port", type=port, default=8080)
    launch = sub.add_parser("run")
    launch.add_argument("--binary", type=Path)
    sub.add_parser("status")
    sub.add_parser("stop-db")
    args = parser.parse_args()
    args.state = args.state.absolute()
    try:
        {"init": init, "run": run, "status": status, "stop-db": stop_db}[args.command](args)
    except (PilotError, OSError, ValueError, subprocess.CalledProcessError) as e:
        # Keep raw exception data (including environment or JSON) out of logs.
        print(str(e) if isinstance(e, PilotError) else "Pilot operation failed; check the local setup.",
              file=sys.stderr)
        return 1
    except KeyboardInterrupt:
        return 130
    return 0


if __name__ == "__main__":
    sys.exit(main())
