//! 核心数据模型：Agent 标识、hub.json 总配置、MCP 服务定义等。
//!
//! 这些结构体同时用于：
//! 1. 读写 `~/.agent-loom/` 下的真源文件（serde JSON）；
//! 2. 作为 Tauri 命令的参数 / 返回值传给前端（前端 TypeScript 类型在 `src/lib/types.ts` 中一一对应）。

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Deserializer, Serialize};

/// 内置支持的 AI Coding Agent。
///
/// 序列化为小写字符串（`"claude"`、`"codex"` ...），作为 hub.json / servers.json 中的键。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentId {
    Claude,
    Codex,
    Gemini,
    Antigravity,
    Opencode,
    Cursor,
    Windsurf,
    Copilot,
    Cline,
    Kiro,
    Qwen,
    Deepseek,
    Zcode,
    Kimi,
}

impl AgentId {
    /// 所有内置 Agent，顺序即界面展示顺序。
    pub const ALL: [AgentId; 14] = [
        AgentId::Claude,
        AgentId::Codex,
        AgentId::Gemini,
        AgentId::Antigravity,
        AgentId::Opencode,
        AgentId::Cursor,
        AgentId::Windsurf,
        AgentId::Copilot,
        AgentId::Cline,
        AgentId::Kiro,
        AgentId::Qwen,
        AgentId::Deepseek,
        AgentId::Zcode,
        AgentId::Kimi,
    ];

    /// 升级时只延续旧版五款 Agent 的默认启用状态。
    fn default_settings(self) -> AgentSettings {
        AgentSettings {
            enabled: matches!(
                self,
                Self::Claude | Self::Codex | Self::Gemini | Self::Antigravity | Self::Opencode
            ),
            ..AgentSettings::default()
        }
    }

    /// 机器可读 ID（与 serde 序列化一致）。
    pub fn as_str(self) -> &'static str {
        match self {
            AgentId::Claude => "claude",
            AgentId::Codex => "codex",
            AgentId::Gemini => "gemini",
            AgentId::Antigravity => "antigravity",
            AgentId::Opencode => "opencode",
            AgentId::Cursor => "cursor",
            AgentId::Windsurf => "windsurf",
            AgentId::Copilot => "copilot",
            AgentId::Cline => "cline",
            AgentId::Kiro => "kiro",
            AgentId::Qwen => "qwen",
            AgentId::Deepseek => "deepseek",
            AgentId::Zcode => "zcode",
            AgentId::Kimi => "kimi",
        }
    }

    /// 界面展示名称。
    pub fn display_name(self) -> &'static str {
        match self {
            AgentId::Claude => "Claude Code",
            AgentId::Codex => "Codex CLI",
            AgentId::Gemini => "Gemini CLI",
            AgentId::Antigravity => "Antigravity",
            AgentId::Opencode => "OpenCode",
            AgentId::Cursor => "Cursor",
            AgentId::Windsurf => "Windsurf",
            AgentId::Copilot => "GitHub Copilot",
            AgentId::Cline => "Cline",
            AgentId::Kiro => "Kiro",
            AgentId::Qwen => "Qwen Code",
            AgentId::Deepseek => "DeepSeek Harness",
            AgentId::Zcode => "ZCode",
            AgentId::Kimi => "Kimi Code CLI",
        }
    }

    /// 从字符串解析（大小写不敏感）。
    pub fn parse(s: &str) -> Option<AgentId> {
        AgentId::ALL
            .into_iter()
            .find(|a| a.as_str().eq_ignore_ascii_case(s.trim()))
    }
}

impl fmt::Display for AgentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

// ---------------------------------------------------------------------------
// hub.json
// ---------------------------------------------------------------------------

/// Skills 同步模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SkillSyncMode {
    /// 优先按单个 skill 子目录建软链接，失败（如 Windows 无软链权限）时自动降级为受管复制。
    #[default]
    Auto,
    /// 只使用软链接（失败时仍会降级复制，但会给出警告）。
    Symlink,
    /// 始终使用"受管目录复制 + 内容哈希清单"。
    Copy,
}

/// 界面外观偏好，默认随系统主题实时切换。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

/// 持久化的语言偏好及用于托盘的实际语言。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LanguageMode {
    #[default]
    System,
    #[serde(rename = "zh-CN")]
    ZhCn,
    En,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppLocale {
    #[serde(rename = "zh-CN")]
    ZhCn,
    #[serde(rename = "en")]
    En,
}

impl LanguageMode {
    /// 使用 POSIX 的优先顺序，略过空环境变量。
    pub fn resolve(self, browser_locale: Option<AppLocale>) -> AppLocale {
        match self {
            Self::ZhCn => AppLocale::ZhCn,
            Self::En => AppLocale::En,
            Self::System => browser_locale.unwrap_or_else(|| {
                let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
                    .into_iter()
                    .filter_map(|name| std::env::var(name).ok())
                    .find(|locale| !locale.trim().is_empty());
                AppLocale::from_system(locale.as_deref())
            }),
        }
    }
}

impl AppLocale {
    fn from_system(locale: Option<&str>) -> Self {
        if locale.is_some_and(|value| value.trim().to_ascii_lowercase().starts_with("zh")) {
            Self::ZhCn
        } else {
            Self::En
        }
    }
}

/// 单个 Agent 在 hub.json 中的设置：是否启用 + 路径覆盖。
///
/// 路径字段为空时使用平台默认路径（见 `paths.rs` / `adapters.rs`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentSettings {
    /// 是否参与同步。
    pub enabled: bool,
    /// 规则文件路径覆盖（如 `~/.claude/CLAUDE.md`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rules_path: Option<PathBuf>,
    /// Skills 目录路径覆盖。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skills_dir: Option<PathBuf>,
    /// 主 MCP 配置文件路径覆盖。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp_path: Option<PathBuf>,
}

impl Default for AgentSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            rules_path: None,
            skills_dir: None,
            mcp_path: None,
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_agents() -> BTreeMap<AgentId, AgentSettings> {
    AgentId::ALL.into_iter().map(|a| (a, a.default_settings())).collect()
}

/// 旧配置可能只有五款 Agent，在反序列化时补齐缺失项。
fn deserialize_agents<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<AgentId, AgentSettings>, D::Error> {
    let mut agents = default_agents();
    agents.extend(BTreeMap::<AgentId, AgentSettings>::deserialize(deserializer)?);
    Ok(agents)
}

/// `~/.agent-loom/hub.json`：总配置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HubConfig {
    /// 配置格式版本，便于后续迁移。
    pub version: u32,
    /// Skills 同步模式。
    pub skill_sync_mode: SkillSyncMode,
    #[serde(default)]
    pub theme: ThemeMode,
    #[serde(default)]
    pub language: LanguageMode,
    /// 各 Agent 的启用状态与路径覆盖。
    #[serde(deserialize_with = "deserialize_agents")]
    pub agents: BTreeMap<AgentId, AgentSettings>,
    /// Skills 分发矩阵：skill 名称 -> 启用该 skill 的 Agent 集合。
    pub skills: BTreeMap<String, BTreeSet<AgentId>>,
    #[serde(default)]
    pub profiles: BTreeMap<String, ProfilePreset>,
    #[serde(default)]
    pub active_profile: Option<String>,
    /// 本机窗口行为，不随 WebDAV 跨设备同步。
    #[serde(default = "default_true")]
    pub minimize_to_tray: bool,
}

impl Default for HubConfig {
    fn default() -> Self {
        Self {
            version: 1,
            skill_sync_mode: SkillSyncMode::Auto,
            theme: ThemeMode::System,
            language: LanguageMode::System,
            agents: default_agents(),
            skills: BTreeMap::new(),
            profiles: BTreeMap::new(),
            active_profile: None,
            minimize_to_tray: default_true(),
        }
    }
}

impl HubConfig {
    /// 获取某个 Agent 的设置（缺失时返回默认值）。
    pub fn agent(&self, id: AgentId) -> AgentSettings {
        self.agents.get(&id).cloned().unwrap_or_else(|| id.default_settings())
    }

    pub fn profile_rule(&self) -> Option<&str> {
        self.active_profile.as_ref()
            .and_then(|id| self.profiles.get(id))
            .and_then(|profile| profile.extra_rule.as_deref())
    }
}

/// 场景快照只记录开关和追加规则，路径与 MCP 命令定义继续由总库维护。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfilePreset {
    pub name: String,
    pub description: String,
    pub agents_enabled: BTreeMap<AgentId, bool>,
    pub skills: BTreeMap<String, BTreeSet<AgentId>>,
    pub mcp_agents: BTreeMap<String, BTreeSet<AgentId>>,
    pub extra_rule: Option<String>,
}

// ---------------------------------------------------------------------------
// MCP
// ---------------------------------------------------------------------------

/// MCP 传输形态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum McpTransport {
    /// 本地进程：command / args / env
    #[default]
    Stdio,
    /// Streamable HTTP：url / headers
    Http,
    /// Server-Sent Events：url / headers
    Sse,
}

/// 与具体 Agent 无关的"标准化" MCP 服务定义。
///
/// 各适配器负责在它与 Agent 私有格式之间做映射（见 `mcp_formats.rs`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct McpServer {
    pub transport: McpTransport,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
}

impl McpServer {
    /// 是否为远程（http / sse）服务。
    pub fn is_remote(&self) -> bool {
        matches!(self.transport, McpTransport::Http | McpTransport::Sse)
    }
}

/// servers.json 中的一条记录：服务定义 + 分发到哪些 Agent。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct McpEntry {
    #[serde(flatten)]
    pub server: McpServer,
    /// 启用该服务的 Agent 集合（开关矩阵的一行）。
    #[serde(default)]
    pub agents: BTreeSet<AgentId>,
}

/// `~/.agent-loom/mcp/servers.json`：统一 MCP 服务清单 + 开关矩阵。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpCatalog {
    pub version: u32,
    pub servers: BTreeMap<String, McpEntry>,
}

impl Default for McpCatalog {
    fn default() -> Self {
        Self {
            version: 1,
            servers: BTreeMap::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AppLocale, HubConfig, LanguageMode};

    #[test]
    fn tray_locale_resolves_chinese_and_browser_precedence() {
        assert_eq!(AppLocale::from_system(Some("zh_CN.UTF-8")), AppLocale::ZhCn);
        assert_eq!(AppLocale::from_system(Some("EN_US.UTF-8")), AppLocale::En);
        assert_eq!(AppLocale::from_system(None), AppLocale::En);
        assert_eq!(LanguageMode::System.resolve(Some(AppLocale::En)), AppLocale::En);
        assert_eq!(LanguageMode::ZhCn.resolve(Some(AppLocale::En)), AppLocale::ZhCn);
        assert_eq!(LanguageMode::En.resolve(Some(AppLocale::ZhCn)), AppLocale::En);
    }

    #[test]
    fn tray_minimization_defaults_on_for_new_and_legacy_hubs() {
        assert!(HubConfig::default().minimize_to_tray);
        let legacy: HubConfig = serde_json::from_str(r#"{"version":1,"agents":{},"skills":{}}"#).unwrap();
        assert!(legacy.minimize_to_tray);
    }

    #[test]
    fn explicitly_disabling_tray_minimization_survives_serialization() {
        let hub: HubConfig = serde_json::from_str(r#"{"minimize_to_tray":false}"#).unwrap();
        assert!(!hub.minimize_to_tray);
        assert_eq!(serde_json::to_value(hub).unwrap()["minimize_to_tray"], false);
    }
}
