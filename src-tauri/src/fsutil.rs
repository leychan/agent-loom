//! 文件系统工具函数。
//!
//! 这里集中处理跨平台差异与"安全写入"细节：
//! - 原子写入（先写临时文件再 rename），并保留原文件权限，避免 `~/.claude.json` 这类含密钥文件权限被放宽；
//! - 若目标是软链接（例如用户把 `~/.gemini/AGENTS.md` 链到 dotfiles），写入其真实目标而不是覆盖链接本身；
//! - 目录软链接的跨平台创建（Unix `symlink` / Windows `symlink_dir`）；
//! - 目录内容哈希（用于受管复制模式的 manifest）。

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use walkdir::WalkDir;

use crate::error::{LoomError, LoomResult};

/// 读取文本文件；文件不存在时返回 `Ok(None)`。
pub fn read_text_opt(path: &Path) -> LoomResult<Option<String>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(LoomError::io(path)(e)),
    }
}

/// 不跟随软链接判断路径是否存在（悬空软链接也算存在）。
pub fn exists_no_follow(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// 判断路径本身是否为软链接。
pub fn is_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

/// 如果 `path` 是指向文件的软链接，返回其真实目标；否则原样返回。
fn resolve_write_target(path: &Path) -> PathBuf {
    if is_symlink(path) {
        if let Ok(real) = fs::canonicalize(path) {
            return real;
        }
    }
    path.to_path_buf()
}

/// 原子写入文本文件：自动创建父目录、保留原权限、跟随软链接写到真实目标。
pub fn write_text_atomic(path: &Path, content: &str) -> LoomResult<()> {
    write_bytes_atomic(path, content.as_bytes())
}

/// 原子写入字节内容（规则同 [`write_text_atomic`]）。
pub fn write_bytes_atomic(path: &Path, content: &[u8]) -> LoomResult<()> {
    let target = resolve_write_target(path);
    let parent = target
        .parent()
        .ok_or_else(|| LoomError::Invalid(format!("无效路径：{}", target.display())))?;
    fs::create_dir_all(parent).map_err(LoomError::io(parent))?;

    // 记录原文件权限（若存在），写入后恢复
    let old_perm = fs::metadata(&target).ok().map(|m| m.permissions());

    let file_name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    let tmp = parent.join(format!(".{file_name}.agent-loom.tmp"));
    {
        let mut f = fs::File::create(&tmp).map_err(LoomError::io(&tmp))?;
        f.write_all(content).map_err(LoomError::io(&tmp))?;
        f.sync_all().ok();
    }
    if let Some(perm) = old_perm {
        fs::set_permissions(&tmp, perm).map_err(LoomError::io(&tmp))?;
    }
    fs::rename(&tmp, &target).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        LoomError::io(&target)(e)
    })
}

/// 删除一个路径（文件 / 软链接 / 目录），不跟随软链接；不存在时静默成功。
pub fn remove_path(path: &Path) -> LoomResult<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(LoomError::io(path)(e)),
    };
    let ft = meta.file_type();
    let res = if ft.is_symlink() {
        // Windows 上目录软链接需要用 remove_dir 删除
        fs::remove_file(path).or_else(|_| fs::remove_dir(path))
    } else if ft.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
    res.map_err(LoomError::io(path))
}

/// 递归复制目录（复制内容，目录内的软链接按其指向内容复制）。
pub fn copy_dir_all(src: &Path, dst: &Path) -> LoomResult<()> {
    fs::create_dir_all(dst).map_err(LoomError::io(dst))?;
    for entry in WalkDir::new(src).follow_links(true).min_depth(1) {
        let entry = entry.map_err(|e| LoomError::Invalid(format!("遍历目录失败：{e}")))?;
        let rel = entry
            .path()
            .strip_prefix(src)
            .map_err(|e| LoomError::Invalid(e.to_string()))?;
        let to = dst.join(rel);
        if entry.file_type().is_dir() {
            fs::create_dir_all(&to).map_err(LoomError::io(&to))?;
        } else {
            if let Some(p) = to.parent() {
                fs::create_dir_all(p).map_err(LoomError::io(p))?;
            }
            fs::copy(entry.path(), &to).map_err(LoomError::io(entry.path()))?;
        }
    }
    Ok(())
}

/// 计算字符串的 SHA-256（十六进制）。
pub fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    format!("{:x}", h.finalize())
}

/// 计算目录内容哈希：按相对路径排序后，把"路径 + 文件内容"依次喂给 SHA-256。
///
/// 用于受管复制模式判断副本是否与真源一致、是否被外部修改过。
/// 会跳过 `.DS_Store` 等系统垃圾文件。
pub fn hash_dir(dir: &Path) -> LoomResult<String> {
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    for entry in WalkDir::new(dir).follow_links(true).min_depth(1) {
        let entry = entry.map_err(|e| LoomError::Invalid(format!("遍历目录失败：{e}")))?;
        if entry.file_type().is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy();
        if name == ".DS_Store" || name == "Thumbs.db" {
            continue;
        }
        let rel = entry
            .path()
            .strip_prefix(dir)
            .map_err(|e| LoomError::Invalid(e.to_string()))?
            .to_string_lossy()
            .replace('\\', "/");
        files.push((rel, entry.path().to_path_buf()));
    }
    files.sort();
    let mut h = Sha256::new();
    for (rel, p) in files {
        h.update(rel.as_bytes());
        h.update([0u8]);
        let data = fs::read(&p).map_err(LoomError::io(&p))?;
        h.update(&data);
        h.update([0u8]);
    }
    Ok(format!("{:x}", h.finalize()))
}

/// 跨平台创建"目录软链接"：`link` -> `target`。
pub fn symlink_dir(target: &Path, link: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_dir(target, link)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, link);
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "当前平台不支持软链接",
        ))
    }
}

/// 跨平台创建"文件软链接"：`link` -> `target`（用于回滚被断开的规则文件软链）。
pub fn symlink_file(target: &Path, link: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(target, link)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, link);
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "当前平台不支持软链接",
        ))
    }
}

/// 读取软链接指向的绝对路径（相对链接会基于链接所在目录解析）。
pub fn read_link_abs(link: &Path) -> Option<PathBuf> {
    let t = fs::read_link(link).ok()?;
    if t.is_absolute() {
        Some(t)
    } else {
        Some(link.parent()?.join(t))
    }
}

/// 尽量规范化路径（存在时 canonicalize，不存在时原样返回），用于路径比较去重。
pub fn normalize(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// 获取路径修改时间（RFC3339 字符串），不存在返回 None。
pub fn modified_rfc3339(path: &Path) -> Option<String> {
    let m = fs::metadata(path).ok()?.modified().ok()?;
    let dt: chrono::DateTime<chrono::Local> = m.into();
    Some(dt.to_rfc3339())
}

/// 获取目录树内最新的修改时间（用于 Skill 冲突时推荐"最新版"）。
pub fn latest_modified_in(dir: &Path) -> Option<chrono::DateTime<chrono::Local>> {
    let mut latest: Option<std::time::SystemTime> = None;
    for entry in WalkDir::new(dir).follow_links(true).into_iter().flatten() {
        if let Some(m) = entry.metadata().ok().and_then(|m| m.modified().ok()) {
            latest = Some(latest.map_or(m, |l| l.max(m)));
        }
    }
    latest.map(Into::into)
}
