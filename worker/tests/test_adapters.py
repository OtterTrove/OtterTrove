import io
import json
import subprocess
import sys
from pathlib import Path

import pytest
import requests
from PIL import Image

from ottertrove_adapters import base
from ottertrove_adapters.context import ACTIVE, Context
from ottertrove_adapters.rpc import (
    SOURCES,
    Message,
    asset,
    dispatch,
    load_provider,
    normalize,
)


@pytest.fixture(autouse=True)
def isolated_context():
    token = ACTIVE.set(Context())
    yield
    ACTIVE.reset(token)


@pytest.mark.parametrize("source", SOURCES)
def test_every_shipped_parser_loads_without_legacy_application(source):
    module = load_provider(source)
    assert callable(module.parse_data)


def test_adapter_instance_has_no_cookie_or_proxy_leak_between_jobs():
    ACTIVE.set(Context(proxy="http://127.0.0.1:3128", cookies={"session": "one"}))
    first = load_provider("javdb")
    ACTIVE.set(Context())
    second = load_provider("javdb")
    assert first.request.proxies["https"] == "http://127.0.0.1:3128"
    assert second.request.proxies == {}
    assert "session" not in second.request.cookies
    assert second.request.session.trust_env is False


def test_avwiki_parser_runs_against_a_deterministic_html_response(monkeypatch):
    html = """<html><header><div><a class="image-link-border"><img src="/cover.jpg" srcset="/cover.jpg 800w, /large.jpg 1200w"></a></div></header><section class="article-body"><div><p>Example title</p><cite><a href="https://example.test/source">Source</a></cite></div><dl class="dltable"><dt>メーカー</dt><dd>Example studio</dd><dt>メーカー品番</dt><dd>ABC-123</dd></dl></section></html>""".encode()

    def send(self, method, url, **kwargs):
        response = requests.Response()
        response.status_code = 200
        response.url = url
        response._content = html
        return response

    monkeypatch.setattr(requests.Session, "request", send)
    message = Message(
        jsonrpc="2.0",
        id="fixture",
        protocol_version=2,
        deadline_ms=4102444800000,
        method="scrape",
        params={"source": "avwiki", "identifier": "ABC-123", "settings": {}},
    )
    result = dispatch(message)
    assert result["status"] == "ok"
    assert result["data"]["title"] == "Example title"
    assert result["raw"]["producer"] == "Example studio"
    assert result["data"]["cover"] == "https://av-wiki.net/large.jpg"


def test_gyutto_parser_accepts_pages_without_optional_plot(monkeypatch):
    from ottertrove_adapters import base
    from ottertrove_adapters.rpc import load_provider
    from ottertrove_adapters.types import MovieInfo

    html = """<html><h1>Example Gyutto title</h1><a class="highslide"><img src="/cover.jpg"></a><dl class="BasicInfo clearfix"><dt>サークル</dt><dd><a>Example circle</a></dd></dl></html>""".encode(
        "euc-jp"
    )

    def response(*args, **kwargs):
        result = requests.Response()
        result.status_code = 200
        result.url = "http://gyutto.com/i/item266923?select_uaflag=1"
        result.encoding = "euc-jp"
        result._content = html
        return result

    monkeypatch.setattr(base, "request_get", response)
    provider = load_provider("gyutto")
    movie = MovieInfo("GYUTTO-266923")
    provider.parse_data(movie)
    assert movie.title == "Example Gyutto title"
    assert movie.producer == "Example circle"
    assert movie.plot == ""


def test_not_found_is_distinct_from_transport_failure(monkeypatch):
    def send(self, method, url, **kwargs):
        response = requests.Response()
        response.status_code = 404
        response.url = url
        response._content = b"not found"
        return response

    monkeypatch.setattr(requests.Session, "request", send)
    result = dispatch(
        Message(
            jsonrpc="2.0",
            id="x",
            protocol_version=2,
            deadline_ms=4102444800000,
            method="scrape",
            params={"source": "avwiki", "identifier": "ABC-123"},
        )
    )
    assert result["status"] == "not_found"


def test_worker_protocol_has_no_stdout_noise_and_recovers_after_bad_request():
    script = Path(__file__).parents[1] / "worker.py"
    messages = [
        {
            "jsonrpc": "2.0",
            "id": "bad",
            "protocol_version": 99,
            "deadline_ms": 4102444800000,
            "method": "ping",
            "params": {},
        },
        {
            "jsonrpc": "2.0",
            "id": "中文协议",
            "protocol_version": 2,
            "deadline_ms": 4102444800000,
            "method": "ping",
            "params": {},
        },
    ]
    process = subprocess.run(
        [sys.executable, str(script)],
        input="".join(json.dumps(m) + "\n" for m in messages),
        capture_output=True,
        text=True,
        encoding="utf-8",
        timeout=10,
    )
    replies = [json.loads(line) for line in process.stdout.splitlines()]
    assert len(replies) == 2
    assert replies[0]["error"]["code"] == -32000
    assert replies[1]["result"]["sources"] == list(SOURCES)
    assert replies[1]["id"] == "中文协议"


def test_unknown_source_cannot_load_arbitrary_module():
    with pytest.raises(ValueError):
        load_provider("../rpc")


@pytest.mark.parametrize("image_format", ["JPEG", "PNG", "WEBP"])
def test_asset_is_validated_cropped_and_written_only_to_staging(
    tmp_path, monkeypatch, image_format
):
    buffer = io.BytesIO()
    Image.new("RGB", (900, 600), "green").save(buffer, "JPEG")

    class FakeResponse:
        def __enter__(self):
            return self

        def __exit__(self, *args):
            pass

        def raise_for_status(self):
            pass

        def iter_content(self, size):
            yield buffer.getvalue()

    monkeypatch.setattr(requests.Session, "get", lambda *args, **kwargs: FakeResponse())
    result = asset(
        {
            "url": "https://example.test/image.jpg",
            "staging_dir": str(tmp_path),
            "name": "poster.part",
            "poster": True,
            "ai_crop": True,
            "image_format": image_format,
        }
    )
    with Image.open(result["path"]) as poster:
        assert poster.size == (423, 600)
        assert poster.format == image_format
    assert result["crop"]["applied"] is False
    assert len(result["sha256"]) == 64
    with pytest.raises(ValueError):
        asset(
            {
                "url": "https://example.test/image.jpg",
                "staging_dir": str(tmp_path),
                "name": "../outside.jpg",
            }
        )


def test_normalization_retains_original_and_deduplicates_fields():
    original = {
        "title": "Original",
        "actress": ["Example", "Example"],
        "genre": ["單體作品", "單體作品"],
        "score": "12",
    }
    result = normalize(original)
    assert original["score"] == "12"
    assert result["score"] == 10
    assert result["actress"] == ["Example"]
    assert result["genre"] == ["单体作品"]


def test_network_settings_are_explicit_and_tls_cannot_be_disabled(monkeypatch):
    monkeypatch.setenv("HTTPS_PROXY", "http://wrong.invalid")
    with pytest.raises(TypeError, match="unexpected keyword argument"):
        base.Request(verify=False)
    request = base.Request()
    assert request.verify is True
    assert request.session.trust_env is False


def test_shared_contract_examples():
    path = Path(__file__).parents[2] / "contracts" / "worker-v2.examples.json"
    examples = json.loads(path.read_text(encoding="utf-8"))
    for name in ("ping", "scrape"):
        message = Message.model_validate(examples[name])
        assert message.protocol_version == 2
    assert dispatch(Message.model_validate(examples["ping"]))["protocol_version"] == 2


def test_v2_contract_rejects_unknown_parameters_and_expired_deadline():
    from pydantic import ValidationError

    request = {
        "jsonrpc": "2.0",
        "protocol_version": 2,
        "id": "test",
        "deadline_ms": 1,
        "method": "ping",
        "params": {},
    }
    with pytest.raises(TimeoutError):
        dispatch(Message.model_validate(request))
    request["params"] = {"unknown": True}
    with pytest.raises(ValidationError):
        Message.model_validate(request)
    request["params"] = {}
    request["protocol_version"] = 1
    with pytest.raises(ValidationError):
        Message.model_validate(request)


def test_cleaning_preserves_raw_fields_and_never_parses_twice(monkeypatch):
    from types import SimpleNamespace

    from ottertrove_adapters import rpc

    calls = []

    def parse(movie):
        calls.append("parse")
        movie.title = "raw title"
        movie.genre_id = ["test"]
        movie.uncensored = False

    def clean(movie):
        calls.append("clean")
        movie.genre_norm = ["test genre"]
        movie.genre_id = None

    monkeypatch.setattr(
        rpc,
        "load_provider",
        lambda source: SimpleNamespace(parse_data=parse, clean_data=clean),
    )
    result = rpc.scrape({"source": "javbus", "identifier": "ABC-123"})
    assert calls == ["parse", "clean"]
    assert result["raw"]["genre_id"] == ["test"]
    assert result["data"]["genre"] == ["test genre"]
    assert result["data"]["uncensored"] is False


@pytest.mark.parametrize(
    ("method", "params"),
    [
        ("scrape", {"source": "javdbapi", "identifier": "TST-001"}),
        ("javdb_account_login", {"username": "fixture", "password": "fixture"}),
        (
            "scrape",
            {"source": "javdb", "identifier": "TST-001", "account_token": "fixture"},
        ),
    ],
)
def test_removed_app_source_requests_are_rejected(method, params):
    from pydantic import ValidationError

    with pytest.raises(ValidationError):
        Message(
            jsonrpc="2.0",
            protocol_version=2,
            id="test",
            deadline_ms=1,
            method=method,
            params=params,
        )


def test_shared_registry_and_schema_match_runtime_models():
    from ottertrove_adapters.contract import REQUEST
    from ottertrove_adapters.registry import REGISTRY

    contracts = Path(__file__).parents[2] / "contracts"
    assert (
        json.loads((contracts / "worker-v2.schema.json").read_text(encoding="utf-8"))
        == REQUEST.json_schema()
    )
    manifest = json.loads((contracts / "sources.json").read_text(encoding="utf-8"))
    assert list(REGISTRY) == [source["id"] for source in manifest["sources"]]
    assert len(REGISTRY) == 18
    assert "javdb" in REGISTRY and "javdbapi" not in REGISTRY
    assert REGISTRY["fanza"]["identifier_types"] == ["cid"]


@pytest.mark.parametrize("status", [204, 200, 302, 407, None])
def test_proxy_checks_expected_response_and_hides_credentials(monkeypatch, status):
    proxy = "socks5h://user:secret@proxy.test:1080"

    def send(session, method, url, **kwargs):
        assert session.trust_env is False
        assert kwargs["proxies"]["https"] == proxy
        assert kwargs["verify"] == "test-ca.pem"
        assert not kwargs["allow_redirects"]
        assert url == "https://www.gstatic.com/generate_204"
        if status is None:
            raise requests.exceptions.ProxyError(proxy)
        response = requests.Response()
        response.status_code = status
        response.raw = io.BytesIO()
        return response

    monkeypatch.setattr(requests.Session, "request", send)
    result = dispatch(
        Message(
            jsonrpc="2.0",
            id="proxy",
            protocol_version=2,
            deadline_ms=4102444800000,
            method="test_proxy",
            params={"settings": {"proxy": proxy, "ca_bundle": "test-ca.pem"}},
        )
    )
    assert result["ok"] is (status == 204)
    assert "secret" not in result["message"]
