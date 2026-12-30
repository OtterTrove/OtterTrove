"""Product pages from the Gyutto storefront."""

import re
from urllib.parse import urljoin, urlsplit

from ..base import request_get, resp2html
from ..errors import MovieNotFoundError, SiteBlocked
from ..types import MovieInfo

base_url = "https://gyutto.com"
_ITEM_PATH = re.compile(r"/i/item([0-9]+)/?")
_DETAILS = '//dl[contains(concat(" ", normalize-space(@class), " "), " BasicInfo ")]'
_GALLERY = '//a[contains(concat(" ", normalize-space(@class), " "), " highslide ")]'


def _gallery_images(page) -> list[str]:
    images = []
    for link in page.xpath(_GALLERY):
        image = link.get("href")
        if (
            not image
            or image.startswith("#")
            or urlsplit(image).scheme.lower() not in {"", "http", "https"}
        ):
            image = link.xpath("string(.//img/@src)")
        if image:
            images.append(image)
    return list(dict.fromkeys(images))


def get_movie_img(page, index: int) -> str | None:
    images = _gallery_images(page)
    return images[index] if 0 <= index < len(images) else None


def _values(page):
    values = {}
    for label in page.xpath(f"{_DETAILS}/dt"):
        value = label.getnext()
        if value is not None and value.tag == "dd":
            values[label.text_content().strip().rstrip("：:")] = value
    return values


def _text(values, name: str) -> str | None:
    value = values.get(name)
    return (value.text_content().strip() or None) if value is not None else None


def parse_data(movie: MovieInfo) -> None:
    match = re.fullmatch(r"GYUTTO-([0-9]+)", movie.dvdid or "", re.IGNORECASE)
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
        raise SiteBlocked("Gyutto requires age verification", response)

    item = _ITEM_PATH.fullmatch(urlsplit(response.url or url).path)
    if item is not None and item[1] != number:
        raise MovieNotFoundError(__name__, movie.dvdid)

    title = page.xpath("normalize-space(//h1)")
    values = _values(page)
    gallery = _gallery_images(page)
    cover = page.xpath("string(//meta[@property='og:image']/@content)").strip()
    if not title or not (values or gallery or cover):
        raise MovieNotFoundError(__name__, movie.dvdid)

    date = _text(values, "販売開始日") or _text(values, "発売日")
    genres = values.get("ジャンル")
    if not cover and gallery:
        cover = gallery[0]

    movie.title = title
    movie.url = url
    movie.cover = urljoin(url, cover) if cover else None
    movie.producer = _text(values, "サークル") or _text(values, "メーカー")
    movie.publish_date = date.replace("/", "-") if date else None
    movie.genre = (
        [text for link in genres.xpath(".//a") if (text := link.text_content().strip())]
        if genres is not None
        else None
    )
    movie.plot = _text(values, "作品内容") or page.xpath(
        "normalize-space(//*[@itemprop='description'])"
    )
    movie.preview_pics = [
        urljoin(url, image) for image in gallery if image != cover
    ] or None
