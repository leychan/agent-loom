//! 本机规则文件直编测试：读取（含软链信息）、保存自动备份、断开软链、停用 Agent 拒绝写入。

mod common;

use std::fs;

use agent_loom_lib::backup::{list_backups, restore_backup};
use agent_loom_lib::fsutil::is_symlink;
use agent_loom_lib::local_rules::{read_agent_local_rule, save_agent_local_rule};
use agent_loom_lib::model::AgentId;
use agent_loom_lib::store;
use common::Fixture;

#[test]
fn read_missing_and_existing_file() {
    let f = Fixture::new();
    f.install_all_agents();
    let info = read_agent_local_rule(&f.ctx, AgentId::Codex).unwrap();
    assert!(!info.exists);
    assert!(!info.is_symlink);
    assert_eq!(info.content, "");
    assert_eq!(info.display_path, "~/.codex/AGENTS.md");
    assert!(info.enabled && info.detected);
    assert!(!f.home().join(".codex/AGENTS.md").exists(), "读取不得创建文件");

    f.write_home(".claude/CLAUDE.md", "# 我的规则\n");
    let info = read_agent_local_rule(&f.ctx, AgentId::Claude).unwrap();
    assert!(info.exists);
    assert_eq!(info.content, "# 我的规则\n");
    assert_eq!(info.path, f.home().join(".claude/CLAUDE.md"));
}

#[test]
fn read_reports_camel_case_symlink_target() {
    let f = Fixture::new();
    f.install_all_agents();
    f.write_home(".codex/AGENTS.md", "共享规则\n");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(f.home().join(".codex/AGENTS.md"), f.home().join(".gemini/AGENTS.md")).unwrap();
        let info = read_agent_local_rule(&f.ctx, AgentId::Gemini).unwrap();
        assert!(info.is_symlink);
        assert_eq!(info.symlink_target.as_deref(), Some(f.home().join(".codex/AGENTS.md").as_path()));
        assert_eq!(info.symlink_target_display.as_deref(), Some("~/.codex/AGENTS.md"));
        assert_eq!(info.content, "共享规则\n");
        // 前端约定字段为 camelCase
        let json = serde_json::to_value(&info).unwrap();
        assert!(json.get("symlinkTarget").is_some());
        assert!(json.get("isSymlink").is_some());
    }
}

#[test]
fn save_creates_backup_parent_dir_and_can_rollback() {
    let f = Fixture::new();
    f.install_all_agents();
    // OpenCode 目录存在但规则文件不存在；用路径覆盖指向一个尚不存在的子目录，验证自动建父目录
    let mut hub = store::load_hub(&f.ctx).unwrap();
    hub.agents.get_mut(&AgentId::Opencode).unwrap().rules_path = Some("~/.config/opencode/nested/dir/AGENTS.md".into());
    store::save_hub(&f.ctx, &hub).unwrap();

    let rep = save_agent_local_rule(&f.ctx, AgentId::Opencode, "新规则\n", false).unwrap();
    assert!(!rep.backup_id.is_empty());
    assert_eq!(f.read_home(".config/opencode/nested/dir/AGENTS.md"), "新规则\n");
    // 备份中记录"原本不存在"，回滚后文件被删除
    let backups = list_backups(&f.ctx).unwrap();
    let b = backups.iter().find(|b| b.id == rep.backup_id).unwrap();
    assert!(b.reason.contains("本机规则直编"));
    restore_backup(&f.ctx, &rep.backup_id).unwrap();
    assert!(!f.home().join(".config/opencode/nested/dir/AGENTS.md").exists());

    // 覆盖已有文件：回滚恢复旧内容
    f.write_home(".claude/CLAUDE.md", "旧内容\n");
    let rep = save_agent_local_rule(&f.ctx, AgentId::Claude, "新内容\n", false).unwrap();
    assert_eq!(f.read_home(".claude/CLAUDE.md"), "新内容\n");
    restore_backup(&f.ctx, &rep.backup_id).unwrap();
    assert_eq!(f.read_home(".claude/CLAUDE.md"), "旧内容\n");
}

#[cfg(unix)]
#[test]
fn save_through_symlink_keeps_link_and_updates_target() {
    let f = Fixture::new();
    f.install_all_agents();
    f.write_home(".codex/AGENTS.md", "共享\n");
    std::os::unix::fs::symlink(f.home().join(".codex/AGENTS.md"), f.home().join(".gemini/AGENTS.md")).unwrap();
    let rep = save_agent_local_rule(&f.ctx, AgentId::Gemini, "改共享\n", false).unwrap();
    assert!(!rep.unlinked);
    assert!(is_symlink(&f.home().join(".gemini/AGENTS.md")), "默认保留软链接");
    assert_eq!(f.read_home(".codex/AGENTS.md"), "改共享\n", "写入软链接指向的真实文件");
    // 回滚恢复真实文件内容
    restore_backup(&f.ctx, &rep.backup_id).unwrap();
    assert_eq!(f.read_home(".codex/AGENTS.md"), "共享\n");
    assert!(is_symlink(&f.home().join(".gemini/AGENTS.md")));
}

#[cfg(unix)]
#[test]
fn unlink_symlink_writes_standalone_file_and_rollback_restores_link() {
    let f = Fixture::new();
    f.install_all_agents();
    f.write_home(".codex/AGENTS.md", "共享\n");
    let link = f.home().join(".gemini/AGENTS.md");
    std::os::unix::fs::symlink(f.home().join(".codex/AGENTS.md"), &link).unwrap();

    let rep = save_agent_local_rule(&f.ctx, AgentId::Gemini, "Gemini 独立规则\n", true).unwrap();
    assert!(rep.unlinked);
    assert!(!is_symlink(&link), "软链接已断开，成为普通文件");
    assert_eq!(fs::read_to_string(&link).unwrap(), "Gemini 独立规则\n");
    assert_eq!(f.read_home(".codex/AGENTS.md"), "共享\n", "原软链目标不受影响");

    // 一键回滚：恢复为指向原目标的软链接
    restore_backup(&f.ctx, &rep.backup_id).unwrap();
    assert!(is_symlink(&link));
    assert_eq!(fs::read_to_string(&link).unwrap(), "共享\n");

    // 非软链时 unlink_symlink=true 不产生影响
    let rep = save_agent_local_rule(&f.ctx, AgentId::Claude, "x\n", true).unwrap();
    assert!(!rep.unlinked);
}

#[cfg(unix)]
#[test]
fn save_preserves_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.install_all_agents();
    let p = f.write_home(".claude/CLAUDE.md", "a\n");
    fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
    save_agent_local_rule(&f.ctx, AgentId::Claude, "b\n", false).unwrap();
    assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn disabled_agent_is_read_only() {
    let f = Fixture::new();
    f.install_all_agents();
    f.write_home(".codex/AGENTS.md", "原样\n");
    let mut hub = store::load_hub(&f.ctx).unwrap();
    hub.agents.get_mut(&AgentId::Codex).unwrap().enabled = false;
    store::save_hub(&f.ctx, &hub).unwrap();

    let info = read_agent_local_rule(&f.ctx, AgentId::Codex).unwrap();
    assert!(!info.enabled);
    assert_eq!(info.content, "原样\n");
    let err = save_agent_local_rule(&f.ctx, AgentId::Codex, "改", false).unwrap_err();
    assert!(err.to_string().contains("停用"));
    assert_eq!(f.read_home(".codex/AGENTS.md"), "原样\n");
    assert!(list_backups(&f.ctx).unwrap().is_empty(), "拒绝写入时不产生备份");
}
