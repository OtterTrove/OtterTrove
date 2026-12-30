"""Search and verify AirAV detail pages by their displayed catalog number."""

import re
from urllib.parse import parse_qs, urlencode, urljoin, urlsplit

from requests import HTTPError

from ..base import Request, resp2html
from ..errors import MovieNotFoundError, SiteBlocked
from ..types import MovieInfo

base_url = "https://airav.io"
request = Request()
_TITLE_BLOCK = (
    '//*[contains(concat(" ", normalize-space(@class), " "), " video-title ")]'
)


def _read_page(response):
    page = resp2html(response)
    if page.xpath("normalize-space(//title)").casefold() in {
        "age verification",
        "年齡驗證",
    }:
        raise SiteBlocked("AirAV requires age verification", response)
    return page


def _detail_urls(page):
    host = urlsplit(base_url).hostname
    seen = set()
    for href in page.xpath("//a/@href"):
        try:
            link = urlsplit(urljoin(base_url, href))
        except ValueError:
            continue
        if link.hostname != host or link.path != "/video":
            continue
        ids = parse_qs(link.query).get("hid", [])
        if len(ids) == 1 and ids[0] not in seen:
            seen.add(ids[0])
            yield f"{base_url}/video?{urlencode({'hid': ids[0]})}"


def _title(page, number: str) -> str | None:
    for block in page.xpath(_TITLE_BLOCK):
        ids = {node.text_content().strip().casefold() for node in block.xpath("./span")}
        if number.casefold() not in ids:
            continue
        title = block.xpath("normalize-space(.//h1)")
        title = re.sub(rf"^{re.escape(number)}[\s:：]+", "", title, flags=re.IGNORECASE)
        if title and title.casefold() != number.casefold():
            return title
    return None


def _items(page, property_name: str) -> list[str]:
    values = []
    for node in page.xpath("//*[@itemprop=$name]", name=property_name):
        value = (
            node.get("content")
            or node.xpath("normalize-space(.//*[@itemprop='name'])")
            or node.text_content()
        )
        if value := value.strip():
            values.append(value)
    return list(dict.fromkeys(values))


def parse_data(movie: MovieInfo) -> None:
    number = movie.dvdid
    if not number:
        raise MovieNotFoundError(__name__, number)

    search_url = f"{base_url}/search_result?{urlencode({'kw': number})}"
    search = _read_page(request.get(search_url))
    for url in _detail_urls(search):
        try:
            page = _read_page(request.get(url))
        except HTTPError as error:
            if error.response is not None and error.response.status_code == 404:
                continue
            raise
        title = _title(page, number)
        if title is None:
            continue

        cover = page.xpath("string(//meta[@property='og:image']/@content)").strip()
        plot = _items(page, "description")
        producer = _items(page, "productionCompany")
        movie.title = title
        movie.url = url
        movie.cover = urljoin(url, cover) if cover else None
        movie.plot = plot[0] if plot else None
        movie.producer = producer[0] if producer else None
        movie.actress = _items(page, "actor") or None
        movie.genre = _items(page, "genre") or None
        return

    raise MovieNotFoundError(__name__, number)
