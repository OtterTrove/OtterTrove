"""Catalog search and localized detail pages from AvSox."""

import re
from urllib.parse import quote, urljoin, urlsplit

from ..base import get_html as fetch_html
from ..errors import MovieNotFoundError, SiteBlocked
from ..types import MovieInfo

base_url = "https://avsox.click"
_RESULTS = '//a[contains(concat(" ", normalize-space(@class), " "), " movie-box ")]'
_RESULT_CODE = (
    './/*[contains(concat(" ", normalize-space(@class), " "), " photo-info ")]//date'
)
_INFO = '//div[contains(concat(" ", normalize-space(@class), " "), " info ")]'
_DETAIL_PATH = re.compile(r"/(?:tw|cn)/movie/([A-Za-z0-9_-]+)/?")


def get_html(path: str):
    return fetch_html(urljoin(base_url, path))


def _page(path: str):
    page = get_html(path)
    if page.xpath("normalize-space(//title)").casefold() in {
        "age verification",
        "年齡驗證",
        "年龄验证",
    }:
        raise SiteBlocked("AvSox requires age verification")
    return page


def _identifier(value: str) -> str:
    value = re.sub(r"[\s_－‐-]+", "", value).upper()
    fc2 = re.fullmatch(r"FC2(?:PPV)?([0-9]+)", value)
    return f"FC2PPV{fc2[1]}" if fc2 else value


def _detail_path(page, number: str) -> str | None:
    expected = _identifier(number)
    for card in page.xpath(_RESULTS):
        code = card.xpath(f"normalize-space({_RESULT_CODE})")
        if not code or _identifier(code) != expected:
            continue
        try:
            href = urlsplit(urljoin(base_url, card.get("href", "")))
        except ValueError:
            continue
        match = _DETAIL_PATH.fullmatch(href.path)
        if href.hostname == urlsplit(base_url).hostname and match is not None:
            return f"/cn/movie/{match[1]}"
    return None


def _details(page):
    fields = {}
    for row in page.xpath(f"{_INFO}//p"):
        text = row.text_content().strip().replace("：", ":", 1)
        name, separator, value = text.partition(":")
        if separator and value.strip():
            fields[name.strip()] = (value.strip(), row)
    return fields


def _field(fields, *labels) -> str | None:
    for name in labels:
        if name in fields:
            return fields[name][0]
    return None


def _values(fields, *labels) -> list[str] | None:
    for name in labels:
        if name in fields:
            text, row = fields[name]
            links = [
                value
                for link in row.xpath(".//a")
                if (value := link.text_content().strip())
            ]
            return links or [value for value in re.split(r"\s*[、,]\s*", text) if value]
    return None


def parse_data(movie: MovieInfo) -> None:
    number = movie.dvdid
    if not number:
        raise MovieNotFoundError(__name__, number)

    fc2 = re.fullmatch(r"FC2-(?:PPV-)?([0-9]+)", number, re.IGNORECASE)
    keyword = f"FC2-PPV-{fc2[1]}" if fc2 else number
    search = _page(f"{base_url}/tw/search/{quote(keyword, safe='')}")
    path = _detail_path(search, number)
    if path is None:
        raise MovieNotFoundError(__name__, number)

    page = _page(path)
    fields = _details(page)
    displayed_id = _field(fields, "識別碼", "识别码", "番号", "番號", "品番")
    if displayed_id and _identifier(displayed_id) != _identifier(number):
        raise MovieNotFoundError(__name__, number)

    title = page.xpath("normalize-space((//h3)[1])")
    title = re.sub(rf"^{re.escape(keyword)}[\s:：]+", "", title, flags=re.IGNORECASE)
    if not title:
        raise MovieNotFoundError(__name__, number)

    cover = page.xpath(
        'string(//a[contains(concat(" ", normalize-space(@class), " "), " bigImage ")]/@href)'
    ) or page.xpath("string(//meta[@property='og:image']/@content)")
    date = _field(fields, "發行日期", "发行日期", "発売日")
    duration = _field(fields, "長度", "长度", "片長", "片长", "収録時間")
    minutes = re.fullmatch(
        r"([0-9]+)\s*(?:分鐘|分钟|分|min(?:utes?)?)?", duration or "", re.I
    )
    url = urljoin(base_url, path)
    movie.title = title
    movie.url = url
    movie.cover = urljoin(url, cover) if cover else None
    movie.publish_date = date.replace("/", "-") if date else None
    movie.duration = minutes[1] if minutes else None
    movie.producer = _field(fields, "製作商", "制作商", "製作商名", "メーカー")
    movie.serial = _field(fields, "系列", "シリーズ")
    movie.actress = _values(fields, "演員", "演员", "女優", "女优", "出演者")
    movie.genre = _values(fields, "類別", "类别", "ジャンル")
