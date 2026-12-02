//! 扫描导入：只读扫描本机 5 个 Agent 的现有规则 / Skills / MCP，
//! 由用户在向导中选择后写入 `~/.agent-loom/`。
//!
//! - 规则：列出每个 Agent 的规则文件（同一物理文件只列一次），用户选一个作为公共规则；
//! - Skills：按名称分组；同名但内容不同视为冲突，展示各来源修改时间，默认推荐最新的；
//! - MCP：按名称分组并按定义去重；相同定义合并其启用归属（哪些 Agent 在用）。
//!
//! `scan_import` 绝不写任何文件；`apply_import` 只写真源目录（写前自动备份）。

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::adapters::resolve_paths;
use crate::backup::{create_backup, BackupTarget};
use crate::error::{LoomError, LoomResult};
use crate::fsutil::{copy_dir_all, hash_dir, latest_modified_in, modified_rfc3339, normalize, read_link_abs, read_text_opt, remove_path};
use crate::mcp_formats::read_servers;
use crate::model::{AgentId, McpEntry, McpServer, McpTransport};
use crate::paths::LoomContext;
use crate::rules::split_merged;
use crate::skills::{list_skill_dirs, read_skill_meta, validate_skill_name};
use crate::store;

/// 规则来源候选。
#[derive(Debug, Clone, Serialize)]
pub struct RuleCandidate {
    /// 使用该文件的 Agent（同一物理文件可能被多个 Agent 共用）
    pub agents: Vec<AgentId>,
    pub path: String,
    /// 已去掉 Agent Loom 专属补充段落后的内容
    pub content: String,
    pub modified: Option<String>,
    pub size: usize,
}

/// Skill 的一个来源。
#[derive(Debug, Clone, Serialize)]
pub struct SkillSource {
    pub agents: Vec<AgentId>,
    pub path: PathBuf,
    pub display_path: String,
    pub modified: Option<String>,
    pub description: Option<String>,
    pub hash: String,
}

/// 同名 Skill 候选（可能有多个来源）。
#[derive(Debug, Clone, Serialize)]
pub struct SkillCandidate {
    pub name: String,
    pub sources: Vec<SkillSource>,
    /// 推荐来源下标（修改时间最新）
    pub recommended: usize,
    /// 所有来源内容是否一致
    pub identical: bool,
    /// 总库中是否已存在同名 Skill
    pub exists_in_loom: bool,
    /// 发现该 Skill 的全部 Agent（导入后作为默认分发矩阵）
    pub agents: BTreeSet<AgentId>,
}

/// MCP 定义的一个变体。
#[derive(Debug, Clone, Serialize)]
pub struct McpVariant {
    pub server: McpServer,
    pub agents: BTreeSet<AgentId>,
}

/// 同名 MCP 候选。
#[derive(Debug, Clone, Serialize)]
pub struct McpCandidate {
    pub name: String,
    pub variants: Vec<McpVariant>,
    /// 推荐变体（使用的 Agent 最多）
    pub recommended: usize,
    /// 发现该服务的全部 Agent
    pub agents: BTreeSet<AgentId>,
    pub exists_in_loom: bool,
}

/// 扫描结果。
#[derive(Debug, Clone, Serialize)]
pub struct ImportScan {
    pub rules: Vec<RuleCandidate>,
    pub skills: Vec<SkillCandidate>,
    pub mcp: Vec<McpCandidate>,
    pub warnings: Vec<String>,
}

/// 用户在向导中的选择。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportSelection {
    /// 作为公共规则导入的内容（None 表示不导入规则）
    pub rules_content: Option<String>,
    pub skills: Vec<SkillPick>,
    pub mcp: Vec<McpPick>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillPick {
    pub name: String,
    pub source_path: PathBuf,
    pub agents: BTreeSet<AgentId>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpPick {
    pub name: String,
    pub server: McpServer,
    pub agents: BTreeSet<AgentId>,
}

/// 导入结果。
#[derive(Debug, Clone, Serialize)]
pub struct ImportReport {
    pub backup_id: String,
    pub rules_imported: bool,
    pub skills_imported: usize,
    pub mcp_imported: usize,
}

/// 比较 MCP 定义时把 sse 归一为 http（部分 Agent 无法区分二者）。
fn mcp_key(s: &McpServer) -> McpServer {
    let mut k = s.clone();
    if k.transport == McpTransport::Sse {
        k.transport = McpTransport::Http;
    }
    k
}

/// 只读扫描本机 Agent 配置。
pub fn scan_import(ctx: &LoomContext) -> LoomResult<ImportScan> {
    let hub = store::load_hub(ctx)?;
    let loom_skills = ctx.skills_dir();
    let loom_skills_norm = normalize(&loom_skills);
    let mut warnings = Vec::new();

    // ---------- 规则 ----------
    let mut rules: Vec<(PathBuf, RuleCandidate)> = Vec::new();
    // ---------- Skills：canonical 路径 -> (名称, 来源) ----------
    let mut skill_sources: BTreeMap<PathBuf, (String, SkillSource)> = BTreeMap::new();
    // ---------- MCP：名称 -> 变体 ----------
    let mut mcp: BTreeMap<String, Vec<McpVariant>> = BTreeMap::new();

    for a in AgentId::ALL {
        let settings = hub.agent(a);
        // 已在 hub.json 中停用的 Agent 完全不参与扫描导入
        if !settings.enabled {
            continue;
        }
        let paths = resolve_paths(ctx, a, &settings);
        if !paths.detected() {
            continue;
        }

        if let Some(text) = read_text_opt(&paths.rules)? {
            let key = normalize(&paths.rules);
            if let Some((_, c)) = rules.iter_mut().find(|(k, _)| *k == key) {
                c.agents.push(a);
            } else if !text.trim().is_empty() {
                let (common, _) = split_merged(&text);
                rules.push((
                    key,
                    RuleCandidate {
                        agents: vec![a],
                        path: ctx.display(&paths.rules),
                        size: common.len(),
                        content: common,
                        modified: modified_rfc3339(&paths.rules),
                    },
                ));
            }
        }

        for name in list_skill_dirs(&paths.skills) {
            let p = paths.skills.join(&name);
            // 跳过本工具托管的软链接（指向总库）
            if read_link_abs(&p).is_some_and(|t| normalize(&t).starts_with(&loom_skills_norm)) {
                continue;
            }
            let real = normalize(&p);
            if real.starts_with(&loom_skills_norm) {
                continue;
            }
            if let Some((_, src)) = skill_sources.get_mut(&real) {
                if !src.agents.contains(&a) {
                    src.agents.push(a);
                }
                continue;
            }
            let (_has, _title, description) = read_skill_meta(&real);
            let hash = match hash_dir(&real) {
                Ok(h) => h,
                Err(e) => {
                    warnings.push(format!("读取 Skill 失败（{}）：{e}", ctx.display(&p)));
                    continue;
                }
            };
            skill_sources.insert(
                real.clone(),
                (
                    name,
                    SkillSource {
                        agents: vec![a],
                        display_path: ctx.display(&p),
                        path: real.clone(),
                        modified: latest_modified_in(&real).map(|d| d.to_rfc3339()),
                        description,
                        hash,
                    },
                ),
            );
        }

        for t in &paths.mcp {
            let Some(text) = read_text_opt(&t.path)? else { continue };
            match read_servers(t.format, &text, &t.path) {
                Ok(servers) => {
                    for (name, srv) in servers {
                        let variants = mcp.entry(name).or_default();
                        let key = mcp_key(&srv);
                        if let Some(v) = variants.iter_mut().find(|v| mcp_key(&v.server) == key) {
                            v.agents.insert(a);
                            // 任一来源声明了 sse，则保留 sse 语义
                            if srv.transport == McpTransport::Sse {
                                v.server.transport = McpTransport::Sse;
                            }
                        } else {
                            variants.push(McpVariant { server: srv, agents: [a].into() });
                        }
                    }
                }
                Err(e) => warnings.push(format!("{}：{e}", a.display_name())),
            }
        }
    }

    // 组装 Skills 候选
    let mut by_name: BTreeMap<String, Vec<SkillSource>> = BTreeMap::new();
    for (_, (name, src)) in skill_sources {
        by_name.entry(name).or_default().push(src);
    }
    let skills = by_name
        .into_iter()
        .map(|(name, sources)| {
            let recommended = sources
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.modified.cmp(&b.1.modified))
                .map(|(i, _)| i)
                .unwrap_or(0);
            let identical = sources.windows(2).all(|w| w[0].hash == w[1].hash);
            let agents = sources.iter().flat_map(|s| s.agents.iter().copied()).collect();
            SkillCandidate {
                exists_in_loom: loom_skills.join(&name).exists(),
                name,
                sources,
                recommended,
                identical,
                agents,
            }
        })
        .collect();

    let catalog = store::load_catalog(ctx)?;
    let mcp = mcp
        .into_iter()
        .map(|(name, variants)| {
            let recommended = variants
                .iter()
                .enumerate()
                .max_by_key(|(i, v)| (v.agents.len(), usize::MAX - i))
                .map(|(i, _)| i)
                .unwrap_or(0);
            let agents = variants.iter().flat_map(|v| v.agents.iter().copied()).collect();
            McpCandidate {
                exists_in_loom: catalog.servers.contains_key(&name),
                name,
                variants,
                recommended,
                agents,
            }
        })
        .collect();

    Ok(ImportScan {
        rules: rules.into_iter().map(|(_, c)| c).collect(),
        skills,
        mcp,
        warnings,
    })
}

/// 按用户选择写入真源目录（写前自动备份真源中将被覆盖的部分）。
pub fn apply_import(ctx: &LoomContext, sel: &ImportSelection) -> LoomResult<ImportReport> {
    store::ensure_layout(ctx)?;
    for p in &sel.skills {
        validate_skill_name(&p.name)?;
    }

    // 1. 备份
    let mut targets = vec![
        BackupTarget::file(ctx.hub_file(), "hub.json"),
        BackupTarget::file(ctx.mcp_file(), "mcp/servers.json"),
    ];
    if sel.rules_content.is_some() {
        targets.push(BackupTarget::file(ctx.common_rule_file(), "rules/common.md"));
    }
    for p in &sel.skills {
        targets.push(BackupTarget::entry(ctx.skills_dir().join(&p.name), format!("总库 Skill {}", p.name)));
    }
    let backup = create_backup(ctx, "导入前自动备份", &targets)?;

    // 2. 规则
    if let Some(content) = &sel.rules_content {
        let (common, _) = split_merged(content);
        store::save_common_rule(ctx, &common)?;
    }

    // 3. Skills（复制到总库）
    let mut hub = store::load_hub(ctx)?;
    for p in &sel.skills {
        let src = normalize(&p.source_path);
        if !src.join("SKILL.md").is_file() && !src.is_dir() {
            return Err(LoomError::Invalid(format!("Skill 来源不存在：{}", p.source_path.display())));
        }
        let dst = ctx.skills_dir().join(&p.name);
        if normalize(&dst) != src {
            remove_path(&dst)?;
            copy_dir_all(&src, &dst)?;
        }
        hub.skills.entry(p.name.clone()).or_default().extend(p.agents.iter().copied());
    }
    store::save_hub(ctx, &hub)?;

    // 4. MCP
    let mut catalog = store::load_catalog(ctx)?;
    for p in &sel.mcp {
        if p.name.trim().is_empty() {
            continue;
        }
        let entry = catalog.servers.entry(p.name.clone()).or_insert_with(McpEntry::default);
        entry.server = p.server.clone();
        entry.agents.extend(p.agents.iter().copied());
    }
    store::save_catalog(ctx, &catalog)?;

    Ok(ImportReport {
        backup_id: backup.id,
        rules_imported: sel.rules_content.is_some(),
        skills_imported: sel.skills.len(),
        mcp_imported: sel.mcp.len(),
    })
}
