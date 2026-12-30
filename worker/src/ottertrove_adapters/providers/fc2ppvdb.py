"""Article details from the FC2PPVDB catalog."""

import re
from urllib.parse import urljoin, urlsplit

from ..base import get_html
from ..errors import MovieNotFoundError, SiteBlocked
from ..types import MovieInfo

base_url = "https://fc2ppvdb.com"
_DETAILS = (
    '//div[contains(concat(" ", normalize-space(@class), " "), " container ")][.//h2/a]'
)
_ARTICLES_PATH = re.compile(r"/articles/([0-9]+)/?")
_CODE_IN_TITLE = re.compile(
    r"^\[?FC2[-\s]+(?:PPV[-\s]+)?([0-9]+)(?![0-9])", re.IGNORECASE
)


def _fields(section) -> dict[str, str]:
    values = {}
    for row in section.xpath(".//div | .//p | .//li | .//dt | .//th"):
        label = (row.text or "").strip()
        if row.tag in {"dt", "th"}:
            value = row.getnext()
            if value is not None and value.tag in {"dd", "td"}:
                values[row.text_content().strip().rstrip("：:")] = (
                    value.text_content().strip()
                )
        elif ":" in label or "：" in label:
            name, text = row.text_content().strip().replace("：", ":", 1).split(":", 1)
            values[name.strip()] = text.strip()
    return values


def _duration(value: str) -> str | None:
    if minutes := re.fullmatch(r"([0-9]+)\s*分?", value):
        return minutes[1]
    if clock := re.fullmatch(r"(?:(\d+):)?(\d+):[0-5]\d", value):
        return str(int(clock[1] or 0) * 60 + int(clock[2]))
    return None


def _names(value: str | None) -> list[str] | None:
    return [name for name in re.split(r"\s*[、,／/]\s*", value or "") if name] or None


def parse_data(movie: MovieInfo) -> None:
    match = re.fullmatch(r"FC2-(?:PPV-)?([0-9]+)", movie.dvdid or "", re.IGNORECASE)
    if match is None:
        raise MovieNotFoundError(__name__, movie.dvdid)

    number = match[1]
    url = f"{base_url}/articles/{number}"
    page = get_html(url)
    if page.xpath("normalize-space(//title)").casefold() in {
        "年齢確認",
        "age verification",
    }:
        raise SiteBlocked("FC2PPVDB requires age verification")

    canonical = page.xpath("string(//link[@rel='canonical']/@href)")
    for link in (page.base_url, canonical):
        if link:
            item = _ARTICLES_PATH.fullmatch(urlsplit(link).path)
            if item is not None and item[1] != number:
                raise MovieNotFoundError(__name__, movie.dvdid)

    sections = page.xpath(_DETAILS)
    if not sections:
        raise MovieNotFoundError(__name__, movie.dvdid)
    section = next(
        (node for node in sections if "px-3" in node.get("class", "").split()),
        sections[0],
    )
    title = section.xpath("normalize-space((.//h2/a)[1])")
    titled_number = _CODE_IN_TITLE.match(title)
    if not title or (titled_number is not None and titled_number[1] != number):
        raise MovieNotFoundError(__name__, movie.dvdid)

    values = _fields(section)
    cover = section.xpath("string((.//a/img)[1]/@src)").strip()
    date = values.get("販売開始日") or values.get("公開日")
    video = section.xpath(
        "string(.//*[@itemprop='trailer']//video/@src)"
    ) or section.xpath("string(.//*[@itemprop='trailer']//source/@src)")
    gallery = section.xpath(
        './/*[contains(concat(" ", normalize-space(@class), " "), " sample-images ")]//a/@href'
    )

    movie.title = title
    movie.url = url
    movie.cover = cover or None
    movie.publish_date = date.replace("/", "-") if date else None
    movie.duration = _duration(values.get("収録時間", ""))
    movie.publisher = values.get("販売者") or values.get("販売者名")
    movie.actress = _names(values.get("出演者") or values.get("女優"))
    movie.genre = _names(values.get("ジャンル"))
    movie.preview_pics = (
        list(dict.fromkeys(urljoin(url, image) for image in gallery if image)) or None
    )
    movie.preview_video = urljoin(url, video) if video else None
    mosaic = values.get("モザイク")
    if mosaic in {"なし", "あり"}:
        movie.uncensored = mosaic == "なし"
