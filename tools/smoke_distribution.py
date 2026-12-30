"""Exercise packaged binaries with a disposable catalog and a loopback-only proxy."""

import argparse
import http.cookiejar
import http.server
import json
import os
import queue
import re
import secrets
import subprocess
import tempfile
import threading
import time
import urllib.request
from pathlib import Path


class OfflineProxy(http.server.BaseHTTPRequestHandler):
    def do_CONNECT(self):
        self.server.observed.set()
        self.send_error(403, "Fixture refuses tunnels")

    def log_message(self, *_):
        pass


def main():
    arg = argparse.ArgumentParser(description=__doc__)
    entry = arg.add_mutually_exclusive_group(required=True)
    entry.add_argument("--launcher", type=Path)
    entry.add_argument("--engine", type=Path)
    arg.add_argument("--worker", type=Path)
    arg.add_argument("--dist", type=Path)
    args = arg.parse_args()
    if args.engine and not (args.worker and args.dist):
        arg.error("--engine requires --worker and --dist")
    cmd = (
        [str(args.launcher.resolve())]
        if args.launcher
        else [
            str(args.engine.resolve()),
            "serve",
            "--dist",
            str(args.dist.resolve()),
            "--worker-python",
            str(args.worker.resolve()),
            "--worker-script",
            str(args.worker.resolve()),
        ]
    )
    with (
        tempfile.TemporaryDirectory(prefix="ottertrove-distribution-") as tmp,
        http.server.ThreadingHTTPServer(("127.0.0.1", 0), OfflineProxy) as proxy,
    ):
        root = Path(tmp)
        proxy.observed = threading.Event()
        threading.Thread(target=proxy.serve_forever, daemon=True).start()
        env = {
            k: v
            for k, v in os.environ.items()
            if not k.startswith("OTTERTROVE_")
            and k not in ("PYTHONPATH", "DISPLAY", "WAYLAND_DISPLAY")
        }
        cmd.extend(
            [
                "--data-dir",
                str(root / "data"),
                "--listen",
                "127.0.0.1:0",
                "--desktop-token-stdin",
            ]
        )
        process = subprocess.Popen(
            cmd,
            env=env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
        )
        try:
            process.stdin.write((secrets.token_hex(32) + "\n").encode("ascii"))
            process.stdin.close()
            ready = queue.Queue()
            threading.Thread(
                target=lambda: ready.put(process.stdout.readline()), daemon=True
            ).start()
            address = json.loads(ready.get(timeout=30))["address"]
            client = urllib.request.build_opener(
                urllib.request.ProxyHandler({}),
                urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()),
            )
            request_headers = {
                "User-Agent": "OtterTrove-Smoke/2",
                "Accept": "application/json, */*",
            }

            def api(path, body=None, method=None, headers=None):
                req = urllib.request.Request(
                    address + "/api/v1/" + path,
                    method=method,
                    headers={
                        **request_headers,
                        "Content-Type": "application/json",
                        **(headers or {}),
                    },
                    data=None if body is None else json.dumps(body).encode(),
                )
                with client.open(req, timeout=15) as resp:
                    return json.load(resp)

            def job(body):
                key = api(
                    "jobs", body, headers={"Idempotency-Key": secrets.token_hex(16)}
                )["job_id"]
                deadline = time.monotonic() + 40
                while time.monotonic() < deadline:
                    info = api("jobs/" + key)
                    if info["job"]["status"] not in ("queued", "running"):
                        return info
                    time.sleep(0.15)
                raise TimeoutError("Packaged engine job did not finish")

            health = api("health")
            assert not health["fault_injection"]
            if health["platform"] == "linux":
                assert not health["native_picker"]
            document = urllib.request.Request(
                address,
                headers={
                    **request_headers,
                    "Accept": "text/html",
                    "Accept-Encoding": "identity",
                },
            )
            with client.open(document, timeout=10) as resp:
                entrypoint = re.search(
                    rb'<script type="module"[^>]* src="(/assets/[^"]+\.js)"',
                    resp.read(),
                )
                assert entrypoint, "The served HTML lacks a JavaScript entrypoint"
            asset = urllib.request.Request(
                address + entrypoint[1].decode("ascii"), headers=request_headers
            )
            with client.open(asset, timeout=10) as js:
                assert "javascript" in js.headers["Content-Type"] and js.read(32)

            password = secrets.token_hex(16)
            api(
                "auth/setup",
                {"password": password},
                headers={
                    "x-ottertrove-setup-token": (root / "data/setup-token")
                    .read_text()
                    .strip()
                },
            )
            api("auth/login", {"password": password})
            config = api("settings")
            config["settings"].update(
                proxy="http://127.0.0.1:" + str(proxy.server_port),
                minimum_size=0,
                retries=0,
            )
            api("settings", config, "PUT")
            src = root / "in"
            src.mkdir()
            (src / "DEMO-001.mp4").write_bytes(b"fixture")
            output = root / "out"
            work = api("work-directories", {"name": "Smoke", "path": str(src)})
            assert not output.exists()
            library = api("media-libraries", {"name": "Smoke output", "path": str(output)})
            assert output.is_dir() and library["is_default"]
            scan = job({"kind": "scan", "library_id": work["id"]})
            assert scan["job"]["status"] == "succeeded"
            assert any(
                step["name"] == "scan:discover" and step["detail"]["candidates"] == 1
                for step in scan["steps"]
            )
            assert api("media?q=DEMO-001")["total"] == 1
            probe = job({"kind": "probe", "source": "airav", "identifier": "DEMO-001"})
            result = probe["job"]["result"]
            assert proxy.observed.is_set() and result["status"] == "network_error", (
                result["status"]
            )
            source = next(
                item for item in api("sources")["items"] if item["id"] == "airav"
            )
            assert source["error"] == result["error"] and source["observed_at"] > 0
            api("shutdown", {})
            assert process.wait(timeout=25) == 0
            print(
                health["platform"],
                "release SPA, headless capability, login, path preview, scan, filter, frozen worker, source result and shutdown passed",
            )
        finally:
            proxy.shutdown()
            if process.poll() is None:
                process.kill()
                process.wait()
            process.stdout.close()


if __name__ == "__main__":
    main()
