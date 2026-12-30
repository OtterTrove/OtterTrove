"""Opt-in live source validation, kept separate from deterministic CI tests."""

import argparse
import json
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "worker" / "src"))
from ottertrove_adapters.rpc import SOURCES  # noqa: E402


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--timeout", type=int, default=10)
    parser.add_argument("--source", choices=SOURCES)
    parser.add_argument("--proxy")
    parser.add_argument("--ca-bundle", type=Path)
    args = parser.parse_args()
    cases = {
        "fc2": "FC2-718323",
        "fc2ppvdb": "FC2-985469",
        "avsox": "FC2-985469",
        "dl_getchu": "GETCHU-4052694",
        "gyutto": "GYUTTO-266923",
        "fanza": "1stars931r",
        "mgstage": "SIRO-4718",
        "prestige": "ABP-647",
        "avwiki": "259LUXU-593",
    }
    results = []
    for source in [args.source] if args.source else SOURCES:
        started = time.monotonic()
        message = {
            "jsonrpc": "2.0",
            "protocol_version": 2,
            "deadline_ms": int(time.time() * 1000) + (args.timeout + 5) * 1000,
            "id": source,
            "method": "scrape",
            "params": {
                "source": source,
                "identifier": cases.get(source, "IPX-177"),
                "settings": {
                    "timeout_seconds": args.timeout,
                    "proxy": args.proxy,
                    "ca_bundle": str(args.ca_bundle.resolve())
                    if args.ca_bundle
                    else None,
                },
            },
        }
        try:
            process = subprocess.run(
                [sys.executable, str(ROOT / "worker" / "worker.py")],
                input=json.dumps(message) + "\n",
                text=True,
                encoding="utf-8",
                errors="replace",
                capture_output=True,
                timeout=args.timeout + 5,
                check=True,
            )
            reply = json.loads(process.stdout)
            result = reply.get("result", {})
            row = {
                "source": source,
                "status": result.get("status", "protocol_error"),
                "fields": sorted(result.get("data", {}).keys()),
                "error": result.get("error"),
            }
        except subprocess.TimeoutExpired:
            row = {"source": source, "status": "worker_timeout"}
        except Exception as error:
            row = {
                "source": source,
                "status": "worker_error",
                "error": type(error).__name__,
            }
        row["seconds"] = round(time.monotonic() - started, 2)
        results.append(row)
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(
            json.dumps(
                {
                    "observed_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
                    "results": results,
                },
                ensure_ascii=False,
                indent=2,
            ),
            encoding="utf-8",
        )
        print(json.dumps(row, ensure_ascii=False), flush=True)


if __name__ == "__main__":
    main()
