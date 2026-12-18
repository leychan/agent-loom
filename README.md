# Agent Loom

**English** | [简体中文](./README.zh-CN.md)

Agent Loom is a desktop app for managing rules, Skills, and MCP servers across 14 AI coding agents. Keep a shared library in `~/.agent-loom/`, choose what each agent receives, and review the changes before they reach local configuration files.

**Edit the library → preview the diff → confirm sync.** Adapters translate the same configuration into each agent’s native format. Agent Loom backs up affected files before writing so you can restore them later.

[Headless CLI and official Skill](./docs/cli.md) · [Command examples](./agent-loom/SKILL.md)

## Screenshots

![Agent Loom Dashboard showing sync status for each agent](./docs/images/en-dashboard.png)

**Dashboard** — See each agent’s sync status and its Rules, Skills, and MCP counts.

![Agent Loom Skills Library with grouped Skills and per-agent checkboxes](./docs/images/en-skills.png)

**Skills Library** — Browse grouped Skills, check for updates, and choose which agents receive each Skill.

![Agent Loom MCP Server Management with a server distribution matrix](./docs/images/en-mcp.png)

**MCP Servers** — Check server health and choose which agents receive each server.

![Agent Loom Settings showing theme, interface language, and agent paths](./docs/images/en-settings.png)

**Settings** — Set the theme and interface language, enable agents, and customize their paths.

## Installation

Download an installer for your platform. [GitHub Releases](https://github.com/leychan/agent-loom/releases)

| Platform | Installation |
| --- | --- |
| Debian / Ubuntu (x86-64) | Download the `.deb` and install it with `sudo apt install ./agent-loom-0.2.4-linux-x86_64.deb`. |
| Other Linux distributions (x86-64) | Download the `.AppImage`, run `chmod +x agent-loom-0.2.4-linux-x86_64.AppImage`, and open it. |
| Arch Linux / Manjaro (x86-64) | Download the `.pkg.tar.zst` and install it with `sudo pacman -U ./agent-loom-0.2.4-1-x86_64.pkg.tar.zst`. |
| Windows (x64) | Run the NSIS `.exe` or the `.msi` installer. |
| macOS | Choose the `aarch64` DMG for Apple Silicon or the `x86_64` DMG for Intel, then drag Agent Loom into `/Applications`. If macOS blocks the ad-hoc signed app (without Apple notarization), check that it came from the official release and run `xattr -cr "/Applications/Agent Loom.app"`. See [Troubleshooting](#troubleshooting). |

On Arch Linux or Manjaro you can also install the AUR package with `pamac build agent-loom-bin` or `yay -S agent-loom-bin`.

## Supported agents and default paths

`~` is your home directory. On Windows, it usually resolves to `%USERPROFILE%`. You can override each rules file, Skills folder, and MCP path in **Settings**. The nine adapters added in v0.2 are disabled by default.

| Agent | Rules | Skills | MCP file and format |
| --- | --- | --- | --- |
| Claude Code | `~/.claude/CLAUDE.md` | `~/.claude/skills/` | `~/.claude.json` · JSON `mcpServers` |
| Codex CLI | `~/.codex/AGENTS.md` | `~/.codex/skills/` | `~/.codex/config.toml` · TOML `[mcp_servers.<name>]` |
| Gemini CLI | `~/.gemini/GEMINI.md` or the configured filename | `~/.agents/skills/` | `~/.gemini/settings.json` · JSON `mcpServers` |
| Antigravity | `~/.gemini/config/AGENTS.md` | `~/.gemini/config/skills/` | `~/.gemini/config/mcp_config.json` · JSON `mcpServers` |
| OpenCode | `<config-root>/opencode/AGENTS.md` | `<config-root>/opencode/skills/` | `<config-root>/opencode/opencode.jsonc` · JSONC `mcp.servers` |
| Cursor | `~/.cursor/AGENTS.md` | `~/.cursor/skills/` | `~/.cursor/mcp.json` · JSON `mcpServers` |
| Windsurf | `~/.codeium/windsurf/memories/global_rules.md` | `~/.codeium/windsurf/skills/` | `~/.codeium/windsurf/mcp_config.json` · JSON `mcpServers` |
| GitHub Copilot | `~/.copilot/copilot-instructions.md` | `~/.copilot/skills/` | `~/.copilot/mcp-config.json` · JSON `mcpServers` |
| Cline | `~/.cline/rules/agent-loom.md` | `~/.cline/skills/` | `~/.cline/data/settings/cline_mcp_settings.json` · JSON `mcpServers` |
| Kiro | `~/.kiro/steering/agent-loom.md` | `~/.kiro/skills/` | `~/.kiro/settings/mcp.json` · JSON `mcpServers` |
| Qwen Code | `~/.qwen/QWEN.md` or the configured filename | `~/.qwen/skills/` | `~/.qwen/settings.json` · JSON `mcpServers` |
| DeepSeek Harness | `~/.dsh/AGENTS.md` | `~/.dsh/skills/` | `~/.dsh/profiles/default/cordis.patch.yml` · Cordis YAML |
| ZCode | `~/.zcode/AGENTS.md` | `~/.zcode/skills/` | `~/.zcode/cli/config.json` · JSON/JSONC `mcp.servers` |
| Kimi Code CLI | `~/.kimi-code/AGENTS.md` | `~/.kimi-code/skills/` | `~/.kimi-code/mcp.json` · JSON `mcpServers` |

- **Gemini and Qwen.** A string in `context.fileName` sets the filename. For an array, Agent Loom prefers `AGENTS.md`, then the first valid name. Gemini also detects an existing `~/.gemini/AGENTS.md`. Qwen accepts the older top-level `contextFileName` setting.
- **Antigravity.** If `~/.gemini/antigravity/mcp_config.json` exists, it is an additional MCP target.
- **OpenCode.** The config root is `$XDG_CONFIG_HOME` on Linux and macOS when set, and `~/.config` otherwise. The Windows default is `%USERPROFILE%\.config`. Agent Loom also supports an existing `opencode.json` and the older flat `mcp` layout.
- **DeepSeek and Kimi.** `DSH_HOME` and `KIMI_CODE_HOME` can override the respective agent roots. A DeepSeek MCP override ending in `.json` or `.jsonc` uses `mcpServers`; YAML uses `@deepseek-ai/dsh-mcp-client` entries inside Cordis `insert` blocks. [DeepSeek Harness MCP reference](https://github.com/deepseek-ai/deepseek-harness/blob/master/packages/mcp/mcp-manager/README.md)
- **ZCode.** An existing top-level `mcpServers` object is also supported. Edits preserve hooks, plugin settings, and other unrelated fields.

## Quick start

1. Run the release binary or start from source with `pnpm install` followed by `pnpm tauri dev`. The Linux and macOS binary is normally at `src-tauri/target/release/agent-loom`. On Windows it has the `.exe` extension.
2. In **Settings**, enable the agents you want to manage. Check their detected status and paths before syncing.
3. In **Dashboard**, select **Scan & Import** to find existing rules, Skills, and MCP servers. Review the candidates, then import them into the library.
4. Edit the library and set the distribution switches. Use **Preview & Sync** to review file diffs and Skill operations, then confirm.

## Using Agent Loom

### Dashboard and sync preview

The Dashboard shows each agent’s detection status, rule path, and local and managed counts for Skills and MCP. It groups disabled agents separately. The sync preview lists pending file changes, Skill operations, conflicts, and warnings. If files or settings change after you open it, recalculate before confirming.

### Profiles

Use the sidebar’s profile switcher to save combinations of enabled agents and Skill and MCP distribution switches. A profile can also append extra rules. Switching profiles backs up the library configuration and opens a sync preview. Confirm the preview to apply the changes to agents.

### Rules

**Library Rules** keeps shared rules and per-agent additions in one place. Agent Loom combines the shared rules, the active profile’s additional rules, and the target agent’s own rules in that order. The page supports Markdown preview, merged output, and a diff against the local file.

**Local Files** edits a detected agent’s rules directly. Agent Loom backs up the file before saving. For a symlink, you can edit its target or replace the link with a standalone file. You can also copy the edited rules into the library.

### Skills Library

Import a Skill folder containing `SKILL.md`, or install from a Skill site, a direct `SKILL.md` URL, or a Git repository. The distribution matrix supports group selection and horizontal scrolling. Open a Skill to preview its Markdown and other text files. **Check for Updates** looks for newer well-known sources, Git fast-forwards, or newer local copies and backs up replaced Skills.

Sync can create per-Skill symlinks or maintain separate copies with content hashes. It skips conflicting unmanaged folders by default. The sync preview lets you review and explicitly replace those folders after backup.

### MCP Servers

Add or edit an MCP server using the form or raw JSON. The form supports local `stdio` commands and remote HTTP or SSE endpoints. Use **Import from Clipboard** to preview settings from supported JSON or MCP CLI commands. The matrix controls distribution. **Check** and **Check All Servers** report availability, response times, and tool lists where available.

MCP adapters edit managed entries in place. Codex uses TOML edits, JSON and JSONC adapters preserve surrounding fields, and DeepSeek Harness retains unrelated YAML plugins. The diff masks likely secrets by default. Inspect its changes before applying a plan.

### Import & Backups

- **Scan & Import** reads enabled, detected agents and groups duplicate Skills and MCP servers. Choose the versions and rule source you want in the central library.
- **Restore Backups** lists snapshots by time and affected path. Restoring creates a backup of the pre-restore state, so the restore can itself be undone.
- **WebDAV Sync** shares rules, MCP definitions, profile and distribution settings, theme, language, and a Skill manifest. Configure the WebDAV directory and credentials, then test the connection. You can encrypt bundles with a separate passphrase and remove MCP secret values from uploads. Pulls show a preview and can reinstall missing Skills with a known remote source. Skill files, agent path overrides, connection credentials, and backups stay on the original machine.

### Settings

Filter agents by **All**, **Enabled**, or **Detected**. Enable the agents to manage, edit individual path overrides, and choose Automatic, Symlink, or Managed Copy for Skills. You can also choose what happens when you close the window. On Linux, **Desktop Shortcut** can install, update, or remove an app menu entry.

### System tray

The tray menu shows or hides the main window, switches profiles, opens Sync Preview, and quits Agent Loom. Opening a second instance brings the existing window forward. With tray minimization enabled, closing the window hides it. Choose **Quit Agent Loom** in the tray to exit. On Linux, tray visibility depends on desktop AppIndicator support. [Tauri system tray documentation](https://v2.tauri.app/learn/system-tray/)

### Theme & language

In **Settings → Appearance & Preferences**, use **Theme** to choose **Follow System**, **Light**, or **Dark**. Use **Interface Language** to choose **Follow System**, **简体中文**, or **English**. Both preferences default to Follow System. The tray menu follows the selected language. The app saves both settings in `hub.json` and includes them in WebDAV bundles. Older bundles keep the local values for any missing preferences.

## Library layout

```text
~/.agent-loom/
├── hub.json                    # Agent paths and switches, profiles, preferences
├── rules/
│   ├── common.md               # Shared rules
│   └── overrides/<agent>.md    # Agent-specific rules
├── skills/<name>/              # SKILL.md and related files
├── mcp/servers.json            # MCP definitions and distribution
├── webdav.json                 # Local WebDAV connection settings
├── .webdav-skill-sources.json   # Sources known from the WebDAV manifest
├── state.json                  # Last sync and tracked MCP and Skill entries
└── backups/<backup-id>/
    ├── manifest.json           # Snapshot metadata and original paths
    └── files/                  # Backed-up content
```

`AGENT_LOOM_HOME` overrides the library location. Skills update checks may also use `.agents/.skill-lock.json` in the agent home to resolve well-known sources.

## Development and testing

The project uses Tauri 2, Rust, React, TypeScript, and pnpm. Linux builds require GTK 3, WebKitGTK 4.1, libsoup 3, and AppIndicator support. Install the prerequisites for your operating system. [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/)

```sh
pnpm install
pnpm tauri dev
pnpm build
(cd src-tauri && cargo test)
(cd src-tauri && cargo clippy --all-targets -- -D warnings)
pnpm tauri build --no-bundle
```

Rust tests use temporary directories and local test servers. Frontend pages are in `src/pages/`. The Tauri command bridge is in `src-tauri/src/commands.rs`, agent paths are in `src-tauri/src/adapters.rs`, and integration tests are in `src-tauri/tests/`.

### Isolated sandbox

Quit any running Agent Loom instance first so the next process reads the sandbox environment. This example creates separate directories for the library, agent home, and optional desktop menu entries.

```sh
loom_sandbox="$(mktemp -d)"
mkdir -p "$loom_sandbox/home/.claude" "$loom_sandbox/share"
printf '%s\n' '# Sandbox rules' > "$loom_sandbox/home/.claude/CLAUDE.md"

AGENT_LOOM_HOME="$loom_sandbox/loom" \
AGENT_LOOM_AGENT_HOME="$loom_sandbox/home" \
XDG_DATA_HOME="$loom_sandbox/share" \
pnpm tauri dev
```

The agent-home override replaces the default roots and bypasses `XDG_CONFIG_HOME`, `DSH_HOME`, and `KIMI_CODE_HOME`. Keep any custom paths and symlink targets inside the sandbox.

## Release

Push a `vX.Y.Z` tag that matches the versions in the package, Cargo, and Tauri manifests. GitHub Actions builds the Linux, Windows, macOS, and Arch packages, then publishes them together. To rebuild an existing tag, run the **Release Agent Loom** workflow with that tag.

After the release is public, the workflow uses `AUR_SSH_PRIVATE_KEY` to update `agent-loom-bin` on AUR. The key needs access to that package. Without the secret, the workflow skips the AUR update. The optional `AUR_USERNAME` and `AUR_EMAIL` repository variables override the workflow actor’s default identity.

For macOS Developer ID signing, set the `APPLE_CERTIFICATE` (Base64-encoded `.p12`) and `APPLE_CERTIFICATE_PASSWORD` secrets. Optionally set `APPLE_SIGNING_IDENTITY` to select the signing identity. With neither certificate secret set, the workflow uses free ad-hoc signing.

For Apple notarization, also configure either `APPLE_API_KEY` (the `.p8` private key as PEM text or Base64), `APPLE_API_KEY_ID`, and `APPLE_API_ISSUER`, or `APPLE_ID`, `APPLE_PASSWORD` (an app-specific password), and `APPLE_TEAM_ID`. If both sets are complete, the workflow uses the API key.

## Troubleshooting

### Why does macOS say “Agent Loom is damaged” or cannot be opened?

Free ad-hoc builds have a code signature and ship without Apple notarization. Browsers mark downloads with the `com.apple.quarantine` attribute, which can cause macOS to block the app on first launch.

Download the DMG from the official GitHub Releases page and drag Agent Loom into Applications. Check the signature in Terminal.

```bash
codesign --verify --deep --strict --verbose=2 "/Applications/Agent Loom.app"
```

Once you've confirmed the source and the signature check passes, clear the quarantine attribute and open Agent Loom again.

```bash
xattr -cr "/Applications/Agent Loom.app"
```

| Situation | What to check |
| --- | --- |
| An agent is undetected | Check its files in Settings and set path overrides if it uses a custom location. |
| The preview has expired | Recalculate the sync plan and review the new diff before confirming. |
| Disabling an agent leaves files in place | Disable individual Skill or MCP distributions while the agent is enabled, then review the removal in the preview. |
| Windows cannot create a symlink | Agent Loom falls back to a managed copy. You can also select Managed Copy in Settings. |
| A rule or Skill was overwritten | Use the backup ID in the sync result to locate the snapshot in Restore Backups. |
| An MCP server is reachable but lists zero tools | Reachability can be reported before the MCP handshake completes. Check the transport, endpoint, and headers. |
| A Skill is still missing after a WebDAV pull | Enable automatic installation for sources listed in the manifest, or import the original local folder. |
| The window is hidden and the tray icon is missing | Start Agent Loom again to bring the existing window forward. Check AppIndicator support on Linux. |

## License

Agent Loom is available under the [MIT License](./LICENSE).
