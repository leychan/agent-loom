# Agent Loom CLI 与官方 Skill

无参数运行 `agent-loom` 打开 GUI。带子命令时直接运行 Rust 业务层，无需显示器或已运行的 GUI。两者共用总库、路径覆盖、分发设置和备份。Linux 上仍需安装桌面应用依赖的动态库。

## 安装

在仓库根目录用已有的 Tauri 开发环境构建。以下为 Linux/macOS shell 示例。

```sh
pnpm install --frozen-lockfile
pnpm build
cargo build --manifest-path src-tauri/Cargo.toml --features tauri/custom-protocol
export PATH="$PWD/src-tauri/target/debug:$PATH"
agent-loom --help
agent-loom status --json
```

已安装应用时，也可以直接用可执行文件的完整路径。确保使用 Skill 的 Agent 也能通过 PATH 找到它。

仓库内的 [agent-loom/SKILL.md](../agent-loom/SKILL.md) 可独立安装。打开 GUI 的 Skills 页面，选择导入本地文件夹，选中本仓库的 `agent-loom/` 子目录。也可在包含该目录的版本发布后用 Git 链接导入，先检查预览列出的名称。

```sh
agent-loom skill install https://github.com/leychan/agent-loom.git --dry-run
agent-loom skill install https://github.com/leychan/agent-loom.git --yes
```

任选一种方式导入后，分发给已安装的 Codex。同步会处理该 Agent 的所有待处理变更，共享 Skills 目录按相关 Agent 的需求取并集。

```sh
agent-loom skill enable agent-loom --agent codex --yes
agent-loom sync --agent codex --dry-run
agent-loom sync --agent codex --yes
agent-loom status --agent codex --json
```

重启或刷新 Agent 的技能列表，然后可以让它“用 agent-loom 检查 Codex 还有哪些待同步的配置”。

## 日常使用

[官方 Skill](../agent-loom/SKILL.md) 包含完整命令示例。用 `agent-loom mcp add --help` 等查看参数。

- `skill install URL` 支持直接 SKILL.md 链接、Skills 站点和 Git 仓库。重名时拒绝覆盖。`skill update --all` 只更新业务层能识别的更新源，包括可快进的 Git 仓库、有外部来源记录的远程 Skill 和较新的本机副本。单文件 URL 或 Git 子目录不一定带更新源。预览可能访问网络并创建临时副本。
- `rules get`、`rules set --file rules.md` 默认操作公共规则，传入 `--agent codex` 则操作专属补充。空补充会删除。文件使用 UTF-8。`rules diff` 比较合并后的规则与本机文件。空规则同步会跳过。
- `mcp add --file server.json` 接受 GUI 支持的 MCP 片段，单个无名服务加 `--name demo`，可用 `--agent codex` 同时分发。示例文件内容为 `{"mcpServers":{"demo":{"command":"demo-server"}}}`。`mcp check` 可指定服务名，省略则检查全部，可能启动本地程序或访问远程服务。
- `--dry-run` 只预览，优先于 `--yes`。实际写入和 MCP 检查需加 `--yes`。编辑总库后单独运行 `sync --dry-run` 和 `sync --yes`。不指定 Agent 时同步所有已启用且已检测到的 Agent。使用软链接时，修改总库内容也会直接影响已链接的 Skill。
- 变更前自动备份。用 `agent-loom backups --json` 查 ID，先 `agent-loom rollback ID --dry-run`，再 `agent-loom rollback ID --yes`。一次恢复一个快照，回滚前也会备份。批量更新可能部分成功，失败后先检查状态和备份。多个操作按时间倒序恢复。
- GUI 和 CLI 写入时共用文件锁。发生冲突后刷新 GUI 或重新预览再操作，避免用旧页面覆盖新配置。不要手动删除锁文件。

## 自动化

业务命令加 `--json` 后输出单个 JSON 对象，包含 `ok`、`code` 和结果 `data` 或错误 `error`。成功写入时注意保存 `data.backup_id`。退出码 0 表示成功，1 表示操作或部分检查失败，2 表示参数错误或缺少确认，3 表示冲突或锁被占用，4 表示未找到条目。

CLI 不输出 MCP 参数、环境变量、请求头、服务地址或原始诊断。规则自由文本只遮盖常见凭据，仍需人工检查。不要通过命令行传入密码或带令牌的 URL。备份包含原始配置，请保护总库目录。

隔离试用时同时设置两个目录，避免访问日常配置。请在子 shell 中执行，勿在隔离总库内设置指向真实文件的路径覆盖。

```sh
(
  sandbox=$(mktemp -d)
  export AGENT_LOOM_HOME="$sandbox/library"
  export AGENT_LOOM_AGENT_HOME="$sandbox/home"
  mkdir -p "$sandbox/home/.codex"
  agent-loom status --agent codex --json
  agent-loom sync --dry-run --json
)
```
