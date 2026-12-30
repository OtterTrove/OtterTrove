"""Apply source credentials at the HTTP transport boundary, including redirect hops."""

import time
from functools import wraps
from urllib.parse import urlsplit

from .context import ScopedCookie
from .registry import REGISTRY


def matches(cookie, host, path, secure, now):
    domain = cookie.domain.lower().lstrip(".")
    return (
        (host == domain or (not cookie.host_only and host.endswith("." + domain)))
        and (
            path == cookie.path
            or (
                path.startswith(cookie.path)
                and (
                    cookie.path.endswith("/")
                    or path[len(cookie.path) :].startswith("/")
                )
            )
        )
        and (not cookie.secure or secure)
        and (cookie.expires is None or cookie.expires > now)
    )


def attach(client, ctx):
    policy = REGISTRY.get(ctx.credential_source, {})
    host = policy.get("cookie_host")
    if not host:
        return
    records = ctx.scoped_cookies or [
        ScopedCookie(
            name=k, value=v, domain=host, host_only=True, path="/", secure=True
        )
        for k, v in ctx.cookies.items()
    ]
    if not records:
        return
    names = {c.name for c in records}

    def guard(send):
        @wraps(send)
        def scoped(request, **kwargs):
            url = urlsplit(request.url)
            # Never expose credentials to an asset CDN, alternate port or downgraded redirect.
            eligible = (
                url.scheme == "https"
                and url.hostname == host
                and url.port in (None, 443)
            )
            pairs = [
                pair.strip()
                for pair in request.headers.get("Cookie", "").split(";")
                if pair.strip() and pair.strip().partition("=")[0] not in names
            ]
            if eligible:
                for c in sorted(records, key=lambda item: -len(item.path)):
                    if matches(c, host, url.path or "/", True, time.time()):
                        pairs.append(f"{c.name}={c.value}")
            if pairs:
                request.headers["Cookie"] = "; ".join(pairs)
            else:
                request.headers.pop("Cookie", None)
            return send(request, **kwargs)

        return scoped

    for adapter in set(client.adapters.values()):
        adapter.send = guard(adapter.send)
