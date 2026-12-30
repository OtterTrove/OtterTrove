"""Read JavLibrary's public identifier search and video-detail pages."""

import re
from urllib.parse import urlencode, urljoin, urlsplit

from lxml.html import HtmlElement

from ottertrove_adapters.base import Request, resp2html
from ottertrove_adapters.errors import (
    MovieNotFoundError,
    SiteBlocked,
    SitePermissionError,
)
from ottertrove_adapters.types import MovieInfo

SOURCE = "javlib"
base_url = "https://www.javlibrary.com"
request = Request()
_VALUE = "contains(concat(' ', normalize-space(@class), ' '), ' text ')"
_RESULT_ID = "contains(concat(' ', normalize-space(@class), ' '), ' id ')"


def _is_catalog_url(url: str) -> bool:
    origin = urlsplit(url)
    expected = urlsplit(base_url)
    return (origin.scheme, origin.netloc) == (expected.scheme, expected.netloc)


def _get_page(url: str) -> tuple[HtmlElement, str]:
    response = request.get(url)
    response.raise_for_status()
    final_url = response.url or url
    path = urlsplit(final_url).path.casefold()
    if _is_catalog_url(final_url) and path.endswith("/login.php"):
        raise SitePermissionError()

    page = resp2html(response)
    title = page.xpath("string(//head/title)").strip().casefold()
    if title in {"age verification", "access denied", "年齢認証"}:
        raise SiteBlocked("JavLibrary requires interactive verification", response)
    return page, final_url if _is_catalog_url(final_url) else url


def _value(page: HtmlElement, field: str) -> str | None:
    return (
        page.xpath(f"string((//*[@id=$field]//*[{_VALUE}])[1])", field=field).strip()
        or None
    )


def _names(page: HtmlElement, field: str) -> list[str] | None:
    names = [
        link.text_content().strip()
        for link in page.xpath("//*[@id=$field]//a", field=field)
    ]
    return [name for name in names if name] or None


def _number(value: str | None) -> str | None:
    match = re.search(r"[0-9]+(?:\.[0-9]+)?", value or "")
    return match.group() if match else None


def parse_data(movie: MovieInfo) -> None:
    identifier = movie.dvdid
    if not identifier:
        raise MovieNotFoundError(SOURCE, identifier)

    page, detail_url = _get_page(
        f"{base_url}/cn/vl_searchbyid.php?{urlencode({'keyword': identifier})}"
    )
    observed_id = _value(page, "video_id")
    if observed_id is None:
        for anchor in page.xpath(f"//a[@href][.//*[{_RESULT_ID}]]"):
            number = anchor.xpath(f"string((.//*[{_RESULT_ID}])[1])").strip()
            candidate = urljoin(detail_url, anchor.get("href"))
            if number.casefold() == identifier.casefold() and _is_catalog_url(
                candidate
            ):
                page, detail_url = _get_page(candidate)
                observed_id = _value(page, "video_id")
                break

    if not observed_id and page.xpath("//form[.//input[@type='password']]"):
        raise SitePermissionError()
    if not observed_id or observed_id.casefold() != identifier.casefold():
        raise MovieNotFoundError(SOURCE, identifier)

    heading = page.xpath("string(//*[@id='video_title'])").strip()
    if not heading:
        heading = page.xpath("string((//*[@id='rightcolumn']//h3)[1])").strip()
    title = re.sub(
        rf"^{re.escape(observed_id)}(?![a-z0-9-])\s*(?:[:：–—]\s*)?",
        "",
        heading,
        flags=re.IGNORECASE,
    ).strip()
    if not title:
        raise MovieNotFoundError(SOURCE, identifier)

    jacket = page.xpath("//*[@id='video_jacket_img']")
    cover = (jacket[0].get("data-src") or jacket[0].get("src")) if jacket else None
    movie.dvdid = observed_id
    movie.title = title
    movie.url = detail_url
    movie.cover = urljoin(detail_url, cover) if cover else None
    movie.publish_date = _value(page, "video_date")
    movie.duration = _number(_value(page, "video_length"))
    movie.director = _value(page, "video_director")
    movie.producer = _value(page, "video_maker")
    movie.publisher = _value(page, "video_label")
    score = page.xpath(
        "string((//*[@id='video_review']//*[@class='score'])[1])"
    ).strip()
    movie.score = _number(score or _value(page, "video_review"))
    movie.actress = _names(page, "video_cast")
    movie.genre = _names(page, "video_genres")
