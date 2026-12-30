# PyInstaller onedir distribution. Providers are executable Python source modules
# loaded into fresh namespaces; include them explicitly and collect optional data.
from pathlib import Path
from PyInstaller.utils.hooks import collect_all

root = Path(SPECPATH)
source = root / "src" / "ottertrove_adapters"
datas = [(str(source / "providers" / "*.py"), "ottertrove_adapters/providers"),
         (str(source / "resources"), "ottertrove_adapters/resources"),
         (str(root.parent / "contracts" / "sources.json"), "ottertrove_adapters/resources")]
binaries = []
hiddenimports = [
    "ottertrove_adapters.base",
    "ottertrove_adapters.types",
    "ottertrove_adapters.errors",
    "ottertrove_adapters.adapter_identifiers",
    "ottertrove_adapters.crop",
]
for package in ("opencc", "pymediainfo", "slimeface"):
    try:
        package_data, package_binaries, package_imports = collect_all(package)
        datas += package_data
        binaries += package_binaries
        hiddenimports += package_imports
    except ImportError:
        if package != "slimeface":
            raise

a = Analysis([str(root / "worker.py")], pathex=[str(root / "src")], binaries=binaries,
             datas=datas, hiddenimports=hiddenimports, excludes=["pytest", "tkinter"])
pyz = PYZ(a.pure)
exe = EXE(pyz, a.scripts, [], exclude_binaries=True, name="ottertrove-worker", console=True)
coll = COLLECT(exe, a.binaries, a.datas, name="ottertrove-worker")
