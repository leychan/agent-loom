"""校验发版版本，并用已构建归档的 SHA-256 生成 PKGBUILD。"""

import argparse
import hashlib
import json
from pathlib import Path
import re
from shlex import quote
import tomllib


PACKAGING = Path(__file__).resolve().parent
ROOT = PACKAGING.parent
VERSION_PATTERN = r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}"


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
    args = parser.parse_args()
    if not re.fullmatch(VERSION_PATTERN, args.version):
        parser.error("expected version X.Y.Z")
    if args.command == "verify-version":
        verify_version(args.version)
    else:
        render_pkgbuild(args, parser)


if __name__ == "__main__":
    main()
