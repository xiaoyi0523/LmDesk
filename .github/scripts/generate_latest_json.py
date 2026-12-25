#!/usr/bin/env python3
"""生成 Tauri updater 的 latest.json（GitHub Releases 自动更新清单）。

从各平台打包产物目录扫描 updater 产物与同名 .sig 签名文件，组装
{version, notes, pub_date, platforms: {<platform>: {signature, url}}}。
四平台（macOS arm64/x64、Windows x64、Linux x64）缺一即报错退出，
不发布残缺清单假装更新可用——缺签名多半是 CI 未配
TAURI_SIGNING_PRIVATE_KEY / TAURI_SIGNING_PRIVATE_KEY_PASSWORD。

用法：
  generate_latest_json.py --dist dist --version 0.2.0 --tag v0.2.0 \
      --notes-file /tmp/release-notes.md --out dist/latest.json
"""
import argparse
import datetime
import json
import sys
import urllib.parse
from pathlib import Path

REPO = "xiaoyi0523/LmDesk"

# platform key -> (产物文件名判据, 说明)
# Tauri 2 updater 产物：macOS *.app.tar.gz、Windows NSIS *-setup.exe、
# Linux *.AppImage；每个产物旁有同名 .sig 签名文件。
# platform key -> (产物后缀, 路径/文件名中应出现的标识)
# 路径标识来自 CI artifact 名（LmDesk-<target>），文件名标识兜底：
# macOS updater 包名未必带架构，靠目录区分 arm64/x64 更可靠。
PLATFORMS = {
    # macOS updater 产物在 CI 里已按架构改名
    # （LmDesk_<版本>_aarch64.app.tar.gz / LmDesk_<版本>_x64.app.tar.gz），
    # 标记用完整后缀，避免 x64 误配到 aarch64 之类子串问题
    "darwin-aarch64": (".app.tar.gz", ("aarch64-apple-darwin", "_aarch64.app.tar.gz")),
    "darwin-x86_64": (".app.tar.gz", ("x86_64-apple-darwin", "_x64.app.tar.gz")),
    "windows-x86_64": ("-setup.exe", ("x86_64-pc-windows", "setup")),
    "linux-x86_64": (".AppImage", ("x86_64-unknown-linux", "AppImage")),
}


def find_platforms(dist: Path, tag: str) -> dict:
    # 排除 linuxdeploy 工具本身（打包时落在 bundle 目录，曾混入 Release）
    files = [p for p in dist.rglob("*")
             if p.is_file() and not p.name.startswith("linuxdeploy")]
    platforms = {}
    missing = []
    for key, (suffix, markers) in PLATFORMS.items():
        candidates = [p for p in files
                      if p.name.endswith(suffix)
                      and any(m in str(p) for m in markers)]
        signed = [p for p in candidates if Path(str(p) + ".sig").is_file()]
        if not signed:
            missing.append(key)
            continue
        if len(signed) > 1:
            raise SystemExit(f"::error::{key} has multiple signed updater artifacts: "
                             + ", ".join(p.name for p in signed))
        artifact = signed[0]
        signature = Path(str(artifact) + ".sig").read_text(encoding="utf-8").strip()
        if not signature:
            raise SystemExit(f"::error::{artifact.name}.sig is empty, signature missing")
        url = (f"https://github.com/{REPO}/releases/download/{tag}/"
               + urllib.parse.quote(artifact.name))
        platforms[key] = {"signature": signature, "url": url}
    # 同名守卫：两个平台指向同一个 Release 文件名必然有一个被覆盖
    # （曾发生 darwin 两架构同为 LmDesk.app.tar.gz），直接失败不发残缺清单
    urls = [v["url"] for v in platforms.values()]
    if len(urls) != len(set(urls)):
        dup = sorted({u for u in urls if urls.count(u) > 1})
        raise SystemExit("::error::updater artifacts share a filename across platforms: "
                         + ", ".join(dup))
    if missing:
        raise SystemExit(
            "::error::missing updater artifacts/signatures: " + ", ".join(missing)
            + ". Check TAURI_SIGNING_PRIVATE_KEY / "
              "TAURI_SIGNING_PRIVATE_KEY_PASSWORD secrets and "
              "createUpdaterArtifacts; refusing partial latest.json.")
    return platforms


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--dist", required=True)
    ap.add_argument("--version", required=True, help="不带 v 前缀，如 0.2.0")
    ap.add_argument("--tag", required=True, help="Release tag，如 v0.2.0")
    ap.add_argument("--notes-file", default="")
    ap.add_argument("--out", required=True)
    args = ap.parse_args()

    dist = Path(args.dist)
    if not dist.is_dir():
        raise SystemExit(f"::error::dist directory not found: {dist}")
    notes = ""
    if args.notes_file and Path(args.notes_file).is_file():
        notes = Path(args.notes_file).read_text(encoding="utf-8").strip()
    if not notes:
        notes = f"LmDesk {args.tag}"
    manifest = {
        "version": args.version.lstrip("v"),
        "notes": notes,
        "pub_date": datetime.datetime.now(datetime.timezone.utc)
        .strftime("%Y-%m-%dT%H:%M:%SZ"),
        "platforms": find_platforms(dist, args.tag),
    }
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"latest.json written: {out} (platforms: {', '.join(manifest['platforms'])})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
