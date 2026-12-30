"""Contract-only FANZA substitute. This does not validate the live site parser."""

import sys
from pathlib import Path
from types import SimpleNamespace

sys.path.insert(0, str(Path(__file__).parents[1] / "src"))
from ottertrove_adapters import rpc  # noqa: E402


def parse_data(movie):
    assert movie.cid == "ipx00120"
    assert movie.dvdid == "IPX-120"
    movie.title = "Synthetic CID contract example"
    movie.plot = "Used only for the persistent task and file safety integration test."
    movie.uncensored = False


def load_provider(source):
    assert source == "fanza"
    return SimpleNamespace(parse_data=parse_data)


rpc.load_provider = load_provider
rpc.main()
