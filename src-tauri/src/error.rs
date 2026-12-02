//! 统一错误类型。
//!
//! 所有核心模块都返回 [`LoomResult`]，错误信息使用中文，
//! 并实现 `Serialize`，这样 Tauri 命令可以直接把错误以字符串形式返回给前端展示。

use std::path::{Path, PathBuf};

/// Agent Loom 核心错误。
#[derive(Debug, thiserror::Error)]
pub enum LoomError {
    /// 文件系统读写失败，附带出错路径，方便用户定位。
    #[error("文件操作失败（{path}）：{source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// JSON / JSONC 解析或结构错误。
    #[error("JSON 解析失败（{path}）：{message}")]
    Json { path: String, message: String },
    /// TOML 解析或结构错误。
    #[error("TOML 解析失败（{path}）：{message}")]
    Toml { path: String, message: String },
    /// 参数或数据不合法。
    #[error("{0}")]
    Invalid(String),
    /// 同步 / 回滚时检测到冲突（例如预览后配置又被修改）。
    #[error("{0}")]
    Conflict(String),
    /// 找不到指定对象（备份、Skill 等）。
    #[error("未找到：{0}")]
    NotFound(String),
}

/// 核心模块统一的 Result 别名。
pub type LoomResult<T> = Result<T, LoomError>;

impl LoomError {
    /// 便捷构造 IO 错误：`fs::read(p).map_err(LoomError::io(p))`
    pub fn io(path: impl AsRef<Path>) -> impl FnOnce(std::io::Error) -> LoomError {
        let path = path.as_ref().to_path_buf();
        move |source| LoomError::Io { path, source }
    }

    /// 便捷构造 JSON 错误。
    pub fn json(path: impl AsRef<Path>, message: impl ToString) -> LoomError {
        LoomError::Json {
            path: path.as_ref().display().to_string(),
            message: message.to_string(),
        }
    }

    /// 便捷构造 TOML 错误。
    pub fn toml(path: impl AsRef<Path>, message: impl ToString) -> LoomError {
        LoomError::Toml {
            path: path.as_ref().display().to_string(),
            message: message.to_string(),
        }
    }
}

/// 让错误可以直接作为 Tauri 命令的返回值（序列化为中文错误字符串）。
impl serde::Serialize for LoomError {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}
