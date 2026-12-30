import json

import pytest
import requests

from ottertrove_adapters.cloudflare import CloudflareError, check_response
from ottertrove_adapters.context import ACTIVE, Context
from ottertrove_adapters.rpc import scrape

RAY = "0123456789abcdea"


def response(http, body="", media="text/html", **headers):
    r = requests.Response()
    r.status_code = http
    r.headers.update({"Content-Type": media, "Server": "cloudflare", **headers})
    r.url = "https://example.test/private?credential=hidden"
    r._content = body.encode()
    return r


@pytest.mark.parametrize(
    ("r", "status", "notice"),
    [
        (
            response(403, **{"cf-mitigated": "challenge", "CF-Ray": RAY + "-NRT"}),
            "challenge_required",
            "需要人机验证",
        ),
        (
            response(
                200,
                "<title>Just a moment...</title><script>window._cf_chl_opt={}</script>",
            ),
            "challenge_required",
            "需要人机验证",
        ),
        (
            response(
                403,
                "<title>Attention Required! | Cloudflare</title>Sorry, you have been blocked",
            ),
            "blocked",
            "响应未提供具体错误码",
        ),
        (
            response(
                403,
                '<div id="cf-error-details"><h1><span>Error</span><span>1020</span></h1>Cloudflare Ray ID: <b>'
                + RAY
                + "</b></div>",
            ),
            "blocked",
            "错误码 1020",
        ),
        (
            response(429, '<div class="cf-error-code">1015</div>'),
            "rate_limited",
            "错误码 1015",
        ),
        (response(403, "error code: 1009", "text/plain"), "geoblocked", "错误码 1009"),
        (
            response(
                530,
                json.dumps(
                    {"cloudflare_error": True, "error_code": 1016, "ray_id": RAY}
                ),
                "application/problem+json",
            ),
            "network_error",
            "错误码 1016",
        ),
        (response(522), "network_error", "错误码 522"),
        (
            response(
                503,
                "---\ncloudflare_error: true\nerror_code: 1101\nray_id: "
                + RAY
                + "\n---\n",
                "text/markdown",
            ),
            "network_error",
            "错误码 1101",
        ),
    ],
)
def test_worker_exposes_verified_diagnostics(monkeypatch, r, status, notice):
    monkeypatch.setattr(requests.Session, "request", lambda *a, **kw: r)
    token = ACTIVE.set(Context())
    try:
        result = scrape({"source": "airav", "identifier": "IPX-177"})
    finally:
        ACTIVE.reset(token)
    assert result["status"] == status
    assert f"HTTP {r.status_code}" in result["error"] and notice in result["error"]
    assert "hidden" not in result["error"]
    assert result["diagnostic"]["http_status"] == r.status_code
    assert result["diagnostic"]["provider"] == "cloudflare"
    if "1020" in notice:
        assert result["diagnostic"]["error_code"] == 1020
    assert "ray_id" not in result["diagnostic"]
    assert "Ray ID" not in result["error"] and RAY not in result["error"]
    if "响应未提供" in notice:
        assert "error_code" not in result["diagnostic"]


@pytest.mark.parametrize(
    "r",
    [
        response(
            200,
            "<title>Catalog</title><script src='/cdn-cgi/challenge-platform/scripts/jsd/main.js'></script>",
        ),
        response(200, '<div class="cf-turnstile"></div>'),
        response(
            200, '{"success":0,"action":"JWTVerificationError"}', "application/json"
        ),
        response(403, "Access denied", **{"cf-ray": RAY}),
        response(400, '{"error_code":1020}', "application/json"),
        response(
            403,
            "Sorry! This site is not available in your region.",
            Server="CloudFront",
        ),
        response(451, "Legal restriction", Server="example"),
    ],
)
def test_no_false_cloudflare_attribution(r):
    check_response(r)


def test_untrusted_fields_are_not_displayed():
    obj = {
        "cloudflare_error": True,
        "error_code": "1020\nprivate",
        "ray_id": "private-token",
        "detail": "secret",
    }
    r = response(
        403, json.dumps(obj), "application/problem+json", **{"cf-ray": "invalid/value"}
    )
    with pytest.raises(CloudflareError) as caught:
        check_response(r)
    assert (
        caught.value.detail
        == "HTTP 403 Forbidden · Cloudflare 访问受限 · 响应未提供具体错误码"
    )
