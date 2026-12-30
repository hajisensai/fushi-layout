"""在新工程内装配进程内试读入口，独立核对发布 APK 与本轮输入。"""

import argparse
import hashlib
import json
import os
import re
import shutil
import struct
from pathlib import Path
from zipfile import ZIP_STORED, ZipFile, ZipInfo

from prepare import replace
from preview_files import ROOT, apk_for, project_for, report_for
from verify import ABIS, elf, require

FLUTTER = ROOT / "bindings/flutter"
TARGETS = [row for row in ABIS if row["flutter"]]
ADAPTER = "libfl_dart.so"
LIBRARIES = (ADAPTER, "libflutter.so", "libapp.so")
ASSETS = "assets/flutter_assets/"
FONT = "NotoSansSC.ttf"
# 与 copy_preview_fonts.ps1 的简中字体对应，同一 google/fonts 提交的 OFL 原件。
LICENSE_HASH = "1c05c68c34f9708415aada51f17e1b0092d2cea709bf4a94cd38114f9e73d7d9"


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def assets(repo: Path) -> dict[str, Path]:
    """只接收仓库锁定输入。未准备好字体和声明时停止，不从网络或设备回退。"""
    fonts = repo / "conformance/fonts"
    manifest = json.loads((fonts / "fonts.json").read_text(encoding="utf8"))
    entries = [row for row in manifest["files"] if row["file"] == FONT]
    font = fonts / "files" / FONT
    require(len(entries) == 1 and digest(font.read_bytes()) == entries[0]["sha256"], "简中字体未锁定或摘要不符")
    license_file = fonts / "files" / f"{LICENSE_HASH}.OFL.txt"
    require(digest(license_file.read_bytes()) == LICENSE_HASH, "字体许可摘要不符")
    return {
        f"assets/{FONT}": font,
        "assets/fonts.css": fonts / "fonts.css",
        f"{FONT}.OFL.txt": license_file,
        "THIRD_PARTY_NOTICES": repo / "THIRD_PARTY_NOTICES",
        "LICENSE": repo / "LICENSE",
    }


def native_library(target: Path, row: dict) -> Path:
    return target / "fl-dart" / row["rust"] / ADAPTER


def prepare_sources(project: Path, ndk_version: str) -> None:
    app = project / "android/app"
    gradle = app / "build.gradle.kts"
    require(project.resolve().parent == (ROOT / "target").resolve() and gradle.is_file(),
            "需要仓库 target 下的新 Flutter 工程")
    require(re.fullmatch(r"\d+\.\d+\.\d+", ndk_version) is not None, "NDK 版本无效")
    require('applicationId = "dev.fushilayout.fl_native_reader"' in gradle.read_text(encoding="utf8"),
            "原生试读应用标识不符")
    # 只操作独立工程，保留 SDK 的标准 FlutterActivity 和渲染器选择。
    (project / "assets").mkdir()
    inputs = assets(ROOT)
    for name, source in inputs.items():
        shutil.copyfile(source, project / name)
    for name in ("page_demo.dart", "font_picker.dart"):
        shutil.copyfile(FLUTTER / "example/lib" / name, project / "lib" / name)
    shutil.copyfile(FLUTTER / "example/lib/native.dart", project / "lib/main.dart")

    replace(app / "src/main/AndroidManifest.xml", 'android:label="fl_native_reader"',
            'android:label="Fushi 原生试读"')
    replace(gradle, "ndkVersion = flutter.ndkVersion", f'ndkVersion = "{ndk_version}"')
    replace(gradle, "minSdk = flutter.minSdkVersion", "minSdk = 24")
    replace(gradle, 'signingConfig = signingConfigs.getByName("debug")',
            'signingConfig = signingConfigs.getByName("preview")')
    replace(gradle, "    buildTypes {", """    packaging {
        jniLibs {
            useLegacyPackaging = false
            keepDebugSymbols.add("**/libfl_dart.so")
        }
    }
    signingConfigs {
        create("preview") {
            storeFile = rootProject.file("preview.p12")
            storeType = "PKCS12"
            storePassword = System.getenv("FL_PREVIEW_STORE_PASSWORD")
            keyPassword = System.getenv("FL_PREVIEW_STORE_PASSWORD")
            keyAlias = "androiddebugkey"
        }
    }
    buildTypes {""")
    replace(project / "android/gradle.properties", "-Xmx8G", "-Xmx2048m")
    package = """name: fl_native_reader
publish_to: none
environment:
  sdk: '>=3.5.0 <4.0.0'
dependencies:
  flutter:
    sdk: flutter
  fushi_layout:
    path: ../../bindings/flutter
flutter:
  uses-material-design: true
  assets:
"""
    package += "".join(f"    - {name}\n" for name in inputs)
    (project / "pubspec.yaml").write_text(package, encoding="utf8", newline="\n")


def prepare(project: Path, target: Path, ndk_version: str) -> None:
    prepare_sources(project, ndk_version)
    for row in TARGETS:
        folder = project / "android/app/src/main/jniLibs" / row["abi"]
        folder.mkdir(parents=True)
        shutil.copyfile(native_library(target, row), folder / ADAPTER)


def library_offset(apk: Path, info: ZipInfo) -> int:
    """读取本地文件头的额外字段长度。中央目录不一定保留了对齐填充。"""
    require(info.compress_type == ZIP_STORED, f"原生库被压缩 {info.filename}")
    with apk.open("rb") as file:
        file.seek(info.header_offset)
        header = file.read(30)
    require(len(header) == 30 and header.startswith(b"PK\x03\x04"), "APK 本地文件头无效")
    name_length, extra_length = struct.unpack_from("<HH", header, 26)
    offset = info.header_offset + 30 + name_length + extra_length
    require(offset % 16384 == 0, f"APK 原生库未按 16 KiB 对齐 {info.filename}")
    return offset


def verify_library(archive: ZipFile, apk: Path, row: dict, name: str, target: Path) -> dict:
    path = f"lib/{row['abi']}/{name}"
    offset = library_offset(apk, archive.getinfo(path))
    data = archive.read(path)
    details = elf(data, row)
    require(details["alignment"] >= 16384, f"ELF 加载段未按 16 KiB 对齐 {path}")
    if name == ADAPTER:
        require(data == native_library(target, row).read_bytes(), f"随包适配器与本轮产物不同 {path}")
    if name == "libapp.so":
        # 防止只把适配器打进 JNI 目录，实际却编译了空白模板或进程版入口。
        require(b"fl_dart_api_v1" in data and ADAPTER.encode("ascii") in data, f"AOT 缺少原生通道入口 {path}")
    return {**details, "apk_offset": offset}


def report(target: Path, apk: Path, inputs: dict[str, Path]) -> dict:
    expected = {f"lib/{row['abi']}/{name}" for row in TARGETS for name in LIBRARIES}
    with ZipFile(apk) as archive:
        names = archive.namelist()
        require(len(names) == len(set(names)), "APK 内存在重复路径")
        require({name for name in names if name.endswith(".so")} == expected, "原生库清单或三架构不符")
        require(ASSETS + "kernel_blob.bin" not in names, "发布 APK 含调试内核")
        libraries = {
            row["abi"]: {name: verify_library(archive, apk, row, name, target) for name in LIBRARIES}
            for row in TARGETS
        }
        resources = {}
        manifest_path = ASSETS + "AssetManifest.bin"
        require(manifest_path in names, "缺少 Flutter 资源清单")
        manifest = archive.read(manifest_path)
        for name, source in inputs.items():
            path = ASSETS + name
            require(path in names and name.encode("utf8") in manifest, f"资源未打包或未登记 {name}")
            data = archive.read(path)
            require(bool(data) and data == source.read_bytes(), f"资源内容不符 {name}")
            resources[name] = digest(data)
    return {"apk": {"bytes": apk.stat().st_size, "sha256": digest(apk.read_bytes())},
            "libraries": libraries, "resources": resources}


def write_report(destination: Path, text: str) -> None:
    """复核已有 APK 时不能误把报告写回 APK、自身输入或前一轮证据。"""
    with destination.open("x", encoding="utf8", newline="\n") as output:
        output.write(text + "\n")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", type=Path, help="核对当前 Cargo 构建缓存目录")
    commands = parser.add_subparsers(dest="command", required=True)
    setup = commands.add_parser("prepare")
    setup.add_argument("project", type=Path)
    setup.add_argument("ndk_version")
    check = commands.add_parser("verify")
    check.add_argument("apk", type=Path)
    check.add_argument("--out", type=Path)
    args = parser.parse_args()
    target = Path(os.environ.get("CARGO_TARGET_DIR") or ROOT / "target")
    require(target.is_absolute() and (args.target is None or args.target.absolute() == target),
            "缓存位置必须与 CARGO_TARGET_DIR 一致，未设置时使用仓库 target")
    if args.command == "prepare":
        prepare(project_for(args.project, "native", apk=False), target, args.ndk_version)
        return
    project = project_for(args.apk, "native", apk=True)
    output = report_for(project, args.out) if args.out else None
    result = report(target, apk_for(project, "native"), assets(ROOT))
    text = json.dumps(result, indent=2, sort_keys=True)
    if output:
        write_report(output, text)
    print(text)


if __name__ == "__main__":
    main()
