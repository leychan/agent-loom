//! Skills 技能库：扫描真源、解析 SKILL.md frontmatter、导入，以及按目录生成 / 执行同步操作。
//!
//! 同步策略（安全第一）：
//! - 按**单个 skill 子目录**建软链接：`<agent skills 目录>/<name>` -> `~/.agent-loom/skills/<name>`；
//! - 软链失败（如 Windows 无权限）或用户选择复制模式时，降级为"受管目录复制"，
//!   并在 `state.json` 中记录内容哈希（manifest）；
//! - 只清理本工具托管过的软链接 / 副本。未托管的普通目录内容一致时可接管，
//!   内容不同时默认跳过，用户明确选择覆盖时才会在备份后替换。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::backup::{create_backup, BackupTarget};
use crate::error::{LoomError, LoomResult};
use crate::fsutil::{
    copy_dir_all, exists_no_follow, hash_dir, is_symlink, latest_modified_in, normalize,
    read_link_abs, read_text_opt, remove_path, symlink_dir,
};
use crate::model::{AgentId, HubConfig, SkillSyncMode};
use crate::paths::LoomContext;
use crate::store::{ManagedMode, ManagedSkill};

/// 总库中的一个 Skill（返回给前端的列表项）。
#[derive(Debug, Clone, Serialize)]
pub struct SkillInfo {
    /// 目录名（唯一标识）
    pub name: String,
    /// frontmatter 中的 name（可能与目录名不同）
    pub title: Option<String>,
    pub description: Option<String>,
    pub path: PathBuf,
    pub has_skill_md: bool,
    pub agents: BTreeSet<AgentId>,
    pub modified: Option<String>,
}

/// 解析 SKILL.md 开头的 YAML frontmatter，返回（name, description）。
///
/// 只实现所需的最小子集：`key: value`、带引号的值、以及 `|` / `>` 多行块。
pub fn parse_frontmatter(text: &str) -> (Option<String>, Option<String>) {
    let text = text.trim_start_matches('\u{feff}');
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return (None, None);
    }
    let body: Vec<&str> = lines.take_while(|l| l.trim() != "---").collect();
    let mut name = None;
    let mut desc = None;
    let mut i = 0;
    while i < body.len() {
        let line = body[i];
        i += 1;
        if line.starts_with(' ') || line.starts_with('\t') {
            continue;
        }
        let Some((k, v)) = line.split_once(':') else { continue };
        let key = k.trim();
        let mut val = v.trim().to_string();
        if val == "|" || val == ">" || val == "|-" || val == ">-" {
            // 多行块：收集后续缩进行
            let folded = val.starts_with('>');
            let mut parts = Vec::new();
            while i < body.len() && (body[i].starts_with(' ') || body[i].starts_with('\t') || body[i].trim().is_empty()) {
                parts.push(body[i].trim());
                i += 1;
            }
            val = if folded { parts.join(" ") } else { parts.join("\n") }.trim().to_string();
        } else if (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
            || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2)
        {
            val = val[1..val.len() - 1].to_string();
        }
        match key {
            "name" => name = Some(val),
            "description" => desc = Some(val),
            _ => {}
        }
    }
    (name.filter(|s| !s.is_empty()), desc.filter(|s| !s.is_empty()))
}

/// 读取某个 skill 目录的信息（目录名 + frontmatter）。
pub fn read_skill_meta(dir: &Path) -> (bool, Option<String>, Option<String>) {
    match read_text_opt(&dir.join("SKILL.md")) {
        Ok(Some(t)) => {
            let (n, d) = parse_frontmatter(&t);
            (true, n, d)
        }
        _ => (false, None, None),
    }
}

/// 列出某个目录下的所有 skill 子目录名（跟随软链接，忽略隐藏目录与普通文件）。
pub fn list_skill_dirs(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            if e.path().is_dir() {
                out.push(name);
            }
        }
    }
    out.sort();
    out
}

/// 列出总库中的全部 Skill。
pub fn list_skills(ctx: &LoomContext, hub: &HubConfig) -> Vec<SkillInfo> {
    let root = ctx.skills_dir();
    list_skill_dirs(&root)
        .into_iter()
        .map(|name| {
            let path = root.join(&name);
            let (has, title, description) = read_skill_meta(&path);
            SkillInfo {
                agents: hub.skills.get(&name).cloned().unwrap_or_default(),
                modified: latest_modified_in(&path).map(|d| d.to_rfc3339()),
                name,
                title,
                description,
                path,
                has_skill_md: has,
            }
        })
        .collect()
}

/// 校验 skill 名称（只能是单级目录名）。
pub fn validate_skill_name(name: &str) -> LoomResult<()> {
    if name.trim().is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name == "."
        || name == ".."
        || name.starts_with('.')
    {
        return Err(LoomError::Invalid(format!("非法的 Skill 名称：{name}")));
    }
    Ok(())
}

/// 从本地文件夹导入一个 Skill 到总库（复制）。返回 skill 名称。
///
/// - `src` 必须包含 `SKILL.md`；
/// - 目标同名目录已存在时，只有 `overwrite == true` 才会备份并替换。
pub fn import_skill_folder(ctx: &LoomContext, src: &Path, overwrite: bool) -> LoomResult<String> {
    let src = fs::canonicalize(src).map_err(LoomError::io(src))?;
    if !src.join("SKILL.md").is_file() {
        return Err(LoomError::Invalid(format!(
            "所选文件夹中没有 SKILL.md：{}",
            src.display()
        )));
    }
    let name = src
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| LoomError::Invalid("无法确定 Skill 名称".into()))?;
    validate_skill_name(&name)?;
    let dst = ctx.skills_dir().join(&name);
    if normalize(&dst) == src {
        return Ok(name);
    }
    // 导入源不能包含用于暂存新版的总库，否则复制时会再次遍历暂存目录。
    if normalize(&ctx.skills_dir()).starts_with(&src) {
        return Err(LoomError::Invalid("所选文件夹包含总库，无法导入".into()));
    }
    let replacing = exists_no_follow(&dst);
    if replacing && !overwrite {
        return Err(LoomError::Conflict(format!("总库中已存在同名 Skill：{name}")));
    }
    replace_skill_entry(&dst, replacing, |staged| {
        // 先确认新版可完整复制，备份成功后才移动总库中的旧版。
        copy_dir_all(&src, staged)?;
        if replacing {
            create_backup(
                ctx,
                &format!("覆盖更新 Skill {name} 前自动备份"),
                &[BackupTarget::entry(&dst, format!("总库 Skill {name}"))],
            )?;
        }
        Ok(())
    })?;
    Ok(name)
}

/// 在同一文件系统准备新条目。安装失败时，将刚移走的原条目移回原位。
pub(crate) fn replace_skill_entry<T>(
    target: &Path,
    replacing: bool,
    prepare: impl FnOnce(&Path) -> LoomResult<T>,
) -> LoomResult<T> {
    let parent = target
        .parent()
        .ok_or_else(|| LoomError::Invalid(format!("无效 Skill 路径：{}", target.display())))?;
    fs::create_dir_all(parent).map_err(LoomError::io(parent))?;
    let temp = tempfile::Builder::new()
        .prefix(".agent-loom-skill-")
        .tempdir_in(parent)
        .map_err(LoomError::io(parent))?;
    let staged = temp.path().join("new");
    let result = prepare(&staged)?;
    let previous = temp.path().join("previous");
    if replacing {
        // 支持目录交换的文件系统可一步安装新版，已有软链始终能读到完整版本。
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            use rustix::fs::{renameat_with, RenameFlags, CWD};
            use rustix::io::Errno;
            match renameat_with(CWD, &staged, CWD, target, RenameFlags::EXCHANGE) {
                Ok(()) => return Ok(result),
                Err(Errno::NOSYS | Errno::INVAL | Errno::NOTSUP) => {}
                Err(error) => return Err(LoomError::io(target)(error.into())),
            }
        }
        fs::rename(target, &previous).map_err(LoomError::io(target))?;
    } else if exists_no_follow(target) {
        return Err(LoomError::Conflict(format!("目标已存在：{}", target.display())));
    }
    if let Err(error) = fs::rename(&staged, target) {
        if replacing {
            if let Err(restore_error) = fs::rename(&previous, target) {
                let previous = temp.keep().join("previous");
                return Err(LoomError::Invalid(format!(
                    "安装 Skill 失败（{error}），无法移回原目录（{restore_error}），原目录保留在 {}",
                    previous.display()
                )));
            }
        }
        return Err(LoomError::io(target)(error));
    }
    Ok(result)
}

// ---------------------------------------------------------------------------
// 同步计划
// ---------------------------------------------------------------------------

/// 单个 Skill 在目标目录上的操作。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SkillAction {
    /// 新建软链接
    Link,
    /// 新建受管副本
    Copy,
    /// 更新受管副本（内容变化）或切换托管方式
    Update,
    /// 接管内容与真源一致的未托管目录（备份后替换）
    Adopt,
    /// 按用户选择，在备份后覆盖内容不同的未托管普通目录
    Overwrite,
    /// 修复指向错误位置的托管软链接
    Relink,
    /// 删除托管的软链接 / 副本
    Remove,
    /// 目标已有未托管的同名 Skill 且内容不同：跳过
    Conflict,
    /// 已同步，无需操作
    Unchanged,
}

impl SkillAction {
    /// 是否会修改文件系统。
    pub fn is_change(self) -> bool {
        !matches!(self, SkillAction::Conflict | SkillAction::Unchanged)
    }
}

/// 一条 Skill 同步操作。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillChange {
    pub name: String,
    pub action: SkillAction,
    pub target: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// 将覆盖前的目录内容和总库版本都纳入计划指纹。
    #[serde(skip)]
    pub(crate) overwrite_hashes: Option<(String, String)>,
}

/// 判断软链接是否指向总库中的该 skill。
fn links_to(link: &Path, src: &Path) -> bool {
    read_link_abs(link).is_some_and(|t| normalize(&t) == normalize(src))
}

/// 判断软链接是否指向总库目录内（任意 skill）。
fn links_into(link: &Path, root: &Path) -> bool {
    read_link_abs(link).is_some_and(|t| normalize(&t).starts_with(normalize(root)))
}

/// 为一个 Agent Skills 目录生成同步计划。
///
/// - `desired`：应出现在该目录中的 skill 名称；
/// - `known`：总库中全部 skill 名称（用于识别"已关闭分发"的托管软链）；
/// - `managed`：state.json 中记录的该目录托管条目。
pub fn plan_skill_dir(
    ctx: &LoomContext,
    dir: &Path,
    desired: &BTreeSet<String>,
    known: &BTreeSet<String>,
    managed: &BTreeMap<String, ManagedSkill>,
    mode: SkillSyncMode,
    overwrite_skill_conflicts: bool,
) -> LoomResult<Vec<SkillChange>> {
    let root = ctx.skills_dir();
    let mut out = Vec::new();
    let fresh = if mode == SkillSyncMode::Copy { SkillAction::Copy } else { SkillAction::Link };

    for name in desired {
        let src = root.join(name);
        let target = dir.join(name);
        let mut overwrite_hashes = None;
        let (action, note): (SkillAction, Option<String>) = if !exists_no_follow(&target) {
            (fresh, None)
        } else if is_symlink(&target) {
            if links_to(&target, &src) {
                if mode == SkillSyncMode::Copy {
                    (SkillAction::Update, Some("切换为受管复制".into()))
                } else {
                    (SkillAction::Unchanged, None)
                }
            } else if links_into(&target, &root) || managed.contains_key(name) {
                (SkillAction::Relink, Some("托管软链接指向已变化，将重新链接".into()))
            } else {
                (SkillAction::Conflict, Some("目标是指向外部的软链接（未纳管），已跳过".into()))
            }
        } else if target.is_dir() {
            let target_hash = hash_dir(&target)?;
            let source_hash = hash_dir(&src)?;
            let same = target_hash == source_hash;
            match managed.get(name) {
                Some(m) if m.mode == ManagedMode::Copy => {
                    if !same {
                        (SkillAction::Update, Some("受管副本内容与真源不一致，将更新".into()))
                    } else if mode == SkillSyncMode::Symlink {
                        (SkillAction::Update, Some("切换为软链接".into()))
                    } else {
                        (SkillAction::Unchanged, None)
                    }
                }
                _ if same => (SkillAction::Adopt, Some("未纳管但内容与真源一致，将接管（原目录先备份）".into())),
                _ if overwrite_skill_conflicts => {
                    overwrite_hashes = Some((target_hash, source_hash));
                    let replacement = if mode == SkillSyncMode::Copy {
                        "将覆盖为总库的受管副本（会备份）"
                    } else {
                        "将覆盖并链接总库（会备份）"
                    };
                    (SkillAction::Overwrite, Some(replacement.into()))
                }
                _ => (SkillAction::Conflict, Some("目标已存在未纳管的同名 Skill 且内容不同，已跳过".into())),
            }
        } else {
            (SkillAction::Conflict, Some("目标位置是普通文件，已跳过".into()))
        };
        out.push(SkillChange { name: name.clone(), action, target, note, overwrite_hashes });
    }

    // 清理：曾托管或总库已知、但当前未分发到此目录的 skill
    let candidates: BTreeSet<&String> = managed.keys().chain(known.iter()).collect();
    for name in candidates {
        if desired.contains(name) {
            continue;
        }
        let target = dir.join(name);
        if !exists_no_follow(&target) {
            continue;
        }
        let ours = if is_symlink(&target) {
            links_into(&target, &root) || managed.get(name).is_some_and(|m| m.mode == ManagedMode::Symlink)
        } else {
            managed.get(name).is_some_and(|m| m.mode == ManagedMode::Copy)
        };
        if ours {
            out.push(SkillChange {
                name: name.clone(),
                action: SkillAction::Remove,
                target,
                note: None,
                overwrite_hashes: None,
            });
        }
    }
    Ok(out)
}

/// 执行一条 Skill 同步操作，返回执行后的托管记录（`None` 表示不再托管）以及可能的提示。
pub fn apply_skill_change(
    ctx: &LoomContext,
    change: &SkillChange,
    mode: SkillSyncMode,
    previous: Option<&ManagedSkill>,
) -> LoomResult<(Option<ManagedSkill>, Option<String>)> {
    apply_skill_change_with(ctx, change, mode, previous, &symlink_dir)
}

/// 同 [`apply_skill_change`]，但允许注入"创建软链接"的实现。
///
/// 主要用于测试：注入一个总是失败的 linker，即可模拟 Windows 无软链权限时的降级复制路径。
pub fn apply_skill_change_with(
    ctx: &LoomContext,
    change: &SkillChange,
    mode: SkillSyncMode,
    previous: Option<&ManagedSkill>,
    linker: &dyn Fn(&Path, &Path) -> std::io::Result<()>,
) -> LoomResult<(Option<ManagedSkill>, Option<String>)> {
    let src = ctx.skills_dir().join(&change.name);
    let target = &change.target;
    match change.action {
        SkillAction::Conflict => Ok((previous.cloned(), None)),
        SkillAction::Unchanged => {
            // 补全托管记录（例如 state.json 丢失后重新同步）
            let rec = if is_symlink(target) {
                ManagedSkill { mode: ManagedMode::Symlink, hash: None }
            } else {
                ManagedSkill { mode: ManagedMode::Copy, hash: Some(hash_dir(target)?) }
            };
            Ok((Some(rec), None))
        }
        SkillAction::Remove => {
            remove_path(target)?;
            Ok((None, None))
        }
        SkillAction::Overwrite => {
            // apply_sync 已把原目录及托管记录写入备份，准备好新条目后再替换。
            let src = std::path::absolute(&src).map_err(LoomError::io(&src))?;
            replace_skill_entry(target, true, |staged| {
                install_skill(&src, staged, mode == SkillSyncMode::Copy, linker)
            })
        }
        SkillAction::Link | SkillAction::Copy | SkillAction::Update | SkillAction::Adopt | SkillAction::Relink => {
            if exists_no_follow(target) {
                // 共享目录场景：另一个 Agent 已经建好了同一条软链接
                if change.action == SkillAction::Link && links_to(target, &src) {
                    return Ok((Some(ManagedSkill { mode: ManagedMode::Symlink, hash: None }), None));
                }
                remove_path(target)?;
            }
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(LoomError::io(parent))?;
            }
            // 受管副本更新时沿用复制模式，避免在软链 / 复制之间来回切换
            let want_copy = mode == SkillSyncMode::Copy
                || (change.action == SkillAction::Update
                    && mode == SkillSyncMode::Auto
                    && previous.is_some_and(|p| p.mode == ManagedMode::Copy));
            install_skill(&src, target, want_copy, linker)
        }
    }
}

fn install_skill(
    src: &Path,
    target: &Path,
    want_copy: bool,
    linker: &dyn Fn(&Path, &Path) -> std::io::Result<()>,
) -> LoomResult<(Option<ManagedSkill>, Option<String>)> {
    let note = if want_copy {
        None
    } else {
        match linker(src, target) {
            Ok(()) => return Ok((Some(ManagedSkill { mode: ManagedMode::Symlink, hash: None }), None)),
            Err(e) => Some(format!("软链接失败（{e}），已降级为受管复制")),
        }
    };
    copy_dir_all(src, target)?;
    Ok((Some(ManagedSkill { mode: ManagedMode::Copy, hash: Some(hash_dir(target)?) }), note))
}

/// Skills 目录中实际存在的 skill 数量（用于总览展示）。
pub fn count_local_skills(dir: &Path) -> usize {
    list_skill_dirs(dir).len()
}
