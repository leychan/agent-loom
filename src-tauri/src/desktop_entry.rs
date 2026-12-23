//! Linux 用户级应用菜单入口。XDG 路径和可执行文件可注入，便于离线测试。

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::{LoomError, LoomResult};
use crate::fsutil::{remove_path, write_bytes_atomic};

const ICON: &[u8] = include_bytes!("../icons/128x128.png");
// 使用反向域名作为图标名，避免带连字符的 `agent-loom` 在 Papirus 等图标主题下
// 触发前缀回退（误命中 `agent.svg` 蓝色地球 `i` 图标）。
const ICON_NAME: &str = "dev.leychan.agentloom";
const ICON_LINE: &str = "Icon=dev.leychan.agentloom";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Installation {
    Installed,
    OutdatedPath,
    NotInstalled,
    Unsupported,
}

#[derive(Debug, Serialize)]
pub struct DesktopStatus {
    pub is_linux: bool,
    pub executable: PathBuf,
    pub status: Installation,
}

pub struct DesktopEntry {
    data: PathBuf,
    executable: PathBuf,
}

impl DesktopEntry {
    pub fn current() -> LoomResult<Self> {
        let executable =
            std::env::current_exe().map_err(|_| invalid("无法读取当前可执行文件路径"))?;
        let data = if cfg!(target_os = "linux") {
            dirs::data_dir().ok_or_else(|| invalid("无法确定 XDG 数据目录"))?
        } else {
            PathBuf::new()
        };
        Ok(Self::new(data, executable))
    }

    pub fn new(data: PathBuf, executable: PathBuf) -> Self {
        Self { data, executable }
    }

    fn launcher(&self) -> PathBuf {
        self.data.join("applications/agent-loom.desktop")
    }
    fn icon(&self) -> PathBuf {
        self.data
            .join(format!("icons/hicolor/128x128/apps/{ICON_NAME}.png"))
    }

    pub fn status(&self) -> LoomResult<DesktopStatus> {
        let status = if !cfg!(target_os = "linux") {
            Installation::Unsupported
        } else {
            let launcher = self.launcher();
            match fs::read_to_string(&launcher) {
                Ok(entry)
                    if !entry
                        .lines()
                        .any(|line| line == self.exec_line().unwrap_or_default()) =>
                {
                    Installation::OutdatedPath
                }
                Ok(entry) if self.icon().is_file() && entry.lines().any(|line| line == ICON_LINE) => {
                    Installation::Installed
                }
                Ok(_) => Installation::NotInstalled,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Installation::NotInstalled,
                Err(e) => return Err(LoomError::io(&launcher)(e)),
            }
        };
        Ok(DesktopStatus {
            is_linux: cfg!(target_os = "linux"),
            executable: self.executable.clone(),
            status,
        })
    }

    pub fn install(&self) -> LoomResult<DesktopStatus> {
        linux_only()?;
        if !self.executable.is_absolute() || !self.executable.is_file() {
            return Err(invalid("当前 Agent Loom 可执行文件不存在"));
        }
        let exec = self.exec_line()?;
        let text = format!("[Desktop Entry]\nType=Application\nName=Agent Loom\nComment=统一管理多个 AI Agent 的规则、Skills 与 MCP 配置\n{exec}\n{ICON_LINE}\nTerminal=false\nCategories=Development;Utility;\nStartupWMClass=agent-loom\n");
        write_entry(&self.icon(), ICON)?;
        write_entry(&self.launcher(), text.as_bytes())?;
        self.refresh();
        self.status()
    }

    pub fn uninstall(&self) -> LoomResult<DesktopStatus> {
        linux_only()?;
        remove_entry(&self.launcher())?;
        remove_entry(&self.icon())?;
        self.refresh();
        self.status()
    }

    fn exec_line(&self) -> LoomResult<String> {
        let path = self
            .executable
            .to_str()
            .filter(|path| !path.contains(['\n', '\r']))
            .ok_or_else(|| invalid("可执行文件路径无法写入桌面入口"))?;
        if path.contains(['%', '=']) {
            // 特殊路径作为独立参数传递，桌面环境不会在字段展开前把它当可执行文件名检查。
            Ok(format!(
                "Exec=/bin/sh -c {} agent-loom {}",
                quote("exec \"$1\""),
                quote(path)
            ))
        } else {
            Ok(format!("Exec={}", quote(path)))
        }
    }

    fn refresh(&self) {
        let _ = std::process::Command::new("update-desktop-database")
            .arg(self.data.join("applications"))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

fn linux_only() -> LoomResult<()> {
    if cfg!(target_os = "linux") {
        Ok(())
    } else {
        Err(invalid("仅 Linux 支持应用菜单快捷方式"))
    }
}

fn invalid(message: impl Into<String>) -> LoomError {
    LoomError::Invalid(message.into())
}

fn quote(path: &str) -> String {
    let mut value = String::from("\"");
    for ch in path.chars() {
        match ch {
            '\\' => value.push_str("\\\\\\\\"),
            '"' | '$' | '`' => {
                value.push_str("\\\\");
                value.push(ch);
            }
            '%' => value.push_str("%%"),
            _ => value.push(ch),
        }
    }
    value.push('"');
    value
}

fn write_entry(path: &Path, data: &[u8]) -> LoomResult<()> {
    if fs::symlink_metadata(path).is_ok_and(|meta| !meta.is_file()) {
        return Err(invalid(format!(
            "快捷方式目标必须是普通文件：{}",
            path.display()
        )));
    }
    write_bytes_atomic(path, data)
}

fn remove_entry(path: &Path) -> LoomResult<()> {
    if fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()) {
        return Err(invalid(format!("快捷方式目标是目录：{}", path.display())));
    }
    remove_path(path)
}
