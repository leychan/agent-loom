//! 从真实二进制入口验证无显示器运行，两个配置根目录都隔离。
use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn run(root: &Path, args: &[&str], code: i32) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_agent-loom"))
        .current_dir(root)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env("AGENT_LOOM_HOME", root.join("hub"))
        .env("AGENT_LOOM_AGENT_HOME", root.join("home"))
        .args(args)
        .arg("--json")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(code), "{args:?} {out:?}");
    for bytes in [&out.stdout, &out.stderr] {
        assert!(!String::from_utf8_lossy(bytes).contains("private-value"));
    }
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["code"], code);
    assert_eq!(v["ok"], code == 0);
    v["data"].clone()
}

#[test]
fn rules_preview_sync_and_restore() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let codex = root.join("home/.codex/AGENTS.md");
    fs::create_dir_all(codex.parent().unwrap()).unwrap();
    fs::create_dir_all(root.join("home/.claude")).unwrap();
    fs::write(&codex, "before").unwrap();
    fs::write(root.join("rules.md"), "after\nAPI_KEY=private-value\n").unwrap();
    run(root, &["rules", "set", "--file", "rules.md"], 2);
    run(
        root,
        &["rules", "set", "--file", "rules.md", "--dry-run"],
        0,
    );
    run(root, &["status", "--agent", "unknown"], 2);
    assert!(!root.join("hub").exists());
    let edit = run(root, &["rules", "set", "--file", "rules.md", "--yes"], 0);
    assert!(run(root, &["rules", "get"], 0)
        .as_str()
        .unwrap()
        .contains("after"));
    run(root, &["rules", "diff", "--agent", "codex"], 0);
    run(root, &["sync", "--agent", "codex", "--dry-run"], 0);
    assert_eq!(fs::read_to_string(&codex).unwrap(), "before");
    let sync = run(root, &["sync", "--agent", "codex", "--yes"], 0);
    assert!(fs::read_to_string(&codex).unwrap().contains("after"));
    assert!(!root.join("home/.claude/CLAUDE.md").exists());
    for result in [sync, edit] {
        let id = result["backup_id"].as_str().unwrap();
        run(root, &["rollback", id, "--dry-run"], 0);
        run(root, &["rollback", id, "--yes"], 0);
    }
    assert_eq!(fs::read_to_string(codex).unwrap(), "before");
    assert_eq!(run(root, &["rules", "get"], 0), "");
}

#[test]
fn mcp_health_redaction_and_lock() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("m.json"),r#"{"mcpServers":{"demo":{"command":"nonexistent-private-value","env":{"SECRET":"private-value"}}}}"#).unwrap();
    run(root, &["mcp", "add", "--file", "m.json", "--dry-run"], 0);
    run(root, &["mcp", "add", "--file", "m.json", "--yes"], 0);
    run(root, &["mcp", "add", "--file", "m.json", "--yes"], 3);
    run(
        root,
        &["mcp", "enable", "demo", "--agent", "codex", "--yes"],
        0,
    );
    assert_eq!(run(root, &["mcp", "list"], 0)[0]["agents"][0], "codex");
    run(root, &["mcp", "check", "demo", "--yes"], 1);
    run(
        root,
        &["mcp", "disable", "demo", "--agent", "codex", "--yes"],
        0,
    );
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(root.join("hub/.write.lock"))
        .unwrap();
    fs2::FileExt::try_lock_exclusive(&file).unwrap();
    run(root, &["mcp", "remove", "demo", "--yes"], 3);
    drop(file);
    run(root, &["mcp", "remove", "demo", "--yes"], 0);
    run(root, &["mcp", "remove", "demo", "--yes"], 4);
}

#[test]
fn official_skill_install_enable_and_remove() {
    use std::io::{Read, Write};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://{}/agent-loom/SKILL.md",
        server.local_addr().unwrap()
    );
    let serve = std::thread::spawn(move || {
        let content = include_str!("../../agent-loom/SKILL.md");
        for _ in 0..2 {
            let (mut client, _) = server.accept().unwrap();
            let mut buf = [0; 4096];
            let _ = client.read(&mut buf).unwrap();
            write!(
                client,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                content.len(),
                content
            )
            .unwrap();
        }
    });
    run(root, &["skill", "install", &url, "--dry-run"], 0);
    assert!(!root.join("hub").exists());
    run(root, &["skill", "install", &url, "--yes"], 0);
    serve.join().unwrap();
    run(
        root,
        &["skill", "enable", "agent-loom", "--agent", "codex", "--yes"],
        0,
    );
    assert_eq!(
        run(root, &["skill", "list", "--agent", "codex"], 0)[0]["name"],
        "agent-loom"
    );
    run(
        root,
        &[
            "skill",
            "disable",
            "agent-loom",
            "--agent",
            "codex",
            "--yes",
        ],
        0,
    );
    let removal = run(root, &["skill", "remove", "agent-loom", "--yes"], 0);
    run(root, &["skill", "update", "--all", "--dry-run"], 0);
    run(
        root,
        &["rollback", removal["backup_id"].as_str().unwrap(), "--yes"],
        0,
    );
    assert!(root.join("hub/skills/agent-loom/SKILL.md").is_file());
}

#[test]
fn update_newer_local_skill_and_undo() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let library = root.join("hub/skills/demo/SKILL.md");
    let local = root.join("home/.codex/skills/demo/SKILL.md");
    for file in [&library, &local] {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
    }
    fs::write(&library, "old").unwrap();
    fs::write(&local, "new").unwrap();
    fs::File::options()
        .write(true)
        .open(&local)
        .unwrap()
        .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60))
        .unwrap();
    let preview = run(root, &["skill", "update", "--all", "--dry-run"], 0);
    assert_eq!(preview["available"][0], "demo");
    assert_eq!(fs::read_to_string(&library).unwrap(), "old");
    let apply = run(root, &["skill", "update", "--all", "--yes"], 0);
    assert_eq!(fs::read_to_string(&library).unwrap(), "new");
    run(
        root,
        &["rollback", apply["backup_id"].as_str().unwrap(), "--yes"],
        0,
    );
    assert_eq!(fs::read_to_string(&library).unwrap(), "old");
}
