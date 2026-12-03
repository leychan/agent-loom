//! 同步引擎端到端测试：Dry-run Diff、执行、幂等、指纹校验、备份与一键回滚。

mod common;

use std::collections::BTreeSet;
use std::fs;

use agent_loom_lib::backup::{list_backups, load_manifest, restore_backup, EntryKind};
use agent_loom_lib::fsutil::is_symlink;
use agent_loom_lib::jsonc::parse;
use agent_loom_lib::model::{AgentId, McpEntry, McpServer, McpTransport, SkillSyncMode};
use agent_loom_lib::skills::{import_skill_folder, SkillAction};
use agent_loom_lib::store;
use agent_loom_lib::sync::{apply_sync, plan_sync, AgentStatus, FileAction};
use common::Fixture;

const CODEX_TOML: &str = "# 我的 Codex 配置\nmodel = \"gpt-5.5\"\n\n[projects.\"/w\"]\ntrust_level = \"trusted\"\n\n[mcp_servers.external]\ncommand = \"ext\" # 外部服务\n";

fn all() -> BTreeSet<AgentId> {
    AgentId::ALL.into_iter().collect()
}

/// 构造一个完整场景：5 个 Agent 均已安装，真源有规则 / 专属补充 / skill / MCP。
fn setup() -> Fixture {
    let f = Fixture::new();
    f.install_all_agents();
    f.write_home(".claude/CLAUDE.md", "旧的 Claude 规则\n");
    f.write_home(".claude.json", "{\n  \"userID\": \"u\",\n  \"mcpServers\": {\n    \"external\": {\n      \"type\": \"stdio\",\n      \"command\": \"ext\"\n    }\n  }\n}\n");
    f.write_home(".codex/config.toml", CODEX_TOML);
    f.write_home(".config/opencode/opencode.jsonc", "{\n  // OpenCode 配置\n  \"$schema\": \"https://opencode.ai/config.json\"\n}\n");

    store::save_common_rule(&f.ctx, "# 公共规则\n\n- 用中文回答\n").unwrap();
    store::save_override(&f.ctx, AgentId::Claude, "- Claude 专属补充").unwrap();
    f.add_loom_skill("alpha", "A");

    let mut hub = store::load_hub(&f.ctx).unwrap();
    hub.skills.insert("alpha".into(), [AgentId::Claude, AgentId::Codex].into());
    store::save_hub(&f.ctx, &hub).unwrap();

    let mut cat = store::load_catalog(&f.ctx).unwrap();
    cat.servers.insert(
        "codegraph".into(),
        McpEntry {
            server: McpServer {
                transport: McpTransport::Stdio,
                command: Some("codegraph".into()),
                args: vec!["serve".into(), "--mcp".into()],
                ..Default::default()
            },
            agents: all(),
        },
    );
    store::save_catalog(&f.ctx, &cat).unwrap();
    f
}

#[test]
fn dry_run_plan_has_diffs_and_writes_nothing() {
    let f = setup();
    let before = f.read_home(".claude/CLAUDE.md");
    let plan = plan_sync(&f.ctx, false).unwrap();
    assert_eq!(f.read_home(".claude/CLAUDE.md"), before, "plan_sync 只读");
    assert!(!f.home().join(".codex/AGENTS.md").exists());

    let claude = plan.agents.iter().find(|a| a.agent == AgentId::Claude).unwrap();
    assert_eq!(claude.status, AgentStatus::Pending);
    let rules = claude.files.iter().find(|f| f.category == "rules").unwrap();
    assert_eq!(rules.action, FileAction::Modify);
    assert!(rules.diff.contains("-旧的 Claude 规则"));
    assert!(rules.diff.contains("+# 公共规则"));
    assert!(rules.diff.contains("+- Claude 专属补充"));
    assert!(rules.diff.starts_with("--- a/~/.claude/CLAUDE.md\n+++ b/~/.claude/CLAUDE.md\n"));

    let codex = plan.agents.iter().find(|a| a.agent == AgentId::Codex).unwrap();
    let r = codex.files.iter().find(|f| f.category == "rules").unwrap();
    assert_eq!(r.action, FileAction::Create);
    let m = codex.files.iter().find(|f| f.category == "mcp").unwrap();
    assert!(m.diff.contains("+[mcp_servers.codegraph]"));
    assert_eq!(codex.skills.len(), 1);

    // Gemini：settings.json 中注入 mcpServers；Skills 未分发
    let gemini = plan.agents.iter().find(|a| a.agent == AgentId::Gemini).unwrap();
    assert!(gemini.rules_path.ends_with("GEMINI.md"), "未配置 context.fileName 时回落 GEMINI.md");
    assert!(gemini.skills.is_empty());
    assert!(plan.total_changes > 0);
    assert_eq!(plan.fingerprint.len(), 64);
}

#[cfg(unix)]
#[test]
fn apply_then_idempotent_then_rollback() {
    let f = setup();
    let plan = plan_sync(&f.ctx, false).unwrap();
    let report = apply_sync(&f.ctx, Some(&plan.fingerprint), false).unwrap();
    let backup_id = report.backup_id.clone().expect("应自动生成备份");

    // 规则已写入
    let claude_md = f.read_home(".claude/CLAUDE.md");
    assert!(claude_md.contains("# 公共规则") && claude_md.contains("Claude 专属补充"));
    assert_eq!(f.read_home(".codex/AGENTS.md"), "# 公共规则\n\n- 用中文回答\n");
    // MCP 已写入，且保留外部字段
    let cj = parse(&f.read_home(".claude.json")).unwrap();
    assert_eq!(cj["userID"], "u");
    assert_eq!(cj["mcpServers"]["external"]["command"], "ext");
    assert_eq!(cj["mcpServers"]["codegraph"]["args"][1], "--mcp");
    let toml = f.read_home(".codex/config.toml");
    assert!(toml.starts_with("# 我的 Codex 配置\nmodel = \"gpt-5.5\"\n\n[projects.\"/w\"]\ntrust_level = \"trusted\"\n"));
    assert!(toml.contains("command = \"ext\" # 外部服务"));
    let oc = f.read_home(".config/opencode/opencode.jsonc");
    assert!(oc.contains("// OpenCode 配置"));
    assert_eq!(parse(&oc).unwrap()["mcp"]["servers"]["codegraph"]["command"][0], "codegraph");
    // Skills 软链接
    assert!(is_symlink(&f.home().join(".claude/skills/alpha")));
    assert!(is_symlink(&f.home().join(".codex/skills/alpha")));
    assert!(!f.home().join(".agents/skills/alpha").exists());

    // 幂等：再次计划无任何变更，状态全部为已同步
    let plan2 = plan_sync(&f.ctx, false).unwrap();
    assert_eq!(plan2.total_changes, 0, "{:#?}", plan2.agents.iter().map(|a| (&a.agent, &a.files, &a.skills)).collect::<Vec<_>>());
    for a in plan2.agents.iter().filter(|agent| agent.enabled) {
        assert_eq!(a.status, AgentStatus::Synced, "{:?}", a.agent);
    }
    let claude = plan2.agents.iter().find(|a| a.agent == AgentId::Claude).unwrap();
    assert!(claude.rules_synced);
    assert_eq!((claude.mcp_synced, claude.mcp_desired), (1, 1));
    assert_eq!((claude.skills_synced, claude.skills_desired), (1, 1));

    // 一键回滚：恢复到同步前
    let rr = restore_backup(&f.ctx, &backup_id).unwrap();
    assert!(rr.restored > 0);
    assert_eq!(f.read_home(".claude/CLAUDE.md"), "旧的 Claude 规则\n");
    assert_eq!(f.read_home(".codex/config.toml"), CODEX_TOML);
    assert!(!f.home().join(".codex/AGENTS.md").exists(), "同步前不存在的文件应被删除");
    assert!(!f.home().join(".claude/skills/alpha").exists(), "新建的软链接应被移除");
    assert!(parse(&f.read_home(".claude.json")).unwrap()["mcpServers"].get("codegraph").is_none());
    // 回滚本身也生成了备份，可撤销
    let backups = list_backups(&f.ctx).unwrap();
    assert!(backups.iter().any(|b| b.id == rr.pre_restore_backup));
    restore_backup(&f.ctx, &rr.pre_restore_backup).unwrap();
    assert!(f.read_home(".claude/CLAUDE.md").contains("# 公共规则"));
    assert!(is_symlink(&f.home().join(".claude/skills/alpha")));
}

#[test]
fn fingerprint_mismatch_is_rejected() {
    let f = setup();
    let plan = plan_sync(&f.ctx, false).unwrap();
    // 预览后用户又改了公共规则
    store::save_common_rule(&f.ctx, "改过了\n").unwrap();
    let err = apply_sync(&f.ctx, Some(&plan.fingerprint), false).unwrap_err();
    assert!(err.to_string().contains("重新预览"));
    assert!(!f.home().join(".codex/AGENTS.md").exists(), "拒绝执行时不得写入");
}

fn skill_conflict_fixture() -> Fixture {
    let f = Fixture::new();
    f.add_loom_skill("alpha", "总库版本");
    f.write_home(".claude/skills/alpha/SKILL.md", "Agent 自装版本");
    let mut hub = store::load_hub(&f.ctx).unwrap();
    hub.skills.insert("alpha".into(), [AgentId::Claude].into());
    store::save_hub(&f.ctx, &hub).unwrap();
    f
}

#[cfg(unix)]
#[test]
fn overwrite_skill_conflict_backs_up_and_restores_the_original_directory() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::path::Path;

    let f = skill_conflict_fixture();
    let dir = f.home().join(".claude/skills");
    let target = dir.join("alpha");
    let library = f.ctx.skills_dir().join("alpha");
    f.write_home(".claude/skills/alpha/scripts/check.sh", "#!/bin/sh\n");
    fs::set_permissions(target.join("scripts"), fs::Permissions::from_mode(0o750)).unwrap();
    symlink("scripts/check.sh", target.join("run.sh")).unwrap();

    // 覆盖仅适用于普通目录，指向外部的软链接和占用同名位置的文件仍应跳过。
    let outside = f.home().join("outside");
    fs::create_dir(&outside).unwrap();
    symlink(&outside, dir.join("external")).unwrap();
    f.write_home(".claude/skills/file", "普通文件");
    let mut hub = store::load_hub(&f.ctx).unwrap();
    for name in ["external", "file"] {
        f.add_loom_skill(name, "总库版本");
        hub.skills.insert(name.into(), [AgentId::Claude].into());
    }
    store::save_hub(&f.ctx, &hub).unwrap();

    let skipped = plan_sync(&f.ctx, false).unwrap();
    assert_eq!(skipped.total_changes, 0);
    assert!(skipped.agents.iter().flat_map(|a| &a.skills).all(|s| s.action == SkillAction::Conflict));
    assert!(apply_sync(&f.ctx, Some(&skipped.fingerprint), false).unwrap().backup_id.is_none());
    assert!(!is_symlink(&target));
    assert_eq!(fs::read_to_string(target.join("SKILL.md")).unwrap(), "Agent 自装版本");

    let forced = plan_sync(&f.ctx, true).unwrap();
    let changes: Vec<_> = forced.agents.iter().flat_map(|a| &a.skills).collect();
    assert_eq!(forced.total_changes, 1);
    assert_eq!(changes.iter().find(|s| s.name == "alpha").unwrap().action, SkillAction::Overwrite);
    assert!(changes.iter().filter(|s| s.name != "alpha").all(|s| s.action == SkillAction::Conflict));
    assert!(apply_sync(&f.ctx, Some(&skipped.fingerprint), true).is_err());
    assert!(!is_symlink(&target));

    let report = apply_sync(&f.ctx, Some(&forced.fingerprint), true).unwrap();
    let id = report.backup_id.unwrap();
    let backup = load_manifest(&f.ctx, &id).unwrap();
    let saved = backup.entries.iter().find(|e| e.path == target).unwrap();
    assert_eq!(saved.kind, EntryKind::Dir);
    let snapshot = f.ctx.backups_dir().join(&id).join(saved.stored.as_ref().unwrap());
    assert_eq!(fs::read_to_string(snapshot.join("scripts/check.sh")).unwrap(), "#!/bin/sh\n");
    assert_eq!(fs::read_link(&target).unwrap(), library);
    assert_eq!(fs::read_link(dir.join("external")).unwrap(), outside);
    assert_eq!(fs::read_to_string(dir.join("file")).unwrap(), "普通文件");
    let state = store::load_state(&f.ctx).unwrap();
    let key = dir.display().to_string();
    assert_eq!(state.skill_dirs[&key]["alpha"].mode, store::ManagedMode::Symlink);

    restore_backup(&f.ctx, &id).unwrap();
    assert!(target.is_dir() && !is_symlink(&target));
    assert_eq!(fs::read_to_string(target.join("SKILL.md")).unwrap(), "Agent 自装版本");
    assert_eq!(fs::read_link(target.join("run.sh")).unwrap(), Path::new("scripts/check.sh"));
    assert_eq!(fs::read_to_string(target.join("run.sh")).unwrap(), "#!/bin/sh\n");
    assert_eq!(fs::metadata(target.join("scripts")).unwrap().permissions().mode() & 0o777, 0o750);
    assert!(store::load_state(&f.ctx).unwrap().skill_dirs.is_empty());
    assert!(library.join("SKILL.md").is_file());
}

#[test]
fn overwrite_option_changes_the_fingerprint_even_without_a_conflict() {
    let f = Fixture::new();
    let skipped = plan_sync(&f.ctx, false).unwrap();
    let forced = plan_sync(&f.ctx, true).unwrap();
    assert_eq!(skipped.total_changes, 0);
    assert_eq!(forced.total_changes, 0);
    assert_ne!(skipped.fingerprint, forced.fingerprint);
    assert!(apply_sync(&f.ctx, Some(&skipped.fingerprint), true).is_err());
    assert!(apply_sync(&f.ctx, Some(&forced.fingerprint), false).is_err());
}

#[test]
fn overwrite_skill_conflict_rejects_an_edited_target_after_preview() {
    let f = skill_conflict_fixture();
    let forced = plan_sync(&f.ctx, true).unwrap();
    f.write_home(".claude/skills/alpha/SKILL.md", "预览之后修改");
    assert!(apply_sync(&f.ctx, Some(&forced.fingerprint), true).is_err());
    assert_eq!(f.read_home(".claude/skills/alpha/SKILL.md"), "预览之后修改");
}

#[test]
fn overwrite_skill_conflict_stops_when_backup_fails() {
    let f = skill_conflict_fixture();
    let forced = plan_sync(&f.ctx, true).unwrap();
    let backups = f.ctx.backups_dir();
    fs::remove_dir(&backups).unwrap();
    fs::write(&backups, "阻止创建备份目录").unwrap();

    assert!(apply_sync(&f.ctx, Some(&forced.fingerprint), true).is_err());
    assert_eq!(f.read_home(".claude/skills/alpha/SKILL.md"), "Agent 自装版本");
    assert!(store::load_state(&f.ctx).unwrap().skill_dirs.is_empty());
}

#[test]
fn overwrite_skill_conflict_in_copy_mode_tracks_updates_to_the_library() {
    let f = skill_conflict_fixture();
    let mut hub = store::load_hub(&f.ctx).unwrap();
    hub.skill_sync_mode = SkillSyncMode::Copy;
    store::save_hub(&f.ctx, &hub).unwrap();
    let forced = plan_sync(&f.ctx, true).unwrap();
    apply_sync(&f.ctx, Some(&forced.fingerprint), true).unwrap();
    let dir = f.home().join(".claude/skills");
    assert!(!is_symlink(&dir.join("alpha")));
    let state = store::load_state(&f.ctx).unwrap();
    assert_eq!(state.skill_dirs[&dir.display().to_string()]["alpha"].mode, store::ManagedMode::Copy);

    let source = f.write_home("downloads/alpha/SKILL.md", "总库新版");
    import_skill_folder(&f.ctx, source.parent().unwrap(), true).unwrap();
    let update = plan_sync(&f.ctx, false).unwrap();
    assert!(update.agents.iter().flat_map(|a| &a.skills).any(|s| s.action == SkillAction::Update));
    apply_sync(&f.ctx, Some(&update.fingerprint), false).unwrap();
    assert_eq!(f.read_home(".claude/skills/alpha/SKILL.md"), "总库新版");
}

#[test]
fn removing_server_from_matrix_cleans_only_managed_entries() {
    let f = setup();
    let plan = plan_sync(&f.ctx, false).unwrap();
    apply_sync(&f.ctx, Some(&plan.fingerprint), false).unwrap();

    // 从 Claude 取消 codegraph，并从总库彻底删除（只留下 state 记录）
    let mut cat = store::load_catalog(&f.ctx).unwrap();
    cat.servers.get_mut("codegraph").unwrap().agents.remove(&AgentId::Claude);
    store::save_catalog(&f.ctx, &cat).unwrap();
    let plan = plan_sync(&f.ctx, false).unwrap();
    apply_sync(&f.ctx, Some(&plan.fingerprint), false).unwrap();
    let cj = parse(&f.read_home(".claude.json")).unwrap();
    assert!(cj["mcpServers"].get("codegraph").is_none());
    assert_eq!(cj["mcpServers"]["external"]["command"], "ext", "外部服务不受影响");

    cat.servers.clear();
    store::save_catalog(&f.ctx, &cat).unwrap();
    let plan = plan_sync(&f.ctx, false).unwrap();
    apply_sync(&f.ctx, Some(&plan.fingerprint), false).unwrap();
    let toml = f.read_home(".codex/config.toml");
    assert!(!toml.contains("codegraph"), "总库删除后，曾托管的条目应被清理");
    assert!(toml.contains("[mcp_servers.external]"));
}

#[test]
fn empty_rules_never_wipe_existing_files_and_undetected_agents_are_skipped() {
    let f = Fixture::new();
    fs::create_dir_all(f.home().join(".claude")).unwrap();
    f.write_home(".claude/CLAUDE.md", "用户已有规则\n");
    let plan = plan_sync(&f.ctx, false).unwrap();
    let claude = plan.agents.iter().find(|a| a.agent == AgentId::Claude).unwrap();
    assert!(claude.files.iter().all(|f| f.category != "rules"));
    assert!(claude.warnings.iter().any(|w| w.contains("跳过规则同步")));
    let codex = plan.agents.iter().find(|a| a.agent == AgentId::Codex).unwrap();
    assert_eq!(codex.status, AgentStatus::Undetected);
    apply_sync(&f.ctx, None, false).unwrap();
    assert_eq!(f.read_home(".claude/CLAUDE.md"), "用户已有规则\n");
    assert!(!f.home().join(".codex").exists(), "未检测到的 Agent 不应被创建目录");
}

#[test]
fn disabled_agent_is_not_touched() {
    let f = setup();
    let mut hub = store::load_hub(&f.ctx).unwrap();
    hub.agents.get_mut(&AgentId::Codex).unwrap().enabled = false;
    store::save_hub(&f.ctx, &hub).unwrap();
    let plan = plan_sync(&f.ctx, false).unwrap();
    apply_sync(&f.ctx, Some(&plan.fingerprint), false).unwrap();
    assert_eq!(f.read_home(".codex/config.toml"), CODEX_TOML);
    assert!(!f.home().join(".codex/AGENTS.md").exists());
}

#[cfg(unix)]
#[test]
fn symlinked_rule_file_is_written_through_and_shared_targets_deduped() {
    // 模拟本机常见布局：~/.gemini/AGENTS.md -> ~/.codex/AGENTS.md
    let f = setup();
    f.write_home(".codex/AGENTS.md", "旧\n");
    std::os::unix::fs::symlink(f.home().join(".codex/AGENTS.md"), f.home().join(".gemini/AGENTS.md")).unwrap();
    let plan = plan_sync(&f.ctx, false).unwrap();
    let gemini = plan.agents.iter().find(|a| a.agent == AgentId::Gemini).unwrap();
    assert!(gemini.rules_path.ends_with("AGENTS.md"));
    let g_rules = gemini.files.iter().find(|x| x.category == "rules").unwrap();
    assert_eq!(g_rules.action, FileAction::Unchanged, "与 Codex 共享同一物理文件，由 Codex 负责写入");
    apply_sync(&f.ctx, Some(&plan.fingerprint), false).unwrap();
    assert!(is_symlink(&f.home().join(".gemini/AGENTS.md")), "软链接本身应保留");
    assert_eq!(f.read_home(".codex/AGENTS.md"), "# 公共规则\n\n- 用中文回答\n");
}

#[test]
fn backup_restore_preserves_file_permissions_semantics() {
    let f = setup();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let p = f.home().join(".claude.json");
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        let plan = plan_sync(&f.ctx, false).unwrap();
        apply_sync(&f.ctx, Some(&plan.fingerprint), false).unwrap();
        let mode = fs::metadata(&p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "写入后不应放宽含密钥文件的权限");
    }
}
