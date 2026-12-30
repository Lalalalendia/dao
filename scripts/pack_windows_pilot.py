"""Build an explicit, credential-free Windows local pilot bundle."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[1]
FILES = {
    "dao-web.exe": "target/release/dao-web.exe",
    "dao-pilot.cmd": "scripts/windows/dao-pilot.cmd",
    "scripts/local_pilot.py": "scripts/local_pilot.py",
    "README.md": "docs/windows-pilot.md",
    "human-playtest.md": "docs/human-playtest.md",
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=ROOT / "target/windows-pilot")
    args = parser.parse_args()
    sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    if not re.fullmatch(r"[a-f0-9]{40}", sha):
        raise SystemExit("Cannot identify source revision")
    out = args.out.resolve()
    # Do not overwrite any existing folder, or collect a working pilot state.
    out.mkdir(parents=True, exist_ok=False)
    hashes = {}
    for dest, source in FILES.items():
        path = out / dest
        path.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ROOT / source, path)
        hashes[dest] = hashlib.sha256(path.read_bytes()).hexdigest()
    (out / "BUILD.json").write_text(json.dumps({
        "commit": sha,
        "platform": "windows-x86_64",
        "profile": "release",
        "files_sha256": hashes,
    }, indent=2) + "\n", encoding="utf-8")
    print("WINDOWS_PILOT_PACKAGED commit=" + sha + " files=" + str(len(hashes)+1))


if __name__ == "__main__":
    main()
