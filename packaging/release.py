"""校验发版版本、生成 PKGBUILD，并渲染 macOS 安装说明。"""

import argparse
import hashlib
import json
from pathlib import Path
import re
from shlex import quote
import sys
import tomllib


PACKAGING = Path(__file__).resolve().parent
ROOT = PACKAGING.parent
VERSION_PATTERN = r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}"
MACOS_NOTICE_MARKER = "<!-- agent-loom:macos-notice -->"

MACOS_NOTICE_HEADER = f"""{MACOS_NOTICE_MARKER}
## macOS installation / macOS 安装

- **EN** · Pick the `aarch64` DMG for Apple Silicon (M-series) or the `x86_64` DMG for Intel.
- **中文** · Apple Silicon（M 系列）请选择 `aarch64` DMG，Intel 芯片请选择 `x86_64` DMG。
"""

MACOS_AD_HOC_NOTICE = """
**EN** · Free builds use an ad-hoc signature and ship without Apple notarization. Browsers add a quarantine attribute (`com.apple.quarantine`) to downloads, so macOS may say the app is damaged or cannot be opened.

**中文** · 免费版使用 Ad-hoc 签名，未经过 Apple 公证。浏览器会给下载的文件加上隔离属性（`com.apple.quarantine`），因此 macOS 可能提示应用已损坏或无法打开。

**EN** · Download from the official GitHub Releases, drag Agent Loom into `/Applications`, and check the signature in Terminal.
**中文** · 请从官方 GitHub Releases 下载，将 Agent Loom 拖入 `/Applications`，并在终端验签。

```bash
codesign --verify --deep --strict --verbose=2 "/Applications/Agent Loom.app"
```

**EN** · If the signature check passes and macOS blocks the app, clear its quarantine attribute and open it again.
**中文** · 验签通过后，如果 macOS 仍阻止打开，请清除该应用的隔离属性再打开。

```bash
xattr -cr "/Applications/Agent Loom.app"
```
"""

MACOS_NOTARIZED_NOTICE = """
**EN** · These DMGs are signed with Apple Developer ID and notarized by Apple. Drag Agent Loom into `/Applications` and open it normally. No quarantine override is needed.

**中文** · 安装包已使用 Apple Developer ID 签名并通过 Apple 公证。将 Agent Loom 拖入 `/Applications` 即可直接打开，无需手动放行。
"""


def verify_version(version):
    tauri_dir = ROOT / "src-tauri"
    lock = tomllib.loads((tauri_dir / "Cargo.lock").read_text(encoding="utf-8"))
    versions = {
        "package.json": json.loads((ROOT / "package.json").read_text(encoding="utf-8"))["version"],
        "src-tauri/Cargo.toml": tomllib.loads((tauri_dir / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"],
        "src-tauri/Cargo.lock": next(package["version"] for package in lock["package"] if package["name"] == "agent-loom"),
        "src-tauri/tauri.conf.json": json.loads((tauri_dir / "tauri.conf.json").read_text(encoding="utf-8"))["version"],
    }
    mismatches = [f"{path} = {actual}" for path, actual in versions.items() if actual != version]
    if mismatches:
        raise SystemExit(f"Release v{version} requires matching versions: " + ", ".join(mismatches))
    print(f"Release v{version} matches all four manifests.")


def render_pkgbuild(args, parser):
    if not re.fullmatch(r"[a-zA-Z0-9_.-]+/[a-zA-Z0-9_.-]+", args.repository):
        parser.error("--repository must be a GitHub owner/repository")
    if args.kind == "aur" and (not args.maintainer or any(ord(char) < 32 for char in args.maintainer)):
        parser.error("--maintainer must be a single line for the AUR package")
    with args.archive.open("rb") as archive:
        checksum = hashlib.file_digest(archive, "sha256").hexdigest()
    values = {
        "VERSION": args.version,
        "REPO_URL": quote(f"https://github.com/{args.repository}"),
        "SHA256": checksum,
        "MAINTAINER": args.maintainer or "",
    }
    template = (PACKAGING / args.kind / "PKGBUILD.template").read_text(encoding="utf-8")
    # 一次替换占位符，维护者名称留在注释中，仓库地址用 shell 单词引用。
    print(re.sub(r"@([A-Z0-9_]+)@", lambda match: values[match[1]], template), end="")


def render_release_notes(args):
    # 按字节读写，补跑时保留原正文的换行和尾部空白。
    existing = args.existing_body_file.read_bytes() if args.existing_body_file else b""
    if MACOS_NOTICE_MARKER.encode("utf-8") in existing:
        notes = existing
    else:
        notice = MACOS_NOTARIZED_NOTICE if args.notarized else MACOS_AD_HOC_NOTICE
        notes = (MACOS_NOTICE_HEADER + notice).encode("utf-8")
        if existing:
            notes += b"\n" + existing
    if args.output:
        args.output.write_bytes(notes)
    else:
        sys.stdout.buffer.write(notes)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    verify = commands.add_parser("verify-version")
    verify.add_argument("version")
    render = commands.add_parser("render-pkgbuild")
    render.add_argument("kind", choices=("arch", "aur"))
    render.add_argument("version")
    render.add_argument("archive", type=Path)
    render.add_argument("--repository", required=True)
    render.add_argument("--maintainer")
    notes = commands.add_parser("render-release-notes")
    notes.add_argument("--notarized", action="store_true")
    notes.add_argument("--existing-body-file", type=Path)
    notes.add_argument("--output", type=Path)
    args = parser.parse_args()
    if args.command == "render-release-notes":
        render_release_notes(args)
        return
    if not re.fullmatch(VERSION_PATTERN, args.version):
        parser.error("expected version X.Y.Z")
    if args.command == "verify-version":
        verify_version(args.version)
    else:
        render_pkgbuild(args, parser)


if __name__ == "__main__":
    main()
