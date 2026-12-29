"""对已安装到独立 Android 模拟器的预览 APK 验收。只操作与本机文件逐字节一致的试读应用。"""
import argparse
import hashlib
import json
import re
import subprocess
import time
import xml.etree.ElementTree as ET
from dataclasses import dataclass
from pathlib import Path
from typing import Callable

from preview_files import apk_for, project_for
from verify import require

PACKAGES = {
    "native": "dev.fushilayout.fl_native_reader",
    "process": "dev.fushilayout.fl_view_example",
}
STATION = "候车室的玻璃"
TRACKS = "隔着两条铁轨"
SPREAD = "1–2 /"


@dataclass(frozen=True)
class Node:
    label: str
    rect: tuple[int, int, int, int]
    enabled: bool
    clickable: bool

    def center(self) -> tuple[int, int]:
        x, y, right, bottom = self.rect
        require(self.enabled and right > x >= 0 and bottom > y >= 0, "节点不可用或不在屏幕内")
        return (x + right) // 2, (y + bottom) // 2


@dataclass(frozen=True)
class Screen:
    nodes: list[Node]

    def has(self, text: str) -> bool:
        return any(text in node.label for node in self.nodes)

    def locate(self, text: str, *, body: bool = False) -> Node:
        # 正文按语义节点定位，标题链接和工具栏标题文字相同，必须按可点击状态区分。
        choices = [node for node in self.nodes if node.enabled and
                   (text in node.label if body else node.clickable and node.label == text)]
        require(len(choices) == 1, "未找到唯一的可用目标")
        return choices[0]

    def available(self, text: str) -> bool:
        return any(node.label == text and node.enabled and node.clickable for node in self.nodes)

    def page(self, number: int) -> bool:
        return any(re.fullmatch(rf"{number} / [1-9]\d*", node.label) for node in self.nodes)


def parse_screen(xml: str, package: str) -> Screen:
    """忽略状态栏等系统节点，不记录系统界面、其他应用或完整的页面文字。"""
    start, end = xml.find("<hierarchy"), xml.find("</hierarchy>")
    require(0 <= start < end, "无完整的无障碍树")
    root = ET.fromstring(xml[start:end + len("</hierarchy>")])
    nodes = []
    for element in root.iter("node"):
        if element.get("package") != package:
            continue
        label = (element.get("content-desc") or element.get("text") or "").strip()
        if not label:
            continue
        bounds = re.fullmatch(r"\[(\d+),(\d+)]\[(\d+),(\d+)]", element.get("bounds", ""))
        require(bounds is not None, "节点位置无效")
        x, y, right, bottom = map(int, bounds.groups())
        nodes.append(Node(label, (x, y, right, bottom),
                          element.get("enabled") == "true", element.get("clickable") == "true"))
    require(bool(nodes), "试读应用缺少朗读节点")
    return Screen(nodes)


class Preview:
    def __init__(self, serial: str, variant: str):
        require(re.fullmatch(r"emulator-\d+", serial, re.ASCII) is not None, "只接受显式指定的模拟器")
        self.variant = variant
        self.package = PACKAGES[variant]
        self.adb = ["adb", "-s", serial]
        self.steps: list[str] = []

    def shell(self, *args: str) -> str:
        return subprocess.check_output([*self.adb, "shell", *args], timeout=45).decode().strip()

    def foreground(self) -> None:
        focus = [line for line in self.shell("dumpsys", "window").splitlines() if "mCurrentFocus=" in line]
        require(len(focus) == 1 and f" {self.package}/" in focus[0], "试读应用不在前台，停止操作")

    def launch(self, apk: Path) -> str:
        require(self.shell("getprop", "ro.kernel.qemu") == "1", "只在测试模拟器上运行")
        path = self.shell("pm", "path", self.package).removeprefix("package:")
        require(re.fullmatch(r"/data/app/[\w~+=./-]+/base\.apk", path) is not None, "设备上的 APK 路径不符")
        digest = hashlib.sha256(apk.read_bytes()).hexdigest()
        require(self.shell("sha256sum", path).split()[0] == digest, "已安装版本与指定 APK 不符")
        activity = self.shell("cmd", "package", "resolve-activity", "--brief", self.package).splitlines()[-1]
        require(activity in (self.package + "/.MainActivity", self.package + "/" + self.package + ".MainActivity"),
                "应用入口不符")
        # 只重启本次预览，避免把上一轮的页号和书签带入本轮。
        result = self.shell("am", "start", "-W", "-S", "-n", activity)
        require("Status: ok" in result, "启动预览失败")
        return digest

    def wait(self, stage: str, ready: Callable[[Screen], bool]) -> Screen:
        deadline = time.monotonic() + 45
        while time.monotonic() < deadline:
            self.foreground()
            xml = subprocess.check_output([*self.adb, "exec-out", "uiautomator", "dump", "/dev/tty"], timeout=30)
            if b"</hierarchy>" in xml:
                screen = parse_screen(xml.decode(), self.package)
                if any(screen.has(term) for term in ("排版失败", "目标不可用", "打开失败", "链接已失效")):
                    raise RuntimeError("应用报告错误 " + stage)
                if ready(screen):
                    self.steps.append(stage)
                    return screen
            time.sleep(0.25)
        raise RuntimeError("未到达目标状态 " + stage)

    def tap(self, screen: Screen, text: str, *, body: bool = False) -> None:
        x, y = screen.locate(text, body=body).center()
        self.foreground()
        self.shell("input", "tap", str(x), str(y))

    def step(self, screen: Screen, text: str, stage: str, ready: Callable[[Screen], bool]) -> Screen:
        self.tap(screen, text)
        return self.wait(stage, ready)

    def theme(self, screen: Screen, target: str, ready: Callable[[Screen], bool]) -> Screen:
        menu = self.step(screen, "阅读主题", "打开主题-" + target, lambda s: s.available(target))
        return self.step(menu, target, target, lambda s: not s.available(target) and ready(s))

    def paged(self) -> Screen:
        page = self.wait("起始页", lambda s: s.page(1) and s.has(STATION) and s.available("下一屏"))
        note = self.step(page, "河岸小站", "注记", lambda s: s.has("旧线笔记") and s.available("返回原文"))
        page = self.step(note, "返回原文", "回原文", lambda s: s.page(1) and s.has("木门后"))
        initial = page.locate("木门后", body=True)
        self.tap(page, "木门后", body=True)
        picked = self.wait("选句", lambda s: sum("值班员捧着" in n.label for n in s.nodes) == 2)
        require(picked.locate("木门后", body=True).rect == initial.rect, "选句后正文位置改变")
        page = self.step(picked, "下一屏", "第二页", lambda s: s.page(2) and s.has(TRACKS))
        page = self.step(page, "存书签", "分页书签", lambda s: s.has("已保存本次会话书签"))
        page = self.step(page, "下一屏", "第三页", lambda s: s.page(3))
        page = self.step(page, "回书签", "分页恢复", lambda s: s.page(2) and s.has(TRACKS))
        page = self.theme(page, "深色", lambda s: s.page(2) and s.has(TRACKS))
        page = self.step(page, "切到竖排", "竖排", lambda s: s.available("切到横排") and s.has(TRACKS))
        page = self.step(page, "对开", "对开", lambda s: s.available("单页") and s.has(SPREAD))
        page = self.theme(page, "纸色", lambda s: s.available("单页") and s.available("切到横排"))
        return self.step(page, "切到横排", "横排", lambda s: s.available("切到竖排") and s.has(SPREAD))

    def continuous(self, page: Screen) -> Screen:
        view = self.step(page, "连续阅读", "进入连续流", lambda s: not s.has("单页") and s.has(STATION))
        view = self.step(view, "下一屏", "连续滚动", lambda s: s.available("上一屏") and s.has("小时候"))
        mark = view.locate("小时候", body=True)
        view = self.step(view, "存书签", "连续书签", lambda s: s.has("已保存本次会话书签"))
        view = self.step(view, "上一屏", "返回开头", lambda s: s.has(STATION) and not s.available("上一屏"))
        view = self.step(view, "回书签", "连续恢复", lambda s: s.available("上一屏") and s.has("小时候"))
        require(view.locate("小时候", body=True).rect == mark.rect, "连续流恢复位置不同")
        view = self.step(view, "切到竖排", "连续竖排", lambda s: s.available("切到横排") and s.has("小时候"))
        self.theme(view, "明亮", lambda s: s.available("切到横排") and s.has("小时候"))
        self.foreground()
        self.shell("input", "keyevent", "KEYCODE_BACK")
        return self.wait("恢复分页", lambda s: s.available("单页") and s.has(SPREAD))

    def exercise(self, apk: Path) -> dict:
        project = project_for(apk, self.variant, apk=True)
        digest = self.launch(apk_for(project, self.variant))
        page = self.continuous(self.paged())
        menu = self.step(page, "目录", "打开目录", lambda s: s.available("沿河的钟声"))
        page = self.step(menu, "沿河的钟声", "前往另一章", lambda s: s.has("太阳从河面升起来"))
        self.step(page, "回书签", "跨章恢复", lambda s: s.has(SPREAD) and s.has(TRACKS))
        return {"package": self.package, "apk": digest, "steps": self.steps, "emulator": True}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", required=True)
    parser.add_argument("--variant", choices=PACKAGES, required=True)
    parser.add_argument("--apk", type=Path, required=True)
    args = parser.parse_args()
    print(json.dumps(Preview(args.serial, args.variant).exercise(args.apk), ensure_ascii=False))
