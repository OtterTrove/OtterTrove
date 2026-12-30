"""Bounded, versioned JSON-RPC worker. No database access or media directory writes."""

import base64
import contextlib
import errno
import hashlib
import importlib.util
import io
import json
import logging
import os
import sys
from functools import lru_cache
from http import HTTPStatus
from http.client import RemoteDisconnected
from pathlib import Path
from urllib.parse import urljoin, urlsplit

import requests
from PIL import Image, ImageOps

from .adapter_identifiers import split_identifier
from .cloudflare import CloudflareError
from .context import ACTIVE, Context
from .contract import Message
from .errors import (
    CredentialError,
    MovieNotFoundError,
    SiteBlocked,
    SitePermissionError,
)
from .registry import REGISTRY, SOURCES
from .types import MovieInfo

MAX_FRAME = 4 * 1024 * 1024
MAX_ASSET = 64 * 1024 * 1024
Image.MAX_IMAGE_PIXELS = 40_000_000


def load_provider(source):
    if source not in SOURCES:
        raise ValueError("Unknown source")
    # A fresh module namespace is the adapter instance: no request/cookie/config
    # survives into the next call on a pooled worker.
    path = Path(__file__).parent / "providers" / f"{source}.py"
    spec = importlib.util.spec_from_file_location(
        f"ottertrove_adapters.providers.{source}", path
    )
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def classify(error):
    if isinstance(error, CloudflareError):
        return error.status
    if isinstance(error, MovieNotFoundError):
        return "not_found"
    if isinstance(error, (CredentialError, SitePermissionError)):
        return "authentication_required"
    if isinstance(error, SiteBlocked):
        return "blocked"
    if isinstance(error, (ImportError, ModuleNotFoundError)):
        return "dependency_unavailable"
    if isinstance(error, requests.HTTPError):
        status = error.response.status_code if error.response is not None else 0
        return {
            404: "not_found",
            429: "rate_limited",
            401: "authentication_required",
            403: "blocked",
            451: "blocked",
        }.get(status, "network_error")
    if isinstance(error, requests.RequestException):
        return "network_error"
    if isinstance(error, TimeoutError):
        return "deadline_exceeded"
    return "parse_error"


def error_detail(error, status):
    """Only emit trusted status names and socket diagnoses, never exception text."""
    from socket import gaierror

    if isinstance(error, CloudflareError):
        return error.detail
    pending = [error]
    seen = set()
    causes = []
    while pending:
        exc = pending.pop()
        if not isinstance(exc, BaseException) or id(exc) in seen:
            continue
        seen.add(id(exc))
        causes.append(exc)
        response = getattr(exc, "response", None)
        code = getattr(response, "status_code", None)
        if isinstance(code, int) and 100 <= code <= 599:
            try:
                phrase = HTTPStatus(code).phrase
            except ValueError:
                phrase = ""
            return f"HTTP {code} {phrase}".rstrip()
        pending.extend(exc.args)
        pending.extend(
            (
                exc.__cause__ or exc.__context__,
                getattr(exc, "reason", None),
                getattr(exc, "original_error", None),
            )
        )
    for exc in causes:
        if isinstance(exc, RemoteDisconnected):
            continue
        if isinstance(exc, ConnectionResetError) or (
            isinstance(exc, OSError)
            and (
                exc.errno == errno.ECONNRESET or getattr(exc, "winerror", None) == 10054
            )
        ):
            return "连接被重置（ECONNRESET）"
    for cls, message in (
        (ConnectionRefusedError, "连接被拒绝"),
        (RemoteDisconnected, "对端关闭了连接，未收到 HTTP 响应"),
        (gaierror, "DNS 解析失败"),
        (requests.ConnectTimeout, "建立连接超时"),
        (requests.ReadTimeout, "读取响应超时"),
        (requests.exceptions.SSLError, "TLS 连接失败"),
        (requests.exceptions.ProxyError, "代理连接失败"),
        (requests.Timeout, "网络请求超时"),
    ):
        if any(isinstance(exc, cls) for exc in causes):
            return message
    return f"{type(error).__name__}: {status}"


def scrape(params):
    source, identifier = params["source"], params["identifier"]
    try:
        provider = load_provider(source)
        identity = params.get("identification")
        if identity:
            movie = MovieInfo(
                next(iter(identity["dvd_ids"]), None),
                cid=next(iter(identity["cids"]), None),
            )
        else:
            dvd_id, catalog_id = split_identifier(identifier)
            movie = MovieInfo(dvd_id, cid=catalog_id)
        provider.parse_data(movie)
        if not isinstance(movie.title, str) or not movie.title.strip():
            raise ValueError("解析完成但缺少有效标题")
        raw = {k: v for k, v in vars(movie).items() if v is not None}
        if "provider_genres" in REGISTRY[source]["cleaning"]:
            provider.clean_data(movie)
        data = normalize({k: v for k, v in vars(movie).items() if v is not None})
        return {
            "source": source,
            "status": "ok",
            "raw": raw,
            "data": data,
            "error": None,
        }
    except Exception as error:
        # Credentials and proxy URLs must never be exposed in error messages.
        status = classify(error)
        return {
            "source": source,
            "status": status,
            "raw": {},
            "data": {},
            "error": error_detail(error, status),
            **(
                {"diagnostic": error.diagnostic}
                if isinstance(error, CloudflareError)
                else {}
            ),
        }


@lru_cache(maxsize=1)
def _actress_aliases():
    aliases_path = Path(__file__).parent / "resources" / "actress_alias.json"
    aliases = json.loads(aliases_path.read_text(encoding="utf-8-sig"))
    return {
        alias: canonical for canonical, values in aliases.items() for alias in values
    }


@lru_cache(maxsize=1)
def _genre_converter():
    from opencc import OpenCC

    return OpenCC("t2s")


def normalize(raw):
    data = dict(raw)
    for key in ("cover", "big_cover", "preview_video"):
        if data.get(key):
            url = urljoin(raw.get("url", ""), str(data[key]))
            if urlsplit(url).scheme in ("https", "http"):
                data[key] = url
            else:
                data.pop(key, None)
    if data.get("preview_pics"):
        data["preview_pics"] = [
            urljoin(raw.get("url", ""), value)
            for value in data["preview_pics"]
            if urlsplit(urljoin(raw.get("url", ""), value)).scheme in ("http", "https")
        ]
    if data.get("actress"):
        data["actress"] = list(
            dict.fromkeys(
                _actress_aliases().get(name, name) for name in data["actress"]
            )
        )
    if data.get("genre_norm") or data.get("genre"):
        converter = _genre_converter()
        data["genre"] = list(
            dict.fromkeys(
                converter.convert(value)
                for value in (data.get("genre_norm") or data["genre"])
                if value
            )
        )
    if data.get("score") is not None:
        try:
            data["score"] = max(0, min(10, float(data["score"])))
        except (ValueError, TypeError):
            data.pop("score", None)
    return data


def session():
    client = requests.Session()
    client.trust_env = False
    ctx = ACTIVE.get()
    client.proxies = {"http": ctx.proxy, "https": ctx.proxy} if ctx.proxy else {}
    client.verify = ctx.tls_verify()
    from .scoped_cookies import attach

    attach(client, ctx)
    return client


def preview_cover(params):
    """Render the same poster crop as organization, without staging a file."""
    from .crop import crop

    url = params["url"]
    if urlsplit(url).scheme not in ("http", "https"):
        raise ValueError("Unsupported cover URL")
    with (
        session() as client,
        client.get(
            url, timeout=ACTIVE.get().remaining_timeout(), stream=True
        ) as response,
        io.BytesIO() as body,
        io.BytesIO() as encoded,
    ):
        response.raise_for_status()
        for chunk in response.iter_content(65536):
            ACTIVE.get().remaining_timeout()
            if body.tell() + len(chunk) > 12 * 1024 * 1024:
                raise ValueError("Cover exceeds preview limit")
            body.write(chunk)
        body.seek(0)
        with Image.open(body, formats=("JPEG", "PNG", "WEBP", "GIF")) as image:
            if image.width * image.height > 20_000_000:
                raise ValueError("Cover exceeds preview dimensions")
            poster, _ = crop(
                ImageOps.exif_transpose(image).convert("RGB"), params["ai_crop"]
            )
            poster.thumbnail((480, 640))
            poster.save(encoded, format="JPEG", quality=82)
        return {"jpeg": base64.b64encode(encoded.getvalue()).decode("ascii")}


def asset(params):
    url = params["url"]
    if urlsplit(url).scheme not in ("http", "https"):
        raise ValueError("Unsupported asset URL")
    directory = Path(params["staging_dir"]).resolve(strict=True)
    path = directory / params["name"]
    if path.parent != directory or path.name in (".", "..") or path.exists():
        raise ValueError("Invalid staging target")
    cache_name = (
        params.get("original_cache_name")
        or f"original-{hashlib.sha256(url.encode()).hexdigest()}.bin"
    )
    original = directory / cache_name
    if (
        original.parent != directory
        or original.name in (".", "..")
        or original.is_symlink()
        or original == path
    ):
        raise ValueError("Invalid original cache")
    try:
        expected = params.get("expected_original_sha256")
        if original.exists():
            with original.open("rb") as stream:
                cached = hashlib.file_digest(stream, "sha256").hexdigest()
            if not expected or cached != expected:
                original.unlink()
        if not original.exists():
            with (
                session() as client,
                client.get(
                    url, timeout=ACTIVE.get().remaining_timeout(), stream=True
                ) as response,
            ):
                response.raise_for_status()
                with original.open("xb") as output:
                    size = 0
                    for chunk in response.iter_content(65536):
                        size += len(chunk)
                        if size > MAX_ASSET:
                            raise ValueError("Asset exceeds 64 MiB")
                        output.write(chunk)
                    output.flush()
                    os.fsync(output.fileno())
        with original.open("rb") as stream:
            source_digest = hashlib.file_digest(stream, "sha256").hexdigest()
        if expected and source_digest != expected:
            raise ValueError("Original image changed during recovery")
        with Image.open(original) as source:
            image = ImageOps.exif_transpose(source).convert("RGB")
            crop = {"applied": False, "engine": "default", "reason": "未请求 AI 裁剪"}
            if params.get("poster"):
                from .crop import crop as crop_image

                image, crop = crop_image(image, params.get("ai_crop", False))
            image_format = params.get("image_format", "JPEG")
            if image_format not in ("JPEG", "PNG", "WEBP"):
                raise ValueError("Unsupported output image format")
            with path.open("xb") as output:
                image.save(output, image_format, quality=92)
                output.flush()
                os.fsync(output.fileno())
        with path.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        return {
            "path": str(path),
            "sha256": digest,
            "size": path.stat().st_size,
            "crop": crop,
            "source_sha256": source_digest,
        }
    except Exception:
        path.unlink(missing_ok=True)
        if original.exists() and not params.get("expected_original_sha256"):
            original.unlink()
        raise


def translate(params):
    from .translation import translate as run

    return run(params)


def test_proxy():
    from .base import Request

    if not ACTIVE.get().proxy:
        return {"ok": False, "message": "请先填写代理地址。"}
    client = Request()
    try:
        with client.get(
            "https://www.gstatic.com/generate_204",
            delay_raise=True,
            allow_redirects=False,
            stream=True,
        ) as response:
            if response.status_code == 204:
                return {"ok": True, "message": "已通过代理连接测试站点。"}
            message = f"测试站点应返回 HTTP 204，实际收到 HTTP {response.status_code}。"
    except requests.exceptions.SSLError:
        message = "无法验证 HTTPS 证书，请检查代理的证书配置。"
    except requests.exceptions.Timeout:
        message = "连接测试站点超时。"
    except requests.exceptions.ProxyError:
        message = "无法通过代理建立连接，请检查代理地址、端口和凭据。"
    except (requests.RequestException, OSError, ValueError):
        message = "请求失败，请检查代理配置及测试站点的可达性。"
    finally:
        client.session.close()
    return {"ok": False, "message": message}


def video_info(params):
    from pymediainfo import MediaInfo

    path = Path(params["path"])
    if not path.is_absolute() or not path.is_file():
        raise ValueError("Video path unavailable")
    info = MediaInfo.parse(path, mediainfo_options={"File_Referenced": "0"})
    main = next(iter(info.video_tracks), None)
    if main is None:
        raise ValueError("No readable video track")
    general = next(iter(info.general_tracks), None)

    def positive_integer(value):
        try:
            number = int(float(value))
        except (TypeError, ValueError, OverflowError):
            return None
        return number if number > 0 else None

    codecs = list(
        dict.fromkeys(track.format for track in info.audio_tracks if track.format)
    )
    return {
        "duration_ms": positive_integer(main.duration)
        or positive_integer(general.duration if general else None),
        "width": positive_integer(main.width),
        "height": positive_integer(main.height),
        "video_codec": main.format,
        "audio_codecs": codecs,
    }


def dispatch(message):
    if message.jsonrpc != "2.0" or message.protocol_version != 2:
        raise ValueError("Unsupported protocol")
    token = ACTIVE.set(
        Context.model_validate(
            {
                **message.params.get("settings", {}),
                **(
                    {"credential_source": message.params["source"]}
                    if message.method == "scrape"
                    else {}
                ),
                "deadline_ms": message.deadline_ms,
            }
        )
    )
    try:
        ACTIVE.get().remaining_timeout()
        match message.method:
            case "ping":
                result = {"protocol_version": 2, "sources": SOURCES}
                if message.params.get("validate_bundle"):
                    result["validation"] = validate_bundle()
                return result
            case "test_proxy":
                return test_proxy()
            case "scrape":
                return scrape(message.params)
            case "preview_cover":
                return preview_cover(message.params)
            case "asset":
                return asset(message.params)
            case "translate":
                return translate(message.params)
            case "video_info":
                return video_info(message.params)
            case _:
                raise ValueError("Unknown method")
    finally:
        ACTIVE.reset(token)


def validate_bundle():
    from pymediainfo import MediaInfo

    from .registry import RESOURCES

    root = Path(__file__).parent
    modules = {}
    resources = {}
    for source, descriptor in REGISTRY.items():
        try:
            path = root / "providers" / f"{source}.py"
            if (
                hashlib.sha256(path.read_bytes()).hexdigest()
                != descriptor["code_sha256"]
            ):
                raise ValueError("Provider checksum mismatch")
            module = load_provider(source)
            if not callable(module.parse_data):
                raise ValueError("Missing parser")
            modules[source] = "ok"
        except Exception as error:
            modules[source] = type(error).__name__
    for name, expected in RESOURCES.items():
        try:
            digest = hashlib.sha256(
                (root / "resources" / name).read_bytes()
            ).hexdigest()
            resources[name] = "ok" if digest == expected else "checksum_mismatch"
        except OSError:
            resources[name] = "missing"
    return {
        "valid": sys.version_info[:2] == (3, 12)
        and MediaInfo.can_parse()
        and all(value == "ok" for value in [*modules.values(), *resources.values()]),
        "python": f"{sys.version_info.major}.{sys.version_info.minor}.{sys.version_info.micro}",
        "modules": modules,
        "resources": resources,
    }


def main():
    # Windows pipes otherwise inherit a legacy ANSI code page, while the protocol
    # is UTF-8 on every platform, including frozen executables.
    sys.stdout.reconfigure(encoding="utf-8", errors="strict")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")
    logging.basicConfig(stream=sys.stderr, level=logging.WARNING)
    channel = sys.stdout
    while True:
        line = sys.stdin.buffer.readline(MAX_FRAME + 1)
        if not line:
            return
        if len(line) > MAX_FRAME:
            return
        request_id = None
        try:
            message = Message.model_validate_json(line)
            request_id = message.id
            with contextlib.redirect_stdout(sys.stderr):
                result = dispatch(message)
            reply = {"result": result}
        except Exception as error:
            reply = {"error": {"code": -32000, "message": type(error).__name__}}
        channel.write(
            json.dumps(
                {"jsonrpc": "2.0", "protocol_version": 2, "id": request_id, **reply},
                ensure_ascii=False,
            )
            + "\n"
        )
        channel.flush()


if __name__ == "__main__":
    main()
