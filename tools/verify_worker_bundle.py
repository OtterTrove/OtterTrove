"""Start the actual worker executable and verify every bundled adapter/resource."""
import argparse
import json
import subprocess
import sys
import time
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    parser.add_argument("--python", default=sys.executable)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    command = [args.python, "-u", str(args.worker)] if args.worker.suffix == ".py" else [str(args.worker)]
    request = {"jsonrpc": "2.0", "protocol_version": 2, "id": "bundle-check", "method": "ping",
               "deadline_ms": int(time.time() * 1000) + 60000, "params": {"validate_bundle": True}}
    process = subprocess.run(command, input=json.dumps(request) + "\n", text=True, encoding="utf-8",
                             capture_output=True, timeout=65, check=True)
    response = json.loads(process.stdout)
    if response.get("id") != request["id"] or response.get("protocol_version") != 2:
        raise SystemExit("Worker protocol mismatch")
    validation = response.get("result", {}).get("validation", {})
    if args.output:
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(json.dumps(validation, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(validation))
    if not validation.get("valid"):
        raise SystemExit("Packaged worker validation failed")


if __name__ == "__main__":
    main()
