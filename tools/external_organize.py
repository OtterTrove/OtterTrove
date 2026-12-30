"""Scan one work directory and prepare a plan for a single, exact identifier."""

import argparse
import http.client
import json
import os
import time
import urllib.parse
import uuid

base = urllib.parse.urlsplit(os.getenv("OTTERTROVE_API", "http://127.0.0.1:8766/v1"))
if (
    not base.hostname
    or base.scheme not in ("http", "https")
    or base.username
    or base.query
    or base.fragment
):
    raise SystemExit(
        "Expected an HTTP(S) API URL without credentials, query or fragment"
    )
transport = (
    http.client.HTTPSConnection
    if base.scheme == "https"
    else http.client.HTTPConnection
)
connection = transport(base.hostname, base.port, timeout=120)


def request(path, method="GET", body=None, key=None):
    data = None if body is None else json.dumps(body).encode()
    headers = {"Content-Type": "application/json"}
    token = os.getenv("OTTERTROVE_API_KEY")
    if token:
        headers["Authorization"] = "Bearer " + token
    if key:
        headers["Idempotency-Key"] = key
    for attempt in range(2):
        try:
            connection.request(method, base.path.rstrip("/") + path, data, headers)
            response = connection.getresponse()
            result = response.read()
            break
        except (OSError, http.client.HTTPException):
            connection.close()
            if attempt or (method != "GET" and not key):
                raise
            time.sleep(1)
    if not 200 <= response.status < 300:
        raise SystemExit(f"HTTP {response.status} {result.decode(errors='replace')}")
    return json.loads(result)


def job(kind, target, **params):
    key = str(uuid.uuid4())
    job_id = request("/jobs", "POST", {"kind": kind, **params}, key)["job_id"]
    print(f"Submitted {kind} · {target}", flush=True)
    while True:
        current = request("/jobs/" + job_id)["job"]
        if current["status"] == "succeeded":
            return current
        if current["status"] not in ("queued", "running"):
            result = current.get("result") or {}
            for failure in result.get("failures", []):
                print(failure.get("error", "Failed"))
            for warning in result.get("warnings", []):
                print(warning.get("error") if isinstance(warning, dict) else warning)
            raise SystemExit(
                f"{kind} · {target} · {current['status']} {current.get('error') or ''}"
            )
        time.sleep(1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", help="work directory name or full path")
    parser.add_argument("identifier", help="exact recognized identifier")
    parser.add_argument("--title", help="save a reviewed title before planning")
    parser.add_argument(
        "--apply", action="store_true", help="execute the plan, possibly moving files"
    )
    args = parser.parse_args()
    matches = [
        w
        for w in request("/work-directories")
        if args.work in (w["name"], w["path"], w["id"])
    ]
    if len(matches) != 1:
        raise SystemExit(
            "Expected one work directory. Check the name or use its full path."
        )
    work = matches[0]
    job("scan", work["name"], library_id=work["id"])
    query = urllib.parse.urlencode(
        {"library_id": work["id"], "q": args.identifier, "limit": 200}
    )
    page = request("/media?" + query)
    matches = [m for m in page["items"] if m["identifier"] == args.identifier]
    if (
        page["total"] > len(page["items"])
        or len(matches) != 1
        or matches[0]["phase"] == "organized"
    ):
        raise SystemExit(
            "Expected a unique unorganized match. Inspect GET /media first."
        )
    media_id = matches[0]["id"]
    job("scrape", args.identifier, media_ids=[media_id])
    path = "/media/" + media_id
    detail = request(path)
    print([(row["source"], row["status"]) for row in detail["sources"]])
    if args.title:
        request(
            path + "/review",
            "PUT",
            {"revision": detail["media"]["revision"], "fields": {"title": args.title}},
        )
    plan = request(path + "/plans", "POST")
    print(args.identifier, plan["mode"], plan["conflicts"], plan["warnings"])
    for operation in plan["operations"]:
        print(operation["kind"], operation["target"])
    if not args.apply or plan["conflicts"] or plan["warnings"]:
        print("Stopped at draft.")
        return
    plan_path = "/plans/" + plan["id"]
    request(plan_path + "/confirm", "POST")
    try:
        job("organize", args.identifier, plan_id=plan["id"])
    finally:
        for row in request(plan_path + "/journal")["operations"]:
            print(plan["operations"][row["position"]]["target"], row["status"])
    movies = request(
        "/library-movies?" + urllib.parse.urlencode({"q": args.identifier})
    )
    for movie in movies["items"]:
        print(movie["identifier"], movie["title"], movie["library_name"])


if __name__ == "__main__":
    try:
        main()
    finally:
        connection.close()
