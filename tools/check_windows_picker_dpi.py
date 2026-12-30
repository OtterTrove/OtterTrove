"""Check engine-owned native pickers on an interactive Windows desktop."""

import argparse
import ctypes as ct
import json
import os
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from ctypes import wintypes as wt
from pathlib import Path
from urllib.request import ProxyHandler, Request, build_opener

ROOT = Path(__file__).resolve().parents[1]


def window_probe(pid, pending, caption_text):
    user = ct.WinDLL("user32", use_last_error=True)

    def api(name, result, *args):
        func = getattr(user, name)
        func.restype, func.argtypes = result, args
        return func

    callback = ct.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
    enum = api("EnumWindows", wt.BOOL, callback, wt.LPARAM)
    owner = api("GetWindowThreadProcessId", wt.DWORD, wt.HWND, ct.POINTER(wt.DWORD))
    title = api("GetWindowTextW", ct.c_int, wt.HWND, wt.LPWSTR, ct.c_int)
    window_class = api("GetClassNameW", ct.c_int, wt.HWND, wt.LPWSTR, ct.c_int)
    context = api("GetWindowDpiAwarenessContext", ct.c_void_p, wt.HWND)
    equal = api("AreDpiAwarenessContextsEqual", wt.BOOL, ct.c_void_p, ct.c_void_p)
    dpi_for = api("GetDpiForWindow", wt.UINT, wt.HWND)
    post = api("PostMessageW", wt.BOOL, wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM)
    found = []

    @callback
    def visit(hwnd, _):
        process = wt.DWORD()
        owner(hwnd, ct.byref(process))
        if process.value == pid:
            caption, kind = ct.create_unicode_buffer(128), ct.create_unicode_buffer(32)
            title(hwnd, caption, len(caption))
            window_class(hwnd, kind, len(kind))
            if caption.value == caption_text and kind.value == "#32770":
                found.append(hwnd)
        return True

    deadline = time.monotonic() + 12
    while time.monotonic() < deadline:
        enum(visit, 0)
        if found:
            hwnd = found[0]
            pmv2, dpi = bool(equal(context(hwnd), -4)), dpi_for(hwnd)
            if not post(hwnd, 0x0010, 0, 0):  # WM_CLOSE
                raise ct.WinError(ct.get_last_error())
            return pmv2, dpi
        if pending.done():
            pending.result()
            break
        time.sleep(0.1)
    raise RuntimeError(
        "No matching picker HWND. Check for an interactive Windows desktop."
    )


def run(engine, expected):
    with tempfile.TemporaryDirectory(prefix="ottertrove-picker-dpi-") as tmp:
        data = Path(tmp) / "data"
        args = [
            str(engine),
            "serve",
            "--listen",
            "127.0.0.1:0",
            "--data-dir",
            str(data),
        ]
        env = {k: v for k, v in os.environ.items() if not k.startswith("OTTERTROVE_")}
        with (Path(tmp) / "ready.log").open("wb") as log:
            proc = subprocess.Popen(
                args,
                cwd=ROOT,
                env=env,
                stdout=log,
                creationflags=subprocess.CREATE_NO_WINDOW,
            )
            try:
                for _ in range(100):
                    lines = (Path(tmp) / "ready.log").read_bytes().splitlines()
                    if lines and lines[0].endswith(b"}"):
                        break
                    if proc.poll() is not None:
                        raise RuntimeError("Test engine exited during startup")
                    time.sleep(0.1)
                else:
                    raise RuntimeError("Timed out waiting for the engine")
                url = json.loads(lines[0])["address"] + "/api/v1"

                def send(path, body, headers):
                    req = Request(
                        url + path,
                        data=json.dumps(body).encode(),
                        headers={
                            "Content-Type": "application/json",
                            "Accept": "application/json",
                            "User-Agent": "OtterTrove-Picker-Check/2",
                            "x-ottertrove-local": "1",
                            **headers,
                        },
                    )
                    with build_opener(ProxyHandler({})).open(req, timeout=20) as res:
                        return json.load(res)

                send(
                    "/auth/setup",
                    {"allow_local": True},
                    {
                        "x-ottertrove-setup-token": (data / "setup-token")
                        .read_text()
                        .strip()
                    },
                )
                with ThreadPoolExecutor(max_workers=1) as pool:
                    for path, label in (
                        ("/directories/pick", "选择媒体库文件夹"),
                        ("/settings/pick-ca", "选择 CA 证书"),
                    ):
                        pending = pool.submit(send, path, {}, {})
                        pmv2, dpi = window_probe(proc.pid, pending, label)
                        if pending.result(timeout=5) is not None:
                            raise RuntimeError("Cancel did not return null")
                        if (
                            not pmv2
                            or dpi == 0
                            or (expected is not None and dpi != expected)
                        ):
                            raise RuntimeError(
                                f"{label}: PerMonitorV2={pmv2}, effective DPI={dpi}, expected DPI={expected}"
                            )
                        print(
                            f"PASS {path}: PerMonitorV2, {dpi} DPI; cancellation returned null."
                        )
            finally:
                proc.terminate()
                proc.wait(timeout=10)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--engine", type=Path, default=ROOT / "target/debug/ottertrove-engine.exe"
    )
    parser.add_argument(
        "--expected-dpi",
        type=int,
        help="Known effective DPI of the display showing the picker",
    )
    args = parser.parse_args()
    if sys.platform != "win32":
        parser.error("requires Windows")
    if not args.engine.is_file():
        parser.error("engine missing; first run cargo build --locked")
    run(args.engine.resolve(), args.expected_dpi)
