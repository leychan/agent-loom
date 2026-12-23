//! 验证 Linux 应用菜单启动项，使用隔离 XDG 目录和无副作用的测试程序。

#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use agent_loom_lib::desktop_entry::{DesktopEntry, Installation};

#[test]
fn in_app_desktop_entry_installs_refreshes_outdated_path_and_uninstalls() {
    let temp = tempfile::TempDir::new().unwrap();
    let data = temp.path().join("xdg");
    let old = temp.path().join("old agent loom");
    let new = temp.path().join("new agent loom");
    fs::write(&old, "old").unwrap();
    fs::write(&new, "new").unwrap();
    let entry = DesktopEntry::new(data.clone(), old.clone());
    assert_eq!(entry.status().unwrap().status, Installation::NotInstalled);
    assert_eq!(entry.install().unwrap().status, Installation::Installed);
    let launcher = data.join("applications/agent-loom.desktop");
    let icon = data.join("icons/hicolor/128x128/apps/dev.leychan.agentloom.png");
    let initial = fs::read_to_string(&launcher).unwrap();
    assert!(initial.contains(&format!("Exec=\"{}\"", old.display())));
    assert!(
        initial.contains("Name=Agent Loom")
            && initial.contains("Icon=dev.leychan.agentloom")
            && initial.contains("StartupWMClass=agent-loom")
    );
    assert_eq!(
        fs::read(&icon).unwrap(),
        include_bytes!("../icons/128x128.png")
    );
    // 旧版启动项若仍写着 `Icon=agent-loom`，应视为未完成安装以便用户重新写入新图标名。
    let legacy = initial.replace("Icon=dev.leychan.agentloom", "Icon=agent-loom");
    fs::write(&launcher, legacy).unwrap();
    assert_eq!(entry.status().unwrap().status, Installation::NotInstalled);
    assert_eq!(entry.install().unwrap().status, Installation::Installed);
    let updated = DesktopEntry::new(data, new.clone());
    assert_eq!(updated.status().unwrap().status, Installation::OutdatedPath);
    assert_eq!(updated.install().unwrap().status, Installation::Installed);
    assert!(fs::read_to_string(&launcher)
        .unwrap()
        .contains(&format!("Exec=\"{}\"", new.display())));
    assert_eq!(
        updated.uninstall().unwrap().status,
        Installation::NotInstalled
    );
    assert!(!launcher.exists() && !icon.exists());
    assert!(old.is_file() && new.is_file());
}

#[test]
fn desktop_installer_can_update_and_launch_from_an_xdg_path_with_special_characters() {
    let temp = tempfile::TempDir::new().unwrap();
    let launcher_root = temp.path().join("XDG with $ and % and ' chars");
    let binary_source = temp.path().join("fake-agent-loom");
    let marker = temp.path().join("launched");
    let desktop_script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/install-linux-desktop.sh");
    let run_install = || {
        Command::new("bash")
            .arg(&desktop_script)
            .arg(&binary_source)
            .env("XDG_DATA_HOME", &launcher_root)
            .env("HOME", temp.path())
            .output()
            .unwrap()
    };
    fs::write(&binary_source, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&binary_source, fs::Permissions::from_mode(0o755)).unwrap();
    let result = run_install();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    fs::write(
        &binary_source,
        "#!/bin/sh\nprintf 'new version' > \"$LOOM_MARKER\"\n",
    )
    .unwrap();
    let result = run_install();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let installed = launcher_root.join("agent-loom/agent-loom");
    assert_eq!(
        fs::read(&installed).unwrap(),
        fs::read(&binary_source).unwrap()
    );
    assert!(fs::metadata(installed).unwrap().permissions().mode() & 0o111 != 0);
    assert!(launcher_root
        .join("icons/hicolor/128x128/apps/dev.leychan.agentloom.png")
        .is_file());
    let launcher = launcher_root.join("applications/dev.leychan.agentloom.desktop");
    assert!(fs::read_to_string(&launcher)
        .unwrap()
        .contains("Terminal=false"));
    if Command::new("gio").arg("version").output().is_ok() {
        let running = Command::new("gio")
            .arg("launch")
            .arg(&launcher)
            .env("XDG_DATA_HOME", &launcher_root)
            .env("HOME", temp.path())
            .env("LOOM_MARKER", &marker)
            .output()
            .unwrap();
        assert!(
            running.status.success(),
            "{}",
            String::from_utf8_lossy(&running.stderr)
        );
        let started = Instant::now();
        while !marker.exists() && started.elapsed() < Duration::from_secs(2) {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(fs::read_to_string(marker).unwrap(), "new version");
    }
}
