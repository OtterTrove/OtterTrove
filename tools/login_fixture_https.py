"""Offline HTTPS companion for the native source-login acceptance test."""

import os
import shutil
import ssl
import subprocess
import threading
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


@contextmanager
def worker_site(home, root, *, handler=None, hosts=("javdb.com",)):
    # Only this test worker remaps DNS. No hosts file, proxy or trust store changes.
    openssl = shutil.which("openssl") or str(
        Path(os.environ["ProgramFiles"]) / "Git/usr/bin/openssl.exe"
    )
    key, cert = home / "key.pem", home / "cert.pem"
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
            f"/CN={hosts[0]}",
            "-addext",
            "subjectAltName=" + ",".join("DNS:" + h for h in hosts),
            "-keyout",
            str(key),
            "-out",
            str(cert),
        ],
        check=True,
        capture_output=True,
    )

    class Pages(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            challenge = (home / "challenge").exists()
            valid = self.headers.get("Cookie") in (
                "_jdb_session=fixturefirst",
                "_jdb_session=fixturesecond",
            )
            self.send_response(403 if challenge else 200 if valid else 401)
            self.send_header("Content-Type", "text/html")
            if challenge:
                self.send_header("cf-mitigated", "challenge")
            self.end_headers()
            if not valid or challenge:
                self.wfile.write(b"Access restricted")
                return
            if self.path.startswith("/search?"):
                self.wfile.write(
                    b'<a class="box" href="/v/test"><div class="video-title"><strong>IPX-177</strong></div></a>'
                )
            else:
                self.wfile.write(
                    b'<html><body><section><div><div class="video-detail"><h2><strong class="current-title">Protected fixture</strong></h2><img class="video-cover" src="/cover"><nav class="panel movie-panel-info"><div><span>IPX-177</span></div></nav></div></div></section></body></html>'
                )

    server = ThreadingHTTPServer(("127.0.0.1", 0), handler or Pages)
    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(cert, key)
    server.socket = tls.wrap_socket(server.socket, server_side=True)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    script = home / "fixture_worker.py"
    script.write_text(
        "import socket,runpy,sys\norig=socket.getaddrinfo\n"
        "def resolve(host,port,*a,**k):\n"
        f" if host not in {hosts!r} or int(port)!=443: raise OSError('external network disabled in fixture')\n"
        f" return orig('127.0.0.1',{server.server_port},*a,**k)\n"
        "socket.getaddrinfo=resolve\n"
        f"runpy.run_path({str(root / 'worker/worker.py')!r},run_name='__main__')\n",
        encoding="utf-8",
    )
    try:
        yield cert, script
    finally:
        server.shutdown()
        server.server_close()
        thread.join()
