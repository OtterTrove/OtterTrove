"""Read FANZA product metadata by content ID."""

import json
import re
from datetime import date
from urllib.parse import parse_qs, quote, urljoin, urlsplit

from lxml.etree import ParserError
from requests.exceptions import HTTPError, JSONDecodeError, RequestException

from ottertrove_adapters.base import Request, get_html, resp2html
from ottertrove_adapters.errors import (
    MovieNotFoundError,
    SiteBlocked,
    SitePermissionError,
)
from ottertrove_adapters.types import MovieInfo

_GRAPHQL_URL = "https://api.video.dmm.co.jp/graphql"
_CATALOG_BASE = "https://www.dmm.co.jp/digital/videoa/-/detail/=/"
_QUERY = """
query PpvContent($id: ID!) {
  ppvContent(id: $id) {
    id
    title
    duration
    deliveryStartDate
    description
    packageImage { mediumUrl largeUrl }
    sampleImages { imageUrl largeImageUrl }
    actresses { name }
    directors { name }
    genres { id name }
    maker { name }
    series { name }
  }
}
"""
_LABELS = {
    "cid": ("コンテンツid", "コンテンツ番号", "商品id", "品番", "商品番号", "cid"),
    "actress": ("出演者", "女優", "声優"),
    "genre": ("ジャンル",),
    "producer": ("メーカー", "サークル"),
    "director": ("監督",),
    "serial": ("シリーズ",),
    "plot": ("作品内容", "作品紹介", "あらすじ"),
    "duration": ("収録時間", "再生時間"),
    "publish_date": ("配信開始日", "発売日", "発売年月日"),
    "score": ("平均評価",),
    "mosaic": ("モザイク",),
}


def _normalize_cid(cid):
    text = cid.strip().casefold()
    if match := re.fullmatch(r"([a-z0-9_-]*?[a-z_])(\d+)([a-z]*)", text):
        prefix, number, suffix = match.groups()
        return (
            prefix
            + (number.lstrip("0") or "0")
            + ("" if suffix in {"bod", "dod"} else suffix)
        )
    return text


def _catalog_url(cid):
    return f"{_CATALOG_BASE}cid={quote(cid, safe='')}/"


def _text(value):
    return value.strip() if isinstance(value, str) else ""


def _objects(value):
    return (
        [item for item in value if isinstance(item, dict)]
        if isinstance(value, list)
        else []
    )


def _name(value):
    return _text(value.get("name")) if isinstance(value, dict) else ""


def _release_date(text):
    if match := re.search(r"(\d{4})[-/.年](\d{1,2})[-/.月](\d{1,2})", text):
        try:
            return date(*(int(part) for part in match.groups())).isoformat()
        except ValueError:
            pass
    return None


def _image_url(url, image, *fields):
    if not isinstance(image, dict):
        return None
    for field in fields:
        if value := _text(image.get(field)):
            try:
                link = urlsplit(urljoin(url, value))
            except ValueError:
                continue
            if link.scheme in {"http", "https"} and link.hostname:
                return link.geturl()
    return None


def _is_gate(page):
    title = page.xpath("string(//head/title)").casefold()
    return any(
        marker in title
        for marker in (
            "年齢認証",
            "年齢確認",
            "age verification",
            "age confirmation",
            "access denied",
            "just a moment",
        )
    ) or bool(page.xpath("//form[@id='challenge-form']"))


def _raise_access_error(response):
    if response.status_code == 401:
        raise SitePermissionError()
    if response.status_code in {403, 429}:
        raise SiteBlocked("FANZA denied access to the catalog", response)


def _detect_browser_gate(response):
    try:
        page = resp2html(response)
    except ParserError:
        return
    if _is_gate(page):
        raise SiteBlocked("FANZA requires browser verification", response)


def _digital_detail(movie):
    identifier = movie.cid
    client = Request()
    client.headers["Content-Type"] = "application/json"
    response = client.post(
        _GRAPHQL_URL,
        json.dumps(
            {
                "operationName": "PpvContent",
                "query": _QUERY,
                "variables": {"id": identifier},
            }
        ),
        delay_raise=True,
    )
    _raise_access_error(response)
    if response.status_code == 503:
        _detect_browser_gate(response)
    response.raise_for_status()
    try:
        payload = response.json()
    except JSONDecodeError:
        _detect_browser_gate(response)
        raise
    document = payload if isinstance(payload, dict) else {}
    data = document.get("data")
    entry = data.get("ppvContent") if isinstance(data, dict) else None
    if not isinstance(entry, dict):
        errors = document.get("errors")
        if isinstance(errors, list) and any(
            isinstance(error, dict)
            and isinstance(error.get("extensions"), dict)
            and error["extensions"].get("code") in {"UNAUTHENTICATED", "FORBIDDEN"}
            for error in errors
        ):
            raise SitePermissionError()
        raise MovieNotFoundError("fanza", identifier)

    cid, title = _text(entry.get("id")), _text(entry.get("title"))
    if not cid or _normalize_cid(cid) != _normalize_cid(identifier) or not title:
        raise MovieNotFoundError("fanza", identifier)

    movie.cid = cid
    movie.title = title
    movie.url = _catalog_url(cid)
    if seconds := re.fullmatch(r"\d+", str(entry.get("duration"))):
        movie.duration = str(int(seconds[0]) // 60)
    movie.publish_date = _release_date(_text(entry.get("deliveryStartDate")))
    movie.plot = _text(entry.get("description")) or None
    movie.producer = _name(entry.get("maker")) or None
    movie.serial = _name(entry.get("series")) or None
    movie.actress = [
        name for person in _objects(entry.get("actresses")) if (name := _name(person))
    ] or None
    movie.director = (
        ", ".join(
            name
            for person in _objects(entry.get("directors"))
            if (name := _name(person))
        )
        or None
    )
    movie.cover = _image_url(
        movie.url, entry.get("packageImage"), "largeUrl", "mediumUrl"
    )
    movie.preview_pics = [
        url
        for image in _objects(entry.get("sampleImages"))
        if (url := _image_url(movie.url, image, "largeImageUrl", "imageUrl"))
    ] or None

    genres = _objects(entry.get("genres"))
    pairs = []
    for genre in genres:
        genre_id = genre.get("id")
        if type(genre_id) is int:
            genre_id = str(genre_id)
        if (key := _text(genre_id)) and (name := _name(genre)):
            pairs.append((key, name))
    if pairs:
        movie.genre_id = [genre_id for genre_id, _ in pairs]
        movie.genre = [name for _, name in pairs]
    else:
        movie.genre = [name for genre in genres if (name := _name(genre))] or None


def _catalog_fields(page):
    values = {}
    for label in page.xpath("//dt | //tr/*[self::th or self::td][1]"):
        field = label.text_content().strip().rstrip(" :：").casefold()
        value = label.getnext()
        if value is not None and value.tag in {"dd", "td"}:
            values.setdefault(field, value)
    return {
        field: next((values[label] for label in labels if label in values), None)
        for field, labels in _LABELS.items()
    }


def _cid_from_url(url):
    if not url:
        return None
    parsed = urlsplit(url)
    if match := re.search(r"(?:^|/)cid=([a-zA-Z0-9_-]+)(?:/|$)", parsed.path):
        return match[1]
    if parsed.path.rstrip("/").endswith("/content"):
        return parse_qs(parsed.query).get("id", [None])[0]
    return None


def _html_detail(movie):
    identifier = movie.cid
    url = _catalog_url(identifier)
    try:
        page = get_html(url)
    except ParserError as error:
        raise MovieNotFoundError("fanza", identifier) from error
    except HTTPError as error:
        response = error.response
        if response is not None:
            if response.status_code == 404:
                raise MovieNotFoundError("fanza", identifier) from error
            _raise_access_error(response)
            if response.status_code == 503:
                _detect_browser_gate(response)
        raise
    if _is_gate(page):
        raise SiteBlocked("FANZA requires browser verification")

    fields = _catalog_fields(page)
    values = {
        field: node.text_content().strip()
        for field, node in fields.items()
        if node is not None
    }
    canonical = page.xpath("string((//link[@rel='canonical']/@href)[1])") or page.xpath(
        "string((//meta[@property='og:url']/@content)[1])"
    )
    cid = _cid_from_url(canonical) or values.get("cid")
    title = page.xpath("string((//h1[@id='title'] | //h1)[1])").strip()
    if not cid or _normalize_cid(cid) != _normalize_cid(identifier) or not title:
        raise MovieNotFoundError("fanza", identifier)

    movie.cid = cid
    movie.url = url
    movie.title = title
    movie.producer = values.get("producer")
    movie.director = values.get("director")
    movie.serial = values.get("serial")
    movie.plot = (
        values.get("plot")
        or page.xpath(
            "string((//*[@itemprop='description' and not(self::meta)])[1])"
        ).strip()
        or page.xpath(
            "string((//meta[@property='og:description']/@content)[1])"
        ).strip()
        or None
    )
    cover = page.xpath(
        "string((//a[@name='package-image']//img/@src)[1])"
    ) or page.xpath("string((//meta[@property='og:image']/@content)[1])")
    if cover:
        movie.cover = urljoin(url, cover)

    for field in ("actress", "genre"):
        node = fields[field]
        if node is not None:
            links = [
                label
                for link in node.xpath(".//a")
                if (label := link.text_content().strip())
            ]
            setattr(movie, field, links or ([values[field]] if values[field] else None))
    if (genres := fields["genre"]) is not None:
        movie.genre_id = [key for key in genres.xpath(".//a/@data-id") if key] or None

    if runtime := re.fullmatch(
        r"(\d+)\s*(?:分|minutes?)?", values.get("duration", ""), re.I
    ):
        movie.duration = str(int(runtime[1]))
    movie.publish_date = _release_date(values.get("publish_date", ""))
    if score := re.match(r"([0-5](?:\.\d+)?)(?=\s|分|/|$)", values.get("score", "")):
        if float(score[1]) <= 5:
            movie.score = f"{float(score[1]) * 2:g}"

    mosaic = values.get("mosaic", "")
    if mosaic in {"あり", "有り", "なし", "無し"}:
        movie.uncensored = mosaic in {"なし", "無し"}

    movie.preview_pics = [
        urljoin(url, href)
        for href in page.xpath("//a[@name='sample-image']/@href")
        if href
    ] or None
    trailer = page.xpath("string((//video/@src | //video/source/@src)[1])")
    if trailer:
        movie.preview_video = urljoin(url, trailer)


def parse_data(movie: MovieInfo):
    try:
        _digital_detail(movie)
    except MovieNotFoundError:
        _html_detail(movie)
    except RequestException as api_error:
        try:
            _html_detail(movie)
        except MovieNotFoundError as catalog_error:
            raise api_error from catalog_error
