//! 场景切换只改总库中的开关快照，由同步预览决定是否写入各 Agent。

use serde::Serialize;

use crate::backup::{create_backup, restore_backup, BackupTarget};
use crate::error::{LoomError, LoomResult};
use crate::model::{AgentId, ProfilePreset};
use crate::paths::LoomContext;
use crate::store;

pub fn save_profile(
    ctx: &LoomContext,
    id: &str,
    name: String,
    description: String,
    extra_rule: Option<String>,
    capture_current: bool,
    personal_template: bool,
) -> LoomResult<ProfilePreset> {
    let name = name.trim();
    if name.is_empty()
        || id.is_empty()
        || id.len() > 100
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(LoomError::Invalid("场景名称或标识无效".into()));
    }
    let mut hub = store::load_hub(ctx)?;
    let mut preset = hub.profiles.get(id).cloned().unwrap_or_default();
    if capture_current || personal_template {
        let catalog = store::load_catalog(ctx)?;
        preset.agents_enabled = AgentId::ALL
            .into_iter()
            .map(|a| (a, hub.agent(a).enabled))
            .collect();
        preset.skills = hub.skills.clone();
        preset.mcp_agents = catalog
            .servers
            .into_iter()
            .map(|(name, entry)| (name, entry.agents))
            .collect();
        if personal_template {
            // 保留当前通用工具及 Agent，关闭已知的飞书业务分发。
            preset.skills.retain(|name, _| !business_tool(name));
            preset.mcp_agents.retain(|name, _| !business_tool(name));
        }
    } else if !hub.profiles.contains_key(id) {
        preset.agents_enabled = AgentId::ALL
            .into_iter()
            .map(|a| (a, hub.agent(a).enabled))
            .collect();
    }
    preset.name = name.to_owned();
    preset.description = description.trim().to_owned();
    preset.extra_rule = extra_rule.filter(|rule| !rule.trim().is_empty());
    hub.profiles.insert(id.to_owned(), preset.clone());
    store::save_hub(ctx, &hub)?;
    Ok(preset)
}

fn business_tool(name: &str) -> bool {
    let prefix = name.split('-').next().unwrap_or_default();
    prefix.eq_ignore_ascii_case("lark") || prefix.eq_ignore_ascii_case("feishu")
}

pub fn delete_profile(ctx: &LoomContext, id: &str) -> LoomResult<()> {
    let mut hub = store::load_hub(ctx)?;
    hub.profiles
        .remove(id)
        .ok_or_else(|| LoomError::NotFound(format!("场景 {id}")))?;
    if hub.active_profile.as_deref() == Some(id) {
        hub.active_profile = None;
    }
    store::save_hub(ctx, &hub)
}

#[derive(Debug, Serialize)]
pub struct ProfileApplyResult {
    pub backup_id: String,
}

pub fn apply_profile(ctx: &LoomContext, id: &str) -> LoomResult<ProfileApplyResult> {
    let mut hub = store::load_hub(ctx)?;
    let preset = hub
        .profiles
        .get(id)
        .cloned()
        .ok_or_else(|| LoomError::NotFound(format!("场景 {id}")))?;
    let mut catalog = store::load_catalog(ctx)?;
    for (agent, enabled) in preset.agents_enabled {
        hub.agents.entry(agent).or_default().enabled = enabled;
    }
    hub.skills = preset.skills;
    for (name, entry) in &mut catalog.servers {
        entry.agents = preset.mcp_agents.get(name).cloned().unwrap_or_default();
    }
    hub.active_profile = Some(id.to_owned());
    let backup = create_backup(
        ctx,
        "切换场景前自动备份",
        &[
            BackupTarget::file(ctx.hub_file(), "场景与技能开关"),
            BackupTarget::file(ctx.mcp_file(), "MCP 分发开关"),
        ],
    )?;
    if let Err(error) = store::save_hub(ctx, &hub).and_then(|()| store::save_catalog(ctx, &catalog))
    {
        restore_backup(ctx, &backup.id).map_err(|restore| {
            LoomError::Invalid(format!(
                "切换场景失败（{error}），自动恢复失败（{restore}），可重试恢复备份 {}",
                backup.id
            ))
        })?;
        return Err(error);
    }
    Ok(ProfileApplyResult {
        backup_id: backup.id,
    })
}
