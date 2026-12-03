//! 路径适配层。
//!
//! [`LoomContext`] 是整个核心逻辑的"运行环境"：
//! - `loom_home`：真源目录，默认 `~/.agent-loom/`，可用环境变量 `AGENT_LOOM_HOME` 覆盖；
//! - `agent_home`：各 Agent 配置所在的"用户主目录"，默认当前用户主目录，
//!   可用环境变量 `AGENT_LOOM_AGENT_HOME` 覆盖（便于在沙箱目录里手动试用，绝不碰真实配置）；
//! - `xdg_config_home`：Linux/macOS 上 OpenCode 遵循 XDG 规范的配置根目录。
//!
//! 测试中统一用 [`LoomContext::new`] 传入临时目录，保证不会读写真实的本机配置。

use std::path::{Path, PathBuf};

use crate::error::{LoomError, LoomResult};

/// 核心运行环境（所有读写路径都由它推导）。
#[derive(Debug, Clone)]
pub struct LoomContext {
    /// 真源根目录（`~/.agent-loom`）
    pub loom_home: PathBuf,
    /// Agent 配置所在主目录（通常即 `~`）
    pub agent_home: PathBuf,
    /// XDG 配置根目录（`$XDG_CONFIG_HOME`），为空时使用 `<agent_home>/.config`
    pub xdg_config_home: Option<PathBuf>,
    // 显式构造和沙箱运行均忽略各个 Agent 自己的主目录变量。
    isolated_agent_home: bool,
}

impl LoomContext {
    /// 显式构造（测试 / 沙箱使用）。
    pub fn new(loom_home: impl Into<PathBuf>, agent_home: impl Into<PathBuf>) -> Self {
        Self {
            loom_home: loom_home.into(),
            agent_home: agent_home.into(),
            xdg_config_home: None,
            isolated_agent_home: true,
        }
    }

    /// 从环境变量 / 平台默认值构造（应用运行时使用）。
    pub fn from_env() -> LoomResult<Self> {
        let home = dirs::home_dir()
            .ok_or_else(|| LoomError::Invalid("无法确定当前用户主目录".into()))?;

        let agent_home_override = std::env::var_os("AGENT_LOOM_AGENT_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let agent_home = agent_home_override.clone().unwrap_or_else(|| home.clone());

        let loom_home = std::env::var_os("AGENT_LOOM_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".agent-loom"));

        // 只有在未覆盖 agent_home 时才尊重 XDG_CONFIG_HOME，避免沙箱模式误读真实目录。
        // Windows 上 OpenCode 同样使用 `%USERPROFILE%\.config\opencode`，因此不读 XDG。
        let xdg_config_home = if agent_home_override.is_none() && !cfg!(windows) {
            std::env::var_os("XDG_CONFIG_HOME")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        } else {
            None
        };

        Ok(Self {
            loom_home,
            agent_home,
            xdg_config_home,
            isolated_agent_home: agent_home_override.is_some(),
        })
    }

    // ---------------- 真源目录内的固定路径 ----------------

    pub fn hub_file(&self) -> PathBuf {
        self.loom_home.join("hub.json")
    }
    pub fn rules_dir(&self) -> PathBuf {
        self.loom_home.join("rules")
    }
    pub fn common_rule_file(&self) -> PathBuf {
        self.rules_dir().join("common.md")
    }
    pub fn overrides_dir(&self) -> PathBuf {
        self.rules_dir().join("overrides")
    }
    pub fn skills_dir(&self) -> PathBuf {
        self.loom_home.join("skills")
    }
    pub fn mcp_file(&self) -> PathBuf {
        self.loom_home.join("mcp").join("servers.json")
    }
    pub fn backups_dir(&self) -> PathBuf {
        self.loom_home.join("backups")
    }
    pub fn webdav_file(&self) -> PathBuf {
        self.loom_home.join("webdav.json")
    }
    /// 同步状态文件：记录本工具托管过哪些 MCP 名称 / Skill 软链与副本（含内容哈希 manifest）。
    pub fn state_file(&self) -> PathBuf {
        self.loom_home.join("state.json")
    }

    // ---------------- Agent 侧的常用根目录 ----------------

    pub(crate) fn agent_root(&self, fallback: &str, home_env: Option<&str>) -> PathBuf {
        if !self.isolated_agent_home {
            if let Some(path) = home_env.and_then(std::env::var_os).filter(|path| !path.is_empty()) {
                return self.expand(Path::new(&path));
            }
        }
        self.agent_home.join(fallback)
    }

    /// `$XDG_CONFIG_HOME` 或 `<home>/.config`
    pub fn config_root(&self) -> PathBuf {
        self.xdg_config_home
            .clone()
            .unwrap_or_else(|| self.agent_home.join(".config"))
    }

    /// 展开用户在 hub.json 中写的路径：支持 `~/xxx`，相对路径视为相对 agent_home。
    pub fn expand(&self, p: &Path) -> PathBuf {
        let s = p.to_string_lossy();
        if s == "~" {
            return self.agent_home.clone();
        }
        if let Some(rest) = s.strip_prefix("~/").or_else(|| s.strip_prefix("~\\")) {
            return self.agent_home.join(rest);
        }
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            self.agent_home.join(p)
        }
    }

    /// 把路径显示为 `~/...` 形式（仅用于界面展示）。
    pub fn display(&self, p: &Path) -> String {
        match p.strip_prefix(&self.agent_home) {
            Ok(rest) => format!("~/{}", rest.to_string_lossy().replace('\\', "/")),
            Err(_) => p.display().to_string(),
        }
    }
}
