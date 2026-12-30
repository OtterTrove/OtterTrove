"""Entry point also used by PyInstaller; stdout is exclusively the RPC channel."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent / "src"))
from ottertrove_adapters.rpc import main  # noqa: E402

if __name__ == "__main__":
    main()
