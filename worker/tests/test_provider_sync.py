"""Offline provider behavior and packaged source integrity."""

import json

import pytest
import requests
from lxml import html

from ottertrove_adapters import base
from ottertrove_adapters.context import ACTIVE, Context
from ottertrove_adapters.registry import REGISTRY
from ottertrove_adapters.rpc import scrape


@pytest.mark.parametrize(
    ("body", "expected"),
    [
        (
            "<blockquote><p>発売日： 2026/01/01<br>品番： <b>ABC-123</b><br>"
            "An <em>example</em> synopsis.<br></p></blockquote>",
            "An example synopsis.",
        ),
        ("<blockquote><p>品番： <strong>ABC-123</strong><br></p></blockquote>", None),
        (
            "<blockquote><p>品番: ABC-123<br>https://example.test/video</p></blockquote>",
            None,
        ),
        ("<p>Outside the synopsis</p>", None),
        ("<blockquote></blockquote>", None),
        (
            "<blockquote><p>配信が始まりました。</p></blockquote>",
            "配信が始まりました。",
        ),
    ],
)
def test_javfree_plot_through_worker(monkeypatch, body, expected):
    pages = {
        "https://javfree.me/?s=ABC-123": (
            '<article class="hentry"><h2 class="entry-title">'
            '<a href="/item">[HD][ABC-123] Example</a></h2></article>'
        ),
        "https://javfree.me/item": (
            '<h1 class="entry-title">[ABC-123] Example</h1>'
            f'<div class="entry-content prose">{body}</div>'
        ),
    }
    monkeypatch.setattr(base, "get_html", lambda url: html.fromstring(pages.pop(url)))
    result = scrape({"source": "javfree", "identifier": "ABC-123"})
    assert result["status"] == "ok" and not pages
    assert result["data"]["title"] == "Example"
    assert result["data"].get("plot") == result["raw"].get("plot") == expected
    assert "plot" in REGISTRY["javfree"]["fields"]


@pytest.mark.parametrize("layout", ["table", "definition-list"])
@pytest.mark.parametrize("catalog_id", ["abc12", "abc13"])
def test_fanza_catalog_html_recognizes_the_requested_product(
    monkeypatch, layout, catalog_id
):
    fields = (("品番", catalog_id), ("配信開始日", "2026/1/2"), ("収録時間", "90分"))
    if layout == "table":
        rows = "".join(f"<tr><th>{key}：</th><td>{value}</td></tr>" for key, value in fields)
        details = f"<table>{rows}</table>"
    else:
        rows = "".join(f"<dt>{key}：</dt><dd>{value}</dd>" for key, value in fields)
        details = f"<dl>{rows}</dl>"

    def replay(self, method, url, **kwargs):
        response = requests.Response()
        response.url = url
        response.status_code = 200
        if method == "POST":
            response._content = json.dumps({"data": {"ppvContent": None}}).encode()
        else:
            response.encoding = "utf-8"
            response._content = (f'<h1 id="title">Catalog title</h1>{details}').encode()
        return response

    monkeypatch.setattr(requests.Session, "request", replay)
    token = ACTIVE.set(Context())
    try:
        result = scrape({"source": "fanza", "identifier": "abc00012"})
    finally:
        ACTIVE.reset(token)
    if catalog_id == "abc12":
        assert result["status"] == "ok", result
        assert result["data"]["title"] == "Catalog title"
        assert result["data"]["publish_date"] == "2026-01-02"
        assert result["data"]["duration"] == "90"
    else:
        assert result["status"] == "not_found", result


def test_registered_provider_code_matches_release_manifest():
    from hashlib import sha256
    from pathlib import Path

    directory = Path(base.__file__).parent / "providers"
    for name, descriptor in REGISTRY.items():
        assert (
            sha256((directory / f"{name}.py").read_bytes()).hexdigest()
            == descriptor["code_sha256"]
        ), name
