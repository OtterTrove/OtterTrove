"""Derive build metadata from VERSION, or verify it without writing files."""

import argparse
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def sync(check=False):
    version = (ROOT / "VERSION").read_text(encoding="utf-8").strip()
    match = re.fullmatch(
        r"((?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2})"
        r"(?:-(alpha|beta|rc)\.?(0|[1-9][0-9]*))?",
        version,
    )
    if not match:
        raise SystemExit(
            "Expected X.Y.Z with optional -alphaN, -betaN or -rcN in VERSION"
        )
    number, stage, serial = match.groups()
    python_version = number
    if stage:
        python_version += {"alpha": "a", "beta": "b", "rc": "rc"}[stage] + serial

    changes = {}

    def derive(file, prefix, value=version):
        path = ROOT / file
        text = path.read_bytes().decode("utf-8")
        result, count = re.subn(
            rf'(?m)^({prefix})[^"\r\n]+', lambda m: m[1] + value, text
        )
        if count != 1:
            raise SystemExit(f"Expected one version field in {file}, found {count}")
        if result != text:
            changes[path] = result

    for file in ("Cargo.toml", "desktop/Cargo.toml"):
        derive(file, 'version = "')
    for file, package in (("Cargo.lock", "engine"), ("desktop/Cargo.lock", "desktop")):
        derive(file, rf'name = "ottertrove-{package}"\r?\nversion = "')
    derive("ui/package.json", '  "version": "')
    derive("worker/pyproject.toml", 'version = "', python_version)
    derive(
        "worker/uv.lock",
        r'name = "ottertrove-adapters"\r?\nversion = "',
        python_version,
    )
    derive("docker/compose.yml", "    image: ottertrove:")
    for file in ("contracts/openapi.json", "contracts/external.openapi.json"):
        derive(file, '    "version": "')

    if check and changes:
        files = ", ".join(str(path.relative_to(ROOT)) for path in changes)
        raise SystemExit(f"Run python tools/sync_version.py to refresh {files}")
    for path, result in changes.items():
        path.write_bytes(result.encode("utf-8"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    sync(parser.parse_args().check)
