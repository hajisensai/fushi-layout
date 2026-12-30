"""CLI 只在当前工作树生成的试读工程中选取输入。文件位置由构建布局确定。"""
import re
from pathlib import Path

from verify import require

ROOT = Path(__file__).resolve().parents[3]
# 名称由两个 PowerShell 构建入口创建，生成的项目与 Rust 共享缓存目录相互独立。
PACKAGES = {
    "native": ("fl-native-", Path("build/app/outputs/flutter-apk/app-release.apk")),
    "process": ("fl-android-", Path("build/app/outputs/flutter-apk/app-debug.apk")),
}


def ordinary_folder(folder: Path) -> Path:
    require(not folder.is_symlink() and folder.is_dir() and folder.resolve(strict=True) == folder,
            "工程目录不能经由链接或目录联接")
    return folder


def project_for(request: Path, variant: str, *, apk: bool) -> Path:
    """遍历可信构建根，并按位置匹配。请求只用于比较，不能自行决定读写对象。"""
    prefix, relative = PACKAGES[variant]
    require(".." not in request.parts, "不能通过父目录选择工程")
    desired = request.absolute()
    for candidate in ordinary_folder(ROOT / "target").iterdir():
        if not re.fullmatch(prefix + r"[a-f0-9]{32}", candidate.name):
            continue
        expected = candidate / relative if apk else candidate
        if desired == expected:
            return ordinary_folder(candidate)
    raise ValueError("只接受当前仓库内指定类型的试读工程及其原始 APK")


def apk_for(project: Path, variant: str) -> Path:
    location = PACKAGES[variant][1]
    folder = ordinary_folder(project)
    for component in location.parent.parts:
        folder = ordinary_folder(folder / component)
    file = folder / location.name
    require(not file.is_symlink() and file.is_file() and file.stat().st_nlink == 1 and
            file.resolve(strict=True) == file, "需要普通且未被链接的 APK")
    return file


def report_for(project: Path, request: Path) -> Path:
    destination = ordinary_folder(project) / "size-report.json"
    require(".." not in request.parts and request.absolute() == destination, "报告必须新建在该试读工程内")
    return destination
