//! Agent Loom 核心库。
//!
//! 模块划分（从底层到上层）：
//! - [`error`]：统一中文错误类型
//! - [`fsutil`]：原子写入、软链接、目录哈希等文件系统工具
//! - [`paths`]：路径适配层（`AGENT_LOOM_HOME` / 平台默认路径）
//! - [`model`]：hub.json、MCP 服务等数据模型
//! - [`store`]：真源目录 `~/.agent-loom/` 读写
//! - [`jsonc`]：JSON / JSONC 无损局部编辑器
//! - [`mcp_formats`]：各 Agent MCP 格式映射（含 Codex TOML 无损编辑）
//! - [`adapters`]：内置 Agent 适配器（`AgentAdapter` trait）
//! - [`rules`]：规则合并
//! - [`skills`]：Skills 扫描 / 导入 / 软链与受管复制
//! - [`skill_updates`]：远程、Git 与本机 Skill 更新
//! - [`backup`]：备份快照与一键回滚
//! - [`sync`]：Dry-run 计划与执行
//! - [`import`]：扫描导入向导
//! - [`local_rules`]：本机规则文件直编（保存前自动备份、可断开软链）
//! - [`commands`]：Tauri 命令层

pub mod adapters;
pub mod backup;
pub mod commands;
pub mod desktop_entry;
pub mod error;
pub mod fsutil;
pub mod import;
pub mod jsonc;
pub mod local_rules;
pub mod mcp_formats;
mod cordis;
pub mod mcp_health;
pub mod mcp_snippet;
pub mod model;
pub mod paths;
pub mod profiles;
pub mod rules;
pub mod skill_library;
pub mod skill_updates;
pub mod skills;
pub mod store;
pub mod sync;
mod tray;
pub mod webdav;

use commands::AppState;
use paths::LoomContext;

/// 桌面应用入口（main.rs 调用）。
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let ctx = LoomContext::from_env().expect("无法初始化 Agent Loom 运行环境");
    let builder = tauri::Builder::default()
        .manage(AppState::new(ctx))
        .manage(tray::TrayState::default());
    #[cfg(desktop)]
    let builder = builder
        // 单实例插件先于其他插件注册。重新启动时只唤起已有窗口。
        .plugin(tauri_plugin_single_instance::init(|app, _, _| tray::show_main_window(app)))
        .setup(|app| {
            if let Err(error) = tray::setup(app.handle()) {
                eprintln!("初始化系统托盘失败：{error}");
            }
            Ok(())
        })
        .on_window_event(tray::on_window_event);
    builder
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            commands::get_overview,
            commands::get_hub,
            commands::save_hub,
            commands::set_minimize_to_tray,
            commands::set_theme_mode,
            commands::set_language_mode,
            commands::set_browser_locale,
            commands::take_tray_actions,
            commands::save_profile,
            commands::delete_profile,
            commands::apply_profile,
            commands::get_agent_paths,
            commands::read_agent_local_rule,
            commands::save_agent_local_rule,
            commands::get_rules,
            commands::save_rule,
            commands::preview_rule,
            commands::list_skills,
            commands::save_skill_matrix,
            commands::import_skill,
            commands::delete_skill,
            commands::read_skill_detail,
            commands::read_skill_file,
            commands::install_skill_from_url,
            commands::check_skill_updates,
            commands::update_skills,
            commands::get_mcp,
            commands::save_mcp,
            commands::parse_mcp_snippet,
            commands::import_mcp_servers,
            commands::check_mcp_health,
            commands::check_all_mcp_health,
            commands::scan_import,
            commands::apply_import,
            commands::plan_sync,
            commands::apply_sync,
            commands::list_backups,
            commands::restore_backup,
            commands::delete_backup,
            commands::get_webdav_config,
            commands::save_webdav_config,
            commands::test_webdav_connection,
            commands::webdav_push,
            commands::webdav_pull_preview,
            commands::webdav_pull_apply,
            commands::get_desktop_entry_status,
            commands::install_desktop_entry,
            commands::uninstall_desktop_entry,
        ])
        .run(tauri::generate_context!())
        .expect("Agent Loom 启动失败");
}
