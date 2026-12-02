//! 技能预览与本地 Git 安装测试，全部文件位于隔离目录。

mod common;

use std::fs;
use std::path::Path;
use std::process::Command;

use agent_loom_lib::backup::restore_backup;
use agent_loom_lib::skill_library::{install_skill_from_url, read_skill_detail, read_skill_file};

use common::{write, Fixture};

#[test]
fn previews_text_and_blocks_escaping_paths() {
    let f = Fixture::new();
    let skill = f.add_loom_skill("alpha", "示例");
    write(&skill.join("refs/notes.md"), "阅读说明");
    write(&skill.join("image.png"), "binary");
    fs::write(skill.join("large.md"), vec![b'X'; 1024 * 1024 + 1]).unwrap();
    let elsewhere = f.write_home("secret.txt", "不应通过预览读取");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&elsewhere, skill.join("linked.txt")).unwrap();
        std::os::unix::fs::symlink(f.home(), skill.join("linked-dir")).unwrap();
    }
    let detail = read_skill_detail(&f.ctx, "alpha").unwrap();
    assert!(detail.skill_md.unwrap().contains("# alpha"));
    assert_eq!(
        detail
            .files
            .iter()
            .find(|file| file.path == "refs/notes.md")
            .unwrap()
            .size,
        "阅读说明".len() as u64
    );
    assert!(detail
        .files
        .iter()
        .filter(|f| f.path == "large.md" || f.path == "image.png")
        .all(|f| !f.readable));
    assert_eq!(
        read_skill_file(&f.ctx, "alpha", "refs/notes.md").unwrap(),
        "阅读说明"
    );
    for rel in [
        "../secret.txt",
        "refs/../../secret.txt",
        "C:/secret.txt",
        "%2e%2e/secret.txt",
        "refs\\notes.md",
        "linked.txt",
        "linked-dir/secret.txt",
        "large.md",
        "image.png",
        elsewhere.to_str().unwrap(),
    ] {
        assert!(read_skill_file(&f.ctx, "alpha", rel).is_err(), "{rel}");
    }
    for name in ["../alpha", "C:alpha", "..\\alpha", "%2e%2e"] {
        assert!(read_skill_detail(&f.ctx, name).is_err(), "{name}");
    }
}

fn git(cwd: &Path, args: &[&str]) -> String {
    let result = Command::new("git")
        .current_dir(cwd)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", cwd.join("no-global-config"))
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
        result.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
}

fn create_bare_repo(f: &Fixture, name: &str, files: &[(&str, &str)]) -> reqwest::Url {
    let scratch = tempfile::tempdir_in(f._tmp.path()).unwrap();
    let upstream = scratch.path();
    git(upstream, &["init", "-q", "-b", "main"]);
    for (path, content) in files {
        write(&upstream.join(path), content);
    }
    git(upstream, &["add", "."]);
    let tree = git(upstream, &["write-tree"]);
    // 只用 plumbing 创建测试提交，不调用 git commit 或 git push。
    let id = git(upstream, &["commit-tree", &tree, "-m", "技能安装测试"]);
    git(upstream, &["update-ref", "refs/heads/main", &id]);
    let bare = f._tmp.path().join(name);
    git(
        f._tmp.path(),
        &[
            "clone",
            "--bare",
            "-q",
            upstream.to_str().unwrap(),
            bare.to_str().unwrap(),
        ],
    );
    reqwest::Url::from_file_path(bare).unwrap()
}

#[test]
fn install_git_root_and_first_level_skills_with_overwrite_backup() {
    let f = Fixture::new();
    let url = create_bare_repo(&f, "single.git", &[("SKILL.md", "根技能")]);
    let result = install_skill_from_url(&f.ctx, url.as_str(), false).unwrap();
    assert_eq!(result.installed, ["single"]);
    assert!(f.ctx.skills_dir().join("single/.git").is_dir());

    let url = create_bare_repo(
        &f,
        "multi.git",
        &[
            ("alpha/SKILL.md", "Git A"),
            ("alpha/references/intro.md", "引用资料"),
            ("beta/SKILL.md", "Git B"),
            ("nested/ignored/SKILL.md", "超过一级"),
        ],
    );
    let root = f.ctx.skills_dir();
    write(&root.join("alpha/SKILL.md"), "本地旧版");
    assert!(install_skill_from_url(&f.ctx, url.as_str(), false).is_err());
    assert!(!root.join("beta").exists());
    let result = install_skill_from_url(&f.ctx, url.as_str(), true).unwrap();
    assert_eq!(result.installed, ["alpha", "beta"]);
    assert_eq!(
        fs::read_to_string(root.join("alpha/references/intro.md")).unwrap(),
        "引用资料"
    );
    assert!(read_skill_detail(&f.ctx, "ignored").is_err());
    restore_backup(&f.ctx, result.backup_id.as_deref().unwrap()).unwrap();
    assert_eq!(
        fs::read_to_string(root.join("alpha/SKILL.md")).unwrap(),
        "本地旧版"
    );
    assert!(!root.join("beta").exists());
}
