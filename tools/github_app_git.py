"""Commit and publish OtterTrove through the configured GitHub App.

This entry point deliberately has no user-identity fallback.  A commit is
created only after the App private key and installation settings are found.
Git configuration is supplied per subprocess, so global configuration is not
modified.
"""

from __future__ import annotations

import argparse
import base64
import json
import os
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass
from pathlib import Path
from typing import Any


ROOT = Path(__file__).resolve().parents[1]
API = "https://api.github.com"
ORGANIZATION = "OtterTrove"
REPOSITORY = "OtterTrove"
REMOTE_URL = f"https://github.com/{ORGANIZATION}/{REPOSITORY}.git"
BOT_NAME = "ottertrove[bot]"
BOT_EMAIL = "ottertrove[bot]@users.noreply.github.com"


class AppGitError(RuntimeError):
    """A safe, user-actionable workflow failure."""


@dataclass(frozen=True)
class AppConfig:
    app_id: str
    installation_id: str
    private_key: bytes


@dataclass(frozen=True)
class ApiResponse:
    status: int
    data: dict[str, Any]


def load_dotenv() -> None:
    """Load missing settings from the repository-local .env file only."""

    dotenv = ROOT / ".env"
    if not dotenv.is_file():
        return
    for raw_line in dotenv.read_text(encoding="utf-8").splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        name, value = line.split("=", 1)
        name = name.strip()
        if name and name not in os.environ:
            os.environ[name] = value.strip().strip('"').strip("'")


def private_key_bytes() -> bytes:
    """Find an explicitly configured App key without choosing a user key."""

    path_value = (
        os.environ.get("GITHUB_APP_PRIVATE_KEY_PATH")
        or os.environ.get("GITHUB_APP_PRIVATE_KEY_FILE")
    )
    if path_value:
        path = Path(os.path.expandvars(path_value)).expanduser()
        if not path.is_file():
            raise AppGitError("GITHUB_APP_PRIVATE_KEY_PATH does not point to a readable file")
        key = path.read_bytes()
    else:
        inline = os.environ.get("GITHUB_APP_PRIVATE_KEY")
        if not inline or "BEGIN" not in inline:
            raise AppGitError(
                "No GitHub App private key found. Set GITHUB_APP_PRIVATE_KEY_PATH "
                "or GITHUB_APP_PRIVATE_KEY before committing."
            )
        key = inline.replace("\\n", "\n").encode("utf-8")
    if b"PRIVATE KEY" not in key:
        raise AppGitError("The configured GitHub App key is not a PEM private key")
    return key


def app_config() -> AppConfig:
    load_dotenv()
    app_id = os.environ.get("GITHUB_APP_ID")
    installation_id = os.environ.get("GITHUB_APP_INSTALLATION_ID")
    if not app_id or not installation_id:
        raise AppGitError(
            "GITHUB_APP_ID and GITHUB_APP_INSTALLATION_ID are required; "
            "the workflow will not use a user identity."
        )
    return AppConfig(app_id, installation_id, private_key_bytes())


def app_jwt(config: AppConfig) -> str:
    try:
        import jwt
    except ImportError as exc:
        raise AppGitError("PyJWT is required to sign the GitHub App request") from exc
    now = int(time.time())
    try:
        encoded = jwt.encode(
            {"iat": now - 60, "exp": now + 540, "iss": config.app_id},
            config.private_key,
            algorithm="RS256",
        )
    except Exception as exc:
        raise AppGitError("The GitHub App private key could not sign a request") from exc
    return encoded.decode("ascii") if isinstance(encoded, bytes) else encoded


def api_request(
    method: str,
    path: str,
    token: str,
    payload: dict[str, Any] | None = None,
) -> ApiResponse:
    body = None
    headers = {
        "Accept": "application/vnd.github+json",
        "Authorization": f"Bearer {token}",
        "X-GitHub-Api-Version": "2022-11-28",
        "User-Agent": "ottertrove-github-app-workflow",
    }
    if payload is not None:
        body = json.dumps(payload).encode("utf-8")
        headers["Content-Type"] = "application/json"
    request = urllib.request.Request(API + path, data=body, headers=headers, method=method)
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            raw = response.read()
            status = response.status
    except urllib.error.HTTPError as error:
        raw = error.read()
        status = error.code
    try:
        data = json.loads(raw.decode("utf-8")) if raw else {}
    except json.JSONDecodeError:
        data = {"message": "GitHub returned a non-JSON response"}
    return ApiResponse(status, data if isinstance(data, dict) else {})


def app_token(config: AppConfig) -> tuple[str, dict[str, Any]]:
    jwt_token = app_jwt(config)
    app = api_request("GET", "/app", jwt_token)
    if app.status != 200 or str(app.data.get("id")) != config.app_id:
        raise AppGitError(f"GitHub App identity check failed (HTTP {app.status})")
    installation_path = f"/app/installations/{urllib.parse.quote(config.installation_id)}"
    installation = api_request("GET", installation_path, jwt_token)
    if installation.status != 200:
        message = installation.data.get("message", "unknown error")
        raise AppGitError(f"GitHub App installation check failed (HTTP {installation.status}: {message})")
    exchange = api_request("POST", installation_path + "/access_tokens", jwt_token)
    if exchange.status != 201 or not exchange.data.get("token"):
        message = exchange.data.get("message", "unknown error")
        raise AppGitError(f"Installation token exchange failed (HTTP {exchange.status}: {message})")
    return str(exchange.data["token"]), installation.data


def git(
    arguments: list[str],
    *,
    identity: bool = True,
    token: str | None = None,
) -> subprocess.CompletedProcess[str]:
    command = ["git"]
    if identity:
        command += [
            "-c",
            f"user.name={BOT_NAME}",
            "-c",
            f"user.email={BOT_EMAIL}",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "tag.gpgSign=false",
            "-c",
            "push.gpgSign=false",
        ]
    command += arguments
    environment = os.environ.copy()
    if identity:
        environment.update(
            {
                "GIT_AUTHOR_NAME": BOT_NAME,
                "GIT_AUTHOR_EMAIL": BOT_EMAIL,
                "GIT_COMMITTER_NAME": BOT_NAME,
                "GIT_COMMITTER_EMAIL": BOT_EMAIL,
            }
        )
    if token is not None:
        basic = base64.b64encode(f"x-access-token:{token}".encode("ascii")).decode("ascii")
        environment.update(
            {
                "GIT_CONFIG_COUNT": "1",
                "GIT_CONFIG_KEY_0": "http.https://github.com/.extraheader",
                "GIT_CONFIG_VALUE_0": f"AUTHORIZATION: basic {basic}",
            }
        )
    return subprocess.run(command, cwd=ROOT, env=environment, text=True, capture_output=True)


def run_git(arguments: list[str], *, token: str | None = None) -> str:
    result = git(arguments, token=token)
    if result.returncode:
        detail = (result.stderr or result.stdout).strip()
        raise AppGitError(f"git {' '.join(arguments)} failed: {detail}")
    return result.stdout.strip()


def ensure_origin() -> None:
    result = git(["remote", "get-url", "origin"])
    if result.returncode == 0:
        current = result.stdout.strip()
        if current.rstrip("/") not in {REMOTE_URL, REMOTE_URL[:-4]}:
            raise AppGitError("origin points to a different repository and was not changed")
        return
    run_git(["remote", "add", "origin", REMOTE_URL])


def target_repository(token: str) -> ApiResponse:
    return api_request("GET", f"/repos/{ORGANIZATION}/{REPOSITORY}", token)


def ensure_repository(token: str) -> None:
    existing = target_repository(token)
    if existing.status == 200:
        return
    if existing.status != 404:
        message = existing.data.get("message", "unknown error")
        raise AppGitError(f"Repository check failed (HTTP {existing.status}: {message})")
    created = api_request(
        "POST",
        f"/orgs/{ORGANIZATION}/repos",
        token,
        {"name": REPOSITORY, "description": "OtterTrove", "has_issues": True},
    )
    if created.status not in {200, 201}:
        message = created.data.get("message", "unknown error")
        raise AppGitError(
            f"Repository creation blocked (HTTP {created.status}: {message})"
        )


def commit(message: str) -> str:
    app_config()
    run_git(["add", "--all"])
    run_git(["commit", "--message", message])
    return run_git(["rev-parse", "HEAD"])


def push() -> str:
    config = app_config()
    token, _ = app_token(config)
    ensure_repository(token)
    ensure_origin()
    run_git(["push", "origin", "main"], token=token)
    return run_git(["rev-parse", "HEAD"])


def validate() -> None:
    config = app_config()
    token, installation = app_token(config)
    repositories = api_request("GET", "/installation/repositories?per_page=100", token)
    target = target_repository(token)
    print(f"App identity: HTTP 200, App ID {config.app_id}")
    account = installation.get("account", {}).get("login", "unknown")
    print(f"Installation: HTTP 200, account {account}")
    print(f"Installation token: HTTP 201")
    print(
        "Installation repositories: "
        f"HTTP {repositories.status}, count {repositories.data.get('total_count', 'unknown')}"
    )
    print(f"{ORGANIZATION}/{REPOSITORY}: HTTP {target.status}")


def parser() -> argparse.ArgumentParser:
    result = argparse.ArgumentParser(description=__doc__)
    commands = result.add_subparsers(dest="command", required=True)
    commit_parser = commands.add_parser("commit", help="stage and commit with the App identity")
    commit_parser.add_argument("--message", required=True)
    commands.add_parser("push", help="authenticate, create/check the repository, and push main")
    publish_parser = commands.add_parser("publish", help="commit, authenticate, create/check, and push")
    publish_parser.add_argument("--message", required=True)
    commands.add_parser("validate", help="validate App authentication and repository access")
    return result


def main() -> int:
    args = parser().parse_args()
    try:
        if args.command == "commit":
            print(f"Committed {commit(args.message)}")
        elif args.command == "push":
            print(f"Pushed {push()}")
        elif args.command == "publish":
            commit(args.message)
            print(f"Pushed {push()}")
        else:
            validate()
    except AppGitError as error:
        print(f"github-app-git: {error}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
