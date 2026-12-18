//! 同步引擎：`plan_sync`（Dry-run 预览）与 `apply_sync`（执行）。
//!
//! 流程：
//! 1. `plan_sync` 只读地计算每个 Agent 将发生的变化：规则文件 / MCP 配置文件的新内容与 Unified Diff、
//!    Skills 软链（或副本）的增删改；并生成一个 `fingerprint`（计划指纹）。
//! 2. 前端展示预览，用户确认后将指纹和覆盖选项传给 `apply_sync`；
//!    引擎会重新计算计划并核对指纹，若期间配置被修改则拒绝执行，要求重新预览。
//! 3. 执行前自动备份所有将被修改的路径（以及 state.json），然后原子写入。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

use serde::Serialize;
use similar::TextDiff;

use crate::adapters::{resolve_paths, AgentPaths};
use crate::backup::{create_backup, BackupTarget};
use crate::error::{LoomError, LoomResult};
use crate::fsutil::{normalize, read_text_opt, sha256_hex, write_text_atomic};
use crate::mcp_formats::{apply_servers, read_servers, roundtrip};
use crate::model::{AgentId, McpServer, SkillSyncMode};
use crate::paths::LoomContext;
use crate::rules::merge_profile_rules;
use crate::skills::{apply_skill_change, count_local_skills, plan_skill_dir, list_skill_dirs, SkillAction, SkillChange};
use crate::store::{self, LoomState};

/// 文件变更类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FileAction {
    Create,
    Modify,
    Unchanged,
}

/// 一个配置文件的变更预览。
#[derive(Debug, Clone, Serialize)]
pub struct FileChange {
    /// `rules` 或 `mcp`
    pub category: String,
    pub path: PathBuf,
    pub display_path: String,
    pub action: FileAction,
    /// Unified Diff（未变化时为空）
    pub diff: String,
    #[serde(skip)]
    pub new_content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Agent 同步状态（总览卡片颜色）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentStatus {
    /// 已同步（绿）
    Synced,
    /// 待同步 / 本地有偏移（黄）
    Pending,
    /// 未检测到（灰）
    Undetected,
    /// 已在 hub.json 中停用
    Disabled,
}

/// 一个 Agent 的同步计划 + 统计。
#[derive(Debug, Clone, Serialize)]
pub struct AgentPlan {
    pub agent: AgentId,
    pub display_name: String,
    pub enabled: bool,
    pub detected: bool,
    pub status: AgentStatus,
    pub rules_path: String,
    pub skills_dir: String,
    pub mcp_paths: Vec<String>,
    pub files: Vec<FileChange>,
    pub skills: Vec<SkillChange>,
    pub warnings: Vec<String>,
    /// 规则是否已与真源一致
    pub rules_synced: bool,
    pub rules_exists: bool,
    pub skills_desired: usize,
    pub skills_synced: usize,
    pub skills_local: usize,
    pub mcp_desired: usize,
    pub mcp_synced: usize,
    pub mcp_local: usize,
    /// 将产生的变更条数
    pub pending: usize,
}

/// 整体同步计划。
#[derive(Debug, Clone, Serialize)]
pub struct SyncPlan {
    pub generated_at: String,
    pub fingerprint: String,
    pub agents: Vec<AgentPlan>,
    pub total_changes: usize,
}

/// 生成 Unified Diff。
pub fn unified_diff(old: &str, new: &str, display: &str) -> String {
    TextDiff::from_lines(old, new)
        .unified_diff()
        .context_radius(3)
        .header(&format!("a/{display}"), &format!("b/{display}"))
        .to_string()
}

fn file_change(category: &str, ctx: &LoomContext, path: PathBuf, old: Option<&str>, new: String) -> FileChange {
    let display = ctx.display(&path);
    let (action, diff) = match old {
        None => (FileAction::Create, unified_diff("", &new, &display)),
        Some(o) if o == new => (FileAction::Unchanged, String::new()),
        Some(o) => (FileAction::Modify, unified_diff(o, &new, &display)),
    };
    FileChange {
        category: category.to_string(),
        path,
        display_path: display,
        action,
        diff,
        new_content: new,
        note: None,
    }
}

/// 只读地计算同步计划。
pub fn plan_sync(ctx: &LoomContext, overwrite_skill_conflicts: bool) -> LoomResult<SyncPlan> {
    plan_selected(ctx, overwrite_skill_conflicts, None)
}

pub(crate) fn plan_selected(ctx: &LoomContext, overwrite_skill_conflicts: bool, agent: Option<AgentId>) -> LoomResult<SyncPlan> {
    let hub = store::load_hub(ctx)?;
    let common = store::load_common_rule(ctx)?;
    let overrides = store::load_overrides(ctx)?;
    let catalog = store::load_catalog(ctx)?;
    let state = store::load_state(ctx)?;
    let known_skills: BTreeSet<String> = list_skill_dirs(&ctx.skills_dir()).into_iter().collect();

    let mut agents = Vec::new();
    // 去重：多个 Agent 指向同一文件 / 同一 Skills 目录时只处理一次
    let mut seen_files: HashMap<PathBuf, (AgentId, String)> = HashMap::new();
    let mut seen_skill_dirs: HashMap<PathBuf, AgentId> = HashMap::new();

    // 预先计算每个 Skills 目录被哪些 Agent 需要（共享目录取并集）
    let mut dir_desired: HashMap<PathBuf, BTreeSet<String>> = HashMap::new();
    for a in AgentId::ALL {
        let s = hub.agent(a);
        let paths = resolve_paths(ctx, a, &s);
        if !s.enabled || !paths.detected() {
            continue;
        }
        let set = dir_desired.entry(normalize(&paths.skills)).or_default();
        for (name, targets) in &hub.skills {
            if targets.contains(&a) && known_skills.contains(name) {
                set.insert(name.clone());
            }
        }
    }

    for a in AgentId::ALL {
        if agent.is_some_and(|id| id != a) { continue; }
        let settings = hub.agent(a);
        let paths: AgentPaths = resolve_paths(ctx, a, &settings);
        let detected = paths.detected();
        let mut plan = AgentPlan {
            agent: a,
            display_name: a.display_name().to_string(),
            enabled: settings.enabled,
            detected,
            status: AgentStatus::Synced,
            rules_path: ctx.display(&paths.rules),
            skills_dir: ctx.display(&paths.skills),
            mcp_paths: paths
                .mcp
                .iter()
                .filter(|t| !t.optional || t.path.exists())
                .map(|t| ctx.display(&t.path))
                .collect(),
            files: vec![],
            skills: vec![],
            warnings: vec![],
            rules_synced: false,
            rules_exists: paths.rules.exists(),
            skills_desired: 0,
            skills_synced: 0,
            skills_local: count_local_skills(&paths.skills),
            mcp_desired: 0,
            mcp_synced: 0,
            mcp_local: 0,
            pending: 0,
        };

        // MCP 本地数量（主配置文件）
        let main_mcp = &paths.mcp[0];
        let main_text = match read_text_opt(&main_mcp.path) {
            // 停用 Agent 的本地数量只用于展示，无法读取时不影响其他 Agent 同步。
            Err(_) if !settings.enabled => None,
            result => result?,
        };
        let main_current = match &main_text {
            Some(t) => read_servers(main_mcp.format, t, &main_mcp.path).unwrap_or_default(),
            None => BTreeMap::new(),
        };
        plan.mcp_local = main_current.len();

        if !settings.enabled {
            plan.status = AgentStatus::Disabled;
            agents.push(plan);
            continue;
        }
        if !detected {
            plan.status = AgentStatus::Undetected;
            plan.warnings.push("未检测到该 Agent，已跳过（安装后或在设置中修改路径后再同步）".into());
            agents.push(plan);
            continue;
        }

        // ---------- 规则 ----------
        let merged = merge_profile_rules(&common, hub.profile_rule(), overrides.get(&a).map(String::as_str), a);
        if merged.trim().is_empty() {
            plan.warnings.push("公共规则与专属补充均为空，跳过规则同步（不会清空现有规则文件）".into());
        } else {
            let old = read_text_opt(&paths.rules)?;
            let fc = file_change("rules", ctx, paths.rules.clone(), old.as_deref(), merged);
            plan.rules_synced = fc.action == FileAction::Unchanged;
            push_file(&mut plan, fc, &mut seen_files);
        }

        // ---------- MCP ----------
        let desired: BTreeMap<String, McpServer> = catalog
            .servers
            .iter()
            .filter(|(_, e)| e.agents.contains(&a))
            .map(|(k, e)| (k.clone(), e.server.clone()))
            .collect();
        plan.mcp_desired = desired.len();
        plan.mcp_synced = desired
            .iter()
            .filter(|(name, srv)| main_current.get(*name) == Some(&roundtrip(main_mcp.format, srv)))
            .count();

        for target in &paths.mcp {
            let exists = target.path.exists();
            if target.optional && !exists {
                continue;
            }
            let key = target.path.display().to_string();
            let mut remove: BTreeSet<String> = state.mcp.get(&key).cloned().unwrap_or_default();
            remove.extend(catalog.servers.keys().cloned());
            let old = read_text_opt(&target.path)?;
            if old.is_none() && desired.is_empty() {
                continue; // 不为空配置创建新文件
            }
            let base = old.clone().unwrap_or_default();
            match apply_servers(target.format, &base, &target.path, &desired, &remove) {
                Ok(new) => {
                    let fc = file_change("mcp", ctx, target.path.clone(), old.as_deref(), new);
                    push_file(&mut plan, fc, &mut seen_files);
                }
                Err(e) => plan.warnings.push(format!("MCP 配置无法处理，已跳过：{e}")),
            }
        }

        // ---------- Skills ----------
        let dir_key = normalize(&paths.skills);
        let my_desired: BTreeSet<String> = hub
            .skills
            .iter()
            .filter(|(n, t)| t.contains(&a) && known_skills.contains(*n))
            .map(|(n, _)| n.clone())
            .collect();
        plan.skills_desired = my_desired.len();
        if let Some(owner) = seen_skill_dirs.get(&dir_key) {
            plan.warnings.push(format!(
                "Skills 目录与 {} 共享，相关操作已合并到 {} 的计划中",
                owner.display_name(),
                owner.display_name()
            ));
        } else {
            seen_skill_dirs.insert(dir_key.clone(), a);
            let union = dir_desired.get(&dir_key).cloned().unwrap_or_default();
            let managed = state
                .skill_dirs
                .get(&paths.skills.display().to_string())
                .cloned()
                .unwrap_or_default();
            plan.skills = plan_skill_dir(
                ctx,
                &paths.skills,
                &union,
                &known_skills,
                &managed,
                hub.skill_sync_mode,
                overwrite_skill_conflicts,
            )?;
        }
        // 统计"已同步"：期望的 skill 在目标目录中已处于 Unchanged 状态
        let synced_now: BTreeSet<&String> = plan
            .skills
            .iter()
            .filter(|c| c.action == SkillAction::Unchanged)
            .map(|c| &c.name)
            .collect();
        plan.skills_synced = if seen_skill_dirs.get(&dir_key) == Some(&a) {
            my_desired.iter().filter(|n| synced_now.contains(n)).count()
        } else {
            // 共享目录：操作记在另一个 Agent 名下，这里按目标是否存在粗略统计
            my_desired.iter().filter(|n| paths.skills.join(n).exists()).count()
        };

        plan.pending = plan.files.iter().filter(|f| f.action != FileAction::Unchanged).count()
            + plan.skills.iter().filter(|s| s.action.is_change()).count();
        let has_conflict = plan.skills.iter().any(|s| s.action == SkillAction::Conflict);
        plan.status = if plan.pending > 0 || has_conflict { AgentStatus::Pending } else { AgentStatus::Synced };
        agents.push(plan);
    }

    let total_changes = agents.iter().map(|a| a.pending).sum();
    let fingerprint = fingerprint(&agents, hub.skill_sync_mode, overwrite_skill_conflicts);
    Ok(SyncPlan {
        generated_at: chrono::Local::now().to_rfc3339(),
        fingerprint,
        agents,
        total_changes,
    })
}

/// 处理多个 Agent 指向同一文件的情况。
fn push_file(plan: &mut AgentPlan, mut fc: FileChange, seen: &mut HashMap<PathBuf, (AgentId, String)>) {
    let key = normalize(&fc.path);
    let hash = sha256_hex(fc.new_content.as_bytes());
    if let Some((owner, h)) = seen.get(&key) {
        if *h == hash {
            fc.action = FileAction::Unchanged;
            fc.diff.clear();
            fc.note = Some(format!("与 {} 指向同一文件，内容一致，由其负责写入", owner.display_name()));
            plan.files.push(fc);
        } else {
            plan.warnings.push(format!(
                "{} 与 {} 指向同一文件但内容不同，已跳过（请在设置中调整路径或专属补充）",
                fc.display_path,
                owner.display_name()
            ));
        }
        return;
    }
    seen.insert(key, (plan.agent, hash));
    plan.files.push(fc);
}

/// 计划指纹：即使两份计划的操作相同，也不能混用不同覆盖选项的预览。
fn fingerprint(agents: &[AgentPlan], skill_mode: SkillSyncMode, overwrite_skill_conflicts: bool) -> String {
    let mut s = format!("skill_mode={skill_mode:?}|overwrite_skill_conflicts={overwrite_skill_conflicts}\n");
    for a in agents {
        for f in &a.files {
            if f.action != FileAction::Unchanged {
                s.push_str(&format!("F|{}|{:?}|{}\n", f.path.display(), f.action, sha256_hex(f.new_content.as_bytes())));
            }
        }
        for c in &a.skills {
            if c.action.is_change() {
                s.push_str(&format!("S|{}|{:?}\n", c.target.display(), c.action));
                if let Some((old, new)) = &c.overwrite_hashes {
                    s.push_str(&format!("{old}|{new}\n"));
                }
            }
        }
    }
    sha256_hex(s.as_bytes())
}

/// 同步执行结果。
#[derive(Debug, Clone, Serialize)]
pub struct SyncReport {
    /// 本次同步前自动创建的备份 ID（无变更时为空）
    pub backup_id: Option<String>,
    pub files_written: Vec<String>,
    pub skill_ops: Vec<String>,
    pub warnings: Vec<String>,
}

/// 执行同步。`expected_fingerprint` 为预览时拿到的指纹，不一致时拒绝执行。
pub fn apply_sync(
    ctx: &LoomContext,
    expected_fingerprint: Option<&str>,
    overwrite_skill_conflicts: bool,
) -> LoomResult<SyncReport> {
    apply_selected(ctx, expected_fingerprint, overwrite_skill_conflicts, None)
}

/// 按 Agent 生成计划，保留共享 Skills 目录的合并逻辑。
pub(crate) fn apply_selected(
    ctx: &LoomContext,
    expected_fingerprint: Option<&str>,
    overwrite_skill_conflicts: bool,
    agent: Option<AgentId>,
) -> LoomResult<SyncReport> {
    let plan = plan_selected(ctx, overwrite_skill_conflicts, agent)?;
    if let Some(fp) = expected_fingerprint {
        if fp != plan.fingerprint {
            return Err(LoomError::Conflict(
                "预览之后配置发生了变化，请重新预览后再同步".into(),
            ));
        }
    }
    let hub = store::load_hub(ctx)?;
    let catalog = store::load_catalog(ctx)?;
    let mut state: LoomState = store::load_state(ctx)?;
    let mut report = SyncReport { backup_id: None, files_written: vec![], skill_ops: vec![], warnings: vec![] };

    // 双重保险：只处理 hub.json 中已启用且本机检测到的 Agent（计划阶段已跳过停用项，这里再校验一次，
    // 绝不对已停用的 Agent 执行任何写入）
    let writable: Vec<&AgentPlan> = plan
        .agents
        .iter()
        .filter(|a| hub.agent(a.agent).enabled && a.enabled && a.detected)
        .collect();

    // 1. 收集备份目标
    let mut targets = Vec::new();
    for a in &writable {
        for f in a.files.iter().filter(|f| f.action != FileAction::Unchanged) {
            targets.push(BackupTarget::file(&f.path, format!("{} · {}", a.agent.display_name(), if f.category == "rules" { "规则" } else { "MCP" })));
        }
        for c in a.skills.iter().filter(|c| c.action.is_change()) {
            // 按目录条目备份，回滚时才能移走新软链并还原原来的普通目录。
            targets.push(BackupTarget::entry(&c.target, format!("{} · Skill {}", a.agent.display_name(), c.name)));
        }
    }
    if targets.is_empty() {
        report.warnings.push("所有 Agent 均已同步，无需变更".into());
        return Ok(report);
    }
    targets.push(BackupTarget::file(ctx.state_file(), "Agent Loom 同步状态"));
    let backup = create_backup(ctx, "同步前自动备份", &targets)?;
    report.backup_id = Some(backup.id.clone());

    // 2. 写文件
    for a in &writable {
        for f in a.files.iter().filter(|f| f.action != FileAction::Unchanged) {
            write_text_atomic(&f.path, &f.new_content)?;
            report.files_written.push(f.display_path.clone());
        }
        report.warnings.extend(a.warnings.iter().map(|w| format!("{}：{w}", a.display_name)));
    }

    // 3. 记录托管的 MCP 名称（每个目标文件 = 当前分发给该 Agent 的服务）
    for a in &writable {
        let paths = resolve_paths(ctx, a.agent, &hub.agent(a.agent));
        let names: BTreeSet<String> = catalog
            .servers
            .iter()
            .filter(|(_, e)| e.agents.contains(&a.agent))
            .map(|(k, _)| k.clone())
            .collect();
        for t in &paths.mcp {
            if t.path.exists() {
                state.mcp.insert(t.path.display().to_string(), names.clone());
            }
        }
    }

    // 4. Skills
    for a in &writable {
        if a.skills.is_empty() {
            continue;
        }
        let paths = resolve_paths(ctx, a.agent, &hub.agent(a.agent));
        let dir_key = paths.skills.display().to_string();
        let mut managed = state.skill_dirs.get(&dir_key).cloned().unwrap_or_default();
        for c in &a.skills {
            let prev = managed.get(&c.name).cloned();
            let (rec, note) = apply_skill_change(ctx, c, hub.skill_sync_mode, prev.as_ref())?;
            match rec {
                Some(r) => {
                    managed.insert(c.name.clone(), r);
                }
                None => {
                    managed.remove(&c.name);
                }
            }
            if c.action.is_change() {
                report.skill_ops.push(format!("{:?} {}", c.action, crate::paths::LoomContext::display(ctx, &c.target)));
            }
            if let Some(n) = note {
                report.warnings.push(format!("Skill {}：{n}", c.name));
            }
        }
        if managed.is_empty() {
            state.skill_dirs.remove(&dir_key);
        } else {
            state.skill_dirs.insert(dir_key, managed);
        }
    }

    state.last_sync = Some(chrono::Local::now().to_rfc3339());
    store::save_state(ctx, &state)?;
    Ok(report)
}
