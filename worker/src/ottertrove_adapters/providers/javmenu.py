"""Read metadata from JavMenu's numbered detail pages."""

import re
from urllib.parse import quote, urljoin, urlsplit

from lxml.html import HtmlElement

from ottertrove_adapters.base import get_html
from ottertrove_adapters.errors import MovieNotFoundError, SiteBlocked
from ottertrove_adapters.types import MovieInfo

SOURCE = "javmenu"
BASE_URL = "https://javmenu.com"
_CLASS = "contains(concat(' ', normalize-space(@class), ' '), ' {} ')"
_LABELS = {
    "番號": "identifier",
    "番号": "identifier",
    "品番": "identifier",
    "發布日期": "publish_date",
    "发布日期": "publish_date",
    "發行日期": "publish_date",
    "发行日期": "publish_date",
    "発売日": "publish_date",
    "時長": "duration",
    "时长": "duration",
    "片長": "duration",
    "片长": "duration",
    "製作商": "producer",
    "制作商": "producer",
    "メーカー": "producer",
    "系列": "serial",
    "シリーズ": "serial",
    "演員": "actress",
    "演员": "actress",
    "女優": "actress",
    "類別": "genre",
    "类别": "genre",
    "ジャンル": "genre",
}


def _facts(card: HtmlElement) -> dict[str, str | list[str] | None]:
    facts = {}
    for label in card.xpath(".//th | .//dt | .//b | .//strong | .//span"):
        field = _LABELS.get(label.text_content().strip().rstrip(":：").strip())
        if not field or field in facts:
            continue

        sibling = label.getnext()
        tail = (label.tail or "").strip().lstrip(":：").strip()
        if tail:
            value, links = tail, []
        elif sibling is not None and sibling.tag in {"td", "dd", "div", "a", "span"}:
            value = sibling.text_content().strip()
            links = sibling.xpath(".//a")
            for following in label.itersiblings():
                if following.tag != "a":
                    break
                links.append(following)
        else:
            continue

        if field in {"actress", "genre"}:
            names = [link.text_content() for link in links]
            facts[field] = [
                name.strip()
                for name in (names or re.split(r"[、,，]", value))
                if name.strip()
            ] or None
        elif value:
            facts[field] = value
    return facts


def _cover(page: HtmlElement, url: str) -> str | None:
    lazy_class = _CLASS.format("lazy")
    for image in page.xpath(f"//img[@itemprop='image' or {lazy_class}]"):
        for src in (image.get("data-src"), image.get("src")):
            if not src or not src.strip():
                continue
            cover = urljoin(url, src.strip())
            target = urlsplit(cover)
            name = target.path.rsplit("/", 1)[-1].casefold()
            if target.scheme in {"http", "https"} and not name.startswith(
                ("loading", "placeholder")
            ):
                return cover
    fallback = page.xpath("string((//meta[@property='og:image'])[1]/@content)").strip()
    return urljoin(url, fallback) if fallback else None


def _number(identifier: str) -> str:
    return re.sub(r"^fc2-ppv-", "fc2-", identifier.strip().casefold())


def parse_data(movie: MovieInfo) -> None:
    identifier = movie.dvdid
    if not identifier:
        raise MovieNotFoundError(SOURCE, identifier)

    url = f"{BASE_URL}/{quote(identifier, safe='')}/"
    page = get_html(url)
    window_title = page.xpath("string(//head/title)").strip().casefold()
    if window_title in {"age verification", "access denied", "年齢認証"}:
        raise SiteBlocked("JavMenu requires interactive verification")

    heading = page.xpath("string((//h1)[1])").strip()
    if not heading:
        raise MovieNotFoundError(SOURCE, identifier)

    card_body = _CLASS.format("card-body")
    cards = page.xpath(f"//div[{card_body}]")
    card = next(
        (card for card in cards if re.search("影片[资資]料", card.text_content())), page
    )
    facts = _facts(card)
    catalog_id = facts.get("identifier")
    if catalog_id and _number(catalog_id) != _number(identifier):
        raise MovieNotFoundError(SOURCE, identifier)

    title = re.sub(
        rf"^\[?{re.escape(catalog_id or identifier)}(?![a-z0-9-])\]?\s*(?:[:：–—]\s*)?",
        "",
        heading,
        flags=re.IGNORECASE,
    ).strip()
    if not title:
        raise MovieNotFoundError(SOURCE, identifier)

    duration = re.search(r"[0-9]+", facts.get("duration", ""))
    movie.title = title
    movie.url = url
    movie.cover = _cover(page, url)
    movie.publish_date = facts.get("publish_date")
    movie.duration = duration.group() if duration else None
    movie.producer = facts.get("producer")
    movie.serial = facts.get("serial")
    movie.actress = facts.get("actress")
    movie.genre = facts.get("genre")
