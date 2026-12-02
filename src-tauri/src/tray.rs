//! 原生系统托盘与前端同步预览之间的桥接。

use std::sync::Mutex;

use serde::Serialize;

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
}

impl TrayState {
    pub(crate) fn take_actions(&self) -> Vec<TrayAction> {
        std::mem::take(&mut *self.pending.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

#[cfg(desktop)]
mod native {
    use std::sync::atomic::Ordering;

    use tauri::{
        image::Image,
        menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu},
        tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
        AppHandle, Emitter, Manager, Window, WindowEvent,
    };

    use crate::{commands::AppState, model::HubConfig, store};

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

    fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
        let hub = store::load_hub(&app.state::<AppState>().ctx).unwrap_or_default();
        let scenes = Submenu::new(app, "切换场景", true)?;
        for item in scene_items(&hub) {
            let item = match item {
                SceneItem::Empty => MenuItem::new(app, "暂无保存的场景", false, None::<&str>)?,
                SceneItem::Profile { id, title } => {
                    MenuItem::with_id(app, format!("{PROFILE}{id}"), title, true, None::<&str>)?
                }
            };
            scenes.append(&item)?;
        }
        let show = MenuItem::with_id(app, SHOW, "显示主窗口", true, None::<&str>)?;
        let hide = MenuItem::with_id(app, HIDE, "隐藏主窗口", true, None::<&str>)?;
        let preview = MenuItem::with_id(app, SYNC, "打开同步预览", true, None::<&str>)?;
        let exit = MenuItem::with_id(app, EXIT, "退出 Agent Loom", true, None::<&str>)?;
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

    pub(crate) fn show_main_window(app: &AppHandle) {
        if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
            let _ = window.show();
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
    }

    fn dispatch(app: &AppHandle, action: TrayAction) {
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
                    let _ = window.hide();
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
        let WindowEvent::CloseRequested { api, .. } = event else {
            return;
        };
        let app = window.app_handle();
        let tray = app.state::<TrayState>();
        if window.label() != MAIN_WINDOW || tray.exiting.load(Ordering::Relaxed) {
            return;
        }
        // 设置即时读盘。托盘初始化失败时保留正常退出路径，避免窗口无法找回。
        let minimize =
            store::load_hub(&app.state::<AppState>().ctx).is_ok_and(|hub| hub.minimize_to_tray);
        if minimize && app.tray_by_id(TRAY_ID).is_some() && window.hide().is_ok() {
            api.prevent_close();
        } else {
            tray.exiting.store(true, Ordering::Relaxed);
            app.exit(0);
        }
    }

    #[cfg(test)]
    mod tests {
        use crate::model::{HubConfig, ProfilePreset};

        use super::{scene_items, SceneItem};

        #[test]
        fn empty_profiles_have_a_placeholder() {
            assert_eq!(scene_items(&HubConfig::default()), [SceneItem::Empty]);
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
pub(crate) use native::{on_window_event, refresh, setup, show_main_window};

#[cfg(not(desktop))]
pub(crate) fn refresh(_app: &tauri::AppHandle) {}
