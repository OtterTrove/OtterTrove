"""Offline integration fixture: real avwiki parser with a recorded-shape response.

Only test harnesses select this executable; it is never shipped in a bundle.
"""

import io
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parents[1] / "src"))
import requests

from ottertrove_adapters.rpc import main


def response(self, method, url, **kwargs):
    result = requests.Response()
    if url == "https://translation.fixture.test/v1/chat/completions":
        assert kwargs["headers"]["Authorization"] == "Bearer isolated-translation-key"
        result.status_code = 200
        result.url = url
        result._content = b'{"choices":[{"message":{"content":"Translated fixture"}}]}'
        return result
    if url == "https://www.gstatic.com/generate_204":
        if kwargs.get("verify") not in (False, requests.certs.where()):
            raise requests.exceptions.SSLError("Untrusted fixture certificate")
        result.status_code = 204
        result.url = url
        result._content = b""
        result._content_consumed = True
        return result
    if url.endswith("/cover.jpg"):
        from PIL import Image

        with io.BytesIO() as buf:
            Image.new("RGB", (640, 360), "teal").save(buf, "JPEG")
            result.raw = io.BytesIO(buf.getvalue())
        result.status_code = 200
        result.url = url
        return result
    if url.startswith("https://airav.io/"):
        time.sleep(0.4)
        result.url = url
        if "IPX-178" in url:
            result.status_code = 403
            result.headers.update(
                {"cf-mitigated": "challenge", "CF-Ray": "0123456789abcdef-NRT"}
            )
            return result
        result.status_code = 451
        return result
    result.status_code = 200
    result.url = url
    result._content = """<html><header><div><a class="image-link-border"><img src="/cover.jpg"></a></div></header><section class="article-body"><div><p>Offline integration example</p><cite><a href="https://example.test/source">Source</a></cite></div><dl class="dltable"><dt>メーカー</dt><dd>Example studio</dd><dt>メーカー品番</dt><dd>ABC-123</dd><dt>AV女優名</dt><dd><a>Example actor</a></dd></dl></section></html>""".encode()
    return result


requests.Session.request = response
main()
