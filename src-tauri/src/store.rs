//! 真源目录（`~/.agent-loom/`）读写。
//!
//! 目录结构：
//! ```text
//! ~/.agent-loom/
//! ├── hub.json                 # 总配置：各 Agent 启用状态、路径覆盖、同步模式、Skills 矩阵
//! ├── rules/common.md          # 公共规则
//! ├── rules/overrides/<id>.md  # 各 Agent 专属补充（可选）
//! ├── skills/<name>/SKILL.md   # Skills 真源
//! ├── mcp/servers.json         # MCP 服务清单 + 开关矩阵
//! ├── state.json               # 同步状态：托管过的 MCP 名称、Skill 软链 / 副本哈希清单
//! └── backups/<id>/            # 同步前快照 + manifest.json
//! ```
//! 全部是透明的纯文本文件，用户可以直接用编辑器或 git 管理。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::error::{LoomError, LoomResult};
use crate::fsutil::{read_text_opt, remove_path, write_text_atomic};
use crate::model::{AgentId, HubConfig, McpCatalog};
use crate::paths::LoomContext;

/// 确保真源目录结构存在（缺失的文件写入默认内容，已有文件不动）。
pub fn ensure_layout(ctx: &LoomContext) -> LoomResult<()> {
    for d in [
        ctx.loom_home.clone(),
        ctx.rules_dir(),
        ctx.overrides_dir(),
        ctx.skills_dir(),
        ctx.loom_home.join("mcp"),
        ctx.backups_dir(),
    ] {
        fs::create_dir_all(&d).map_err(LoomError::io(&d))?;
    }
    if !ctx.hub_file().exists() {
        save_hub(ctx, &HubConfig::default())?;
    }
    if !ctx.common_rule_file().exists() {
        write_text_atomic(&ctx.common_rule_file(), "")?;
    }
    if !ctx.mcp_file().exists() {
        save_catalog(ctx, &McpCatalog::default())?;
    }
    Ok(())
}

/// 真源目录是否已初始化（存在 hub.json）。
pub fn is_initialized(ctx: &LoomContext) -> bool {
    ctx.hub_file().exists()
}

fn load_json<T: DeserializeOwned + Default>(path: &std::path::Path) -> LoomResult<T> {
    match read_text_opt(path)? {
        None => Ok(T::default()),
        Some(t) if t.trim().is_empty() => Ok(T::default()),
        Some(t) => serde_json::from_str(&t).map_err(|e| LoomError::json(path, e)),
    }
}

fn save_json<T: Serialize>(path: &std::path::Path, value: &T) -> LoomResult<()> {
    let mut s = serde_json::to_string_pretty(value).map_err(|e| LoomError::json(path, e))?;
    s.push('\n');
    write_text_atomic(path, &s)
}

// ---------------- hub.json ----------------

pub fn load_hub(ctx: &LoomContext) -> LoomResult<HubConfig> {
    load_json(&ctx.hub_file())
}

pub fn save_hub(ctx: &LoomContext, hub: &HubConfig) -> LoomResult<()> {
    save_json(&ctx.hub_file(), hub)
}

// ---------------- rules ----------------

pub fn load_common_rule(ctx: &LoomContext) -> LoomResult<String> {
    Ok(read_text_opt(&ctx.common_rule_file())?.unwrap_or_default())
}

pub fn save_common_rule(ctx: &LoomContext, content: &str) -> LoomResult<()> {
    write_text_atomic(&ctx.common_rule_file(), content)
}

pub fn override_file(ctx: &LoomContext, agent: AgentId) -> std::path::PathBuf {
    ctx.overrides_dir().join(format!("{}.md", agent.as_str()))
}

pub fn load_override(ctx: &LoomContext, agent: AgentId) -> LoomResult<Option<String>> {
    Ok(read_text_opt(&override_file(ctx, agent))?.filter(|s| !s.trim().is_empty()))
}

/// 保存专属补充；内容为空时删除文件（表示"无专属补充"）。
pub fn save_override(ctx: &LoomContext, agent: AgentId, content: &str) -> LoomResult<()> {
    let p = override_file(ctx, agent);
    if content.trim().is_empty() {
        remove_path(&p)
    } else {
        write_text_atomic(&p, content)
    }
}

/// 读取全部专属补充。
pub fn load_overrides(ctx: &LoomContext) -> LoomResult<BTreeMap<AgentId, String>> {
    let mut out = BTreeMap::new();
    for a in AgentId::ALL {
        if let Some(t) = load_override(ctx, a)? {
            out.insert(a, t);
        }
    }
    Ok(out)
}

// ---------------- mcp/servers.json ----------------

pub fn load_catalog(ctx: &LoomContext) -> LoomResult<McpCatalog> {
    load_json(&ctx.mcp_file())
}

pub fn save_catalog(ctx: &LoomContext, catalog: &McpCatalog) -> LoomResult<()> {
    for name in catalog.servers.keys() {
        if name.trim().is_empty() {
            return Err(LoomError::Invalid("MCP 服务名称不能为空".into()));
        }
    }
    save_json(&ctx.mcp_file(), catalog)
}

// ---------------- state.json ----------------

/// Skill 在某个 Agent 目录中的托管方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ManagedMode {
    Symlink,
    Copy,
}

/// 一个被托管的 Skill 条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedSkill {
    pub mode: ManagedMode,
    /// 受管复制模式下，写入时的目录内容哈希（manifest）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
}

/// 同步状态：记录"本工具写过什么"，用于安全清理（只删自己托管的东西）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LoomState {
    /// MCP 配置文件绝对路径 -> 本工具写入过的服务名称
    pub mcp: BTreeMap<String, BTreeSet<String>>,
    /// Skills 目录绝对路径 -> skill 名称 -> 托管方式
    pub skill_dirs: BTreeMap<String, BTreeMap<String, ManagedSkill>>,
    /// 最近一次同步时间
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_sync: Option<String>,
}

pub fn load_state(ctx: &LoomContext) -> LoomResult<LoomState> {
    load_json(&ctx.state_file())
}

pub fn save_state(ctx: &LoomContext, state: &LoomState) -> LoomResult<()> {
    save_json(&ctx.state_file(), state)
}

/// GUI 和 CLI 共同持有此进程间锁，文件句柄关闭时自动解锁。
pub(crate) fn lock_writes(ctx: &LoomContext) -> LoomResult<fs::File> {
    fs::create_dir_all(&ctx.loom_home).map_err(LoomError::io(&ctx.loom_home))?;
    let path = ctx.loom_home.join(".write.lock");
    let file = fs::OpenOptions::new().create(true).truncate(false).read(true).write(true)
        .open(&path).map_err(LoomError::io(&path))?;
    fs2::FileExt::try_lock_exclusive(&file)
        .map_err(|_| LoomError::Conflict("另一个操作正在写入，请稍后重试".into()))?;
    Ok(file)
}
