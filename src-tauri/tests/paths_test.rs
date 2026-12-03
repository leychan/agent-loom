//! 路径适配层与适配器测试（含 AGENT_LOOM_HOME 覆盖）。
//!
//! 本文件是独立的测试进程，只有这里会修改环境变量。

use std::path::PathBuf;

use agent_loom_lib::adapters::{resolve_paths, GeminiAdapter};
use agent_loom_lib::mcp_formats::McpFormat;
use agent_loom_lib::model::{AgentId, AgentSettings};
use agent_loom_lib::paths::LoomContext;
use tempfile::TempDir;

#[test]
fn env_overrides_loom_home_and_agent_home() {
    let tmp = TempDir::new().unwrap();
    // 本测试进程中只有这一个测试读写这些环境变量
    std::env::set_var("AGENT_LOOM_HOME", tmp.path().join("loom"));
    std::env::remove_var("AGENT_LOOM_AGENT_HOME");
    std::env::set_var("DSH_HOME", tmp.path().join("dsh"));
    std::env::set_var("KIMI_CODE_HOME", tmp.path().join("kimi"));
    let runtime = LoomContext::from_env().unwrap();
    let settings = AgentSettings::default();
    assert_eq!(resolve_paths(&runtime, AgentId::Deepseek, &settings).rules, tmp.path().join("dsh/AGENTS.md"));
    assert_eq!(resolve_paths(&runtime, AgentId::Kimi, &settings).skills, tmp.path().join("kimi/skills"));

    std::env::set_var("AGENT_LOOM_AGENT_HOME", tmp.path().join("home"));
    let ctx = LoomContext::from_env().unwrap();
    assert_eq!(ctx.loom_home, tmp.path().join("loom"));
    assert_eq!(ctx.agent_home, tmp.path().join("home"));
    assert!(ctx.xdg_config_home.is_none(), "沙箱模式不读取 XDG_CONFIG_HOME");
    assert_eq!(ctx.hub_file(), tmp.path().join("loom/hub.json"));
    assert_eq!(ctx.mcp_file(), tmp.path().join("loom/mcp/servers.json"));
    for ctx in [ctx, LoomContext::new(tmp.path().join("loom"), tmp.path().join("home"))] {
        assert_eq!(resolve_paths(&ctx, AgentId::Deepseek, &settings).rules, ctx.agent_home.join(".dsh/AGENTS.md"));
        assert_eq!(resolve_paths(&ctx, AgentId::Kimi, &settings).skills, ctx.agent_home.join(".kimi-code/skills"));
    }
}

#[test]
fn default_paths_for_all_agents() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path().to_path_buf();
    let ctx = LoomContext::new(tmp.path().join("loom"), &home);
    let s = AgentSettings::default();

    let c = resolve_paths(&ctx, AgentId::Claude, &s);
    assert_eq!(c.rules, home.join(".claude/CLAUDE.md"));
    assert_eq!(c.skills, home.join(".claude/skills"));
    assert_eq!(c.mcp[0].path, home.join(".claude.json"));
    assert_eq!(c.mcp[0].format, McpFormat::ClaudeJson);

    let x = resolve_paths(&ctx, AgentId::Codex, &s);
    assert_eq!(x.rules, home.join(".codex/AGENTS.md"));
    assert_eq!(x.mcp[0].path, home.join(".codex/config.toml"));
    assert_eq!(x.mcp[0].format, McpFormat::CodexToml);

    let g = resolve_paths(&ctx, AgentId::Gemini, &s);
    assert_eq!(g.skills, home.join(".agents/skills"));
    assert_eq!(g.mcp[0].path, home.join(".gemini/settings.json"));

    let a = resolve_paths(&ctx, AgentId::Antigravity, &s);
    assert_eq!(a.rules, home.join(".gemini/config/AGENTS.md"));
    assert_eq!(a.skills, home.join(".gemini/config/skills"));
    assert_eq!(a.mcp[0].path, home.join(".gemini/config/mcp_config.json"));
    assert!(a.mcp[1].optional && a.mcp[1].path == home.join(".gemini/antigravity/mcp_config.json"));

    let o = resolve_paths(&ctx, AgentId::Opencode, &s);
    assert_eq!(o.rules, home.join(".config/opencode/AGENTS.md"));
    assert_eq!(o.mcp[0].path, home.join(".config/opencode/opencode.jsonc"));
    assert_eq!(o.mcp[0].format, McpFormat::OpencodeJsonc);
}

#[test]
fn hub_overrides_take_priority_and_expand_tilde() {
    let tmp = TempDir::new().unwrap();
    let ctx = LoomContext::new(tmp.path().join("loom"), tmp.path());
    let s = AgentSettings {
        enabled: true,
        rules_path: Some(PathBuf::from("~/dotfiles/AGENTS.md")),
        skills_dir: Some(PathBuf::from("/opt/skills")),
        mcp_path: None,
    };
    let o = resolve_paths(&ctx, AgentId::Opencode, &s);
    assert_eq!(o.rules, tmp.path().join("dotfiles/AGENTS.md"));
    assert_eq!(o.skills, PathBuf::from("/opt/skills"));
}

#[test]
fn gemini_rules_file_follows_context_filename() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    let ctx = LoomContext::new(home.join("loom"), home);
    std::fs::create_dir_all(home.join(".gemini")).unwrap();

    // 未配置且无 AGENTS.md：回落 GEMINI.md
    assert_eq!(GeminiAdapter::resolve_rules_file(&ctx), home.join(".gemini/GEMINI.md"));
    // 数组中包含 AGENTS.md：优先 AGENTS.md
    std::fs::write(home.join(".gemini/settings.json"), r#"{"context":{"fileName":["GEMINI.md","AGENTS.md"]}}"#).unwrap();
    assert_eq!(GeminiAdapter::resolve_rules_file(&ctx), home.join(".gemini/AGENTS.md"));
    // 字符串
    std::fs::write(home.join(".gemini/settings.json"), r#"{"context":{"fileName":"CONTEXT.md"}}"#).unwrap();
    assert_eq!(GeminiAdapter::resolve_rules_file(&ctx), home.join(".gemini/CONTEXT.md"));
    // 未配置但已有 AGENTS.md
    std::fs::write(home.join(".gemini/settings.json"), "{}").unwrap();
    std::fs::write(home.join(".gemini/AGENTS.md"), "x").unwrap();
    assert_eq!(GeminiAdapter::resolve_rules_file(&ctx), home.join(".gemini/AGENTS.md"));
}
