"""Assemble the native Linux engine, frozen worker and built UI without user state."""

import argparse
import os
import platform
import tarfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engine", required=True, type=Path)
    parser.add_argument("--worker-dir", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    if platform.system() != "Linux":
        parser.error("Build and verify this archive on Linux")
    dist = ROOT / "ui/dist"
    worker = args.worker_dir.resolve(strict=True)
    for path in [worker / "ottertrove-worker", args.engine, dist / "index.html"]:
        if not path.is_file():
            parser.error(f"Required build output is missing: {path}")
    args.output.parent.mkdir(parents=True, exist_ok=True)

    def permissions(info):
        info.uid = info.gid = 0
        info.uname = info.gname = ""
        if info.issym():
            if os.path.isabs(info.linkname):
                raise ValueError("Absolute link in packaged runtime")
        else:
            info.mode = (
                0o755
                if info.isdir()
                or Path(info.name).name
                in {"ottertrove-worker", "ottertrove-engine", "start.sh"}
                else 0o644
            )
        return info

    for link in worker.rglob("*"):
        if link.is_symlink() and not link.resolve(strict=True).is_relative_to(worker):
            raise ValueError(f"Runtime link escapes bundle: {link}")
    entries = [
        (args.engine, "ottertrove-engine"),
        (worker, "worker"),
        (dist, "ui"),
        (ROOT / "LICENSE", "LICENSE"),
        (ROOT / "packaging/linux/start.sh", "start.sh"),
        (ROOT / "packaging/linux/README.md", "README.md"),
    ]
    with tarfile.open(args.output, "w:gz", compresslevel=5) as archive:
        for source, dest in entries:
            archive.add(source, arcname="OtterTrove/" + dest, filter=permissions)


if __name__ == "__main__":
    main()
