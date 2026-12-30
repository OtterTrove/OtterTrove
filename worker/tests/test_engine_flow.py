"""Exercise the real engine, database, process protocol, parser and filesystem."""

import json
import os
import subprocess
import sys
import time
import xml.etree.ElementTree as ET
from pathlib import Path

import pytest
import requests


@pytest.fixture
def engine(tmp_path, request):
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
        pytest.skip("Build ottertrove-engine before running process integration tests")
    log = (tmp_path / "engine.log").open("w", encoding="utf-8")
    native = getattr(request, "param", None) == "native"
    process = subprocess.Popen(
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
            str(
                Path(__file__).with_name(
                    "cid_fixture_worker.py"
                    if getattr(request, "param", None) == "cid"
                    else "fixture_worker.py"
                )
            ),
            "--dist",
            str(v2 / "ui" / "dist"),
            *(["--desktop-token-stdin"] if native else []),
        ],
        stdin=subprocess.PIPE if native else subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=log,
        text=True,
        encoding="utf-8",
    )
    try:
        if native:
            process.stdin.write("native-test\n")
            process.stdin.close()
        ready = json.loads(process.stdout.readline())
        client = requests.Session()
        client.trust_env = False
        url = ready["address"] + "/api/v1"
        if getattr(request, "param", None) in {"fresh", "native"}:
            yield client, url, tmp_path
            return
        setup = (tmp_path / "data" / "setup-token").read_text()
        response = client.post(
            url + "/auth/setup",
            headers={"x-ottertrove-setup-token": setup},
            json={"password": "integration-test-password"},
            timeout=10,
        )
        assert response.status_code == 200, response.text
        assert (
            client.post(
                url + "/auth/login",
                json={"password": "integration-test-password"},
                timeout=10,
            ).status_code
            == 200
        )
        yield client, url, tmp_path
    finally:
        process.terminate()
        process.wait(timeout=20)
        log.close()


def test_certificate_setting_and_proxy_preview(engine):
    client, url, _ = engine
    assert (
        client.post(
            url + "/settings/pick-ca",
            headers={"x-ottertrove-local": "1", "Forwarded": "for=127.0.0.1"},
            timeout=10,
        ).status_code
        == 403
    )
    settings_url = url + "/settings"
    proxy_url = settings_url + "/test-proxy"

    def get_settings():
        response = client.get(settings_url, timeout=10)
        response.raise_for_status()
        return response.json()

    def proxy_ok(**draft):
        response = client.post(
            proxy_url, json={"proxy": "http://127.0.0.1:9999", **draft}, timeout=10
        )
        response.raise_for_status()
        return response.json()["ok"]

    version = get_settings()
    assert version["settings"]["disable_tls_verification"] is False
    assert proxy_ok() is False
    assert proxy_ok(disable_tls_verification=True) is True
    assert proxy_ok(ca_bundle=requests.certs.where()) is True
    assert get_settings() == version
    version["settings"]["ca_bundle"] = "relative-ca.pem"
    invalid = client.put(settings_url, json=version, timeout=10)
    assert invalid.status_code == 422
    version["settings"]["ca_bundle"] = requests.certs.where()

    for disabled in (True, False):
        version["settings"]["disable_tls_verification"] = disabled
        saved = client.put(settings_url, json=version, timeout=10)
        saved.raise_for_status()
        version = get_settings()
        assert version["settings"]["disable_tls_verification"] is disabled
        assert version["settings"]["ca_bundle"] == requests.certs.where()


def test_translation_keys_are_write_only_and_scoped_by_engine(engine):
    client, url, root = engine
    path = url + "/settings/translation-credential/"
    key = "isolated-translation-key"
    assert requests.get(path + "openai", timeout=10).status_code == 401
    assert client.get(path + "openai", timeout=10).json() == {"configured": False}
    assert (
        client.put(path + "openai", json={"key": "a\nb"}, timeout=10).status_code == 400
    )
    saved = client.put(path + "openai", json={"key": key}, timeout=10)
    assert saved.json() == {"configured": True}
    assert client.get(path + "claude", timeout=10).json() == {"configured": False}
    assert client.get(path + "google", timeout=10).status_code == 400
    for route in (
        "/settings",
        "/diagnostics",
        "/settings/translation-credential/openai",
    ):
        response = client.get(url + route, timeout=10)
        response.raise_for_status()
        assert key not in response.text
    stored = root / "data" / "secrets" / "translation" / "openai.json"
    assert stored.is_file()
    if os.name == "nt":
        assert key not in stored.read_text(encoding="utf-8")
    else:
        assert stored.stat().st_mode & 0o777 == 0o600
    assert client.delete(path + "openai", timeout=10).json() == {"configured": False}
    assert not stored.exists()


def wait(client, url, job_id):
    for _ in range(150):
        response = client.get(url + f"/jobs/{job_id}", timeout=10)
        response.raise_for_status()
        job = response.json()["job"]
        if job["status"] not in ("queued", "running"):
            return job
        time.sleep(0.1)
    pytest.fail("Task did not complete within 15 seconds")


def test_independent_work_directories_output_routing_and_library_index(engine):
    client, url, root = engine

    def call(method, path, body=None, status=200):
        response = client.request(method, url + path, json=body, timeout=10)
        assert response.status_code == status, response.text
        return response.json() if response.content else None

    sources = [root / f"inbox-{index}" for index in range(3)]
    for index, path in enumerate(sources, 1):
        path.mkdir()
        (path / f"ABC-10{index}.mkv").write_bytes(b"synthetic")
    work = [call("POST", "/work-directories", {"path": str(path)}) for path in sources]
    assert len(call("GET", "/work-directories")) == 3
    assert call("GET", "/media-libraries") == []

    first = sources[0] / "first"
    imported = first / "Legacy"
    imported.mkdir(parents=True)
    (imported / "XYZ-222-CD1.mkv").write_bytes(b"first part")
    (imported / "XYZ-222-CD2.mkv").write_bytes(b"second part")
    (imported / "movie.nfo").write_text(
        "<movie><title>片库影片</title><originaltitle>Original</originaltitle>"
        '<uniqueid type="num">XYZ-222</uniqueid><year>2025</year></movie>',
        encoding="utf-8",
    )
    (imported / "poster.jpg").write_bytes(b"\xff\xd8\xff" + b"fixture")
    lib1 = call("POST", "/media-libraries", {"path": str(first), "name": "主库"})
    second = root / "second"
    lib2 = call("POST", "/media-libraries", {"path": str(second), "name": "副库"})
    assert lib1["is_default"] and not lib2["is_default"]
    assert (
        submit(client, url, {"kind": "index_library", "media_library_id": lib1["id"]})[
            "status"
        ]
        == "succeeded"
    )
    imported_movies = call("GET", "/library-movies?q=Original")["items"]
    assert len(imported_movies) == 1
    movie = imported_movies[0]
    assert movie["video_count"] == 2
    detail = call("GET", f"/library-movies/{movie['id']}")
    assert [file["disc"] for file in detail["files"]] == [1, 2]
    assert "<title>片库影片</title>" in detail["nfo"]
    response = client.get(url + f"/library-movies/{movie['id']}/poster", timeout=10)
    assert (
        response.status_code == 200 and response.headers["Content-Type"] == "image/jpeg"
    )

    call("PUT", f"/media-libraries/{lib2['id']}/default", status=204)
    config = call("GET", "/settings")
    settings = config["settings"]
    settings.update(minimum_size=0, poster=False, fanart=False, nfo=False)
    external = root / "external"
    settings["output_rules"] = [
        {
            "name": "标签命中",
            "enabled": True,
            "mode": "all",
            "path": str(external),
            "conditions": [
                {"field": "tag", "value": "Extra"},
                {"field": "year", "value": "2025"},
            ],
        },
        {
            "name": "发行匹配",
            "enabled": True,
            "mode": "any",
            "path": str(first),
            "conditions": [{"field": "publisher", "value": "Sample Publisher"}],
        },
    ]
    call("PUT", "/settings", config)

    for row in work:
        assert (
            submit(client, url, {"kind": "scan", "library_id": row["id"]})["status"]
            == "succeeded"
        )
    items = call("GET", "/media")["items"]
    assert {item["identifier"] for item in items} == {"ABC-101", "ABC-102", "ABC-103"}

    def plan_for(identifier, fields):
        item = next(item for item in items if item["identifier"] == identifier)
        path = f"/media/{item['id']}"
        call("PUT", path + "/review", {"revision": item["revision"], "fields": fields})
        return call("POST", path + "/plans", status=201)

    plan = plan_for(
        "ABC-101",
        {
            "title": "库外收录",
            "output_tags": ["extra"],
            "publish_date": "2025-07-12",
            "publisher": "Sample Publisher",
        },
    )
    assert plan["destination"]["rule_name"] == "标签命中"
    assert not external.exists()
    call("POST", f"/plans/{plan['id']}/confirm")
    assert (
        submit(client, url, {"kind": "organize", "plan_id": plan["id"]})["status"]
        == "succeeded"
    )
    assert len(list(external.rglob("*.mkv"))) == 1
    assert call("GET", "/library-movies?q=ABC-101")["total"] == 0

    plan = plan_for("ABC-102", {"title": "新收录"})
    assert plan["destination"]["library_name"] == "副库"
    call("POST", f"/plans/{plan['id']}/confirm")
    assert (
        submit(client, url, {"kind": "organize", "plan_id": plan["id"]})["status"]
        == "succeeded"
    )
    new_movies = call("GET", f"/library-movies?library_id={lib2['id']}")["items"]
    assert len(new_movies) == 1 and new_movies[0]["title"] == "新收录"
    assert not new_movies[0]["has_poster"]

    moved = first.with_name("detached")
    first.rename(moved)
    assert (
        submit(client, url, {"kind": "index_library", "media_library_id": lib1["id"]})[
            "status"
        ]
        == "failed"
    )
    assert call("GET", "/library-movies?q=Original")["items"][0]["id"] == movie["id"]
    assert call("GET", "/media-libraries")[0]["index_error"]
    call("DELETE", f"/media-libraries/{lib2['id']}", {}, status=400)
    call(
        "DELETE",
        f"/media-libraries/{lib2['id']}",
        {"replacement_id": lib1["id"]},
        status=204,
    )
    assert second.exists() and call("GET", "/media-libraries")[0]["is_default"]


def submit(client, url, body):
    import uuid

    response = client.post(
        url + "/jobs",
        headers={"Idempotency-Key": str(uuid.uuid4())},
        json=body,
        timeout=10,
    )
    assert response.status_code == 202, response.text
    return wait(client, url, response.json()["job_id"])


def test_probe_updates_sources(engine):
    client, url, _ = engine

    def source():
        return next(
            s
            for s in client.get(url + "/sources", timeout=5).json()["items"]
            if s["id"] == "airav"
        )

    assert source()["observed_at"] is None
    job = client.post(
        url + "/jobs",
        headers={"Idempotency-Key": "probe-observation"},
        json={"kind": "probe", "source": "airav", "identifier": "IPX-177"},
        timeout=5,
    )
    job.raise_for_status()
    assert source()["probe_status"] in ("queued", "running")
    result = wait(client, url, job.json()["job_id"])["result"]
    latest = source()
    assert latest["probe_status"] is None and latest["observed_at"] > 0
    assert latest["status"] == result["status"] == "blocked"
    assert (
        latest["error"] == result["error"] == "HTTP 451 Unavailable For Legal Reasons"
    )
    result = submit(
        client, url, {"kind": "probe", "source": "airav", "identifier": "IPX-178"}
    )["result"]
    latest = source()
    assert latest["status"] == result["status"] == "challenge_required"
    assert (
        latest["error"]
        == result["error"]
        == "HTTP 403 Forbidden · Cloudflare 需要人机验证"
    )


@pytest.mark.parametrize("engine", ["cid"], indirect=True)
def test_cid_fanza_contract_flow_preserves_identity_and_manual_review(engine):
    """Exercise the FANZA invocation boundary, without claiming live-site acceptance."""
    client, url, tmp = engine
    source = tmp / "cid-inbox"
    source.mkdir()
    (source / "ipx00120.mp4").write_bytes(b"contract media")
    settings = client.get(url + "/settings", timeout=10).json()
    settings["settings"].update(
        sources=[], minimum_size=0, mode="copy", poster=False, fanart=False
    )
    settings["settings"]["source_orders"]["cid"] = ["fanza"]
    assert client.put(url + "/settings", json=settings, timeout=10).status_code == 200
    work = client.post(
        url + "/work-directories",
        json={"name": "CID", "path": str(source)},
        timeout=10,
    ).json()
    client.post(
        url + "/media-libraries",
        json={"name": "CID output", "path": str(tmp / "out")},
        timeout=10,
    ).raise_for_status()
    assert (
        submit(client, url, {"kind": "scan", "library_id": work["id"]})["status"]
        == "succeeded"
    )
    media = client.get(url + "/media", timeout=10).json()["items"][0]
    assert media["identifier"] == "ipx00120"
    assert media["identification"]["kind"] == "cid"
    assert (
        submit(client, url, {"kind": "scrape", "media_ids": [media["id"]]})["status"]
        == "succeeded"
    )
    detail = client.get(url + f"/media/{media['id']}", timeout=10).json()
    assert detail["media"]["metadata"]["uncensored"] is False
    assert (
        client.put(
            url + f"/media/{media['id']}/review",
            json={
                "revision": detail["media"]["revision"],
                "fields": {"title": "Reviewed CID"},
            },
            timeout=10,
        ).status_code
        == 200
    )
    plan = client.post(url + f"/media/{media['id']}/plans", timeout=10).json()
    assert (
        client.post(url + f"/plans/{plan['id']}/confirm", timeout=10).status_code == 200
    )
    assert (
        submit(client, url, {"kind": "organize", "plan_id": plan["id"]})["status"]
        == "succeeded"
    )
    assert (source / "ipx00120.mp4").is_file()
    assert (
        ET.parse(next((tmp / "out").rglob("movie.nfo"))).findtext("title")
        == "Reviewed CID"
    )
    assert (
        submit(client, url, {"kind": "scan", "library_id": work["id"]})["status"]
        == "succeeded"
    )
    assert (
        client.get(url + "/media", timeout=10).json()["items"][0]["id"] == media["id"]
    )


def test_end_to_end_scan_scrape_review_plan_move_and_backup(engine):
    client, url, tmp = engine
    source, output = tmp / "inbox", tmp / "organized"
    source.mkdir()
    for name in ("ABC-123-CD1.mkv", "ABC-123-CD2.mkv", "ABC-123.zh.srt"):
        (source / name).write_bytes(b"integration fixture: " + name.encode())
    settings = client.get(url + "/settings", timeout=10).json()
    settings["settings"].update(
        sources=["avwiki"],
        minimum_size=0,
        mode="move",
        poster=False,
        fanart=False,
        translation={
            "engine": "openai",
            "endpoint": "https://translation.fixture.test/v1",
            "model": "fixture",
            "language": "ja",
        },
    )
    client.put(
        url + "/settings/translation-credential/openai",
        json={"key": "isolated-translation-key"},
        timeout=10,
    ).raise_for_status()
    response = client.put(url + "/settings", json=settings, timeout=10)
    assert response.status_code == 200, response.text
    work = client.post(
        url + "/work-directories",
        json={"name": "Integration", "path": str(source)},
        timeout=10,
    ).json()
    client.post(
        url + "/media-libraries",
        json={"name": "Integration output", "path": str(output)},
        timeout=10,
    ).raise_for_status()
    assert (
        submit(client, url, {"kind": "scan", "library_id": work["id"]})["status"]
        == "succeeded"
    )
    media = client.get(url + "/media", timeout=10).json()["items"]
    assert len(media) == 1
    media_id = media[0]["id"]
    job = submit(client, url, {"kind": "scrape", "media_ids": [media_id]})
    assert job["status"] == "succeeded", job
    detail = client.get(url + f"/media/{media_id}", timeout=10).json()
    assert detail["media"]["metadata"]["title"] == "Offline integration example"
    assert (
        detail["media"]["metadata"]["translation"]["translated"]["title"]
        == "Translated fixture"
    )
    assert detail["sources"][0]["data"]["raw"]["producer"] == "Example studio"
    review = {
        "revision": detail["media"]["revision"],
        "identifier": None,
        "fields": {"title": "Reviewed & safe"},
    }
    assert (
        client.put(
            url + f"/media/{media_id}/review", json=review, timeout=10
        ).status_code
        == 200
    )
    assert (
        submit(client, url, {"kind": "scrape", "media_ids": [media_id]})["status"]
        == "succeeded"
    )
    assert (
        client.get(url + f"/media/{media_id}", timeout=10).json()["media"]["reviewed"][
            "title"
        ]
        == "Reviewed & safe"
    )
    history = client.get(url + f"/media/{media_id}/history", timeout=10).json()
    assert len(history["sources"]) == 2
    assert [row["reason"] for row in history["revisions"]] == [
        "scrape",
        "review",
        "scrape",
    ]
    response = client.post(url + f"/media/{media_id}/plans", timeout=10)
    assert response.status_code == 201, response.text
    plan = response.json()
    assert plan["conflicts"] == []
    assert (
        client.post(url + f"/plans/{plan['id']}/confirm", timeout=10).status_code == 200
    )
    job = submit(client, url, {"kind": "organize", "plan_id": plan["id"]})
    assert job["status"] == "succeeded", job
    assert list(source.iterdir()) == []
    nfo = next(output.rglob("movie.nfo"))
    assert ET.parse(nfo).findtext("title") == "Reviewed & safe"
    assert len(list(output.rglob("*.mkv"))) == 2
    assert len(list(output.rglob("*.srt"))) == 1
    assert client.post(url + "/backup", timeout=10).status_code == 200
    diagnostics = client.get(url + "/diagnostics", timeout=10).json()
    assert "Reviewed" not in json.dumps(diagnostics)
    assert str(tmp) not in json.dumps(diagnostics)


@pytest.mark.parametrize("engine", ["fresh"], indirect=True)
def test_loopback_access_policy(engine):
    client, url, root = engine
    local = {"x-ottertrove-local": "1"}
    setup = {"x-ottertrove-setup-token": (root / "data/setup-token").read_text()}

    def policy(allow, **fields):
        return client.put(
            url + "/auth/access", headers=local, json={"allow_local": allow, **fields}
        )

    def status(headers):
        return client.get(url + "/auth/status", headers=headers).json()

    assert not status(local)["authenticated"]
    assert (
        client.post(
            url + "/auth/setup", headers=local, json={"allow_local": True}
        ).status_code
        == 403
    )
    assert (
        client.post(
            url + "/auth/setup", headers=setup, json={"allow_local": True}
        ).status_code
        == 400
    )
    assert client.post(
        url + "/auth/setup", headers={**setup, **local}, json={"allow_local": True}
    ).ok
    assert status(local)["automatic"] and not status(local)["has_password"]
    assert client.get(url + "/settings", headers=local).ok
    for extra in (
        {"Forwarded": "for=127.0.0.1"},
        {"X-Forwarded-For": "127.0.0.1"},
        {"Host": "example.test"},
    ):
        assert not status({**local, **extra})["authenticated"]
        assert (
            client.get(url + "/settings", headers={**local, **extra}).status_code == 401
        )
    assert (
        client.get(
            url + "/settings", headers={**local, "Origin": "https://example.test"}
        ).status_code
        == 403
    )
    assert client.post(url + "/auth/login", json={"password": ""}).status_code == 401
    assert policy(False).status_code == 400
    assert policy(False, password="字").ok
    assert not status(local)["authenticated"]
    assert client.get(url + "/settings", headers=local).status_code == 401
    assert client.post(url + "/auth/login", json={"password": "字"}).ok
    token = client.cookies.get("ottertrove_session")
    assert token
    assert policy(True).ok
    client.cookies.clear()
    assert status(local)["automatic"] and not status({})["authenticated"]
    assert not status({"Cookie": f"javsp_session={token}"})["authenticated"]
    session_cookie = {"Cookie": f"ottertrove_session={token}"}
    assert status(session_cookie)["authenticated"]
    assert client.post(url + "/auth/logout", headers=session_cookie, timeout=10).ok
    assert not status(session_cookie)["authenticated"]


@pytest.mark.parametrize("engine", ["fresh"], indirect=True)
def test_setup_accepts_one_character_password(engine):
    client, url, root = engine
    headers = {"x-ottertrove-setup-token": (root / "data/setup-token").read_text()}
    assert client.post(url + "/auth/setup", headers=headers, json={"password": "x"}).ok
    assert not client.get(
        url + "/auth/status", headers={"x-ottertrove-local": "1"}
    ).json()["authenticated"]
    assert client.post(url + "/auth/login", json={"password": "x"}).ok


@pytest.mark.parametrize("engine", ["native"], indirect=True)
def test_desktop_respects_password_policy(engine):
    client, url, _ = engine
    native = {"Authorization": "Bearer native-test"}
    assert client.get(url + "/settings", headers=native).status_code == 401
    assert client.post(url + "/auth/setup", headers=native, json={"password": "x"}).ok
    assert client.get(url + "/settings", headers=native).status_code == 401
    login = client.post(url + "/auth/login", headers=native, json={"password": "x"})
    auth = {"Authorization": "Bearer " + login.json()["session"]}
    client.cookies.clear()
    assert client.get(url + "/settings", headers=auth).ok
    assert client.put(url + "/auth/access", headers=auth, json={"allow_local": True}).ok
    assert client.get(url + "/settings", headers=native).ok
    assert (
        client.get(url + "/settings", headers={"x-ottertrove-local": "1"}).status_code
        == 401
    )


def test_workspace_directory_validation_and_discovery(engine):
    client, url, tmp = engine
    health = client.get(url + "/health", timeout=5).json()
    assert health["platform"] == ("windows" if os.name == "nt" else sys.platform)
    assert health["api_version"] == 1
    assert isinstance(health["native_picker"], bool)
    assert client.get(url + "/libraries", timeout=5).status_code == 404
    assert client.get(url + "/workflow-upgrade", timeout=5).status_code == 404
    source = tmp / "workspace-input"
    source.mkdir()
    (source / "DEMO-001.mp4").write_bytes(b"fixture")
    output = source / "organized" / "films"
    def post(endpoint, path):
        return client.post(
            url + endpoint, json={"name": "示例目录", "path": str(path)}, timeout=10
        )

    assert post("/work-directories", "relative").status_code == 400
    work = post("/work-directories", source)
    work.raise_for_status()
    assert post("/media-libraries", tmp).status_code == 400
    assert post("/media-libraries", tmp / "data" / "out").status_code == 400
    assert not output.parent.exists()
    assert client.get(url + "/media-libraries", timeout=5).json() == []
    post("/media-libraries", output).raise_for_status()
    assert output.is_dir()
    (output / "SKIP-001.mp4").write_bytes(b"excluded")
    collision = output / "collision"
    assert post("/media-libraries", collision).status_code == 400
    assert not collision.exists()
    assert len(client.get(url + "/media-libraries", timeout=5).json()) == 1

    job = submit(client, url, {"kind": "scan", "library_id": work.json()["id"]})
    assert job["status"] == "succeeded"
    steps = client.get(url + "/jobs/" + job["id"], timeout=5).json()["steps"]
    (walk,) = [s for s in steps if s["name"] == "scan:discover"]
    assert walk["status"] == "succeeded"
    assert walk["detail"]["candidates"] == 1
    assert walk["detail"]["entries"] >= 2
    queue = client.get(url + "/workbench?view=queue", timeout=5).json()
    assert set(queue) == {"job_counts"}
    assert (
        "text/html"
        in client.get(url.removesuffix("/api/v1"), timeout=5).headers["content-type"]
    )
