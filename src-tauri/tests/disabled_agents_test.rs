//! 停用 Agent 的全链路测试：plan_sync / apply_sync / scan_import 都必须跳过已停用的 Agent。

mod common;

use std::collections::BTreeSet;

use agent_loom_lib::import::scan_import;
use agent_loom_lib::model::{AgentId, McpEntry, McpServer, McpTransport};
use agent_loom_lib::store;
use agent_loom_lib::sync::{apply_sync, plan_sync, AgentStatus};
use common::{skill_md, Fixture};

/// 5 个 Agent 全部安装；真源有规则、skill、MCP 且矩阵全开；然后停用 Codex 和 OpenCode。
fn setup() -> Fixture {
    let f = Fixture::new();
    f.install_all_agents();
    f.write_home(".codex/AGENTS.md", "Codex 原有规则\n");
    f.write_home(".codex/config.toml", "model = \"x\"\n");
    f.write_home(".config/opencode/opencode.jsonc", "{\n  // 原样\n}\n");
    f.write_home(".codex/skills/codex-own/SKILL.md", &skill_md("codex-own", "Codex 自有"));

    store::save_common_rule(&f.ctx, "# 公共\n").unwrap();
    f.add_loom_skill("alpha", "A");
    let all: BTreeSet<AgentId> = AgentId::ALL.into_iter().collect();
    let mut hub = store::load_hub(&f.ctx).unwrap();
    hub.skills.insert("alpha".into(), all.clone());
    hub.agents.get_mut(&AgentId::Codex).unwrap().enabled = false;
    hub.agents.get_mut(&AgentId::Opencode).unwrap().enabled = false;
    store::save_hub(&f.ctx, &hub).unwrap();

    let mut cat = store::load_catalog(&f.ctx).unwrap();
    cat.servers.insert(
        "srv".into(),
        McpEntry {
            server: McpServer { transport: McpTransport::Stdio, command: Some("srv".into()), ..Default::default() },
            agents: all,
        },
    );
    store::save_catalog(&f.ctx, &cat).unwrap();
    f
}

#[test]
fn plan_marks_disabled_and_has_no_changes_for_them() {
    let f = setup();
    let plan = plan_sync(&f.ctx, false).unwrap();
    for id in [AgentId::Codex, AgentId::Opencode] {
        let a = plan.agents.iter().find(|a| a.agent == id).unwrap();
        assert_eq!(a.status, AgentStatus::Disabled);
        assert!(a.files.is_empty() && a.skills.is_empty());
        assert_eq!(a.pending, 0);
    }
    // 启用的 Agent 正常产生变更
    let claude = plan.agents.iter().find(|a| a.agent == AgentId::Claude).unwrap();
    assert!(claude.pending > 0);
    let enabled_sum: usize = plan.agents.iter().filter(|a| a.enabled).map(|a| a.pending).sum();
    assert_eq!(plan.total_changes, enabled_sum, "总变更数只统计已启用 Agent");
}

#[test]
fn apply_never_writes_disabled_agents() {
    let f = setup();
    let plan = plan_sync(&f.ctx, false).unwrap();
    let report = apply_sync(&f.ctx, Some(&plan.fingerprint), false).unwrap();
    assert!(report.backup_id.is_some());

    // 停用的 Codex / OpenCode：规则、MCP、Skills 全部原样
    assert_eq!(f.read_home(".codex/AGENTS.md"), "Codex 原有规则\n");
    assert_eq!(f.read_home(".codex/config.toml"), "model = \"x\"\n");
    assert!(!f.home().join(".codex/skills/alpha").exists());
    assert!(f.home().join(".codex/skills/codex-own/SKILL.md").is_file());
    assert_eq!(f.read_home(".config/opencode/opencode.jsonc"), "{\n  // 原样\n}\n");
    assert!(!f.home().join(".config/opencode/AGENTS.md").exists());
    assert!(!f.home().join(".config/opencode/skills").exists());
    assert!(report.files_written.iter().all(|p| !p.contains(".codex") && !p.contains("opencode")));

    // 启用的 Agent 已写入
    assert_eq!(f.read_home(".claude/CLAUDE.md"), "# 公共\n");
    assert!(f.home().join(".claude/skills/alpha").exists());

    // state.json 不记录停用 Agent 的托管信息
    let state = store::load_state(&f.ctx).unwrap();
    assert!(state.mcp.keys().all(|k| !k.contains(".codex") && !k.contains("opencode")));
    assert!(state.skill_dirs.keys().all(|k| !k.contains(".codex") && !k.contains("opencode")));

    // 无指纹的直接执行也同样跳过
    apply_sync(&f.ctx, None, false).unwrap();
    assert_eq!(f.read_home(".codex/AGENTS.md"), "Codex 原有规则\n");
}

#[test]
fn re_enabling_agent_resumes_sync() {
    let f = setup();
    let plan = plan_sync(&f.ctx, false).unwrap();
    apply_sync(&f.ctx, Some(&plan.fingerprint), false).unwrap();
    let mut hub = store::load_hub(&f.ctx).unwrap();
    hub.agents.get_mut(&AgentId::Codex).unwrap().enabled = true;
    store::save_hub(&f.ctx, &hub).unwrap();
    let plan = plan_sync(&f.ctx, false).unwrap();
    let codex = plan.agents.iter().find(|a| a.agent == AgentId::Codex).unwrap();
    assert_eq!(codex.status, AgentStatus::Pending);
    apply_sync(&f.ctx, Some(&plan.fingerprint), false).unwrap();
    assert_eq!(f.read_home(".codex/AGENTS.md"), "# 公共\n");
}

#[test]
fn scan_import_skips_disabled_agents() {
    let f = setup();
    f.write_home(".claude/CLAUDE.md", "Claude 规则\n");
    f.write_home(".config/opencode/skills/oc-skill/SKILL.md", &skill_md("oc-skill", "OpenCode"));
    let scan = scan_import(&f.ctx).unwrap();
    assert!(scan.rules.iter().all(|r| !r.agents.contains(&AgentId::Codex)));
    assert!(scan.rules.iter().any(|r| r.agents.contains(&AgentId::Claude)));
    let names: Vec<_> = scan.skills.iter().map(|s| s.name.as_str()).collect();
    assert!(!names.contains(&"codex-own"), "停用的 Codex 不参与扫描");
    assert!(!names.contains(&"oc-skill"), "停用的 OpenCode 不参与扫描");
    for s in &scan.skills {
        assert!(!s.agents.contains(&AgentId::Codex) && !s.agents.contains(&AgentId::Opencode));
    }
}
