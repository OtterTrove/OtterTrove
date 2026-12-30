import logging

import lxml.html
import requests

from .cloudflare import check_response
from .context import context
from .scoped_cookies import attach

logger = logging.getLogger(__name__)
headers = {
    "User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/131.0.0.0 Safari/537.36"
}
__all__ = [
    "Request",
    "get_html",
    "get_resp_text",
    "is_connectable",
    "post_html",
    "read_proxy",
    "request_get",
    "request_post",
    "resp2html",
    "tls_verify",
]


def read_proxy():
    proxy = context().proxy
    return {"http": proxy, "https": proxy} if proxy else {}


def tls_verify():
    return context().tls_verify()


class Request:
    def __init__(self):
        self.settings = context().model_copy(deep=True)
        self.headers = headers.copy()
        self.cookies = {}  # Provider defaults only. Credentials use an origin-bound transport.
        self.proxies = read_proxy()
        self.timeout = self.settings.timeout_seconds
        self.verify = self.settings.tls_verify()
        self.session = requests.Session()
        attach(self.session, self.settings)
        self.session.trust_env = False
        self.session.verify = self.verify

    def _send(self, method, url, delay_raise=False, **kwargs):
        response = self.session.request(
            method,
            url,
            headers=self.headers,
            cookies=self.cookies,
            proxies=self.proxies,
            timeout=min(self.timeout, context().remaining_timeout()),
            verify=self.verify,
            **kwargs,
        )
        if method != "HEAD" and not kwargs.get("stream"):
            check_response(response)
        if not delay_raise:
            response.raise_for_status()
        return response

    def get(self, url, delay_raise=False, **kwargs):
        return self._send("GET", url, delay_raise, **kwargs)

    def post(self, url, data, delay_raise=False):
        return self._send("POST", url, delay_raise, data=data)

    def head(self, url, delay_raise=True):
        return self._send("HEAD", url, delay_raise)

    def get_html(self, url):
        return resp2html(self.get(url))


def request_get(url, cookies=None, timeout=None, delay_raise=False):
    request = Request()
    request.cookies.update(cookies or {})
    if timeout:
        request.timeout = min(timeout, request.timeout)
    return request.get(url, delay_raise)


def request_post(url, data, cookies=None, timeout=None, delay_raise=False):
    request = Request()
    request.cookies.update(cookies or {})
    return request.post(url, data, delay_raise)


def get_resp_text(resp, encoding=None):
    resp.encoding = encoding or resp.apparent_encoding
    return resp.text


def resp2html(resp, encoding="utf-8"):
    html = lxml.html.fromstring(get_resp_text(resp, encoding))
    # Preserve non-HTTP resource links used by jav321.
    special = [
        (tag, tag.get("href"))
        for tag in html.xpath("//a[starts-with(@href,'ed2k://')]")
    ]
    for tag, _ in special:
        tag.attrib.pop("href", None)
    html.make_links_absolute(resp.url, resolve_base_href=True)
    for tag, href in special:
        tag.set("href", href)
    return html


def get_html(url, encoding="utf-8"):
    return resp2html(request_get(url), encoding)


def post_html(url, data, encoding="utf-8", cookies=None):
    return resp2html(request_post(url, data, cookies), encoding)


def is_connectable(url, timeout=3):
    try:
        request_get(url, timeout=timeout)
        return True
    except requests.RequestException:
        return False
