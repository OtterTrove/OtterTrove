"""Replay captured HTTP responses; expected data is immutable during tests."""

import hashlib
import json
from pathlib import Path

import pytest
import requests

from ottertrove_adapters.context import ACTIVE, Context
from ottertrove_adapters.rpc import scrape

FIXTURES = sorted(
    (Path(__file__).parent / "fixtures" / "captured-2026-10-26").glob("*/manifest.json")
)


@pytest.mark.parametrize("manifest_path", FIXTURES, ids=lambda path: path.parent.name)
def test_captured_source_response_replays_without_live_network(
    manifest_path, monkeypatch
):
    fixture = json.loads(manifest_path.read_text(encoding="utf-8"))
    assert fixture["provenance"] == "live_response"
    remaining = list(fixture["responses"])

    def replay(self, method, url, **kwargs):
        assert remaining, "Parser issued an unrecorded network request"
        record = remaining.pop(0)
        assert record["method"] == method.upper()
        assert record["url"] == url
        body = (manifest_path.parent / record["body"]).read_bytes()
        assert hashlib.sha256(body).hexdigest() == record["sha256"]
        response = requests.Response()
        response.url = record["response_url"]
        response.status_code = record["status"]
        response._content = body
        if record.get("content_type"):
            response.headers["Content-Type"] = record["content_type"]
        return response

    monkeypatch.setattr(requests.Session, "request", replay)
    token = ACTIVE.set(Context())
    try:
        actual = scrape(
            {"source": fixture["source"], "identifier": fixture["identifier"]}
        )
    finally:
        ACTIVE.reset(token)
    assert actual == fixture["expected"]
    assert not remaining, "Parser stopped before consuming the recorded response chain"
