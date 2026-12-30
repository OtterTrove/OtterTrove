"""Read the labelled fields on a JavDatabase detail page."""

import re
from datetime import date
from urllib.parse import quote, urljoin

from lxml.etree import ParserError, iterwalk

from ottertrove_adapters.base import get_html
from ottertrove_adapters.errors import MovieNotFoundError
from ottertrove_adapters.types import MovieInfo

base_url = "https://www.javdatabase.com"
_LABELS = {
    "number": ("dvd id", "dvd-id", "product id", "movie id", "id", "code"),
    "title": ("title", "movie title", "japanese title"),
    "actress": (
        "idol(s)",
        "idols",
        "idol",
        "actress(es)",
        "actresses",
        "actress",
        "cast",
    ),
    "genre": ("genre(s)", "genre", "genres", "categories"),
    "producer": ("studio", "maker", "manufacturer", "producer"),
    "serial": ("series",),
    "publish_date": ("release date", "date released", "published"),
    "duration": ("runtime", "run time", "length", "duration"),
}


def _line_after(label):
    parent = label.getparent()
    pieces = []
    links = []
    collecting = False
    for event, node in iterwalk(parent, events=("start", "end")):
        if node is label and event == "end":
            collecting = True
        if not collecting:
            continue
        if event == "start":
            if node.tag == "br" or (
                node.getparent() is parent and node.tag in {"b", "strong"}
            ):
                break
            if node.tag == "a":
                links.append(node)
            pieces.append(node.text or "")
        elif node is not parent:
            pieces.append(node.tail or "")
    return "".join(pieces).strip().lstrip(":：").strip(), links


def _value_after(label):
    return _line_after(label)[0]


def _list_after(label):
    if label is None:
        return None
    text, links = _line_after(label)
    names = [name for link in links if (name := link.text_content().strip())]
    if not names:
        names = [value.strip() for value in re.split(r"[,、]", text) if value.strip()]
    return names or None


def parse_data(movie: MovieInfo):
    identifier = movie.dvdid
    url = f"{base_url}/movies/{quote(identifier.lower(), safe='')}/"
    try:
        page = get_html(url)
    except ParserError as error:
        raise MovieNotFoundError("javdatabase", identifier) from error

    scopes = page.xpath("//main | //article")
    detail = scopes[0] if scopes else page
    by_label = {}
    for node in detail.xpath(".//b | .//strong"):
        key = node.text_content().strip().rstrip(" :：").casefold()
        by_label.setdefault(key, node)
    fields = {
        field: next((by_label[label] for label in labels if label in by_label), None)
        for field, labels in _LABELS.items()
    }
    values = {
        field: _value_after(label) if label is not None else ""
        for field, label in fields.items()
        if field not in {"actress", "genre"}
    }

    heading = detail.xpath("string((.//h1)[1])").strip()
    number = values["number"]
    if not number:
        heading_number = re.match(r"^\[?([\w]+-\d+[A-Za-z]*)\]?(?=\s|$)", heading)
        if heading_number:
            number = heading_number[1]
    if number and number.casefold() != identifier.casefold():
        raise MovieNotFoundError("javdatabase", identifier)

    title = values["title"]
    if not title and number:
        title = re.sub(
            rf"^\[?{re.escape(identifier)}\]?[\s:：-]*",
            "",
            heading,
            count=1,
            flags=re.I,
        )
    if not title:
        raise MovieNotFoundError("javdatabase", identifier)

    movie.title = title
    movie.url = url
    movie.producer = values["producer"] or None
    movie.serial = values["serial"] or None
    movie.actress = _list_after(fields["actress"])
    movie.genre = _list_after(fields["genre"])
    cover = page.xpath(
        "string((//meta[@property='og:image']/@content)[1])"
    ) or detail.xpath(
        "string((.//img[@itemprop='image' or "
        "contains(concat(' ', normalize-space(@class), ' '), ' wp-post-image ')]/@src)[1])"
    )
    if cover:
        movie.cover = urljoin(url, cover)

    if runtime := re.fullmatch(
        r"\s*(\d+)\s*(?:minutes?|mins?\.?|m)?\s*", values["duration"], re.I
    ):
        movie.duration = str(int(runtime[1]))
    if released := re.search(
        r"(\d{4})[-/.](\d{1,2})[-/.](\d{1,2})", values["publish_date"]
    ):
        try:
            movie.publish_date = date(
                *(int(part) for part in released.groups())
            ).isoformat()
        except ValueError:
            pass
