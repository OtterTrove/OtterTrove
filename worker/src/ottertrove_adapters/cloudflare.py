"""Recognize Cloudflare responses. Only report the HTTP status and validated error codes."""

import json
import re
from http import HTTPStatus

import lxml.html
import requests
from lxml.etree import ParserError

_LIMIT = 65536
_RAY = re.compile(r"[0-9a-f]{16}(?:-[a-z]{3})?", re.I | re.ASCII)
_CODE = re.compile(r"(?:1[0-9]{3}|[45][0-9]{2})")
_LABEL = re.compile(r"\berror(?:\s+code)?\s*[:#]?\s*(1[0-9]{3}|[45][0-9]{2})\b", re.I)
_CAPTIONS = {
    "challenge_required": "需要人机验证",
    "blocked": "访问受限",
    "rate_limited": "请求频率受限",
    "geoblocked": "地区访问受限",
    "network_error": "服务异常",
}


class CloudflareError(requests.HTTPError):
    def __init__(self, response, status, code):
        self.status = status
        http = response.status_code
        try:
            phrase = HTTPStatus(http).phrase
        except ValueError:
            phrase = ""
        parts = [f"HTTP {http} {phrase}".rstrip(), "Cloudflare " + _CAPTIONS[status]]
        if code:
            parts.append("错误码 " + code)
        elif status == "blocked":
            parts.append("响应未提供具体错误码")
        self.diagnostic = {"provider": "cloudflare", "http_status": http}
        if code:
            self.diagnostic["error_code"] = int(code)
        self.detail = " · ".join(parts)
        super().__init__(self.detail, response=response)


def _error_fields(body, media, edge):
    """Return (is Cloudflare error page, error code, is challenge)."""
    if edge and media == "text/plain":
        match = re.fullmatch(
            rb"\s*error code:\s*(1[0-9]{3}|[45][0-9]{2})\s*", body, re.I
        )
        if match:
            return True, match[1].decode("ascii"), False
    if media.endswith("json"):
        try:
            obj = json.loads(body)
        except (ValueError, RecursionError):
            return False, "", False
        if isinstance(obj, dict) and obj.get("cloudflare_error") is True:
            return (
                True,
                str(obj.get("error_code", "")),
                False,
            )
        return False, "", False
    if media == "text/markdown":
        front = body.decode("utf-8", "replace").replace("\r\n", "\n").split("---", 2)
        if len(front) == 3 and not front[0].strip():
            fields = dict(
                re.findall(
                    r"^(error_code|cloudflare_error):[ \t]*(\S+)[ \t]*$",
                    front[1],
                    re.M,
                )
            )
            if fields.get("cloudflare_error") == "true":
                return (
                    True,
                    fields.get("error_code", ""),
                    False,
                )
        return False, "", False
    low = body.lower()
    branded = (
        b"cf-error-details" in low
        or b"cf-error-code" in low
        or b"cloudflare ray id" in low
    )
    challenge_script = b"_cf_chl_opt" in low or b"/cdn-cgi/challenge-platform/" in low
    if not (
        branded
        or (edge and (challenge_script or b"cloudflare" in low or b"code-label" in low))
    ):
        return False, "", False
    try:
        doc = lxml.html.fromstring(body)
    except (ValueError, ParserError):
        return False, "", False
    title = doc.xpath("normalize-space(//title)").lower()
    challenge = (
        edge
        and challenge_script
        and ("just a moment" in title or bool(doc.xpath("//*[@id='challenge-form']")))
    )
    label = doc.xpath(
        "normalize-space(//*[contains(concat(' ',normalize-space(@class),' '),' code-label ')])"
    )
    labeled_code = _LABEL.search(label)
    wall = (
        branded
        or (edge and labeled_code)
        or (
            edge
            and title
            in {"attention required! | cloudflare", "access denied | cloudflare"}
        )
    )
    if not wall:
        return False, "", challenge
    for node in doc.xpath("//script|//style"):
        node.drop_tree()
    lines = " ".join(doc.itertext())
    # Scope the bare-number form to the error badge; never interpret a Ray ID or a year as a code.
    badge = doc.xpath(
        "normalize-space(//*[contains(concat(' ',normalize-space(@class),' '),' cf-error-code ')])"
    )
    match = labeled_code or _LABEL.search(lines)
    return (
        True,
        badge if _CODE.fullmatch(badge) else match[1] if match else "",
        challenge,
    )


def check_response(response):
    """Inspect buffered source pages. Do not request, solve or retry a challenge."""
    headers = response.headers
    http = response.status_code
    ray = headers.get("cf-ray", "")
    edge = headers.get("server", "").lower() == "cloudflare" or bool(
        _RAY.fullmatch(ray)
    )
    challenge = headers.get("cf-mitigated", "").strip().lower() == "challenge"
    media = headers.get("content-type", "").partition(";")[0].strip().lower()
    if not challenge and (http < 400 and (not edge or media != "text/html")):
        return
    wall, code, legacy_challenge = False, "", False
    if media in (
        "",
        "text/html",
        "text/plain",
        "application/xhtml+xml",
        "text/markdown",
    ) or media.endswith("json"):
        body = (response.content or b"")[:_LIMIT]
        if body:
            wall, code, legacy_challenge = _error_fields(body, media, edge)
    code = code if _CODE.fullmatch(code) else ""
    if challenge or legacy_challenge:
        status = "challenge_required"
    elif http < 400:
        return
    elif edge and 520 <= http <= 526:
        status, code = "network_error", code or str(http)
    elif not wall:
        return
    elif code == "1015" or http == 429:
        status = "rate_limited"
    elif code == "1009" or http == 451:
        status = "geoblocked"
    elif code in ("1006", "1007", "1008", "1010", "1020"):
        status = "blocked"
    elif http >= 500 or code == "1016":
        status = "network_error"
    else:
        status = "blocked"
    raise CloudflareError(response, status, code)
