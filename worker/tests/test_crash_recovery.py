"""Abrupt process-exit tests, enabled only in a fault-injection engine build."""

import json
import os
import subprocess
import sys
import time
from pathlib import Path

import pytest
import requests


@pytest.mark.parametrize(
    "boundary",
    ["prepared", "before_publish", "after_publish", "after_delete", "after_commit"],
)
def test_real_process_restart_reconciles_files(boundary, tmp_path):
    v2 = Path(__file__).resolve().parents[2]
    binary = Path(
        os.environ.get(
            "OTTERTROVE_TEST_ENGINE",
            str(
                v2
                / "target"
                / "debug"
                / ("ottertrove-engine.exe" if os.name == "nt" else "ottertrove-engine")
            ),
        )
    )
    if not binary.exists():
        pytest.skip("Build the engine first")
    log = (tmp_path / "engine.log").open("w", encoding="utf-8")
    process = None
    token = "test-process-recovery-only"
    client = requests.Session()
    client.trust_env = False
    client.headers["Authorization"] = f"Bearer {token}"

    def start(crash=False):
        env = os.environ.copy()
        if crash:
            env["OTTERTROVE_TEST_CRASH_AFTER"] = boundary
        else:
            env.pop("OTTERTROVE_TEST_CRASH_AFTER", None)
        proc = subprocess.Popen(
            [
                str(binary),
                "serve",
                "--listen",
                "127.0.0.1:0",
                "--data-dir",
                str(tmp_path / "data"),
                "--worker-python",
                sys.executable,
                "--worker-script",
                str(Path(__file__).with_name("fixture_worker.py")),
                "--dist",
                str(v2 / "ui" / "dist"),
                "--desktop-token-stdin",
            ],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=log,
            text=True,
            encoding="utf-8",
            env=env,
        )
        proc.stdin.write(token + "\n")
        proc.stdin.close()
        ready = proc.stdout.readline()
        assert ready, f"Engine did not start; exit={proc.poll()}"
        return proc, json.loads(ready)["address"] + "/api/v1"

    def submit(url, body):
        import uuid

        response = client.post(
            url + "/jobs",
            json=body,
            headers={"Idempotency-Key": str(uuid.uuid4())},
            timeout=10,
        )
        assert response.status_code == 202, response.text
        return response.json()["job_id"]

    def wait(url, job):
        for _ in range(150):
            result = client.get(url + f"/jobs/{job}", timeout=10).json()["job"]
            if result["status"] not in ("running", "queued"):
                return result
            time.sleep(0.1)
        pytest.fail("Task timeout")

    try:
        process, url = start(crash=True)
        if not client.get(url + "/health", timeout=10).json().get("fault_injection"):
            pytest.skip(
                "Rebuild with --features fault-injection to run abrupt-exit tests"
            )
        client.post(
            url + "/auth/setup", json={"allow_local": True}, timeout=10
        ).raise_for_status()
        source, output = tmp_path / "inbox", tmp_path / "out"
        source.mkdir()
        for name in ("ABC-123-CD1.mkv", "ABC-123-CD2.mkv"):
            (source / name).write_bytes(name.encode() * 100)
        settings = client.get(url + "/settings", timeout=10).json()
        settings["settings"].update(
            sources=["avwiki"], minimum_size=0, mode="move", poster=False, fanart=False
        )
        assert (
            client.put(url + "/settings", json=settings, timeout=10).status_code == 200
        )
        work = client.post(
            url + "/work-directories",
            json={"name": "Crash test", "path": str(source)},
            timeout=10,
        ).json()
        client.post(
            url + "/media-libraries",
            json={"name": "Crash output", "path": str(output)},
            timeout=10,
        ).raise_for_status()
        assert (
            wait(url, submit(url, {"kind": "scan", "library_id": work["id"]}))[
                "status"
            ]
            == "succeeded"
        )
        media = client.get(url + "/media", timeout=10).json()["items"][0]
        assert (
            wait(url, submit(url, {"kind": "scrape", "media_ids": [media["id"]]}))[
                "status"
            ]
            == "succeeded"
        )
        plan = client.post(url + f"/media/{media['id']}/plans", timeout=10).json()
        assert (
            client.post(url + f"/plans/{plan['id']}/confirm", timeout=10).status_code
            == 200
        )
        job_id = submit(url, {"kind": "organize", "plan_id": plan["id"]})
        assert process.wait(timeout=20) == 86
        process, url = start()
        status = wait(url, job_id)
        if boundary == "after_commit":
            assert status["status"] == "succeeded", status
        else:
            assert status["status"] == "needs_attention", status
            assert (
                client.post(url + f"/jobs/{job_id}/retry", timeout=10).status_code
                == 202
            )
            assert wait(url, job_id)["status"] == "succeeded"
        assert len(list(output.rglob("*.mkv"))) == 2
        assert next(output.rglob("*CD1.mkv")).read_bytes() == b"ABC-123-CD1.mkv" * 100
        assert next(output.rglob("*CD2.mkv")).read_bytes() == b"ABC-123-CD2.mkv" * 100
        assert not list(source.iterdir())
        assert not list(output.rglob("*.part"))
    finally:
        if process and process.poll() is None:
            process.terminate()
            process.wait(timeout=10)
        log.close()
