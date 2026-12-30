"""Run two genuine WebView2 login flows with an entirely local synthetic website."""

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import uuid
from pathlib import Path

import requests
from login_fixture_https import worker_site

ROOT = Path(__file__).resolve().parents[1]


def run(engine, native):
    with tempfile.TemporaryDirectory(
        prefix="source-login-", dir=os.environ["TMP"]
    ) as tmp:
        home = Path(tmp)
        exe = home / engine.name
        shutil.copy2(engine, exe)
        subprocess.run(
            [
                "dotnet",
                "build",
                str(ROOT / "tools/login-fixture/Fixture.csproj"),
                "-c",
                "Release",
                "-o",
                str(home / "source-login"),
                "-p:NuGetAudit=false",
            ],
            check=True,
        )
        data = home / "data"
        env = {k: v for k, v in os.environ.items() if not k.startswith("OTTERTROVE_")}
        site = worker_site(home, ROOT)
        cert, script = site.__enter__()
        p = subprocess.Popen(
            [
                str(exe),
                "serve",
                "--listen",
                "127.0.0.1:0",
                "--data-dir",
                str(data),
                "--worker-python",
                sys.executable,
                "--worker-script",
                str(script),
                *(["--desktop-token-stdin"] if native else []),
            ],
            cwd=ROOT,
            env=env,
            stdout=subprocess.PIPE,
            stdin=subprocess.PIPE if native else subprocess.DEVNULL,
        )
        try:
            if native:
                p.stdin.write(b"isolated-native-test\n")
                p.stdin.close()
            client = requests.Session()
            client.trust_env = False
            client.headers["x-ottertrove-local"] = "1"
            if native:
                client.headers["Authorization"] = "Bearer isolated-native-test"
            url = json.loads(p.stdout.readline())["address"] + "/api/v1"

            def api(method, path, **kw):
                return client.request(method, url + path, timeout=12, **kw)

            api(
                "POST",
                "/auth/setup",
                json=(
                    {"allow_local": False, "password": "isolated-test-password"}
                    if native
                    else {"allow_local": True}
                ),
                headers={
                    "x-ottertrove-setup-token": (data / "setup-token").read_text()
                },
            ).raise_for_status()
            if native:
                signed = api(
                    "POST", "/auth/login", json={"password": "isolated-test-password"}
                )
                signed.raise_for_status()
                client.headers.update(
                    {
                        "x-ottertrove-native": "isolated-native-test",
                        "Authorization": "Bearer " + signed.json()["session"],
                    }
                )
            config = api("GET", "/settings").json()
            config["settings"]["ca_bundle"] = str(cert)
            api("PUT", "/settings", json=config).raise_for_status()

            def source():
                return next(
                    s
                    for s in api("GET", "/sources").json()["items"]
                    if s["id"] == "javdb"
                )

            def wait(state):
                for _ in range(180):
                    actual = source()["login_state"]
                    if actual == state:
                        return
                    if actual == "failed":
                        break
                    time.sleep(0.25)
                raise RuntimeError(
                    f"expected {state}, got {actual}, assertions={(data / 'assertions').read_text() if (data / 'assertions').exists() else 'none'}"
                )

            def probe(expected):
                job = api(
                    "POST",
                    "/jobs",
                    json={"kind": "probe", "source": "javdb", "identifier": "IPX-177"},
                    headers={"idempotency-key": uuid.uuid4().hex},
                )
                job.raise_for_status()
                for _ in range(200):
                    status = api("GET", "/jobs/" + job.json()["job_id"]).json()["job"][
                        "status"
                    ]
                    if status not in ("queued", "running"):
                        break
                    time.sleep(0.1)
                s = source()
                assert s["status"] == expected, (status, s["status"], s["error"])
                if expected == "challenge_required":
                    assert "403" in s["error"]

            probe("authentication_required")
            old_observed = source()["observed_at"]
            path = "/sources/javdb/login"
            assert source()["login_available"]
            assert api(
                "POST", path, headers={"Forwarded": "for=remote"}
            ).status_code in (401, 403)
            assert api("POST", "/sources/javdbapi/login").status_code == 400
            saved = None
            for mode in ["first", "second", "wait"]:
                (data / "scenario").write_text(mode)
                api("POST", path).raise_for_status()
                if mode == "wait":
                    wait("open")
                    assert api("POST", path).status_code == 409
                    api("DELETE", path).raise_for_status()
                    wait("cancelled")
                    assert saved == (data / "secrets/javdb.json").read_bytes()
                else:
                    wait("saved")
                    status = source()
                    assert (
                        status["credentials_saved_at"]
                        and status["observed_at"] == old_observed
                    )
                    saved = (data / "secrets/javdb.json").read_bytes()
                    assert (
                        b"dpapi" in saved
                        and b"_jdb_session" not in saved
                        and b"fixture" not in saved
                    )
            probe("ok")
            (home / "challenge").touch()
            probe("challenge_required")
            (home / "challenge").unlink()
            assert source()["credentials_saved_at"]
            api("DELETE", "/sources/javdb/credentials").raise_for_status()
            assert not source()["credentials_saved_at"]
            for _ in range(120):
                if not list((data / "login-sessions").iterdir()):
                    break
                time.sleep(0.1)
            assert not list((data / "login-sessions").iterdir())
            trace = (data / "assertions").read_text()
            assert (
                "FAIL" not in trace
                and trace.count("challenge refused") == 2
                and trace.count("third party capture disabled") == 2
            )
            print(
                ("Desktop bearer" if native else "Local browser"),
                "PASS",
                trace.splitlines()[1],
            )
        finally:
            p.terminate()
            p.wait(10)
            site.__exit__(None, None, None)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--engine", type=Path, default=ROOT / "target/release/ottertrove-engine.exe"
    )
    args = parser.parse_args()
    for native in [False, True]:
        run(args.engine.resolve(), native)
