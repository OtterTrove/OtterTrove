"""Search JavDB and read the detail page for the matching result."""

import re
from datetime import date
from urllib.parse import parse_qs, urlencode, urljoin, urlsplit

from lxml.etree import ParserError

from ottertrove_adapters.base import Request, resp2html
from ottertrove_adapters.errors import (
    MovieNotFoundError,
    SiteBlocked,
    SitePermissionError,
)
from ottertrove_adapters.types import GenreMap, MovieInfo

base_url = "https://javdb.com"
request = Request()
_GENRES = GenreMap("genre_javdb.csv")
_LABELS = {
    "number": ("番號", "番号", "識別碼", "id", "code"),
    "publish_date": ("日期", "發行日期", "发行日期", "release date", "date"),
    "duration": ("時長", "时长", "長度", "长度", "duration", "runtime"),
    "director": ("導演", "导演", "director"),
    "producer": ("片商", "製作商", "制作商", "maker", "studio"),
    "publisher": ("發行", "发行", "發行商", "发行商", "publisher", "label"),
    "serial": ("系列", "series"),
    "actress": ("演員", "演员", "actor", "actors", "cast"),
    "genre": ("類別", "类别", "分類", "分类", "tags", "genres"),
    "score": ("評分", "评分", "score", "rating"),
    "type": ("類型", "类型", "type"),
}


def _identifier_key(value):
    text = value.strip().casefold()
    if fc2 := re.fullmatch(r"fc2(?:[- ]+ppv)?[- ]+(\d+)", text):
        return f"fc2-{fc2[1]}"
    return text


def _detail_url(href):
    try:
        url = urlsplit(urljoin(f"{base_url}/", href))
    except ValueError:
        return None
    if (
        url.scheme == "https"
        and url.netloc.casefold() == "javdb.com"
        and url.path not in {"", "/"}
    ):
        return url.geturl()
    return None


def get_html_wrapper(url):
    response = request.get(urljoin(f"{base_url}/", url), delay_raise=True)
    if response.status_code == 429:
        raise SiteBlocked("JavDB limited access to the catalog", response)
    path = urlsplit(response.url or "").path.rstrip("/")
    if response.status_code == 401 or path == "/login":
        raise SitePermissionError()
    try:
        page = resp2html(response)
    except ParserError:
        if response.status_code == 403:
            raise SitePermissionError()
        response.raise_for_status()
        raise
    title = page.xpath("string(//head/title)").strip().casefold()
    if any(
        marker in title
        for marker in ("just a moment", "attention required", "access denied")
    ) or page.xpath("//form[@id='challenge-form']"):
        raise SiteBlocked("JavDB requires browser verification", response)
    title = title.removeprefix("javdb - ").removesuffix(" - javdb")
    if response.status_code == 403 or title in {
        "login",
        "sign in",
        "login required",
        "登入",
        "登录",
        "請先登入",
        "请先登录",
    }:
        raise SitePermissionError()
    response.raise_for_status()
    return page


def _detail_fields(page):
    values = {}
    for row in page.xpath(
        "//div[contains(concat(' ', normalize-space(@class), ' '), ' panel-block ')][strong]"
    ):
        label = row.xpath("./strong[1]")[0].text_content().strip()
        value = row.xpath(
            "./*[contains(concat(' ', normalize-space(@class), ' '), ' value ')][1]"
        )
        if value:
            text = value[0].text_content().strip()
            node = value[0]
        else:
            text = row.text_content().strip().removeprefix(label).strip(" :：")
            node = row
        values[label.rstrip(" :：").casefold()] = (text, node)
    return {
        field: next((values[label] for label in labels if label in values), ("", None))
        for field, labels in _LABELS.items()
    }


def _release_date(text):
    match = re.search(r"(\d{4})[-/.年](\d{1,2})[-/.月](\d{1,2})", text)
    if match:
        try:
            return date(*(int(part) for part in match.groups())).isoformat()
        except ValueError:
            pass
    return None


def parse_data(movie: MovieInfo):
    identifier = movie.dvdid
    search_url = f"{base_url}/search?{urlencode({'q': identifier})}"
    try:
        search = get_html_wrapper(search_url)
    except ParserError as error:
        raise MovieNotFoundError("javdb", identifier) from error
    for card in search.xpath(
        "//a[contains(concat(' ', normalize-space(@class), ' '), ' box ')][@href]"
    ):
        heading = card.xpath(
            ".//div[contains(concat(' ', normalize-space(@class), ' '), ' video-title ')][strong]"
        )
        if not heading or _identifier_key(
            heading[0].xpath("string(./strong)")
        ) != _identifier_key(identifier):
            continue
        detail_link = card.get("href")
        url = _detail_url(detail_link)
        if not url:
            continue
        card_title = (
            card.get("title")
            or "".join(heading[0].xpath("./text() | ./*[not(self::strong)]//text()"))
        ).strip()
        card_cover = card.xpath("string((.//img/@data-src)[1])") or card.xpath(
            "string((.//img/@src)[1])"
        )
        break
    else:
        raise MovieNotFoundError("javdb", identifier)

    try:
        page = get_html_wrapper(detail_link)
    except SitePermissionError:
        if not card_title:
            raise
        movie.title = card_title
        movie.url = url
        movie.cover = urljoin(url, card_cover) if card_cover else None
        return
    except ParserError as error:
        raise MovieNotFoundError("javdb", identifier) from error

    fields = _detail_fields(page)
    detail_number = fields["number"][0]
    if detail_number and _identifier_key(detail_number) != _identifier_key(identifier):
        raise MovieNotFoundError("javdb", identifier)

    detail_title = page.xpath(
        "string((//*[contains(concat(' ', normalize-space(@class), ' '), ' current-title ')])[1])"
    ).strip()
    if not detail_title and not detail_number:
        raise MovieNotFoundError("javdb", identifier)
    movie.title = detail_title or card_title
    if not movie.title:
        raise MovieNotFoundError("javdb", identifier)
    movie.url = url
    movie.ori_title = (
        page.xpath(
            "string((//*[contains(concat(' ', normalize-space(@class), ' '), ' origin-title ')])[1])"
        ).strip()
        or None
    )
    movie.producer = fields["producer"][0] or None
    movie.publisher = fields["publisher"][0] or None
    movie.director = fields["director"][0] or None
    movie.serial = fields["serial"][0] or None
    movie.publish_date = _release_date(fields["publish_date"][0])
    if duration := re.fullmatch(
        r"\s*(\d+)\s*(?:分(?:鐘|钟)?|minutes?|mins?\.?)?\s*",
        fields["duration"][0],
        re.I,
    ):
        movie.duration = str(int(duration[1]))
    if score := re.match(r"^([0-5](?:\.\d+)?)(?=\s|分|/|$)", fields["score"][0]):
        if float(score[1]) <= 5:
            movie.score = f"{float(score[1]) * 2:g}"

    cover = (
        page.xpath(
            "string((//img[contains(concat(' ', normalize-space(@class), ' '), ' video-cover ')]/@src)[1])"
        )
        or card_cover
    )
    movie.cover = urljoin(url, cover) if cover else None
    movie.preview_pics = [
        urljoin(url, link)
        for link in page.xpath(
            "//*[contains(concat(' ', normalize-space(@class), ' '), ' tile-images ')]"
            "//a[@href]/@href"
        )
        if link
    ] or None
    video = page.xpath("string((//video/@src | //video/source/@src)[1])")
    movie.preview_video = urljoin(url, video) if video else None
    movie.magnet = (
        page.xpath("//*[@id='magnets-content']//a[starts-with(@href, 'magnet:')]/@href")
        or None
    )

    for field in ("actress", "genre"):
        value, row = fields[field]
        if row is not None:
            labels = [
                name
                for link in row.xpath(".//a")
                if (name := link.text_content().strip())
            ]
            setattr(movie, field, labels or ([value] if value else None))
    _, genre = fields["genre"]
    if genre is not None:
        movie.genre_id = [
            key
            for link in genre.xpath(".//a[@href]")
            for key in parse_qs(urlsplit(link.get("href")).query).get("c", [])
        ] or None
    kind = fields["type"][0].strip().casefold()
    if kind in {"無碼", "无码", "uncensored", "有碼", "有码", "censored"}:
        movie.uncensored = kind in {"無碼", "无码", "uncensored"}


def clean_data(movie: MovieInfo):
    translated = [name for key in (movie.genre_id or []) if (name := _GENRES.get(key))]
    if translated:
        movie.genre_norm = translated
    movie.genre_id = None
