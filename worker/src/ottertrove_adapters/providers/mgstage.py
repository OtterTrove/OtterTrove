"""Read the metadata displayed on an MGStage product page."""

import re
from datetime import date
from urllib.parse import quote, urljoin, urlsplit

from lxml.html import HtmlElement

from ottertrove_adapters.base import Request, resp2html
from ottertrove_adapters.errors import MovieNotFoundError, SiteBlocked
from ottertrove_adapters.types import MovieInfo

SOURCE = "mgstage"
BASE_URL = "https://www.mgstage.com"
request = Request()
_DETAIL = "contains(concat(' ', normalize-space(@class), ' '), ' common_detail_cover ')"


def _text_with_breaks(element: HtmlElement) -> str:
    pieces = [re.sub(r"\s+", " ", element.text or "")]
    for child in element:
        if child.tag == "br":
            pieces.append("\n")
        elif isinstance(child.tag, str) and child.tag not in {"script", "style"}:
            if child.tag in {"div", "li", "p"}:
                pieces.extend(("\n", _text_with_breaks(child), "\n"))
            else:
                pieces.append(_text_with_breaks(child))
        pieces.append(re.sub(r"\s+", " ", child.tail or ""))
    return "".join(pieces)


def _field(rows: dict[str, HtmlElement], *names: str) -> str:
    for name in names:
        if name in rows:
            value = rows[name].text_content().strip()
            if value:
                return value
    return ""


def _names(rows: dict[str, HtmlElement], *labels: str) -> list[str] | None:
    for label in labels:
        node = rows.get(label)
        if node is None:
            continue
        names = [link.text_content() for link in node.xpath(".//a")]
        if not names:
            names = re.split(r"[、,，\n]", _text_with_breaks(node))
        values = [name.strip() for name in names if name.strip()]
        if values:
            return values
    return None


def _release_date(value: str) -> str | None:
    match = re.search(r"(\d{4})[-./年](\d{1,2})[-./月](\d{1,2})", value)
    if match:
        try:
            return date(*map(int, match.groups())).isoformat()
        except ValueError:
            pass
    return None


def parse_data(movie: MovieInfo) -> None:
    identifier = movie.dvdid
    if not identifier:
        raise MovieNotFoundError(SOURCE, identifier)

    url = f"{BASE_URL}/product/product_detail/{quote(identifier, safe='')}/"
    response = request.get(url)
    response.raise_for_status()
    page = resp2html(response)
    window_title = page.xpath("string(//head/title)").strip().casefold()
    final_path = urlsplit(response.url or url).path.casefold()
    if final_path.endswith("/age_check.html") or window_title in {
        "age verification",
        "年齢認証",
        "年齢確認",
    }:
        raise SiteBlocked("MGStage requires interactive age verification", response)

    details = page.xpath(f"//*[{_DETAIL}]")
    if not details:
        raise MovieNotFoundError(SOURCE, identifier)
    detail = details[0]
    title = detail.xpath("string((.//h1)[1])").strip()
    rows = {
        row.xpath("string(./th[1])").strip().rstrip("：:").strip(): row.xpath(
            "./td[1]"
        )[0]
        for row in detail.xpath(".//tr[th and td]")
    }
    product = _field(rows, "品番")
    if not title or (product and product.casefold() != identifier.casefold()):
        raise MovieNotFoundError(SOURCE, identifier)

    movie.title = title
    movie.dvdid = product or identifier
    movie.url = url
    cover = detail.xpath("string((.//a[@id='EnlargeImage'])[1]/@href)").strip()
    movie.cover = urljoin(url, cover) if cover else None
    movie.producer = _field(rows, "メーカー") or None
    movie.serial = _field(rows, "シリーズ") or None
    movie.actress = _names(rows, "出演", "出演者", "女優")
    movie.genre = _names(rows, "ジャンル")
    movie.publish_date = _release_date(
        _field(rows, "商品発売日", "配信開始日", "発売日")
    )
    duration = re.search(r"[0-9]+", _field(rows, "収録時間", "再生時間"))
    movie.duration = duration.group() if duration else None
    score = re.search(r"[0-9]+(?:\.[0-9]+)?", _field(rows, "評価", "レビュー"))
    movie.score = score.group() if score else None

    introduction = page.xpath("//*[@id='introduction']//dd")
    if introduction:
        lines = [
            line.strip() for line in _text_with_breaks(introduction[0]).splitlines()
        ]
        movie.plot = "\n".join(line for line in lines if line) or None

    pictures = page.xpath("//*[@id='sample-photo']//a[@href][.//img]/@href")
    if not pictures:
        pictures = page.xpath("//*[@id='sample-photo']//img/@src")
    movie.preview_pics = (
        list(dict.fromkeys(urljoin(url, picture) for picture in pictures)) or None
    )
    preview = page.xpath(
        "string((//*[@id='sample-video']//video/@src | "
        "//*[@id='sample-video']//source/@src)[1])"
    ).strip()
    movie.preview_video = urljoin(url, preview) if preview else None

    editing = _field(rows, "修正", "モザイク")
    if editing in {"無修正", "なし"}:
        movie.uncensored = True
    elif editing in {"修正あり", "有修正", "あり"}:
        movie.uncensored = False
