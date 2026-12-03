//! WebDAV 只传输白名单同步包。连接凭据与总库备份始终留在本机。

mod bundle;
mod crypto;

pub use bundle::{PullPreview, PullResult, SyncBundle};

use std::fs;
use std::io::{Read, Write};
use std::time::Duration;

use reqwest::blocking::{Client, RequestBuilder, Response};
use reqwest::header::CONTENT_TYPE;
use reqwest::{Method, StatusCode, Url};
use serde::{Deserialize, Serialize};

use crate::error::{LoomError, LoomResult};
use crate::paths::LoomContext;
use crate::skill_updates::remote::portable_component;

const FILE_NAME: &str = "agent-loom-sync.json";
const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_WIRE: usize = bundle::MAX_BYTES * 2;

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WebDavConfig {
    #[serde(alias = "endpoint")]
    pub url: String,
    pub username: String,
    pub password: String,
    pub remote_filename: String,
    pub encrypt_enabled: bool,
    pub strip_mcp_secrets: bool,
}

impl Default for WebDavConfig {
    fn default() -> Self {
        Self {
            url: String::new(),
            username: String::new(),
            password: String::new(),
            remote_filename: FILE_NAME.into(),
            encrypt_enabled: false,
            strip_mcp_secrets: false,
        }
    }
}

fn invalid(message: impl Into<String>) -> LoomError {
    LoomError::Invalid(message.into())
}

fn collection(url: &str) -> LoomResult<Url> {
    let mut url = Url::parse(url).map_err(|_| invalid("请输入有效的 WebDAV 目录地址"))?;
    if !matches!(url.scheme(), "https" | "http")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid("WebDAV 目录地址须为 HTTP(S)，凭据填写在独立字段"));
    }
    let path = url.path().trim_end_matches('/').to_owned();
    url.set_path(&format!("{path}/"));
    Ok(url)
}

fn normalize(mut config: WebDavConfig) -> LoomResult<WebDavConfig> {
    config.url = config.url.trim().into();
    config.username = config.username.trim().into();
    if !config.url.is_empty() {
        config.url = collection(&config.url)?.into();
    }
    config.remote_filename = config.remote_filename.trim().into();
    if config.remote_filename.is_empty() {
        config.remote_filename = FILE_NAME.into();
    }
    if !portable_component(&config.remote_filename) || config.remote_filename.contains('/') {
        return Err(invalid("WebDAV 远端文件名须为单个安全文件名"));
    }
    if config.username.contains(':') || config.username.chars().any(char::is_control) {
        return Err(invalid("WebDAV 用户名不能含冒号或控制字符"));
    }
    Ok(config)
}

pub fn load_config(ctx: &LoomContext) -> LoomResult<WebDavConfig> {
    let path = ctx.webdav_file();
    if fs::symlink_metadata(&path).is_ok_and(|m| m.is_symlink()) {
        return Err(invalid("WebDAV 配置不能是软链"));
    }
    match fs::read(&path) {
        Ok(bytes) => {
            // 旧配置若指向具体 JSON 文件，将文件名移入新字段，剩余地址用作目录。
            let mut raw: serde_json::Value =
                serde_json::from_slice(&bytes).map_err(|_| invalid("WebDAV 配置格式无效"))?;
            if let Some(url) = raw
                .get("endpoint")
                .and_then(|v| v.as_str())
                .and_then(|v| Url::parse(v).ok())
            {
                if url.path().ends_with(".json") {
                    let mut dir = url.clone();
                    if let Some(name) = url.path_segments().and_then(Iterator::last) {
                        dir.path_segments_mut()
                            .expect("WebDAV 地址有路径")
                            .pop()
                            .push("");
                        raw["endpoint"] = dir.to_string().into();
                        raw["remote_filename"] = name.into();
                    }
                }
            }
            normalize(serde_json::from_value(raw).map_err(|_| invalid("WebDAV 配置格式无效"))?)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(WebDavConfig::default()),
        Err(e) => Err(LoomError::io(&path)(e)),
    }
}

pub fn save_config(ctx: &LoomContext, config: WebDavConfig) -> LoomResult<WebDavConfig> {
    let config = normalize(config)?;
    let path = ctx.webdav_file();
    if fs::symlink_metadata(&path).is_ok_and(|m| m.is_symlink()) {
        return Err(invalid("WebDAV 配置不能是软链"));
    }
    let mut tmp = tempfile::NamedTempFile::new_in(&ctx.loom_home).map_err(LoomError::io(&path))?;
    // 先约束临时文件权限，再写密码并原子改名。
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tmp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(LoomError::io(&path))?;
    }
    serde_json::to_writer_pretty(&mut tmp, &config).map_err(|_| invalid("无法保存 WebDAV 配置"))?;
    tmp.flush().map_err(LoomError::io(&path))?;
    tmp.persist(&path)
        .map_err(|e| LoomError::io(&path)(e.error))?;
    Ok(config)
}

struct Connection {
    client: Client,
    directory: Url,
    file: Url,
    config: WebDavConfig,
}

impl Connection {
    fn open(ctx: &LoomContext) -> LoomResult<Self> {
        let config = load_config(ctx)?;
        let directory = collection(&config.url)?;
        let mut file = directory.clone();
        file.path_segments_mut()
            .expect("HTTP(S) 有路径")
            .pop_if_empty()
            .push(&config.remote_filename);
        let _ = rustls::crypto::ring::default_provider().install_default();
        let mut builder = Client::builder()
            .timeout(TIMEOUT)
            .connect_timeout(Duration::from_secs(8))
            .redirect(reqwest::redirect::Policy::none());
        if matches!(
            directory.host_str(),
            Some("127.0.0.1" | "[::1]" | "localhost")
        ) {
            builder = builder.no_proxy();
        }
        let client = builder
            .build()
            .map_err(|_| invalid("无法初始化 WebDAV 网络客户端"))?;
        Ok(Self {
            client,
            directory,
            file,
            config,
        })
    }

    fn request(&self, method: Method, url: Url) -> RequestBuilder {
        let request = self.client.request(method, url);
        if self.config.username.is_empty() {
            request
        } else {
            request.basic_auth(&self.config.username, Some(&self.config.password))
        }
    }

    fn propfind(&self, url: Url) -> LoomResult<Response> {
        self.request(Method::from_bytes(b"PROPFIND").expect("固定 HTTP 方法"), url)
            .header("Depth", "0").header(CONTENT_TYPE, "application/xml; charset=utf-8")
            .body(r#"<?xml version="1.0" encoding="UTF-8"?><propfind xmlns="DAV:"><prop><resourcetype/></prop></propfind>"#)
            .send().map_err(network_error)
    }

    fn make_collection(&self, dir: &Url) -> LoomResult<()> {
        let mut missing = Vec::new();
        let mut current = dir.clone();
        for _ in 0..32 {
            let status = self
                .request(
                    Method::from_bytes(b"MKCOL").expect("固定 HTTP 方法"),
                    current.clone(),
                )
                .send()
                .map_err(network_error)?
                .status();
            if status == StatusCode::CONFLICT {
                missing.push(current.clone());
                let parent = current
                    .join("..")
                    .map_err(|_| invalid("无法确定 WebDAV 父目录"))?;
                if parent == current {
                    return Err(invalid("无法创建 WebDAV 目录"));
                }
                current = parent;
                continue;
            }
            if status != StatusCode::METHOD_NOT_ALLOWED {
                ensure_success(status)?;
            }
            for child in missing.into_iter().rev() {
                let status = self
                    .request(Method::from_bytes(b"MKCOL").expect("固定 HTTP 方法"), child)
                    .send()
                    .map_err(network_error)?
                    .status();
                if status != StatusCode::METHOD_NOT_ALLOWED {
                    ensure_success(status)?;
                }
            }
            return Ok(());
        }
        Err(invalid("WebDAV 目录层级过深"))
    }

    fn put(&self, bytes: &[u8]) -> LoomResult<()> {
        let upload = || {
            self.request(Method::PUT, self.file.clone())
                .header(CONTENT_TYPE, "application/json")
                .body(bytes.to_vec())
                .send()
                .map_err(network_error)
        };
        let status = upload()?.status();
        if matches!(status, StatusCode::CONFLICT | StatusCode::NOT_FOUND) {
            self.make_collection(&self.directory)?;
            return ensure_success(upload()?.status());
        }
        ensure_success(status)
    }

    fn get(&self) -> LoomResult<Vec<u8>> {
        let response = self
            .request(Method::GET, self.file.clone())
            .header("Cache-Control", "no-cache")
            .send()
            .map_err(network_error)?;
        ensure_success(response.status())?;
        let mut bytes = Vec::new();
        response
            .take(MAX_WIRE as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| invalid("WebDAV 下载中断或超时"))?;
        if bytes.len() > MAX_WIRE {
            return Err(invalid("WebDAV 同步包过大"));
        }
        Ok(bytes)
    }
}

fn network_error(error: reqwest::Error) -> LoomError {
    invalid(if error.is_timeout() {
        "WebDAV 连接或传输超时"
    } else {
        "无法连接 WebDAV，请检查地址和网络"
    })
}

fn ensure_success(status: StatusCode) -> LoomResult<()> {
    if status.is_success() {
        return Ok(());
    }
    Err(invalid(match status.as_u16() {
        401 | 403 => "WebDAV 拒绝访问，请检查账号密码与权限".into(),
        404 => "WebDAV 中未找到目录或同步文件".into(),
        423 => "WebDAV 同步文件被锁定，请稍后重试".into(),
        300..=399 => "WebDAV 返回重定向，请使用最终目录地址".into(),
        _ => format!("WebDAV 返回 HTTP {}", status.as_u16()),
    }))
}

pub fn test_connection(ctx: &LoomContext) -> LoomResult<String> {
    let conn = Connection::open(ctx)?;
    let response = conn.propfind(conn.directory.clone())?;
    if matches!(
        response.status(),
        StatusCode::METHOD_NOT_ALLOWED | StatusCode::NOT_IMPLEMENTED
    ) {
        let response = conn
            .request(Method::OPTIONS, conn.directory.clone())
            .send()
            .map_err(network_error)?;
        ensure_success(response.status())?;
        let dav = response.headers().contains_key("DAV")
            || response
                .headers()
                .get("Allow")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|methods| {
                    methods
                        .split(',')
                        .any(|method| method.trim().eq_ignore_ascii_case("PROPFIND"))
                });
        if !dav {
            return Err(invalid("此地址未声明 WebDAV 支持，请检查目录地址"));
        }
        return Ok("WebDAV 连接可用（OPTIONS）".into());
    }
    ensure_success(response.status())?;
    Ok("WebDAV 目录可访问（PROPFIND）".into())
}

#[derive(Debug, Serialize)]
pub struct PushResult {
    pub bytes: usize,
    pub encrypted: bool,
    pub included: Vec<&'static str>,
    pub excluded: Vec<&'static str>,
}

pub(crate) struct PreparedPush {
    conn: Connection,
    bundle: SyncBundle,
}

impl PreparedPush {
    pub(crate) fn capture(ctx: &LoomContext) -> LoomResult<Self> {
        let conn = Connection::open(ctx)?;
        let bundle = SyncBundle::capture(ctx, conn.config.strip_mcp_secrets)?;
        Ok(Self { conn, bundle })
    }

    pub(crate) fn send(self, passphrase: Option<&str>) -> LoomResult<PushResult> {
        let bytes =
            serde_json::to_vec(&self.bundle).map_err(|_| invalid("无法编码 WebDAV 同步包"))?;
        if bytes.len() > bundle::MAX_BYTES {
            return Err(invalid("WebDAV 同步包超过 16 MiB"));
        }
        let encrypted = self.conn.config.encrypt_enabled;
        let payload = if encrypted {
            crypto::seal(bytes, passphrase)?
        } else {
            bytes
        };
        self.conn.put(&payload)?;
        let mut excluded = vec![
            "Skills 实体文件",
            "备份",
            "本机同步状态",
            "WebDAV 配置",
            "本机自定义路径",
        ];
        if self.bundle.strip_mcp_secrets {
            excluded.push("MCP 环境变量和请求头的值");
        }
        Ok(PushResult {
            bytes: payload.len(),
            encrypted,
            included: vec!["规则", "MCP", "Agent 开关与同步模式", "外观偏好", "界面语言", "场景", "Skills 清单"],
            excluded,
        })
    }
}

pub fn push(ctx: &LoomContext, passphrase: Option<&str>) -> LoomResult<PushResult> {
    PreparedPush::capture(ctx)?.send(passphrase)
}

pub(crate) struct Download {
    bundle: SyncBundle,
    encrypted: bool,
}

impl Download {
    pub(crate) fn fetch(ctx: &LoomContext, passphrase: Option<&str>) -> LoomResult<Self> {
        let bytes = Connection::open(ctx)?.get()?;
        #[derive(Deserialize)]
        struct Format {
            format: String,
        }
        let format = serde_json::from_slice::<Format>(&bytes)
            .map_err(|_| invalid("远端不是有效的白名单同步包"))?
            .format;
        let encrypted = format == crypto::ENCRYPTED;
        let bytes = match format.as_str() {
            crypto::ENCRYPTED => {
                let envelope =
                    serde_json::from_slice(&bytes).map_err(|_| invalid("远端加密信封无效"))?;
                crypto::open(envelope, passphrase)?
            }
            bundle::PLAIN => bytes,
            _ => return Err(invalid("不支持此 WebDAV 同步包版本")),
        };
        if bytes.len() > bundle::MAX_BYTES {
            return Err(invalid("WebDAV 同步包超过 16 MiB"));
        }
        let bundle = serde_json::from_slice::<SyncBundle>(&bytes)
            .map_err(|_| invalid("远端同步包含无效字段或不在白名单内的数据"))?;
        bundle.validate()?;
        Ok(Self { bundle, encrypted })
    }

    pub(crate) fn preview(&self, ctx: &LoomContext) -> LoomResult<PullPreview> {
        self.bundle.preview(ctx, self.encrypted)
    }

    pub(crate) fn prepare(
        self,
        ctx: &LoomContext,
        auto_install: bool,
        fingerprint: Option<&str>,
    ) -> LoomResult<PreparedPull> {
        if let Some(expected) = fingerprint {
            if expected != self.preview(ctx)?.fingerprint {
                return Err(LoomError::Conflict(
                    "本机总库或远端同步包已更新，请重新拉取预览".into(),
                ));
            }
        }
        let pending = self.bundle.prepare_installs(ctx, auto_install);
        Ok(PreparedPull {
            bundle: self.bundle,
            pending,
            fingerprint: fingerprint.map(str::to_owned),
        })
    }
}

pub(crate) struct PreparedPull {
    bundle: SyncBundle,
    pending: Vec<(String, LoomResult<crate::skill_library::PreparedInstall>)>,
    fingerprint: Option<String>,
}

impl PreparedPull {
    pub(crate) fn apply(self, ctx: &LoomContext) -> LoomResult<PullResult> {
        if let Some(expected) = self.fingerprint {
            if expected != self.bundle.preview(ctx, false)?.fingerprint {
                return Err(LoomError::Conflict("本机总库已更新，请重新拉取预览".into()));
            }
        }
        self.bundle.apply(ctx, self.pending)
    }
}

pub fn pull_preview(ctx: &LoomContext, passphrase: Option<&str>) -> LoomResult<PullPreview> {
    Download::fetch(ctx, passphrase)?.preview(ctx)
}

pub fn pull_apply(
    ctx: &LoomContext,
    passphrase: Option<&str>,
    auto_install: bool,
    fingerprint: Option<&str>,
) -> LoomResult<PullResult> {
    Download::fetch(ctx, passphrase)?
        .prepare(ctx, auto_install, fingerprint)?
        .apply(ctx)
}
