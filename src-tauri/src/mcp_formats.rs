//! MCP 配置格式映射与无损写入。
//!
//! 每个 Agent 的 MCP 配置格式都不同，这里把它们与标准化的 [`McpServer`] 互相转换：
//!
//! | 格式 | 文件 | 容器节点 | stdio | http / sse |
//! |------|------|----------|-------|------------|
//! | Claude | `~/.claude.json` | `mcpServers` | `type:"stdio"`, command, args, env | `type:"http"/"sse"`, url, headers |
//! | Gemini | `~/.gemini/settings.json` | `mcpServers` | command, args, env | http→`httpUrl`；sse→`url`；headers |
//! | Antigravity | `~/.gemini/config/mcp_config.json` | `mcpServers` | command, args, env | `serverUrl`, headers |
//! | Cursor / Kiro | 用户级 MCP JSON | `mcpServers` | command, args, env | url, headers |
//! | Copilot / Cline | 用户级 MCP JSON | `mcpServers` | command, args, env | type, url, headers |
//! | Windsurf / Qwen | 用户级 MCP JSON | `mcpServers` | command, args, env | 分别复用 Antigravity / Gemini 格式 |
//! | OpenCode | `opencode.jsonc` | `mcp.servers`（旧版直接 `mcp`） | `type:"local"`, `command:[cmd,...args]`, `environment` | `type:"remote"`, url, headers |
//! | Codex | `~/.codex/config.toml` | `[mcp_servers.<name>]` | command, args, env | url, `http_headers` |
//!
//! 写入原则：
//! - 只改动本工具"托管"的服务条目，其它条目与其它字段原样保留；
//! - 更新已有条目时只替换"受管字段"，保留诸如 `alwaysLoad`、`disabled`、`trust`、
//!   `startup_timeout_sec`、`enabled` 等 Agent 私有字段；
//! - 语义未变化的条目不重写，避免产生无意义的 Diff。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use toml_edit::{DocumentMut, InlineTable, Item, Table, TableLike};

use crate::error::{LoomError, LoomResult};
use crate::{cordis, jsonc};
use crate::model::{McpServer, McpTransport};

/// MCP 配置文件格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpFormat {
    ClaudeJson,
    GeminiJson,
    AntigravityJson,
    UrlJson,
    CopilotJson,
    ClineJson,
    OpencodeJsonc,
    CodexToml,
    DeepseekYaml,
    ZcodeJson,
}

/// ZCode 默认使用嵌套节点，现有顶层格式仍在原位置读写。
fn zcode_container(root: &Value) -> &'static [&'static str] {
    if root.pointer("/mcp/servers").is_none() && root.get("mcpServers").is_some() {
        &["mcpServers"]
    } else {
        &["mcp", "servers"]
    }
}

/// 读取文件文本中的全部 MCP 服务。
pub fn read_servers(
    format: McpFormat,
    text: &str,
    path: &Path,
) -> LoomResult<BTreeMap<String, McpServer>> {
    match format {
        McpFormat::CodexToml => return read_codex(text, path),
        McpFormat::DeepseekYaml => return cordis::read_servers(text, path),
        _ => {}
    }
    let root = jsonc::parse(text).map_err(|e| LoomError::json(path, e))?;
    let mut out = BTreeMap::new();
    match format {
        McpFormat::OpencodeJsonc => {
            // 新版：mcp.servers.<name>
            if let Some(obj) = jsonc::get_path(&root, &["mcp", "servers"]).and_then(Value::as_object) {
                for (k, v) in obj {
                    if let Some(s) = json_to_server(format, v) {
                        out.insert(k.clone(), s);
                    }
                }
            }
            // 旧版（已弃用）：mcp.<name>
            if let Some(obj) = root.get("mcp").and_then(Value::as_object) {
                for (k, v) in obj {
                    if k == "servers" || k == "timeout" {
                        continue;
                    }
                    if let Some(s) = json_to_server(format, v) {
                        out.entry(k.clone()).or_insert(s);
                    }
                }
            }
        }
        _ => {
            let container = if format == McpFormat::ZcodeJson { zcode_container(&root) } else { &["mcpServers"] };
            if let Some(obj) = jsonc::get_path(&root, container).and_then(Value::as_object) {
                for (k, v) in obj {
                    if let Some(s) = json_to_server(format, v) {
                        out.insert(k.clone(), s);
                    }
                }
            }
        }
    }
    Ok(out)
}

/// 把期望的 MCP 服务写入文件文本（新增 / 更新 `desired`，删除 `remove`），返回新文本。
pub fn apply_servers(
    format: McpFormat,
    text: &str,
    path: &Path,
    desired: &BTreeMap<String, McpServer>,
    remove: &BTreeSet<String>,
) -> LoomResult<String> {
    match format {
        McpFormat::CodexToml => return apply_codex(text, path, desired, remove),
        McpFormat::DeepseekYaml => return cordis::apply_servers(text, path, desired, remove),
        _ => {}
    }
    let root = jsonc::parse(text).map_err(|e| LoomError::json(path, e))?;
    let container: Vec<&str> = match format {
        McpFormat::OpencodeJsonc if opencode_uses_legacy(&root) => vec!["mcp"],
        McpFormat::OpencodeJsonc => vec!["mcp", "servers"],
        McpFormat::ZcodeJson => zcode_container(&root).to_vec(),
        _ => vec!["mcpServers"],
    };
    let existing = jsonc::get_path(&root, &container).and_then(Value::as_object);

    let mut out = text.to_string();
    for name in remove {
        if desired.contains_key(name) {
            continue;
        }
        if existing.is_some_and(|m| m.contains_key(name)) {
            let mut p = container.clone();
            p.push(name);
            out = jsonc::remove_path(&out, &p).map_err(|e| LoomError::json(path, e))?;
        }
    }
    for (name, srv) in desired {
        let prev = existing.and_then(|m| m.get(name));
        let entry = server_to_json(format, srv, prev);
        let mut p = container.clone();
        p.push(name);
        if let (Some(before), Some(after)) = (prev.and_then(Value::as_object), entry.as_object()) {
            // 已有对象逐字段编辑，保留同一服务内私有设置的注释与格式。
            for key in before.keys().filter(|key| !after.contains_key(*key)) {
                p.push(key);
                out = jsonc::remove_path(&out, &p).map_err(|e| LoomError::json(path, e))?;
                p.pop();
            }
            for (key, value) in after.iter().filter(|(key, value)| before.get(*key) != Some(*value)) {
                p.push(key);
                out = jsonc::set_path(&out, &p, value).map_err(|e| LoomError::json(path, e))?;
                p.pop();
            }
        } else {
            out = jsonc::set_path(&out, &p, &entry).map_err(|e| LoomError::json(path, e))?;
        }
    }
    Ok(out)
}

/// 把标准化定义"写入再读出"一遍，得到该格式下可表达的等价定义。
///
/// 用于判断某个服务在 Agent 本地是否"已同步"（不同格式表达能力不同，
/// 例如 Codex / OpenCode 不区分 http 与 sse）。
pub fn roundtrip(format: McpFormat, s: &McpServer) -> McpServer {
    match format {
        McpFormat::CodexToml => normalize_for_codex(s),
        McpFormat::DeepseekYaml => cordis::normalize(s),
        _ => json_to_server(format, &server_to_json(format, s, None)).unwrap_or_else(|| s.clone()),
    }
}

/// OpenCode 旧版写法检测：`mcp` 下直接放服务条目、且没有 `servers` 节点。
fn opencode_uses_legacy(root: &Value) -> bool {
    let Some(mcp) = root.get("mcp").and_then(Value::as_object) else {
        return false;
    };
    if mcp.contains_key("servers") {
        return false;
    }
    mcp.iter().any(|(k, v)| {
        k != "timeout"
            && v.as_object()
                .is_some_and(|o| o.contains_key("type") || o.contains_key("command") || o.contains_key("url"))
    })
}

// ---------------------------------------------------------------------------
// JSON 系格式
// ---------------------------------------------------------------------------

/// 各格式中由本工具管理的字段（更新时会被替换或删除），其它字段原样保留。
fn managed_json_keys(format: McpFormat) -> &'static [&'static str] {
    match format {
        McpFormat::ClaudeJson | McpFormat::ZcodeJson | McpFormat::UrlJson | McpFormat::CopilotJson | McpFormat::ClineJson => {
            &["type", "command", "args", "env", "url", "headers"]
        }
        McpFormat::GeminiJson => &["command", "args", "env", "url", "httpUrl", "headers"],
        McpFormat::AntigravityJson => &["command", "args", "env", "serverUrl", "url", "headers"],
        McpFormat::OpencodeJsonc => &["type", "command", "environment", "url", "headers"],
        McpFormat::CodexToml | McpFormat::DeepseekYaml => &[],
    }
}

fn str_map_json(m: &BTreeMap<String, String>) -> Value {
    Value::Object(m.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect())
}

fn str_vec_json(v: &[String]) -> Value {
    Value::Array(v.iter().cloned().map(Value::String).collect())
}

/// 标准化定义 -> Agent 私有 JSON 条目（保留 `prev` 中的非受管字段与键顺序）。
pub fn server_to_json(format: McpFormat, s: &McpServer, prev: Option<&Value>) -> Value {
    let mut fields: Vec<(&str, Value)> = Vec::new();
    let cmd = s.command.clone().unwrap_or_default();
    match format {
        McpFormat::ClaudeJson | McpFormat::ZcodeJson => {
            if s.is_remote() {
                let t = if s.transport == McpTransport::Sse { "sse" } else { "http" };
                fields.push(("type", t.into()));
                fields.push(("url", s.url.clone().unwrap_or_default().into()));
                if !s.headers.is_empty() {
                    fields.push(("headers", str_map_json(&s.headers)));
                }
            } else {
                fields.push(("type", "stdio".into()));
                fields.push(("command", cmd.into()));
                // args 为空时：原条目有 args 字段则保留空数组，否则不写，避免无意义 Diff
                let prev_has_args = prev.and_then(|p| p.get("args")).is_some();
                if !s.args.is_empty() || prev_has_args {
                    fields.push(("args", str_vec_json(&s.args)));
                }
                if !s.env.is_empty() {
                    fields.push(("env", str_map_json(&s.env)));
                }
            }
        }
        McpFormat::GeminiJson | McpFormat::AntigravityJson => {
            if s.is_remote() {
                let key = match (format, s.transport) {
                    (McpFormat::AntigravityJson, _) => "serverUrl",
                    (_, McpTransport::Http) => "httpUrl",
                    _ => "url",
                };
                fields.push((key, s.url.clone().unwrap_or_default().into()));
                if !s.headers.is_empty() {
                    fields.push(("headers", str_map_json(&s.headers)));
                }
            } else {
                fields.push(("command", cmd.into()));
                if !s.args.is_empty() {
                    fields.push(("args", str_vec_json(&s.args)));
                }
                if !s.env.is_empty() {
                    fields.push(("env", str_map_json(&s.env)));
                }
            }
        }
        McpFormat::UrlJson | McpFormat::CopilotJson | McpFormat::ClineJson => {
            if s.is_remote() {
                let transport = match (format, s.transport) {
                    (McpFormat::UrlJson, _) => None,
                    (_, McpTransport::Sse) => Some("sse"),
                    (McpFormat::ClineJson, _) => Some("streamableHttp"),
                    _ => Some("http"),
                };
                if let Some(transport) = transport {
                    fields.push(("type", transport.into()));
                }
                fields.push(("url", s.url.clone().unwrap_or_default().into()));
                if !s.headers.is_empty() {
                    fields.push(("headers", str_map_json(&s.headers)));
                }
            } else {
                if format == McpFormat::CopilotJson {
                    fields.push(("type", "local".into()));
                }
                fields.push(("command", cmd.into()));
                if !s.args.is_empty() || format == McpFormat::CopilotJson || prev.and_then(|p| p.get("args")).is_some() {
                    fields.push(("args", str_vec_json(&s.args)));
                }
                if !s.env.is_empty() || format == McpFormat::CopilotJson {
                    fields.push(("env", str_map_json(&s.env)));
                }
            }
            // Copilot 新服务默认开放该服务的工具，已有用户工具白名单保持原样。
            if format == McpFormat::CopilotJson && prev.and_then(|p| p.get("tools")).is_none() {
                fields.push(("tools", str_vec_json(&["*".into()])));
            }
        }
        McpFormat::OpencodeJsonc => {
            if s.is_remote() {
                fields.push(("type", "remote".into()));
                fields.push(("url", s.url.clone().unwrap_or_default().into()));
                if !s.headers.is_empty() {
                    fields.push(("headers", str_map_json(&s.headers)));
                }
            } else {
                // OpenCode 要求 command 为数组：[可执行文件, ...参数]
                let mut arr = vec![cmd];
                arr.extend(s.args.iter().cloned());
                fields.push(("type", "local".into()));
                fields.push(("command", str_vec_json(&arr)));
                if !s.env.is_empty() {
                    fields.push(("environment", str_map_json(&s.env)));
                }
            }
        }
        McpFormat::CodexToml | McpFormat::DeepseekYaml => {}
    }

    let mut map: Map<String, Value> = prev.and_then(Value::as_object).cloned().unwrap_or_default();
    // 删除不再需要的受管字段
    for k in managed_json_keys(format) {
        if !fields.iter().any(|(f, _)| f == k) {
            map.shift_remove(*k);
        }
    }
    // 写入受管字段（已存在的键保持原位置）
    for (k, v) in fields {
        map.insert(k.to_string(), v);
    }
    Value::Object(map)
}

fn json_str_map(v: Option<&Value>) -> BTreeMap<String, String> {
    v.and_then(Value::as_object)
        .map(|o| {
            o.iter()
                .map(|(k, v)| {
                    let s = v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
                    (k.clone(), s)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn json_str_vec(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())).collect())
        .unwrap_or_default()
}

/// Agent 私有 JSON 条目 -> 标准化定义；无法识别时返回 None。
pub fn json_to_server(format: McpFormat, v: &Value) -> Option<McpServer> {
    let o = v.as_object()?;
    let ty = o.get("type").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();

    let mut s = McpServer::default();
    // command：字符串或 OpenCode 风格数组
    match o.get("command") {
        Some(Value::String(c)) => {
            s.command = Some(c.clone());
            s.args = json_str_vec(o.get("args"));
        }
        Some(Value::Array(_)) => {
            let mut all = json_str_vec(o.get("command"));
            if !all.is_empty() {
                s.command = Some(all.remove(0));
            }
            all.extend(json_str_vec(o.get("args")));
            s.args = all;
        }
        _ => {}
    }
    s.env = json_str_map(o.get("env").or_else(|| o.get("environment")));
    s.headers = json_str_map(o.get("headers"));

    let http_url = o.get("httpUrl").and_then(Value::as_str);
    let server_url = o.get("serverUrl").and_then(Value::as_str);
    let url = o.get("url").and_then(Value::as_str);
    s.url = http_url.or(server_url).or(url).map(str::to_string);

    s.transport = match ty.as_str() {
        "sse" => McpTransport::Sse,
        "http" | "streamable-http" | "streamablehttp" | "streamable_http" | "remote" => McpTransport::Http,
        "stdio" | "local" => McpTransport::Stdio,
        _ => {
            if s.command.is_some() {
                McpTransport::Stdio
            } else if http_url.is_some() || server_url.is_some() {
                McpTransport::Http
            } else if url.is_some() {
                // Gemini / Qwen 和旧版 Cline 的裸 `url` 表示 SSE。
                if matches!(format, McpFormat::GeminiJson | McpFormat::ClineJson) {
                    McpTransport::Sse
                } else {
                    McpTransport::Http
                }
            } else {
                return None;
            }
        }
    };
    if s.transport != McpTransport::Stdio {
        s.command = None;
        s.args.clear();
        s.env.clear();
    } else {
        s.url = None;
        s.headers.clear();
    }
    Some(s)
}

// ---------------------------------------------------------------------------
// Codex TOML（toml_edit 无损编辑）
// ---------------------------------------------------------------------------

fn toml_str_vec(item: Option<&Item>) -> Vec<String> {
    item.and_then(Item::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

fn toml_str_map(item: Option<&Item>) -> BTreeMap<String, String> {
    item.and_then(Item::as_table_like)
        .map(|t| {
            t.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.to_string(), s.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

fn codex_entry_to_server(t: &dyn TableLike) -> McpServer {
    let url = t.get("url").and_then(Item::as_str).map(str::to_string);
    if url.is_some() {
        McpServer {
            transport: McpTransport::Http,
            url,
            headers: toml_str_map(t.get("http_headers")),
            ..Default::default()
        }
    } else {
        McpServer {
            transport: McpTransport::Stdio,
            command: t.get("command").and_then(Item::as_str).map(str::to_string),
            args: toml_str_vec(t.get("args")),
            env: toml_str_map(t.get("env")),
            ..Default::default()
        }
    }
}

fn read_codex(text: &str, path: &Path) -> LoomResult<BTreeMap<String, McpServer>> {
    let doc: DocumentMut = text.parse().map_err(|e| LoomError::toml(path, e))?;
    let mut out = BTreeMap::new();
    if let Some(servers) = doc.get("mcp_servers").and_then(Item::as_table_like) {
        for (name, item) in servers.iter() {
            if let Some(t) = item.as_table_like() {
                out.insert(name.to_string(), codex_entry_to_server(t));
            }
        }
    }
    Ok(out)
}

fn apply_codex(
    text: &str,
    path: &Path,
    desired: &BTreeMap<String, McpServer>,
    remove: &BTreeSet<String>,
) -> LoomResult<String> {
    let mut doc: DocumentMut = text.parse().map_err(|e| LoomError::toml(path, e))?;

    if let Some(servers) = doc.get_mut("mcp_servers").and_then(Item::as_table_like_mut) {
        for name in remove {
            if !desired.contains_key(name) {
                servers.remove(name);
            }
        }
    }

    if !desired.is_empty() {
        if doc.get("mcp_servers").is_none() {
            let mut t = Table::new();
            // 隐式表：不单独输出 `[mcp_servers]` 头，只输出 `[mcp_servers.<name>]`
            t.set_implicit(true);
            doc.insert("mcp_servers", Item::Table(t));
        }
        let servers = doc
            .get_mut("mcp_servers")
            .and_then(Item::as_table_mut)
            .ok_or_else(|| LoomError::toml(path, "`mcp_servers` 不是标准表格（暂不支持内联写法）"))?;
        for (name, srv) in desired {
            match servers.get_mut(name).and_then(Item::as_table_like_mut) {
                Some(entry) => {
                    // 语义一致则完全不动（保留原格式）
                    if codex_entry_to_server(&*entry) != normalize_for_codex(srv) {
                        update_codex_entry(entry, srv);
                    }
                }
                None => {
                    let mut t = Table::new();
                    update_codex_entry(&mut t, srv);
                    servers.insert(name, Item::Table(t));
                }
            }
        }
    }
    let out = doc.to_string();
    // 安全校验：结果必须可解析
    out.parse::<DocumentMut>()
        .map_err(|e| LoomError::toml(path, format!("内部错误：编辑后的 TOML 无法解析（{e}）")))?;
    Ok(out)
}

/// Codex 不区分 http / sse（统一为 url），比较前先归一化。
pub fn normalize_for_codex(s: &McpServer) -> McpServer {
    let mut s = s.clone();
    if s.transport == McpTransport::Sse {
        s.transport = McpTransport::Http;
    }
    if s.is_remote() {
        s.command = None;
        s.args.clear();
        s.env.clear();
    } else {
        s.url = None;
        s.headers.clear();
    }
    s
}

fn toml_array(v: &[String]) -> toml_edit::Value {
    let mut a = toml_edit::Array::new();
    for s in v {
        a.push(s.as_str());
    }
    toml_edit::Value::Array(a)
}

fn toml_inline_map(m: &BTreeMap<String, String>) -> toml_edit::Value {
    let mut t = InlineTable::new();
    for (k, v) in m {
        t.insert(k, v.as_str().into());
    }
    toml_edit::Value::InlineTable(t)
}

/// 只替换受管字段（command / args / env / url / http_headers），保留其它字段与注释。
fn update_codex_entry(t: &mut dyn TableLike, srv: &McpServer) {
    let s = normalize_for_codex(srv);

    // 字符串 / 数组字段：值不同才替换，并尽量保留原有行尾注释等装饰
    let set_value = |t: &mut dyn TableLike, key: &str, new: Option<toml_edit::Value>| match new {
        None => {
            t.remove(key);
        }
        Some(mut nv) => {
            if let Some(old) = t.get_mut(key).and_then(Item::as_value_mut) {
                if old.to_string().trim() == nv.to_string().trim() {
                    return;
                }
                *nv.decor_mut() = old.decor().clone();
                *old = nv;
            } else {
                t.insert(key, Item::Value(nv));
            }
        }
    };

    // 映射字段：若原来是 `[x.env]` 子表则原地清空重填，否则使用内联表
    let set_map = |t: &mut dyn TableLike, key: &str, m: &BTreeMap<String, String>| {
        if m.is_empty() {
            t.remove(key);
            return;
        }
        if toml_str_map(t.get(key)) == *m {
            return;
        }
        if let Some(tbl) = t.get_mut(key).and_then(Item::as_table_mut) {
            tbl.clear();
            for (k, v) in m {
                tbl.insert(k, toml_edit::value(v.as_str()));
            }
            return;
        }
        let nv = toml_inline_map(m);
        if let Some(old) = t.get_mut(key).and_then(Item::as_value_mut) {
            let decor = old.decor().clone();
            *old = nv;
            *old.decor_mut() = decor;
        } else {
            t.insert(key, Item::Value(nv));
        }
    };

    set_value(t, "command", s.command.as_deref().map(Into::into));
    set_value(t, "args", (!s.args.is_empty()).then(|| toml_array(&s.args)));
    set_map(t, "env", &s.env);
    set_value(t, "url", s.url.as_deref().map(Into::into));
    set_map(t, "http_headers", &s.headers);
}
