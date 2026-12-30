"""Exercise suffix recognition and read-only output through the real HTTP stream."""

import base64
import io
import json
import os
import sqlite3
import subprocess
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

import pytest
import requests
from PIL import Image


def test_playground_recognition_scrape_and_no_writes(tmp_path):
    root = Path(__file__).resolve().parents[2]
    binary = Path(
        os.environ.get(
            "OTTERTROVE_TEST_ENGINE",
            root
            / "target"
            / "debug"
            / ("ottertrove-engine.exe" if os.name == "nt" else "ottertrove-engine"),
        )
    )
    if not binary.is_file():
        pytest.skip("Build the engine first")
    data = tmp_path / "data"
    env = {k: v for k, v in os.environ.items() if not k.startswith("OTTERTROVE_")}
    p = subprocess.Popen(
        [
            str(binary.resolve()),
            "serve",
            "--listen",
            "127.0.0.1:0",
            "--data-dir",
            str(data),
            "--worker-python",
            sys.executable,
            "--worker-script",
            str(Path(__file__).with_name("fixture_worker.py")),
        ],
        cwd=root,
        stdout=subprocess.PIPE,
        env=env,
    )
    try:
        url = json.loads(p.stdout.readline())["address"] + "/api/v1"
        s = requests.Session()
        s.trust_env = False
        s.headers["x-ottertrove-local"] = "1"

        def post(names):
            return s.post(url + "/playground", json={"filenames": names}, timeout=30)

        assert post(["ABC-123.mp4"]).status_code == 401
        s.post(
            url + "/auth/setup",
            headers={"x-ottertrove-setup-token": (data / "setup-token").read_text()},
            json={"allow_local": True},
            timeout=8,
        ).raise_for_status()

        def save_settings(configure):
            config = s.get(url + "/settings", timeout=8).json()
            configure(config["settings"])
            s.put(url + "/settings", json=config, timeout=8).raise_for_status()

        def enable_outputs(settings):
            settings.update(
                sources=["airav", "avwiki"],
                retries=0,
                mode="copy",
                naming="{num}",
                nfo=True,
                poster=True,
            )
            settings["output"].update(
                video_named_nfo=True,
                structured_ratings=True,
                identifier_in_title=True,
                omit_default_country=True,
                omit_default_certification=True,
                multipart_nfo=True,
                multipart_poster=True,
                optimize_plex_multipart=True,
                custom_tags=["字幕"],
            )
            settings["suffix"]["keep"] = True
            settings["suffix"]["rules"].append(
                {
                    "standard": "-V2",
                    "aliases": ["ALT"],
                    "enabled": True,
                    "genres": ["自定义版本"],
                    "tags": ["字幕", "修订版"],
                }
            )

        def simulate(names):
            response = post(names)
            response.raise_for_status()
            events = [json.loads(line) for line in response.iter_lines()]
            assert events[-1]["type"] == "done"
            return events

        save_settings(enable_outputs)

        def rows():
            with sqlite3.connect(data / "ottertrove.sqlite3") as db:
                return list(db.iterdump())

        before = rows()
        paths = set(data.rglob("*"))
        for invalid in [[], ["ABC-123.mp4"] * 51, ["/tmp/ABC-123.mp4"]]:
            assert post(invalid).status_code == 400
        events = simulate(
            [
                "ABC-123_ALT-CD1.MKV",
                "ABC-123-CD2-V2.mp4",
                "无番号_中字.mkv",
                "ABC-123-CD2-V2.zh-CN.forced.srt",
                "poster.jpg",
            ]
        )
        first = events[0]
        assert first["identifiers"] == ["ABC-123"]
        assert [f["kind"] for f in first["files"]] == [
            "video",
            "video",
            "video",
            "subtitle",
            "other",
        ]
        assert [f.get("identifier") for f in first["files"]] == [
            "ABC-123",
            "ABC-123",
            None,
            "ABC-123",
            None,
        ]
        assert [f["disc"] for f in first["files"][:2]] == [1, 2]
        assert first["files"][0]["suffix"] == {
            "raw": "_ALT",
            "standard": "-V2",
            "genres": ["自定义版本"],
            "tags": ["字幕", "修订版"],
        }
        assert first["files"][2]["suffix"]["standard"] == "-C"
        assert first["files"][3]["suffix"]["standard"] == "-V2"
        sources = [e for e in events if e["type"] == "source"]
        assert [e["source"] for e in sources] == ["airav", "avwiki"]
        assert sources[0]["status"] != "ok" and sources[1]["status"] == "ok"
        meta = next(e for e in events if e["type"] == "metadata")
        assert meta["data"]["title"] == "Offline integration example"
        assert meta["origins"]["cover"] == "avwiki"
        art = next(e for e in events if e["type"] == "artwork")
        image = Image.open(io.BytesIO(base64.b64decode(art["thumbnail"].split(",")[1])))
        assert image.format == "JPEG" and image.size == (254, 360)
        output = next(e["output"] for e in events if e["type"] == "output")
        targets = [(t["kind"], Path(t["target"])) for t in output["targets"]]
        assert ("video", Path("ABC-123/ABC-123-V2 - cd1.MKV")) in targets
        assert (
            "subtitle",
            Path("ABC-123/ABC-123-V2 - cd2.zh-CN.forced.srt"),
        ) in targets
        assert {p.name for k, p in targets if k == "nfo"} == {
            "movie.nfo",
            "ABC-123-V2 - cd1.nfo",
            "ABC-123-V2 - cd2.nfo",
        }
        assert {p.name for k, p in targets if k == "poster_copy"} == {
            "ABC-123-V2 - cd1.jpg",
            "ABC-123-V2 - cd2.jpg",
        }
        assert not output["conflicts"]
        assert any("Plex NFO Movie" in warning for warning in output["warnings"])
        assert any("同一文件格式" in warning for warning in output["warnings"])
        nfo = ET.fromstring(output["nfo"])
        assert nfo.findtext("title") == "ABC-123 Offline integration example"
        assert nfo.findtext("genre") == "自定义版本"
        assert [tag.text for tag in nfo.findall("tag")] == ["字幕", "修订版"]
        assert all(
            nfo.find(k) is None for k in ("mpaa", "country", "rating", "ratings")
        )

        def output_for(*names):
            return next(e["output"] for e in simulate(names) if e["type"] == "output")

        conflict = output_for("ABC-123-C-CD1.mkv", "ABC-123-UC-CD2.mkv")
        assert not conflict["targets"]
        assert "不同后缀版本" in conflict["conflicts"][0]
        subtitle_only = simulate(["ABC-123-V2.zh.srt"])
        assert subtitle_only[0]["files"][0]["suffix"]["standard"] == "-V2"
        assert not subtitle_only[0]["identifiers"]
        assert len(subtitle_only) == 2
        assert rows() == before
        assert set(data.rglob("*")) == paths

        save_settings(lambda settings: settings.update(nfo=False))
        output = output_for(
            "ABC-123 - cd1.mkv", "ABC-123 - cd0.MKV", "ABC-123-cd00.zh-CN.srt"
        )
        targets = {
            (item["kind"], Path(item["target"]).name) for item in output["targets"]
        }
        assert ("video", "ABC-123 - cd1.MKV") in targets
        assert ("video", "ABC-123 - cd2.mkv") in targets
        assert ("subtitle", "ABC-123 - cd1.zh-CN.srt") in targets
        assert not output["warnings"]

        output = output_for(*(f"ABC-123-cd{number}.mkv" for number in range(1, 10)))
        assert not output["conflicts"]
        assert any("8 个分盘" in warning for warning in output["warnings"])
        assert sum(item["kind"] == "video" for item in output["targets"]) == 9

        def use_metadata_only(settings):
            settings.update(mode="metadata_only", nfo=True, poster=False, fanart=False)
            settings["suffix"]["write_nfo"] = False

        save_settings(use_metadata_only)
        before = rows()
        output = output_for("ABC-123_ALT.mkv")
        assert output["mode"] == "metadata_only"
        assert output["targets"] == [{"kind": "nfo", "target": "ABC-123_ALT.nfo"}]
        nfo = ET.fromstring(output["nfo"])
        assert nfo.find("genre") is None
        assert [tag.text for tag in nfo.findall("tag")] == ["字幕"]
        output = output_for("ABC-123-CD1.mkv", "ABC-123-CD2.mkv")
        assert not any(item["kind"] == "video" for item in output["targets"])
        assert any(
            "保留视频和字幕的文件名" in warning for warning in output["warnings"]
        )
        assert rows() == before
        assert set(data.rglob("*")) == paths
    finally:
        p.terminate()
        p.wait(timeout=10)
