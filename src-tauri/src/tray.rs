//! 原生系统托盘与前端同步预览之间的桥接。

use std::sync::Mutex;

use serde::Serialize;
use crate::model::AppLocale;

#[cfg(desktop)]
use std::sync::atomic::AtomicBool;

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum TrayAction {
    OpenSync,
    SwitchProfile { id: String },
}

#[derive(Default)]
pub(crate) struct TrayState {
    #[cfg(desktop)]
    exiting: AtomicBool,
    // 主窗口的 JS 监听建立前也可能点击托盘，先排队，监听注册后再读取。
    pending: Mutex<Vec<TrayAction>>,
    browser_locale: Mutex<Option<AppLocale>>,
}

impl TrayState {
    pub(crate) fn take_actions(&self) -> Vec<TrayAction> {
        std::mem::take(&mut *self.pending.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub(crate) fn set_browser_locale(&self, locale: AppLocale) -> bool {
        let mut browser = self.browser_locale.lock().unwrap_or_else(|e| e.into_inner());
        browser.replace(locale) != Some(locale)
    }
}

#[cfg(desktop)]
mod native {
    use std::sync::atomic::Ordering;

    use tauri::{
        image::Image,
        menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu},
        tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
        utils::config::WindowConfig,
        AppHandle, Emitter, Manager, RunEvent, WebviewWindowBuilder, Window, WindowEvent,
    };

    use crate::{commands::AppState, model::{AppLocale, HubConfig}, store};

    use super::{TrayAction, TrayState};

    const TRAY_ID: &str = "agent-loom";
    const MAIN_WINDOW: &str = "main";
    const SHOW: &str = "agent-loom:show";
    const HIDE: &str = "agent-loom:hide";
    const SYNC: &str = "agent-loom:sync";
    const EXIT: &str = "agent-loom:exit";
    const PROFILE: &str = "agent-loom:profile:";
    const ACTION_EVENT: &str = "agent-loom-tray-action";

    #[derive(Debug, PartialEq, Eq)]
    enum SceneItem<'a> {
        Empty,
        Profile { id: &'a str, title: String },
    }

    fn scene_items(hub: &HubConfig) -> Vec<SceneItem<'_>> {
        if hub.profiles.is_empty() {
            return vec![SceneItem::Empty];
        }
        let mut profiles: Vec<_> = hub.profiles.iter().collect();
        // 按显示名称排序，同名场景以 ID 保证刷新前后的顺序一致。
        profiles.sort_by_cached_key(|(id, profile)| (profile.name.to_lowercase(), *id));
        profiles
            .into_iter()
            .map(|(id, profile)| {
                // 原生菜单将 & 作为快捷键标记，转义后保留场景名称原文。
                let name = profile.name.replace('&', "&&");
                let title = if hub.active_profile.as_ref() == Some(id) {
                    format!("✓ {name}")
                } else {
                    name
                };
                SceneItem::Profile { id, title }
            })
            .collect()
    }

    /// 菜单标签独立于原生事件 ID，便于随语言刷新并离线测试。
    fn menu_labels(locale: AppLocale) -> [&'static str; 6] {
        match locale {
            AppLocale::ZhCn => ["显示主窗口", "隐藏主窗口", "切换场景", "暂无保存的场景", "打开同步预览", "退出 Agent Loom"],
            AppLocale::En => ["Show Main Window", "Hide Main Window", "Switch Profile", "No Saved Profiles", "Open Sync Preview", "Quit Agent Loom"],
        }
    }

    fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
        let hub = store::load_hub(&app.state::<AppState>().ctx).unwrap_or_default();
        let tray_state = app.state::<TrayState>();
        let browser_locale = *tray_state.browser_locale.lock().unwrap_or_else(|e| e.into_inner());
        let [show_label, hide_label, scenes_label, empty_label, preview_label, exit_label] =
            menu_labels(hub.language.resolve(browser_locale));
        let scenes = Submenu::new(app, scenes_label, true)?;
        for item in scene_items(&hub) {
            let item = match item {
                SceneItem::Empty => MenuItem::new(app, empty_label, false, None::<&str>)?,
                SceneItem::Profile { id, title } => {
                    MenuItem::with_id(app, format!("{PROFILE}{id}"), title, true, None::<&str>)?
                }
            };
            scenes.append(&item)?;
        }
        let show = MenuItem::with_id(app, SHOW, show_label, true, None::<&str>)?;
        let hide = MenuItem::with_id(app, HIDE, hide_label, true, None::<&str>)?;
        let preview = MenuItem::with_id(app, SYNC, preview_label, true, None::<&str>)?;
        let exit = MenuItem::with_id(app, EXIT, exit_label, true, None::<&str>)?;
        Menu::with_items(
            app,
            &[
                &show,
                &hide,
                &PredefinedMenuItem::separator(app)?,
                &scenes,
                &preview,
                &PredefinedMenuItem::separator(app)?,
                &exit,
            ],
        )
    }

    pub(crate) fn setup(app: &AppHandle) -> tauri::Result<()> {
        let icon = Image::from_bytes(include_bytes!("../icons/32x32.png"))?;
        TrayIconBuilder::with_id(TRAY_ID)
            .icon(icon)
            .tooltip("Agent Loom")
            .menu(&build_menu(app)?)
            .show_menu_on_left_click(false)
            .on_menu_event(handle_menu_event)
            .on_tray_icon_event(|tray, event| {
                if matches!(
                    event,
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    }
                ) {
                    show_main_window(tray.app_handle());
                }
            })
            .build(app)?;
        Ok(())
    }

    pub(crate) fn refresh(app: &AppHandle) {
        let handle = app.clone();
        // 菜单在主线程重建，并读取最新 hub，避免快速连续保存时较早的菜单覆盖新状态。
        let _ = app.run_on_main_thread(move || {
            if let Some(tray) = handle.tray_by_id(TRAY_ID) {
                if let Err(error) = build_menu(&handle).and_then(|menu| tray.set_menu(Some(menu))) {
                    eprintln!("刷新系统托盘菜单失败：{error}");
                }
            }
        });
    }

    /// 按标签查找主窗口配置；未显式匹配时回退到首个窗口配置。
    fn main_window_config(windows: &[WindowConfig]) -> Option<&WindowConfig> {
        windows
            .iter()
            .find(|window| window.label == MAIN_WINDOW)
            .or_else(|| windows.first())
    }

    /// 判定关闭主窗口时是否应驻留托盘（不退出进程）。
    fn should_keep_alive_on_close(exiting: bool, minimize_to_tray: bool, tray_available: bool) -> bool {
        !exiting && minimize_to_tray && tray_available
    }

    /// 判定 `RunEvent::ExitRequested` 是否应阻止进程退出。
    ///
    /// 仅在“最后窗口被销毁引发的隐式退出（`code == None`）”且满足驻留托盘条件时阻止退出；
    /// 显式退出（托盘退出菜单、`app.exit(code)`、`app.restart()` 或关闭了最小化到托盘）均放行。
    fn should_prevent_exit(
        code: Option<i32>,
        exiting: bool,
        minimize_to_tray: bool,
        tray_available: bool,
    ) -> bool {
        code.is_none() && should_keep_alive_on_close(exiting, minimize_to_tray, tray_available)
    }

    /// 即时读盘检查“最小化到托盘”设置，同时确认托盘图标已成功初始化。
    fn can_minimize_to_tray(app: &AppHandle) -> bool {
        let minimize =
            store::load_hub(&app.state::<AppState>().ctx).is_ok_and(|hub| hub.minimize_to_tray);
        minimize && app.tray_by_id(TRAY_ID).is_some()
    }

    /// 聚焦已有主窗口；若主窗口在最小化到托盘时已被销毁，则按 `tauri.conf.json` 按需重建。
    pub(crate) fn show_main_window(app: &AppHandle) {
        let handle = app.clone();
        // 统一在主线程串行执行检查与重建，避免单实例回调等后台线程并发触发重复创建。
        let _ = app.run_on_main_thread(move || {
            if handle.state::<TrayState>().exiting.load(Ordering::Relaxed) {
                return;
            }
            if let Some(window) = handle.get_webview_window(MAIN_WINDOW) {
                let _ = window.show();
                let _ = window.unminimize();
                let _ = window.set_focus();
                return;
            }
            let Some(config) = main_window_config(&handle.config().app.windows) else {
                eprintln!("重建主窗口失败：未找到主窗口配置");
                return;
            };
            match WebviewWindowBuilder::from_config(&handle, config).and_then(|builder| builder.build()) {
                Ok(window) => {
                    let _ = window.show();
                    let _ = window.unminimize();
                    let _ = window.set_focus();
                }
                Err(error) => {
                    eprintln!("重建主窗口失败：{error}");
                }
            }
        });
    }

    fn dispatch(app: &AppHandle, action: TrayAction) {
        // 先入队再唤起/重建窗口；若窗口是刚重建的，前端挂载后会通过 `take_tray_actions` 消费，
        // 若窗口已存在则由下方事件唤醒消费，且 `take_actions` 原子清空队列避免重复执行。
        app.state::<TrayState>()
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(action);
        show_main_window(app);
        let _ = app.emit(ACTION_EVENT, ());
    }

    fn handle_menu_event(app: &AppHandle, event: MenuEvent) {
        match event.id().as_ref() {
            SHOW => show_main_window(app),
            HIDE => {
                if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
                    let exiting = app.state::<TrayState>().exiting.load(Ordering::Relaxed);
                    // 开启“最小化到托盘”时直接销毁主窗口以释放 WebKitWebProcess，
                    // 进程由 `on_run_event` 拦截 `ExitRequested` 保持托盘驻留；
                    // 关闭该开关时仅隐藏窗口，避免点“隐藏主窗口”误退出进程。
                    if !exiting && can_minimize_to_tray(app) {
                        if window.destroy().is_err() {
                            let _ = window.hide();
                        }
                    } else {
                        let _ = window.hide();
                    }
                }
            }
            SYNC => dispatch(app, TrayAction::OpenSync),
            EXIT => {
                app.state::<TrayState>()
                    .exiting
                    .store(true, Ordering::Relaxed);
                app.exit(0);
            }
            id => {
                if let Some(id) = id.strip_prefix(PROFILE) {
                    dispatch(app, TrayAction::SwitchProfile { id: id.to_owned() });
                }
            }
        }
    }

    pub(crate) fn on_window_event(window: &Window, event: &WindowEvent) {
        let WindowEvent::CloseRequested { .. } = event else {
            return;
        };
        let app = window.app_handle();
        let tray = app.state::<TrayState>();
        if window.label() != MAIN_WINDOW || tray.exiting.load(Ordering::Relaxed) {
            return;
        }
        // 开启最小化到托盘且托盘可用时，不拦截关闭请求，允许销毁主窗口以彻底释放 WebView 内存；
        // 随后的 `RunEvent::ExitRequested` 会阻止进程退出，仅保留轻量托盘驻留。
        // 托盘初始化失败或未开启该开关时，直接标记退出并干净结束进程。
        let minimize =
            store::load_hub(&app.state::<AppState>().ctx).is_ok_and(|hub| hub.minimize_to_tray);
        let tray_available = app.tray_by_id(TRAY_ID).is_some();
        if !should_keep_alive_on_close(false, minimize, tray_available) {
            tray.exiting.store(true, Ordering::Relaxed);
            app.exit(0);
        }
    }

    /// 应用运行事件钩子：主窗口销毁进入托盘驻留时阻止进程退出。
    pub(crate) fn on_run_event(app: &AppHandle, event: &RunEvent) {
        let RunEvent::ExitRequested { code, api, .. } = event else {
            return;
        };
        let exiting = app.state::<TrayState>().exiting.load(Ordering::Relaxed);
        let minimize =
            store::load_hub(&app.state::<AppState>().ctx).is_ok_and(|hub| hub.minimize_to_tray);
        let tray_available = app.tray_by_id(TRAY_ID).is_some();
        if should_prevent_exit(*code, exiting, minimize, tray_available) {
            api.prevent_exit();
        }
    }

    #[cfg(test)]
    mod tests {
        use tauri::utils::config::WindowConfig;

        use crate::model::{HubConfig, ProfilePreset};

        use super::{
            main_window_config, menu_labels, scene_items, should_keep_alive_on_close,
            should_prevent_exit, AppLocale, SceneItem, TrayAction, TrayState,
        };

        #[test]
        fn close_and_exit_policy_matrix() {
            // 仅在未退出、开启最小化到托盘且托盘可用时，关闭窗口保持托盘驻留。
            assert!(should_keep_alive_on_close(false, true, true));
            assert!(!should_keep_alive_on_close(true, true, true));
            assert!(!should_keep_alive_on_close(false, false, true));
            assert!(!should_keep_alive_on_close(false, true, false));

            // 仅在窗口全部销毁引发的隐式退出（code == None）且满足驻留条件时阻止退出。
            assert!(should_prevent_exit(None, false, true, true));
            // 托盘“退出”菜单或显式 app.exit(0) 绝不能被拦截。
            assert!(!should_prevent_exit(Some(0), false, true, true));
            assert!(!should_prevent_exit(Some(0), true, true, true));
            assert!(!should_prevent_exit(None, true, true, true));
            // 未开启最小化到托盘或托盘初始化失败时放行退出。
            assert!(!should_prevent_exit(None, false, false, true));
            assert!(!should_prevent_exit(None, false, true, false));
        }

        #[test]
        fn main_window_config_prefers_main_label_and_falls_back_to_first() {
            assert!(main_window_config(&[]).is_none());

            let first = WindowConfig {
                label: "secondary".into(),
                title: "Secondary".into(),
                ..Default::default()
            };
            let main = WindowConfig {
                label: "main".into(),
                title: "Agent Loom".into(),
                ..Default::default()
            };
            let both = [first.clone(), main.clone()];
            assert_eq!(main_window_config(&both).map(|c| c.label.as_str()), Some("main"));

            let only_secondary = [first];
            assert_eq!(
                main_window_config(&only_secondary).map(|c| c.label.as_str()),
                Some("secondary")
            );
        }

        #[test]
        fn tray_state_take_actions_drains_once_without_duplicates() {
            let state = TrayState::default();
            {
                let mut pending = state.pending.lock().unwrap();
                pending.push(TrayAction::SwitchProfile { id: "work".into() });
                pending.push(TrayAction::OpenSync);
            }
            let first = state.take_actions();
            assert_eq!(first.len(), 2);
            assert!(matches!(&first[0], TrayAction::SwitchProfile { id } if id == "work"));
            assert!(matches!(&first[1], TrayAction::OpenSync));
            // 再次读取（例如窗口重建后 emit 与挂载 drain 同时触发）不会重复消费。
            assert!(state.take_actions().is_empty());
        }

        #[test]
        fn empty_profiles_have_a_placeholder() {
            assert_eq!(scene_items(&HubConfig::default()), [SceneItem::Empty]);
        }

        #[test]
        fn tray_menu_labels_are_complete_in_both_languages() {
            let [show, hide, scenes, empty, preview, exit] = menu_labels(AppLocale::ZhCn);
            assert_eq!([show, hide, scenes, empty, preview, exit], [
                "显示主窗口", "隐藏主窗口", "切换场景", "暂无保存的场景", "打开同步预览", "退出 Agent Loom"
            ]);
            assert_eq!(menu_labels(AppLocale::En), [
                "Show Main Window", "Hide Main Window", "Switch Profile", "No Saved Profiles", "Open Sync Preview", "Quit Agent Loom"
            ]);
        }

        #[test]
        fn profiles_sort_by_name_and_id_and_only_active_is_marked() {
            let mut hub = HubConfig::default();
            for (id, name) in [
                ("a-z", "Zulu"),
                ("b-b", "Beta"),
                ("c-a", "Alpha & Work"),
                ("d-a", "alpha & work"),
            ] {
                hub.profiles.insert(
                    id.into(),
                    ProfilePreset {
                        name: name.into(),
                        ..Default::default()
                    },
                );
            }
            hub.active_profile = Some("d-a".into());
            assert_eq!(
                scene_items(&hub),
                [
                    SceneItem::Profile {
                        id: "c-a",
                        title: "Alpha && Work".into()
                    },
                    SceneItem::Profile {
                        id: "d-a",
                        title: "✓ alpha && work".into()
                    },
                    SceneItem::Profile {
                        id: "b-b",
                        title: "Beta".into()
                    },
                    SceneItem::Profile {
                        id: "a-z",
                        title: "Zulu".into()
                    },
                ]
            );
        }
    }
}

#[cfg(desktop)]
pub(crate) use native::{on_run_event, on_window_event, refresh, setup, show_main_window};

#[cfg(not(desktop))]
pub(crate) fn refresh(_app: &tauri::AppHandle) {}
