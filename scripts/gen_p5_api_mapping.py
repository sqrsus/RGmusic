#!/usr/bin/env python3
"""Regenerate docs/P5-API-MAPPING.md from the core API and GPUI sources.

Status rules:
- `UI 已接入`: `crates/rgmusic-app/src` calls (or wraps) a symbol with the same
  name as the public core API function.
- `等价入口已接入`: the GPUI app reaches the same capability through a newer or
  direct equivalent entry point (documented per API in EQUIVALENT below).
- `历史遗留（GPUI 不适用）`: Tauri/WebView-era bridge, duplicate wrapper, or
  placeholder kept in core only for historical compatibility; GPUI does not use it.
- `真实缺口`: capability not exposed in the current GPUI UI and not covered by an
  equivalent entry point.

Every core-only API must be listed in EQUIVALENT, LEGACY, or GAPS; the script
fails otherwise so newly added core-only APIs cannot silently accumulate.

Run from the repository root: `python3 scripts/gen_p5_api_mapping.py`.
"""

from __future__ import annotations

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
API_DIR = ROOT / "crates" / "rgmusic-core" / "src" / "api"
APP_DIR = ROOT / "crates" / "rgmusic-app" / "src"
OUT = ROOT / "docs" / "P5-API-MAPPING.md"

# Internal helpers that are not part of the P5 command surface.
SKIP = {"blocking", "resolve_play", "record_online_play"}

STATUS_UI = "UI 已接入"
STATUS_EQUIVALENT = "等价入口已接入"
STATUS_LEGACY = "历史遗留（GPUI 不适用）"
STATUS_GAP = "真实缺口"

# Core-only APIs whose capability is wired in the GPUI app through a newer or
# direct entry point instead of calling the wrapper function by name.
EQUIVALENT: dict[tuple[str, str], str] = {
    ("desktop_lyrics.rs", "dlyrics_taskbar_line"):
        "UI 直接调用 host.taskbar_lyrics_push_line",
    ("desktop_lyrics.rs", "dlyrics_taskbar_set_lines"):
        "UI 直接调用 host.taskbar_lyrics_set_lines",
    ("desktop_lyrics.rs", "dlyrics_taskbar_color"):
        "UI 直接调用 host.taskbar_lyrics_set_color",
    ("library.rs", "get_scan_state"):
        "CoreService::scan_state 直接读取 core.scan_last 快照",
    ("playback.rs", "engine_preload_next"):
        "CoreService::set_preload_track 直接调用 engine.set_preload（带 revision/seq）",
    ("playback.rs", "play_track"):
        "CoreService::play_track_async 用 engine.play_requested 异步起播（带请求令牌）",
    ("playback.rs", "play_pause"):
        "toggle_play 组合 CoreService::pause/resume 与异步起播",
    ("playback.rs", "get_play_state"):
        "CoreService::snapshot 直接读取 engine.snapshot",
    ("window.rs", "enter_mini_mode"):
        "MainWindow::toggle_mini 直接调整 GPUI 窗口尺寸",
    ("window.rs", "exit_mini_mode"):
        "MainWindow::toggle_mini 直接恢复 GPUI 窗口尺寸",
}

# Tauri/WebView-era bridge or duplicate wrapper APIs. The GPUI shell either has
# a native equivalent (desktop lyrics window, EventBus) or no longer needs the
# WebView-specific mechanism (asset protocol, sidecar/embed lyric export).
LEGACY: dict[tuple[str, str], str] = {
    ("desktop_lyrics.rs", "desktop_lyrics_open"):
        "旧 WebView 桌面歌词窗口桥接；GPUI 使用独立桌面歌词窗口",
    ("desktop_lyrics.rs", "desktop_lyrics_close"):
        "旧 WebView 桌面歌词窗口桥接；GPUI 由 DesktopLyricsView 直接关闭",
    ("desktop_lyrics.rs", "dlyrics_set_state"):
        "旧 WebView 歌词状态 IPC；GPUI 使用共享快照",
    ("desktop_lyrics.rs", "dlyrics_get_state"):
        "旧 WebView 歌词状态 IPC；GPUI 使用共享快照",
    ("desktop_lyrics.rs", "dlyrics_media_control"):
        "旧 WebView 桌面歌词媒体控制桥接；GPUI 由主窗口直接处理",
    ("desktop_lyrics.rs", "desktop_lyrics_unlock"):
        "旧 WebView 桌面歌词解锁桥接；GPUI 直接切换锁定状态",
    ("desktop_lyrics.rs", "desktop_lyrics_set_always_top"):
        "旧 WebView 桌面歌词置顶设置；GPUI 窗口始终置顶",
    ("desktop_lyrics.rs", "desktop_lyrics_is_open"):
        "旧 WebView 桌面歌词状态查询；GPUI 以窗口句柄判断",
    ("lyrics.rs", "export_local_lyric"):
        "旧 sidecar/内嵌歌词写回接口；UI 改为导出 LRC（export_lyric_to_file）",
    ("skin.rs", "asset_scope_allow"):
        "旧 WebView asset:// 协议放行；GPUI 直接读取本地皮肤路径",
    ("window.rs", "main_paint_ready"):
        "旧 WebView 首帧钩子；GPUI 无对应启动时序",
    ("window.rs", "drain_wake_events"):
        "旧 WebView 唤醒事件通道；GPUI 使用 EventBus 与 CoreSignal",
}

# Capabilities that remain genuinely absent from the current GPUI UI/platform.
GAPS: dict[tuple[str, str], str] = {
    ("desktop_lyrics.rs", "dlyrics_menubar_line"):
        "Linux 菜单栏歌词为空实现，GPUI 尚未接入",
    ("desktop_lyrics.rs", "menubar_extension_install"):
        "Linux 菜单栏歌词扩展安装未实现",
    ("window.rs", "set_fullscreen"):
        "GPUI 主窗口尚无全屏切换入口",
}


def strip_rust_noise(text: str) -> str:
    """Remove Rust comments and string/char literals while keeping newlines."""
    out: list[str] = []
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""
        if ch == "/" and nxt == "/":
            i += 2
            while i < n and text[i] != "\n":
                i += 1
            continue
        if ch == "/" and nxt == "*":
            depth = 1
            i += 2
            while i < n and depth:
                if text.startswith("/*", i):
                    depth += 1
                    i += 2
                elif text.startswith("*/", i):
                    depth -= 1
                    i += 2
                else:
                    if text[i] == "\n":
                        out.append("\n")
                    i += 1
            continue
        # Raw strings: r"...", r#"..."#, br#"..."#, etc.
        if ch in ("r", "b", "c"):
            j = i
            if ch in ("b", "c") and nxt == "r":
                j += 1
            if j < n and text[j] == "r":
                k = j + 1
                while k < n and text[k] == "#":
                    k += 1
                if k < n and text[k] == "\"":
                    hashes = k - (j + 1)
                    closing = "\"" + "#" * hashes
                    i = k + 1
                    while i < n and not text.startswith(closing, i):
                        if text[i] == "\n":
                            out.append("\n")
                        i += 1
                    i += len(closing)
                    out.append(" ")
                    continue
        if ch == "\"":
            i += 1
            while i < n:
                if text[i] == "\\":
                    i += 2
                    continue
                if text[i] == "\"":
                    i += 1
                    break
                if text[i] == "\n":
                    out.append("\n")
                i += 1
            out.append(" ")
            continue
        if ch == "'":
            # Char literal (e.g. 'a', '\\n', '\''); otherwise a lifetime.
            if i + 2 < n and text[i + 1] == "\\":
                endq = text.find("'", i + 3)
                if endq != -1 and endq - i <= 10:
                    i = endq + 1
                    out.append(" ")
                    continue
            elif i + 2 < n and text[i + 2] == "'":
                i += 3
                out.append(" ")
                continue
        out.append(ch)
        i += 1
    return "".join(out)


def collect_api() -> list[tuple[str, str]]:
    rows: list[tuple[str, str]] = []
    seen: set[str] = set()
    for path in sorted(API_DIR.rglob("*.rs")):
        rel = path.relative_to(API_DIR).as_posix()
        if rel == "mod.rs":
            continue
        text = path.read_text(encoding="utf-8")
        for match in re.finditer(
            r"^\s*pub\s+(?:async\s+)?fn\s+([A-Za-z0-9_]+)\b", text, flags=re.M
        ):
            name = match.group(1)
            if name in SKIP or name in seen:
                continue
            seen.add(name)
            rows.append((rel, name))
    return rows


def classify(rel: str, name: str, is_used: bool) -> tuple[str, str]:
    if is_used:
        return STATUS_UI, "app 中存在同名调用或 CoreService 包装"
    key = (rel, name)
    if key in EQUIVALENT:
        return STATUS_EQUIVALENT, EQUIVALENT[key]
    if key in LEGACY:
        return STATUS_LEGACY, LEGACY[key]
    if key in GAPS:
        return STATUS_GAP, GAPS[key]
    raise SystemExit(
        f"unclassified core-only API {rel}::{name}; add it to EQUIVALENT, LEGACY, or GAPS"
    )


def main() -> None:
    app_text = "\n".join(
        strip_rust_noise(path.read_text(encoding="utf-8"))
        for path in sorted(APP_DIR.rglob("*.rs"))
    )
    rows = collect_api()
    counts = {
        STATUS_UI: 0,
        STATUS_EQUIVALENT: 0,
        STATUS_LEGACY: 0,
        STATUS_GAP: 0,
    }
    lines = [
        "# P5 core API 映射清单",
        "",
        "由 `scripts/gen_p5_api_mapping.py` 扫描 `crates/rgmusic-core/src/api` 自动生成，"
        "不要手工编辑。",
        "",
        "- `UI 已接入`：`crates/rgmusic-app/src` 中存在同名函数的调用或 CoreService 包装入口"
        "（包括直接调用平台 host 的同功能入口）。",
        "- `等价入口已接入`：能力已在 GPUI 中通过更新的异步封装、直接 host 调用或等价入口接入，"
        "但未调用该同名包装函数；第四列写明对应入口。",
        "- `历史遗留（GPUI 不适用）`：Tauri/WebView 时期的桥接、重复包装或旧协议专用接口，"
        "GPUI 不再使用；保留在 core 中仅作历史兼容或内部复用，不是待办缺口。",
        "- `真实缺口`：当前 GPUI 界面/平台确实尚未接入的能力，已与历史遗留接口区分。",
        "",
        "| 模块 | 方法 | 状态 | 说明 |",
        "| --- | --- | --- | --- |",
    ]
    for rel, name in rows:
        pattern = re.compile(r"(?<![A-Za-z0-9_])" + re.escape(name) + r"\s*\(")
        is_used = bool(pattern.search(app_text))
        status, note = classify(rel, name, is_used)
        counts[status] += 1
        lines.append(f"| {rel} | `{name}` | {status} | {note} |")
    total = len(rows)
    gap_count = counts[STATUS_GAP]
    gap_list = "、".join(
        "{}::{}".format(rel.removesuffix(".rs"), name) for (rel, name) in GAPS
    )
    lines.extend([
        "",
        f"合计 {total} 个公开 API：UI 已接入 {counts[STATUS_UI]} 个，"
        f"等价入口已接入 {counts[STATUS_EQUIVALENT]} 个，"
        f"历史遗留（GPUI 不适用） {counts[STATUS_LEGACY]} 个，"
        f"真实缺口 {gap_count} 个。",
        "",
        f"真实缺口清单：{gap_list}（共 {gap_count} 项：Linux 菜单栏歌词未实现、"
        "GPUI 主窗口暂无全屏切换入口）。",
        "",
    ])
    OUT.write_text("\n".join(lines), encoding="utf-8")
    print(
        f"wrote {OUT}: {total} APIs, "
        f"{counts[STATUS_UI]} UI-wired, {counts[STATUS_EQUIVALENT]} equivalent, "
        f"{counts[STATUS_LEGACY]} legacy-only, {gap_count} real gaps"
    )


if __name__ == "__main__":
    main()
