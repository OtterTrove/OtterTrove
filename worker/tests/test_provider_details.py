"""Small offline pages for provider-specific parsing edge cases."""

import json

import pytest
import requests
from lxml import html

from ottertrove_adapters.context import ACTIVE, Context
from ottertrove_adapters.rpc import load_provider


@pytest.fixture(autouse=True)
def isolated():
    token = ACTIVE.set(Context())
    try:
        yield
    finally:
        ACTIVE.reset(token)


def response(body, url="https://catalog.example/item", status=200, encoding="utf8"):
    r = requests.Response()
    r.status_code = status
    r.url = url
    r._content = body.encode(encoding)
    return r


def test_airav_reuses_verified_candidate(monkeypatch):
    p = load_provider("airav")
    candidate = '<a href="/video?hid=1">result</a>'
    body = '<div class="video-title"><span>AB-12</span><h1>AB-12 Title</h1></div>'
    pages = iter([candidate * 2, body])
    monkeypatch.setattr(
        p.request, "get", lambda url, **kw: response(next(pages), p.base_url)
    )
    movie = p.MovieInfo("AB-12")
    p.parse_data(movie)
    assert movie.title == "Title"


def test_avsox_ad_does_not_shift_result(monkeypatch):
    p = load_provider("avsox")
    page = html.fromstring("""<div><a class="movie-box" href="ad"></a>
      <a class="movie-box" href="/tw/movie/x"><div class="photo-info"><span>
      <date>AB-12</date></span></div></a></div>""")

    def get(url):
        if "search/" in url:
            return page
        assert url == "/cn/movie/x"
        raise requests.Timeout()

    monkeypatch.setattr(p, "get_html", get)
    with pytest.raises(requests.Timeout):
        p.parse_data(p.MovieInfo("AB-12"))


def test_avwiki_unlinked_actor_and_missing_citation(monkeypatch):
    p = load_provider("avwiki")
    body = """<section class="article-body"><div><p>Title</p></div><dl class="dltable">
    <dt>シリーズ</dt><dt>AV女優名</dt><dd>Actor</dd></dl></section>"""
    monkeypatch.setattr(p, "request_get", lambda *a, **kw: response(body))
    movie = p.MovieInfo("AB-12")
    p.parse_data(movie)
    assert (movie.dvdid, movie.serial, movie.actress) == ("AB-12", None, ["Actor"])


def test_getchu_ignores_unlabelled_rows(monkeypatch):
    p = load_provider("dl_getchu")
    page = """<form action="https://dl.getchu.com/cart/"><div><table></table>
      <table><tr><td><div>Title</div></td></tr></table>
      <table><tr><td><table><tr><td>extra</td><td></td></tr>
      <tr><td class="bluetext">作品内容</td><td>First<br>Last</td></tr></table></td></tr></table>
      </div></form>"""
    monkeypatch.setattr(
        p, "request_get", lambda *a, **kw: response(page, encoding="euc-jp")
    )
    movie = p.MovieInfo("GETCHU-123")
    p.parse_data(movie)
    assert movie.plot == "FirstLast"


@pytest.mark.parametrize(
    "entry",
    [
        None,
        {
            "id": "abc00012",
            "title": "Title",
            "duration": 5400,
            "packageImage": {"largeUrl": "https://example.org/cover.jpg"},
            "genres": None,
        },
        {
            "id": "abc00012",
            "title": "Title",
            "duration": 5400,
            "deliveryStartDate": "2026-01-02T00:00:00Z",
            "description": "Synopsis",
            "packageImage": {"mediumUrl": "https://example.org/cover.jpg"},
            "sampleImages": [{"imageUrl": "https://example.org/preview.jpg"}],
            "actresses": [{"name": "Actor"}],
            "directors": [{"name": "Director"}],
            "genres": [{"id": "7", "name": "Category"}],
            "maker": {"name": "Studio"},
            "series": {"name": "Series"},
        },
    ],
)
def test_fanza_digital_or_html(monkeypatch, entry):
    p = load_provider("fanza")

    def post(self, url, data, **kw):
        assert json.loads(data)["variables"] == {"id": "abc00012"}
        assert self.headers["Content-Type"] == "application/json"
        return response(json.dumps({"data": {"ppvContent": entry}}))

    monkeypatch.setattr(p.Request, "post", post)
    monkeypatch.setattr(p, "_html_detail", lambda m: setattr(m, "title", "HTML"))
    movie = p.MovieInfo(cid="abc00012")
    p.parse_data(movie)
    assert movie.title == ("Title" if entry else "HTML")
    assert movie.duration == ("90" if entry else None)
    if entry and entry.get("description"):
        assert (movie.publish_date, movie.plot, movie.cover) == (
            "2026-01-02",
            "Synopsis",
            "https://example.org/cover.jpg",
        )
        assert (movie.actress, movie.director, movie.producer, movie.serial) == (
            ["Actor"], "Director", "Studio", "Series",
        )
        assert (movie.genre_id, movie.genre, movie.preview_pics) == (
            ["7"], ["Category"], ["https://example.org/preview.jpg"],
        )
    assert p._normalize_cid("abc00012bod") == p._normalize_cid("abc12")
    assert p._normalize_cid("abc00012r") != p._normalize_cid("abc12")


def test_fc2_visible_title_and_optional_score(monkeypatch):
    p = load_provider("fc2")
    body = """<div class="items_article_left"><div class="items_article_headerInfo">
    <h3>A<span style="display: none">noise</span><em>B</em>C</h3></div></div>"""
    monkeypatch.setattr(p, "request_get", lambda url: response(body))
    movie = p.MovieInfo("FC2-123")
    p.parse_data(movie)
    assert (movie.title, movie.score, movie.duration) == ("ABC", None, None)


def test_fc2ppvdb_scopes_fields_to_detail(monkeypatch):
    p = load_provider("fc2ppvdb")
    page = html.fromstring("""<main><h2><a>Other</a></h2>
    <div class="px-3 container"><div><div><a><img src="cover"></a></div>
    <div><h2><a><span>Title</span></a></h2></div></div></div></main>""")
    monkeypatch.setattr(p, "get_html", lambda url: page)
    movie = p.MovieInfo("FC2-123")
    p.parse_data(movie)
    assert (movie.title, movie.cover) == ("Title", "cover")


def test_gyutto_missing_image_is_not_a_list():
    p = load_provider("gyutto")
    assert p.get_movie_img(html.fromstring("<h1>Title</h1>"), 0) is None


def test_javbus_japanese_labels_without_runtime(monkeypatch):
    p = load_provider("javbus")
    body = """<div class="container"></div><div class="container main"><h3>AB-12 Title</h3>
    <div class="info col-md-3"><p><span>品番:</span><span>AB-12</span></p>
    <p><span>メーカー:</span><a>Studio</a></p></div></div>"""
    monkeypatch.setattr(p, "request_get", lambda *a, **kw: response(body))
    movie = p.MovieInfo("AB-12")
    p.parse_data(movie)
    assert (movie.title, movie.producer, movie.duration) == ("Title", "Studio", None)


def test_jav321_score_image_without_release_date(monkeypatch):
    p = load_provider("jav321")
    body = """<div><ul class="dropdown-menu"><li><a href="/video/abc12"></a></li></ul>
    <div class="panel-heading"><h3>Title</h3></div><div class="col-md-9">
    <b>品番</b>: AB-12<br><b>平均評価</b><img data-original="https://img.example/img/45.gif"></div></div>"""
    monkeypatch.setattr(p, "post_html", lambda *a, **kw: html.fromstring(body))
    movie = p.MovieInfo("AB-12")
    p.parse_data(movie)
    assert (movie.score, movie.publish_date) == ("9.0", None)


def test_javdb_restricted_detail_uses_matching_card(monkeypatch):
    p = load_provider("javdb")

    def get(url):
        if "search?" in url:
            return html.fromstring("""<div><a class="box" href="ad"></a><a class="box" href="detail" title="Title">
            <div class="video-title"><strong>AB-12</strong></div></a></div>""")
        assert url == "detail"
        raise p.SitePermissionError()

    monkeypatch.setattr(p, "get_html_wrapper", get)
    movie = p.MovieInfo("AB-12")
    p.parse_data(movie)
    assert (movie.title, movie.score) == ("Title", None)


def test_javdatabase_nested_value_stops_at_break():
    p = load_provider("javdatabase")
    page = html.fromstring("<p><b>Title:</b> A<span><em>B</em></span>C<br>next</p>")
    assert p._value_after(page[0]) == "ABC"


def test_javfree_rejects_mismatched_detail(monkeypatch):
    p = load_provider("javfree")
    pages = iter(
        [
            '<article class="hentry"><h2 class="entry-title"><a href="/x">[AB-12] A</a></h2></article>',
            '<h1 class="entry-title">[AB-120] B</h1>',
        ]
    )
    monkeypatch.setattr(p, "get_html", lambda url: html.fromstring(next(pages)))
    with pytest.raises(p.MovieNotFoundError):
        p.parse_data(p.MovieInfo("AB-12"))


def test_javmenu_prefers_lazy_cover(monkeypatch):
    p = load_provider("javmenu")
    page = html.fromstring("""<div><h1>Title</h1><div class="card rounded"><div class="card-body">
    影片资料</div></div><img class="lazy" src="loading_3.gif" data-src="/cover"></div>""")
    monkeypatch.setattr(p, "get_html", lambda url: page)
    movie = p.MovieInfo("AB-12")
    p.parse_data(movie)
    assert movie.cover.endswith("/cover")


def test_mgstage_plain_maker_alt_date_and_line_break(monkeypatch):
    p = load_provider("mgstage")
    body = """<div class="common_detail_cover"><h1>Title</h1><div class="detail_left">
    <a id="EnlargeImage" href="/cover"></a><table><tr><th>品番：</th><td>AB-12</td></tr>
    <tr><th>メーカー：</th><td>Studio</td></tr><tr><th>商品発売日：</th><td>2025/01/02</td></tr>
    </table><dl id="introduction"><dd><p>A<br>B</p></dd></dl></div></div>"""
    monkeypatch.setattr(p.request, "get", lambda *a, **kw: response(body))
    movie = p.MovieInfo("AB-12")
    p.parse_data(movie)
    assert (movie.producer, movie.publish_date, movie.plot) == (
        "Studio",
        "2025-01-02",
        "A\nB",
    )


def test_njav_matches_number_boundary(monkeypatch):
    p = load_provider("njav")
    page = html.fromstring("""<div class="box-item"><div class="detail">
    <a href="wrong">FC2-PPV-1234</a><a href="right"><b>FC2-PPV-123</b> Title</a></div></div>""")
    monkeypatch.setattr(p, "get_html", lambda url: page)
    assert p.search_video(p.MovieInfo("FC2-123")) == "right"


def test_prestige_without_plot_and_label(monkeypatch):
    p = load_provider("prestige")
    body = """<section><h1><span>AB-12</span> Title</h1>
    <div class="c-ratio-image"><picture><source><img src="/cover.jpg?w=2"></picture></div>
    <p>品番：</p><div><p>AB-12</p></div></section>"""
    monkeypatch.setattr(p, "request_get", lambda *a, **kw: response(body))
    movie = p.MovieInfo("AB-12")
    p.parse_data(movie)
    assert (
        movie.title == "Title"
        and movie.cover.endswith("/cover.jpg")
        and movie.plot is None
    )


def test_javlib_detail_without_maker_or_duration(monkeypatch):
    p = load_provider("javlib")
    monkeypatch.setattr(p, "base_url", "https://www.javlibrary.com")
    body = """<html><body><div><div id="rightcolumn"><div><h3><a>AB-12 Title</a></h3></div>
    <img id="video_jacket_img" src="/cover"><div id="video_info">
    <div id="video_id"><table><tr><td class="text">AB-12</td></tr></table></div>
    </div></div></div></body></html>"""
    r = response(body, "https://www.javlibrary.com/cn/?v=1")
    r.history = [response("")]
    monkeypatch.setattr(p.request, "get", lambda url: r)
    movie = p.MovieInfo("AB-12")
    p.parse_data(movie)
    assert (movie.title, movie.duration, movie.producer) == ("Title", None, None)


def test_prestige_catalog_fallback_checks_sku(monkeypatch):
    p = load_provider("prestige")
    hits = [
        {"_source": {"deliveryItemId": sku, "productUuid": uid}}
        for sku, uid in [("XAB-12", "wrong"), ("AB-12", "right")]
    ]

    def get(url, **kwargs):
        if "/api/search?" in url:
            return response(json.dumps({"hits": {"hits": hits}}))
        if "/api/product/" in url:
            assert url.endswith("/right")
            return response(
                json.dumps(
                    {
                        "title": "Catalog title",
                        "playTime": 90,
                        "sku": [{"salesStartAt": "2025-01-15T00:00:00Z"}],
                        "packageImage": {"path": "goods/cover.jpg"},
                    }
                )
            )
        return response("<html></html>")

    monkeypatch.setattr(p, "request_get", get)
    movie = p.MovieInfo("AB-12")
    p.parse_data(movie)
    assert (movie.title, movie.duration, movie.publish_date) == (
        "Catalog title",
        "90",
        "2025-01-15",
    )
    assert movie.url.endswith("/goods/right") and movie.cover.endswith(
        "/api/media/goods/cover.jpg"
    )


def test_fanza_failed_api_and_empty_html_preserves_error(monkeypatch):
    p = load_provider("fanza")
    movie = p.MovieInfo(cid="abc123")

    def fail(movie):
        raise requests.Timeout()

    def missing(movie):
        raise p.MovieNotFoundError(p.__name__, movie.cid)

    monkeypatch.setattr(p, "_digital_detail", fail)
    monkeypatch.setattr(p, "_html_detail", missing)
    with pytest.raises(requests.Timeout):
        p.parse_data(movie)


@pytest.mark.parametrize("runtime,expected", [("65 分", "65"), ("調査中", None)])
def test_fc2ppvdb_non_clock_duration(monkeypatch, runtime, expected):
    p = load_provider("fc2ppvdb")
    page = html.fromstring(
        f'<div class="container"><div><h2><a>Title</a></h2>'
        f"<div>収録時間：<span>{runtime}</span></div></div></div>"
    )
    monkeypatch.setattr(p, "get_html", lambda url: page)
    movie = p.MovieInfo("FC2-123")
    p.parse_data(movie)
    assert (movie.duration, movie.title) == (expected, "Title")


def test_javbus_verification_page_reports_blocked(monkeypatch):
    p = load_provider("javbus")
    monkeypatch.setattr(
        p,
        "request_get",
        lambda *a, **kw: response(
            "<html><head><title>Age Verification</title></head></html>"
        ),
    )
    with pytest.raises(p.SiteBlocked):
        p.parse_data(p.MovieInfo("AB-12"))
