"""Product pages from the DL.Getchu storefront."""

import re
from urllib.parse import urljoin, urlsplit

from ..base import request_get, resp2html
from ..errors import MovieNotFoundError, SiteBlocked
from ..types import MovieInfo

base_url = "https://dl.getchu.com"
_ITEM_PATH = re.compile(r"/i/item([0-9]+)/?")
_BLUE_LABEL = 'contains(concat(" ", normalize-space(@class), " "), " bluetext ")'
_SAMPLE_LINK = 'contains(concat(" ", normalize-space(@class), " "), " highslide ")'


def _metadata(page, name: str) -> str | None:
    value = page.xpath("string(//meta[@property=$name]/@content)", name=name).strip()
    return value or None


def _values(form):
    result = {}
    for cell in form.xpath(f".//td[{_BLUE_LABEL}]"):
        value = cell.getnext()
        if value is not None and value.tag == "td":
            result[cell.text_content().strip()] = value
    return result


def _text(values, name: str) -> str | None:
    value = values.get(name)
    return (value.text_content().strip() or None) if value is not None else None


def parse_data(movie: MovieInfo) -> None:
    match = re.fullmatch(r"GETCHU-([0-9]+)", movie.dvdid or "", re.IGNORECASE)
    if match is None:
        raise MovieNotFoundError(__name__, movie.dvdid)

    number = match[1]
    url = f"{base_url}/i/item{number}"
    response = request_get(url)
    page = resp2html(response, encoding="euc-jp")
    if page.xpath("normalize-space(//title)").casefold() in {
        "年齢確認",
        "age verification",
    }:
        raise SiteBlocked("DL.Getchu requires age verification", response)

    for item_url in (response.url, _metadata(page, "og:url")):
        if not item_url:
            continue
        item = _ITEM_PATH.fullmatch(urlsplit(item_url).path)
        if item is not None and item[1] != number:
            raise MovieNotFoundError(__name__, movie.dvdid)

    forms = page.xpath("//form[@action]")
    form = next(
        (
            form
            for form in forms
            if urlsplit(form.get("action")).path.rstrip("/") == "/cart"
        ),
        None,
    )
    if form is None:
        raise MovieNotFoundError(__name__, movie.dvdid)

    title = _metadata(page, "og:title") or form.xpath(
        "normalize-space((./div/table[2]//td/div)[1])"
    )
    if not title:
        raise MovieNotFoundError(__name__, movie.dvdid)

    values = _values(form)
    cover = _metadata(page, "og:image")
    author = _text(values, "作者")
    plot = _text(values, "作品内容")
    date = _text(values, "配信開始日")
    minutes = re.search(r"([0-9]+)\s*分", _text(values, "収録時間") or "")
    if minutes is None:
        minutes = re.search(r"(?m)^\s*・?収録動画\s*([0-9]+)\s*分", plot or "")

    movie.title = title
    movie.url = url
    movie.cover = urljoin(url, cover) if cover else None
    movie.producer = _text(values, "サークル")
    movie.publish_date = date.replace("/", "-") if date else None
    movie.actress = re.split(r"\s*[、,]\s*", author) if author else None
    movie.genre = (
        [
            text
            for link in values["趣向"].xpath(".//a")
            if (text := link.text_content().strip())
        ]
        if "趣向" in values
        else None
    )
    movie.plot = plot
    movie.duration = minutes[1] if minutes is not None else None
    movie.preview_pics = (
        list(
            dict.fromkeys(
                urljoin(url, link)
                for link in page.xpath(f"//a[{_SAMPLE_LINK}]/@href")
                if link
            )
        )
        or None
    )
