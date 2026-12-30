"""Build a self-contained Windows distribution."""

import argparse
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def run(*args, cwd=ROOT):
    subprocess.run(args, cwd=cwd, check=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--debug", action="store_true")
    parser.add_argument("--worker-only", action="store_true")
    parser.add_argument("--signed", action="store_true")
    parser.add_argument("--updater-public-key")
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--updater-endpoint")
    source.add_argument("--github-releases", action="store_true")
    args = parser.parse_args()
    if args.signed and (
        not args.updater_public_key
        or not os.environ.get("TAURI_SIGNING_PRIVATE_KEY")
    ):
        parser.error("--signed requires --updater-public-key and TAURI_SIGNING_PRIVATE_KEY")
    run(sys.executable, "tools/sync_version.py", "--check")
    run("uv", "sync", "--project", "worker", "--frozen", "--extra", "ai")
    run(
        "uv",
        "run",
        "--project",
        "worker",
        "--frozen",
        "--extra",
        "ai",
        "pyinstaller",
        "--noconfirm",
        "--distpath",
        str(ROOT / ".local" / "bundles"),
        "--workpath",
        str(ROOT / ".local" / "pyinstaller"),
        str(ROOT / "worker" / "worker.spec"),
    )
    resource = ROOT / "desktop" / "resources" / "ottertrove"
    resource.mkdir(parents=True, exist_ok=True)
    bundle = ROOT / ".local" / "bundles" / "ottertrove-worker"
    run(
        "uv",
        "run",
        "--project",
        "worker",
        "--frozen",
        "--extra",
        "ai",
        "python",
        str(ROOT / "tools" / "verify_worker_bundle.py"),
        str(bundle / "ottertrove-worker.exe"),
        "--output",
        str(ROOT / ".local" / "worker-bundle-validation.json"),
    )
    shutil.copytree(bundle, resource / "worker", dirs_exist_ok=True)
    if args.worker_only:
        return
    run("cargo", "build", "--locked", *([] if args.debug else ["--release"]))
    profile = "debug" if args.debug else "release"
    helper = ROOT / "target" / profile / "source-login"
    run(
        "dotnet",
        "build",
        str(ROOT / "native/source-login/SourceLogin.csproj"),
        "-c",
        "Release",
        "-o",
        str(helper),
    )
    shutil.copytree(
        helper,
        resource / "source-login",
        dirs_exist_ok=True,
    )
    shutil.copy2(
        ROOT / "target" / profile / "ottertrove-engine.exe",
        resource / "ottertrove-engine.exe",
    )
    run("pnpm.cmd", "install", "--frozen-lockfile", cwd=ROOT / "ui")
    command = [
        str(ROOT / "ui" / "node_modules" / ".bin" / "tauri.cmd"),
        "build",
        "--config",
        "tauri.conf.json",
    ]
    if args.debug:
        command.append("--debug")
    if args.signed:
        override = ROOT / ".local" / "signed-build.json"
        override.write_text(
            json.dumps(
                {
                    "bundle": {"createUpdaterArtifacts": True},
                    "plugins": {
                        "updater": {
                            "pubkey": args.updater_public_key,
                            "endpoints": [args.updater_endpoint] if args.updater_endpoint else [],
                            "githubReleases": args.github_releases,
                            "requireSignedVersion": args.github_releases,
                        }
                    },
                }
            ),
            encoding="utf-8",
        )
        command += ["--config", str(override)]
    run(*command, cwd=ROOT / "desktop")


if __name__ == "__main__":
    main()
