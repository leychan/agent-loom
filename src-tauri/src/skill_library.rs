//! 技能库的只读文件预览和链接安装。

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use reqwest::Url;
use serde::Serialize;
use tempfile::TempDir;
use walkdir::WalkDir;

use crate::backup::{copy_dir_snapshot, create_backup, BackupTarget};
use crate::error::{LoomError, LoomResult};
use crate::fsutil::exists_no_follow;
use crate::paths::LoomContext;
use crate::skill_updates::remote::{self, portable_component};
use crate::skills::{list_skill_dirs, replace_skill_entry, validate_skill_name};

const MAX_TEXT_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Serialize)]
pub struct SkillDetailFile {
    pub path: String,
    pub size: u64,
    pub readable: bool,
}

#[derive(Debug, Serialize)]
pub struct SkillDetail {
    pub skill_md: Option<String>,
    pub files: Vec<SkillDetailFile>,
}

fn safe_name(name: &str) -> LoomResult<()> {
    validate_skill_name(name)?;
    if !portable_component(name) {
        return Err(LoomError::Invalid("Skill 名称包含不安全字符".into()));
    }
    Ok(())
}

fn skill_root(ctx: &LoomContext, name: &str) -> LoomResult<PathBuf> {
    safe_name(name)?;
    let path = ctx.skills_dir().join(name);
    if !fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir()) {
        return Err(LoomError::NotFound(format!("总库 Skill 目录 {name}")));
    }
    fs::canonicalize(&path).map_err(LoomError::io(&path))
}

fn text_file(path: &Path, size: u64) -> bool {
    if size > MAX_TEXT_BYTES {
        return false;
    }
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(
        extension.as_str(),
        "md" | "markdown"
            | "txt"
            | "rst"
            | "json"
            | "jsonc"
            | "yaml"
            | "yml"
            | "toml"
            | "csv"
            | "tsv"
            | "xml"
            | "html"
            | "css"
            | "ini"
            | "cfg"
            | "js"
            | "ts"
            | "tsx"
            | "jsx"
            | "sh"
            | "ps1"
            | "py"
            | "rb"
            | "go"
            | "rs"
            | "sql"
    ) || path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| matches!(name, "LICENSE" | "README" | "Makefile"))
}

pub fn read_skill_detail(ctx: &LoomContext, name: &str) -> LoomResult<SkillDetail> {
    let root = skill_root(ctx, name)?;
    let mut files = Vec::new();
    let walk = WalkDir::new(&root)
        .min_depth(1)
        .into_iter()
        .filter_entry(|entry| entry.file_name().to_str().is_some_and(portable_component));
    for entry in walk {
        let entry = entry.map_err(|_| LoomError::Invalid("无法读取 Skill 文件列表".into()))?;
        if !entry.file_type().is_file() {
            continue;
        }
        let relative = entry
            .path()
            .strip_prefix(&root)
            .expect("目录遍历只返回子路径");
        let path = relative
            .iter()
            .map(|part| part.to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        let size = entry
            .metadata()
            .map_err(|_| LoomError::Invalid("无法读取 Skill 文件大小".into()))?
            .len();
        files.push(SkillDetailFile {
            path,
            size,
            readable: text_file(relative, size),
        });
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let skill_md = if files
        .iter()
        .any(|file| file.path == "SKILL.md" && file.readable)
    {
        Some(read_under_root(&root, "SKILL.md")?)
    } else {
        None
    };
    Ok(SkillDetail { skill_md, files })
}

pub fn read_skill_file(ctx: &LoomContext, name: &str, rel_path: &str) -> LoomResult<String> {
    read_under_root(&skill_root(ctx, name)?, rel_path)
}

fn read_under_root(root: &Path, rel_path: &str) -> LoomResult<String> {
    let mut path = root.to_owned();
    for part in rel_path.split('/') {
        if !portable_component(part) {
            return Err(LoomError::Invalid("Skill 文件路径不安全".into()));
        }
        path.push(part);
        // 每一级都检查，避免通过中间目录软链越出总库。
        if fs::symlink_metadata(&path)
            .map_err(LoomError::io(&path))?
            .is_symlink()
        {
            return Err(LoomError::Invalid("Skill 预览只读取普通文件".into()));
        }
    }
    let path = fs::canonicalize(&path).map_err(LoomError::io(&path))?;
    let metadata = fs::metadata(&path).map_err(LoomError::io(&path))?;
    if !path.starts_with(root) || !metadata.is_file() || !text_file(&path, metadata.len()) {
        return Err(LoomError::Invalid(
            "只能预览 Skill 目录中不超过 1 MiB 的文本文件".into(),
        ));
    }
    let mut content = Vec::new();
    fs::File::open(&path)
        .map_err(LoomError::io(&path))?
        .take(MAX_TEXT_BYTES + 1)
        .read_to_end(&mut content)
        .map_err(LoomError::io(&path))?;
    if content.len() as u64 > MAX_TEXT_BYTES || content.contains(&0) {
        return Err(LoomError::Invalid(
            "该文件超出预览限制或不是文本文件".into(),
        ));
    }
    String::from_utf8(content).map_err(|_| LoomError::Invalid("该文件不是 UTF-8 文本".into()))
}

#[derive(Debug, Serialize)]
pub struct SkillInstallResult {
    pub installed: Vec<String>,
    pub backup_id: Option<String>,
}

pub(crate) struct PreparedInstall {
    temp: TempDir,
    pub(crate) names: Vec<String>,
}

/// 只安装云端清单点名的 Skill。调用方已为目标创建同步备份。
pub(crate) fn install_missing(ctx: &LoomContext, prepared: PreparedInstall, name: &str) -> LoomResult<()> {
    safe_name(name)?;
    if !prepared.names.iter().any(|candidate| candidate == name) {
        return Err(LoomError::NotFound(format!("来源中的 Skill {name}")));
    }
    replace_skill_entry(&ctx.skills_dir().join(name), false, |staged| {
        copy_dir_snapshot(&prepared.temp.path().join(name), staged)
    })
}

pub(crate) fn prepare_git_install(url: &Url) -> LoomResult<PreparedInstall> {
    let temp = tempfile::tempdir().map_err(|_| LoomError::Invalid("无法创建 Git 暂存目录".into()))?;
    let names = stage_git(url, temp.path())?;
    Ok(PreparedInstall { temp, names })
}

/// 供桌面命令与离线测试共用。
pub fn install_skill_from_url(
    ctx: &LoomContext,
    url: &str,
    overwrite: bool,
) -> LoomResult<SkillInstallResult> {
    apply_install(ctx, prepare_install(url)?, overwrite)
}

/// 先下载或克隆到临时目录，等待网络时无需占用总库写锁。
pub(crate) fn prepare_install(raw_url: &str) -> LoomResult<PreparedInstall> {
    let raw_url = raw_url.trim();
    // Git 常见的 scp 形式归一成 SSH URL，禁止将任意参数交给 Git。
    let ssh_url = raw_url.split_once(':').and_then(|(host, path)| {
        (!raw_url.contains("://")
            && host.contains('@')
            && !host.chars().any(char::is_whitespace)
            && !path.is_empty())
        .then(|| format!("ssh://{host}/{path}"))
    });
    let parsed = Url::parse(ssh_url.as_deref().unwrap_or(raw_url))
        .map_err(|_| LoomError::Invalid("请输入有效的 Skill 或 Git 链接".into()))?;
    if !matches!(parsed.scheme(), "http" | "https" | "ssh" | "git" | "file")
        || parsed.fragment().is_some()
        || (parsed.scheme() != "file" && parsed.host().is_none())
        || matches!(parsed.scheme(), "http" | "https")
            && (!parsed.username().is_empty() || parsed.password().is_some())
    {
        return Err(LoomError::Invalid("不支持该 Skill 链接格式".into()));
    }
    let temp = tempfile::tempdir()
        .map_err(|_| LoomError::Invalid("无法创建 Skill 安装暂存目录".into()))?;
    let path = parsed.path().trim_end_matches('/');
    let segments: Vec<_> = path.split('/').filter(|part| !part.is_empty()).collect();
    let well_known = path.contains("/.well-known/skills/");
    let direct = segments.last() == Some(&"SKILL.md");
    let git = matches!(parsed.scheme(), "ssh" | "git" | "file")
        || (path.ends_with(".git")
            || matches!(
                parsed.host_str(),
                Some("github.com" | "gitlab.com" | "codeberg.org" | "bitbucket.org" | "gitee.com")
            ) && segments.len() >= 2)
            && !well_known
            && !direct;
    let names = if git {
        stage_git(&parsed, temp.path())?
    } else if direct && !well_known {
        let name = segments
            .iter()
            .rev()
            .nth(1)
            .ok_or_else(|| LoomError::Invalid("无法从链接确定 Skill 名称".into()))?;
        safe_name(name)?;
        remote::stage_single_file(&parsed, temp.path(), name).map_err(LoomError::Invalid)?;
        vec![name.to_string()]
    } else {
        match remote::stage_site(&parsed, temp.path()) {
            // 自托管 Git 服务的仓库地址可能没有 .git 后缀。
            Err(error) if !well_known && segments.len() >= 2 && error == "服务器返回 HTTP 404" => {
                stage_git(&parsed, temp.path())?
            }
            result => result.map_err(LoomError::Invalid)?,
        }
    };
    Ok(PreparedInstall { temp, names })
}

fn stage_git(url: &Url, target: &Path) -> LoomResult<Vec<String>> {
    let staging =
        tempfile::tempdir().map_err(|_| LoomError::Invalid("无法创建 Git 暂存目录".into()))?;
    let repo = staging.path().join("repo");
    let mut command = Command::new("git");
    command
        .args([
            "-c",
            "http.lowSpeedLimit=1",
            "-c",
            "http.lowSpeedTime=15",
            "clone",
            "--depth",
            "1",
            "--no-recurse-submodules",
            "--",
            url.as_str(),
        ])
        .arg(&repo)
        .current_dir(staging.path())
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .spawn()
        .map_err(|_| LoomError::Invalid("无法启动 Git，请检查是否已安装".into()))?;
    let started = Instant::now();
    loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|_| LoomError::Invalid("无法读取 Git 执行状态".into()))?
        {
            if !status.success() {
                return Err(LoomError::Invalid(
                    "Git 克隆失败，请检查仓库地址与访问权限".into(),
                ));
            }
            break;
        }
        if started.elapsed() >= Duration::from_secs(45) {
            #[cfg(unix)]
            // SAFETY: Git 在独立进程组，负 PID 不影响 Agent Loom。
            unsafe {
                libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
            }
            let _ = child.kill();
            let _ = child.wait();
            return Err(LoomError::Invalid("Git 克隆超时".into()));
        }
        std::thread::sleep(Duration::from_millis(30));
    }

    if regular_skill(&repo) {
        let name = url
            .path()
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .trim_end_matches(".git");
        safe_name(name)?;
        copy_dir_snapshot(&repo, &target.join(name))?;
        return Ok(vec![name.to_owned()]);
    }
    let names: Vec<_> = list_skill_dirs(&repo)
        .into_iter()
        .filter(|name| regular_skill(&repo.join(name)))
        .collect();
    if names.is_empty() {
        return Err(LoomError::Invalid(
            "仓库根目录及一级子目录没有找到 SKILL.md".into(),
        ));
    }
    for name in &names {
        safe_name(name)?;
        copy_dir_snapshot(&repo.join(name), &target.join(name))?;
    }
    Ok(names)
}

fn regular_skill(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
        && fs::symlink_metadata(path.join("SKILL.md"))
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

pub(crate) fn apply_install(
    ctx: &LoomContext,
    prepared: PreparedInstall,
    overwrite: bool,
) -> LoomResult<SkillInstallResult> {
    let root = ctx.skills_dir();
    let existing: Vec<_> = prepared
        .names
        .iter()
        .filter(|name| exists_no_follow(&root.join(name)))
        .collect();
    if !overwrite && !existing.is_empty() {
        return Err(LoomError::Conflict(format!(
            "总库中已存在同名 Skill：{}",
            existing
                .into_iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("、")
        )));
    }
    // 先把本批候选全部复制到同一文件系统，再备份与替换。
    fs::create_dir_all(&root).map_err(LoomError::io(&root))?;
    let staging = tempfile::Builder::new()
        .prefix(".agent-loom-install-")
        .tempdir_in(&root)
        .map_err(LoomError::io(&root))?;
    for name in &prepared.names {
        copy_dir_snapshot(&prepared.temp.path().join(name), &staging.path().join(name))?;
    }
    let targets: Vec<_> = prepared
        .names
        .iter()
        .map(|name| BackupTarget::entry(root.join(name), format!("总库 Skill {name}")))
        .collect();
    let backup = create_backup(ctx, "从链接安装 Skill 前自动备份", &targets)?;
    for name in &prepared.names {
        let path = root.join(name);
        let staged = staging.path().join(name);
        if let Err(error) =
            replace_skill_entry(&path, overwrite && exists_no_follow(&path), |next| {
                fs::rename(&staged, next).map_err(LoomError::io(&staged))
            })
        {
            return Err(LoomError::Invalid(format!(
                "安装 {name} 失败（{error}），可用备份 {} 回滚本批安装",
                backup.id
            )));
        }
    }
    Ok(SkillInstallResult {
        installed: prepared.names,
        backup_id: Some(backup.id),
    })
}
