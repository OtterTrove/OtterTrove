"""The source manifest is shared with the Rust binary and packaged explicitly."""

import json
from pathlib import Path

_package = Path(__file__).parent
_manifest = _package / "resources" / "sources.json"
if not _manifest.is_file():
    _manifest = _package.parents[2] / "contracts" / "sources.json"
_value = json.loads(_manifest.read_text(encoding="utf-8"))
if _value["format_version"] != 1:
    raise ValueError("Unsupported source registry")
REGISTRY = {source["id"]: source for source in _value["sources"]}
SOURCES = tuple(REGISTRY)
RESOURCES = _value["resources"]
