//! 三款新 Agent 的路径、文件格式与同步验证只使用临时目录。

mod common;

use std::collections::BTreeMap;

use agent_loom_lib::adapters::resolve_paths;
use agent_loom_lib::jsonc;
use agent_loom_lib::mcp_formats::{apply_servers, read_servers, McpFormat};
use agent_loom_lib::model::{
    AgentId, AgentSettings, HubConfig, LanguageMode, McpEntry, McpServer, McpTransport,
};
use agent_loom_lib::store;
use agent_loom_lib::sync::{apply_sync, plan_sync};
use common::Fixture;

fn stdio(command: &str) -> McpServer {
    McpServer {
        command: Some(command.into()),
        args: vec!["-y".into(), "tool: example".into()],
        env: [("EXAMPLE".into(), "true".into())].into(),
        ..Default::default()
    }
}

#[test]
fn cordis_updates_and_removes_mcp_without_rewriting_other_plugins() {
    let fixture = Fixture::new();
    let path = fixture.home().join("cordis.patch.yml");
    let other = "# 独立设置\n- id: telemetry\n  disabled: !!js process.env.NO_TELEMETRY\n";
    let non_mcp = "    - id: prompt\n      name: 'example/prompt' # 自定义插件\n      config: { message: \"leave me alone\" }\n";
    let original = format!(
        "{other}- insert:\n{non_mcp}    - id: agent-loom-mcp-old\n      name: '@deepseek-ai/dsh-mcp-client'\n      config:\n        serverName: old\n        transport: stdio\n        command: old-tool\n        timeout: 45000 # 私有字段\n"
    );
    let format = McpFormat::DeepseekYaml;
    assert_eq!(
        read_servers(format, &original, &path).unwrap()["old"]
            .command
            .as_deref(),
        Some("old-tool")
    );
    let remote = McpServer {
        transport: McpTransport::Http,
        url: Some("https://sandbox.invalid/mcp".into()),
        headers: [("Accept".into(), "application/json".into())].into(),
        ..Default::default()
    };
    let desired = [("old".into(), stdio("new-tool")), ("remote".into(), remote)].into();
    let updated = apply_servers(format, &original, &path, &desired, &Default::default()).unwrap();
    assert!(updated.contains(other));
    assert!(updated.contains(non_mcp));
    assert!(updated.contains("timeout: 45000 # 私有字段"));
    assert!(updated.contains("id: agent-loom-mcp-remote"));
    assert!(updated.contains("transport: streamable-http"));
    assert_eq!(read_servers(format, &updated, &path).unwrap(), desired);
    assert_eq!(
        apply_servers(format, &updated, &path, &desired, &Default::default()).unwrap(),
        updated
    );

    let cleared = apply_servers(
        format,
        &updated,
        &path,
        &BTreeMap::new(),
        &["old".into(), "remote".into()].into(),
    )
    .unwrap();
    assert!(cleared.contains(other));
    assert!(cleared.contains(non_mcp));
    assert!(read_servers(format, &cleared, &path).unwrap().is_empty());
}

#[test]
fn cordis_adds_mcp_to_empty_and_comment_only_yaml() {
    let fixture = Fixture::new();
    let path = fixture.home().join("patch.yaml");
    let desired = [("demo".into(), stdio("tool"))].into();
    for original in ["", "[]\n", "# 配置说明\n"] {
        let updated = apply_servers(
            McpFormat::DeepseekYaml,
            original,
            &path,
            &desired,
            &Default::default(),
        )
        .unwrap();
        if original.starts_with('#') {
            assert!(updated.starts_with(original));
        }
        assert_eq!(
            read_servers(McpFormat::DeepseekYaml, &updated, &path).unwrap(),
            desired
        );
    }
}

#[test]
fn additional_agents_resolve_paths_and_sync_in_an_isolated_home() {
    let fixture = Fixture::new();
    let layouts = [
        (
            AgentId::Deepseek,
            ".dsh/AGENTS.md",
            ".dsh/skills",
            ".dsh/profiles/default/cordis.patch.yml",
        ),
        (
            AgentId::Zcode,
            ".zcode/AGENTS.md",
            ".zcode/skills",
            ".zcode/cli/config.json",
        ),
        (
            AgentId::Kimi,
            ".kimi-code/AGENTS.md",
            ".kimi-code/skills",
            ".kimi-code/mcp.json",
        ),
    ];
    let ids = layouts.map(|(id, ..)| id);
    let mut hub = store::load_hub(&fixture.ctx).unwrap();
    for (id, rules, skills, mcp) in layouts {
        let settings = hub.agents.get_mut(&id).unwrap();
        assert!(!settings.enabled);
        let paths = resolve_paths(&fixture.ctx, id, settings);
        assert_eq!(paths.rules, fixture.home().join(rules));
        assert_eq!(paths.skills, fixture.home().join(skills));
        assert_eq!(paths.mcp[0].path, fixture.home().join(mcp));
        assert!(!paths.detected());
        fixture.write_home(rules, "");
        settings.enabled = true;
    }
    let deepseek = hub.agents.get_mut(&AgentId::Deepseek).unwrap();
    deepseek.mcp_path = Some("~/custom/dsh.JSONC".into());
    let original_dsh = r#"{"private":  {"preserve":true}, "mcpServers": {}}"#;
    let original_zcode =
        r#"{/* top */"hooks":   {"enabled":true}, "mcp":{"servers":{}}, "plugins": [ "keep" ]}"#;
    let original_kimi = r#"{"mcpServers":{},"other": 1}"#;
    fixture.write_home("custom/dsh.JSONC", original_dsh);
    fixture.write_home(".zcode/cli/config.json", original_zcode);
    fixture.write_home(".kimi-code/mcp.json", original_kimi);
    fixture.add_loom_skill("demo", "临时 Skill");
    hub.skills.insert("demo".into(), ids.into());
    store::save_hub(&fixture.ctx, &hub).unwrap();
    store::save_common_rule(&fixture.ctx, "公共规则").unwrap();
    let mut catalog = store::load_catalog(&fixture.ctx).unwrap();
    catalog.servers.insert(
        "demo".into(),
        McpEntry {
            server: stdio("offline"),
            agents: ids.into(),
        },
    );
    store::save_catalog(&fixture.ctx, &catalog).unwrap();
    let plan = plan_sync(&fixture.ctx, false).unwrap();
    apply_sync(&fixture.ctx, Some(&plan.fingerprint), false).unwrap();
    for (id, rules, skills, _) in layouts {
        let paths = resolve_paths(&fixture.ctx, id, &hub.agent(id));
        assert_eq!(fixture.read_home(rules), "公共规则\n");
        assert!(fixture.home().join(skills).join("demo/SKILL.md").is_file());
        let mcp = std::fs::read_to_string(&paths.mcp[0].path).unwrap();
        assert_eq!(
            read_servers(paths.mcp[0].format, &mcp, &paths.mcp[0].path).unwrap()["demo"],
            stdio("offline")
        );
    }
    assert!(fixture
        .read_home("custom/dsh.JSONC")
        .contains(r#""private":  {"preserve":true}"#));
    let zcode = fixture.read_home(".zcode/cli/config.json");
    assert!(zcode.contains(r#""hooks":   {"enabled":true}"#));
    assert!(zcode.contains(r#""plugins": [ "keep" ]"#));
    assert_eq!(
        jsonc::parse(&zcode).unwrap()["mcp"]["servers"]["demo"]["command"],
        "offline"
    );
    assert!(fixture
        .read_home(".kimi-code/mcp.json")
        .contains(r#""other": 1"#));
    assert_eq!(plan_sync(&fixture.ctx, false).unwrap().total_changes, 0);
}

#[test]
fn zcode_reads_and_writes_an_existing_top_level_mcp_servers_object() {
    let fixture = Fixture::new();
    let settings = AgentSettings {
        mcp_path: Some("custom/zcode.jsonc".into()),
        ..Default::default()
    };
    let paths = resolve_paths(&fixture.ctx, AgentId::Zcode, &settings);
    let original = r#"{"hooks": {"before":"keep"}, "mcpServers": {"demo": {"command":"old"}}}"#;
    let expected = [("demo".into(), stdio("new"))].into();
    let format = paths.mcp[0].format;
    let file = &paths.mcp[0].path;
    let updated = apply_servers(format, original, file, &expected, &Default::default()).unwrap();
    assert_eq!(read_servers(format, &updated, file).unwrap(), expected);
    assert!(updated.contains(r#""hooks": {"before":"keep"}"#));
    assert!(jsonc::parse(&updated).unwrap().get("mcp").is_none());
}

#[test]
fn language_defaults_to_system_and_serializes_exactly() {
    let fixture = Fixture::new();
    std::fs::write(
        fixture.ctx.hub_file(),
        r#"{"version":1,"agents":{"claude":{"enabled":false}}}"#,
    )
    .unwrap();
    let mut hub = store::load_hub(&fixture.ctx).unwrap();
    assert_eq!(hub.language, LanguageMode::System);
    assert_eq!(
        serde_json::to_value(HubConfig::default()).unwrap()["language"],
        "system"
    );
    for (mode, encoded) in [(LanguageMode::ZhCn, "zh-CN"), (LanguageMode::En, "en")] {
        hub.language = mode;
        store::save_hub(&fixture.ctx, &hub).unwrap();
        assert_eq!(store::load_hub(&fixture.ctx).unwrap().language, mode);
        assert_eq!(serde_json::to_value(&hub).unwrap()["language"], encoded);
    }
}
