//! 使用临时总库与本机 TCP 服务验证白名单协议、加密及补装。

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use agent_loom_lib::backup::{list_backups, restore_backup};
use agent_loom_lib::model::{AgentId, LanguageMode, McpEntry, McpServer, ProfilePreset, ThemeMode};
use agent_loom_lib::store;
use agent_loom_lib::webdav::{
    load_config, pull_apply, pull_preview, push, save_config, test_connection, WebDavConfig,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};

use common::{write, Fixture};

#[derive(Default)]
struct Storage {
    collection: bool,
    options_only: bool,
    bytes: Option<Vec<u8>>,
    requests: Vec<String>,
}

struct Dav {
    address: SocketAddr,
    state: Arc<Mutex<Storage>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Dav {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let state = Arc::new(Mutex::new(Storage::default()));
        let worker_state = state.clone();
        let worker = thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    break;
                };
                if !respond(&mut stream, &mut worker_state.lock().unwrap()) {
                    break;
                }
            }
        });
        Self {
            address,
            state,
            worker: Some(worker),
        }
    }

    fn configure(&self, f: &Fixture, encrypt: bool, strip: bool) {
        let config = save_config(
            &f.ctx,
            WebDavConfig {
                url: format!("http://{}/dav", self.address),
                username: "user".into(),
                password: "server-password".into(),
                encrypt_enabled: encrypt,
                strip_mcp_secrets: strip,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(config.url.ends_with("/dav/"));
        assert_eq!(config.remote_filename, "agent-loom-sync.json");
    }

    fn payload(&self) -> Vec<u8> {
        self.state.lock().unwrap().bytes.clone().unwrap()
    }
}

impl Drop for Dav {
    fn drop(&mut self) {
        drop(TcpStream::connect(self.address));
        self.worker.take().unwrap().join().unwrap();
    }
}

fn respond(stream: &mut TcpStream, storage: &mut Storage) -> bool {
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut reader = BufReader::new(&mut *stream);
    let mut first = String::new();
    if reader.read_line(&mut first).unwrap_or(0) == 0 {
        return false;
    }
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap();
    let path = parts.next().unwrap();
    storage.requests.push(format!("{method} {path}"));
    let mut headers = BTreeMap::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    let length = headers
        .get("content-length")
        .map(|s| s.parse().unwrap())
        .unwrap_or(0);
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).unwrap();
    let correct = format!("Basic {}", STANDARD.encode("user:server-password"));
    if path.starts_with("/dav") && headers.get("authorization") != Some(&correct) {
        send(stream, "401 Unauthorized", "", &[]);
        return true;
    }
    let index = br#"{"skills":[{"name":"remote","files":["SKILL.md","refs/readme.md"]}]}"#;
    match (method, path) {
        ("PROPFIND", "/dav/") => {
            assert_eq!(headers["depth"], "0");
            if storage.options_only {
                send(stream, "405 Method Not Allowed", "", &[]);
            } else if storage.collection {
                send(stream, "207 Multi-Status", "", &[]);
            } else {
                send(stream, "404 Not Found", "", &[]);
            }
        }
        ("OPTIONS", "/dav/") => send(stream, "200 OK", "DAV: 1,2\r\n", &[]),
        ("MKCOL", "/dav/") => {
            storage.collection = true;
            send(stream, "201 Created", "", &[]);
        }
        ("PUT", "/dav/agent-loom-sync.json") if !storage.collection => {
            send(stream, "409 Conflict", "", &[])
        }
        ("PUT", "/dav/agent-loom-sync.json") => {
            storage.bytes = Some(body);
            send(stream, "201 Created", "", &[]);
        }
        ("GET", "/dav/agent-loom-sync.json") => match &storage.bytes {
            Some(bytes) => send(stream, "200 OK", "", bytes),
            None => send(stream, "404 Not Found", "", &[]),
        },
        ("GET", "/.well-known/skills/index.json") => send(stream, "200 OK", "", index),
        ("GET", "/.well-known/skills/remote/SKILL.md") => send(stream, "200 OK", "", b"# remote"),
        ("GET", "/.well-known/skills/remote/refs/readme.md") => {
            send(stream, "200 OK", "", b"remote references")
        }
        _ => send(stream, "404 Not Found", "", &[]),
    }
    true
}

fn send(stream: &mut TcpStream, status: &str, headers: &str, bytes: &[u8]) {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n",
        bytes.len()
    )
    .unwrap();
    stream.write_all(bytes).unwrap();
}

#[test]
fn legacy_bundle_without_preferences_preserves_local_theme_and_language() {
    let fixture = Fixture::new();
    let dav = Dav::new();
    dav.configure(&fixture, false, false);
    let mut hub = store::load_hub(&fixture.ctx).unwrap();
    hub.theme = ThemeMode::Light;
    hub.language = LanguageMode::ZhCn;
    store::save_hub(&fixture.ctx, &hub).unwrap();
    push(&fixture.ctx, None).unwrap();

    // 模拟升级前上传的同步包，旧版本没有外观字段。
    let mut legacy: Value = serde_json::from_slice(&dav.payload()).unwrap();
    let settings = legacy["hub"].as_object_mut().unwrap();
    settings.remove("theme");
    settings.remove("language");
    dav.state.lock().unwrap().bytes = Some(serde_json::to_vec(&legacy).unwrap());

    let preview = pull_preview(&fixture.ctx, None).unwrap();
    assert_eq!(preview.theme_change, None);
    assert_eq!(preview.language_change, None);
    pull_apply(&fixture.ctx, None, false, Some(&preview.fingerprint)).unwrap();
    let restored = store::load_hub(&fixture.ctx).unwrap();
    assert_eq!(restored.theme, ThemeMode::Light);
    assert_eq!(restored.language, LanguageMode::ZhCn);
}

#[test]
fn whitelist_pull_preserves_paths_and_mcp_secrets_and_rehydrates_only_missing_skill() {
    let source = Fixture::new();
    let target = Fixture::new();
    let dav = Dav::new();
    dav.configure(&source, false, true);
    dav.configure(&target, false, false);
    let mut hub = store::load_hub(&source.ctx).unwrap();
    hub.theme = ThemeMode::Dark;
    hub.language = LanguageMode::En;
    hub.agents.get_mut(&AgentId::Claude).unwrap().rules_path =
        Some("/source-only/CLAUDE.md".into());
    hub.agents.get_mut(&AgentId::Codex).unwrap().enabled = false;
    hub.skills.insert("remote".into(), [AgentId::Claude].into());
    hub.profiles.insert(
        "work".into(),
        ProfilePreset {
            name: "工作".into(),
            ..Default::default()
        },
    );
    hub.active_profile = Some("work".into());
    store::save_hub(&source.ctx, &hub).unwrap();
    let mut prior = store::load_hub(&target.ctx).unwrap();
    prior.minimize_to_tray = false;
    prior.agents.get_mut(&AgentId::Claude).unwrap().rules_path = Some("~/device/CLAUDE.md".into());
    store::save_hub(&target.ctx, &prior).unwrap();
    store::save_common_rule(&source.ctx, "共享规则").unwrap();
    store::save_override(&source.ctx, AgentId::Claude, "Claude 补充").unwrap();
    store::save_common_rule(&target.ctx, "本机旧规则").unwrap();
    let agent_file = target.write_home(".claude/CLAUDE.md", "本机 Agent 文件");
    let mut catalog = store::load_catalog(&source.ctx).unwrap();
    catalog.servers.insert(
        "demo".into(),
        McpEntry {
            server: McpServer {
                command: Some("demo".into()),
                env: BTreeMap::from([
                    ("TOKEN".into(), "source-env-secret".into()),
                    ("NEW".into(), "new-secret".into()),
                ]),
                headers: BTreeMap::from([("Authorization".into(), "source-header-secret".into())]),
                ..Default::default()
            },
            agents: [AgentId::Claude].into(),
        },
    );
    store::save_catalog(&source.ctx, &catalog).unwrap();
    let mcp = &mut catalog.servers.get_mut("demo").unwrap().server;
    mcp.env.insert("TOKEN".into(), "local-env-secret".into());
    mcp.env.remove("NEW");
    mcp.headers.clear();
    mcp.headers
        .insert("authorization".into(), "local-header-secret".into());
    store::save_catalog(&target.ctx, &catalog).unwrap();
    let remote = source.add_loom_skill("remote", "发件端实体文件绝不上云");
    write(&remote.join("PRIVATE.bin"), "SENSITIVE_SKILL_BODY");
    source.add_loom_skill("no-source", "本地独有");
    let git = source.add_loom_skill("git-example", "Git 来源");
    write(
        &git.join(".git/config"),
        "[remote \"origin\"]\nurl = https://git.example.invalid/group/example.git\n",
    );
    let existing = target.add_loom_skill("git-example", "本机 Skill 内容保留");
    let base = format!("http://{}", dav.address);
    let lock = json!({"skills":{"remote":{"sourceType":"well-known","sourceBaseUrl":base}}});
    source.write_home(".agents/.skill-lock.json", &lock.to_string());
    write(&source.ctx.state_file(), "STATE_BODY");
    write(&source.ctx.backups_dir().join("history"), "BACKUP_BODY");
    write(&target.ctx.state_file(), "TARGET_STATE_BODY");

    let uploaded = push(&source.ctx, None).unwrap();
    assert!(!uploaded.encrypted);
    assert!(test_connection(&source.ctx).unwrap().contains("PROPFIND"));
    let payload = dav.payload();
    assert_eq!(uploaded.bytes, payload.len());
    let text = std::str::from_utf8(&payload).unwrap();
    for forbidden in [
        "skills/",
        "SENSITIVE_SKILL_BODY",
        "PRIVATE.bin",
        ".git/config",
        "source-env-secret",
        "new-secret",
        "source-header-secret",
        "webdav.json",
        "state.json",
        "backups/",
        "STATE_BODY",
        "BACKUP_BODY",
        "server-password",
        "minimize_to_tray",
        "source-only",
        "rules_path",
        "skills_dir",
        "mcp_path",
        "\"paths\"",
    ] {
        assert!(!text.contains(forbidden), "{forbidden}");
    }
    let json: Value = serde_json::from_slice(&payload).unwrap();
    assert!(json.get("skills").is_none());
    assert_eq!(json["hub"]["theme"], "dark");
    assert_eq!(json["hub"]["language"], "en");
    assert_eq!(json["mcp"]["servers"]["demo"]["env"]["TOKEN"], "");
    assert!(json["skills_manifest"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["git_url"] == "https://git.example.invalid/group/example.git"));
    let preview = pull_preview(&target.ctx, None).unwrap();
    assert_eq!(preview.rules_changes, 2);
    assert_eq!(preview.mcp_changes, 1);
    assert_eq!(preview.scene_changes, 2);
    assert_eq!(preview.theme_change, Some(ThemeMode::Dark));
    assert_eq!(preview.language_change, Some(LanguageMode::En));
    assert_eq!(preview.installed[0].name, "git-example");
    assert_eq!(preview.installable[0].name, "remote");
    assert_eq!(preview.unavailable[0].name, "no-source");
    let pulled = pull_apply(&target.ctx, None, true, Some(&preview.fingerprint)).unwrap();
    assert_eq!(pulled.installed, ["remote"]);
    assert!(pulled.failed.is_empty());
    let synced = store::load_hub(&target.ctx).unwrap();
    assert_eq!(
        synced.agent(AgentId::Claude).rules_path,
        prior.agent(AgentId::Claude).rules_path
    );
    assert!(!synced.agent(AgentId::Codex).enabled);
    assert!(!synced.minimize_to_tray);
    assert_eq!(synced.theme, ThemeMode::Dark);
    assert_eq!(synced.language, LanguageMode::En);
    assert_eq!(synced.active_profile.as_deref(), Some("work"));
    let mcp = &store::load_catalog(&target.ctx).unwrap().servers["demo"].server;
    assert_eq!(mcp.env["TOKEN"], "local-env-secret");
    assert_eq!(mcp.env["NEW"], "");
    assert_eq!(mcp.headers["Authorization"], "local-header-secret");
    assert_eq!(fs::read_to_string(&agent_file).unwrap(), "本机 Agent 文件");
    assert!(fs::read_to_string(existing.join("SKILL.md"))
        .unwrap()
        .contains("本机 Skill 内容保留"));
    assert_eq!(
        fs::read_to_string(target.ctx.skills_dir().join("remote/refs/readme.md")).unwrap(),
        "remote references"
    );
    assert_eq!(
        fs::read_to_string(target.ctx.state_file()).unwrap(),
        "TARGET_STATE_BODY"
    );
    restore_backup(&target.ctx, &pulled.backup_id).unwrap();
    assert_eq!(store::load_common_rule(&target.ctx).unwrap(), "本机旧规则");
    assert_eq!(store::load_hub(&target.ctx).unwrap(), prior);
    assert!(!target.ctx.skills_dir().join("remote").exists());
    let requests = &dav.state.lock().unwrap().requests;
    for req in [
        "PROPFIND /dav/",
        "MKCOL /dav/",
        "PUT /dav/agent-loom-sync.json",
        "GET /dav/agent-loom-sync.json",
    ] {
        assert!(requests.iter().any(|request| request == req));
    }
}

#[test]
fn encrypted_upload_uses_random_salts_and_nonces_and_wrong_key_cannot_write() {
    let f = Fixture::new();
    let dav = Dav::new();
    dav.configure(&f, true, false);
    let loaded = load_config(&f.ctx).unwrap();
    assert_eq!(loaded.password, "server-password");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(f.ctx.webdav_file())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    store::save_common_rule(&f.ctx, "待加密规则").unwrap();
    assert!(push(&f.ctx, None).is_err());
    assert!(push(&f.ctx, Some("master")).unwrap().encrypted);
    let first: Value = serde_json::from_slice(&dav.payload()).unwrap();
    assert_eq!(first["format"], "agent-loom-encrypted-v1");
    assert_eq!(
        STANDARD
            .decode(first["salt"].as_str().unwrap())
            .unwrap()
            .len(),
        16
    );
    assert_eq!(
        STANDARD
            .decode(first["nonce"].as_str().unwrap())
            .unwrap()
            .len(),
        12
    );
    push(&f.ctx, Some("master")).unwrap();
    let second_blob = dav.payload();
    let second: Value = serde_json::from_slice(&second_blob).unwrap();
    assert_ne!(first["salt"], second["salt"]);
    assert_ne!(first["nonce"], second["nonce"]);
    assert!(!std::str::from_utf8(&second_blob)
        .unwrap()
        .contains("待加密规则"));
    store::save_common_rule(&f.ctx, "保留本机规则").unwrap();
    assert!(pull_apply(&f.ctx, Some("wrong"), true, None)
        .unwrap_err()
        .to_string()
        .contains("主密码错误"));
    assert_eq!(store::load_common_rule(&f.ctx).unwrap(), "保留本机规则");
    assert!(list_backups(&f.ctx).unwrap().is_empty());
    let preview = pull_preview(&f.ctx, Some("master")).unwrap();
    assert!(preview.encrypted);
    pull_apply(&f.ctx, Some("master"), false, Some(&preview.fingerprint)).unwrap();
    assert_eq!(store::load_common_rule(&f.ctx).unwrap(), "待加密规则");
}

#[test]
fn rejects_extra_root_fields_unsafe_names_and_stale_preview() {
    let f = Fixture::new();
    let dav = Dav::new();
    dav.configure(&f, false, false);
    dav.state.lock().unwrap().options_only = true;
    assert!(test_connection(&f.ctx).unwrap().contains("OPTIONS"));
    push(&f.ctx, None).unwrap();
    let normal = dav.payload();
    let preview = pull_preview(&f.ctx, None).unwrap();
    for mutation in [
        ("skills", json!({"private":"raw"})),
        (
            "skills_manifest",
            json!([{
                "name":"../escaped", "source_type":"local", "enabled_agents":[]
            }]),
        ),
    ] {
        let mut tampered: Value = serde_json::from_slice(&normal).unwrap();
        tampered[mutation.0] = mutation.1;
        dav.state.lock().unwrap().bytes = Some(serde_json::to_vec(&tampered).unwrap());
        assert!(pull_preview(&f.ctx, None).is_err());
        assert!(pull_apply(&f.ctx, None, true, None).is_err());
    }
    let mut updated: Value = serde_json::from_slice(&normal).unwrap();
    updated["rules"]["common"] = "另一台设备更新".into();
    dav.state.lock().unwrap().bytes = Some(serde_json::to_vec(&updated).unwrap());
    assert!(pull_apply(&f.ctx, None, true, Some(&preview.fingerprint))
        .unwrap_err()
        .to_string()
        .contains("重新拉取预览"));
    assert!(list_backups(&f.ctx).unwrap().is_empty());
}
