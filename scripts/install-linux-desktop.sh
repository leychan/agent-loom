#!/usr/bin/env bash
# 用户级桌面安装。可传入指定的 Linux release 二进制。
set -euo pipefail

if [[ "$(uname -s)" != Linux || $# -gt 1 ]]; then
    printf '%s\n' "用法（Linux）：bash scripts/install-linux-desktop.sh [release 可执行文件]" >&2
    exit 2
fi

project_dir=$(cd -- "$(dirname -- "$0")/.." && pwd -P)
source_binary=${1:-"$project_dir/src-tauri/target/release/agent-loom"}
source_icon="$project_dir/src-tauri/icons/128x128.png"
if [[ ! -f "$source_binary" || ! -x "$source_binary" ]]; then
    printf '找不到可执行的 release 文件：%s\n' "$source_binary" >&2
    exit 1
fi

# XDG 目录只能是绝对路径。安装到应用数据目录，无需 sudo。
data_dir=${XDG_DATA_HOME:-"$HOME/.local/share"}
if [[ "$data_dir" != /* ]]; then
    data_dir="$HOME/.local/share"
fi
app_id=dev.leychan.agentloom
binary="$data_dir/agent-loom/agent-loom"
launcher="$data_dir/applications/$app_id.desktop"
icon="$data_dir/icons/hicolor/128x128/apps/$app_id.png"
if [[ "$binary" == *$'\n'* || "$binary" == *$'\r'* ]]; then
    printf '%s\n' "桌面启动路径不能含换行，请使用常规 XDG 数据目录。" >&2
    exit 1
fi

# Exec 先经过桌面文件的字符串转义，再经过参数解析。
desktop_exec() {
    local value=$1 char i
    printf '"'
    for ((i = 0; i < ${#value}; i++)); do
        char=${value:i:1}
        case "$char" in
            '\') printf '%s' '\\\\' ;;
            '"'|'$'|'`') printf '%s%s' '\\' "$char" ;;
            '%') printf '%s' '%%' ;;
            *) printf '%s' "$char" ;;
        esac
    done
    printf '"'
}

install -d -- "$data_dir"
staging=$(mktemp -d -- "$data_dir/.agent-loom-install.XXXXXX")
trap 'rm -rf -- "$staging"' EXIT
install -m 0755 -- "$source_binary" "$staging/agent-loom"
install -m 0644 -- "$source_icon" "$staging/icon.png"
{
    printf '%s\n' '[Desktop Entry]' 'Type=Application' 'Name=Agent Loom'
    printf '%s\n' 'Comment=Manage rules, skills and MCP across AI coding agents'
    printf '%s\n' 'Comment[zh_CN]=统一管理多个 Agent 的规则、技能与 MCP'
    # 程序路径是独立参数，不插入 shell 脚本。也避免桌面预检查把 %% 当作文件名。
    printf 'Exec=/bin/sh -c %s agent-loom %s\n' "$(desktop_exec 'exec "$1"')" "$(desktop_exec "$binary")"
    # StartupWMClass 与默认二进制名一致，便于 Wayland/X11 将窗口匹配到此启动项图标。
    printf '%s\n' "Icon=$app_id" 'Terminal=false' 'Categories=Development;' 'StartupWMClass=agent-loom'
} > "$staging/$app_id.desktop"
chmod 0644 "$staging/$app_id.desktop"
if command -v desktop-file-validate >/dev/null; then
    desktop-file-validate "$staging/$app_id.desktop"
fi
install -d -- "$(dirname -- "$binary")" "$(dirname -- "$launcher")" "$(dirname -- "$icon")"
mv -fT -- "$staging/agent-loom" "$binary"
mv -fT -- "$staging/icon.png" "$icon"
mv -fT -- "$staging/$app_id.desktop" "$launcher"
printf '已安装 Agent Loom，可从应用菜单打开。\n%s\n' "$launcher"
