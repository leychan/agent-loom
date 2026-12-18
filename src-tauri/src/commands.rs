//! Tauri 命令层：把核心逻辑暴露给前端（`invoke("命令名", 参数)`）。
//!
//! 约定：
//! - 每个命令都基于磁盘上的真源文件重新计算（无内存缓存），保证与外部编辑保持一致；
//! - 写操作通过 `write_lock` 串行化，避免并发写入同一文件；
//! - 错误统一以中文字符串返回给前端（见 `LoomError` 的 Serialize 实现）。

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::adapters::resolve_paths;
use crate::backup::{self, BackupManifest, BackupTarget, RestoreReport};
use crate::desktop_entry::{DesktopEntry, DesktopStatus};
use crate::error::{LoomError, LoomResult};
use crate::fsutil::read_text_opt;
use crate::import::{self, ImportReport, ImportScan, ImportSelection};
use crate::local_rules::{self, LocalRuleInfo, SaveLocalRuleReport};
use crate::mcp_health::{self, McpHealth};
use crate::mcp_snippet::{self, ParsedMcpServer};
use crate::model::{AgentId, AppLocale, HubConfig, LanguageMode, McpCatalog, McpServer, ProfilePreset, ThemeMode};
use crate::paths::LoomContext;
use crate::profiles::{self, ProfileApplyResult};
use crate::rules::merge_profile_rules;
use crate::skill_library::{self, SkillDetail, SkillInstallResult};
use crate::skill_updates::{self, SkillUpdateApplyResult, SkillUpdatesReport};
use crate::skills::{self, SkillInfo};
use crate::store;
use crate::sync::{self, unified_diff, SyncPlan, SyncReport};
use crate::tray::{self, TrayAction, TrayState};
use crate::webdav::{self, PullPreview, PullResult, PushResult, WebDavConfig};

/// 应用全局状态。
pub struct AppState {
    pub ctx: LoomContext,
    pub write_lock: Mutex<()>,
}

impl AppState {
    pub fn new(ctx: LoomContext) -> Self {
        Self { ctx, write_lock: Mutex::new(()) }
    }

    /// 获取写锁并确保真源目录已初始化。
    fn write(&self) -> LoomResult<(std::sync::MutexGuard<'_, ()>, std::fs::File)> {
        let g = self.write_lock.lock().map_err(|_| LoomError::Invalid("内部锁异常".into()))?;
        let file = store::lock_writes(&self.ctx)?;
        store::ensure_layout(&self.ctx)?;
        Ok((g, file))
    }
}

type CmdResult<T> = Result<T, LoomError>;

#[tauri::command]
pub async fn get_webdav_config(state: State<'_, AppState>) -> CmdResult<WebDavConfig> {
    webdav::load_config(&state.ctx)
}

#[tauri::command]
pub async fn save_webdav_config(state: State<'_, AppState>, config: WebDavConfig) -> CmdResult<WebDavConfig> {
    let _guard = state.write()?;
    webdav::save_config(&state.ctx, config)
}

async fn run_background<T: Send + 'static>(
    work: impl FnOnce() -> CmdResult<T> + Send + 'static,
) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(work).await
        .map_err(|_| LoomError::Invalid("后台任务异常，请重试".into()))?
}

#[tauri::command]
pub async fn test_webdav_connection(state: State<'_, AppState>) -> CmdResult<String> {
    let ctx = state.ctx.clone();
    run_background(move || webdav::test_connection(&ctx)).await
}

#[tauri::command]
pub async fn webdav_push(app: AppHandle, passphrase: Option<String>) -> CmdResult<PushResult> {
    run_background(move || {
        let state = app.state::<AppState>();
        let prepared = {
            let _guard = state.write_lock.lock().map_err(|_| LoomError::Invalid("内部锁异常".into()))?;
            webdav::PreparedPush::capture(&state.ctx)?
        };
        prepared.send(passphrase.as_deref())
    }).await
}

#[tauri::command]
pub async fn webdav_pull_preview(app: AppHandle, passphrase: Option<String>) -> CmdResult<PullPreview> {
    run_background(move || {
        let state = app.state::<AppState>();
        let download = webdav::Download::fetch(&state.ctx, passphrase.as_deref())?;
        let _guard = state.write_lock.lock().map_err(|_| LoomError::Invalid("内部锁异常".into()))?;
        download.preview(&state.ctx)
    }).await
}

#[tauri::command]
pub async fn webdav_pull_apply(app: AppHandle, passphrase: Option<String>, auto_install_missing_skills: bool, fingerprint: Option<String>) -> CmdResult<PullResult> {
    run_background(move || {
        let state = app.state::<AppState>();
        let download = webdav::Download::fetch(&state.ctx, passphrase.as_deref())?;
        // 下载、解密和补装准备不占用本机写锁。备份与修改在锁内完成。
        let prepared = download.prepare(&state.ctx, auto_install_missing_skills, fingerprint.as_deref())?;
        let result = {
            let _guard = state.write_lock.lock().map_err(|_| LoomError::Invalid("内部锁异常".into()))?;
            let _file = store::lock_writes(&state.ctx)?;
            prepared.apply(&state.ctx)?
        };
        tray::refresh(&app);
        Ok(result)
    }).await
}

#[tauri::command]
pub async fn get_desktop_entry_status() -> CmdResult<DesktopStatus> {
    run_background(|| DesktopEntry::current()?.status()).await
}

#[tauri::command]
pub async fn install_desktop_entry() -> CmdResult<DesktopStatus> {
    run_background(|| DesktopEntry::current()?.install()).await
}

#[tauri::command]
pub async fn uninstall_desktop_entry() -> CmdResult<DesktopStatus> {
    run_background(|| DesktopEntry::current()?.uninstall()).await
}

// ---------------------------------------------------------------------------
// 总览 & 设置
// ---------------------------------------------------------------------------

/// 总览数据。
#[derive(Serialize)]
pub struct Overview {
    pub loom_home: String,
    pub agent_home: String,
    pub initialized: bool,
    pub last_sync: Option<String>,
    pub plan: SyncPlan,
}

#[tauri::command]
pub async fn get_overview(state: State<'_, AppState>) -> CmdResult<Overview> {
    let ctx = &state.ctx;
    {
        let _g = state.write()?;
    }
    Ok(Overview {
        loom_home: ctx.loom_home.display().to_string(),
        agent_home: ctx.agent_home.display().to_string(),
        initialized: store::is_initialized(ctx),
        last_sync: store::load_state(ctx)?.last_sync,
        plan: sync::plan_sync(ctx, false)?,
    })
}

#[tauri::command]
pub async fn get_hub(state: State<'_, AppState>) -> CmdResult<HubConfig> {
    store::load_hub(&state.ctx)
}

#[tauri::command]
pub async fn save_hub(state: State<'_, AppState>, hub: HubConfig) -> CmdResult<()> {
    let _g = state.write()?;
    // Skills 矩阵由 Skills 页单独维护，这里保留磁盘上的最新值，避免覆盖
    let mut disk = store::load_hub(&state.ctx)?;
    disk.version = hub.version;
    disk.skill_sync_mode = hub.skill_sync_mode;
    disk.agents = hub.agents;
    store::save_hub(&state.ctx, &disk)
}

#[tauri::command]
pub async fn set_minimize_to_tray(state: State<'_, AppState>, enabled: bool) -> CmdResult<()> {
    let _guard = state.write()?;
    let mut hub = store::load_hub(&state.ctx)?;
    hub.minimize_to_tray = enabled;
    store::save_hub(&state.ctx, &hub)
}

/// 只保存外观偏好，避免覆盖设置页或场景刚更新的数据。
#[tauri::command]
pub async fn set_theme_mode(state: State<'_, AppState>, theme: ThemeMode) -> CmdResult<()> {
    let _guard = state.write()?;
    let mut hub = store::load_hub(&state.ctx)?;
    hub.theme = theme;
    store::save_hub(&state.ctx, &hub)
}

#[tauri::command]
pub async fn set_language_mode(
    app: AppHandle, state: State<'_, AppState>, language: LanguageMode,
) -> CmdResult<()> {
    {
        let _guard = state.write()?;
        let mut hub = store::load_hub(&state.ctx)?;
        hub.language = language;
        store::save_hub(&state.ctx, &hub)?;
    }
    tray::refresh(&app);
    Ok(())
}

/// WebView 的实际系统语言可能与启动程序时的 POSIX 环境不同。
#[tauri::command]
pub(crate) fn set_browser_locale(app: AppHandle, state: State<'_, TrayState>, locale: AppLocale) {
    if state.set_browser_locale(locale) {
        tray::refresh(&app);
    }
}

#[tauri::command]
pub(crate) fn take_tray_actions(state: State<'_, TrayState>) -> Vec<TrayAction> {
    state.take_actions()
}

#[tauri::command]
pub async fn save_profile(
    app: AppHandle, id: String, name: String, description: String,
    extra_rule: Option<String>, capture_current: bool, personal_template: Option<bool>,
) -> CmdResult<ProfilePreset> {
    let profile = {
        let state = app.state::<AppState>();
        let _guard = state.write()?;
        profiles::save_profile(&state.ctx, &id, name, description, extra_rule, capture_current, personal_template.unwrap_or_default())?
    };
    tray::refresh(&app);
    Ok(profile)
}

#[tauri::command]
pub async fn delete_profile(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<()> {
    {
        let _guard = state.write()?;
        profiles::delete_profile(&state.ctx, &id)?;
    }
    tray::refresh(&app);
    Ok(())
}

#[tauri::command]
pub async fn apply_profile(app: AppHandle, id: String) -> CmdResult<ProfileApplyResult> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let result = {
            let _guard = state.write()?;
            profiles::apply_profile(&state.ctx, &id)?
        };
        tray::refresh(&app);
        Ok(result)
    }).await.map_err(|_| LoomError::Invalid("后台切换场景任务异常".into()))?
}

/// 单个 Agent 的路径信息（设置页使用）：当前生效路径 + 默认路径 + 用户覆盖值。
#[derive(Serialize)]
pub struct AgentPathInfo {
    pub agent: AgentId,
    pub display_name: String,
    pub enabled: bool,
    pub detected: bool,
    /// 当前生效的路径（已应用覆盖）
    pub rules: String,
    pub skills: String,
    pub mcp: Vec<String>,
    /// 平台默认路径（用于"恢复默认"与输入框占位提示）
    pub default_rules: String,
    pub default_skills: String,
    pub default_mcp: String,
    /// hub.json 中的覆盖值（为空表示使用默认）
    pub override_rules: Option<String>,
    pub override_skills: Option<String>,
    pub override_mcp: Option<String>,
}

#[tauri::command]
pub async fn get_agent_paths(state: State<'_, AppState>) -> CmdResult<Vec<AgentPathInfo>> {
    let hub = store::load_hub(&state.ctx)?;
    let ctx = &state.ctx;
    Ok(AgentId::ALL
        .into_iter()
        .map(|a| {
            let s = hub.agent(a);
            let p = resolve_paths(ctx, a, &s);
            // 用空设置解析一遍即得到默认路径
            let d = resolve_paths(ctx, a, &crate::model::AgentSettings::default());
            let show = |o: &Option<PathBuf>| o.as_ref().map(|x| x.display().to_string());
            AgentPathInfo {
                agent: a,
                display_name: a.display_name().into(),
                enabled: s.enabled,
                detected: p.detected(),
                rules: ctx.display(&p.rules),
                skills: ctx.display(&p.skills),
                mcp: p
                    .mcp
                    .iter()
                    .map(|t| {
                        let s = ctx.display(&t.path);
                        if t.optional { format!("{s}（若存在）") } else { s }
                    })
                    .collect(),
                default_rules: ctx.display(&d.rules),
                default_skills: ctx.display(&d.skills),
                default_mcp: ctx.display(&d.mcp[0].path),
                override_rules: show(&s.rules_path),
                override_skills: show(&s.skills_dir),
                override_mcp: show(&s.mcp_path),
            }
        })
        .collect())
}

// ---------------------------------------------------------------------------
// 本机规则文件直编
// ---------------------------------------------------------------------------

/// 读取指定 Agent 的本机规则文件（路径、是否存在、软链信息、内容）。
#[tauri::command]
pub async fn read_agent_local_rule(state: State<'_, AppState>, agent: AgentId) -> CmdResult<LocalRuleInfo> {
    local_rules::read_agent_local_rule(&state.ctx, agent)
}

/// 直接保存指定 Agent 的本机规则文件（保存前自动备份；可选断开软链）。
#[tauri::command]
pub async fn save_agent_local_rule(
    state: State<'_, AppState>,
    agent: AgentId,
    content: String,
    unlink_symlink: bool,
) -> CmdResult<SaveLocalRuleReport> {
    let _g = state.write()?;
    local_rules::save_agent_local_rule(&state.ctx, agent, &content, unlink_symlink)
}

// ---------------------------------------------------------------------------
// 规则
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct RulesData {
    pub common: String,
    pub overrides: BTreeMap<AgentId, String>,
}

#[tauri::command]
pub async fn get_rules(state: State<'_, AppState>) -> CmdResult<RulesData> {
    Ok(RulesData {
        common: store::load_common_rule(&state.ctx)?,
        overrides: store::load_overrides(&state.ctx)?,
    })
}

/// 保存规则：`agent` 为空表示公共规则，否则为该 Agent 的专属补充。
#[tauri::command]
pub async fn save_rule(state: State<'_, AppState>, agent: Option<AgentId>, content: String) -> CmdResult<()> {
    let _g = state.write()?;
    match agent {
        None => store::save_common_rule(&state.ctx, &content),
        Some(a) => store::save_override(&state.ctx, a, &content),
    }
}

/// 规则预览：合并结果 + 与本机目标文件的 Diff。
#[derive(Serialize)]
pub struct RulePreview {
    pub agent: AgentId,
    pub merged: String,
    pub target_path: String,
    pub current: Option<String>,
    pub diff: String,
}

/// 基于"编辑器中尚未保存的内容"实时计算合并结果与 Diff。
#[tauri::command]
pub async fn preview_rule(
    state: State<'_, AppState>,
    agent: AgentId,
    common: String,
    override_text: Option<String>,
) -> CmdResult<RulePreview> {
    let hub = store::load_hub(&state.ctx)?;
    let paths = resolve_paths(&state.ctx, agent, &hub.agent(agent));
    let merged = merge_profile_rules(&common, hub.profile_rule(), override_text.as_deref(), agent);
    let current = read_text_opt(&paths.rules)?;
    let display = state.ctx.display(&paths.rules);
    let diff = unified_diff(current.as_deref().unwrap_or(""), &merged, &display);
    Ok(RulePreview { agent, merged, target_path: display, current, diff })
}

// ---------------------------------------------------------------------------
// Skills
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn list_skills(state: State<'_, AppState>) -> CmdResult<Vec<SkillInfo>> {
    let hub = store::load_hub(&state.ctx)?;
    Ok(skills::list_skills(&state.ctx, &hub))
}

/// 保存 Skills 分发矩阵（skill 名称 -> Agent 集合）。
#[tauri::command]
pub async fn save_skill_matrix(
    state: State<'_, AppState>,
    matrix: BTreeMap<String, BTreeSet<AgentId>>,
) -> CmdResult<()> {
    let _g = state.write()?;
    let mut hub = store::load_hub(&state.ctx)?;
    for (name, agents) in matrix {
        if agents.is_empty() {
            hub.skills.remove(&name);
        } else {
            hub.skills.insert(name, agents);
        }
    }
    store::save_hub(&state.ctx, &hub)
}

/// 从本地文件夹导入 Skill，返回 skill 名称。
#[tauri::command]
pub async fn import_skill(state: State<'_, AppState>, path: PathBuf, overwrite: Option<bool>) -> CmdResult<String> {
    let _g = state.write()?;
    skills::import_skill_folder(&state.ctx, &path, overwrite.unwrap_or_default())
}

#[tauri::command]
pub async fn read_skill_detail(state: State<'_, AppState>, name: String) -> CmdResult<SkillDetail> {
    let ctx = state.ctx.clone();
    tauri::async_runtime::spawn_blocking(move || skill_library::read_skill_detail(&ctx, &name))
        .await.map_err(|_| LoomError::Invalid("后台 Skill 预览任务异常".into()))?
}

#[tauri::command]
pub async fn read_skill_file(state: State<'_, AppState>, name: String, rel_path: String) -> CmdResult<String> {
    let ctx = state.ctx.clone();
    tauri::async_runtime::spawn_blocking(move || skill_library::read_skill_file(&ctx, &name, &rel_path))
        .await.map_err(|_| LoomError::Invalid("后台 Skill 文件预览任务异常".into()))?
}

#[tauri::command]
pub async fn install_skill_from_url(app: AppHandle, url: String, overwrite: Option<bool>) -> CmdResult<SkillInstallResult> {
    tauri::async_runtime::spawn_blocking(move || {
        let prepared = skill_library::prepare_install(&url)?;
        let state = app.state::<AppState>();
        let _guard = state.write()?;
        skill_library::apply_install(&state.ctx, prepared, overwrite.unwrap_or_default())
    }).await.map_err(|_| LoomError::Invalid("后台 Skill 安装任务异常".into()))?
}

#[tauri::command]
pub async fn check_skill_updates(state: State<'_, AppState>) -> CmdResult<SkillUpdatesReport> {
    let ctx = state.ctx.clone();
    tauri::async_runtime::spawn_blocking(move || skill_updates::check_skill_updates(&ctx))
        .await.map_err(|e| LoomError::Invalid(format!("后台更新检查异常：{e}")))?
}

#[tauri::command]
pub async fn update_skills(app: AppHandle, names: Vec<String>) -> CmdResult<SkillUpdateApplyResult> {
    // 网络、Git 与磁盘备份在后台运行，写锁避免与同步、导入和回滚并发替换目录。
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let _guard = state.write()?;
        skill_updates::update_skills(&state.ctx, names)
    }).await.map_err(|e| LoomError::Invalid(format!("后台 Skill 更新异常：{e}")))?
}

/// 从总库删除 Skill（先备份），返回备份 ID。
#[tauri::command]
pub async fn delete_skill(state: State<'_, AppState>, name: String) -> CmdResult<String> {
    let _g = state.write()?;
    skills::validate_skill_name(&name)?;
    let dir = state.ctx.skills_dir().join(&name);
    let b = backup::create_backup(
        &state.ctx,
        &format!("删除 Skill {name} 前自动备份"),
        &[BackupTarget::entry(&dir, format!("总库 Skill {name}")), BackupTarget::file(state.ctx.hub_file(), "hub.json")],
    )?;
    crate::fsutil::remove_path(&dir)?;
    let mut hub = store::load_hub(&state.ctx)?;
    hub.skills.remove(&name);
    store::save_hub(&state.ctx, &hub)?;
    Ok(b.id)
}

// ---------------------------------------------------------------------------
// MCP
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn get_mcp(state: State<'_, AppState>) -> CmdResult<McpCatalog> {
    store::load_catalog(&state.ctx)
}

#[tauri::command]
pub async fn save_mcp(state: State<'_, AppState>, catalog: McpCatalog) -> CmdResult<()> {
    let _g = state.write()?;
    store::save_catalog(&state.ctx, &catalog)
}

#[tauri::command]
pub async fn parse_mcp_snippet(raw: String) -> CmdResult<Vec<ParsedMcpServer>> {
    mcp_snippet::parse_mcp_snippet(&raw)
}

#[tauri::command]
pub async fn import_mcp_servers(state: State<'_, AppState>, entries: BTreeMap<String, McpServer>, overwrite: bool) -> CmdResult<()> {
    let _guard = state.write()?;
    mcp_snippet::import_mcp_servers(&state.ctx, entries, overwrite)
}

#[tauri::command]
pub async fn check_mcp_health(state: State<'_, AppState>, name: String) -> CmdResult<McpHealth> {
    mcp_health::check_mcp_health(&state.ctx, &name).await
}

#[tauri::command]
pub async fn check_all_mcp_health(state: State<'_, AppState>) -> CmdResult<Vec<McpHealth>> {
    mcp_health::check_all_mcp_health(&state.ctx).await
}

// ---------------------------------------------------------------------------
// 导入 / 同步 / 备份
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn scan_import(state: State<'_, AppState>) -> CmdResult<ImportScan> {
    import::scan_import(&state.ctx)
}

#[tauri::command]
pub async fn apply_import(state: State<'_, AppState>, selection: ImportSelection) -> CmdResult<ImportReport> {
    let _g = state.write()?;
    import::apply_import(&state.ctx, &selection)
}

#[tauri::command]
pub async fn plan_sync(state: State<'_, AppState>, overwrite_skill_conflicts: Option<bool>) -> CmdResult<SyncPlan> {
    sync::plan_sync(&state.ctx, overwrite_skill_conflicts.unwrap_or_default())
}

#[tauri::command]
pub async fn apply_sync(
    state: State<'_, AppState>,
    fingerprint: String,
    overwrite_skill_conflicts: Option<bool>,
) -> CmdResult<SyncReport> {
    let _g = state.write()?;
    sync::apply_sync(&state.ctx, Some(&fingerprint), overwrite_skill_conflicts.unwrap_or_default())
}

#[tauri::command]
pub async fn list_backups(state: State<'_, AppState>) -> CmdResult<Vec<BackupManifest>> {
    backup::list_backups(&state.ctx)
}

#[tauri::command]
pub async fn restore_backup(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<RestoreReport> {
    let result = {
        let _g = state.write()?;
        backup::restore_backup(&state.ctx, &id)?
    };
    // 回滚场景或 WebDAV 快照时，托盘也需要反映恢复后的列表。
    tray::refresh(&app);
    Ok(result)
}

#[tauri::command]
pub async fn delete_backup(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    let _g = state.write()?;
    backup::delete_backup(&state.ctx, &id)
}
