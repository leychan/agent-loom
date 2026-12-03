//! 在临时主目录中验证 v0.2 新增 Agent 的完整同步流程。

mod common;

use std::fs;

use agent_loom_lib::adapters::resolve_paths;
use agent_loom_lib::fsutil::is_symlink;
use agent_loom_lib::jsonc;
use agent_loom_lib::mcp_formats::roundtrip;
use agent_loom_lib::model::{
    AgentId, AgentSettings, HubConfig, McpEntry, McpServer, McpTransport, ThemeMode,
};
use agent_loom_lib::rules::split_merged;
use agent_loom_lib::store;
use agent_loom_lib::sync::{apply_sync, plan_sync, AgentStatus};
use common::Fixture;

struct Layout {
    id: AgentId,
    rules: &'static str,
    skills: &'static str,
    mcp: &'static str,
    http_key: &'static str,
    http_type: Option<&'static str>,
}

const NEW_AGENTS: [Layout; 6] = [
    Layout {
        id: AgentId::Cursor,
        rules: ".cursor/AGENTS.md",
        skills: ".cursor/skills",
        mcp: ".cursor/mcp.json",
        http_key: "url",
        http_type: None,
    },
    Layout {
        id: AgentId::Windsurf,
        rules: ".codeium/windsurf/memories/global_rules.md",
        skills: ".codeium/windsurf/skills",
        mcp: ".codeium/windsurf/mcp_config.json",
        http_key: "serverUrl",
        http_type: None,
    },
    Layout {
        id: AgentId::Copilot,
        rules: ".copilot/copilot-instructions.md",
        skills: ".copilot/skills",
        mcp: ".copilot/mcp-config.json",
        http_key: "url",
        http_type: Some("http"),
    },
    Layout {
        id: AgentId::Cline,
        rules: ".cline/rules/agent-loom.md",
        skills: ".cline/skills",
        mcp: ".cline/data/settings/cline_mcp_settings.json",
        http_key: "url",
        http_type: Some("streamableHttp"),
    },
    Layout {
        id: AgentId::Kiro,
        rules: ".kiro/steering/agent-loom.md",
        skills: ".kiro/skills",
        mcp: ".kiro/settings/mcp.json",
        http_key: "url",
        http_type: None,
    },
    Layout {
        id: AgentId::Qwen,
        rules: ".qwen/QWEN.md",
        skills: ".qwen/skills",
        mcp: ".qwen/settings.json",
        http_key: "httpUrl",
        http_type: None,
    },
];

#[test]
fn default_paths_and_user_overrides_resolve_for_all_new_agents() {
    let fixture = Fixture::new();
    let configured_rules = fixture.write_home("custom/rules.md", "自定义规则");
    let settings = AgentSettings {
        rules_path: Some("~/custom/rules.md".into()),
        skills_dir: Some("custom/skills".into()),
        mcp_path: Some(fixture.home().join("custom/mcp.json")),
        ..Default::default()
    };

    for layout in NEW_AGENTS {
        let paths = resolve_paths(&fixture.ctx, layout.id, &AgentSettings::default());
        assert_eq!(paths.rules, fixture.home().join(layout.rules));
        assert_eq!(paths.skills, fixture.home().join(layout.skills));
        assert_eq!(paths.mcp[0].path, fixture.home().join(layout.mcp));
        assert!(!paths.detected(), "{}", layout.id);

        let custom = resolve_paths(&fixture.ctx, layout.id, &settings);
        assert_eq!(custom.rules, configured_rules);
        assert_eq!(custom.skills, fixture.home().join("custom/skills"));
        assert_eq!(custom.mcp[0].path, fixture.home().join("custom/mcp.json"));
        assert_eq!(custom.mcp[0].format, paths.mcp[0].format);
        assert!(custom.detected(), "{}", layout.id);
    }
}

#[test]
fn qwen_uses_nested_and_legacy_context_filenames() {
    let fixture = Fixture::new();
    for (settings, expected) in [
        (
            r#"{"context":{"fileName":"TEAM.md"},"contextFileName":"OLD.md"}"#,
            "TEAM.md",
        ),
        (
            r#"{"context":{"fileName":["CONTEXT.md","AGENTS.md"]}}"#,
            "AGENTS.md",
        ),
        (
            r#"{"contextFileName":["FIRST.md","SECOND.md"]}"#,
            "FIRST.md",
        ),
        (
            r#"{"context":{"fileName":[" ",null]},"contextFileName":"OLD.md"}"#,
            "OLD.md",
        ),
        (r#"{"context":{"fileName":[]}}"#, "QWEN.md"),
    ] {
        fixture.write_home(".qwen/settings.json", settings);
        let paths = resolve_paths(&fixture.ctx, AgentId::Qwen, &AgentSettings::default());
        assert_eq!(paths.rules, fixture.home().join(".qwen").join(expected));
    }
}

#[test]
fn new_agents_sync_rules_skills_and_mcp_without_rewriting_private_configuration() {
    let fixture = Fixture::new();
    let targets = NEW_AGENTS.each_ref().map(|layout| layout.id);
    let mut hub = store::load_hub(&fixture.ctx).unwrap();
    hub.skills.insert("sample".into(), targets.into());
    let source_skill = fixture.add_loom_skill("sample", "示例技能");
    store::save_common_rule(&fixture.ctx, "# 公共规则").unwrap();

    let mut catalog = store::load_catalog(&fixture.ctx).unwrap();
    let remote = McpServer {
        transport: McpTransport::Http,
        url: Some("https://test.invalid/mcp".into()),
        headers: [("Accept".into(), "application/json".into())].into(),
        ..Default::default()
    };
    for (name, server) in [
        (
            "managed",
            McpServer {
                command: Some("offline-example".into()),
                args: vec!["--flag".into()],
                ..Default::default()
            },
        ),
        ("remote", remote.clone()),
    ] {
        catalog.servers.insert(
            name.into(),
            McpEntry {
                server,
                agents: targets.into(),
            },
        );
    }
    store::save_catalog(&fixture.ctx, &catalog).unwrap();

    let original_mcp = r#"{
  // 主配置注释保留
  "other":   {"enabled":true},
  "mcpServers": {
    "external":  {"command":"untouched"},
    "managed": {
      // 私有字段与注释保留
      "privateConfig":   {"flag":true},
      "command": "previous",
      "tools": ["picked"]
    }
  }
}
"#;
    for layout in &NEW_AGENTS {
        fixture.write_home(layout.rules, "同步前规则");
        fixture.write_home(layout.mcp, original_mcp);
        store::save_override(&fixture.ctx, layout.id, "专属补充").unwrap();
    }

    // 即使检测到安装目录，升级默认停用时也没有写入操作。
    let disabled = plan_sync(&fixture.ctx, false).unwrap();
    for layout in &NEW_AGENTS {
        let agent = disabled
            .agents
            .iter()
            .find(|agent| agent.agent == layout.id)
            .unwrap();
        assert!(agent.detected);
        assert_eq!(agent.status, AgentStatus::Disabled);
        assert!(agent.files.is_empty() && agent.skills.is_empty());
        assert_eq!(fixture.read_home(layout.mcp), original_mcp);
        hub.agents.get_mut(&layout.id).unwrap().enabled = true;
    }
    store::save_hub(&fixture.ctx, &hub).unwrap();
    let plan = plan_sync(&fixture.ctx, false).unwrap();
    apply_sync(&fixture.ctx, Some(&plan.fingerprint), false).unwrap();

    for layout in NEW_AGENTS {
        let rules = fixture.read_home(layout.rules);
        assert_eq!(
            split_merged(&rules),
            ("# 公共规则\n".into(), Some("专属补充".into()))
        );
        assert!(rules.contains(&format!("agent-loom:override {}", layout.id)));

        let installed = fixture.home().join(layout.skills).join("sample");
        if cfg!(unix) {
            assert!(is_symlink(&installed));
            assert_eq!(fs::read_link(&installed).unwrap(), source_skill);
        }
        assert_eq!(
            fs::read(installed.join("SKILL.md")).unwrap(),
            fs::read(source_skill.join("SKILL.md")).unwrap()
        );

        let written = fixture.read_home(layout.mcp);
        for untouched in [
            "// 主配置注释保留",
            r#""other":   {"enabled":true}"#,
            r#""external":  {"command":"untouched"}"#,
            "// 私有字段与注释保留",
            r#""privateConfig":   {"flag":true}"#,
        ] {
            assert!(written.contains(untouched), "{}", layout.id);
        }
        let json = jsonc::parse(&written).unwrap();
        assert_eq!(json["mcpServers"]["managed"]["command"], "offline-example");
        assert_eq!(json["mcpServers"]["managed"]["args"][0], "--flag");
        assert_eq!(json["mcpServers"]["managed"]["tools"][0], "picked");
        let remote_json = &json["mcpServers"]["remote"];
        assert_eq!(remote_json[layout.http_key], "https://test.invalid/mcp");
        assert_eq!(remote_json["type"].as_str(), layout.http_type);
        assert_eq!(remote_json["headers"]["Accept"], "application/json");
        if layout.id == AgentId::Copilot {
            assert_eq!(json["mcpServers"]["managed"]["type"], "local");
            assert_eq!(remote_json["tools"][0], "*");
        }
        let paths = resolve_paths(&fixture.ctx, layout.id, &hub.agent(layout.id));
        assert_eq!(roundtrip(paths.mcp[0].format, &remote), remote);
    }
    assert_eq!(plan_sync(&fixture.ctx, false).unwrap().total_changes, 0);
}

#[test]
fn legacy_hub_backfills_new_agents_as_disabled_and_defaults_to_system() {
    let fixture = Fixture::new();
    let old = r#"{
        "version":1,
        "agents":{
            "claude":{"enabled":true},
            "codex":{"enabled":false,"rules_path":"~/custom.md"},
            "gemini":{},
            "antigravity":{"enabled":true},
            "opencode":{"enabled":false}
        }
    }"#;
    fs::write(fixture.ctx.hub_file(), old).unwrap();
    let loaded = store::load_hub(&fixture.ctx).unwrap();
    let deserialized: HubConfig = serde_json::from_str(old).unwrap();
    assert_eq!(loaded, deserialized);
    assert_eq!(loaded.agents.len(), 14);
    assert_eq!(loaded.theme, ThemeMode::System);
    assert!(loaded.agent(AgentId::Gemini).enabled);
    assert!(!loaded.agent(AgentId::Codex).enabled);
    assert_eq!(
        loaded.agent(AgentId::Codex).rules_path.unwrap().to_str(),
        Some("~/custom.md")
    );
    for layout in NEW_AGENTS {
        assert!(!loaded.agents[&layout.id].enabled);
        assert!(!HubConfig::default().agent(layout.id).enabled);
    }
}

#[test]
fn a_disabled_new_agents_unreadable_mcp_does_not_block_existing_sync() {
    let fixture = Fixture::new();
    fixture.write_home(".claude/CLAUDE.md", "旧规则");
    fs::create_dir_all(fixture.home().join(".cursor/mcp.json")).unwrap();
    store::save_common_rule(&fixture.ctx, "新规则").unwrap();

    let plan = plan_sync(&fixture.ctx, false).unwrap();
    apply_sync(&fixture.ctx, Some(&plan.fingerprint), false).unwrap();
    assert_eq!(fixture.read_home(".claude/CLAUDE.md"), "新规则\n");
    assert!(fixture.home().join(".cursor/mcp.json").is_dir());
}
