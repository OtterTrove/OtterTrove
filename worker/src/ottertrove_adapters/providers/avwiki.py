"""Article metadata from AV-Wiki."""

import re
from urllib.parse import quote, urljoin

from ..base import request_get, resp2html
from ..errors import MovieNotFoundError
from ..types import MovieInfo

base_url = "https://av-wiki.net"
_ARTICLE = '//*[contains(concat(" ", normalize-space(@class), " "), " article-body ")]'
_DETAILS = './/dl[contains(concat(" ", normalize-space(@class), " "), " dltable ")]'
_COVER = '//header//a[contains(concat(" ", normalize-space(@class), " "), " image-link-border ")]//img'


def _cover_url(page, url: str) -> str | None:
    images = page.xpath(_COVER)
    if not images:
        return None
    image = images[0]
    candidates = []
    for part in image.get("srcset", "").split(","):
        option = part.split()
        if len(option) == 2 and re.fullmatch(r"[0-9]+(?:\.[0-9]+)?[wx]", option[1]):
            candidates.append((float(option[1][:-1]), option[0]))
    cover = max(candidates)[1] if candidates else image.get("src")
    return urljoin(url, cover) if cover else None


def _labels(article):
    values = {}
    for label in article.xpath(f"{_DETAILS}/dt"):
        value = label.getnext()
        if value is not None and value.tag == "dd":
            values[label.text_content().strip()] = value
    return values


def _text(values, name: str) -> str | None:
    value = values.get(name)
    return (value.text_content().strip() or None) if value is not None else None


def _identifier(value: str) -> str:
    return re.sub(r"\s+", "", value).translate(str.maketrans("－‐", "--")).upper()


def parse_data(movie: MovieInfo) -> None:
    number = movie.dvdid
    if not number:
        raise MovieNotFoundError(__name__, number)

    url = f"{base_url}/{quote(number, safe='')}"
    page = resp2html(request_get(url))
    articles = page.xpath(_ARTICLE)
    if not articles:
        raise MovieNotFoundError(__name__, number)

    article = articles[0]
    title = article.xpath("normalize-space((./div/p | ./p)[1])")
    values = _labels(article)
    listed_number = _text(values, "メーカー品番")
    if not title or (
        listed_number and _identifier(listed_number) != _identifier(number)
    ):
        raise MovieNotFoundError(__name__, number)

    actress = values.get("AV女優名")
    names = (
        []
        if actress is None
        else [
            name
            for link in actress.xpath(".//a")
            if (name := link.text_content().strip())
        ]
    )
    if not names and (plain_name := _text(values, "AV女優名")):
        names = [name for name in re.split(r"\s*[、,]\s*", plain_name) if name]

    movie.title = title
    movie.url = url
    movie.cover = _cover_url(page, url)
    movie.producer = _text(values, "メーカー")
    movie.serial = _text(values, "シリーズ")
    movie.actress = names or None
    mosaic = _text(values, "モザイク")
    if mosaic in {"なし", "あり"}:
        movie.uncensored = mosaic == "なし"
