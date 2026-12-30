"""Smoke test a fresh disposable container. Never run against an existing workspace."""

import json
import secrets
import subprocess
import sys
import urllib.error
import urllib.request
from http.cookiejar import CookieJar

container, data, admin_port, external_port = sys.argv[1:]
workbench = f"http://127.0.0.1:{int(admin_port)}/api/v1"
external = f"http://127.0.0.1:{int(external_port)}"
session = urllib.request.build_opener(
    urllib.request.ProxyHandler({}), urllib.request.HTTPCookieProcessor(CookieJar())
)


def request(url, method="GET", body=None, headers=None, expected=200):
    req = urllib.request.Request(
        url,
        data=json.dumps(body).encode() if body is not None else None,
        headers={"Content-Type": "application/json", **(headers or {})},
        method=method,
    )
    try:
        response = session.open(req, timeout=10)
    except urllib.error.HTTPError as error:
        response = error
    with response:
        if response.status != expected:
            raise RuntimeError(f"{method} {url} returned HTTP {response.status}")
        return json.loads(response.read() or b"null")


if request(workbench + "/auth/status")["initialized"]:
    raise RuntimeError("This smoke test requires a fresh container")
token = subprocess.check_output(
    ["docker", "exec", container, "cat", data + "/setup-token"], text=True
).strip()
password = {"password": secrets.token_urlsafe(32)}
request(
    workbench + "/auth/setup", "POST", password, {"x-ottertrove-setup-token": token}
)
request(workbench + "/auth/login", "POST", password)
settings = workbench + "/external-access"
config = request(settings)
config["config"].update(http=True, mcp=True, remote=True, require_local_key=False)
request(settings, "PUT", {"config": config["config"], "revision": config["revision"]})
request(external + "/v1/health", expected=401)
created = request(
    settings + "/keys", "POST", {"name": "Docker smoke test"}, expected=201
)
headers = {"Authorization": "Bearer " + created["key"]}
request(external + "/v1/health", headers=headers)
message = {
    "jsonrpc": "2.0",
    "id": 1,
    "method": "initialize",
    "params": {
        "protocolVersion": "2025-11-25",
        "capabilities": {},
        "clientInfo": {"name": "Docker smoke test", "version": "1"},
    },
}
reply = request(
    external + "/mcp",
    "POST",
    message,
    {**headers, "Accept": "application/json, text/event-stream"},
)
assert reply["result"]["serverInfo"]["name"] == "OtterTrove"
version = "2026-07-28"
discovery = request(
    external + "/mcp",
    "POST",
    {
        "jsonrpc": "2.0",
        "id": 2,
        "method": "server/discover",
        "params": {
            "_meta": {
                "io.modelcontextprotocol/protocolVersion": version,
                "io.modelcontextprotocol/clientInfo": message["params"]["clientInfo"],
                "io.modelcontextprotocol/clientCapabilities": {},
            }
        },
    },
    {
        **headers,
        "Accept": "application/json, text/event-stream",
        "Mcp-Method": "server/discover",
        "MCP-Protocol-Version": version,
    },
)
assert version in discovery["result"]["supportedVersions"]
assert (
    discovery["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"]
    == "OtterTrove"
)
assert "tools" in discovery["result"]["capabilities"]
assert (
    subprocess.check_output(
        [
            "docker",
            "exec",
            container,
            "stat",
            "-c",
            "%a",
            data + "/secrets/external-access.json",
        ],
        text=True,
    ).strip()
    == "600"
)
request(settings + "/keys/" + created["info"]["id"], "DELETE", expected=204)
request(external + "/v1/health", headers=headers, expected=401)
print("Docker port mapping, remote authentication, MCP and revocation passed.")
