import csv
import re
from pathlib import Path

re_escape = re.escape


def resource_path(path):
    return str(Path(__file__).parent / "resources" / Path(path).name)


class MovieInfo:
    def __init__(self, dvdid=None, /, *, cid=None):
        self.dvdid = dvdid
        self.cid = cid
        for field in (
            "url",
            "plot",
            "cover",
            "big_cover",
            "genre",
            "genre_id",
            "genre_norm",
            "score",
            "title",
            "ori_title",
            "magnet",
            "serial",
            "actress",
            "actress_pics",
            "director",
            "duration",
            "producer",
            "publisher",
            "uncensored",
            "publish_date",
            "preview_pics",
            "preview_video",
        ):
            setattr(self, field, None)


class GenreMap(dict):
    def __init__(self, file):
        with open(resource_path(file), encoding="utf-8-sig", newline="") as stream:
            super().__init__(
                {row["id"]: row["translate"] for row in csv.DictReader(stream)}
            )

    def map(self, values):
        return [self.get(value, value) for value in values if self.get(value, value)]


def strftime_to_minutes(value):
    parts = list(map(int, value.split(":")))
    if len(parts) == 2:
        return parts[0] + round(parts[1] / 60)
    if len(parts) == 3:
        return parts[0] * 60 + parts[1] + round(parts[2] / 60)
    raise ValueError("Invalid duration")
