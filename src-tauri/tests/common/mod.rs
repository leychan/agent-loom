//! 测试夹具：所有测试都在 `tempfile::TempDir` 中构造独立的"假主目录"和"假真源目录"，
//! 绝不读写真实的 `~/.claude*`、`~/.codex*`、`~/.gemini*`、`~/.agents*`、`~/.config/opencode*`
//! 以及真实的 `~/.agent-loom/`。

#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

use agent_loom_lib::paths::LoomContext;
use agent_loom_lib::store;
use tempfile::TempDir;

/// 一个隔离的测试环境。
pub struct Fixture {
    /// 持有 TempDir，Drop 时自动清理
    pub _tmp: TempDir,
    pub ctx: LoomContext,
}

impl Fixture {
    /// 创建空环境（真源目录已初始化）。
    pub fn new() -> Self {
        let tmp = TempDir::new().expect("创建临时目录失败");
        let loom = tmp.path().join("loom");
        let home = tmp.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let ctx = LoomContext::new(loom, home);
        store::ensure_layout(&ctx).unwrap();
        Self { _tmp: tmp, ctx }
    }

    pub fn home(&self) -> &Path {
        &self.ctx.agent_home
    }

    /// 在假主目录下写文件（自动建父目录）。
    pub fn write_home(&self, rel: &str, content: &str) -> PathBuf {
        let p = self.home().join(rel);
        write(&p, content);
        p
    }

    pub fn read_home(&self, rel: &str) -> String {
        fs::read_to_string(self.home().join(rel)).unwrap()
    }

    /// 在真源 skills/ 下创建一个 skill。
    pub fn add_loom_skill(&self, name: &str, desc: &str) -> PathBuf {
        let dir = self.ctx.skills_dir().join(name);
        write(&dir.join("SKILL.md"), &skill_md(name, desc));
        dir
    }

    /// 创建 5 个 Agent 的"已安装"标志目录 / 文件，让它们都被检测到。
    pub fn install_all_agents(&self) {
        fs::create_dir_all(self.home().join(".claude")).unwrap();
        fs::create_dir_all(self.home().join(".codex")).unwrap();
        fs::create_dir_all(self.home().join(".gemini/config")).unwrap();
        fs::create_dir_all(self.home().join(".config/opencode")).unwrap();
        if !self.home().join(".gemini/settings.json").exists() {
            self.write_home(".gemini/settings.json", "{\n  \"security\": {\n    \"auth\": {\n      \"selectedType\": \"oauth-personal\"\n    }\n  }\n}\n");
        }
    }
}

pub fn write(p: &Path, content: &str) {
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(p, content).unwrap();
}

pub fn skill_md(name: &str, desc: &str) -> String {
    format!("---\nname: {name}\ndescription: {desc}\n---\n\n# {name}\n\n正文内容。\n")
}
