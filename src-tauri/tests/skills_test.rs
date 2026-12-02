//! Skills：frontmatter 解析、软链接同步、受管复制降级、只清理托管条目。

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use agent_loom_lib::backup::{list_backups, restore_backup, EntryKind};
use agent_loom_lib::fsutil::{hash_dir, is_symlink};
use agent_loom_lib::model::SkillSyncMode;
use agent_loom_lib::skills::{
    apply_skill_change, apply_skill_change_with, import_skill_folder, parse_frontmatter, plan_skill_dir, SkillAction,
};
use agent_loom_lib::store::{ManagedMode, ManagedSkill};
use common::{skill_md, write, Fixture};

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|s| s.to_string()).collect()
}

#[test]
fn frontmatter_parsing() {
    assert_eq!(
        parse_frontmatter("---\nname: pdf\ndescription: \"处理 PDF: 合并/拆分\"\n---\n# x"),
        (Some("pdf".into()), Some("处理 PDF: 合并/拆分".into()))
    );
    let folded = "---\nname: 'docx'\ndescription: >\n  第一行\n  第二行\nlicense: MIT\n---\n";
    assert_eq!(parse_frontmatter(folded), (Some("docx".into()), Some("第一行 第二行".into())));
    assert_eq!(parse_frontmatter("# 没有 frontmatter"), (None, None));
}

#[cfg(unix)]
#[test]
fn symlink_sync_and_safe_cleanup() {
    let f = Fixture::new();
    f.add_loom_skill("alpha", "A");
    f.add_loom_skill("beta", "B");
    let dir = f.home().join(".claude/skills");
    // 用户自装的 skill（未纳管），任何情况下都不应被删除
    write(&dir.join("my-own/SKILL.md"), &skill_md("my-own", "自装"));

    let known = set(&["alpha", "beta"]);
    let plan = plan_skill_dir(&f.ctx, &dir, &set(&["alpha", "beta"]), &known, &BTreeMap::new(), SkillSyncMode::Auto, false).unwrap();
    assert!(plan.iter().all(|c| c.action == SkillAction::Link));
    let mut managed = BTreeMap::new();
    for c in &plan {
        let (rec, _) = apply_skill_change(&f.ctx, c, SkillSyncMode::Auto, None).unwrap();
        managed.insert(c.name.clone(), rec.unwrap());
    }
    assert!(is_symlink(&dir.join("alpha")));
    assert!(dir.join("alpha/SKILL.md").is_file(), "软链接应可访问内容");

    // 再次计划：全部 Unchanged
    let plan = plan_skill_dir(&f.ctx, &dir, &set(&["alpha", "beta"]), &known, &managed, SkillSyncMode::Auto, false).unwrap();
    assert!(plan.iter().all(|c| c.action == SkillAction::Unchanged), "{plan:?}");

    // 关闭 beta：只删除托管软链接，自装 skill 不动
    let plan = plan_skill_dir(&f.ctx, &dir, &set(&["alpha"]), &known, &managed, SkillSyncMode::Auto, false).unwrap();
    let removes: Vec<_> = plan.iter().filter(|c| c.action == SkillAction::Remove).collect();
    assert_eq!(removes.len(), 1);
    assert_eq!(removes[0].name, "beta");
    for c in &plan {
        apply_skill_change(&f.ctx, c, SkillSyncMode::Auto, managed.get(&c.name)).unwrap();
    }
    assert!(!dir.join("beta").exists());
    assert!(dir.join("my-own/SKILL.md").is_file());
    // 删除软链接不能误删真源
    assert!(f.ctx.skills_dir().join("beta/SKILL.md").is_file());
}

#[test]
fn copy_fallback_when_symlink_fails() {
    let f = Fixture::new();
    f.add_loom_skill("alpha", "A");
    let dir = f.home().join(".codex/skills");
    let plan = plan_skill_dir(&f.ctx, &dir, &set(&["alpha"]), &set(&["alpha"]), &BTreeMap::new(), SkillSyncMode::Auto, false).unwrap();
    assert_eq!(plan[0].action, SkillAction::Link);

    // 模拟 Windows 无软链权限：linker 总是失败
    let failing = |_: &std::path::Path, _: &std::path::Path| -> std::io::Result<()> {
        Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "模拟：无软链权限"))
    };
    let (rec, note) = apply_skill_change_with(&f.ctx, &plan[0], SkillSyncMode::Auto, None, &failing).unwrap();
    let rec = rec.unwrap();
    assert_eq!(rec.mode, ManagedMode::Copy);
    assert!(note.unwrap().contains("降级"));
    let target = dir.join("alpha");
    assert!(!is_symlink(&target) && target.join("SKILL.md").is_file());
    assert_eq!(rec.hash.as_deref(), Some(hash_dir(&target).unwrap().as_str()), "manifest 记录内容哈希");

    // 真源更新后：受管副本被识别为需要 Update
    let mut managed = BTreeMap::new();
    managed.insert("alpha".to_string(), rec.clone());
    write(&f.ctx.skills_dir().join("alpha/extra.md"), "新增文件");
    let plan = plan_skill_dir(&f.ctx, &dir, &set(&["alpha"]), &set(&["alpha"]), &managed, SkillSyncMode::Auto, false).unwrap();
    assert_eq!(plan[0].action, SkillAction::Update);
    // Auto 模式下更新受管副本时继续保持复制（不在两种模式间来回切换）
    let (rec2, _) = apply_skill_change_with(&f.ctx, &plan[0], SkillSyncMode::Auto, Some(&rec), &failing).unwrap();
    assert_eq!(rec2.unwrap().mode, ManagedMode::Copy);
    assert!(target.join("extra.md").is_file());

    // 关闭分发：受管副本被删除
    let plan = plan_skill_dir(&f.ctx, &dir, &set(&[]), &set(&["alpha"]), &managed, SkillSyncMode::Auto, false).unwrap();
    assert_eq!(plan[0].action, SkillAction::Remove);
    apply_skill_change(&f.ctx, &plan[0], SkillSyncMode::Auto, Some(&rec)).unwrap();
    assert!(!target.exists());
}

#[test]
fn explicit_copy_mode() {
    let f = Fixture::new();
    f.add_loom_skill("alpha", "A");
    let dir = f.home().join(".agents/skills");
    let plan = plan_skill_dir(&f.ctx, &dir, &set(&["alpha"]), &set(&["alpha"]), &BTreeMap::new(), SkillSyncMode::Copy, false).unwrap();
    assert_eq!(plan[0].action, SkillAction::Copy);
    let (rec, _) = apply_skill_change(&f.ctx, &plan[0], SkillSyncMode::Copy, None).unwrap();
    assert_eq!(rec.unwrap().mode, ManagedMode::Copy);
    assert!(!is_symlink(&dir.join("alpha")));
}

#[test]
fn unmanaged_conflict_is_skipped_and_identical_is_adopted() {
    let f = Fixture::new();
    f.add_loom_skill("same", "S");
    f.add_loom_skill("diff", "D");
    let dir = f.home().join(".claude/skills");
    // 内容一致的未托管目录
    fs::create_dir_all(dir.join("same")).unwrap();
    fs::copy(f.ctx.skills_dir().join("same/SKILL.md"), dir.join("same/SKILL.md")).unwrap();
    // 内容不同的未托管目录
    write(&dir.join("diff/SKILL.md"), "用户自己改过的版本");

    let plan = plan_skill_dir(&f.ctx, &dir, &set(&["same", "diff"]), &set(&["same", "diff"]), &BTreeMap::new(), SkillSyncMode::Auto, false).unwrap();
    let by: BTreeMap<_, _> = plan.iter().map(|c| (c.name.as_str(), c.action)).collect();
    assert_eq!(by["same"], SkillAction::Adopt);
    assert_eq!(by["diff"], SkillAction::Conflict);
    for c in &plan {
        apply_skill_change(&f.ctx, c, SkillSyncMode::Auto, None).unwrap();
    }
    assert_eq!(fs::read_to_string(dir.join("diff/SKILL.md")).unwrap(), "用户自己改过的版本", "冲突项绝不覆盖");

    // 未分发且未托管的同名目录：不清理
    let managed: BTreeMap<String, ManagedSkill> = BTreeMap::new();
    let plan = plan_skill_dir(&f.ctx, &dir, &set(&[]), &set(&["diff"]), &managed, SkillSyncMode::Auto, false).unwrap();
    assert!(plan.iter().all(|c| c.name != "diff"));
}

#[test]
fn import_skill_from_folder() {
    let f = Fixture::new();
    let src = f.home().join("downloads/cool-skill");
    write(&src.join("SKILL.md"), &skill_md("cool-skill", "酷"));
    write(&src.join("scripts/run.sh"), "echo hi");
    let name = import_skill_folder(&f.ctx, &src, false).unwrap();
    assert_eq!(name, "cool-skill");
    assert!(f.ctx.skills_dir().join("cool-skill/scripts/run.sh").is_file());
    // 同名再次导入：默认拒绝
    assert!(import_skill_folder(&f.ctx, &src, false).is_err());
    // 没有 SKILL.md 的文件夹被拒绝
    let bad = f.home().join("downloads/bad");
    write(&bad.join("README.md"), "x");
    assert!(import_skill_folder(&f.ctx, &bad, false).is_err());
}

#[test]
fn overwrite_import_backs_up_and_replaces_an_existing_skill() {
    let f = Fixture::new();
    let dst = f.add_loom_skill("alpha", "旧版");
    let old_skill = fs::read_to_string(dst.join("SKILL.md")).unwrap();
    write(&dst.join("scripts/old.sh"), "旧版脚本");
    let src = f.home().join("downloads/alpha");
    write(&src.join("SKILL.md"), "新版");
    write(&src.join("scripts/new.sh"), "新版脚本");

    assert!(import_skill_folder(&f.ctx, &src, false).is_err());
    assert_eq!(fs::read_to_string(dst.join("SKILL.md")).unwrap(), old_skill);
    assert!(list_backups(&f.ctx).unwrap().is_empty());

    #[cfg(unix)]
    let link = {
        let link = f.home().join("alpha-link");
        std::os::unix::fs::symlink(&dst, &link).unwrap();
        link
    };
    assert_eq!(import_skill_folder(&f.ctx, &src, true).unwrap(), "alpha");
    assert_eq!(fs::read_to_string(dst.join("SKILL.md")).unwrap(), "新版");
    assert_eq!(fs::read_to_string(dst.join("scripts/new.sh")).unwrap(), "新版脚本");
    assert!(!dst.join("scripts/old.sh").exists());
    #[cfg(unix)]
    assert_eq!(fs::read_to_string(link.join("SKILL.md")).unwrap(), "新版");

    let backups = list_backups(&f.ctx).unwrap();
    assert_eq!(backups.len(), 1);
    let entry = &backups[0].entries[0];
    assert_eq!(entry.path, dst);
    assert_eq!(entry.kind, EntryKind::Dir);
    restore_backup(&f.ctx, &backups[0].id).unwrap();
    assert_eq!(fs::read_to_string(dst.join("SKILL.md")).unwrap(), old_skill);
    assert_eq!(fs::read_to_string(dst.join("scripts/old.sh")).unwrap(), "旧版脚本");
    assert!(!dst.join("scripts/new.sh").exists());
}

#[test]
fn overwrite_import_leaves_the_old_skill_in_place_when_backup_fails() {
    let f = Fixture::new();
    let dst = f.add_loom_skill("alpha", "旧版");
    let old_skill = fs::read_to_string(dst.join("SKILL.md")).unwrap();
    let src = f.home().join("downloads/alpha");
    write(&src.join("SKILL.md"), "新版");
    let backups = f.ctx.backups_dir();
    fs::remove_dir(&backups).unwrap();
    fs::write(&backups, "阻止创建备份目录").unwrap();

    assert!(import_skill_folder(&f.ctx, &src, true).is_err());
    assert_eq!(fs::read_to_string(dst.join("SKILL.md")).unwrap(), old_skill);
}
