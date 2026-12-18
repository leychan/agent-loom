//! 总库 Skill 的更新检查与安装。远程与本机文件先暂存，备份整批候选后才替换。

pub(crate) mod remote;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::adapters::resolve_paths;
use crate::backup::{copy_dir_snapshot, create_backup, BackupTarget};
use crate::error::{LoomError, LoomResult};
use crate::fsutil::{exists_no_follow, normalize, sha256_hex};
use crate::model::{AgentId, HubConfig, SkillSyncMode};
use crate::paths::LoomContext;
use crate::skills::{list_skill_dirs, replace_skill_entry, validate_skill_name};
use crate::store::{self, LoomState, ManagedMode};

type FileHashes = BTreeMap<PathBuf, String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillUpdateStatus {
    UpToDate,
    UpdateAvailable,
    LocalNewer,
    LocalOnly,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillSourceKind {
    WellKnown,
    Git,
    Local,
}

#[derive(Debug, Clone, Serialize)]
pub struct SkillUpdateSource {
    pub kind: SkillSourceKind,
    pub label: String,
    pub agent: Option<AgentId>,
    pub path: Option<PathBuf>,
    pub source: Option<String>,
    pub source_url: Option<String>,
    pub updated_at: Option<String>,
}

impl SkillUpdateSource {
    fn new(kind: SkillSourceKind, label: impl Into<String>) -> Self {
        Self {
            kind,
            label: label.into(),
            agent: None,
            path: None,
            source: None,
            source_url: None,
            updated_at: None,
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct SkillUpdateChanges {
    pub added: usize,
    pub modified: usize,
    pub removed: usize,
    pub commits: usize,
}

impl SkillUpdateChanges {
    fn between(old: &FileHashes, new: &FileHashes) -> Self {
        Self {
            added: new.keys().filter(|path| !old.contains_key(*path)).count(),
            modified: new
                .iter()
                .filter(|(path, hash)| old.get(*path).is_some_and(|prior| prior != *hash))
                .count(),
            removed: old.keys().filter(|path| !new.contains_key(*path)).count(),
            commits: 0,
        }
    }

    fn is_empty(&self) -> bool {
        self.added + self.modified + self.removed + self.commits == 0
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SkillUpdateItem {
    pub name: String,
    pub status: SkillUpdateStatus,
    pub source: SkillUpdateSource,
    pub changes: SkillUpdateChanges,
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct SkillUpdatesReport {
    pub checked_at: String,
    pub skills: Vec<SkillUpdateItem>,
}

#[derive(Debug, Serialize)]
pub struct SkillUpdateFailure {
    pub name: String,
    pub error: String,
}

#[derive(Debug, Default, Serialize)]
pub struct SkillUpdateApplyResult {
    pub updated: Vec<String>,
    pub failed: Vec<SkillUpdateFailure>,
    pub backup_id: Option<String>,
    pub needs_sync: bool,
}

#[derive(Default, Deserialize)]
struct SkillLock {
    #[serde(default)]
    skills: BTreeMap<String, serde_json::Value>,
}

struct Inventory {
    lock: SkillLock,
    hub: HubConfig,
    agent_dirs: Vec<(AgentId, PathBuf)>,
}

impl Inventory {
    fn load(ctx: &LoomContext) -> LoomResult<Self> {
        // 此文件属于外部 CLI，Agent Loom 只读取它，不写回任何字段。
        let path = ctx.agent_home.join(".agents/.skill-lock.json");
        let lock = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| LoomError::json(&path, e))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => SkillLock::default(),
            Err(e) => return Err(LoomError::io(&path)(e)),
        };
        let hub = store::load_hub(ctx)?;
        let agent_dirs = AgentId::ALL
            .into_iter()
            .filter_map(|agent| {
                let settings = hub.agent(agent);
                settings
                    .enabled
                    .then(|| (agent, resolve_paths(ctx, agent, &settings).skills))
            })
            .collect();
        Ok(Self {
            lock,
            hub,
            agent_dirs,
        })
    }

    fn source_for(&self, name: &str, library: &Path) -> Source {
        let lock = self.lock.skills.get(name);
        if let Some(entry) = lock
            .filter(|entry| entry.get("sourceType").and_then(|v| v.as_str()) == Some("well-known"))
        {
            let record = serde_json::from_value::<remote::LockEntry>(entry.clone());
            return Source::Remote(record.map_err(|_| "Skill 锁文件中的远程来源记录无效".into()));
        }
        if exists_no_follow(&library.join(".git")) {
            return Source::Git;
        }
        Source::Local {
            find_newer: lock.is_none(),
        }
    }
}

enum Source {
    Remote(Result<remote::LockEntry, String>),
    Git,
    Local { find_newer: bool },
}

impl Source {
    fn info(&self) -> SkillUpdateSource {
        match self {
            Self::Remote(record) => {
                let mut info = SkillUpdateSource::new(SkillSourceKind::WellKnown, "远程");
                if let Ok(record) = record {
                    info.label = remote::base_url(record)
                        .ok()
                        .and_then(|url| url.host_str().map(str::to_owned))
                        .or_else(|| record.source.clone())
                        .unwrap_or(info.label);
                    info.source = record.source.clone();
                    info.source_url = record.source_url.clone();
                    info.updated_at = record.updated_at.clone();
                }
                info
            }
            Self::Git => SkillUpdateSource::new(SkillSourceKind::Git, "Git"),
            Self::Local { .. } => SkillUpdateSource::new(SkillSourceKind::Local, "本地"),
        }
    }
}

struct SkillDirectory {
    hashes: FileHashes,
    modified: SystemTime,
}

/// 按真实文件集合比对，目录里的软链只记录链接目标，不读取它指向的外部文件。
fn read_skill_directory(path: &Path) -> LoomResult<SkillDirectory> {
    if !fs::symlink_metadata(path)
        .map_err(LoomError::io(path))?
        .is_dir()
    {
        return Err(LoomError::Invalid("Skill 必须是普通目录".into()));
    }
    let mut hashes = BTreeMap::new();
    let mut modified = SystemTime::UNIX_EPOCH;
    for entry in WalkDir::new(path) {
        let entry =
            entry.map_err(|e| LoomError::Invalid(format!("读取 Skill 文件列表失败：{e}")))?;
        let file = entry.path();
        let meta = fs::symlink_metadata(file).map_err(LoomError::io(file))?;
        if let Ok(time) = meta.modified() {
            modified = modified.max(time);
        }
        let hash = if meta.is_file() {
            sha256_hex(&fs::read(file).map_err(LoomError::io(file))?)
        } else if meta.is_symlink() {
            let link = fs::read_link(file).map_err(LoomError::io(file))?;
            format!("link:{}", sha256_hex(link.as_os_str().as_encoded_bytes()))
        } else if meta.is_dir() {
            continue;
        } else {
            return Err(LoomError::Invalid(format!(
                "Skill 包含不支持的特殊文件：{}",
                file.display()
            )));
        };
        hashes.insert(
            file.strip_prefix(path)
                .expect("遍历条目均在 Skill 目录下")
                .to_path_buf(),
            hash,
        );
    }
    Ok(SkillDirectory { hashes, modified })
}

struct LocalCandidate {
    agent: AgentId,
    path: PathBuf,
    directory: SkillDirectory,
}

fn find_local_candidate(
    ctx: &LoomContext,
    inventory: &Inventory,
    name: &str,
    old: &SkillDirectory,
) -> LoomResult<Option<LocalCandidate>> {
    let library_root = normalize(&ctx.skills_dir());
    let mut best = None::<LocalCandidate>;
    let mut seen = BTreeSet::new();
    for (agent, dir) in &inventory.agent_dirs {
        let path = dir.join(name);
        if !fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir())
            || !path.join("SKILL.md").is_file()
        {
            continue;
        }
        let resolved = normalize(&path);
        // 共享目录只检查一次。也排除总库本身和可能包含暂存目录的候选。
        if resolved == library_root.join(name)
            || library_root.starts_with(&resolved)
            || !seen.insert(resolved)
        {
            continue;
        }
        let directory = read_skill_directory(&path)?;
        if directory.modified > old.modified
            && directory.hashes != old.hashes
            && best.as_ref().map_or(true, |current| {
                directory.modified > current.directory.modified
            })
        {
            best = Some(LocalCandidate {
                agent: *agent,
                path,
                directory,
            });
        }
    }
    Ok(best)
}

fn git(path: &Path, args: &[&str]) -> LoomResult<String> {
    let metadata = path.join(".git");
    if !fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
        || !fs::symlink_metadata(&metadata).is_ok_and(|meta| meta.is_dir())
    {
        return Err(LoomError::Invalid(
            "Git 更新需要可完整备份的普通仓库目录".into(),
        ));
    }
    let output = Command::new("git")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .arg("--git-dir")
        .arg(&metadata)
        .arg("--work-tree")
        .arg(path)
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "maintenance.auto=false",
            "-c",
            "http.lowSpeedTime=15",
            "-c",
            "http.lowSpeedLimit=1",
        ])
        .args(args)
        .output()
        .map_err(|e| LoomError::Invalid(format!("无法运行 Git：{e}")))?;
    if !output.status.success() {
        // Git 的诊断可能包含带凭据的远程 URL，界面只显示失败步骤。
        return Err(LoomError::Invalid(format!(
            "Git {} 失败，请检查仓库状态、上游分支和网络连接",
            args[0]
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn git_behind(path: &Path, preview: bool) -> LoomResult<usize> {
    // fetch 会改写 .git 中的引用，预览时只操作独立快照。
    let temp;
    let path = if preview {
        temp = tempfile::tempdir().map_err(LoomError::io(path))?;
        copy_dir_snapshot(path, temp.path())?;
        temp.path()
    } else {
        path
    };
    git(path, &["fetch", "--no-recurse-submodules"])?;
    let counts = git(
        path,
        &["rev-list", "--left-right", "--count", "HEAD...@{u}"],
    )?;
    let counts: Vec<_> = counts.split_whitespace().collect();
    let [ahead, behind] = counts.as_slice() else {
        return Err(LoomError::Invalid("无法读取 Git 上游分支差异".into()));
    };
    let ahead = ahead
        .parse::<usize>()
        .map_err(|_| LoomError::Invalid("无法读取 Git 上游分支差异".into()))?;
    let behind = behind
        .parse::<usize>()
        .map_err(|_| LoomError::Invalid("无法读取 Git 上游分支差异".into()))?;
    if ahead > 0 && behind > 0 {
        return Err(LoomError::Conflict(
            "Git 分支与上游已分叉，无法快进更新".into(),
        ));
    }
    if behind > 0 && !git(path, &["status", "--porcelain"])?.trim().is_empty() {
        return Err(LoomError::Conflict(
            "Git 仓库有未提交的本地改动，无法自动更新".into(),
        ));
    }
    Ok(behind)
}

/// 同时检查远程和 Git，本机技能用内容差异与修改时间选择最新的普通目录。
pub fn check_skill_updates(ctx: &LoomContext) -> LoomResult<SkillUpdatesReport> {
    let inventory = Inventory::load(ctx)?;
    let names = list_skill_dirs(&ctx.skills_dir());
    let skills = probe_skills(ctx, &inventory, &names, None)
        .into_iter()
        .map(|(item, _)| item)
        .collect();
    Ok(SkillUpdatesReport {
        checked_at: chrono::Local::now().to_rfc3339(),
        skills,
    })
}

enum PreparedSkill {
    Staged(PathBuf),
    Git,
}

fn probe_skills(
    ctx: &LoomContext,
    inventory: &Inventory,
    names: &[String],
    staging: Option<&Path>,
) -> Vec<(SkillUpdateItem, Option<PreparedSkill>)> {
    let root = ctx.skills_dir();
    let candidates: Vec<_> = names
        .iter()
        .map(|name| {
            let path = root.join(name);
            (name, inventory.source_for(name, &path), path)
        })
        .collect();
    let remote_sources = candidates
        .iter()
        .filter_map(|(name, source, _)| match source {
            Source::Remote(Ok(record)) => remote::base_url(record)
                .ok()
                .map(|url| ((*name).clone(), url)),
            _ => None,
        })
        .collect();
    let mut remote_results = remote::fetch_skills(&remote_sources, staging);
    // Git fetch 也是网络操作，各仓库独立探测，失败不会中止整批检查。
    let git_candidates: Vec<_> = candidates
        .iter()
        .filter(|(_, source, _)| matches!(source, Source::Git))
        .collect();
    let mut git_results: BTreeMap<_, _> =
        remote::parallel_map(&git_candidates, |(name, _, path)| (*name, git_behind(path, staging.is_none())))
            .into_iter()
            .collect();
    candidates
        .into_iter()
        .map(|(name, source, path)| {
            let mut item = SkillUpdateItem {
                name: name.clone(),
                status: SkillUpdateStatus::UpToDate,
                source: source.info(),
                changes: SkillUpdateChanges::default(),
                error: None,
            };
            let prepared = match source {
                Source::Remote(record) => {
                    let result = record
                        .and_then(|record| remote::base_url(&record))
                        .and_then(|_| remote_results.remove(name).expect("已为远程技能请求文件"));
                    result.map_err(LoomError::Invalid).and_then(|new| {
                        let old = read_skill_directory(&path)?;
                        item.changes = SkillUpdateChanges::between(&old.hashes, &new);
                        if item.changes.is_empty() {
                            return Ok(None);
                        }
                        item.status = SkillUpdateStatus::UpdateAvailable;
                        Ok(staging.map(|root| PreparedSkill::Staged(root.join(name))))
                    })
                }
                Source::Git => git_results
                    .remove(name)
                    .expect("已检查 Git 仓库")
                    .map(|commits| {
                        item.changes.commits = commits;
                        if commits == 0 {
                            return None;
                        }
                        item.status = SkillUpdateStatus::UpdateAvailable;
                        staging.map(|_| PreparedSkill::Git)
                    }),
                Source::Local { find_newer } => {
                    item.status = SkillUpdateStatus::LocalOnly;
                    if find_newer {
                        probe_local(ctx, inventory, &mut item, &path, staging)
                    } else {
                        Ok(None)
                    }
                }
            };
            match prepared {
                Ok(prepared) => (item, prepared),
                Err(error) => {
                    item.status = SkillUpdateStatus::Error;
                    item.error = Some(error.to_string());
                    (item, None)
                }
            }
        })
        .collect()
}

fn probe_local(
    ctx: &LoomContext,
    inventory: &Inventory,
    item: &mut SkillUpdateItem,
    path: &Path,
    staging: Option<&Path>,
) -> LoomResult<Option<PreparedSkill>> {
    let old = read_skill_directory(path)?;
    let Some(candidate) = find_local_candidate(ctx, inventory, &item.name, &old)? else {
        return Ok(None);
    };
    item.status = SkillUpdateStatus::LocalNewer;
    item.source.agent = Some(candidate.agent);
    item.source.path = Some(candidate.path.clone());
    item.changes = SkillUpdateChanges::between(&old.hashes, &candidate.directory.hashes);
    let Some(staging) = staging else {
        return Ok(None);
    };
    let staged = staging.join(&item.name);
    copy_dir_snapshot(&candidate.path, &staged)?;
    if !staged.join("SKILL.md").is_file() {
        return Err(LoomError::Invalid(
            "本机 Skill 的 SKILL.md 在暂存目录中不可用".into(),
        ));
    }
    if read_skill_directory(&staged)?.hashes != candidate.directory.hashes {
        return Err(LoomError::Conflict(
            "本机 Skill 在复制期间发生变化，请重新检查更新".into(),
        ));
    }
    Ok(Some(PreparedSkill::Staged(staged)))
}

/// 先准备所有能更新的技能，再为它们创建一份可同时回滚的快照。
pub fn update_skills(ctx: &LoomContext, names: Vec<String>) -> LoomResult<SkillUpdateApplyResult> {
    let inventory = Inventory::load(ctx)?;
    let state = store::load_state(ctx)?;
    let root = ctx.skills_dir();
    let mut result = SkillUpdateApplyResult::default();
    let mut requested = Vec::new();
    let known: BTreeSet<_> = list_skill_dirs(&root).into_iter().collect();
    for name in names.into_iter().collect::<BTreeSet<_>>() {
        let valid = validate_skill_name(&name).and_then(|()| {
            if known.contains(&name) {
                Ok(())
            } else {
                Err(LoomError::NotFound("总库 Skill".into()))
            }
        });
        match valid {
            Ok(()) => requested.push(name),
            Err(error) => result.failed.push(SkillUpdateFailure {
                name,
                error: error.to_string(),
            }),
        }
    }
    if requested.is_empty() {
        return Ok(result);
    }
    let staging = tempfile::Builder::new()
        .prefix(".agent-loom-updates-")
        .tempdir_in(&root)
        .map_err(LoomError::io(&root))?;
    let mut updates = Vec::new();
    for (item, prepared) in probe_skills(ctx, &inventory, &requested, Some(staging.path())) {
        if let Some(prepared) = prepared {
            updates.push((item.name, prepared));
        } else if item.status != SkillUpdateStatus::UpToDate {
            result.failed.push(SkillUpdateFailure {
                name: item.name,
                error: item.error.unwrap_or_else(|| "没有可用的更新来源".into()),
            });
        }
    }
    if updates.is_empty() {
        return Ok(result);
    }
    let targets: Vec<_> = updates
        .iter()
        .map(|(name, _)| BackupTarget::entry(root.join(name), format!("总库 Skill {name}")))
        .collect();
    let backup = create_backup(ctx, "更新 Skills 前自动备份", &targets)?;
    result.backup_id = Some(backup.id);
    for (name, prepared) in updates {
        let target = root.join(&name);
        let installed = match prepared {
            PreparedSkill::Git => {
                git(&target, &["pull", "--ff-only", "--no-recurse-submodules"]).map(|_| ())
            }
            PreparedSkill::Staged(staged) => replace_skill_entry(&target, true, |pending| {
                fs::rename(&staged, pending).map_err(LoomError::io(&staged))
            }),
        };
        match installed {
            Ok(()) => {
                result.needs_sync |= needs_agent_sync(&inventory, &state, &name, &target);
                result.updated.push(name);
            }
            Err(error) => result.failed.push(SkillUpdateFailure {
                name,
                error: error.to_string(),
            }),
        }
    }
    Ok(result)
}

fn needs_agent_sync(inventory: &Inventory, state: &LoomState, name: &str, target: &Path) -> bool {
    let Some(distributed_to) = inventory.hub.skills.get(name) else {
        return false;
    };
    inventory.agent_dirs.iter().any(|(agent, dir)| {
        distributed_to.contains(agent)
            && (inventory.hub.skill_sync_mode == SkillSyncMode::Copy
                || state
                    .skill_dirs
                    .get(&dir.display().to_string())
                    .and_then(|records| records.get(name))
                    .is_some_and(|record| record.mode == ManagedMode::Copy)
                || normalize(&dir.join(name)) != normalize(target))
    })
}
