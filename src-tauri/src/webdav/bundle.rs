//! 白名单数据模型。总库设置单独投影，避免新加的本机字段被意外上传。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::backup::{create_backup, restore_backup, BackupTarget};
use crate::error::{LoomError, LoomResult};
use crate::fsutil::{exists_no_follow, sha256_hex, write_text_atomic};
use crate::model::{AgentId, LanguageMode, McpCatalog, ProfilePreset, SkillSyncMode, ThemeMode};
use crate::paths::LoomContext;
use crate::skill_library::{
    install_missing, prepare_git_install, prepare_install, PreparedInstall,
};
use crate::skill_updates::remote::{parallel_map, portable_component};
use crate::skills::{list_skill_dirs, validate_skill_name};
use crate::store;

pub const PLAIN: &str = "agent-loom-sync-v1";
pub const MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncBundle {
    pub format: String,
    pub strip_mcp_secrets: bool,
    rules: SharedRules,
    mcp: McpCatalog,
    hub: SharedHub,
    skills_manifest: Vec<SkillManifest>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SharedRules {
    common: String,
    overrides: BTreeMap<AgentId, String>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SharedHub {
    agents_enabled: BTreeMap<AgentId, bool>,
    skill_sync_mode: SkillSyncMode,
    /// 旧同步包没有该字段，拉取时沿用本机主题。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    theme: Option<ThemeMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    language: Option<LanguageMode>,
    profiles: BTreeMap<String, ProfilePreset>,
    active_profile: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SourceType {
    Local,
    WellKnown,
    Git,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillManifest {
    pub name: String,
    pub enabled_agents: BTreeSet<AgentId>,
    pub source_type: SourceType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_url: Option<String>,
}

impl SkillManifest {
    fn local(name: String) -> Self {
        Self {
            name,
            enabled_agents: BTreeSet::new(),
            source_type: SourceType::Local,
            source_url: None,
            source_base_url: None,
            git_url: None,
        }
    }

    fn install_url(&self) -> Option<Url> {
        match self.source_type {
            SourceType::Git => usable_url(self.git_url.as_deref()?, true),
            SourceType::WellKnown => {
                if let Some(base) = self
                    .source_base_url
                    .as_deref()
                    .and_then(|s| usable_url(s, false))
                {
                    let mut url = base;
                    url.path_segments_mut().ok()?.pop_if_empty().extend([
                        ".well-known",
                        "skills",
                        &self.name,
                        "SKILL.md",
                    ]);
                    return Some(url);
                }
                let url = usable_url(self.source_url.as_deref()?, false)?;
                if url.path().ends_with("/SKILL.md") {
                    return Some(url);
                }
                let mut url = url;
                if let Some((base, _)) = url.path().split_once("/.well-known/skills/") {
                    let base = base.to_owned();
                    url.set_path(&base);
                }
                url.path_segments_mut().ok()?.pop_if_empty().extend([
                    ".well-known",
                    "skills",
                    &self.name,
                    "SKILL.md",
                ]);
                Some(url)
            }
            SourceType::Local => None,
        }
    }
}

fn invalid(message: impl Into<String>) -> LoomError {
    LoomError::Invalid(message.into())
}

fn usable_url(value: &str, git: bool) -> Option<Url> {
    // 仅同步真正的网络来源，跳过 file URL、本机路径和嵌入式访问令牌。
    let scp = if git && !value.contains("://") {
        value
            .split_once(':')
            .and_then(|(host, path)| host.contains('@').then(|| format!("ssh://{host}/{path}")))
    } else {
        None
    };
    let url = Url::parse(scp.as_deref().unwrap_or(value)).ok()?;
    let permitted =
        matches!(url.scheme(), "http" | "https") || git && matches!(url.scheme(), "git" | "ssh");
    (permitted
        && url.host().is_some()
        && url.query().is_none()
        && url.fragment().is_none()
        && url.password().is_none()
        && (url.scheme() == "ssh" || url.username().is_empty()))
    .then_some(url)
}

fn check_name(name: &str) -> LoomResult<()> {
    validate_skill_name(name)?;
    if !portable_component(name) {
        return Err(invalid("WebDAV 清单中的 Skill 名称不安全"));
    }
    Ok(())
}

fn source_file(ctx: &LoomContext) -> PathBuf {
    ctx.loom_home.join(".webdav-skill-sources.json")
}
fn read_optional_json<T: serde::de::DeserializeOwned + Default>(path: &Path) -> LoomResult<T> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| LoomError::json(path, e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(LoomError::io(path)(e)),
    }
}

fn source_from_lock(name: &str, row: &Value) -> Option<SkillManifest> {
    let mut item = SkillManifest::local(name.to_owned());
    let source = |key: &str| row.get(key).and_then(Value::as_str);
    match source("sourceType")? {
        "well-known" => {
            item.source_type = SourceType::WellKnown;
            item.source_url = source("sourceUrl")
                .and_then(|s| usable_url(s, false))
                .map(String::from);
            item.source_base_url = source("sourceBaseUrl")
                .and_then(|s| usable_url(s, false))
                .map(String::from);
        }
        "git" => {
            item.source_type = SourceType::Git;
            item.git_url = source("sourceUrl")
                .or_else(|| source("source"))
                .and_then(|s| usable_url(s, true))
                .map(String::from);
        }
        _ => return None,
    }
    item.install_url().map(|_| item)
}

fn git_source(name: &str, skill: &Path) -> Option<SkillManifest> {
    let file = skill.join(".git/config");
    if !fs::symlink_metadata(&file).is_ok_and(|meta| meta.is_file()) {
        return None;
    }
    let output = Command::new("git")
        .args(["config", "--no-includes", "--file"])
        .arg(file)
        .args(["--get", "remote.origin.url"])
        .output()
        .ok()?;
    let url = std::str::from_utf8(&output.stdout).ok()?.trim();
    if !output.status.success() {
        return None;
    }
    let mut item = SkillManifest::local(name.to_owned());
    item.source_type = SourceType::Git;
    item.git_url = Some(usable_url(url, true)?.into());
    Some(item)
}

impl SyncBundle {
    pub fn capture(ctx: &LoomContext, strip: bool) -> LoomResult<Self> {
        let disk = store::load_hub(ctx)?;
        let mut mcp = store::load_catalog(ctx)?;
        if strip {
            for row in mcp.servers.values_mut() {
                row.server
                    .env
                    .values_mut()
                    .chain(row.server.headers.values_mut())
                    .for_each(String::clear);
            }
        }
        let lock = read_optional_json::<Value>(&ctx.agent_home.join(".agents/.skill-lock.json"))?;
        let saved = read_optional_json::<BTreeMap<String, SkillManifest>>(&source_file(ctx))?;
        let dirs = list_skill_dirs(&ctx.skills_dir());
        let names: BTreeSet<_> = dirs.iter().chain(disk.skills.keys()).collect();
        let mut skills_manifest = Vec::new();
        for name in names {
            check_name(name)?;
            let mut item = lock
                .get("skills")
                .and_then(|value| value.get(name))
                .and_then(|row| source_from_lock(name, row))
                .or_else(|| git_source(name, &ctx.skills_dir().join(name)))
                .or_else(|| {
                    saved
                        .get(name)
                        .filter(|item| item.name == *name && item.install_url().is_some())
                        .cloned()
                })
                .unwrap_or_else(|| SkillManifest::local(name.clone()));
            item.enabled_agents = disk.skills.get(name).cloned().unwrap_or_default();
            skills_manifest.push(item);
        }
        let bundle = Self {
            format: PLAIN.into(),
            strip_mcp_secrets: strip,
            mcp,
            rules: SharedRules {
                common: store::load_common_rule(ctx)?,
                overrides: store::load_overrides(ctx)?,
            },
            hub: SharedHub {
                agents_enabled: AgentId::ALL
                    .into_iter()
                    .map(|a| (a, disk.agent(a).enabled))
                    .collect(),
                skill_sync_mode: disk.skill_sync_mode,
                theme: Some(disk.theme),
                language: Some(disk.language),
                profiles: disk.profiles,
                active_profile: disk.active_profile,
            },
            skills_manifest,
        };
        bundle.validate()?;
        Ok(bundle)
    }

    pub fn validate(&self) -> LoomResult<()> {
        if self.format != PLAIN {
            return Err(invalid("不支持此 WebDAV 同步包版本"));
        }
        let mut names = BTreeSet::new();
        for skill in &self.skills_manifest {
            check_name(&skill.name)?;
            if !names.insert(skill.name.to_lowercase()) {
                return Err(invalid("WebDAV 清单含重复 Skill 名称"));
            }
            for (url, git) in [
                (&skill.source_url, false),
                (&skill.source_base_url, false),
                (&skill.git_url, true),
            ] {
                if url
                    .as_ref()
                    .is_some_and(|url| usable_url(url, git).is_none())
                {
                    return Err(invalid("WebDAV 清单含不安全的 Skill 来源地址"));
                }
            }
        }
        if self
            .hub
            .active_profile
            .as_ref()
            .is_some_and(|id| !self.hub.profiles.contains_key(id))
            || self.mcp.servers.keys().any(|name| name.trim().is_empty())
        {
            return Err(invalid("WebDAV 同步包的场景或 MCP 清单无效"));
        }
        Ok(())
    }

    pub(super) fn preview(&self, ctx: &LoomContext, encrypted: bool) -> LoomResult<PullPreview> {
        let local_hub = store::load_hub(ctx)?;
        let local_mcp = store::load_catalog(ctx)?;
        let mcp = self.merged_mcp(&local_mcp);
        let local_overrides = store::load_overrides(ctx)?;
        let common = store::load_common_rule(ctx)?;
        let local_skills = list_skill_dirs(&ctx.skills_dir());
        let rules_changes = usize::from(self.rules.common != common)
            + changed(&local_overrides, &self.rules.overrides);
        let scene_changes = changed(&local_hub.profiles, &self.hub.profiles)
            + usize::from(local_hub.active_profile != self.hub.active_profile);
        let mut result = PullPreview {
            fingerprint: sha256_hex(
                &serde_json::to_vec(&(
                    self,
                    &local_hub,
                    &local_mcp,
                    &local_overrides,
                    common,
                    local_skills,
                ))
                .map_err(|_| invalid("无法校验 WebDAV 同步包"))?,
            ),
            encrypted,
            rules_changes,
            mcp_changes: changed(&local_mcp.servers, &mcp.servers),
            scene_changes,
            theme_change: self.hub.theme.filter(|mode| *mode != local_hub.theme),
            language_change: self.hub.language.filter(|mode| *mode != local_hub.language),
            installed: vec![],
            installable: vec![],
            unavailable: vec![],
        };
        for skill in &self.skills_manifest {
            let bucket = if ctx.skills_dir().join(&skill.name).is_dir() {
                &mut result.installed
            } else if skill.install_url().is_some() {
                &mut result.installable
            } else {
                &mut result.unavailable
            };
            bucket.push(skill.clone());
        }
        Ok(result)
    }

    fn merged_mcp(&self, local: &McpCatalog) -> McpCatalog {
        let mut result = self.mcp.clone();
        if self.strip_mcp_secrets {
            for (name, row) in &mut result.servers {
                let old = local.servers.get(name);
                for (key, value) in &mut row.server.env {
                    *value = old
                        .and_then(|entry| entry.server.env.get(key))
                        .cloned()
                        .unwrap_or_default();
                }
                // HTTP 头字段名称不区分大小写，旧配置中同一个键可能采用不同拼写。
                for (key, value) in &mut row.server.headers {
                    *value = old
                        .and_then(|entry| {
                            let headers = &entry.server.headers;
                            headers.get(key).or_else(|| {
                                headers.iter().find_map(|(name, value)| {
                                    name.eq_ignore_ascii_case(key).then_some(value)
                                })
                            })
                        })
                        .cloned()
                        .unwrap_or_default();
                }
            }
        }
        result
    }

    pub(super) fn prepare_installs(
        &self,
        ctx: &LoomContext,
        enabled: bool,
    ) -> Vec<(String, LoomResult<PreparedInstall>)> {
        if !enabled {
            return vec![];
        }
        let jobs: Vec<_> = self
            .skills_manifest
            .iter()
            .filter(|item| !ctx.skills_dir().join(&item.name).is_dir())
            .filter_map(|item| item.install_url().map(|url| (item, url)))
            .collect();
        parallel_map(&jobs, |(item, url)| {
            let result = match item.source_type {
                _ if exists_no_follow(&ctx.skills_dir().join(&item.name)) => {
                    Err(invalid("同名路径已被占用"))
                }
                SourceType::Git => prepare_git_install(url),
                _ => prepare_install(url.as_str()),
            };
            (item.name.clone(), result)
        })
    }

    pub(super) fn apply(
        self,
        ctx: &LoomContext,
        pending: Vec<(String, LoomResult<PreparedInstall>)>,
    ) -> LoomResult<PullResult> {
        let sources = source_file(ctx);
        let mut files = vec![
            ctx.hub_file(),
            ctx.mcp_file(),
            ctx.common_rule_file(),
            sources.clone(),
        ];
        files.extend(AgentId::ALL.map(|a| store::override_file(ctx, a)));
        for path in files.iter().cloned().chain([
            ctx.skills_dir(),
            ctx.rules_dir(),
            ctx.overrides_dir(),
            ctx.loom_home.join("mcp"),
        ]) {
            if fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_symlink()) {
                return Err(invalid(format!(
                    "WebDAV 同步路径不能是软链：{}",
                    path.display()
                )));
            }
        }
        let mut targets: Vec<_> = files
            .iter()
            .map(|file| BackupTarget::file(file, "WebDAV 总库"))
            .collect();
        targets.extend(
            pending
                .iter()
                .filter(|(name, prepared)| {
                    prepared.is_ok() && !exists_no_follow(&ctx.skills_dir().join(name))
                })
                .map(|(name, _)| {
                    BackupTarget::entry(ctx.skills_dir().join(name), format!("补装 Skill {name}"))
                }),
        );
        let backup = create_backup(ctx, "应用 WebDAV 总库前自动备份", &targets)?;
        let write_config = || -> LoomResult<()> {
            let mut hub = store::load_hub(ctx)?;
            for (agent, enabled) in &self.hub.agents_enabled {
                hub.agents.entry(*agent).or_default().enabled = *enabled;
            }
            hub.skill_sync_mode = self.hub.skill_sync_mode;
            if let Some(theme) = self.hub.theme {
                hub.theme = theme;
            }
            if let Some(language) = self.hub.language {
                hub.language = language;
            }
            hub.profiles = self.hub.profiles.clone();
            hub.active_profile = self.hub.active_profile.clone();
            hub.skills = self
                .skills_manifest
                .iter()
                .filter(|item| !item.enabled_agents.is_empty())
                .map(|item| (item.name.clone(), item.enabled_agents.clone()))
                .collect();
            store::save_hub(ctx, &hub)?;
            let mut records = read_optional_json::<BTreeMap<String, SkillManifest>>(&sources)?;
            for item in &self.skills_manifest {
                records.insert(item.name.clone(), item.clone());
            }
            let records =
                serde_json::to_string(&records).map_err(|_| invalid("无法保留 Skill 来源"))?;
            write_text_atomic(&sources, &records)?;
            store::save_catalog(ctx, &self.merged_mcp(&store::load_catalog(ctx)?))?;
            store::save_common_rule(ctx, &self.rules.common)?;
            for agent in AgentId::ALL {
                store::save_override(
                    ctx,
                    agent,
                    self.rules.overrides.get(&agent).map_or("", String::as_str),
                )?;
            }
            Ok(())
        };
        if let Err(error) = write_config() {
            restore_backup(ctx, &backup.id).map_err(|restore| {
                invalid(format!(
                    "应用失败（{error}），请使用备份 {} 回滚（{restore}）",
                    backup.id
                ))
            })?;
            return Err(error);
        }
        let mut result = PullResult {
            backup_id: backup.id,
            installed: vec![],
            failed: vec![],
        };
        for (name, prepared) in pending {
            if ctx.skills_dir().join(&name).is_dir() {
                continue;
            }
            match prepared.and_then(|prepared| install_missing(ctx, prepared, &name)) {
                Ok(()) => result.installed.push(name),
                Err(error) => result.failed.push(SkillFailure {
                    name,
                    error: error.to_string(),
                }),
            }
        }
        Ok(result)
    }
}

fn changed<K: Ord, V: PartialEq>(left: &BTreeMap<K, V>, right: &BTreeMap<K, V>) -> usize {
    left.keys()
        .chain(right.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|key| left.get(*key) != right.get(*key))
        .count()
}

#[derive(Debug, Serialize)]
pub struct PullPreview {
    pub fingerprint: String,
    pub encrypted: bool,
    pub rules_changes: usize,
    pub mcp_changes: usize,
    pub scene_changes: usize,
    pub theme_change: Option<ThemeMode>,
    pub language_change: Option<LanguageMode>,
    pub installed: Vec<SkillManifest>,
    pub installable: Vec<SkillManifest>,
    pub unavailable: Vec<SkillManifest>,
}

#[derive(Debug, Serialize)]
pub struct PullResult {
    pub backup_id: String,
    pub installed: Vec<String>,
    pub failed: Vec<SkillFailure>,
}

#[derive(Debug, Serialize)]
pub struct SkillFailure {
    pub name: String,
    pub error: String,
}
