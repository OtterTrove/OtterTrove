"""Read search results and article metadata from JavFree."""

import re
from urllib.parse import urlencode, urljoin, urlsplit

from lxml.html import HtmlElement

from ottertrove_adapters import base
from ottertrove_adapters.errors import MovieNotFoundError, SiteBlocked
from ottertrove_adapters.types import MovieInfo

SOURCE = "javfree"
BASE_URL = "https://javfree.me"
_ENTRY_TITLE = "contains(concat(' ', normalize-space(@class), ' '), ' entry-title ')"
_ENTRY_CONTENT = (
    "contains(concat(' ', normalize-space(@class), ' '), ' entry-content ')"
)
_METADATA_LINE = re.compile(
    r"^(?:品番|作品番号|番号|発売日|配信日|公開日|販売日|出演者?|女優|"
    r"catalog number|release date|code|date|actress|cast|url)\s*[:：]",
    re.IGNORECASE,
)
_DATE_LINE = re.compile(r"\d{4}(?:[-/.]\d{1,2}[-/.]\d{1,2}|年\d{1,2}月\d{1,2}日)")


def get_html(url: str) -> HtmlElement:
    return base.get_html(url)


def _heading_prefix(identifier: str) -> re.Pattern:
    number = re.escape(identifier)
    return re.compile(
        rf"^(?:\[(?![a-z0-9]+-\d)[^\]\r\n]+\]\s*)*"
        rf"(?:\[\s*{number}\s*\]|{number}(?![a-z0-9-]))\s*(?:[-:：–—]\s*)?",
        re.IGNORECASE,
    )


def _check_access(page: HtmlElement) -> None:
    title = page.xpath("string(//head/title)").strip().casefold()
    if title in {"age verification", "access denied", "年齢認証"}:
        raise SiteBlocked("JavFree requires interactive verification")


def _text_with_breaks(node: HtmlElement) -> str:
    chunks = [re.sub(r"\s+", " ", node.text or "")]
    for child in node:
        if child.tag == "br":
            chunks.append("\n")
        elif isinstance(child.tag, str) and child.tag not in {"script", "style"}:
            if child.tag in {"div", "li", "p"}:
                chunks.extend(("\n", _text_with_breaks(child), "\n"))
            else:
                chunks.append(_text_with_breaks(child))
        chunks.append(re.sub(r"\s+", " ", child.tail or ""))
    return "".join(chunks)


def _plot(content: HtmlElement, identifier: str) -> str | None:
    lines = []
    for quote in content.xpath(".//blockquote"):
        for text in _text_with_breaks(quote).splitlines():
            line = text.strip()
            if (
                line
                and line.strip("[] ").casefold() != identifier.casefold()
                and not _METADATA_LINE.match(line)
                and not _DATE_LINE.fullmatch(line)
                and not re.fullmatch(r"(?:https?://|www\.)\S+", line, re.IGNORECASE)
            ):
                lines.append(line)
    return "\n".join(lines) or None


def parse_data(movie: MovieInfo) -> None:
    identifier = movie.dvdid
    if not identifier:
        raise MovieNotFoundError(SOURCE, identifier)

    prefix = _heading_prefix(identifier)
    search = get_html(f"{BASE_URL}/?{urlencode({'s': identifier})}")
    _check_access(search)
    for heading in search.xpath(f"//article//h2[{_ENTRY_TITLE}]"):
        if not prefix.match(heading.text_content().strip()):
            continue
        href = heading.xpath("string((.//a[@href])[1]/@href)").strip()
        if not href:
            continue
        detail_url = urljoin(BASE_URL, href)
        origin = urlsplit(detail_url)
        if origin.scheme == "https" and origin.netloc == urlsplit(BASE_URL).netloc:
            break
    else:
        raise MovieNotFoundError(SOURCE, identifier)

    detail = get_html(detail_url)
    _check_access(detail)
    heading = detail.xpath(f"string((//h1[{_ENTRY_TITLE}])[1])").strip()
    match = prefix.match(heading)
    title = heading[match.end() :].strip() if match else ""
    if not title:
        raise MovieNotFoundError(SOURCE, identifier)

    movie.title = title
    movie.url = detail_url
    cover = detail.xpath("string((//meta[@property='og:image'])[1]/@content)").strip()
    contents = detail.xpath(f"//div[{_ENTRY_CONTENT}]")
    if not contents:
        movie.cover = urljoin(detail_url, cover) if cover else None
        return

    content = contents[0]
    images = []
    for image in content.xpath(".//img"):
        src = image.get("data-src") or image.get("src")
        if src and src.strip():
            url = urljoin(detail_url, src.strip())
            if urlsplit(url).scheme in {"https", "http"}:
                images.append(url)
    movie.cover = urljoin(detail_url, cover) if cover else next(iter(images), None)
    movie.preview_pics = (
        list(dict.fromkeys(url for url in images if url != movie.cover)) or None
    )
    actor_nodes = content.xpath(
        ".//*[@itemprop='actor'] | .//a[contains(@href, '/actress/')]"
    )
    actresses = [actor.text_content().strip() for actor in actor_nodes]
    movie.actress = [actress for actress in actresses if actress] or None
    movie.plot = _plot(content, identifier)
