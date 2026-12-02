//! 本机规则文件直编：直接读取 / 保存某个 Agent 的规则文件（如 `~/.claude/CLAUDE.md`）。
//!
//! 与"总库规则 → 同步"流程不同，这里绕过真源目录，直接操作 Agent 的本机文件，适合：
//! - 临时修改某个 Agent 的规则；
//! - 查看 / 修复软链接布局（例如 `~/.gemini/AGENTS.md -> ~/.codex/AGENTS.md`）。
//!
//! 安全约束：
//! - 每次保存前都通过 [`crate::backup`] 自动创建带时间戳的快照，可在「导入与备份」页一键回滚；
//! - 已在 hub.json 中停用的 Agent 只允许读取，拒绝写入；
//! - 默认沿用原子写入（保留权限、跟随软链写入真实目标）；
//!   选择"断开软链"时，先删除软链接本身，再以独立普通文件写入（真实目标文件保持不变）。

use std::path::PathBuf;

use serde::Serialize;

use crate::adapters::resolve_paths;
use crate::backup::{create_backup, BackupTarget};
use crate::error::{LoomError, LoomResult};
use crate::fsutil::{is_symlink, read_link_abs, read_text_opt, remove_path, write_text_atomic};
use crate::model::AgentId;
use crate::paths::LoomContext;
use crate::store;

/// 本机规则文件的当前状态（返回给前端，字段使用 camelCase）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalRuleInfo {
    pub agent: AgentId,
    pub display_name: String,
    /// 解析后的绝对路径（已应用 hub.json 路径覆盖）
    pub path: PathBuf,
    /// 便于展示的 `~/...` 路径
    pub display_path: String,
    /// 文件（或软链接指向的目标）是否存在且可读
    pub exists: bool,
    /// 路径本身是否为软链接
    pub is_symlink: bool,
    /// 软链接指向的目标（绝对路径）
    pub symlink_target: Option<PathBuf>,
    /// 软链接目标的展示路径
    pub symlink_target_display: Option<String>,
    /// 当前内容（不存在时为空字符串）
    pub content: String,
    /// 该 Agent 是否在 hub.json 中启用
    pub enabled: bool,
    /// 本机是否检测到该 Agent
    pub detected: bool,
}

/// 保存结果。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveLocalRuleReport {
    /// 保存前自动创建的备份 ID
    pub backup_id: String,
    pub display_path: String,
    /// 本次是否断开了软链接
    pub unlinked: bool,
}

/// 读取某个 Agent 的本机规则文件（只读，不会创建任何文件）。
pub fn read_agent_local_rule(ctx: &LoomContext, agent: AgentId) -> LoomResult<LocalRuleInfo> {
    let hub = store::load_hub(ctx)?;
    let settings = hub.agent(agent);
    let paths = resolve_paths(ctx, agent, &settings);
    let path = paths.rules.clone();
    let link = is_symlink(&path);
    let target = if link { read_link_abs(&path) } else { None };
    let content = read_text_opt(&path)?;
    Ok(LocalRuleInfo {
        agent,
        display_name: agent.display_name().to_string(),
        display_path: ctx.display(&path),
        exists: content.is_some(),
        is_symlink: link,
        symlink_target_display: target.as_ref().map(|t| ctx.display(t)),
        symlink_target: target,
        content: content.unwrap_or_default(),
        enabled: settings.enabled,
        detected: paths.detected(),
        path,
    })
}

/// 直接保存某个 Agent 的本机规则文件（保存前自动备份）。
///
/// - `unlink_symlink == true` 且目标为软链接：备份软链接本身 → 删除软链接 → 写入独立普通文件；
/// - 否则：备份文件内容 → 原子写入（若为软链接则写入其真实目标）。
pub fn save_agent_local_rule(
    ctx: &LoomContext,
    agent: AgentId,
    content: &str,
    unlink_symlink: bool,
) -> LoomResult<SaveLocalRuleReport> {
    let hub = store::load_hub(ctx)?;
    let settings = hub.agent(agent);
    if !settings.enabled {
        return Err(LoomError::Invalid(format!(
            "{} 已在设置中停用，不允许写入其本机文件；请先在「设置」页启用",
            agent.display_name()
        )));
    }
    let path = resolve_paths(ctx, agent, &settings).rules;
    let display = ctx.display(&path);
    let unlink = unlink_symlink && is_symlink(&path);
    let label = format!("{} · 本机规则直编", agent.display_name());

    // 1. 备份：断开软链时备份"软链接本身"（回滚可恢复链接），否则备份文件内容
    let target = if unlink {
        BackupTarget::entry(&path, label)
    } else {
        BackupTarget::file(&path, label)
    };
    let backup = create_backup(ctx, &format!("本机规则直编前自动备份（{}）", agent.display_name()), &[target])?;

    // 2. 写入（write_text_atomic 会自动创建父目录）
    if unlink {
        remove_path(&path)?;
    }
    write_text_atomic(&path, content)?;

    Ok(SaveLocalRuleReport {
        backup_id: backup.id,
        display_path: display,
        unlinked: unlink,
    })
}
