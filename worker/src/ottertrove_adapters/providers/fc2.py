"""Product pages served by the FC2 storefront."""

import re
from urllib.parse import urljoin, urlsplit

from ..base import request_get, resp2html
from ..errors import MovieNotFoundError, SiteBlocked
from ..types import MovieInfo

base_url = "https://adult.contents.fc2.com"
_ARTICLE = (
    '//*[contains(concat(" ", normalize-space(@class), " "), " items_article_left ")]'
)
_HEADING = './/*[contains(concat(" ", normalize-space(@class), " "), " items_article_headerInfo ")]//h3'
_ITEM_PATH = re.compile(r"/article/([0-9]+)/?")
_HIDDEN_STYLE = re.compile(
    r"(?:^|;)\s*(?:display\s*:\s*none|visibility\s*:\s*hidden)\b", re.I
)


def _visible_text(node) -> str:
    if (
        not isinstance(node.tag, str)
        or node.tag in {"script", "style", "template"}
        or "hidden" in node.attrib
        or node.get("aria-hidden", "").lower() == "true"
        or _HIDDEN_STYLE.search(node.get("style", ""))
    ):
        return ""
    parts = [node.text or ""]
    for child in node:
        parts.extend((_visible_text(child), child.tail or ""))
    return "".join(parts)


def _field(article, property_name: str) -> str | None:
    nodes = article.xpath(".//*[@itemprop=$name]", name=property_name)
    if not nodes:
        return None
    node = nodes[0]
    value = node.get("content") or node.get("datetime") or node.text_content()
    return value.strip() or None


def _duration(value: str | None) -> str | None:
    if not value:
        return None
    if minutes := re.fullmatch(r"([0-9]+)\s*(?:分|minutes?)?", value, re.IGNORECASE):
        return minutes[1]
    if clock := re.fullmatch(r"(?:(\d+):)?(\d+):[0-5]\d", value):
        return str(int(clock[1] or 0) * 60 + int(clock[2]))
    if iso := re.fullmatch(r"PT(?:(\d+)H)?(?:(\d+)M)?(?:(\d+)S)?", value):
        if any(iso.groups()):
            return str(int(iso[1] or 0) * 60 + int(iso[2] or 0))
    return None


def parse_data(movie: MovieInfo) -> None:
    match = re.fullmatch(r"FC2-(?:PPV-)?([0-9]+)", movie.dvdid or "", re.IGNORECASE)
    if match is None:
        raise MovieNotFoundError(__name__, movie.dvdid)

    number = match[1]
    url = f"{base_url}/article/{number}/"
    response = request_get(url)
    page = resp2html(response)
    if page.xpath("normalize-space(//title)").casefold() in {
        "年齢確認",
        "age verification",
    }:
        raise SiteBlocked("FC2 requires age verification", response)

    for link in (response.url, page.xpath("string(//link[@rel='canonical']/@href)")):
        if link:
            item = _ITEM_PATH.fullmatch(urlsplit(link).path)
            if item is not None and item[1] != number:
                raise MovieNotFoundError(__name__, movie.dvdid)

    articles = page.xpath(_ARTICLE)
    if not articles:
        raise MovieNotFoundError(__name__, movie.dvdid)
    article = articles[0]
    headings = article.xpath(_HEADING)
    title = _visible_text(headings[0]).strip() if headings else ""
    if not title:
        raise MovieNotFoundError(__name__, movie.dvdid)

    cover = page.xpath(
        "string(//meta[@property='og:image']/@content)"
    ) or article.xpath("string(.//img[@itemprop='image']/@src)")
    producer = _field(article, "seller") or _field(article, "author")
    date = _field(article, "datePublished")
    video = article.xpath(
        "string(.//*[@itemprop='trailer']//video/@src)"
    ) or article.xpath("string(.//*[@itemprop='trailer']//source/@src)")
    gallery = article.xpath(
        './/*[contains(concat(" ", normalize-space(@class), " "), " sample-images ")]//a/@href'
    )

    movie.title = title
    movie.url = url
    movie.cover = urljoin(url, cover) if cover else None
    movie.publish_date = date.replace("/", "-") if date else None
    movie.producer = producer
    movie.score = _field(article, "ratingValue")
    movie.duration = _duration(_field(article, "duration"))
    movie.genre = [
        text
        for node in article.xpath(".//*[@itemprop='genre']")
        if (text := (node.get("content") or node.text_content()).strip())
    ] or None
    movie.preview_pics = (
        list(dict.fromkeys(urljoin(url, image) for image in gallery if image)) or None
    )
    movie.preview_video = urljoin(url, video) if video else None
