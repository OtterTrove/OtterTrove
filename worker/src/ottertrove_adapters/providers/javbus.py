"""Parse a JavBus movie detail page."""

import re
from datetime import date
from urllib.parse import quote, urljoin, urlsplit

from lxml.etree import ParserError

from ottertrove_adapters.base import request_get, resp2html
from ottertrove_adapters.errors import MovieNotFoundError, SiteBlocked
from ottertrove_adapters.types import GenreMap, MovieInfo

base_url = "https://www.javbus.com"
_GENRES = GenreMap("genre_javbus.csv")
_LABELS = {
    "number": ("識別碼", "识别码", "品番", "id", "code"),
    "publish_date": ("發行日期", "发行日期", "発売日", "release date"),
    "duration": ("長度", "长度", "収録時間", "再生時間", "length", "runtime"),
    "director": ("導演", "导演", "監督", "director"),
    "producer": ("製作商", "制作商", "メーカー", "studio", "maker"),
    "publisher": ("發行商", "发行商", "レーベル", "label", "publisher"),
    "serial": ("系列", "シリーズ", "series"),
    "actress": ("演員", "演员", "出演者", "cast", "stars"),
}
_BLOCKED_TITLES = (
    "age verification",
    "age confirmation",
    "verify your age",
    "just a moment",
    "access denied",
    "attention required",
    "年齢認証",
    "年齢確認",
    "年齡驗證",
    "年龄验证",
)


def _details(info):
    values = {}
    for row in info.xpath("./p[span]"):
        label = row.xpath("./span[1]")[0]
        key = label.text_content().strip().rstrip(" :：").casefold()
        value = [label.tail or ""]
        for sibling in label.itersiblings():
            if isinstance(sibling.tag, str):
                value.append(sibling.text_content())
            value.append(sibling.tail or "")
        text = "".join(value).strip(" :：\r\n\t")
        if text:
            values[key] = text
    return {
        field: next((values[label] for label in labels if label in values), None)
        for field, labels in _LABELS.items()
    }


def _release_date(text):
    match = re.search(r"(\d{4})[-/.年](\d{1,2})[-/.月](\d{1,2})", text or "")
    if match:
        try:
            return date(*(int(part) for part in match.groups())).isoformat()
        except ValueError:
            pass
    return None


def parse_data(movie: MovieInfo):
    identifier = movie.dvdid
    url = f"{base_url}/{quote(identifier, safe='')}"
    response = request_get(url, delay_raise=True)
    if response.status_code in (401, 403, 429):
        raise SiteBlocked("JavBus denied access to the movie page", response)
    if response.status_code == 404:
        raise MovieNotFoundError("javbus", identifier)
    try:
        page = resp2html(response)
    except ParserError as error:
        response.raise_for_status()
        raise MovieNotFoundError("javbus", identifier) from error

    document_title = page.xpath("string(//head/title)").casefold()
    if any(marker in document_title for marker in _BLOCKED_TITLES) or page.xpath(
        "//form[@id='challenge-form']"
    ):
        raise SiteBlocked("JavBus requires browser verification", response)
    response.raise_for_status()

    for info in page.xpath(
        "//div[contains(concat(' ', normalize-space(@class), ' '), ' info ')]"
    ):
        details = _details(info)
        if (details["number"] or "").casefold() == identifier.casefold():
            break
    else:
        raise MovieNotFoundError("javbus", identifier)

    containers = info.xpath(
        "ancestor::div[contains(concat(' ', normalize-space(@class), ' '), ' container ')][1]"
    )
    detail = containers[0] if containers else info.getparent()
    heading = detail.xpath("string((./h3 | .//h3)[1])").strip()
    title = re.sub(
        rf"^{re.escape(details['number'])}(?:\s*[:：]\s*|\s+)",
        "",
        heading,
        count=1,
        flags=re.IGNORECASE,
    ).strip()
    if not title or title.casefold() == identifier.casefold():
        raise MovieNotFoundError("javbus", identifier)

    movie.url = url
    movie.title = title
    cover = detail.xpath(
        "string((.//a[contains(concat(' ', normalize-space(@class), ' '), ' bigImage ')]/@href)[1])"
    ) or detail.xpath(
        "string((.//div[contains(concat(' ', normalize-space(@class), ' '), ' screencap ')]//img/@src)[1])"
    )
    if cover:
        movie.cover = urljoin(url, cover)
    movie.director = details["director"]
    movie.producer = details["producer"]
    movie.publisher = details["publisher"]
    movie.serial = details["serial"]
    movie.publish_date = _release_date(details["publish_date"])
    match = re.fullmatch(
        r"\s*(\d+)\s*(?:分(?:鐘|钟)?|minutes?|mins?\.?)?\s*",
        details["duration"] or "",
        re.I,
    )
    if match:
        movie.duration = str(int(match[1]))

    genre_names, genre_ids = [], []
    for link in info.xpath(".//a[contains(@href, '/genre/')]"):
        name = link.text_content().strip()
        genre_id = urlsplit(link.get("href")).path.rstrip("/").rsplit("/", 1)[-1]
        if name and genre_id:
            genre_names.append(name)
            genre_ids.append(genre_id)
    movie.genre = genre_names or None
    movie.genre_id = genre_ids or None

    cast = {}
    for link in detail.xpath(
        ".//a[contains(concat(' ', normalize-space(@class), ' '), ' avatar-box ')]"
        " | .//div[contains(concat(' ', normalize-space(@class), ' '), ' info ')]"
        "//a[contains(@href, '/star/')]"
    ):
        image = link.xpath("string((.//img/@src)[1])")
        name = (
            link.text_content().strip()
            or link.xpath("string((.//img/@title)[1])").strip()
        )
        if name and (name not in cast or image):
            cast[name] = urljoin(url, image) if image else None
    movie.actress = list(cast) or ([details["actress"]] if details["actress"] else None)
    movie.actress_pics = {name: image for name, image in cast.items() if image} or None
    movie.preview_pics = [
        urljoin(url, link)
        for link in detail.xpath(
            ".//a[contains(concat(' ', normalize-space(@class), ' '), ' sample-box ')]/@href"
        )
        if link
    ] or None
    for script in page.xpath("//script[not(@src)]/text()"):
        if match := re.search(r"(?m)^\s*var\s+uc\s*=\s*([01])\s*;", script):
            movie.uncensored = match[1] == "1"
            break


def clean_data(movie: MovieInfo):
    translated = [name for key in (movie.genre_id or []) if (name := _GENRES.get(key))]
    if translated:
        movie.genre_norm = translated
    movie.genre_id = None
