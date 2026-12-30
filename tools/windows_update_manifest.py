"""Build the per-release Tauri manifest from the signed Windows installer."""

import argparse
import base64
import binascii
import json
import re
from pathlib import Path


def generate(version: str, repo: str, bundle: Path) -> Path:
    if not re.fullmatch(
        r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}"
        r"(?:-(?:alpha|beta|rc)\.?(?:0|[1-9][0-9]*))?",
        version,
    ):
        raise ValueError("Invalid release version")
    if not re.fullmatch(r"[A-Za-z0-9-]+/[A-Za-z0-9_.-]+", repo):
        raise ValueError("Invalid GitHub repository")

    installer = f"OtterTrove_{version}_x64-setup.exe"
    if (bundle / installer).stat().st_size == 0:
        raise ValueError("Empty Windows installer")
    signature = (bundle / f"{installer}.sig").read_text(encoding="ascii").strip()
    try:
        lines = base64.b64decode(signature, validate=True).decode("utf-8").splitlines()
    except (UnicodeError, binascii.Error) as exc:
        raise ValueError("Invalid Tauri signature format") from exc
    if (
        len(lines) != 4
        or not lines[2].startswith("trusted comment: ")
        or f"version:{version}" not in lines[2].split("\t")[1:]
    ):
        raise ValueError("Tauri signature is missing the expected release version")

    manifest = bundle / "latest.json"
    data = {
        "version": version,
        "platforms": {
            "windows-x86_64": {
                "url": f"https://github.com/{repo}/releases/download/v{version}/{installer}",
                "signature": signature,
            }
        },
    }
    manifest.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
    return manifest


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version")
    parser.add_argument("repo")
    parser.add_argument("bundle", type=Path)
    args = parser.parse_args()
    generate(args.version, args.repo, args.bundle)
