"""Read Prestige's product detail or exact-SKU public catalog result."""

import re
from datetime import date
from urllib.parse import quote, urlencode, urljoin, urlsplit, urlunsplit

from lxml.html import HtmlElement
from requests import HTTPError

from ottertrove_adapters.base import request_get, resp2html
from ottertrove_adapters.errors import MovieNotFoundError, SiteBlocked
from ottertrove_adapters.types import MovieInfo

SOURCE = "prestige"
BASE_URL = "https://www.prestige-av.com"
_RATIO_IMAGE = "contains(concat(' ', normalize-space(@class), ' '), ' c-ratio-image ')"
_DETAIL_LABELS = {
    "品番",
    "収録時間",
    "発売日",
    "出演者",
    "ジャンル",
    "シリーズ",
    "メーカー",
    "作品紹介",
    "修正",
}


def _date(value: str) -> str | None:
    match = re.match(r"(\d{4})[-./年](\d{1,2})[-./月](\d{1,2})", value)
    if match:
        try:
            return date(*map(int, match.groups())).isoformat()
        except ValueError:
            pass
    return None


def _minutes(value: str | int | None) -> str | None:
    match = re.fullmatch(r"([0-9]+)\s*(?:分)?", str(value).strip())
    return match.group(1) if match else None


def _row_text(rows: dict[str, HtmlElement], label: str) -> str:
    value = rows.get(label)
    return value.text_content().strip() if value is not None else ""


def _row_list(rows: dict[str, HtmlElement], label: str) -> list[str] | None:
    value = rows.get(label)
    if value is None:
        return None
    names = [anchor.text_content() for anchor in value.xpath(".//a")]
    return [
        name.strip()
        for name in (names or re.split(r"[,、，]", value.text_content()))
        if name.strip()
    ] or None


def _html_detail(movie: MovieInfo, identifier: str, url: str) -> bool:
    try:
        response = request_get(url)
        response.raise_for_status()
    except HTTPError as failure:
        if failure.response is not None and failure.response.status_code == 404:
            return False
        raise

    if not response.content.strip():
        return False
    page = resp2html(response)
    window_title = page.xpath("string(//head/title)").strip().casefold()
    if window_title in {"age verification", "access denied", "年齢認証", "年齢確認"}:
        raise SiteBlocked("Prestige requires interactive verification", response)

    rows = {}
    for label in page.xpath("//p | //th | //dt"):
        name = label.text_content().strip().rstrip(":：").strip()
        if name not in _DETAIL_LABELS:
            continue
        value = label.getnext()
        if value is not None and value.tag in {"p", "div", "td", "dd"}:
            rows.setdefault(name, value)

    sku = (
        _row_text(rows, "品番")
        or page.xpath("string((//meta[@itemprop='sku'])[1]/@content)").strip()
    )
    if sku.casefold() != identifier.casefold():
        return False
    heading = page.xpath("string((//h1)[1])").strip()
    title = re.sub(
        rf"^{re.escape(sku)}(?![a-z0-9-])\s*(?:[-:：–—]\s*)?",
        "",
        heading,
        flags=re.IGNORECASE,
    ).strip()
    if not title:
        return False

    path = page.xpath(f"string((//*[{_RATIO_IMAGE}]//img)[1]/@src)").strip()
    cover = urlsplit(urljoin(url, path)) if path else None
    movie.title = title
    movie.url = url
    movie.dvdid = sku
    movie.cover = (
        urlunsplit((cover.scheme, cover.netloc, cover.path, "", "")) if cover else None
    )
    movie.duration = _minutes(_row_text(rows, "収録時間"))
    movie.publish_date = _date(_row_text(rows, "発売日"))
    movie.actress = _row_list(rows, "出演者")
    movie.genre = _row_list(rows, "ジャンル")
    movie.serial = _row_text(rows, "シリーズ") or None
    movie.producer = _row_text(rows, "メーカー") or None
    synopsis = page.xpath("string((//*[@itemprop='description'])[1])").strip()
    movie.plot = synopsis or _row_text(rows, "作品紹介") or None

    pictures = page.xpath("//*[@id='sample-images']//img/@src")
    movie.preview_pics = (
        list(dict.fromkeys(urljoin(url, src) for src in pictures)) or None
    )
    editing = _row_text(rows, "修正")
    if editing in {"無修正", "なし"}:
        movie.uncensored = True
    elif editing in {"修正あり", "有修正", "あり"}:
        movie.uncensored = False
    return True


def _media(path: str) -> str:
    if urlsplit(path).netloc or path.startswith("/api/media/"):
        return urljoin(BASE_URL, path)
    return urljoin(f"{BASE_URL}/api/media/", path.lstrip("/"))


def _catalog_detail(movie: MovieInfo, identifier: str) -> None:
    response = request_get(
        f"{BASE_URL}/api/search?{urlencode({'keyword': identifier})}"
    )
    response.raise_for_status()
    hits = response.json()["hits"]["hits"]
    for hit in hits:
        entry = hit.get("_source") or {}
        sku = entry.get("deliveryItemId")
        uid = entry.get("productUuid")
        if (
            isinstance(sku, str)
            and sku.strip().casefold() == identifier.casefold()
            and isinstance(uid, str)
            and re.fullmatch(r"[A-Za-z0-9_-]+", uid)
        ):
            break
    else:
        raise MovieNotFoundError(SOURCE, identifier)

    product_response = request_get(f"{BASE_URL}/api/product/{uid}")
    product_response.raise_for_status()
    product = product_response.json()
    title = product.get("title")
    if not isinstance(title, str) or not title.strip():
        raise MovieNotFoundError(SOURCE, identifier)

    skus = [record for record in (product.get("sku") or []) if isinstance(record, dict)]
    numbered = [
        record for record in skus if isinstance(record.get("deliveryItemId"), str)
    ]
    if numbered:
        selected = next(
            (
                record
                for record in numbered
                if record["deliveryItemId"].strip().casefold() == identifier.casefold()
            ),
            None,
        )
        if selected is None:
            raise MovieNotFoundError(SOURCE, identifier)
    else:
        selected = skus[0] if len(skus) == 1 else {}

    cover = (product.get("packageImage") or {}).get("path")
    release = selected.get("salesStartAt") or ""
    movie.title = title.strip()
    movie.url = f"{BASE_URL}/goods/{uid}"
    movie.dvdid = sku.strip()
    movie.duration = _minutes(product.get("playTime"))
    movie.publish_date = _date(release) if isinstance(release, str) else None
    movie.cover = _media(cover) if isinstance(cover, str) and cover.strip() else None
    description = product.get("description")
    if isinstance(description, str):
        movie.plot = description.strip() or None


def parse_data(movie: MovieInfo) -> None:
    identifier = movie.dvdid
    if not identifier:
        raise MovieNotFoundError(SOURCE, identifier)

    url = f"{BASE_URL}/goods/goods_detail.php?sku={quote(identifier, safe='')}"
    if not _html_detail(movie, identifier, url):
        _catalog_detail(movie, identifier)
