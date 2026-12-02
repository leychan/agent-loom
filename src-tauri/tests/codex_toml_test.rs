//! Codex `config.toml` 无损编辑测试：保留注释、键顺序与其他 section。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use agent_loom_lib::mcp_formats::{apply_servers, read_servers, McpFormat};
use agent_loom_lib::model::{McpServer, McpTransport};

const CONFIG: &str = r#"# Codex 全局配置（顶部注释必须保留）
model = "gpt-5.5" # 行尾注释
approval_policy = "on-request"

[projects."/home/u/work"]
trust_level = "trusted"

# 已有的 MCP 服务
[mcp_servers.keep_me]
command = "keep" # 我的注释
args = ["--x"]
startup_timeout_sec = 30

[mcp_servers.update_me]
command = "old-cmd"
args = ["a"]
enabled = false
tool_timeout_sec = 12.5

[mcp_servers.update_me.env]
OLD_KEY = "1"

[mcp_servers.remove_me]
command = "bye"

[plugins.my-plugin]
enabled = true

[hooks.pre_tool]
command = "echo hi"
"#;

fn stdio(cmd: &str, args: &[&str], env: &[(&str, &str)]) -> McpServer {
    McpServer {
        transport: McpTransport::Stdio,
        command: Some(cmd.into()),
        args: args.iter().map(|s| s.to_string()).collect(),
        env: env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        ..Default::default()
    }
}

#[test]
fn codex_toml_lossless_update() {
    let p = Path::new("config.toml");
    let mut desired = BTreeMap::new();
    desired.insert("keep_me".to_string(), stdio("keep", &["--x"], &[]));
    desired.insert("update_me".to_string(), stdio("new-cmd", &["a", "b"], &[("NEW_KEY", "2")]));
    desired.insert(
        "remote".to_string(),
        McpServer {
            transport: McpTransport::Http,
            url: Some("https://mcp.example.com/mcp".into()),
            headers: [("X-Team".to_string(), "loom".to_string())].into(),
            ..Default::default()
        },
    );
    let remove: BTreeSet<String> = ["remove_me".to_string(), "update_me".to_string()].into();

    let out = apply_servers(McpFormat::CodexToml, CONFIG, p, &desired, &remove).unwrap();

    // 1. 注释全部保留
    for c in ["# Codex 全局配置（顶部注释必须保留）", "# 行尾注释", "# 已有的 MCP 服务", "# 我的注释"] {
        assert!(out.contains(c), "注释丢失：{c}\n{out}");
    }
    // 2. 其他 section 原样保留
    assert!(out.contains("[projects.\"/home/u/work\"]\ntrust_level = \"trusted\"\n"));
    assert!(out.contains("[plugins.my-plugin]\nenabled = true\n"));
    assert!(out.contains("[hooks.pre_tool]\ncommand = \"echo hi\"\n"));
    // 3. 顶层键顺序不变
    let m = out.find("model = ").unwrap();
    let a = out.find("approval_policy").unwrap();
    let pj = out.find("[projects.").unwrap();
    assert!(m < a && a < pj);
    // 4. 语义未变化的条目逐字保留
    assert!(out.contains("[mcp_servers.keep_me]\ncommand = \"keep\" # 我的注释\nargs = [\"--x\"]\nstartup_timeout_sec = 30\n"));
    // 5. 更新条目：受管字段更新，私有字段（enabled / tool_timeout_sec）保留
    assert!(!out.contains("remove_me"), "托管且未分发的条目应被删除");
    let servers = read_servers(McpFormat::CodexToml, &out, p).unwrap();
    assert_eq!(servers["update_me"].command.as_deref(), Some("new-cmd"));
    assert_eq!(servers["update_me"].args, vec!["a", "b"]);
    assert_eq!(servers["update_me"].env.get("NEW_KEY").map(String::as_str), Some("2"));
    assert!(!servers["update_me"].env.contains_key("OLD_KEY"));
    assert!(out.contains("enabled = false"));
    assert!(out.contains("tool_timeout_sec = 12.5"));
    // env 原为子表写法，更新后仍是子表
    assert!(out.contains("[mcp_servers.update_me.env]\nNEW_KEY = \"2\""));
    // 6. 新增 http 服务
    assert_eq!(servers["remote"].url.as_deref(), Some("https://mcp.example.com/mcp"));
    assert_eq!(servers["remote"].headers["X-Team"], "loom");
    assert!(out.contains("[mcp_servers.remote]"));

    // 7. 再次应用相同期望：幂等，文本完全不变
    let again = apply_servers(McpFormat::CodexToml, &out, p, &desired, &remove).unwrap();
    assert_eq!(again, out);
}

#[test]
fn codex_toml_create_from_empty() {
    let p = Path::new("config.toml");
    let mut desired = BTreeMap::new();
    desired.insert("a".to_string(), stdio("npx", &["-y", "pkg"], &[("TOKEN", "x")]));
    let out = apply_servers(McpFormat::CodexToml, "", p, &desired, &BTreeSet::new()).unwrap();
    assert!(!out.contains("[mcp_servers]\n"), "隐式父表不应单独输出：{out}");
    assert!(out.contains("[mcp_servers.a]"));
    let s = read_servers(McpFormat::CodexToml, &out, p).unwrap();
    assert_eq!(s["a"], stdio("npx", &["-y", "pkg"], &[("TOKEN", "x")]));
}

#[test]
fn codex_toml_invalid_input_is_rejected() {
    let p = Path::new("config.toml");
    let err = apply_servers(McpFormat::CodexToml, "this is = = not toml", p, &BTreeMap::new(), &BTreeSet::new());
    assert!(err.is_err());
}
