import errno
import os
import shutil
import ssl
import subprocess
import threading
from contextlib import nullcontext
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import pytest
import requests
from urllib3.exceptions import InsecureRequestWarning, MaxRetryError, ProtocolError

from ottertrove_adapters.base import Request, request_get
from ottertrove_adapters.context import ACTIVE, Context
from ottertrove_adapters.rpc import scrape, session


@pytest.mark.parametrize(
    ("failure", "status", "detail"),
    [
        (451, "blocked", "HTTP 451 Unavailable For Legal Reasons"),
        (403, "blocked", "HTTP 403 Forbidden"),
        (429, "rate_limited", "HTTP 429 Too Many Requests"),
        (502, "network_error", "HTTP 502 Bad Gateway"),
        (599, "network_error", "HTTP 599"),
        (
            requests.ConnectionError(
                MaxRetryError(
                    None,
                    "/secret",
                    ProtocolError(
                        "private URL", ConnectionResetError(errno.ECONNRESET, "hidden")
                    ),
                )
            ),
            "network_error",
            "连接被重置（ECONNRESET）",
        ),
        (requests.ReadTimeout("secret"), "network_error", "读取响应超时"),
        (
            requests.ConnectionError("secret"),
            "network_error",
            "ConnectionError: network_error",
        ),
    ],
)
def test_public_scrape_diagnostic(monkeypatch, failure, status, detail):
    def send(*args, **kwargs):
        if isinstance(failure, BaseException):
            raise failure
        response = requests.Response()
        response.status_code = failure
        response.url = "https://user:pass@example.test/token"
        response.reason = "private upstream text"
        return response

    monkeypatch.setattr(requests.Session, "request", send)
    token = ACTIVE.set(Context())
    try:
        result = scrape({"source": "airav", "identifier": "IPX-177"})
    finally:
        ACTIVE.reset(token)
    assert (result["status"], result["error"]) == (status, detail)


@pytest.fixture
def self_signed_site(tmp_path):
    openssl = shutil.which("openssl") or (
        Path(os.environ.get("ProgramFiles", ".")) / "Git/usr/bin/openssl.exe"
    )
    if not Path(openssl).is_file():
        pytest.skip("OpenSSL is required to generate a local HTTPS certificate")
    key, cert = tmp_path / "key.pem", tmp_path / "cert.pem"
    subprocess.run(
        [
            openssl,
            "req",
            "-newkey",
            "rsa:2048",
            "-x509",
            "-nodes",
            "-days",
            "1",
            "-subj",
            "/CN=localhost",
            "-addext",
            "subjectAltName=IP:127.0.0.1",
            "-keyout",
            str(key),
            "-out",
            str(cert),
        ],
        check=True,
        capture_output=True,
    )

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(204)
            self.end_headers()

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(cert, key)
        server.socket = tls.wrap_socket(server.socket, server_side=True)
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            yield f"https://127.0.0.1:{server.server_port}/", str(cert)
        finally:
            server.shutdown()
            thread.join()


@pytest.mark.parametrize("transport", ["request", "provider", "asset"])
def test_https_certificate_policy(self_signed_site, transport):
    url, ca_bundle = self_signed_site
    for ctx in (
        Context(),
        Context(disable_tls_verification=True, ca_bundle="ignored.pem"),
        Context(ca_bundle=ca_bundle),
        Context(),
    ):
        token = ACTIVE.set(ctx)
        try:
            if transport == "asset":
                client = session()
                fetch = client.get
                options = {"timeout": 3}
            elif transport == "provider":
                client = nullcontext()
                fetch = request_get
                options = {"timeout": 3}
            else:
                request = Request()
                client = request.session
                fetch = request.get
                options = {}
            with client:
                if ctx.disable_tls_verification:
                    with pytest.warns(InsecureRequestWarning):
                        assert fetch(url, **options).status_code == 204
                elif ctx.ca_bundle:
                    assert fetch(url, **options).status_code == 204
                else:
                    with pytest.raises(requests.exceptions.SSLError):
                        fetch(url, **options)
        finally:
            ACTIVE.reset(token)
