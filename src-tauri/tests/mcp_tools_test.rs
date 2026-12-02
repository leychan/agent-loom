//! 离线验证 MCP 导入、握手、网络探测和进程回收。

mod common;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use agent_loom_lib::mcp_health::{
    check_all_mcp_health, check_mcp_health, probe_server, McpHealthStatus,
};
use agent_loom_lib::mcp_snippet::{import_mcp_servers, parse_mcp_snippet};
use agent_loom_lib::model::{AgentId, McpEntry, McpServer, McpTransport};
use agent_loom_lib::store;
use serde_json::{json, Value};
use tauri::async_runtime::block_on;

use common::Fixture;

#[test]
fn parses_four_common_snippet_formats_without_running_any_command() {
    let claude = parse_mcp_snippet(r#"{"mcpServers":{"local":{"command":"node","args":["app.js"],"env":{"TOKEN":"example"}},"api":{"serverUrl":"https://example.invalid/mcp"}}}"#).unwrap();
    assert_eq!(claude[0].name.as_deref(), Some("local"));
    assert_eq!(claude[0].server.env["TOKEN"], "example");
    assert_eq!(claude[1].server.transport, McpTransport::Http);

    let opencode = parse_mcp_snippet(r#"{"mcp":{"local":{"type":"local","command":["npx","-y","pkg"],"environment":{"MODE":"test"}},"remote":{"type":"remote","url":"https://example.invalid/mcp"}}}"#).unwrap();
    assert_eq!(opencode[0].server.command.as_deref(), Some("npx"));
    assert_eq!(opencode[0].server.args, ["-y", "pkg"]);
    assert_eq!(opencode[0].server.env["MODE"], "test");
    assert_eq!(opencode[1].server.transport, McpTransport::Http);

    let single =
        parse_mcp_snippet(r#"{"transport":"sse","url":"https://example.invalid/sse"}"#).unwrap();
    assert_eq!(single[0].name, None);
    assert_eq!(single[0].server.transport, McpTransport::Sse);

    for cli in ["claude", "codex"] {
        let command = parse_mcp_snippet(&format!(
            "{cli} mcp add demo -- npx -y '@pkg/mcp-server' \"two words\""
        ))
        .unwrap();
        assert_eq!(command[0].name.as_deref(), Some("demo"));
        assert_eq!(
            command[0].server.args,
            ["-y", "@pkg/mcp-server", "two words"]
        );
    }
    assert_eq!(
        parse_mcp_snippet("npx -y @pkg/mcp-server").unwrap()[0].name,
        None
    );
    assert!(parse_mcp_snippet("npx 'unfinished").is_err());
    assert!(parse_mcp_snippet(r#"{"url":"file:///invalid"}"#).is_err());
}

#[test]
fn confirmed_import_only_writes_library_and_keeps_existing_distribution() {
    let f = Fixture::new();
    let local = f.write_home(".claude.json", r#"{"userID":"untouched"}"#);
    let mut catalog = store::load_catalog(&f.ctx).unwrap();
    catalog.servers.insert(
        "existing".into(),
        McpEntry {
            server: McpServer {
                command: Some("old".into()),
                ..Default::default()
            },
            agents: [AgentId::Claude].into(),
        },
    );
    store::save_catalog(&f.ctx, &catalog).unwrap();
    let entries = BTreeMap::from([(
        "existing".into(),
        parse_mcp_snippet("npx -y pkg").unwrap().remove(0).server,
    )]);
    assert!(import_mcp_servers(&f.ctx, entries.clone(), false).is_err());
    import_mcp_servers(&f.ctx, entries, true).unwrap();
    let updated = store::load_catalog(&f.ctx).unwrap();
    assert_eq!(
        updated.servers["existing"].server.command.as_deref(),
        Some("npx")
    );
    assert_eq!(updated.servers["existing"].agents, [AgentId::Claude].into());
    assert_eq!(
        std::fs::read_to_string(local).unwrap(),
        r#"{"userID":"untouched"}"#
    );
}

#[cfg(unix)]
fn shell_server(f: &Fixture, script: &str) -> McpServer {
    let script = f.write_home("mock.sh", script);
    McpServer {
        command: Some("/bin/sh".into()),
        args: vec![script.to_string_lossy().into_owned()],
        env: BTreeMap::from([("FIXTURE_TOKEN".into(), "secret-fixture-value".into())]),
        ..Default::default()
    }
}

#[cfg(unix)]
fn assert_pid_reaped(f: &Fixture) {
    let pid: libc::pid_t = f.read_home("pid").trim().parse().unwrap();
    // SAFETY: signal 0 only checks whether this test's recorded PID still exists.
    assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ESRCH)
    );
}

#[cfg(unix)]
#[test]
fn stdio_checks_ndjson_and_content_length_then_reaps_process() {
    let f = Fixture::new();
    let server = shell_server(
        &f,
        r#"
        printf '%s\n' "$$" > pid
        IFS= read -r init || exit 1
        case "$init" in *initialize*2024-11-05*) ;; *) exit 2;; esac
        printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{}}'
        IFS= read -r notification || exit 3
        case "$notification" in *notifications/initialized*) ;; *) exit 4;; esac
        IFS= read -r call || exit 5
        case "$call" in *tools/list*) ;; *) exit 6;; esac
        body='{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"read"},{"name":"'"$FIXTURE_TOKEN"'"}]}}'
        length=$(printf '%s' "$body" | wc -c)
        printf 'Content-Length: %s\r\nContent-Type: application/json\r\n\r\n%s' "$length" "$body"
        while IFS= read -r unused; do :; done
    "#,
    );
    let mut catalog = store::load_catalog(&f.ctx).unwrap();
    catalog.servers.insert(
        "stdio".into(),
        McpEntry {
            server,
            ..Default::default()
        },
    );
    store::save_catalog(&f.ctx, &catalog).unwrap();
    let result = block_on(check_mcp_health(&f.ctx, "stdio")).unwrap();
    assert_eq!(result.status, McpHealthStatus::Ok, "{result:?}");
    assert_eq!(result.tool_count, Some(2));
    assert_eq!(result.tools, ["read", "•••"]);
    assert_pid_reaped(&f);
}

#[cfg(unix)]
#[test]
fn stdio_timeout_reaps_child_even_when_server_never_responds() {
    let f = Fixture::new();
    let server = shell_server(
        &f,
        r#"echo "$$" > pid; while IFS= read -r ignored; do sleep 30; done"#,
    );
    let started = Instant::now();
    let result = block_on(probe_server(
        f.home(),
        "hang",
        &server,
        Duration::from_millis(350),
    ));
    assert_eq!(result.status, McpHealthStatus::Error);
    assert!(result.message.unwrap().contains("超时"));
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_pid_reaped(&f);
}

#[test]
fn nonexistent_stdio_command_returns_clear_error_in_bulk_check() {
    let f = Fixture::new();
    let mut catalog = store::load_catalog(&f.ctx).unwrap();
    let command = f
        .home()
        .join("nonexistent-mcp")
        .to_string_lossy()
        .into_owned();
    catalog.servers.insert(
        "missing".into(),
        McpEntry {
            server: McpServer {
                command: Some(command),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    store::save_catalog(&f.ctx, &catalog).unwrap();
    let results = block_on(check_all_mcp_health(&f.ctx)).unwrap();
    assert_eq!(results[0].status, McpHealthStatus::Error);
    assert!(results[0].message.as_deref().unwrap().contains("找不到"));
}

fn read_http(stream: &mut TcpStream) -> (String, String, Vec<u8>) {
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut reader = BufReader::new(stream);
    let mut request = String::new();
    reader.read_line(&mut request).unwrap();
    let mut raw = String::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
            break;
        }
        raw.push_str(&line.to_ascii_lowercase());
    }
    let length = raw
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .map(|value| value.trim().parse().unwrap())
        .unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    (request, raw, body)
}

fn send_http(stream: &mut TcpStream, status: &str, kind: &str, headers: &str, body: &str) {
    write!(stream, "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}", body.len()).unwrap();
}

#[test]
fn http_checks_json_and_sse_responses_propagates_headers_and_counts_pages() {
    let f = Fixture::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let worker = std::thread::spawn(move || {
        for phase in 0..4 {
            let (mut stream, _) = listener.accept().unwrap();
            let (request, headers, bytes) = read_http(&mut stream);
            assert!(request.starts_with("POST /mcp"));
            assert!(headers.contains("x-test-token: token"));
            assert!(headers.contains("accept: application/json, text/event-stream"));
            let rpc: Value = serde_json::from_slice(&bytes).unwrap();
            if phase > 0 {
                assert!(headers.contains("mcp-session-id: fixture"));
            }
            match phase {
                0 => {
                    assert_eq!(rpc["method"], "initialize");
                    assert_eq!(rpc["params"]["protocolVersion"], "2024-11-05");
                    let body =
                        json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2024-11-05"}})
                            .to_string();
                    send_http(
                        &mut stream,
                        "200 OK",
                        "application/json",
                        "Mcp-Session-Id: fixture\r\n",
                        &body,
                    );
                }
                1 => {
                    assert_eq!(rpc["method"], "notifications/initialized");
                    send_http(&mut stream, "202 Accepted", "application/json", "", "");
                }
                phase => {
                    assert_eq!(rpc["method"], "tools/list");
                    let tools = (0..30)
                        .map(|i| json!({"name": format!("tool-{phase}-{i}")}))
                        .collect::<Vec<_>>();
                    let result = if phase == 2 {
                        json!({"tools":tools, "nextCursor":"cursor"})
                    } else {
                        assert_eq!(rpc["params"]["cursor"], "cursor");
                        json!({"tools":tools})
                    };
                    let reply = json!({"jsonrpc":"2.0","id":phase,"result":result});
                    send_http(
                        &mut stream,
                        "200 OK",
                        "text/event-stream",
                        "",
                        &format!("event: message\ndata: {reply}\n\n"),
                    );
                }
            }
        }
    });
    let server = McpServer {
        transport: McpTransport::Http,
        url: Some(url),
        headers: BTreeMap::from([("X-Test-Token".into(), "token".into())]),
        ..Default::default()
    };
    let result = block_on(probe_server(
        f.home(),
        "http",
        &server,
        Duration::from_secs(3),
    ));
    assert_eq!(result.status, McpHealthStatus::Ok, "{result:?}");
    assert_eq!(result.tool_count, Some(60));
    assert_eq!(result.tools.len(), 50);
    worker.join().unwrap();
}

#[test]
fn non_rpc_sse_endpoint_reports_connectivity_without_a_tool_count() {
    let f = Fixture::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/sse", listener.local_addr().unwrap());
    let worker = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        assert!(read_http(&mut stream).0.starts_with("POST "));
        send_http(&mut stream, "405 Method Not Allowed", "text/plain", "", "");
        let (mut stream, _) = listener.accept().unwrap();
        assert!(read_http(&mut stream).0.starts_with("GET "));
        send_http(
            &mut stream,
            "200 OK",
            "text/event-stream",
            "",
            "event: endpoint\ndata: /messages\n\n",
        );
    });
    let server = McpServer {
        transport: McpTransport::Sse,
        url: Some(url),
        ..Default::default()
    };
    let result = block_on(probe_server(
        f.home(),
        "sse",
        &server,
        Duration::from_secs(3),
    ));
    assert_eq!(result.status, McpHealthStatus::Ok, "{result:?}");
    assert_eq!(result.tool_count, None);
    assert!(result.message.unwrap().contains("连接可达"));
    worker.join().unwrap();
}
