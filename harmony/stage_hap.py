#!/usr/bin/env python3
"""Stage and verify isolated unsigned HAP development variants."""

import json
from pathlib import Path
import shutil
import subprocess
import sys
from zipfile import ZipFile

ABIS = {"arm64-v8a": "aarch64", "x86_64": "x86_64"}
BIN = "writer-pdftex.bin"
TABLET_SUFFIX = ".tabletpreview"
TABLET_LABEL = "Writer Copilot · 平板测试"


def edit_json(path, edit):
    config = json.loads(path.read_text(encoding="utf-8"))
    edit(config)
    path.write_text(json.dumps(config, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def copy_tree(source, destination):
    if source.is_symlink() or not source.is_dir() or any(p.is_symlink() for p in source.rglob("*")):
        raise SystemExit(f"Expected a local directory with no symlinks: {source}")
    shutil.copytree(source, destination, ignore=shutil.ignore_patterns(".DS_Store"))


def stage_project(root, out):
    for subtree in ["AppScope", "hvigor", "entry/src"]:
        copy_tree(root / subtree, out / subtree)
    for config in ["build-profile.json5", "oh-package.json5", "hvigorfile.ts", "entry/build-profile.json5",
                   "entry/oh-package.json5", "entry/oh-package-lock.json5", "entry/hvigorfile.ts"]:
        shutil.copy2(root / config, out / config)

    def unsigned(config):
        config["app"]["signingConfigs"] = []
        for product in config["app"]["products"]:
            product.pop("signingConfig", None)

    edit_json(out / "build-profile.json5", unsigned)


def stage_tablet(root, out):
    stage_project(root, out)

    def identify_app(config):
        config["app"]["bundleName"] += TABLET_SUFFIX

    def app_label(config):
        for item in config["string"]:
            if item["name"] == "app_name":
                item["value"] = TABLET_LABEL
                break
        else:
            raise SystemExit("Missing app_name resource")

    def tablet_manifest(config):
        module = config["module"]
        module["deviceTypes"] = ["tablet"]
        module.pop("executableBinaryPaths", None)

    edit_json(out / "AppScope/app.json5", identify_app)
    edit_json(out / "AppScope/resources/base/element/string.json", app_label)
    edit_json(out / "entry/src/main/module.json5", tablet_manifest)


def stage_tex(root, out, bundle, llvm):
    stage_project(root, out)

    def profile(config):
        config["app"]["products"][0]["compatibleSdkVersion"] = "26.0.0"

    def manifest(config):
        config["module"].update(extractNativeLibs=True,
                                executableBinaryPaths=[{"path": f"libs/{abi}/{BIN}"} for abi in ABIS])

    edit_json(out / "build-profile.json5", profile)
    edit_json(out / "entry/build-profile.json5", lambda config: config.update(
        buildOptionSet=[{"name": "debug", "nativeLib": {"collectAllLibs": True}}]))
    edit_json(out / "entry/src/main/module.json5", manifest)

    resources = out / "entry/src/main/resources/resfile"
    for resource in ["web2c/pdflatex.fmt", "web2c/texmf.cnf"]:
        if not (bundle / "texmf" / resource).is_file():
            raise SystemExit(f"Missing TeX data: {resource}")
    copy_tree(bundle / "texmf", resources / "writer-texmf")
    copy_tree(bundle / "notices", resources / "writer-tex-notices")
    permission = out / "tex-permission.json"
    permission.write_text('{"requestPermissions":[]}\n', encoding="utf-8")
    for abi, arch in ABIS.items():
        binary = bundle / "libs" / abi / BIN
        if not binary.is_file() or binary.is_symlink():
            raise SystemExit(f"Missing regular binary: {binary}")
        report = subprocess.check_output([llvm / "llvm-readelf", "-l", "-d", binary], text=True)
        if (f"/lib/ld-musl-{arch}.so.1]" not in report or
                [line.rsplit("[", 1)[-1] for line in report.splitlines() if "(NEEDED)" in line] != ["libc.so]"] or
                "(RPATH)" in report or "(RUNPATH)" in report):
            raise SystemExit(f"Unexpected interpreter or dependencies: {binary}")
        dest = out / "entry/libs" / abi / BIN
        dest.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run([llvm / "llvm-objcopy", "--remove-section", ".permission",
                        "--add-section", f".permission={permission}", binary, dest], check=True)
        dest.chmod(0o755)


def verify(hap, variant):
    with ZipFile(hap) as package:
        broken = package.testzip()
        if broken:
            raise SystemExit(f"Invalid HAP entry: {broken}")
        manifest = json.loads(package.read("module.json"))
        module, app = manifest["module"], manifest["app"]
        entries = set(package.namelist())
        paths = {entry["path"] for entry in module.get("executableBinaryPaths", [])}
        expected = {f"libs/{abi}/libwriter_pc.so" for abi in ABIS}
        expected.add("ets/modules.abc")
        if variant == "tablet":
            if (module.get("deviceTypes") != ["tablet"] or not app["bundleName"].endswith(TABLET_SUFFIX)
                    or app.get("buildMode") != "debug" or paths
                    or any(name.startswith("libs/") and name.endswith(".bin") for name in entries)):
                raise SystemExit("Invalid tablet debug package, bundle identity, or native executables")
        else:
            bins = {f"libs/{abi}/{BIN}" for abi in ABIS}
            if paths != bins or not module.get("extractNativeLibs") or module.get("deviceTypes") != ["2in1"]:
                raise SystemExit("Invalid executable-bin or device configuration in packaged module.json")
            expected.update(bins)
            expected.update({"resources/resfile/writer-texmf/web2c/pdflatex.fmt",
                             "resources/resfile/writer-texmf/web2c/texmf.cnf",
                             "resources/resfile/writer-tex-notices/pdftex-GPL-2.0"})
        missing = expected.difference(entries)
        if missing:
            raise SystemExit(f"Missing HAP entries: {sorted(missing)}")
    print(f"Verified {variant} HAP archive: {hap}")


if __name__ == "__main__":
    action, *args = sys.argv[1:] or [""]
    if action == "verify" and len(args) == 2 and args[0] in ("tablet", "tex"):
        verify(Path(args[1]), args[0])
    elif action == "stage-tablet" and len(args) == 2:
        stage_tablet(*(Path(arg).resolve(strict=True) for arg in args))
    elif action == "stage-tex" and len(args) == 4:
        stage_tex(*(Path(arg).resolve(strict=True) for arg in args))
    else:
        raise SystemExit(f"Usage: {sys.argv[0]} stage-tablet PROJECT STAGING_DIR | "
                         "stage-tex PROJECT STAGING_DIR TEX_BUNDLE LLVM_BIN | verify tablet|tex HAP")
