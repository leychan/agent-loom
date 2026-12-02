//! 场景兼容性、快照开关、规则合并与回滚均在临时目录验证。

mod common;

use std::fs;
use std::path::PathBuf;

use agent_loom_lib::backup::restore_backup;
use agent_loom_lib::model::{AgentId, HubConfig, McpEntry, McpServer};
use agent_loom_lib::profiles::{apply_profile, delete_profile, save_profile};
use agent_loom_lib::rules::{merge_profile_rules, split_merged};
use agent_loom_lib::store;
use agent_loom_lib::sync::plan_sync;

use common::Fixture;

#[test]
fn legacy_hub_loads_without_profile_fields() {
    let old = r#"{"version":1,"agents":{"claude":{"enabled":false}},"skills":{"demo":["codex"]}}"#;
    let parsed: HubConfig = serde_json::from_str(old).unwrap();
    assert!(!parsed.agent(AgentId::Claude).enabled);
    assert_eq!(parsed.skills["demo"], [AgentId::Codex].into());
    assert!(parsed.profiles.is_empty());
    assert!(parsed.active_profile.is_none());
}

#[test]
fn captures_and_switches_matrices_without_writing_agent_files_then_rolls_back() {
    let f = Fixture::new();
    f.install_all_agents();
    let local = f.write_home(".claude/CLAUDE.md", "原本机规则");
    let mut hub = store::load_hub(&f.ctx).unwrap();
    hub.agents.get_mut(&AgentId::Codex).unwrap().enabled = false;
    hub.skills
        .insert("lark-doc".into(), [AgentId::Claude].into());
    hub.skills.insert("core".into(), [AgentId::Claude].into());
    store::save_hub(&f.ctx, &hub).unwrap();
    let mut catalog = store::load_catalog(&f.ctx).unwrap();
    catalog.servers.insert(
        "tool".into(),
        McpEntry {
            server: McpServer {
                command: Some("test-tool".into()),
                ..Default::default()
            },
            agents: [AgentId::Claude].into(),
        },
    );
    store::save_catalog(&f.ctx, &catalog).unwrap();
    store::save_common_rule(&f.ctx, "公共规则").unwrap();
    store::save_override(&f.ctx, AgentId::Claude, "Claude 补充").unwrap();
    let work = save_profile(
        &f.ctx,
        "work",
        "工作".into(),
        "".into(),
        Some("工作场景规则".into()),
        true,
        false,
    )
    .unwrap();
    assert!(!work.agents_enabled[&AgentId::Codex]);
    assert!(work.skills.contains_key("lark-doc"));
    assert_eq!(work.mcp_agents["tool"], [AgentId::Claude].into());
    let personal = save_profile(
        &f.ctx,
        "personal",
        "个人".into(),
        "".into(),
        None,
        true,
        true,
    )
    .unwrap();
    assert!(personal.skills.contains_key("core"));
    assert!(!personal.skills.contains_key("lark-doc"));

    let mut hub = store::load_hub(&f.ctx).unwrap();
    let codex = hub.agents.get_mut(&AgentId::Codex).unwrap();
    codex.enabled = true;
    codex.skills_dir = Some(PathBuf::from("~/my-skills"));
    hub.skills.clear();
    store::save_hub(&f.ctx, &hub).unwrap();
    catalog.servers.get_mut("tool").unwrap().agents = [AgentId::Gemini].into();
    store::save_catalog(&f.ctx, &catalog).unwrap();

    let applied = apply_profile(&f.ctx, "work").unwrap();
    let hub = store::load_hub(&f.ctx).unwrap();
    assert_eq!(hub.active_profile.as_deref(), Some("work"));
    assert!(!hub.agent(AgentId::Codex).enabled);
    assert_eq!(
        hub.agent(AgentId::Codex).skills_dir.as_deref(),
        Some(PathBuf::from("~/my-skills").as_path())
    );
    assert_eq!(hub.skills, work.skills);
    assert_eq!(
        store::load_catalog(&f.ctx).unwrap().servers["tool"].agents,
        [AgentId::Claude].into()
    );
    assert_eq!(fs::read_to_string(&local).unwrap(), "原本机规则");
    let plan = plan_sync(&f.ctx, false).unwrap();
    let claude = plan
        .agents
        .iter()
        .find(|agent| agent.agent == AgentId::Claude)
        .unwrap();
    let rules = claude.files.iter().find(|file| file.path == local).unwrap();
    let text = &rules.new_content;
    assert!(text.find("公共规则").unwrap() < text.find("工作场景规则").unwrap());
    assert!(text.find("工作场景规则").unwrap() < text.find("Claude 补充").unwrap());
    assert_eq!(
        split_merged(text),
        ("公共规则\n".into(), Some("Claude 补充".into()))
    );

    restore_backup(&f.ctx, &applied.backup_id).unwrap();
    assert!(store::load_hub(&f.ctx).unwrap().active_profile.is_none());
    assert!(
        store::load_hub(&f.ctx)
            .unwrap()
            .agent(AgentId::Codex)
            .enabled
    );
    assert_eq!(
        store::load_catalog(&f.ctx).unwrap().servers["tool"].agents,
        [AgentId::Gemini].into()
    );
    apply_profile(&f.ctx, "personal").unwrap();
    let revised = save_profile(
        &f.ctx,
        "personal",
        "个人新版".into(),
        "说明".into(),
        None,
        false,
        false,
    )
    .unwrap();
    assert_eq!(revised.skills, personal.skills);
    delete_profile(&f.ctx, "personal").unwrap();
    assert!(store::load_hub(&f.ctx).unwrap().active_profile.is_none());
    assert_eq!(fs::read_to_string(local).unwrap(), "原本机规则");
}

#[test]
fn empty_scene_rule_keeps_legacy_format_and_import_excludes_scene_even_without_override() {
    let base = merge_profile_rules("common", None, None, AgentId::Codex);
    assert_eq!(
        merge_profile_rules("common", Some(" "), None, AgentId::Codex),
        base
    );
    let combined = merge_profile_rules("common", Some("scene"), None, AgentId::Codex);
    assert_eq!(split_merged(&combined), ("common\n".to_owned(), None));
}
