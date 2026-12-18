//! 粘贴导入只将文本转换为配置，命令及参数按字面值保存。

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

use crate::error::{LoomError, LoomResult};
use crate::mcp_formats::{json_to_server, McpFormat};
use crate::model::{McpEntry, McpServer, McpTransport};
use crate::paths::LoomContext;
use crate::store;

#[derive(Debug, Serialize)]
pub struct ParsedMcpServer {
    pub name: Option<String>,
    pub server: McpServer,
}

fn validate_server(server: &McpServer) -> LoomResult<()> {
    if server.is_remote() {
        let valid = server
            .url
            .as_deref()
            .and_then(|url| reqwest::Url::parse(url).ok())
            .is_some_and(|url| matches!(url.scheme(), "http" | "https") && url.host().is_some());
        if !valid {
            return Err(LoomError::Invalid("远程 MCP 需要有效的 HTTP(S) URL".into()));
        }
    } else if server
        .command
        .as_deref()
        .map_or(true, |command| command.trim().is_empty())
    {
        return Err(LoomError::Invalid("本地 MCP 缺少 command".into()));
    }
    Ok(())
}

fn parse_server(
    format: McpFormat,
    name: Option<String>,
    mut value: Value,
) -> LoomResult<ParsedMcpServer> {
    if let Some(obj) = value.as_object_mut() {
        if !obj.contains_key("type") {
            if let Some(transport) = obj.get("transport").cloned() {
                obj.insert("type".to_owned(), transport);
            }
        }
    }
    let server = json_to_server(format, &value).ok_or_else(|| {
        LoomError::Invalid(format!(
            "{}缺少可识别的 MCP 配置",
            name.as_deref().unwrap_or("服务")
        ))
    })?;
    validate_server(&server)?;
    Ok(ParsedMcpServer { name, server })
}

fn parse_json(raw: &str) -> LoomResult<Vec<ParsedMcpServer>> {
    let value = crate::jsonc::parse(raw)
        .map_err(|e| LoomError::Invalid(format!("MCP JSON 解析失败：{e}")))?;
    let entries = if let Some(servers) = value.get("mcpServers") {
        Some((McpFormat::ClaudeJson, servers))
    } else {
        value
            .get("mcp")
            .map(|mcp| (McpFormat::OpencodeJsonc, mcp.get("servers").unwrap_or(mcp)))
    };
    let Some((format, entries)) = entries else {
        let name = value.get("name").and_then(Value::as_str).map(str::to_owned);
        return Ok(vec![parse_server(McpFormat::ClaudeJson, name, value)?]);
    };
    let entries = entries
        .as_object()
        .ok_or_else(|| LoomError::Invalid("MCP 清单必须是 JSON 对象".into()))?;
    let servers: Vec<_> = entries
        .iter()
        .filter(|(name, _)| format != McpFormat::OpencodeJsonc || *name != "timeout")
        .map(|(name, value)| parse_server(format, Some(name.clone()), value.clone()))
        .collect::<LoomResult<_>>()?;
    if servers.is_empty() {
        return Err(LoomError::Invalid("配置中没有 MCP 服务".into()));
    }
    Ok(servers)
}

pub fn parse_mcp_snippet(raw: &str) -> LoomResult<Vec<ParsedMcpServer>> {
    let raw = raw.trim().trim_start_matches('\u{feff}').trim();
    let raw = raw
        .strip_prefix("```")
        .and_then(|code| code.split_once('\n'))
        .and_then(|(_, code)| code.strip_suffix("```"))
        .unwrap_or(raw)
        .trim();
    if raw.starts_with('{') {
        return parse_json(raw);
    }
    let words =
        shlex::split(raw).ok_or_else(|| LoomError::Invalid("命令中的引号没有闭合".into()))?;
    let (name, cmd) = match words.as_slice() {
        [cli, mcp, add, name, rest @ ..]
            if matches!(cli.as_str(), "claude" | "codex") && mcp == "mcp" && add == "add" =>
        {
            (
                Some(name.clone()),
                rest.strip_prefix(&["--".to_owned()]).unwrap_or(rest),
            )
        }
        [cli, mcp, add]
            if matches!(cli.as_str(), "claude" | "codex") && mcp == "mcp" && add == "add" =>
        {
            return Err(LoomError::Invalid(
                "MCP 添加命令缺少服务名称和启动命令".into(),
            ));
        }
        _ => (None, words.as_slice()),
    };
    let (command, args) = cmd
        .split_first()
        .ok_or_else(|| LoomError::Invalid("没有可导入的 MCP 命令".into()))?;
    if command.starts_with('-')
        || cmd
            .iter()
            .any(|word| matches!(word.as_str(), "|" | "||" | "&&" | ";" | ">" | "<" | "&"))
    {
        return Err(LoomError::Invalid("请粘贴一条可直接执行的 MCP 命令".into()));
    }
    let server = McpServer {
        transport: McpTransport::Stdio,
        command: Some(command.clone()),
        args: args.to_vec(),
        ..Default::default()
    };
    validate_server(&server)?;
    Ok(vec![ParsedMcpServer { name, server }])
}

/// 一次写入已确认的条目。允许覆盖时保留原服务的分发矩阵。
pub fn import_mcp_servers(
    ctx: &LoomContext,
    servers: BTreeMap<String, McpServer>,
    overwrite: bool,
) -> LoomResult<()> {
    let mut catalog = store::load_catalog(ctx)?;
    merge_servers(&mut catalog, servers, overwrite)?;
    store::save_catalog(ctx, &catalog)
}

/// 预览和写入共用同一套校验与冲突处理。
pub(crate) fn merge_servers(
    catalog: &mut crate::model::McpCatalog,
    servers: BTreeMap<String, McpServer>,
    overwrite: bool,
) -> LoomResult<()> {
    for (name, server) in servers {
        if name.trim().is_empty() || name.trim() != name || name.chars().any(char::is_control) {
            return Err(LoomError::Invalid("请填写有效的 MCP 服务名称".into()));
        }
        validate_server(&server)?;
        match catalog.servers.entry(name) {
            std::collections::btree_map::Entry::Occupied(mut entry) if overwrite => {
                entry.get_mut().server = server
            }
            std::collections::btree_map::Entry::Occupied(entry) => {
                return Err(LoomError::Conflict(format!(
                    "已存在同名 MCP 服务：{}",
                    entry.key()
                )));
            }
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(McpEntry {
                    server,
                    ..Default::default()
                });
            }
        }
    }
    Ok(())
}
