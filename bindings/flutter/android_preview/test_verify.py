"""离线验证架构、页对齐和 APK 内容。"""
import struct
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

import native_reader
import preview_files
from reader_flow import PACKAGES, Preview, parse_screen
from verify import ABIS, elf, report


def sample(row: dict) -> bytes:
    wide = row["bits"] == 64
    buf = bytearray(128)
    buf[:7] = b"\x7fELF" + bytes([2 if wide else 1, 1, 1])
    struct.pack_into("<HH", buf, 16, 3, row["machine"])
    struct.pack_into("<Q" if wide else "<I", buf, 32 if wide else 28, 64)
    struct.pack_into("<HH", buf, 54 if wide else 42, 56 if wide else 32, 1)
    struct.pack_into("<I", buf, 64, 1)
    struct.pack_into("<I", buf, 64 + (48 if wide else 28), 16384 if wide else 4096)
    return bytes(buf)


class AndroidHostTests(unittest.TestCase):
    def test_architecture_and_headers(self) -> None:
        self.assertEqual({row["abi"] for row in ABIS}, {"arm64-v8a", "armeabi-v7a", "x86", "x86_64"})
        for row in ABIS:
            data = sample(row)
            self.assertEqual(elf(data, row)["bytes"], 128)
            for other in ABIS:
                if row != other:
                    with self.assertRaises(ValueError):
                        elf(data, other)
            for length in [0, 63, 80]:
                with self.assertRaises(ValueError):
                    elf(data[:length], row)
            short = bytearray(data)
            struct.pack_into("<I", short, 64 + (48 if row["bits"] == 64 else 28), 2048)
            with self.assertRaises(ValueError):
                elf(short, row)

    def test_mismatched_apk(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for row in ABIS:
                host = root / row["rust"] / "release/examples/fl_view_host"
                host.parent.mkdir(parents=True)
                host.write_bytes(sample(row))
            self.assertEqual(len(report(root, None)["hosts"]), 4)
            apk = root / "demo.apk"
            for variant in ["missing", "extra", "wrong_host", "missing_host", "no_license", "ok"]:
                with ZipFile(apk, "w") as z:
                    for row in ABIS:
                        if not row["flutter"] and variant != "extra":
                            continue
                        if variant == "missing" and row["abi"] == "armeabi-v7a":
                            continue
                        data = sample(row)
                        path = "lib/" + row["abi"]
                        z.writestr(path + "/libflutter.so", data)
                        if variant == "missing_host" and row["abi"] == "arm64-v8a":
                            continue
                        z.writestr(path + "/libfl_view_host.so",
                                   data + b"changed" if variant == "wrong_host" else data)
                    for font in ("NotoSansSC", "NotoSansJP", "NotoSerif", "NotoSansHebrew"):
                        z.writestr(f"assets/flutter_assets/fonts/files/{font}.ttf", b"font")
                        if variant != "no_license":
                            z.writestr(f"assets/flutter_assets/{font}.ttf.OFL.txt", b"license")
                if variant == "ok":
                    result = report(root, apk)
                    self.assertEqual(result["apk"]["bytes"], apk.stat().st_size)
                    self.assertEqual({k for k, v in result["hosts"].items() if "flutter_bytes" in v},
                                     {"arm64-v8a", "armeabi-v7a", "x86_64"})
                else:
                    with self.assertRaises(ValueError):
                        report(root, apk)


def native_sample(row: dict, alignment: int = 16384) -> bytes:
    data = bytearray(sample(row))
    struct.pack_into("<I", data, 64 + (48 if row["bits"] == 64 else 28), alignment)
    return bytes(data)


def write_library(archive: ZipFile, name: str, data: bytes, fault: str) -> None:
    info = ZipInfo(name)
    # 中央目录没有参与计算。模拟实际打包器在本地文件头写入的对齐填充。
    padding = -(archive.fp.tell() + 30 + len(name)) % 16384
    if padding < 4:
        padding += 16384
    if fault == "unaligned":
        padding += 1
    info.extra = struct.pack("<HH", 0xd935, padding - 4) + bytes(padding - 4)
    if fault == "compressed":
        info.compress_type = ZIP_DEFLATED
    archive.writestr(info, data)


class NativeReaderTests(unittest.TestCase):
    def setUp(self) -> None:
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.base = Path(folder.name)
        self.apk = self.base / "reader.apk"
        self.inputs: dict[str, Path] = {}
        for name in ["assets/fonts.css", "assets/NotoSansSC.ttf", "NotoSansSC.ttf.OFL.txt",
                     "THIRD_PARTY_NOTICES", "LICENSE"]:
            path = self.base / name
            path.parent.mkdir(exist_ok=True)
            path.write_bytes(name.encode())
            self.inputs[name] = path

    def packaged_bytes(self, row: dict, name: str, fault: str) -> bytes:
        small = row["abi"] == "armeabi-v7a" and fault == "short"
        if name == "libfl_dart.so":
            data = native_sample(row, 4096 if small else 16384)
            library = native_reader.native_library(self.base, row)
            library.parent.mkdir(parents=True, exist_ok=True)
            library.write_bytes(data)
            return data + b"changed" if fault == "substituted" else data
        if name == "libapp.so" and fault != "stub":
            return native_sample(row) + b"fl_dart_api_v1\0libfl_dart.so"
        return native_sample(row)

    def make_apk(self, fault: str = "") -> None:
        with ZipFile(self.apk, "w") as archive:
            for row in native_reader.TARGETS:
                abi = row["abi"]
                for library in native_reader.LIBRARIES:
                    if fault == "missing" and abi == "arm64-v8a" and library == "libapp.so":
                        continue
                    data = self.packaged_bytes(row, library, fault)
                    write_library(archive, f"lib/{abi}/{library}", data, fault)
            if fault == "process":
                archive.writestr("lib/arm64-v8a/libfl_view_host.so", b"host")
            if fault == "debug":
                archive.writestr(native_reader.ASSETS + "kernel_blob.bin", b"debug")
            if fault != "no_manifest":
                archive.writestr(native_reader.ASSETS + "AssetManifest.bin", "\0".join(self.inputs))
            for name, source in self.inputs.items():
                data = b"tampered" if name == fault else source.read_bytes()
                archive.writestr(native_reader.ASSETS + name, data)

    def test_native_reader(self) -> None:
        self.make_apk()
        result = native_reader.report(self.base, self.apk, self.inputs)
        self.assertEqual(set(result["libraries"]), {"arm64-v8a", "armeabi-v7a", "x86_64"})
        self.assertEqual(set(result["resources"]), set(self.inputs))
        for libraries in result["libraries"].values():
            self.assertEqual(set(libraries), {"libapp.so", "libflutter.so", "libfl_dart.so"})
            for info in libraries.values():
                self.assertEqual(info["apk_offset"] % 16384, 0)

    def test_refuses_overwrite(self) -> None:
        self.make_apk()
        destination = self.base / "result.json"
        native_reader.write_report(destination, "{}")
        for path in (self.apk, destination, *self.inputs.values()):
            before = path.read_bytes()
            with self.assertRaises(FileExistsError):
                native_reader.write_report(path, "overwritten")
            self.assertEqual(path.read_bytes(), before)

    def test_rejects_incomplete_or_inconsistent_package(self) -> None:
        for fault in ["missing", "substituted", "process", "debug", "stub", "no_manifest", "unaligned", "compressed",
                      *self.inputs, "short"]:
            with self.subTest(fault=fault):
                self.make_apk(fault)
                with self.assertRaises(ValueError):
                    native_reader.report(self.base, self.apk, self.inputs)


class PreviewFilesTests(unittest.TestCase):
    def setUp(self) -> None:
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        scope = patch.object(preview_files, "ROOT", self.root)
        scope.start()
        self.addCleanup(scope.stop)
        self.project = self.root / "target" / ("fl-native-" + "a" * 32)
        self.apk = self.project / "build/app/outputs/flutter-apk/app-release.apk"
        self.apk.parent.mkdir(parents=True)
        self.apk.write_bytes(b"preview")

    def test_only_the_selected_build_and_variant(self) -> None:
        project = preview_files.project_for(self.apk, "native", apk=True)
        self.assertEqual(project, self.project)
        self.assertEqual(preview_files.apk_for(project, "native"), self.apk)
        self.assertEqual(preview_files.project_for(project, "native", apk=False), project)
        for request in [self.apk.with_suffix(".zip"), self.apk.with_name("app-debug.apk"),
                        self.root / self.apk.name, self.apk.parent / ".." / self.apk.parent.name / self.apk.name]:
            with self.subTest(request=request), self.assertRaises(ValueError):
                preview_files.project_for(request, "native", apk=True)
        with self.assertRaises(ValueError):
            preview_files.project_for(self.apk, "process", apk=True)
        other = self.root / "target" / ("fl-android-" + "1" * 32)
        debug = other / "build/app/outputs/flutter-apk/app-debug.apk"
        debug.parent.mkdir(parents=True)
        debug.write_bytes(b"debug")
        self.assertEqual(preview_files.project_for(debug, "process", apk=True), other)
        self.assertEqual(preview_files.apk_for(other, "process"), debug)

    def test_report_cannot_redirect_or_replace_a_prior_result(self) -> None:
        expected = self.project / "size-report.json"
        destination = preview_files.report_for(self.project, expected)
        self.assertEqual(destination, expected)
        native_reader.write_report(destination, "{}")
        with self.assertRaises(FileExistsError):
            native_reader.write_report(destination, "wrong")
        with self.assertRaises(ValueError):
            preview_files.report_for(self.project, self.root / expected.name)
        with self.assertRaises(ValueError):
            preview_files.report_for(self.project, self.apk)
        self.assertEqual(expected.read_bytes().strip(), b"{}")

    def test_rejects_linked_packages_before_running_adb(self) -> None:
        duplicate = self.root / "second.apk"
        duplicate.hardlink_to(self.apk)
        demo = Preview("emulator-5554", "native")
        with patch.object(demo, "shell") as shell:
            with self.assertRaisesRegex(ValueError, "普通且未被链接"):
                demo.exercise(self.apk)
            shell.assert_not_called()

    def test_directory_link_is_not_a_build(self) -> None:
        link = self.root / "target" / ("fl-native-" + "b" * 32)
        try:
            link.symlink_to(self.project, target_is_directory=True)
        except OSError as error:
            if getattr(error, "winerror", None) != 1314:
                raise
            # 无创建符号链接权限的 Windows 仍要拒绝解析到其他位置的目录联接。
            link.mkdir()
            with patch.object(Path, "resolve", return_value=self.project):
                with self.assertRaisesRegex(ValueError, "链接或目录联接"):
                    preview_files.ordinary_folder(link)
            return
        with self.assertRaisesRegex(ValueError, "链接或目录联接"):
            preview_files.project_for(link, "native", apk=False)


class ReaderFlowTests(unittest.TestCase):
    package = PACKAGES["native"]

    def test_actions_use_unique_app_nodes(self) -> None:
        title = '<node package="{}" text="河岸小站" bounds="[0,0][10,10]" enabled="true"/>'.format(self.package)
        link = ('<node package="{}" content-desc="河岸小站" clickable="true" '
                'enabled="true" bounds="[61,207][174,242]"/>').format(self.package)
        system = link.replace(self.package, 'other')
        screen = parse_screen('<hierarchy>' + title + system + link + '</hierarchy>done', self.package)
        self.assertEqual(len(screen.nodes), 2)
        self.assertEqual(screen.locate("河岸小站").center(), (117, 224))
        for invalid in (link + link, link.replace('enabled="true"', 'enabled="false"')):
            ambiguous = parse_screen('<hierarchy>' + invalid + '</hierarchy>', self.package)
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                ambiguous.locate("河岸小站")
        collapsed = link.replace('[61,207]', '[174,207]')
        target = parse_screen('<hierarchy>' + collapsed + '</hierarchy>', self.package).locate("河岸小站")
        with self.assertRaises(ValueError):
            target.center()
        for invalid in (system, ''):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                parse_screen('<hierarchy>' + invalid + '</hierarchy>', self.package)

    def test_never_restart_mismatched_packages_or_control_other_apps(self) -> None:
        for serial in ("phone", "127.0.0.1:5555", "emulator-"):
            with self.assertRaises(ValueError):
                Preview(serial, "native")
        demo = Preview("emulator-5554", "native")
        with tempfile.TemporaryDirectory() as tmp:
            apk = Path(tmp) / "test.apk"
            apk.write_bytes(b"preview")
            replies = ["1", "package:/data/app/preview/base.apk", "0" * 64 + "  /data/app/preview/base.apk"]
            with patch.object(demo, "shell", side_effect=replies) as shell:
                with self.assertRaisesRegex(ValueError, "已安装版本"):
                    demo.launch(apk)
                self.assertEqual(shell.call_count, 3)
        with patch.object(demo, "shell", return_value="mCurrentFocus=Window{123 u0 other/.MainActivity}"):
            with self.assertRaisesRegex(ValueError, "不在前台"):
                demo.foreground()


if __name__ == "__main__":
    unittest.main()
