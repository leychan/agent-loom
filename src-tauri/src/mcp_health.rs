//! MCP 体检只执行协议握手与工具列表读取，所有 I/O 共用一次体检的时间上限。

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, CONTENT_TYPE};
use serde::Serialize;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::error::{LoomError, LoomResult};
use crate::model::{McpServer, McpTransport};
use crate::paths::LoomContext;
use crate::store;

const HEALTH_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_MESSAGE: usize = 1024 * 1024;
const MAX_TOOLS: usize = 50;
const PROTOCOL: &str = "2024-11-05";
type ProbeResult<T> = Result<T, String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum McpHealthStatus {
    Ok,
    Error,
}

#[derive(Debug, Serialize)]
pub struct McpHealth {
    pub name: String,
    pub status: McpHealthStatus,
    pub latency_ms: u64,
    pub tool_count: Option<usize>,
    pub tools: Vec<String>,
    pub message: Option<String>,
}

pub async fn check_mcp_health(ctx: &LoomContext, name: &str) -> LoomResult<McpHealth> {
    let catalog = store::load_catalog(ctx)?;
    let entry = catalog
        .servers
        .get(name)
        .ok_or_else(|| LoomError::NotFound(format!("MCP 服务 {name}")))?;
    Ok(probe_server(&ctx.agent_home, name, &entry.server, HEALTH_TIMEOUT).await)
}

pub async fn check_all_mcp_health(ctx: &LoomContext) -> LoomResult<Vec<McpHealth>> {
    let catalog = store::load_catalog(ctx)?;
    let mut pending = catalog.servers.into_iter();
    let mut tasks = tokio::task::JoinSet::new();
    let working_dir = ctx.agent_home.clone();
    let mut result = Vec::new();
    loop {
        // 大批量体检限制并发进程数，单个超时不会影响同批其他服务。
        while tasks.len() < 8 {
            let Some((name, entry)) = pending.next() else {
                break;
            };
            let working_dir = working_dir.clone();
            tasks.spawn(async move {
                probe_server(&working_dir, &name, &entry.server, HEALTH_TIMEOUT).await
            });
        }
        let Some(task) = tasks.join_next().await else {
            break;
        };
        result.push(task.map_err(|_| LoomError::Invalid("后台 MCP 体检任务异常".into()))?);
    }
    result.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(result)
}

#[derive(Default)]
struct ToolList {
    count: usize,
    names: Vec<String>,
}

pub async fn probe_server(
    cwd: &Path,
    name: &str,
    server: &McpServer,
    timeout: Duration,
) -> McpHealth {
    let started = Instant::now();
    let outcome = match server.transport {
        McpTransport::Stdio => stdio_probe(cwd, server, timeout).await.map(Some),
        McpTransport::Http | McpTransport::Sse => {
            tokio::time::timeout(timeout, http_probe(server, timeout))
                .await
                .unwrap_or_else(|_| Err("MCP 服务体检超时".into()))
        }
    };
    let (status, tool_count, tools, message) = match outcome {
        Ok(Some(list)) => (McpHealthStatus::Ok, Some(list.count), list.names, None),
        Ok(None) => (
            McpHealthStatus::Ok,
            None,
            vec![],
            Some("连接可达，未验证 MCP 握手与工具列表".into()),
        ),
        Err(error) => (McpHealthStatus::Error, None, vec![], Some(error)),
    };
    McpHealth {
        name: name.into(),
        status,
        latency_ms: started.elapsed().as_millis() as u64,
        tool_count,
        tools,
        message,
    }
}

fn initialize() -> Value {
    json!({"jsonrpc":"2.0", "id":1, "method":"initialize", "params":{
        "protocolVersion":PROTOCOL, "capabilities":{}, "clientInfo":{"name":"Agent Loom", "version":env!("CARGO_PKG_VERSION")}
    }})
}

fn initialized() -> Value {
    json!({"jsonrpc":"2.0", "method":"notifications/initialized"})
}
fn tools_list(id: u64, cursor: Option<&str>) -> Value {
    let params = cursor.map_or_else(|| json!({}), |cursor| json!({"cursor": cursor}));
    json!({"jsonrpc":"2.0", "id":id, "method":"tools/list", "params":params})
}

fn matching_response(value: Value, id: u64) -> Option<ProbeResult<Value>> {
    if value.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
        || value.get("id").and_then(Value::as_u64) != Some(id)
    {
        return None;
    }
    Some(value.get("result").cloned().ok_or_else(|| {
        format!(
            "MCP 服务拒绝{}请求",
            if id == 1 {
                "初始化"
            } else {
                "读取工具列表"
            }
        )
    }))
}

fn append_tools(
    list: &mut ToolList,
    value: Value,
    server: &McpServer,
) -> ProbeResult<Option<String>> {
    let tools = value
        .get("tools")
        .and_then(Value::as_array)
        .ok_or("MCP 工具列表格式无效")?;
    list.count += tools.len();
    list.names.extend(
        tools
            .iter()
            .filter_map(|tool| tool.get("name").and_then(Value::as_str))
            .take(MAX_TOOLS - list.names.len())
            .map(|name| {
                // stdout 工具名也可能包含用户配置的数据。错误诊断始终不回显响应体或 stderr。
                let mut name = name.to_owned();
                for secret in server
                    .env
                    .values()
                    .chain(server.headers.values())
                    .filter(|value| !value.is_empty())
                {
                    name = name.replace(secret, "•••");
                }
                name.chars().filter(|c| !c.is_control()).take(256).collect()
            }),
    );
    Ok(value
        .get("nextCursor")
        .and_then(Value::as_str)
        .filter(|cursor| !cursor.is_empty())
        .map(str::to_owned))
}

async fn stdio_probe(cwd: &Path, server: &McpServer, timeout: Duration) -> ProbeResult<ToolList> {
    let program = server
        .command
        .as_deref()
        .filter(|value| !value.is_empty())
        .ok_or("缺少 MCP 启动命令")?;
    let mut command = Command::new(program);
    command
        .args(&server.args)
        .envs(&server.env)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command.spawn().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            "找不到 MCP 启动命令".into()
        } else {
            "无法启动 MCP 进程，请检查命令、权限和工作目录".to_owned()
        }
    })?;
    let outcome = tokio::time::timeout(timeout, stdio_exchange(&mut child, server))
        .await
        .unwrap_or_else(|_| Err("MCP 进程体检超时".into()));
    // 成功、协议错误与超时走同一回收路径。Unix 也清理 npx 等包装器留在同组的进程。
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        // SAFETY: 子进程在独立的进程组，负 PID 只向该组发送信号。
        unsafe {
            libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
        }
    }
    let _ = child.start_kill();
    let status = child
        .wait()
        .await
        .map_err(|_| "无法回收 MCP 体检进程".to_owned())?;
    outcome.map_err(|error| match status.code() {
        Some(code) if code != 0 => format!("{error}（进程退出码 {code}）"),
        _ => error,
    })
}

async fn stdio_exchange(child: &mut Child, server: &McpServer) -> ProbeResult<ToolList> {
    let mut stdin = child.stdin.take().ok_or("无法打开 MCP 标准输入")?;
    let mut output = BufReader::new(child.stdout.take().ok_or("无法打开 MCP 标准输出")?);
    send_stdio(&mut stdin, initialize()).await?;
    read_stdio(&mut output, 1).await?;
    send_stdio(&mut stdin, initialized()).await?;
    let mut list = ToolList::default();
    let mut cursor = None;
    let mut seen = BTreeSet::new();
    for id in 2..=128 {
        send_stdio(&mut stdin, tools_list(id, cursor.as_deref())).await?;
        cursor = append_tools(&mut list, read_stdio(&mut output, id).await?, server)?;
        let Some(next) = cursor.as_ref() else {
            return Ok(list);
        };
        if !seen.insert(next.clone()) {
            break;
        }
    }
    Err("MCP 工具列表分页异常".into())
}

async fn send_stdio(output: &mut ChildStdin, message: Value) -> ProbeResult<()> {
    let mut bytes = message.to_string().into_bytes();
    bytes.push(b'\n');
    output
        .write_all(&bytes)
        .await
        .map_err(|_| "写入 MCP 进程失败，进程可能已退出".into())
}

async fn read_line<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    limit: usize,
) -> ProbeResult<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .take((limit + 1) as u64)
        .read_until(b'\n', &mut bytes)
        .await
        .map_err(|_| "读取 MCP 进程响应失败")?;
    if bytes.len() > limit {
        return Err("MCP 响应超过大小限制".into());
    }
    Ok(bytes)
}

async fn read_stdio(reader: &mut BufReader<ChildStdout>, id: u64) -> ProbeResult<Value> {
    for _ in 0..128 {
        let mut line = read_line(reader, MAX_MESSAGE).await?;
        if line.is_empty() {
            return Err("MCP 进程提前退出或关闭了标准输出".into());
        }
        if let Some((key, value)) = std::str::from_utf8(&line)
            .ok()
            .and_then(|line| line.split_once(':'))
        {
            if key.eq_ignore_ascii_case("Content-Length") {
                let length = value
                    .trim()
                    .parse::<usize>()
                    .ok()
                    .filter(|size| *size > 0 && *size <= MAX_MESSAGE)
                    .ok_or("MCP Content-Length 无效")?;
                // 兼容带 Content-Length 的服务，读到空行后再精确读取正文。
                for _ in 0..16 {
                    let header = read_line(reader, 8192).await?;
                    if header == b"\r\n" || header == b"\n" {
                        break;
                    }
                    if header.is_empty() {
                        return Err("MCP 响应头不完整".into());
                    }
                }
                line.resize(length, 0);
                reader
                    .read_exact(&mut line)
                    .await
                    .map_err(|_| "MCP 响应正文不完整")?;
            }
        }
        if let Ok(value) = serde_json::from_slice(&line) {
            if let Some(result) = matching_response(value, id) {
                return result;
            }
        }
    }
    Err("MCP 进程未返回所需的协议响应".into())
}

async fn http_probe(server: &McpServer, timeout: Duration) -> ProbeResult<Option<ToolList>> {
    let url = server
        .url
        .as_deref()
        .and_then(|url| reqwest::Url::parse(url).ok())
        .filter(|url| matches!(url.scheme(), "http" | "https") && url.host().is_some())
        .ok_or("缺少有效的 MCP 会话地址")?;
    let mut headers = HeaderMap::new();
    for (name, value) in &server.headers {
        let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| "MCP 请求头名称无效")?;
        let value = HeaderValue::from_str(value).map_err(|_| "MCP 请求头格式无效")?;
        headers.insert(name, value);
    }
    headers.insert(
        ACCEPT,
        HeaderValue::from_static("application/json, text/event-stream"),
    );
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut builder = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none());
    if matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost")) {
        builder = builder.no_proxy();
    }
    let client = builder.build().map_err(|_| "无法初始化 MCP HTTP 客户端")?;
    // 为不支持 POST 握手的 HTTP/SSE 端点保留一次轻量 GET 的预算。
    let init = tokio::time::timeout(timeout / 2, async {
        let Ok(response) = post(&client, &url, &headers, initialize()).await else {
            return Ok(None);
        };
        if matches!(response.status().as_u16(), 401 | 403) {
            return Err(format!(
                "MCP 端点拒绝访问（HTTP {}）",
                response.status().as_u16()
            ));
        }
        if !response.status().is_success() {
            return Ok(None);
        }
        let session = response.headers().get("mcp-session-id").cloned();
        Ok(http_rpc_response(response, 1)
            .await?
            .map(|value| (value, session)))
    })
    .await;
    let (init, session) = match init {
        Ok(Err(error)) => return Err(error),
        Ok(Ok(Some(value))) => value,
        _ => {
            let response = client
                .get(url)
                .headers(headers)
                .send()
                .await
                .map_err(|_| "无法连接 MCP 端点")?;
            return if response.status().is_success() {
                Ok(None)
            } else {
                Err(format!(
                    "MCP 端点连通性探测失败（HTTP {}）",
                    response.status().as_u16()
                ))
            };
        }
    };
    let init = init?;
    let version = init
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or(PROTOCOL);
    headers.insert(
        "mcp-protocol-version",
        HeaderValue::from_str(version).map_err(|_| "MCP 协议版本无效")?,
    );
    if let Some(session) = session {
        headers.insert("mcp-session-id", session);
    }
    post(&client, &url, &headers, initialized()).await?;
    let mut list = ToolList::default();
    let mut cursor = None;
    let mut seen = BTreeSet::new();
    for id in 2..=128 {
        let response = post(&client, &url, &headers, tools_list(id, cursor.as_deref())).await?;
        if !response.status().is_success() {
            return Err(format!(
                "读取 MCP 工具列表失败（HTTP {}）",
                response.status().as_u16()
            ));
        }
        let value = http_rpc_response(response, id)
            .await?
            .ok_or("MCP 端点未返回工具列表")??;
        cursor = append_tools(&mut list, value, server)?;
        let Some(next) = cursor.as_ref() else {
            return Ok(Some(list));
        };
        if !seen.insert(next.clone()) {
            break;
        }
    }
    Err("MCP 工具列表分页异常".into())
}

async fn post(
    client: &reqwest::Client,
    url: &reqwest::Url,
    headers: &HeaderMap,
    value: Value,
) -> ProbeResult<reqwest::Response> {
    client
        .post(url.clone())
        .headers(headers.clone())
        .header(CONTENT_TYPE, "application/json")
        .body(value.to_string())
        .send()
        .await
        .map_err(|_| "无法连接 MCP 端点".into())
}

/// SSE 端点保持流打开时，在收到匹配 ID 的事件后立刻返回。
async fn http_rpc_response(
    mut response: reqwest::Response,
    id: u64,
) -> ProbeResult<Option<ProbeResult<Value>>> {
    let sse = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|content| content.starts_with("text/event-stream"));
    let mut bytes = Vec::new();
    let mut event = String::new();
    let mut total = 0;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "读取 MCP HTTP 响应失败")?
    {
        total += chunk.len();
        if total > MAX_MESSAGE {
            return Err("MCP 响应超过大小限制".into());
        }
        bytes.extend_from_slice(&chunk);
        if sse {
            let mut used = 0;
            while let Some(end) = bytes[used..].iter().position(|byte| *byte == b'\n') {
                let line = String::from_utf8_lossy(&bytes[used..used + end]);
                let line = line.trim_end_matches('\r');
                used += end + 1;
                if line.is_empty() {
                    if let Ok(value) = serde_json::from_str(&event) {
                        if let Some(result) = matching_response(value, id) {
                            return Ok(Some(result));
                        }
                    }
                    event.clear();
                } else if let Some(data) = line.strip_prefix("data:") {
                    event.push_str(data.trim_start());
                    event.push('\n');
                }
            }
            bytes.drain(..used);
        }
    }
    let value = if sse {
        serde_json::from_str(&event).ok()
    } else {
        serde_json::from_slice(&bytes).ok()
    };
    Ok(value.and_then(|value| matching_response(value, id)))
}
