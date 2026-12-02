//! 更新测试全部使用隔离目录和本机 TCP 服务，模拟完整下载、断流和错误清单。

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

use agent_loom_lib::backup::{list_backups, restore_backup};
use agent_loom_lib::model::{AgentId, SkillSyncMode};
use agent_loom_lib::skill_library::install_skill_from_url;
use agent_loom_lib::skill_updates::{
    check_skill_updates, update_skills, SkillSourceKind, SkillUpdateStatus, SkillUpdatesReport,
};
use agent_loom_lib::store;
use serde_json::{json, Value};

use common::{write, Fixture};

const ROOT: &str = "/.well-known/skills";

#[test]
fn link_install_selects_single_skill_then_installs_index_with_one_rollback() {
    let f = Fixture::new();
    let server = MockServer::new(index(&[
        ("alpha", &["SKILL.md", "references/setup.md"]),
        ("beta", &["SKILL.md"]),
    ]), [
        ("alpha/SKILL.md", "新版 A".into()),
        ("alpha/references/setup.md", "说明".into()),
        ("beta/SKILL.md", "新版 B".into()),
    ]);
    let single = format!("{}{ROOT}/alpha/SKILL.md", server.base);
    let result = install_skill_from_url(&f.ctx, &single, false).unwrap();
    assert_eq!(result.installed, ["alpha"]);
    assert_eq!(server.count("index.json"), 1);
    assert_eq!(server.count("beta/SKILL.md"), 0);
    let root = f.ctx.skills_dir();
    assert_eq!(fs::read_to_string(root.join("alpha/references/setup.md")).unwrap(), "说明");
    write(&root.join("alpha/SKILL.md"), "私有版本");

    let index_url = format!("{}{ROOT}/index.json", server.base);
    assert!(install_skill_from_url(&f.ctx, &index_url, false).unwrap_err().to_string().contains("同名"));
    assert!(!root.join("beta").exists());
    let result = install_skill_from_url(&f.ctx, &index_url, true).unwrap();
    assert_eq!(result.installed, ["alpha", "beta"]);
    assert_eq!(fs::read_to_string(root.join("alpha/SKILL.md")).unwrap(), "新版 A");
    restore_backup(&f.ctx, result.backup_id.as_deref().unwrap()).unwrap();
    assert_eq!(fs::read_to_string(root.join("alpha/SKILL.md")).unwrap(), "私有版本");
    assert!(!root.join("beta").exists());
}

#[test]
fn link_install_rejects_path_traversal_before_loading_files_or_touching_library() {
    let f = Fixture::new();
    let server = MockServer::new(index(&[("alpha", &["SKILL.md", "refs/../../escape.md"])]), []);
    let result = install_skill_from_url(&f.ctx, &server.base, false);
    assert!(result.unwrap_err().to_string().contains("不安全"));
    assert_eq!(server.count("index.json"), 1);
    assert_eq!(server.requests.lock().unwrap().len(), 1);
    assert!(!f.ctx.skills_dir().join("alpha").exists());
    assert!(list_backups(&f.ctx).unwrap().is_empty());
}

struct Reply {
    body: Vec<u8>,
    length: usize,
}

impl From<&str> for Reply {
    fn from(body: &str) -> Self {
        Self {
            length: body.len(),
            body: body.as_bytes().to_vec(),
        }
    }
}

struct MockServer {
    base: String,
    requests: Arc<Mutex<Vec<String>>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl MockServer {
    fn new(index: Value, routes: impl IntoIterator<Item = (&'static str, Reply)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let mut replies: BTreeMap<_, _> = routes
            .into_iter()
            .map(|(path, reply)| (format!("{ROOT}/{path}"), reply))
            .collect();
        replies.insert(
            format!("{ROOT}/index.json"),
            Reply::from(index.to_string().as_str()),
        );
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = requests.clone();
        let worker = thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut reader = BufReader::new(&mut stream);
                let mut first = String::new();
                if reader.read_line(&mut first).unwrap_or(0) == 0 {
                    break;
                }
                let path = first
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_owned();
                let mut line = String::new();
                loop {
                    line.clear();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                }
                seen.lock().unwrap().push(path.clone());
                if let Some(reply) = replies.get(&path) {
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        reply.length
                    );
                    let _ = stream.write_all(&reply.body);
                } else {
                    let _ = stream.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                }
            }
        });
        Self {
            base,
            requests,
            worker: Some(worker),
        }
    }

    fn count(&self, suffix: &str) -> usize {
        let target = format!("{ROOT}/{suffix}");
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|path| **path == target)
            .count()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        // 唤醒阻塞的 accept。无请求的连接让服务线程退出。
        drop(TcpStream::connect(self.base.trim_start_matches("http://")));
        self.worker.take().unwrap().join().unwrap();
    }
}

fn index(entries: &[(&str, &[&str])]) -> Value {
    json!({ "skills": entries.iter().map(|(name, files)| json!({ "name": name, "description": "fixture", "files": files })).collect::<Vec<_>>() })
}

fn lock(f: &Fixture, entries: &[(&str, &str)]) -> String {
    let skills: serde_json::Map<_, _> = entries.iter().map(|(name, base)| ((*name).to_owned(), json!({
        "sourceType": "well-known", "source": "provider.example", "sourceBaseUrl": base,
        "sourceUrl": format!("{base}/skills/{name}"), "updatedAt": "2026-11-28T01:02:03Z"
    }))).collect();
    let text = json!({ "version": 3, "skills": skills }).to_string();
    f.write_home(".agents/.skill-lock.json", &text);
    text
}

fn item<'a>(
    report: &'a SkillUpdatesReport,
    name: &str,
) -> &'a agent_loom_lib::skill_updates::SkillUpdateItem {
    report.skills.iter().find(|item| item.name == name).unwrap()
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

#[test]
fn well_known_check_reuses_index_and_counts_actual_file_hash_differences() {
    let f = Fixture::new();
    let server = MockServer::new(
        index(&[
            ("alpha", &["SKILL.md", "references/new guide.md"]),
            ("beta", &["SKILL.md"]),
        ]),
        [
            ("alpha/SKILL.md", "新版".into()),
            ("alpha/references/new%20guide.md", "指南".into()),
            ("beta/SKILL.md", "相同".into()),
        ],
    );
    let trailing = format!("{}/", server.base);
    let original_lock = lock(&f, &[("alpha", &server.base), ("beta", &trailing)]);
    let root = f.ctx.skills_dir();
    write(&root.join("alpha/SKILL.md"), "旧版");
    write(&root.join("alpha/old.md"), "过期");
    write(&root.join("beta/SKILL.md"), "相同");

    let report = check_skill_updates(&f.ctx).unwrap();
    let alpha = item(&report, "alpha");
    assert_eq!(
        alpha.status,
        SkillUpdateStatus::UpdateAvailable,
        "{alpha:?}"
    );
    assert_eq!(alpha.source.kind, SkillSourceKind::WellKnown);
    assert_eq!(alpha.source.source.as_deref(), Some("provider.example"));
    assert_eq!(
        alpha.source.updated_at.as_deref(),
        Some("2026-11-28T01:02:03Z")
    );
    assert_eq!(
        (
            alpha.changes.added,
            alpha.changes.modified,
            alpha.changes.removed
        ),
        (1, 1, 1)
    );
    assert_eq!(item(&report, "beta").status, SkillUpdateStatus::UpToDate);
    assert_eq!(server.count("index.json"), 1);
    assert_eq!(server.count("alpha/references/new%20guide.md"), 1);
    assert_eq!(f.read_home(".agents/.skill-lock.json"), original_lock);
    assert!(list_backups(&f.ctx).unwrap().is_empty());
}

#[test]
fn well_known_update_stages_every_skill_before_one_backup_and_can_roll_back() {
    let f = Fixture::new();
    let server = MockServer::new(
        index(&[
            ("alpha", &["SKILL.md", "references/data"]),
            ("beta", &["SKILL.md"]),
        ]),
        [
            ("alpha/SKILL.md", "新版 A".into()),
            ("alpha/references/data", "新文件".into()),
            ("beta/SKILL.md", "新版 B".into()),
        ],
    );
    let original_lock = lock(&f, &[("alpha", &server.base), ("beta", &server.base)]);
    let root = f.ctx.skills_dir();
    write(&root.join("alpha/SKILL.md"), "旧版 A");
    write(&root.join("alpha/old.md"), "原目录文件");
    write(&root.join("beta/SKILL.md"), "旧版 B");
    let mut hub = store::load_hub(&f.ctx).unwrap();
    hub.skill_sync_mode = SkillSyncMode::Copy;
    hub.skills.insert("alpha".into(), [AgentId::Claude].into());
    store::save_hub(&f.ctx, &hub).unwrap();

    let result = update_skills(&f.ctx, names(&["beta", "alpha", "alpha"])).unwrap();
    assert_eq!(result.updated, ["alpha", "beta"]);
    assert!(result.failed.is_empty());
    assert!(result.needs_sync);
    assert_eq!(server.count("index.json"), 1);
    let snapshots = list_backups(&f.ctx).unwrap();
    assert_eq!(snapshots.len(), 1);
    assert_eq!(snapshots[0].entries.len(), 2);
    assert_eq!(result.backup_id.as_deref(), Some(snapshots[0].id.as_str()));
    assert_eq!(
        fs::read_to_string(root.join("alpha/references/data")).unwrap(),
        "新文件"
    );
    assert!(!root.join("alpha/old.md").exists());
    assert_eq!(
        fs::read_to_string(root.join("beta/SKILL.md")).unwrap(),
        "新版 B"
    );
    assert_eq!(f.read_home(".agents/.skill-lock.json"), original_lock);

    restore_backup(&f.ctx, &snapshots[0].id).unwrap();
    assert_eq!(
        fs::read_to_string(root.join("alpha/SKILL.md")).unwrap(),
        "旧版 A"
    );
    assert_eq!(
        fs::read_to_string(root.join("alpha/old.md")).unwrap(),
        "原目录文件"
    );
    assert!(!root.join("alpha/references").exists());
    assert_eq!(
        fs::read_to_string(root.join("beta/SKILL.md")).unwrap(),
        "旧版 B"
    );
}

#[test]
fn unsafe_manifest_cannot_download_or_modify_any_skill_files() {
    let f = Fixture::new();
    let malicious = [
        "../escape.md",
        "/absolute.md",
        "C:/escape.md",
        "nested\\escape.md",
        "%2e%2e/escape.md",
        "nested/../../escape.md",
    ];
    let names: Vec<_> = (0..malicious.len()).map(|n| format!("bad-{n}")).collect();
    let server = MockServer::new(
        json!({ "skills": names.iter().zip(malicious).map(|(name, path)| {
        json!({ "name": name, "files": ["SKILL.md", path] })
    }).collect::<Vec<_>>() }),
        [],
    );
    lock(
        &f,
        &names
            .iter()
            .map(|name| (name.as_str(), server.base.as_str()))
            .collect::<Vec<_>>(),
    );
    let root = f.ctx.skills_dir();
    for name in &names {
        write(&root.join(name).join("SKILL.md"), "旧版保留");
    }

    let report = check_skill_updates(&f.ctx).unwrap();
    assert_eq!(report.skills.len(), names.len());
    assert!(report
        .skills
        .iter()
        .all(|item| item.status == SkillUpdateStatus::Error
            && item.error.as_deref().unwrap().contains("不安全")));
    let result = update_skills(&f.ctx, names.clone()).unwrap();
    assert!(result.updated.is_empty());
    assert_eq!(result.failed.len(), names.len());
    assert!(result.backup_id.is_none());
    assert_eq!(server.count("index.json"), 2);
    assert_eq!(
        server.requests.lock().unwrap().len(),
        2,
        "只能请求索引，无任何文件下载"
    );
    for name in names {
        assert_eq!(
            fs::read_to_string(root.join(name).join("SKILL.md")).unwrap(),
            "旧版保留"
        );
    }
}

#[test]
fn interrupted_download_preserves_old_skill_while_other_sources_can_succeed() {
    let f = Fixture::new();
    let server = MockServer::new(
        index(&[
            ("broken", &["SKILL.md", "asset.md"]),
            ("good", &["SKILL.md"]),
        ]),
        [
            ("broken/SKILL.md", "下载完成但不能单独安装".into()),
            (
                "broken/asset.md",
                Reply {
                    body: b"short".to_vec(),
                    length: 90,
                },
            ),
            ("good/SKILL.md", "完整新版".into()),
        ],
    );
    let bad_source = format!("{}/missing", server.base);
    lock(
        &f,
        &[
            ("broken", &server.base),
            ("good", &server.base),
            ("unreachable", &bad_source),
        ],
    );
    let root = f.ctx.skills_dir();
    write(&root.join("broken/SKILL.md"), "断流旧版");
    write(&root.join("broken/asset.md"), "旧资源");
    write(&root.join("good/SKILL.md"), "可更新旧版");
    write(&root.join("unreachable/SKILL.md"), "另一来源旧版");

    let checked = check_skill_updates(&f.ctx).unwrap();
    assert_eq!(item(&checked, "broken").status, SkillUpdateStatus::Error);
    assert_eq!(
        item(&checked, "unreachable").status,
        SkillUpdateStatus::Error
    );
    assert_eq!(
        item(&checked, "good").status,
        SkillUpdateStatus::UpdateAvailable
    );
    let result = update_skills(&f.ctx, names(&["broken", "good", "unreachable"])).unwrap();
    assert_eq!(result.updated, ["good"]);
    assert_eq!(result.failed.len(), 2);
    assert_eq!(
        fs::read_to_string(root.join("broken/SKILL.md")).unwrap(),
        "断流旧版"
    );
    assert_eq!(
        fs::read_to_string(root.join("broken/asset.md")).unwrap(),
        "旧资源"
    );
    assert_eq!(
        fs::read_to_string(root.join("unreachable/SKILL.md")).unwrap(),
        "另一来源旧版"
    );
    assert_eq!(
        fs::read_to_string(root.join("good/SKILL.md")).unwrap(),
        "完整新版"
    );
    assert_eq!(list_backups(&f.ctx).unwrap()[0].entries.len(), 1);
}

#[test]
fn local_fallback_uses_newer_regular_copy_from_an_enabled_agent() {
    let f = Fixture::new();
    let root = f.ctx.skills_dir();
    let old = root.join("alpha/SKILL.md");
    write(&old, "总库旧版");
    write(&root.join("manual/SKILL.md"), "无来源");
    let earlier = SystemTime::now() - Duration::from_secs(120);
    let times = fs::FileTimes::new().set_modified(earlier);
    fs::File::open(&old).unwrap().set_times(times).unwrap();
    #[cfg(unix)]
    fs::File::open(old.parent().unwrap())
        .unwrap()
        .set_times(times)
        .unwrap();
    let claude = f.write_home(".claude/skills/alpha/SKILL.md", "Claude 新版");
    let newer = fs::FileTimes::new().set_modified(SystemTime::now() + Duration::from_secs(30));
    fs::File::open(&claude).unwrap().set_times(newer).unwrap();
    f.write_home(".codex/skills/alpha/SKILL.md", "已停用的 Codex 版本");
    let mut hub = store::load_hub(&f.ctx).unwrap();
    hub.agents.get_mut(&AgentId::Codex).unwrap().enabled = false;
    store::save_hub(&f.ctx, &hub).unwrap();

    let report = check_skill_updates(&f.ctx).unwrap();
    let alpha = item(&report, "alpha");
    assert_eq!(alpha.status, SkillUpdateStatus::LocalNewer, "{alpha:?}");
    assert_eq!(alpha.source.agent, Some(AgentId::Claude));
    assert_eq!(
        alpha.source.path,
        Some(f.home().join(".claude/skills/alpha"))
    );
    assert_eq!(item(&report, "manual").status, SkillUpdateStatus::LocalOnly);
    let result = update_skills(&f.ctx, names(&["alpha"])).unwrap();
    assert_eq!(result.updated, ["alpha"]);
    assert_eq!(fs::read_to_string(old).unwrap(), "Claude 新版");
}

fn fixture_git(path: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(path)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", path.join(".no-global-git-config"))
        .args([
            "-c",
            "user.name=Agent Loom Test",
            "-c",
            "user.email=fixture@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

#[test]
fn git_update_fast_forwards_and_snapshot_restores_checkout() {
    let f = Fixture::new();
    let upstream = f._tmp.path().join("upstream");
    fs::create_dir(&upstream).unwrap();
    fixture_git(&upstream, &["init", "-q", "-b", "main"]);
    // 用 Git plumbing 构造临时历史，不提交当前工作区或推送到任何远端。
    write(&upstream.join("SKILL.md"), "Git 旧版");
    fixture_git(&upstream, &["add", "SKILL.md"]);
    let tree = fixture_git(&upstream, &["write-tree"]);
    let old = fixture_git(&upstream, &["commit-tree", &tree, "-m", "旧版"]);
    fixture_git(&upstream, &["update-ref", "refs/heads/main", &old]);
    let root = f.ctx.skills_dir();
    fixture_git(&root, &["clone", "-q", upstream.to_str().unwrap(), "alpha"]);
    write(&upstream.join("SKILL.md"), "Git 新版");
    fixture_git(&upstream, &["add", "SKILL.md"]);
    let tree = fixture_git(&upstream, &["write-tree"]);
    let new = fixture_git(&upstream, &["commit-tree", &tree, "-p", &old, "-m", "新版"]);
    fixture_git(&upstream, &["update-ref", "refs/heads/main", &new]);

    let report = check_skill_updates(&f.ctx).unwrap();
    let alpha = item(&report, "alpha");
    assert_eq!(
        alpha.status,
        SkillUpdateStatus::UpdateAvailable,
        "{alpha:?}"
    );
    assert_eq!(alpha.source.kind, SkillSourceKind::Git);
    assert_eq!(alpha.changes.commits, 1);
    let result = update_skills(&f.ctx, names(&["alpha"])).unwrap();
    assert_eq!(result.updated, ["alpha"], "{result:?}");
    let installed = root.join("alpha");
    assert_eq!(
        fs::read_to_string(installed.join("SKILL.md")).unwrap(),
        "Git 新版"
    );
    assert_eq!(fixture_git(&installed, &["rev-parse", "HEAD"]), new);

    restore_backup(&f.ctx, result.backup_id.as_deref().unwrap()).unwrap();
    assert_eq!(
        fs::read_to_string(installed.join("SKILL.md")).unwrap(),
        "Git 旧版"
    );
    assert_eq!(fixture_git(&installed, &["rev-parse", "HEAD"]), old);
}
