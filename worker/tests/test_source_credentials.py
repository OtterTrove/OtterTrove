import io
import time

import requests

from ottertrove_adapters.context import ACTIVE, Context, ScopedCookie
from ottertrove_adapters.rpc import session
from ottertrove_adapters.scoped_cookies import matches


def cookie(value, **kw):
    return ScopedCookie(
        **(
            {
                "name": "login",
                "value": value,
                "domain": "javdb.com",
                "host_only": True,
                "path": "/",
                "secure": True,
            }
            | kw
        )
    )


def test_host_only_domain_expiry_and_path_boundaries():
    now = time.time()
    assert not matches(cookie("x"), "cdn.javdb.com", "/", True, now)
    assert matches(cookie("x", host_only=False), "cdn.javdb.com", "/", True, now)
    assert not matches(cookie("x", host_only=False), "eviljavdb.com", "/", True, now)
    assert not matches(cookie("x", expires=1), "javdb.com", "/", True, now)
    assert not matches(cookie("x", path="/x"), "javdb.com", "/xx", True, now)
    assert not matches(cookie("x"), "javdb.com", "/", False, now)


def test_asset_transport_and_redirects(monkeypatch):
    seen = []

    def respond(adapter, req, **kwargs):
        seen.append((req.url, req.headers.get("Cookie")))
        response = requests.Response()
        response.request = req
        response.url = req.url
        response.status_code = 302 if req.url.endswith("/art/cover") else 200
        if response.status_code == 302:
            response.headers["Location"] = "https://cdn.javdb.com/cover"
        response.raw = io.BytesIO(b"")
        return response

    monkeypatch.setattr(requests.adapters.HTTPAdapter, "send", respond)
    token = ACTIVE.set(
        Context(
            credential_source="javdb",
            scoped_cookies=[
                cookie("root"),
                cookie("path", path="/art"),
                cookie("stale", expires=1),
            ],
        )
    )
    try:
        with session() as client:
            client.get("https://javdb.com/art/cover")
            client.get("https://javdb.com:444/art/cover2")
            client.get("http://javdb.com/art/cover2")
            client.get("https://javdb.com/artwork")
        assert seen == [
            ("https://javdb.com/art/cover", "login=path; login=root"),
            ("https://cdn.javdb.com/cover", None),
            ("https://javdb.com:444/art/cover2", None),
            ("http://javdb.com/art/cover2", None),
            ("https://javdb.com/artwork", "login=root"),
        ]
    finally:
        ACTIVE.reset(token)
