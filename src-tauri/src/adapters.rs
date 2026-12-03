//! Agent 适配器。
//!
//! 每个 Agent 通过实现 [`AgentAdapter`] trait 描述三件事：
//! 1. **规则文件**放在哪（如 `~/.claude/CLAUDE.md`）；
//! 2. **Skills 目录**在哪（如 `~/.claude/skills/`）；
//! 3. **MCP 配置**写到哪些文件、用什么格式（见 [`McpFormat`]）。
//!
//! 以后要支持新的 Agent，只需新增一个实现该 trait 的结构体，并加入 [`all_adapters`]。
//! 用户在 hub.json 中写的路径覆盖会优先于适配器的默认路径（见 [`AgentAdapter::resolve`]）。

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

use crate::fsutil::read_text_opt;
use crate::jsonc;
use crate::mcp_formats::McpFormat;
use crate::model::{AgentId, AgentSettings};
use crate::paths::LoomContext;

/// 一个 MCP 配置写入目标。
#[derive(Debug, Clone, Serialize)]
pub struct McpTarget {
    pub path: PathBuf,
    pub format: McpFormat,
    /// 可选目标：只有文件已存在时才同步（例如 `~/.gemini/antigravity/mcp_config.json`）
    pub optional: bool,
}

/// 解析后的 Agent 实际路径（已应用 hub.json 覆盖）。
#[derive(Debug, Clone, Serialize)]
pub struct AgentPaths {
    pub agent: AgentId,
    /// 用于判断"本机是否安装了该 Agent"的标志路径（任一存在即视为检测到）
    pub detect_paths: Vec<PathBuf>,
    pub rules: PathBuf,
    pub skills: PathBuf,
    pub mcp: Vec<McpTarget>,
}

impl AgentPaths {
    /// 本机是否检测到该 Agent。
    pub fn detected(&self) -> bool {
        self.detect_paths.iter().any(|p| p.exists())
    }
}

/// Agent 适配器 trait：描述某个 Agent 的配置文件布局。
pub trait AgentAdapter: Send + Sync {
    /// Agent 标识。
    fn id(&self) -> AgentId;

    /// 默认规则文件路径。
    fn default_rules_path(&self, ctx: &LoomContext) -> PathBuf;

    /// 默认 Skills 目录。
    fn default_skills_dir(&self, ctx: &LoomContext) -> PathBuf;

    /// 默认主 MCP 配置文件（路径 + 格式）。
    fn default_mcp(&self, ctx: &LoomContext) -> (PathBuf, McpFormat);

    /// 通常沿用默认格式，少数 Agent 根据覆盖路径选择格式。
    fn mcp_format(&self, _path: &Path, default: McpFormat) -> McpFormat {
        default
    }

    /// 额外的可选 MCP 目标（默认无）。
    fn extra_mcp_targets(&self, _ctx: &LoomContext) -> Vec<McpTarget> {
        Vec::new()
    }

    /// 检测标志路径。
    fn detect_paths(&self, ctx: &LoomContext) -> Vec<PathBuf>;

    /// 合并 hub.json 中的路径覆盖，得到最终路径。
    fn resolve(&self, ctx: &LoomContext, settings: &AgentSettings) -> AgentPaths {
        let rules = settings
            .rules_path
            .as_ref()
            .map(|p| ctx.expand(p))
            .unwrap_or_else(|| self.default_rules_path(ctx));
        let skills = settings
            .skills_dir
            .as_ref()
            .map(|p| ctx.expand(p))
            .unwrap_or_else(|| self.default_skills_dir(ctx));
        let (default_mcp, format) = self.default_mcp(ctx);
        let main_mcp = settings
            .mcp_path
            .as_ref()
            .map(|p| ctx.expand(p))
            .unwrap_or(default_mcp);
        let mut mcp = vec![McpTarget {
            format: self.mcp_format(&main_mcp, format),
            path: main_mcp,
            optional: false,
        }];
        mcp.extend(self.extra_mcp_targets(ctx));
        let mut detect_paths = self.detect_paths(ctx);
        // 自定义配置已存在时，即使默认目录不存在，也可识别并同步。
        detect_paths.extend(
            [&settings.rules_path, &settings.skills_dir, &settings.mcp_path]
                .into_iter()
                .flatten()
                .map(|path| ctx.expand(path)),
        );
        AgentPaths {
            agent: self.id(),
            detect_paths,
            rules,
            skills,
            mcp,
        }
    }
}

// ---------------------------------------------------------------------------
// Claude Code
// ---------------------------------------------------------------------------

/// Claude Code：`~/.claude/CLAUDE.md`、`~/.claude/skills/`、`~/.claude.json#mcpServers`
pub struct ClaudeAdapter;

impl AgentAdapter for ClaudeAdapter {
    fn id(&self) -> AgentId {
        AgentId::Claude
    }
    fn default_rules_path(&self, ctx: &LoomContext) -> PathBuf {
        ctx.agent_home.join(".claude").join("CLAUDE.md")
    }
    fn default_skills_dir(&self, ctx: &LoomContext) -> PathBuf {
        ctx.agent_home.join(".claude").join("skills")
    }
    fn default_mcp(&self, ctx: &LoomContext) -> (PathBuf, McpFormat) {
        (ctx.agent_home.join(".claude.json"), McpFormat::ClaudeJson)
    }
    fn detect_paths(&self, ctx: &LoomContext) -> Vec<PathBuf> {
        vec![ctx.agent_home.join(".claude"), ctx.agent_home.join(".claude.json")]
    }
}

// ---------------------------------------------------------------------------
// Codex CLI
// ---------------------------------------------------------------------------

/// Codex CLI：`~/.codex/AGENTS.md`、`~/.codex/skills/`、`~/.codex/config.toml#[mcp_servers.*]`
pub struct CodexAdapter;

impl AgentAdapter for CodexAdapter {
    fn id(&self) -> AgentId {
        AgentId::Codex
    }
    fn default_rules_path(&self, ctx: &LoomContext) -> PathBuf {
        ctx.agent_home.join(".codex").join("AGENTS.md")
    }
    fn default_skills_dir(&self, ctx: &LoomContext) -> PathBuf {
        ctx.agent_home.join(".codex").join("skills")
    }
    fn default_mcp(&self, ctx: &LoomContext) -> (PathBuf, McpFormat) {
        (ctx.agent_home.join(".codex").join("config.toml"), McpFormat::CodexToml)
    }
    fn detect_paths(&self, ctx: &LoomContext) -> Vec<PathBuf> {
        vec![ctx.agent_home.join(".codex")]
    }
}

// ---------------------------------------------------------------------------
// Gemini CLI
// ---------------------------------------------------------------------------

/// Gemini CLI：规则文件名取决于 `settings.json` 的 `context.fileName`；
/// Skills 默认 `~/.agents/skills/`；MCP 写入 `settings.json#mcpServers`。
pub struct GeminiAdapter;

/// 多个规则文件名优先采用 AGENTS.md，否则选择第一个有效名称。
fn context_filename(value: &Value) -> Option<&str> {
    match value {
        Value::String(name) => Some(name.trim()).filter(|name| !name.is_empty()),
        Value::Array(items) => {
            let mut names = items.iter().filter_map(Value::as_str).map(str::trim).filter(|name| !name.is_empty());
            let first = names.next()?;
            if first == "AGENTS.md" || names.any(|name| name == "AGENTS.md") {
                Some("AGENTS.md")
            } else {
                Some(first)
            }
        }
        _ => None,
    }
}

fn configured_rules_file(settings_path: &Path, keys: &[&str]) -> Option<PathBuf> {
    let text = read_text_opt(settings_path).ok()??;
    let settings = jsonc::parse(&text).ok()?;
    let name = keys.iter().filter_map(|key| settings.pointer(key)).find_map(context_filename)?;
    Some(settings_path.parent()?.join(name))
}

impl GeminiAdapter {
    /// 规则文件解析顺序：
    /// 1. `settings.json` 中 `context.fileName`（字符串，或数组中优先 `AGENTS.md`，否则取第一个）；
    /// 2. 未配置时：若 `~/.gemini/AGENTS.md` 已存在则用它；
    /// 3. 否则回落到 Gemini 默认的 `GEMINI.md`。
    pub fn resolve_rules_file(ctx: &LoomContext) -> PathBuf {
        let dir = ctx.agent_home.join(".gemini");
        if let Some(path) = configured_rules_file(&dir.join("settings.json"), &["/context/fileName"]) {
            return path;
        }
        if dir.join("AGENTS.md").exists() {
            dir.join("AGENTS.md")
        } else {
            dir.join("GEMINI.md")
        }
    }
}

impl AgentAdapter for GeminiAdapter {
    fn id(&self) -> AgentId {
        AgentId::Gemini
    }
    fn default_rules_path(&self, ctx: &LoomContext) -> PathBuf {
        Self::resolve_rules_file(ctx)
    }
    fn default_skills_dir(&self, ctx: &LoomContext) -> PathBuf {
        ctx.agent_home.join(".agents").join("skills")
    }
    fn default_mcp(&self, ctx: &LoomContext) -> (PathBuf, McpFormat) {
        (ctx.agent_home.join(".gemini").join("settings.json"), McpFormat::GeminiJson)
    }
    fn detect_paths(&self, ctx: &LoomContext) -> Vec<PathBuf> {
        let d = ctx.agent_home.join(".gemini");
        vec![d.join("settings.json"), d.join("GEMINI.md"), d.join("AGENTS.md")]
    }
}

// ---------------------------------------------------------------------------
// Antigravity
// ---------------------------------------------------------------------------

/// Antigravity：`~/.gemini/config/AGENTS.md`、`~/.gemini/config/skills/`、
/// `~/.gemini/config/mcp_config.json`（若 `~/.gemini/antigravity/mcp_config.json` 存在则一并同步）。
pub struct AntigravityAdapter;

impl AgentAdapter for AntigravityAdapter {
    fn id(&self) -> AgentId {
        AgentId::Antigravity
    }
    fn default_rules_path(&self, ctx: &LoomContext) -> PathBuf {
        ctx.agent_home.join(".gemini").join("config").join("AGENTS.md")
    }
    fn default_skills_dir(&self, ctx: &LoomContext) -> PathBuf {
        ctx.agent_home.join(".gemini").join("config").join("skills")
    }
    fn default_mcp(&self, ctx: &LoomContext) -> (PathBuf, McpFormat) {
        (
            ctx.agent_home.join(".gemini").join("config").join("mcp_config.json"),
            McpFormat::AntigravityJson,
        )
    }
    fn extra_mcp_targets(&self, ctx: &LoomContext) -> Vec<McpTarget> {
        vec![McpTarget {
            path: ctx.agent_home.join(".gemini").join("antigravity").join("mcp_config.json"),
            format: McpFormat::AntigravityJson,
            optional: true,
        }]
    }
    fn detect_paths(&self, ctx: &LoomContext) -> Vec<PathBuf> {
        let d = ctx.agent_home.join(".gemini");
        vec![d.join("config"), d.join("antigravity")]
    }
}

// ---------------------------------------------------------------------------
// OpenCode
// ---------------------------------------------------------------------------

/// OpenCode：`~/.config/opencode/AGENTS.md`、`~/.config/opencode/skills/`、
/// `~/.config/opencode/opencode.jsonc`（不存在时兼容 `opencode.json`）。
pub struct OpencodeAdapter;

impl OpencodeAdapter {
    fn dir(ctx: &LoomContext) -> PathBuf {
        ctx.config_root().join("opencode")
    }
}

impl AgentAdapter for OpencodeAdapter {
    fn id(&self) -> AgentId {
        AgentId::Opencode
    }
    fn default_rules_path(&self, ctx: &LoomContext) -> PathBuf {
        Self::dir(ctx).join("AGENTS.md")
    }
    fn default_skills_dir(&self, ctx: &LoomContext) -> PathBuf {
        Self::dir(ctx).join("skills")
    }
    fn default_mcp(&self, ctx: &LoomContext) -> (PathBuf, McpFormat) {
        let d = Self::dir(ctx);
        let jsonc = d.join("opencode.jsonc");
        let json = d.join("opencode.json");
        let path = if !jsonc.exists() && json.exists() { json } else { jsonc };
        (path, McpFormat::OpencodeJsonc)
    }
    fn detect_paths(&self, ctx: &LoomContext) -> Vec<PathBuf> {
        vec![Self::dir(ctx)]
    }
}

/// 新增 Agent 均从用户主目录解析，Path::join 负责各平台的路径分隔符。
struct HomeJsonAdapter {
    id: AgentId,
    root: &'static str,
    rules: &'static str,
    mcp: &'static str,
    format: McpFormat,
}

impl HomeJsonAdapter {
    fn new(id: AgentId, root: &'static str, rules: &'static str, mcp: &'static str, format: McpFormat) -> Self {
        Self { id, root, rules, mcp, format }
    }

    fn root_dir(&self, ctx: &LoomContext) -> PathBuf {
        let home_env = match self.id {
            AgentId::Deepseek => Some("DSH_HOME"),
            AgentId::Kimi => Some("KIMI_CODE_HOME"),
            _ => None,
        };
        ctx.agent_root(self.root, home_env)
    }
}

impl AgentAdapter for HomeJsonAdapter {
    fn id(&self) -> AgentId {
        self.id
    }

    fn default_rules_path(&self, ctx: &LoomContext) -> PathBuf {
        let root = self.root_dir(ctx);
        if self.id == AgentId::Qwen {
            // Qwen 新版使用嵌套字段，旧版使用顶层字段。路径覆盖仍由 resolve 优先处理。
            if let Some(path) = configured_rules_file(
                &root.join(self.mcp),
                &["/context/fileName", "/contextFileName"],
            ) {
                return path;
            }
        }
        root.join(self.rules)
    }

    fn default_skills_dir(&self, ctx: &LoomContext) -> PathBuf {
        self.root_dir(ctx).join("skills")
    }

    fn default_mcp(&self, ctx: &LoomContext) -> (PathBuf, McpFormat) {
        (self.root_dir(ctx).join(self.mcp), self.format)
    }

    fn mcp_format(&self, path: &Path, default: McpFormat) -> McpFormat {
        let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or_default();
        if self.id == AgentId::Deepseek
            && (extension.eq_ignore_ascii_case("json") || extension.eq_ignore_ascii_case("jsonc"))
        {
            return McpFormat::ClaudeJson;
        }
        default
    }

    fn detect_paths(&self, ctx: &LoomContext) -> Vec<PathBuf> {
        vec![self.root_dir(ctx)]
    }
}

// ---------------------------------------------------------------------------
// 注册表
// ---------------------------------------------------------------------------

/// 获取指定 Agent 的适配器。
pub fn adapter(id: AgentId) -> Box<dyn AgentAdapter> {
    match id {
        AgentId::Claude => Box::new(ClaudeAdapter),
        AgentId::Codex => Box::new(CodexAdapter),
        AgentId::Gemini => Box::new(GeminiAdapter),
        AgentId::Antigravity => Box::new(AntigravityAdapter),
        AgentId::Opencode => Box::new(OpencodeAdapter),
        AgentId::Cursor => Box::new(HomeJsonAdapter::new(id, ".cursor", "AGENTS.md", "mcp.json", McpFormat::UrlJson)),
        AgentId::Windsurf => Box::new(HomeJsonAdapter::new(id, ".codeium/windsurf", "memories/global_rules.md", "mcp_config.json", McpFormat::AntigravityJson)),
        AgentId::Copilot => Box::new(HomeJsonAdapter::new(id, ".copilot", "copilot-instructions.md", "mcp-config.json", McpFormat::CopilotJson)),
        AgentId::Cline => Box::new(HomeJsonAdapter::new(id, ".cline", "rules/agent-loom.md", "data/settings/cline_mcp_settings.json", McpFormat::ClineJson)),
        AgentId::Kiro => Box::new(HomeJsonAdapter::new(id, ".kiro", "steering/agent-loom.md", "settings/mcp.json", McpFormat::UrlJson)),
        AgentId::Qwen => Box::new(HomeJsonAdapter::new(id, ".qwen", "QWEN.md", "settings.json", McpFormat::GeminiJson)),
        AgentId::Deepseek => Box::new(HomeJsonAdapter::new(
            id, ".dsh", "AGENTS.md", "profiles/default/cordis.patch.yml", McpFormat::DeepseekYaml,
        )),
        AgentId::Zcode => Box::new(HomeJsonAdapter::new(
            id, ".zcode", "AGENTS.md", "cli/config.json", McpFormat::ZcodeJson,
        )),
        AgentId::Kimi => Box::new(HomeJsonAdapter::new(
            id, ".kimi-code", "AGENTS.md", "mcp.json", McpFormat::ClaudeJson,
        )),
    }
}

/// 全部内置适配器（顺序与 [`AgentId::ALL`] 一致）。
pub fn all_adapters() -> Vec<Box<dyn AgentAdapter>> {
    AgentId::ALL.into_iter().map(adapter).collect()
}

/// 便捷函数：解析某个 Agent 的最终路径。
pub fn resolve_paths(ctx: &LoomContext, id: AgentId, settings: &AgentSettings) -> AgentPaths {
    adapter(id).resolve(ctx, settings)
}
