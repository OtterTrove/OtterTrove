"""Capture a new live response fixture. Never overwrites an existing expectation."""
import argparse
import hashlib
import json
import sys
import time
from pathlib import Path

import requests

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "worker" / "src"))
from ottertrove_adapters.contract import Message  # noqa: E402
from ottertrove_adapters.registry import REGISTRY, SOURCES  # noqa: E402
from ottertrove_adapters.rpc import dispatch  # noqa: E402


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", choices=SOURCES)
    parser.add_argument("--identifier")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--timeout", type=int, default=15)
    parser.add_argument("--proxy")
    parser.add_argument("--ca-bundle")
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=False)
    entries = []
    original = requests.Session.request

    def record(session, method, url, **kwargs):
        response = original(session, method, url, **kwargs)
        body = response.content
        if len(body) > 4 * 1024 * 1024 or len(entries) >= 20:
            raise ValueError("Fixture response budget exceeded")
        name = f"response-{len(entries):02}.bin"
        (args.output / name).write_bytes(body)
        # Never persist Cookie, authorization, proxy URL, or Set-Cookie headers.
        entries.append({"method": method.upper(), "url": url, "response_url": response.url,
                        "status": response.status_code, "content_type": response.headers.get("Content-Type"),
                        "body": name, "sha256": hashlib.sha256(body).hexdigest()})
        return response

    message = Message(jsonrpc="2.0", protocol_version=2, id="capture", method="scrape",
                      deadline_ms=int(time.time() * 1000) + args.timeout * 1000,
                      params={"source": args.source, "identifier": args.identifier or REGISTRY[args.source]["probe"],
                              "settings": {"timeout_seconds": args.timeout, "proxy": args.proxy, "ca_bundle": args.ca_bundle}})
    requests.Session.request = record
    try:
        result = dispatch(message)
    finally:
        requests.Session.request = original
    report = {"format_version": 1, "source": args.source, "identifier": message.params["identifier"],
              "captured_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
              "provenance": "live_response", "proxy_configured": bool(args.proxy), "custom_ca": bool(args.ca_bundle),
              "responses": entries, "expected": result}
    (args.output / "manifest.json").write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"source": args.source, "status": result["status"], "responses": len(entries), "output": str(args.output)}, ensure_ascii=False))


if __name__ == "__main__":
    main()
