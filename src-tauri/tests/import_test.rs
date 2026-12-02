//! 扫描导入：只读扫描、Skill 冲突推荐最新、MCP 去重与归属、写入真源。

mod common;

use std::fs;
use std::time::{Duration, SystemTime};

use agent_loom_lib::import::{apply_import, scan_import, ImportSelection, McpPick, SkillPick};
use agent_loom_lib::model::AgentId;
use agent_loom_lib::store;
use common::{skill_md, write, Fixture};

/// 设置文件修改时间（用于制造"新旧版本"）。
fn set_mtime(p: &std::path::Path, secs_ago: u64) {
    let t = SystemTime::now() - Duration::from_secs(secs_ago);
    // 只读打开即可（目录也适用），futimens 只要求是文件所有者
    let f = fs::File::open(p).unwrap();
    f.set_modified(t).unwrap();
}

fn setup() -> Fixture {
    let f = Fixture::new();
    f.install_all_agents();
    // 规则
    f.write_home(".claude/CLAUDE.md", "# Claude 规则\n");
    f.write_home(".codex/AGENTS.md", "# Codex 规则\n");
    // 同名 skill，内容不同：codex 的更新
    f.write_home(".claude/skills/pdf/SKILL.md", &skill_md("pdf", "旧版"));
    f.write_home(".codex/skills/pdf/SKILL.md", &skill_md("pdf", "新版"));
    set_mtime(&f.home().join(".claude/skills/pdf/SKILL.md"), 3600);
    set_mtime(&f.home().join(".claude/skills/pdf"), 3600);
    set_mtime(&f.home().join(".codex/skills/pdf/SKILL.md"), 10);
    set_mtime(&f.home().join(".codex/skills/pdf"), 10);
    // 同名 skill，内容一致
    f.write_home(".claude/skills/same/SKILL.md", &skill_md("same", "一致"));
    f.write_home(".gemini/config/skills/same/SKILL.md", &skill_md("same", "一致"));
    // MCP：codegraph 在三个 Agent 中定义一致；db 在两个 Agent 中定义不同
    f.write_home(
        ".claude.json",
        r#"{"userID":"u","mcpServers":{"codegraph":{"type":"stdio","command":"codegraph","args":["serve"]},"db":{"type":"stdio","command":"db-v1"}}}"#,
    );
    f.write_home(
        ".codex/config.toml",
        "model = \"x\"\n\n[mcp_servers.codegraph]\ncommand = \"codegraph\"\nargs = [\"serve\"]\n\n[mcp_servers.db]\ncommand = \"db-v2\"\n",
    );
    f.write_home(
        ".config/opencode/opencode.jsonc",
        r#"{"$schema":"https://opencode.ai/config.json","mcp":{"servers":{"codegraph":{"type":"local","command":["codegraph","serve"]}}}}"#,
    );
    f
}

#[test]
fn scan_is_read_only_and_groups_correctly() {
    let f = setup();
    let before = fs::read_to_string(f.home().join(".claude.json")).unwrap();
    let scan = scan_import(&f.ctx).unwrap();
    assert_eq!(fs::read_to_string(f.home().join(".claude.json")).unwrap(), before, "扫描不得修改任何文件");

    // 规则
    assert_eq!(scan.rules.len(), 2);
    assert!(scan.rules.iter().any(|r| r.agents == vec![AgentId::Claude] && r.content.contains("Claude 规则")));

    // Skill 冲突：推荐最新（codex）
    let pdf = scan.skills.iter().find(|s| s.name == "pdf").unwrap();
    assert_eq!(pdf.sources.len(), 2);
    assert!(!pdf.identical);
    assert_eq!(pdf.sources[pdf.recommended].agents, vec![AgentId::Codex]);
    assert_eq!(pdf.sources[pdf.recommended].description.as_deref(), Some("新版"));
    assert!(pdf.agents.contains(&AgentId::Claude) && pdf.agents.contains(&AgentId::Codex));

    // Skill 一致
    let same = scan.skills.iter().find(|s| s.name == "same").unwrap();
    assert!(same.identical);

    // MCP 去重：codegraph 合并为一个变体，归属 3 个 Agent
    let cg = scan.mcp.iter().find(|m| m.name == "codegraph").unwrap();
    assert_eq!(cg.variants.len(), 1);
    assert_eq!(cg.variants[0].agents.len(), 3);
    assert_eq!(cg.variants[0].server.args, vec!["serve"]);
    // db：两个不同变体，归属并集
    let db = scan.mcp.iter().find(|m| m.name == "db").unwrap();
    assert_eq!(db.variants.len(), 2);
    assert_eq!(db.agents.len(), 2);
}

#[test]
fn apply_import_writes_loom_and_respects_choice() {
    let f = setup();
    let scan = scan_import(&f.ctx).unwrap();
    let pdf = scan.skills.iter().find(|s| s.name == "pdf").unwrap();
    let chosen = &pdf.sources[pdf.recommended];
    let db = scan.mcp.iter().find(|m| m.name == "db").unwrap();
    // 用户选择 db 的 v1（非推荐）
    let v1 = db.variants.iter().find(|v| v.server.command.as_deref() == Some("db-v1")).unwrap();

    let sel = ImportSelection {
        rules_content: Some(scan.rules[0].content.clone()),
        skills: vec![SkillPick { name: "pdf".into(), source_path: chosen.path.clone(), agents: pdf.agents.clone() }],
        mcp: vec![McpPick { name: "db".into(), server: v1.server.clone(), agents: db.agents.clone() }],
    };
    let report = apply_import(&f.ctx, &sel).unwrap();
    assert!(report.rules_imported);
    assert!(!report.backup_id.is_empty());

    assert!(store::load_common_rule(&f.ctx).unwrap().contains("规则"));
    let md = fs::read_to_string(f.ctx.skills_dir().join("pdf/SKILL.md")).unwrap();
    assert!(md.contains("新版"), "应导入用户选择的来源");
    let hub = store::load_hub(&f.ctx).unwrap();
    assert_eq!(hub.skills["pdf"].len(), 2);
    let cat = store::load_catalog(&f.ctx).unwrap();
    assert_eq!(cat.servers["db"].server.command.as_deref(), Some("db-v1"));
    assert!(cat.servers["db"].agents.contains(&AgentId::Codex), "冲突变体统一后归属取并集");

    // 再次扫描：总库已存在的条目被标记
    let scan2 = scan_import(&f.ctx).unwrap();
    assert!(scan2.skills.iter().find(|s| s.name == "pdf").unwrap().exists_in_loom);
    assert!(scan2.mcp.iter().find(|m| m.name == "db").unwrap().exists_in_loom);
}

#[cfg(unix)]
#[test]
fn loom_managed_symlinks_are_not_reimported() {
    let f = Fixture::new();
    f.install_all_agents();
    f.add_loom_skill("managed", "托管");
    fs::create_dir_all(f.home().join(".claude/skills")).unwrap();
    std::os::unix::fs::symlink(f.ctx.skills_dir().join("managed"), f.home().join(".claude/skills/managed")).unwrap();
    write(&f.home().join(".claude/skills/own/SKILL.md"), &skill_md("own", "自装"));
    let scan = scan_import(&f.ctx).unwrap();
    let names: Vec<_> = scan.skills.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["own"]);
}
