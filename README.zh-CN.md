# Agent Loom

[English](./README.md) | **简体中文**

Agent Loom 是一个桌面工具，用来统一管理 14 款 AI 编程 Agent 的规则、Skills 和 MCP 服务。规则是你给 Agent 的长期要求，Skill 是一组指令与参考文件，MCP 是让 Agent 接入外部工具的服务配置。

可以把 `~/.agent-loom/` 理解成一张总表。规则和技能放一份，勾选哪些 Agent 要用哪些技能和 MCP，Agent Loom 就按各家的格式生成变更。比如同一个 MCP 服务，到 Claude Code 那边写成 JSON，到 Codex CLI 那边写成 TOML。这层翻译由各家适配器负责。

日常操作是 **改总库 → 看预览 → 确认同步**。「同步预览（Dry-run）」是一次试算，会列出文件增删改的 Diff 和 Skills 的链接、复制等操作。点「确认同步」后，应用先给本次要改的路径做备份，再写入。后悔了可以到「导入与备份 → 备份回滚」找这次快照，点「一键恢复」。

[命令行和官方 Skill 安装指南](./docs/cli.md) · [命令示例](./agent-loom/SKILL.md)

## 界面预览（图例）

![Agent Loom 总览](./docs/images/zh-dashboard.jpg)

**总览** — 查看各 Agent 的检测状态、已同步项目和待处理变更。

![Agent Loom MCP 服务管理](./docs/images/zh-mcp.jpg)

**MCP 服务管理** — 通过矩阵勾选分发目标，查看各服务的体检结果。

![Agent Loom 设置](./docs/images/zh-settings.jpg)

**设置** — 管理已启用的 Agent、自定义文件路径和外观偏好。

## 安装

按系统和架构下载对应安装包。[GitHub Releases](https://github.com/leychan/agent-loom/releases)

| 平台 | 安装方法 |
| --- | --- |
| Debian / Ubuntu（x86-64） | 下载 `.deb`，运行 `sudo apt install ./agent-loom-0.2.4-linux-x86_64.deb`。 |
| 其他 Linux 发行版（x86-64） | 下载 `.AppImage`，运行 `chmod +x agent-loom-0.2.4-linux-x86_64.AppImage` 后打开。 |
| Arch Linux / Manjaro（x86-64） | 下载 `.pkg.tar.zst`，运行 `sudo pacman -U ./agent-loom-0.2.4-1-x86_64.pkg.tar.zst`。 |
| Windows（x64） | 运行 NSIS `.exe` 或 `.msi` 安装包。 |
| macOS | Apple Silicon 下载 `aarch64` 版 DMG，Intel 下载 `x86_64` 版 DMG，将 Agent Loom 拖进「应用程序」（`/Applications`）。如果系统阻止打开使用免费 Ad-hoc 签名且未经过 Apple 公证的应用，确认安装包来自官方发布页后，运行 `xattr -cr "/Applications/Agent Loom.app"` 再打开。详见[常见问题](#常见问题与安全机制)。 |

Arch Linux 或 Manjaro 也可以从 AUR 安装，运行 `pamac build agent-loom-bin` 或 `yay -S agent-loom-bin`。

## 支持的 Agent 和默认路径

Agent Loom 支持 Linux、macOS 和 Windows。下表的 `~` 表示当前用户的主目录，在 Windows 通常是 `%USERPROFILE%`。如果你的文件放在别处，可在「设置」修改对应 Agent 的规则文件、Skills 目录和主 MCP 配置文件。

| Agent | 默认规则文件 | 默认 Skills 目录 | 默认 MCP 配置 |
| --- | --- | --- | --- |
| Claude Code | `~/.claude/CLAUDE.md` | `~/.claude/skills/` | `~/.claude.json` 的 `mcpServers` |
| Codex CLI | `~/.codex/AGENTS.md` | `~/.codex/skills/` | `~/.codex/config.toml` 的 `[mcp_servers.<名称>]` |
| Gemini CLI | `~/.gemini/` 下按 `context.fileName` 选择，详见下文 | `~/.agents/skills/` | `~/.gemini/settings.json` 的 `mcpServers` |
| Antigravity | `~/.gemini/config/AGENTS.md` | `~/.gemini/config/skills/` | `~/.gemini/config/mcp_config.json` 的 `mcpServers`，另见下文的可选目标 |
| OpenCode | `<配置根>/opencode/AGENTS.md` | `<配置根>/opencode/skills/` | `<配置根>/opencode/opencode.jsonc`，兼容同目录下的 `opencode.json` |
| Cursor | `~/.cursor/AGENTS.md` | `~/.cursor/skills/` | `~/.cursor/mcp.json` → `mcpServers` |
| Windsurf | `~/.codeium/windsurf/memories/global_rules.md` | `~/.codeium/windsurf/skills/` | `~/.codeium/windsurf/mcp_config.json` → `mcpServers` |
| GitHub Copilot | `~/.copilot/copilot-instructions.md` | `~/.copilot/skills/` | `~/.copilot/mcp-config.json` → `mcpServers` |
| Cline | `~/.cline/rules/agent-loom.md` | `~/.cline/skills/` | `~/.cline/data/settings/cline_mcp_settings.json` → `mcpServers` |
| Kiro | `~/.kiro/steering/agent-loom.md` | `~/.kiro/skills/` | `~/.kiro/settings/mcp.json` → `mcpServers` |
| Qwen Code | `~/.qwen/QWEN.md`，支持自定义文件名 | `~/.qwen/skills/` | `~/.qwen/settings.json` → `mcpServers` |
| DeepSeek Harness | `~/.dsh/AGENTS.md` | `~/.dsh/skills/` | `~/.dsh/profiles/default/cordis.patch.yml` → Cordis 插件条目，覆盖为 JSON 或 JSONC 时使用 `mcpServers` |
| ZCode | `~/.zcode/AGENTS.md` | `~/.zcode/skills/` | `~/.zcode/cli/config.json` → `mcp.servers`，兼容已有的顶层 `mcpServers` |
| Kimi Code CLI | `~/.kimi-code/AGENTS.md` | `~/.kimi-code/skills/` | `~/.kimi-code/mcp.json` → `mcpServers` |

- **Gemini CLI** 先看 `~/.gemini/settings.json` 中的 `context.fileName`。字符串直接用作文件名，数组里优先选 `AGENTS.md`，否则取第一个字符串。未配置有效文件名时，已有 `~/.gemini/AGENTS.md` 就用它，回落文件是 `~/.gemini/GEMINI.md`。
- **Antigravity** 的 `~/.gemini/antigravity/mcp_config.json` 已存在时也会参与 MCP 同步。
- **OpenCode** 在 Linux 和 macOS 优先用 `XDG_CONFIG_HOME` 作为配置根，未设置时用 `~/.config`。Windows 用 `%USERPROFILE%\.config`。`opencode.jsonc` 缺失且 `opencode.json` 已存在时使用后者。MCP 支持新版的 `mcp.servers` 和旧版直接放在 `mcp` 下的服务。
- **Qwen Code** 优先读取 `settings.json` 的 `context.fileName`，兼容旧字段 `contextFileName`。数组优先选 `AGENTS.md`，否则取第一个有效名称。
- **DeepSeek Harness** 和 **Kimi Code CLI** 分别支持 `DSH_HOME`、`KIMI_CODE_HOME` 覆盖根目录。设置 `AGENT_LOOM_AGENT_HOME` 试用时，这两个变量随沙箱隔离而被忽略。
- v0.2 新增的九款 Agent 默认停用。升级后可在「设置」按「全部」「已启用」或「本机已检测到」筛选。
- **本机检测**依据各适配器的配置文件或目录。同步只写入已启用且已检测到的 Agent。想针对一个具体文件手动操作，可用下文的「本机文件直编」。

## 快速上手

1. **安装或启动**。已有 Linux 或 macOS 的 release 可执行文件时，可以从项目根目录运行 `./src-tauri/target/release/agent-loom`。Windows 对应 `src-tauri\target\release\agent-loom.exe`。从源码试用先运行 `pnpm install`，再运行 `pnpm tauri dev`。Linux 用户可通过应用内的「桌面快捷方式」加入系统应用菜单。
2. **选你要管理的 Agent**。打开「设置」，在各 Agent 的卡片上打开或关闭启用开关。检查规则、Skills 和 MCP 的当前路径。用自定义位置时，填写后点「保存路径」。
3. **把已有配置收进总库**。打开「总览」，点「扫描导入」，会自动进入「导入与备份 → 扫描导入」并开始扫描。选好公共规则来源、技能版本和 MCP 条目后，点「确认导入到真源目录」。想把编辑后的总库发回各 Agent 时，从总览点「预览并同步全部」，对照 Diff 后再点「确认同步」。

## 功能使用说明

### 总览

每张卡片显示某个 Agent 的规则状态、Skills 和 MCP 数量，以及当前规则文件的路径。Skills 和 MCP 的数字是已同步数与目标数，括号里另列本地数量。顶部还能看到真源目录和上次同步时间。

| 界面状态 | 怎么理解 |
| --- | --- |
| 绿 · 已同步 | 目前没有要写入的同步变更或待处理的 Skill 冲突 |
| 黄 · 待同步 / 本地有偏移 | 有差异或冲突，打开「同步预览（Dry-run）」看具体项目 |
| 灰 · 未检测到 | 适配器尚未找到检测所需的本机文件或目录 |
| 已停用 | 单独折叠显示，从总览的纳管和待同步统计中排除 |

「刷新」图标可重新读取状态。「路径与启用设置」跳到「设置」，「扫描导入」直接进入扫描标签并开始扫描，「预览并同步全部」打开同步预览。

### 场景模式

侧栏品牌下方有「场景」下拉框，旁边的「管理场景」按钮打开预设列表。比如可以把工作时用的一组 Agent、技能和 MCP 保存下来，之后点一下就切回这套开关。

- 点「新建场景」，填写「名称」「说明」和「场景附加规则（可选）」。勾选「记录当前 Agent、Skills 和 MCP 开关」后点「保存场景」，当前纳管状态和分发矩阵会保存为快照。
- 初次使用时，可以点 **将当前配置存为「💼 工作模式」** 或 **新建精简「🏠 个人模式」**。个人模式沿用当前开关，并关闭名称为 `lark`、`feishu` 或以前述名称加连字符开头的 Skills 与 MCP 分发。
- 下拉选择场景，或在管理列表点「切换」。应用会先备份 `hub.json` 和 MCP 清单，再切换总库开关并自动打开同步预览。只有点「确认同步」，场景才会分发到 Agent。
- 列表中的「编辑」可以改名称、说明和附加规则。勾选「记录当前 Agent、Skills 和 MCP 开关」可以用当前开关更新快照。「删除」可移除预设，删除当前场景会清空当前激活记录。

场景保存的是开关和附加规则。Skills 实体、MCP 服务定义和 Agent 自定义路径继续在各自的页面管理。

### 规则管理

「规则管理」页右上角可以切换两种操作模式。

#### 总库规则（公共 + 专属补充）

左侧点「公共规则」编辑大家都要用的规则，也可以在「专属补充」下选某个已启用的 Agent，补上它独有的要求。点「保存」写入总库。

实际分发顺序是 **公共规则 → 当前场景的附加规则 → 该 Agent 的专属补充**。场景附加规则在「管理场景」里编辑，留空时跳过这一段。所有三段都为空时，常规同步会跳过规则写入，保留原来的 Agent 文件。

右侧的四个标签是「编辑」「预览」「合并结果」「与本机 Diff」。用后两个标签时，在「目标 Agent」下拉框选中对象，可以看到合并后的全文与当前本机文件的差异。要分发时，回到主同步预览确认。

#### 本机文件直编

在「本机文件直编」选择一个已启用的 Agent，右侧展示它当前的规则路径及「存在」「未创建」「软链」等状态。这里的「编辑」和「预览」作用于当前编辑内容，「重新读取磁盘内容」图标可重新加载本机文件。

- 点「保存（自动备份）」会直接更新本机规则。目标尚未创建时，这里可以新建文件和缺失的父目录。
- 看到「软链」时，紫色提示会显示它指向哪里。按默认方式保存会更新链接指向的文件，共享该目标的其他 Agent 也会看到改动。若想让这个 Agent 单独使用一份规则，勾上「断开软链并保存为独立文件（原目标文件保持不变，可在备份页回滚恢复软链）」再保存。
- 「复制到总库公共规则」和「复制到该 Agent 专属补充」会拿右侧编辑器里的内容覆盖相应总库条目，操作前有确认。如果文件是之前合并生成的，复制为公共规则时会取专属补充分隔符前的内容，复制为专属补充时优先取补充段。文件里若还带着当前场景的附加段，复制公共规则前可先在编辑器里整理这段文字，避免同步时又附加一遍。

直编的改动留在本机。下次确认同步时，总库规则可能覆盖它。希望长期保留的片段可以先收进总库。

### Skills 技能库

一个 Skill 对应总库 `skills/<名称>/` 下的一个目录。列表里的勾选矩阵决定把它分给哪些已启用的 Agent，勾选会立即保存到总库。点「预览并同步」才会分发到本机 Agent。

#### 分组、分发和预览

- 名称中第一个连字符前是分组前缀。某前缀至少有两个技能才单独成组，其余放进「其他技能」。点组名可展开或收起，也可以用「全部展开」「全部折叠」。
- 组标题行里，每个 Agent 列的复选框可以开关整组。半选表示组内只开了一部分，点一次全开，全部已开时再点一次全关。表头的「全选」「取消全部」按当前筛选结果操作。
- 点技能名称打开右侧抽屉。先显示 `SKILL.md`，也可以切换查看目录里的其他文本文件。预览支持常见的 UTF-8 文本类型，每个可预览文件最多 1 MiB。

#### 安装和导入

- **从本地目录安装**时，点「从文件夹导入」，选包含 `SKILL.md` 的目录，再点「导入」。要用新版替换同名技能，可勾选「覆盖已有同名 Skill（覆盖前会自动备份旧版）」。
- **从远端安装**时，点「从链接安装」，填入 well-known 技能站点、`.well-known/skills/index.json`、`SKILL.md` 直链或 Git 仓库链接，最后点「安装到总库」。站点和索引地址会安装其中的全部技能，具体的 well-known `SKILL.md` 地址只安装对应技能及清单中的文件。普通 `SKILL.md` 直链只带回这一份文件。Git 安装使用系统的 `git`，先查仓库根目录，没有根目录技能时再查一级子目录。总库有同名技能时，可以勾选「覆盖同名 Skill（先自动备份）」。
- 行尾的「从总库删除」会先备份技能。已经分发出去的托管项在下次同步时清理。

#### 检查更新

点「检查更新」后，查看哪些条目是「可更新」「已是最新」「本地技能」或「检查失败」。可以逐项点「更新」，也可以用「一键更新全部（N）」。可识别三类来源，按以下顺序匹配。

1. **well-known 远端**从 `~/.agents/.skill-lock.json` 找该 Skill 的来源，读取站点索引和文件，对比本地内容。
2. **Git 仓库**依据总库中该 Skill 自带的 `.git` 检查当前分支和上游。满足快进条件时用 `git pull --ff-only` 更新。有本地改动或分支分叉时，页面会提示先处理仓库。
3. **本机较新版**会在技能没有远端锁记录也没有 `.git` 时，检查已启用 Agent 中同名的普通目录。只有内容不同且修改时间更晚才列为可更新。指向总库的软链会被跳过。

更新会先备份旧版本。完成后可点「查看备份与回滚」，有需要重新分发的条目时会显示「预览并同步」。已指向总库的软链会读到新版本，受管副本在下次同步时更新。

#### 处理同步冲突

遇到未纳管、内容不同的同名 Skill，默认跳过。确认要用总库的版本，可在同步预览勾选「以总库强制覆盖冲突的 Skill（覆盖前会自动备份原目录）」，等新的计划算完再确认。它针对同名普通目录，指向外部的未托管软链和普通文件仍会跳过。内容完全相同的目录可在同步时被接管，原目录同样会先备份。

### MCP 服务

左侧入口叫「MCP 服务」，页面标题是「MCP 服务管理」。这里集中维护 MCP 定义，通过每行的 Agent 矩阵选择分发范围。

- **新增或编辑服务**用「新增服务」或行尾「编辑」，可以在「表单编辑」与「原始 JSON」间切换。`stdio` 服务填写 `command`、每行一个 `args` 参数和可选 `env`。`http` 或 `sse` 服务填写 `url` 和可选 `headers`。点「确定」返回列表后，再点页面上的「保存」写入总库。
- **查看密钥**时，点表单里的眼睛按钮显示默认遮住的 `env` 或 `headers` 值。切到「原始 JSON」会看到明文。同步 Diff 中疑似密钥行默认也会显示「已掩码」，可切到「明文」。掩码只影响显示。想在上传时去掉密钥值，用 WebDAV 的脱敏开关。
- 点「粘贴导入」，可以贴入 `mcpServers` 对象、OpenCode 的 `mcp` 清单、单个服务对象，或一条 CLI 命令。比如 `claude mcp add demo -- npx -y @example/mcp-server`、`codex mcp add demo -- npx -y @example/mcp-server` 或 `npx -y @example/mcp-server`，其中包名应替换为你实际使用的服务。点「解析并预览」补齐名称，遇到「总库同名」时可改名，或勾选「覆盖同名服务，保留原分发设置」。点「确认导入总库」直接写入总库。
- **试一下服务**时，单个服务点行尾「测一下」，批量点「全部体检」。有未保存修改时先点「保存」。结果会显示「可用」、耗时及工具数量，有工具时可展开「查看工具」。若端点只通过连通性测试，会显示「连接可达」，表示工具列表尚未验证。失败时会显示「异常」和原因。

确认分发时，适配器会用局部编辑写入 MCP。Codex 的 TOML 通过 `toml_edit` 更新对应服务，保留其他段落、注释和字段。JSON 和 JSONC 针对目标位置编辑，保留周边配置，JSONC 的注释与尾随逗号也能识别。对已存在的服务，只替换受管字段。**总库同名服务和曾经同步过的服务名属于同步范围**，取消分发时可能从对应 Agent 的 MCP 配置移除。确认前务必对照 Diff，避免把与总库撞名的本地服务误当成完全独立的条目。

### 导入与备份

页面有「扫描导入」「备份回滚」「WebDAV 同步」三个标签。

#### 扫描导入

从「总览」点「扫描导入」会自动开始扫描，也可以在这个标签点「开始扫描」。扫描面向已启用且检测到的 Agent，读取现有配置后列出可选项目。

- 规则里选一个来源作为总库公共规则，也可选「不导入规则」。
- 同名 Skill 有多个版本时，选择想要的来源。界面会标「推荐（最新）」。
- MCP 服务按名称和定义归并，选要保留的变体，界面会标「推荐（使用最多）」。
- 默认会避开总库已有的同名 Skills 和 MCP。手动勾选后可以覆盖，写入前会对本次目标做备份。

选好后点「确认导入到真源目录」。如果接着要将总库分发给 Agent，点「预览并同步」。

#### 备份回滚

这里按时间列出备份，点行首箭头可查看快照涉及的路径。找到对应的备份编号后点「一键恢复」，会把清单内的路径恢复到拍快照时的状态。路径原本缺失时会移除后来创建的项目，备份了软链的项目可恢复链接。应用也会先为回滚前的状态建一份快照，留出撤销回滚的余地。行尾垃圾桶用于删除这份备份。

备份按本机目标路径记录，适合在原机器撤销操作。换机同步总库时，可以用下一节的 WebDAV。

#### WebDAV 同步

「WebDAV 同步」标签里的卡片叫「WebDAV 云同步」。填写「WebDAV 目录」「远端文件名」「用户名」「应用密码」，然后点「保存配置」和「测试连接」。默认远端文件名是 `agent-loom-sync.json`。需要时，推送会尝试创建远端目录。

**上传范围限定为下表左列，右列留在本机。**

| 会上传 | 留在本机 |
| --- | --- |
| 总库公共规则与 Agent 专属补充 | `skills/` 下的实体文件和附属资源 |
| MCP 服务定义与分发设置 | `backups/`、`state.json`、`webdav.json` |
| Agent 启用开关、Skills 同步模式、场景预设、当前场景、主题与语言 | 本机自定义 Agent 路径、窗口隐藏到托盘的偏好 |
| Skills 的名称、分发目标和已知来源清单 | 本机保存的技能来源记录文件 |

- 点「推送到 WebDAV」，确认后会替换远端同名同步包。想加密时，勾选「启用主密码 AES-256 加密」，保存配置，在「同步包主密码（本次使用）」填入另设的主密码。同步包使用 PBKDF2-HMAC-SHA256 派生密钥，再用 AES-256-GCM 加密。应用密码用于 WebDAV 登录，主密码用于打开同步包。HTTP 下连接凭据仍走明文传输，使用 HTTPS 可以保护连接。
- 勾选「上传时剥离 MCP 环境变量和请求头的值」后，包里只保留这些键名和空值占位。另一台机器拉取时，会保留同名服务中本机已有的对应密钥值。新机器没有对应值时，可以拉取后在「MCP 服务」补上。
- 点「从 WebDAV 拉取（预览）」。加密包需要填写推送时的主密码，输错会在解密阶段停下。预览会列出规则、MCP 和场景变化数量，以及「本机已有」「缺失，可联网补装」「缺失，无远端来源」三组技能。换机时可勾选「自动从清单中的来源补装缺失技能」，应用会用清单里的 well-known 或 Git 地址下载缺失技能。只有本地来源的技能可用「从文件夹导入」补齐。
- 点「备份并应用」更新本机总库。完成后点「查看备份」会直接切到「备份回滚」并读取最新快照。点「预览并同步到本机 Agent」可查看本机分发 Diff，再决定是否写入各 Agent。

### 设置

- 在各卡片切换「已启用」或「已停用」，可控制 Agent 是否参与纳管。停用的 Agent 退出扫描和同步范围，也不能通过「本机文件直编」写入。
- **改路径**时，在卡片里编辑「规则文件」「Skills 目录」「MCP 配置文件」并点「保存路径」。每个字段的「恢复默认」会清空该项的自定义值，再点「保存路径」生效。`~/` 和相对路径都按本机的 Agent 主目录解析。Antigravity 已存在的附加 MCP 目标会单独显示。
- **Skills 同步模式**有「自动（推荐）」「仅软链接」「受管复制」。前两项都会尝试建软链，失败会提示并降级复制。「自动（推荐）」会沿用已托管副本的复制方式更新，选「受管复制」则始终分发独立副本。模式变更后可打开同步预览看受影响的技能。
- 「关闭窗口时最小化到系统托盘」默认开启，改动立即保存到本机。
- **Linux 桌面快捷方式**卡片会显示当前可执行文件。点「安装到应用菜单」后，启动项指向这份文件。移动可执行文件后，从新位置运行应用再点「更新路径」。点「卸载快捷方式」可移除菜单入口和图标。两者位于 `$XDG_DATA_HOME` 下的 `applications/agent-loom.desktop` 和 `icons/hicolor/128x128/apps/dev.leychan.agentloom.png`，该目录默认是 `~/.local/share/`。也可在已有 release 后从仓库根目录运行 `bash scripts/install-linux-desktop.sh`，脚本会把二进制复制到用户数据目录，并建立 `applications/dev.leychan.agentloom.desktop`。

### 主题与语言

在「设置 → 外观与偏好」中，「外观主题」可选跟随系统、日间或夜间，「界面语言」可选跟随系统、简体中文或 English。两项默认都跟随系统。切换语言时，托盘菜单也会更新。偏好保存在 `hub.json`，并可随 WebDAV 同步。拉取缺少偏好字段的旧同步包时沿用本机设置。

### 系统托盘和单实例

有托盘支持的桌面环境下，可以用图标唤起窗口。Linux 的 AppIndicator 可能只弹菜单，此时点第一项「显示主窗口」即可。菜单里的「隐藏主窗口」可主动收起窗口。「切换场景」子菜单会跟随场景保存、删除、切换和 WebDAV 拉取刷新，当前场景带 `✓`。「打开同步预览」会唤起窗口并打开 Diff，托盘切换场景也会走同一套预览流程。

再次打开 Agent Loom 时，单实例机制会优先唤起已有窗口。**要真正退出**，可以点托盘的「退出 Agent Loom」。也可以先在「设置」关掉「关闭窗口时最小化到系统托盘」，随后点窗口的 X。开关开启时，点 X 只是把窗口收起。

## 总库目录结构

默认总库是 `~/.agent-loom/`。使用 `AGENT_LOOM_HOME` 后，以下结构会建在你指定的位置。WebDAV 配置、同步状态和备份等文件按使用情况生成。

```text
~/.agent-loom/
├── hub.json                    # Agent 启停、路径、分发矩阵、场景、主题、语言与托盘偏好
├── rules/
│   ├── common.md               # 公共规则
│   └── overrides/<agent>.md    # 某个 Agent 的专属补充
├── skills/<名称>/              # Skill 实体目录，含 SKILL.md 与相关资源
├── mcp/servers.json            # MCP 服务定义与分发设置
├── webdav.json                 # 本机 WebDAV 地址、账号密码和同步选项，Unix 保存权限为 0600
├── .webdav-skill-sources.json   # 本机记录的 WebDAV 技能来源，用于之后的清单同步
├── state.json                 # 最近同步时间，以及各路径下曾托管的 MCP 和 Skills
└── backups/<备份编号>/
    ├── manifest.json           # 备份原因、时间、路径和其原始状态
    └── files/                  # 快照所需的文件或目录副本
```

`<agent>` 对应 `claude`、`codex`、`gemini`、`antigravity`、`opencode`、`cursor`、`windsurf`、`copilot`、`cline`、`kiro`、`qwen`、`deepseek`、`zcode` 或 `kimi`。Skills 更新还会读取 Agent 主目录下的 `.agents/.skill-lock.json` 来定位 well-known 来源。

## 开发、测试与构建

项目使用 Tauri 2、Rust、React、TypeScript 和 pnpm。准备与当前锁文件兼容的 Node.js 和 Rust 工具链。平台依赖按系统安装，Linux 包含 WebKitGTK 4.1、GTK 3、libsoup 3 和 AppIndicator 运行库，macOS 与 Windows 的构建工具见 Tauri 指南。 [Tauri 开发环境要求](https://v2.tauri.app/start/prerequisites/)

从仓库根目录执行这些命令。开发启动命令会打开桌面窗口，结束开发会话后可继续运行下面的检查和构建。

```bash
pnpm install
pnpm tauri dev
pnpm build
(cd src-tauri && cargo test)
(cd src-tauri && cargo clippy --all-targets -- -D warnings)
pnpm tauri build --no-bundle
```

`pnpm build` 运行 TypeScript 检查并构建前端。Rust 测试用临时目录与本地模拟服务验证同步、备份、WebDAV 等行为。`pnpm tauri build --no-bundle` 生成 release 可执行文件，Linux 和 macOS 默认在 `src-tauri/target/release/agent-loom`，Windows 默认在 `src-tauri\target\release\agent-loom.exe`。

前端页面在 `src/pages/`，Tauri 命令在 `src-tauri/src/commands.rs`，各 Agent 的默认路径和格式入口在 `src-tauri/src/adapters.rs`，Rust 集成测试在 `src-tauri/tests/`。

### 用临时目录试用

先通过托盘的「退出 Agent Loom」结束已有实例。单实例机制会复用已有进程，退出后再启动才能让新的进程读到沙箱变量。

下面的 Bash 示例为总库和假 Agent 主目录分别建了临时目录，还准备了一份可用于「扫描导入」的 Claude Code 示例规则。

```bash
loom_sandbox="$(mktemp -d "${TMPDIR:-/tmp}/agent-loom.XXXXXX")"
mkdir -p "$loom_sandbox/home/.claude"
printf '%s\n' '# 沙箱规则' > "$loom_sandbox/home/.claude/CLAUDE.md"

AGENT_LOOM_HOME="$loom_sandbox/loom" \
AGENT_LOOM_AGENT_HOME="$loom_sandbox/home" \
pnpm tauri dev
```

- `AGENT_LOOM_HOME` 指定总库和备份存放位置。
- `AGENT_LOOM_AGENT_HOME` 指定各 Agent 的假主目录。设置此项后，应用忽略 `XDG_CONFIG_HOME`、`DSH_HOME` 和 `KIMI_CODE_HOME`，从假主目录解析默认路径。
- 试用时，Agent 的自定义路径也应指向沙箱。绝对路径和软链仍可能指向沙箱以外的位置。试用桌面快捷方式时可另设临时的 `XDG_DATA_HOME`，否则快捷方式会写入当前用户的应用菜单目录。

## 发版说明

推送与前端、Cargo 和 Tauri 版本一致的 `vX.Y.Z` 标签后，GitHub Actions 会构建并发布 Linux、Windows、macOS 和 Arch 安装包。需要补跑时，可在 Actions 中运行 **Release Agent Loom** 并输入已存在的标签。

Release 公开后，工作流会用 `AUR_SSH_PRIVATE_KEY` 更新 AUR 上的 `agent-loom-bin`。私钥需要有该包的发布权限。未配置该 Secret 时会跳过 AUR 更新。可用仓库变量 `AUR_USERNAME` 和 `AUR_EMAIL` 覆盖默认提交身份。

要给 macOS 安装包使用 Developer ID 签名，请配置 `APPLE_CERTIFICATE`（Base64 编码的 `.p12` 证书）和 `APPLE_CERTIFICATE_PASSWORD` 两个 Secret。可选用 `APPLE_SIGNING_IDENTITY` 指定签名身份。两个证书 Secret 都未配置时，工作流自动使用免费 Ad-hoc 签名。

要进行 Apple 公证，请再配置一组凭据。API Key 方式使用 `APPLE_API_KEY`（`.p8` 私钥的 PEM 原文或 Base64）、`APPLE_API_KEY_ID` 和 `APPLE_API_ISSUER`。Apple ID 方式使用 `APPLE_ID`、`APPLE_PASSWORD`（App 专用密码）和 `APPLE_TEAM_ID`。两组都配齐时，工作流优先使用 API Key。

## 常见问题与安全机制

### macOS 提示「文件已损坏」或「无法打开」怎么办？

免费版使用 Ad-hoc 签名，未经过 Apple 公证。浏览器下载时会给文件加上 `com.apple.quarantine` 隔离属性，macOS 可能因此阻止首次打开。

从官方 GitHub Releases 下载 DMG，将 Agent Loom 拖进「应用程序」，然后在终端检查签名。

```bash
codesign --verify --deep --strict --verbose=2 "/Applications/Agent Loom.app"
```

确认下载来源且验签通过后，运行下面的命令清除该应用的隔离属性，再打开 Agent Loom。

```bash
xattr -cr "/Applications/Agent Loom.app"
```

### 预览之后配置变了，为什么提示重新预览？

确认前会重新计算同步计划，核对与预览时的计划指纹是否相符。出现这条提示时点「重新计算」，看过新的 Diff 后再确认。

### 为什么关掉一个 Agent 的开关，它原来的文件还在？

停用表示停止纳管。要取消某个 Skill 或 MCP 的分发，可保持该 Agent 启用，在矩阵里关掉相应项，再看同步预览。共享 Skills 目录会合并各 Agent 需要的条目，只要其中一个 Agent 仍需要该技能，共享目录就可能保留它。

### Windows 建软链失败怎么办？

例如系统没有授予创建软链的权限，应用会提示并降级为「受管复制」。更新总库后，再确认同步一次，受管副本就能更新。

### 误覆盖了本机规则或技能，怎么恢复？

看执行结果里的备份编号，在「导入与备份 → 备份回滚」找到对应快照，展开核对路径，再点「一键恢复」。常规规则写入会保留现有文件权限，规则路径是软链时通常更新链接指向的目标。若当时勾了「断开软链并保存为独立文件」，对应备份可恢复链接本身。

### 体检显示「连接可达」，工具为什么还没出来？

这个状态说明远端地址有响应，完整的 MCP 握手与工具列表尚未验证。检查传输形态、URL、请求头后点「测一下」。`stdio` 体检会启动你配置的本地命令，请先确认命令和参数是你信任的内容。

### 换机拉取后，技能还显示没有远端来源怎么办？

WebDAV 只携带技能清单。有可用 well-known 或 Git 地址的技能可以勾选联网补装，本地独有的技能需要带来原文件夹后再导入。已安装的技能可以在「Skills 技能库」里确认分发范围。

### 找不到托盘里的图标，怎么把窗口叫回来？

重新打开 Agent Loom 可以唤起已有实例。Linux 还要确认桌面环境支持 AppIndicator，以及对应 GTK 托盘库已安装。 [Tauri 系统托盘说明](https://v2.tauri.app/learn/system-tray/)

## 许可证

Agent Loom 采用 [MIT 许可证](./LICENSE)。
