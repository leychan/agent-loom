//! 备份与一键回滚。
//!
//! 每次 `apply_sync`（以及导入、回滚本身）之前，都会把即将被修改的路径快照到
//! `~/.agent-loom/backups/<时间戳>/`：
//! ```text
//! backups/20261202-104500-123/
//! ├── manifest.json   # 备份时间、原因、每个路径的原始状态（文件 / 目录 / 软链接 / 原本不存在）
//! └── files/0, 1, ... # 文件或目录的副本
//! ```
//! 回滚时按 manifest 把每个路径恢复成备份时的样子；"原本不存在"的路径会被删除。
//! 回滚前也会先自动备份当前状态，所以回滚操作本身同样可以撤销。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{LoomError, LoomResult};
use crate::fsutil::{remove_path, symlink_dir, symlink_file, write_bytes_atomic};
use crate::paths::LoomContext;

/// 路径在备份时的状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    /// 备份时不存在（回滚时删除）
    Missing,
    File,
    Dir,
    Symlink,
}

/// 备份清单中的一项。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupEntry {
    pub path: PathBuf,
    pub kind: EntryKind,
    /// 副本在备份目录中的相对路径
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stored: Option<String>,
    /// 软链接指向
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_target: Option<PathBuf>,
    /// 是否跟随软链接（配置文件：备份 / 恢复其内容；Skill 条目：备份软链接本身）
    #[serde(default)]
    pub follow: bool,
    /// 便于展示的说明（如 "claude · MCP"）
    #[serde(default)]
    pub label: String,
}

/// 备份清单（manifest.json）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupManifest {
    pub id: String,
    pub created_at: String,
    pub reason: String,
    pub entries: Vec<BackupEntry>,
}

/// 需要备份的目标。
#[derive(Debug, Clone)]
pub struct BackupTarget {
    pub path: PathBuf,
    pub label: String,
    /// true：按内容备份（配置文件，跟随软链接）；false：备份路径本身（Skill 软链 / 目录）
    pub follow: bool,
}

impl BackupTarget {
    pub fn file(path: impl Into<PathBuf>, label: impl Into<String>) -> Self {
        Self { path: path.into(), label: label.into(), follow: true }
    }
    pub fn entry(path: impl Into<PathBuf>, label: impl Into<String>) -> Self {
        Self { path: path.into(), label: label.into(), follow: false }
    }
}

/// 生成不重复的备份 ID（时间戳 + 毫秒，冲突时追加序号）。
fn new_backup_dir(ctx: &LoomContext) -> LoomResult<(String, PathBuf)> {
    let base = chrono::Local::now().format("%Y%m%d-%H%M%S-%3f").to_string();
    let root = ctx.backups_dir();
    fs::create_dir_all(&root).map_err(LoomError::io(&root))?;
    let mut id = base.clone();
    let mut n = 1;
    while root.join(&id).exists() {
        id = format!("{base}-{n}");
        n += 1;
    }
    let dir = root.join(&id);
    fs::create_dir_all(dir.join("files")).map_err(LoomError::io(&dir))?;
    Ok((id, dir))
}

/// 创建备份快照。
pub fn create_backup(ctx: &LoomContext, reason: &str, targets: &[BackupTarget]) -> LoomResult<BackupManifest> {
    let (id, dir) = new_backup_dir(ctx)?;
    let mut entries: Vec<BackupEntry> = Vec::new();
    for (i, t) in targets.iter().enumerate() {
        if entries.iter().any(|e| e.path == t.path) {
            continue; // 去重
        }
        let stored_rel = format!("files/{i}");
        let stored_abs = dir.join(&stored_rel);
        let mut entry = BackupEntry {
            path: t.path.clone(),
            kind: EntryKind::Missing,
            stored: None,
            link_target: None,
            follow: t.follow,
            label: t.label.clone(),
        };
        if t.follow {
            if t.path.is_file() {
                fs::copy(&t.path, &stored_abs).map_err(LoomError::io(&t.path))?;
                entry.kind = EntryKind::File;
                entry.stored = Some(stored_rel);
            }
        } else if let Some(meta) = entry_metadata(&t.path)? {
            let ft = meta.file_type();
            if ft.is_symlink() {
                entry.kind = EntryKind::Symlink;
                entry.link_target = Some(fs::read_link(&t.path).map_err(LoomError::io(&t.path))?);
            } else if ft.is_dir() {
                copy_dir_snapshot(&t.path, &stored_abs)?;
                entry.kind = EntryKind::Dir;
                entry.stored = Some(stored_rel);
            } else {
                fs::copy(&t.path, &stored_abs).map_err(LoomError::io(&t.path))?;
                entry.kind = EntryKind::File;
                entry.stored = Some(stored_rel);
            }
        }
        entries.push(entry);
    }
    let manifest = BackupManifest {
        id: id.clone(),
        created_at: chrono::Local::now().to_rfc3339(),
        reason: reason.to_string(),
        entries,
    };
    let text = serde_json::to_string_pretty(&manifest).map_err(|e| LoomError::json(&dir, e))?;
    fs::write(dir.join("manifest.json"), text).map_err(LoomError::io(&dir))?;
    Ok(manifest)
}

fn entry_metadata(path: &Path) -> LoomResult<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(LoomError::io(path)(e)),
    }
}

/// 按原结构复制目录，包括相对软链和目录权限，避免把软链指向的外部内容写入备份。
pub(crate) fn copy_dir_snapshot(src: &Path, dst: &Path) -> LoomResult<()> {
    fs::create_dir_all(dst).map_err(LoomError::io(dst))?;
    for entry in fs::read_dir(src).map_err(LoomError::io(src))? {
        let entry = entry.map_err(LoomError::io(src))?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        let kind = entry.file_type().map_err(LoomError::io(&from))?;
        if kind.is_dir() {
            copy_dir_snapshot(&from, &to)?;
        } else if kind.is_symlink() {
            let target = fs::read_link(&from).map_err(LoomError::io(&from))?;
            #[cfg(windows)]
            let is_dir = std::os::windows::fs::FileTypeExt::is_symlink_dir(&kind);
            #[cfg(not(windows))]
            let is_dir = false;
            let create_link = if is_dir { symlink_dir } else { symlink_file };
            create_link(&target, &to).map_err(LoomError::io(&to))?;
        } else if kind.is_file() {
            fs::copy(&from, &to).map_err(LoomError::io(&from))?;
        } else {
            return Err(LoomError::Invalid(format!("无法备份特殊文件：{}", from.display())));
        }
    }
    let permissions = fs::metadata(src).map_err(LoomError::io(src))?.permissions();
    fs::set_permissions(dst, permissions).map_err(LoomError::io(dst))
}

/// 读取某个备份的 manifest。
pub fn load_manifest(ctx: &LoomContext, id: &str) -> LoomResult<BackupManifest> {
    if id.contains('/') || id.contains('\\') || id.contains("..") {
        return Err(LoomError::Invalid(format!("非法的备份 ID：{id}")));
    }
    let p = ctx.backups_dir().join(id).join("manifest.json");
    let text = fs::read_to_string(&p).map_err(|_| LoomError::NotFound(format!("备份 {id}")))?;
    serde_json::from_str(&text).map_err(|e| LoomError::json(&p, e))
}

/// 列出全部备份（新的在前）。
pub fn list_backups(ctx: &LoomContext) -> LoomResult<Vec<BackupManifest>> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(ctx.backups_dir()) {
        for e in rd.flatten() {
            let id = e.file_name().to_string_lossy().into_owned();
            if let Ok(m) = load_manifest(ctx, &id) {
                out.push(m);
            }
        }
    }
    out.sort_by(|a, b| b.id.cmp(&a.id));
    Ok(out)
}

/// 回滚结果。
#[derive(Debug, Clone, Serialize)]
pub struct RestoreReport {
    pub restored: usize,
    /// 回滚前自动生成的备份 ID（可用来撤销这次回滚）
    pub pre_restore_backup: String,
}

/// 一键回滚到指定备份。
pub fn restore_backup(ctx: &LoomContext, id: &str) -> LoomResult<RestoreReport> {
    let manifest = load_manifest(ctx, id)?;
    let dir = ctx.backups_dir().join(id);

    // 先备份当前状态，保证回滚可撤销
    let targets: Vec<BackupTarget> = manifest
        .entries
        .iter()
        .map(|e| BackupTarget { path: e.path.clone(), label: e.label.clone(), follow: e.follow })
        .collect();
    let pre = create_backup(ctx, &format!("回滚前自动备份（回滚到 {id}）"), &targets)?;

    for e in &manifest.entries {
        restore_entry(&dir, e)?;
    }
    Ok(RestoreReport { restored: manifest.entries.len(), pre_restore_backup: pre.id })
}

fn restore_entry(backup_dir: &Path, e: &BackupEntry) -> LoomResult<()> {
    match e.kind {
        EntryKind::Missing => remove_path(&e.path),
        EntryKind::File => {
            let src = backup_dir.join(e.stored.as_deref().unwrap_or_default());
            let data = fs::read(&src).map_err(LoomError::io(&src))?;
            if e.follow {
                // 配置文件：写回内容（若原路径是软链接，会写到其真实目标）
                write_bytes_atomic(&e.path, &data)
            } else {
                remove_path(&e.path)?;
                write_bytes_atomic(&e.path, &data)
            }
        }
        EntryKind::Dir => {
            let src = backup_dir.join(e.stored.as_deref().unwrap_or_default());
            remove_path(&e.path)?;
            copy_dir_snapshot(&src, &e.path)
        }
        EntryKind::Symlink => {
            remove_path(&e.path)?;
            let target = e
                .link_target
                .as_ref()
                .ok_or_else(|| LoomError::Invalid("备份中缺少软链接目标".into()))?;
            if let Some(p) = e.path.parent() {
                fs::create_dir_all(p).map_err(LoomError::io(p))?;
            }
            // 目标是普通文件（如被断开的规则文件软链）用文件软链，其余（Skill 目录）用目录软链
            let resolved = e.path.with_file_name(target);
            let res = if resolved.is_file() {
                symlink_file(target, &e.path)
            } else {
                symlink_dir(target, &e.path)
            };
            res.map_err(LoomError::io(&e.path))
        }
    }
}

/// 删除一个备份。
pub fn delete_backup(ctx: &LoomContext, id: &str) -> LoomResult<()> {
    load_manifest(ctx, id)?;
    remove_path(&ctx.backups_dir().join(id))
}
