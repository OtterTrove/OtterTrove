"""Exercise both clients with the test-only WebView2 helper. Requires Vite on port 15174."""

import json
import os
import shutil
import socket
import subprocess
import tempfile
import time
from pathlib import Path

import requests

ROOT = Path(__file__).resolve().parents[1]


def wait_for_profile_cleanup(data):
    # The UI becomes usable before WebView2 releases every filesystem handle.
    for _ in range(160):
        if not any((data / "login-sessions").glob("*")):
            return
        time.sleep(0.1)
    raise RuntimeError("Engine did not finish cleaning up the fixture WebView profile")


def run(home):
    # Everything launched here uses the fixture database and a separate WebView profile.
    exe = home / "ottertrove-engine.exe"
    shutil.copy2(ROOT / "target/release/ottertrove-engine.exe", exe)
    subprocess.run(
        [
            "dotnet",
            "build",
            "tools/login-fixture/Fixture.csproj",
            "-c",
            "Release",
            "-o",
            str(home / "source-login"),
            "-p:NuGetAudit=false",
        ],
        cwd=ROOT,
        check=True,
    )
    env = {
        k: v
        for k, v in os.environ.items()
        if not k.startswith(("OTTERTROVE_", "WEBVIEW2_"))
    }
    data = home / "data"
    proc = subprocess.Popen(
        [str(exe), "serve", "--listen", "127.0.0.1:0", "--data-dir", str(data)],
        cwd=ROOT,
        env=env,
        stdout=subprocess.PIPE,
    )
    try:
        address = json.loads(proc.stdout.readline())["address"]
        c = requests.Session()
        c.trust_env = False
        c.post(
            address + "/api/v1/auth/setup",
            json={"allow_local": True},
            headers={
                "x-ottertrove-local": "1",
                "x-ottertrove-setup-token": (data / "setup-token").read_text(),
            },
            timeout=5,
        ).raise_for_status()
        (data / "scenario").write_text("first")
        subprocess.run(
            ["node", "tools/check_source_login_clients.cjs", "browser", address],
            cwd=ROOT,
            env=env,
            check=True,
            timeout=90,
        )
        wait_for_profile_cleanup(data)
    finally:
        proc.terminate()
        proc.wait(10)
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    env.update(
        {
            "OTTERTROVE_DEV_ENGINE": str(exe),
            "OTTERTROVE_DEV_DATA_DIR": str(data),
            "WEBVIEW2_USER_DATA_FOLDER": str(home / "shell-webview"),
            "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS": f"--remote-debugging-address=127.0.0.1 --remote-debugging-port={port}",
        }
    )
    desktop = subprocess.Popen(
        [str(ROOT / "desktop/target/debug/ottertrove-desktop.exe")],
        cwd=ROOT,
        env=env,
    )
    try:
        debug = f"http://127.0.0.1:{port}"
        for _ in range(100):
            try:
                if any(
                    x["type"] == "page" and "15174" in x["url"]
                    for x in c.get(debug + "/json/list", timeout=1).json()
                ):
                    break
            except requests.RequestException:
                pass
            time.sleep(0.2)
        else:
            raise RuntimeError("Test desktop WebView did not load Vite")
        subprocess.run(
            ["node", "tools/check_source_login_clients.cjs", "desktop", debug],
            cwd=ROOT,
            env=env,
            check=True,
            timeout=90,
        )
        wait_for_profile_cleanup(data)
    finally:
        if desktop.poll() is None:
            desktop.terminate()
        desktop.wait(10)
        time.sleep(1)


if __name__ == "__main__":
    temp = tempfile.TemporaryDirectory(
        prefix="source-login-clients-", dir=os.environ["TMP"]
    )
    try:
        run(Path(temp.name))
    finally:
        # Chromium's metrics handles can remain open briefly after the host exits.
        for attempt in range(60):
            try:
                temp.cleanup()
                break
            except PermissionError:
                if attempt == 59:
                    raise
                time.sleep(0.5)
