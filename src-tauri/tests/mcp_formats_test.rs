//! 各 Agent MCP 格式映射测试（重点：OpenCode schema）。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use agent_loom_lib::jsonc::parse;
use agent_loom_lib::mcp_formats::{apply_servers, json_to_server, read_servers, roundtrip, server_to_json, McpFormat};
use agent_loom_lib::model::{McpServer, McpTransport};
use serde_json::json;

fn local() -> McpServer {
    McpServer {
        transport: McpTransport::Stdio,
        command: Some("npx".into()),
        args: vec!["-y".into(), "@scope/server".into()],
        env: [("API_TOKEN".to_string(), "dummy-value".to_string())].into(),
        ..Default::default()
    }
}

fn remote(t: McpTransport) -> McpServer {
    McpServer {
        transport: t,
        url: Some("https://example.com/mcp".into()),
        headers: [("Authorization".to_string(), "Bearer dummy".to_string())].into(),
        ..Default::default()
    }
}

#[test]
fn opencode_local_maps_to_command_array_and_environment() {
    let v = server_to_json(McpFormat::OpencodeJsonc, &local(), None);
    assert_eq!(
        v,
        json!({"type": "local", "command": ["npx", "-y", "@scope/server"], "environment": {"API_TOKEN": "dummy-value"}})
    );
    assert_eq!(json_to_server(McpFormat::OpencodeJsonc, &v).unwrap(), local());
}

#[test]
fn opencode_remote_maps_to_type_remote() {
    let v = server_to_json(McpFormat::OpencodeJsonc, &remote(McpTransport::Http), None);
    assert_eq!(v, json!({"type": "remote", "url": "https://example.com/mcp", "headers": {"Authorization": "Bearer dummy"}}));
    // sse 在 OpenCode 中同样表示为 remote，读回为 http
    let back = roundtrip(McpFormat::OpencodeJsonc, &remote(McpTransport::Sse));
    assert_eq!(back.transport, McpTransport::Http);
}

#[test]
fn opencode_preserves_private_fields_like_enabled_and_timeout() {
    let prev = json!({"type": "local", "command": ["old"], "enabled": false, "timeout": {"startup": 5000}});
    let v = server_to_json(McpFormat::OpencodeJsonc, &local(), Some(&prev));
    assert_eq!(v["enabled"], false);
    assert_eq!(v["timeout"]["startup"], 5000);
    assert_eq!(v["command"][0], "npx");
    // 键顺序：原有键保持原位
    let keys: Vec<&String> = v.as_object().unwrap().keys().collect();
    assert_eq!(keys[0], "type");
    assert_eq!(keys[1], "command");
}

#[test]
fn opencode_file_new_schema_mcp_servers() {
    let src = "{\n  \"$schema\": \"https://opencode.ai/config.json\",\n  // 主题\n  \"theme\": \"tokyonight\",\n  \"mcp\": {\n    \"servers\": {\n      \"mine\": {\n        \"type\": \"local\",\n        \"command\": [\"mine\"]\n      }\n    }\n  }\n}\n";
    let p = Path::new("opencode.jsonc");
    let mut desired = BTreeMap::new();
    desired.insert("loom".to_string(), local());
    let out = apply_servers(McpFormat::OpencodeJsonc, src, p, &desired, &BTreeSet::new()).unwrap();
    assert!(out.contains("// 主题"));
    let v = parse(&out).unwrap();
    assert_eq!(v["theme"], "tokyonight");
    assert_eq!(v["mcp"]["servers"]["mine"]["command"][0], "mine", "未托管服务保留");
    assert_eq!(v["mcp"]["servers"]["loom"]["type"], "local");
    let servers = read_servers(McpFormat::OpencodeJsonc, &out, p).unwrap();
    assert_eq!(servers.len(), 2);
}

#[test]
fn opencode_legacy_layout_is_respected() {
    // 旧版写法：mcp.<name> 直接放条目
    let src = "{\n  \"mcp\": {\n    \"old\": { \"type\": \"remote\", \"url\": \"https://a\", \"enabled\": true }\n  }\n}\n";
    let p = Path::new("opencode.json");
    let mut desired = BTreeMap::new();
    desired.insert("loom".to_string(), remote(McpTransport::Http));
    let out = apply_servers(McpFormat::OpencodeJsonc, src, p, &desired, &BTreeSet::new()).unwrap();
    let v = parse(&out).unwrap();
    assert!(v["mcp"].get("servers").is_none(), "旧版文件不应混入新结构");
    assert_eq!(v["mcp"]["loom"]["type"], "remote");
    let s = read_servers(McpFormat::OpencodeJsonc, &out, p).unwrap();
    assert_eq!(s["old"].url.as_deref(), Some("https://a"));
}

#[test]
fn opencode_empty_file_creates_new_schema() {
    let p = Path::new("opencode.jsonc");
    let mut desired = BTreeMap::new();
    desired.insert("a".to_string(), local());
    let out = apply_servers(McpFormat::OpencodeJsonc, "", p, &desired, &BTreeSet::new()).unwrap();
    assert_eq!(parse(&out).unwrap()["mcp"]["servers"]["a"]["command"][0], "npx");
}

#[test]
fn claude_format_mapping() {
    let v = server_to_json(McpFormat::ClaudeJson, &local(), None);
    assert_eq!(v["type"], "stdio");
    assert_eq!(v["command"], "npx");
    let v = server_to_json(McpFormat::ClaudeJson, &remote(McpTransport::Sse), None);
    assert_eq!(v["type"], "sse");
    assert_eq!(v["url"], "https://example.com/mcp");
    // 保留 alwaysLoad 等私有字段
    let prev = json!({"type": "stdio", "command": "x", "args": [], "alwaysLoad": true});
    let v = server_to_json(McpFormat::ClaudeJson, &local(), Some(&prev));
    assert_eq!(v["alwaysLoad"], true);
}

#[test]
fn gemini_format_uses_httpurl_for_http_and_url_for_sse() {
    let h = server_to_json(McpFormat::GeminiJson, &remote(McpTransport::Http), None);
    assert_eq!(h["httpUrl"], "https://example.com/mcp");
    assert!(h.get("url").is_none());
    let s = server_to_json(McpFormat::GeminiJson, &remote(McpTransport::Sse), None);
    assert_eq!(s["url"], "https://example.com/mcp");
    assert_eq!(json_to_server(McpFormat::GeminiJson, &s).unwrap().transport, McpTransport::Sse);
    // stdio -> http 切换时，旧的 command/args 被清理，trust 保留
    let prev = json!({"command": "x", "args": ["1"], "trust": true});
    let v = server_to_json(McpFormat::GeminiJson, &remote(McpTransport::Http), Some(&prev));
    assert!(v.get("command").is_none() && v.get("args").is_none());
    assert_eq!(v["trust"], true);
}

#[test]
fn gemini_settings_preserves_security_and_context() {
    let src = "{\n  \"security\": {\n    \"auth\": {\n      \"selectedType\": \"oauth-personal\"\n    }\n  },\n  \"context\": {\n    \"fileName\": [\"AGENTS.md\", \"GEMINI.md\"]\n  }\n}\n";
    let p = Path::new("settings.json");
    let mut desired = BTreeMap::new();
    desired.insert("a".to_string(), local());
    let out = apply_servers(McpFormat::GeminiJson, src, p, &desired, &BTreeSet::new()).unwrap();
    assert!(out.starts_with("{\n  \"security\": {\n    \"auth\": {\n      \"selectedType\": \"oauth-personal\"\n    }\n  },\n  \"context\": {\n    \"fileName\": [\"AGENTS.md\", \"GEMINI.md\"]\n  }"));
    assert_eq!(parse(&out).unwrap()["mcpServers"]["a"]["command"], "npx");
}

#[test]
fn antigravity_uses_serverurl_and_keeps_disabled() {
    let v = server_to_json(McpFormat::AntigravityJson, &remote(McpTransport::Http), None);
    assert_eq!(v["serverUrl"], "https://example.com/mcp");
    let prev = json!({"command": "x", "disabled": true, "alwaysLoad": true});
    let v = server_to_json(McpFormat::AntigravityJson, &local(), Some(&prev));
    assert_eq!(v["disabled"], true);
    assert_eq!(v["alwaysLoad"], true);
    assert_eq!(v["command"], "npx");
}

#[test]
fn json_remove_only_managed_names() {
    let src = "{\n  \"mcpServers\": {\n    \"ext\": {\"command\": \"e\"},\n    \"gone\": {\"command\": \"g\"}\n  }\n}\n";
    let p = Path::new("x.json");
    let remove: BTreeSet<String> = ["gone".to_string()].into();
    let out = apply_servers(McpFormat::ClaudeJson, src, p, &BTreeMap::new(), &remove).unwrap();
    let v = parse(&out).unwrap();
    assert!(v["mcpServers"].get("gone").is_none());
    assert_eq!(v["mcpServers"]["ext"]["command"], "e");
}
