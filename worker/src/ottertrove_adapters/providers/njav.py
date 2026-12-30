"""Read NJAV metadata after matching the title number in search results."""

import re
from urllib.parse import urlencode, urljoin, urlsplit

from lxml.html import HtmlElement

from ottertrove_adapters.base import get_html
from ottertrove_adapters.errors import MovieNotFoundError, SiteBlocked
from ottertrove_adapters.types import MovieInfo

SOURCE = "njav"
BASE_URL = "https://njav.tv"
LANGUAGE_URL = f"{BASE_URL}/ja/"
_CLASS = "contains(concat(' ', normalize-space(@class), ' '), ' {} ')"


def _identifier_pattern(identifier: str) -> re.Pattern:
    fc2 = re.fullmatch(r"FC2-(?:PPV-)?([0-9]+)", identifier, re.IGNORECASE)
    number = rf"FC2-(?:PPV-)?{fc2.group(1)}" if fc2 else re.escape(identifier)
    return re.compile(
        rf"(?<![a-z0-9_-]){number}(?![a-z0-9_-])", re.IGNORECASE | re.ASCII
    )


def _check_access(page: HtmlElement) -> None:
    title = page.xpath("string(//head/title)").strip().casefold()
    if title in {"age verification", "access denied", "年齢認証"}:
        raise SiteBlocked("NJAV requires interactive verification")


def search_video(movie: MovieInfo) -> str:
    identifier = movie.dvdid
    if not identifier:
        raise MovieNotFoundError(SOURCE, identifier)

    pattern = _identifier_pattern(identifier)
    page = get_html(f"{LANGUAGE_URL}search?{urlencode({'keyword': identifier})}")
    _check_access(page)
    box, detail = map(_CLASS.format, ("box-item", "detail"))
    for anchor in page.xpath(f"//*[{box}]//*[{detail}]//a[@href]"):
        title = anchor.text_content().strip() or anchor.get("title", "")
        if pattern.search(title):
            href = anchor.get("href").strip()
            target = urlsplit(urljoin(LANGUAGE_URL, href))
            if (
                href
                and target.scheme == "https"
                and target.netloc == urlsplit(BASE_URL).netloc
            ):
                return href
    raise MovieNotFoundError(SOURCE, identifier)


def _text(element: HtmlElement | None) -> str | None:
    if element is not None:
        return element.text_content().strip() or None
    return None


def _field(data: dict[str, HtmlElement], *labels: str) -> str | None:
    return next((value for label in labels if (value := _text(data.get(label)))), None)


def _names(data: dict[str, HtmlElement], *labels: str) -> list[str] | None:
    for label in labels:
        node = data.get(label)
        if node is not None:
            links = [link.text_content() for link in node.xpath(".//a")]
            names = links or re.split(r"[,、，]", node.text_content())
            return [name.strip() for name in names if name.strip()] or None
    return None


def _duration(value: str | None) -> str | None:
    if not value:
        return None
    iso = re.fullmatch(r"PT(?:(\d+)H)?(?:(\d+)M)?(?:(\d+)S)?", value)
    if iso and any(iso.groups()):
        hours, minutes, _ = (int(part or 0) for part in iso.groups())
        return str(hours * 60 + minutes)
    clock = re.fullmatch(r"(?:(\d+):)?(\d+):(\d{2})", value)
    if clock:
        return str(int(clock.group(1) or 0) * 60 + int(clock.group(2)))
    minutes = re.fullmatch(r"(\d+)\s*(?:分|minutes?|min)?", value, re.IGNORECASE)
    return minutes.group(1) if minutes else None


def parse_data(movie: MovieInfo) -> None:
    href = search_video(movie)
    url = urljoin(LANGUAGE_URL, href)
    page = get_html(url)
    _check_access(page)
    title = page.xpath("string((//h1)[1])").strip()
    if not title:
        raise MovieNotFoundError(SOURCE, movie.dvdid)

    detail_fields = {
        label.text_content().strip().rstrip("：:").strip(): label.getnext()
        for label in page.xpath(
            "//dt[following-sibling::*[1][self::dd]] | "
            "//th[following-sibling::*[1][self::td]]"
        )
    }
    identifier = _field(detail_fields, "品番", "作品番号", "番号")
    if identifier and not _identifier_pattern(movie.dvdid).fullmatch(identifier):
        raise MovieNotFoundError(SOURCE, movie.dvdid)
    prefix = _identifier_pattern(movie.dvdid).search(title)
    if prefix and not title[: prefix.start()].strip("[ "):
        title = title[prefix.end() :].lstrip("] :：–—-")
    if not title:
        raise MovieNotFoundError(SOURCE, movie.dvdid)

    image = page.xpath("string((//meta[@property='og:image'])[1]/@content)").strip()
    if not image:
        image = page.xpath("string((//video[@poster])[1]/@poster)").strip()
    plot = page.xpath("string((//*[@itemprop='description'])[1])").strip()
    if not plot:
        plot = page.xpath("string((//meta[@name='description'])[1]/@content)").strip()
    runtime = page.xpath("string((//meta[@itemprop='duration'])[1]/@content)").strip()

    movie.title = title
    movie.url = url
    movie.cover = urljoin(url, image) if image else None
    movie.plot = plot or _field(detail_fields, "あらすじ", "説明")
    movie.duration = _duration(
        runtime or _field(detail_fields, "収録時間", "再生時間", "長さ")
    )
    movie.actress = _names(detail_fields, "女優", "出演者", "出演")
    movie.genre = _names(detail_fields, "ジャンル", "カテゴリー")
    movie.producer = _field(detail_fields, "メーカー", "制作")
    movie.publisher = _field(detail_fields, "レーベル")
    movie.serial = _field(detail_fields, "シリーズ")
    movie.publish_date = _field(detail_fields, "配信日", "発売日", "公開日")
    movie.magnet = (
        list(dict.fromkeys(page.xpath("//a[starts-with(@href, 'magnet:?')]/@href")))
        or None
    )

    sample = _CLASS.format("sample")
    pictures = page.xpath(f"//*[{sample}]//img/@src")
    movie.preview_pics = (
        list(dict.fromkeys(urljoin(url, src) for src in pictures)) or None
    )
    preview = page.xpath(
        f"string((//*[{sample}]//video/@src | //*[{sample}]//video/source/@src)[1])"
    ).strip()
    movie.preview_video = urljoin(url, preview) if preview else None

    editing = _field(detail_fields, "修正", "モザイク")
    if editing in {"無修正", "なし"}:
        movie.uncensored = True
    elif editing in {"修正あり", "有修正", "あり"}:
        movie.uncensored = False
