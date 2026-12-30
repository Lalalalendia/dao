"""Test the actual Windows package without starting Docker or changing a pilot."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
BUNDLE = ROOT / "target/windows-pilot"
EXPECTED = {"dao-web.exe", "dao-pilot.cmd", "scripts/local_pilot.py",
            "README.md", "human-playtest.md"}


def main():
    assert os.name == "nt"
    manifest = json.loads((BUNDLE / "BUILD.json").read_text(encoding="utf-8"))
    assert manifest["platform"] == "windows-x86_64"
    assert manifest["commit"] == subprocess.check_output(
        ["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    assert set(manifest["files_sha256"]) == EXPECTED
    assert {p.relative_to(BUNDLE).as_posix() for p in BUNDLE.rglob("*")
            if p.is_file()} == EXPECTED | {"BUILD.json"}
    for path, digest in manifest["files_sha256"].items():
        assert hashlib.sha256((BUNDLE / path).read_bytes()).hexdigest() == digest
    with tempfile.TemporaryDirectory(prefix="dao windows ") as temp:
        base = Path(temp)
        target = base / "extracted bundle"
        profile = base / "fake profile"
        profile.mkdir()
        shutil.copytree(BUNDLE, target)
        env = {k: v for k, v in os.environ.items() if not k.startswith("DAO_")}
        env["LOCALAPPDATA"] = str(profile)
        # Exercise cmd wrappers with spaces in both paths and outside the repo.
        for args in ("--help", "init --help", "run --help", "status --help", "stop-db --help"):
            result = subprocess.run(["cmd.exe", "/d", "/s", "/c",
                                     f'""{target / "dao-pilot.cmd"}" {args}"'],
                                    cwd=base, env=env, text=True, capture_output=True,
                                    timeout=30)
            assert result.returncode == 0, (args, result.returncode)
            assert "usage:" in result.stdout.lower(), args
        # The real PE must load and refuse missing configuration before any DB access.
        r = subprocess.run([str(target / "dao-web.exe")], cwd=base, env=env,
                           text=True, capture_output=True, timeout=15)
        assert r.returncode != 0 and "DAO_DATABASE_URL required" in r.stderr
        assert not (profile / "DAO").exists(), "Help must not create persistent state"
    print("WINDOWS_PILOT_COMPLETE native_exe=ok hashes=ok help=ok isolated_paths=ok")


if __name__ == "__main__":
    main()
