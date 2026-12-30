"""Parse the product page returned by Jav321's public number search."""

import re
from datetime import date
from urllib.parse import urljoin, urlsplit

from lxml.etree import ParserError

from ottertrove_adapters.base import post_html
from ottertrove_adapters.errors import MovieNotFoundError
from ottertrove_adapters.types import MovieInfo

base_url = "https://www.jav321.com"
_LABELS = {
    "dvdid": ("品番", "識別碼", "识别码", "id"),
    "actress": ("出演者", "演員", "演员", "actor", "cast"),
    "producer": ("メーカー", "製作商", "制作商", "maker", "studio"),
    "serial": ("シリーズ", "系列", "series"),
    "genre": ("ジャンル", "類別", "类别", "genre"),
    "publish_date": ("配信開始日", "発売日", "發行日期", "发行日期", "release date"),
    "duration": ("収録時間", "長度", "长度", "runtime", "length"),
    "score": ("平均評価", "平均評價", "平均评价", "average rating", "rating"),
}


def _rows(metadata):
    values = {}
    for label in metadata.xpath("./b | ./strong"):
        pieces = [label.tail or ""]
        elements = []
        for sibling in label.itersiblings():
            if sibling.tag in {"br", "b", "strong"}:
                break
            if isinstance(sibling.tag, str):
                pieces.append(sibling.text_content())
                elements.append(sibling)
            pieces.append(sibling.tail or "")
        key = label.text_content().strip().rstrip(" :：").casefold()
        values[key] = ("".join(pieces).strip().lstrip(" :："), elements)
    return {
        field: next((values[label] for label in labels if label in values), ("", []))
        for field, labels in _LABELS.items()
    }


def _links(elements):
    for element in elements:
        for link in element.xpath("self::a | .//a"):
            if name := link.text_content().strip():
                yield name, link.get("href", "")


def _media_url(value):
    if not value:
        return None
    try:
        url = urlsplit(urljoin(base_url, value))
    except ValueError:
        return None
    if url.scheme not in {"http", "https"} or not url.hostname:
        return None
    return url._replace(path=re.sub(r"/{2,}", "/", url.path)).geturl()


def _video_id(page):
    for href in page.xpath(
        "//ul[contains(concat(' ', normalize-space(@class), ' '), ' dropdown-menu ')]//a/@href"
    ):
        url = urlsplit(urljoin(base_url, href))
        if url.hostname not in {
            "jav321.com",
            "www.jav321.com",
            "en.jav321.com",
            "jp.jav321.com",
            "tw.jav321.com",
        }:
            continue
        if match := re.fullmatch(r"/video/([a-zA-Z0-9_-]+)/?", url.path):
            return match[1]
    return None


def _release_date(value):
    match = re.search(r"(\d{4})[-/.年](\d{1,2})[-/.月](\d{1,2})", value)
    if match:
        try:
            return date(*(int(part) for part in match.groups())).isoformat()
        except ValueError:
            pass
    return None


def parse_data(movie: MovieInfo):
    identifier = movie.dvdid
    search_url = f"{base_url}/search"
    try:
        page = post_html(search_url, {"sn": identifier})
    except ParserError as error:
        raise MovieNotFoundError("jav321", identifier) from error

    for metadata in page.xpath(
        "//div[contains(concat(' ', normalize-space(@class), ' '), ' col-md-9 ')]"
    ):
        values = _rows(metadata)
        if values["dvdid"][0].casefold() == identifier.casefold():
            break
    else:
        raise MovieNotFoundError("jav321", identifier)

    panels = metadata.xpath(
        "ancestor::div[contains(concat(' ', normalize-space(@class), ' '), ' panel ')][1]"
    )
    detail = panels[0] if panels else metadata.getparent()
    headings = detail.xpath(
        ".//div[contains(concat(' ', normalize-space(@class), ' '), ' panel-heading ')]/h3"
    )
    if not headings:
        raise MovieNotFoundError("jav321", identifier)
    title = "".join(headings[0].xpath("./text() | ./*[not(self::small)]//text()"))
    if not title.strip():
        raise MovieNotFoundError("jav321", identifier)

    movie.title = title
    movie.cid = _video_id(page)
    movie.url = f"https://en.jav321.com/video/{movie.cid}" if movie.cid else search_url
    movie.producer = values["producer"][0] or None
    movie.serial = values["serial"][0] or None
    movie.publish_date = _release_date(values["publish_date"][0])
    if runtime := re.fullmatch(
        r"\s*(\d+)\s*(?:分(?:鐘|钟)?|minutes?|mins?\.?)?\s*",
        values["duration"][0],
        re.I,
    ):
        movie.duration = str(int(runtime[1]))

    cast = dict(_links(values["actress"][1]))
    if cast:
        movie.actress = list(cast)
        names_by_path = {
            urlsplit(href).path: name for name, href in cast.items() if href
        }
        pictures = {}
        for link in page.xpath("//a[.//img and contains(@href, '/star/')]"):
            name = names_by_path.get(urlsplit(link.get("href")).path)
            image = link.xpath("string((.//img/@src)[1])")
            if name and (picture := _media_url(image)):
                pictures[name] = picture
        movie.actress_pics = pictures or None
    elif values["actress"][0]:
        movie.actress = re.split(r"\s*[,、]\s*", values["actress"][0])

    genres = list(_links(values["genre"][1]))
    movie.genre = [name for name, _ in genres] or (
        re.split(r"\s*[,、]\s*", values["genre"][0]) if values["genre"][0] else None
    )
    movie.genre_id = [
        match[1]
        for _, href in genres
        if (match := re.match(r"^/genre/([^/]+)", urlsplit(href).path))
    ] or None

    movie.cover = _media_url(
        detail.xpath("string((.//video/@poster)[1])")
        or metadata.xpath(
            "string((../div[contains(concat(' ', normalize-space(@class), ' '),"
            " ' col-md-3 ')]//img/@src)[1])"
        )
    )
    movie.preview_video = _media_url(
        detail.xpath("string((.//video/@src | .//video/source/@src)[1])")
    )
    for section in detail.xpath(
        ".//div[contains(concat(' ', normalize-space(@class), ' '), ' panel-body ')]"
        "/div[contains(concat(' ', normalize-space(@class), ' '), ' row ')]"
        "/div[contains(concat(' ', normalize-space(@class), ' '), ' col-md-12 ')]"
        "[not(.//video or .//script or .//iframe)]"
    ):
        if plot := section.text_content().strip():
            movie.plot = plot
            break

    if movie.cid:
        previews = []
        for link in page.xpath("//a[.//img and contains(@href, '/snapshot/')]"):
            path = urlsplit(link.get("href")).path
            if path.startswith(f"/snapshot/{movie.cid}/") and not path.rstrip(
                "/"
            ).endswith("/0"):
                if image := _media_url(link.xpath("string((.//img/@src)[1])")):
                    previews.append(image)
        movie.preview_pics = previews or None

    for element in values["score"][1]:
        for image in element.xpath("self::img | .//img"):
            src = (
                image.get("data-original")
                or image.get("data-src")
                or image.get("src", "")
            )
            if match := re.search(r"(?:^|/)([0-5]\d)\.gif$", urlsplit(src).path):
                if int(match[1]) <= 50:
                    movie.score = f"{int(match[1]) / 5:.1f}"
                    return
