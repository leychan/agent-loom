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
pub mod cli;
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

/// 异步工作线程数。
///
/// Agent Loom 主要是本地配置文件同步工具，无需按宿主机逻辑核心数创建大量常驻
/// `tokio-runtime-worker` 线程；2 个工作线程足以处理前端 IPC 与并发 MCP 体检的异步 I/O。
const ASYNC_WORKER_THREADS: usize = 2;

/// 阻塞线程池上限（按需创建、空闲后自动回收）。
///
/// 兼顾 `run_background`、WebDAV/远程技能 `reqwest::blocking`、DNS 解析与文件同步，
/// 在控制后台常驻资源的同时避免阻塞任务排队卡死。
const MAX_BLOCKING_THREADS: usize = 8;

/// 构建轻量 Tokio 多线程运行时，用于替代 Tauri 默认按 CPU 核心数创建的线程池。
fn build_async_runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(ASYNC_WORKER_THREADS)
        .max_blocking_threads(MAX_BLOCKING_THREADS)
        .enable_all()
        .build()
}

/// 桌面应用入口（main.rs 调用）。
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // 必须在 tauri::Builder 初始化前注入自定义运行时，避免 Tauri 先懒初始化默认线程池。
    // `tauri::async_runtime::set` 仅持有 Handle，必须让 `_async_runtime` 存活至应用退出。
    let _async_runtime = build_async_runtime().expect("无法初始化异步运行时");
    tauri::async_runtime::set(_async_runtime.handle().clone());

    let ctx = LoomContext::from_env().expect("无法初始化 Agent Loom 运行环境");
    let builder = tauri::Builder::default()
        .manage(AppState::new(ctx))
        .manage(tray::TrayState::default());
    #[cfg(desktop)]
    let builder = builder
        // 单实例插件先于其他插件注册。重新启动时唤起（或在窗口已销毁时重建）主窗口。
        .plugin(tauri_plugin_single_instance::init(|app, _, _| tray::show_main_window(app)))
        .setup(|app| {
            if let Err(error) = tray::setup(app.handle()) {
                eprintln!("初始化系统托盘失败：{error}");
            }
            Ok(())
        })
        .on_window_event(tray::on_window_event);
    let app = builder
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
        .build(tauri::generate_context!())
        .expect("Agent Loom 启动失败");
    app.run(|app, event| {
        #[cfg(desktop)]
        tray::on_run_event(app, &event);
        #[cfg(not(desktop))]
        let _ = (app, event);
    });
}

#[cfg(test)]
mod tests {
    use super::{build_async_runtime, ASYNC_WORKER_THREADS};

    #[test]
    fn custom_async_runtime_limits_worker_threads_and_supports_blocking_tasks() {
        let runtime = build_async_runtime().expect("构建自定义 Tokio 运行时失败");
        assert_eq!(runtime.metrics().num_workers(), ASYNC_WORKER_THREADS);

        let value = runtime.block_on(async {
            let async_part = tokio::spawn(async { 20usize }).await.expect("异步任务失败");
            let blocking_part = tokio::task::spawn_blocking(|| 22usize)
                .await
                .expect("阻塞任务失败");
            async_part + blocking_part
        });
        assert_eq!(value, 42);
    }
}
