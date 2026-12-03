//! JSON / JSONC 无损局部编辑测试。

use agent_loom_lib::jsonc::{parse, remove_path, set_path};
use serde_json::json;

const JSONC: &str = r#"{
  // 顶部注释：必须保留
  "$schema": "https://opencode.ai/config.json",
  "theme": "dark", /* 行内块注释 */
  "mcp": {
    "servers": {
      // 用户自己的服务
      "mine": { "type": "local", "command": ["mine"] },
    },
  },
}
"#;

#[test]
fn parse_supports_comments_and_trailing_commas() {
    let v = parse(JSONC).unwrap();
    assert_eq!(v["theme"], "dark");
    assert_eq!(v["mcp"]["servers"]["mine"]["command"][0], "mine");
    assert_eq!(parse("").unwrap(), json!({}));
}

#[test]
fn insert_new_key_preserves_comments_and_other_fields() {
    let out = set_path(
        JSONC,
        &["mcp", "servers", "loom"],
        &json!({"type": "local", "command": ["npx", "-y", "x"]}),
    )
    .unwrap();
    assert!(out.contains("// 顶部注释：必须保留"));
    assert!(out.contains("/* 行内块注释 */"));
    assert!(out.contains("// 用户自己的服务"));
    assert!(out.contains(r#""mine": { "type": "local", "command": ["mine"] },"#), "未托管条目逐字保留");
    let v = parse(&out).unwrap();
    assert_eq!(v["mcp"]["servers"]["loom"]["command"][1], "-y");
    assert_eq!(v["$schema"], "https://opencode.ai/config.json");
}

#[test]
fn replace_existing_value_only_touches_that_span() {
    let src = "{\n  \"a\": 1,\n  \"mcpServers\": {\n    \"x\": {\"command\": \"old\"}\n  },\n  \"z\": [1, 2,   3]\n}\n";
    let out = set_path(src, &["mcpServers", "x"], &json!({"command": "new"})).unwrap();
    assert!(out.starts_with("{\n  \"a\": 1,\n  \"mcpServers\": {\n    \"x\": "));
    assert!(out.ends_with("\n  },\n  \"z\": [1, 2,   3]\n}\n"), "其余部分逐字节不变：{out}");
    assert_eq!(parse(&out).unwrap()["mcpServers"]["x"]["command"], "new");
}

#[test]
fn semantically_equal_value_keeps_text_untouched() {
    let src = "{ \"mcpServers\": { \"x\": {\"command\":\"a\",   \"args\":[\"1\"]} } }";
    let out = set_path(src, &["mcpServers", "x"], &json!({"command": "a", "args": ["1"]})).unwrap();
    assert_eq!(out, src);
}

#[test]
fn create_missing_parents_and_empty_file() {
    let out = set_path("", &["mcpServers", "a"], &json!({"command": "c"})).unwrap();
    assert_eq!(parse(&out).unwrap(), json!({"mcpServers": {"a": {"command": "c"}}}));

    let out = set_path("{\n  \"security\": {}\n}\n", &["mcpServers", "a"], &json!({"command": "c"})).unwrap();
    let v = parse(&out).unwrap();
    assert_eq!(v["security"], json!({}));
    assert_eq!(v["mcpServers"]["a"]["command"], "c");
    assert!(out.contains("\n  \"mcpServers\": {\n    \"a\": {\n      \"command\": \"c\"\n    }\n  }"), "缩进应沿用文件风格：{out}");
}

#[test]
fn detects_tab_indent() {
    let src = "{\n\t\"a\": 1\n}\n";
    let out = set_path(src, &["b"], &json!({"k": "v"})).unwrap();
    assert!(out.contains("\n\t\"b\": {\n\t\t\"k\": \"v\"\n\t}"), "{out}");
}

#[test]
fn remove_first_middle_last_and_only() {
    let src = "{\n  \"m\": {\n    \"a\": 1,\n    \"b\": 2,\n    \"c\": 3\n  },\n  \"keep\": true\n}\n";
    let no_b = remove_path(src, &["m", "b"]).unwrap();
    assert_eq!(no_b, "{\n  \"m\": {\n    \"a\": 1,\n    \"c\": 3\n  },\n  \"keep\": true\n}\n");
    let no_a = remove_path(src, &["m", "a"]).unwrap();
    assert_eq!(no_a, "{\n  \"m\": {\n    \"b\": 2,\n    \"c\": 3\n  },\n  \"keep\": true\n}\n");
    let no_c = remove_path(src, &["m", "c"]).unwrap();
    assert_eq!(no_c, "{\n  \"m\": {\n    \"a\": 1,\n    \"b\": 2\n  },\n  \"keep\": true\n}\n");

    let only = "{\n  \"m\": {\n    \"a\": 1\n  }\n}\n";
    let out = remove_path(only, &["m", "a"]).unwrap();
    assert_eq!(parse(&out).unwrap(), json!({"m": {}}));

    // 不存在的键：原样返回
    assert_eq!(remove_path(src, &["m", "zzz"]).unwrap(), src);
}

#[test]
fn remove_with_trailing_comma_jsonc() {
    let out = remove_path(JSONC, &["mcp", "servers", "mine"]).unwrap();
    let v = parse(&out).unwrap();
    assert_eq!(v["mcp"]["servers"], json!({}));
    assert!(out.contains("// 顶部注释：必须保留"));
}

#[test]
fn removing_last_field_preserves_the_previous_fields_comment() {
    let source = "{\n  \"disabled\": true, // 本机设置\n  \"url\": \"https://test.invalid/mcp\"\n}";
    let updated = remove_path(source, &["url"]).unwrap();
    assert_eq!(parse(&updated).unwrap(), json!({"disabled": true}));
    assert!(updated.contains("\"disabled\": true // 本机设置"));
}

#[test]
fn claude_json_other_top_level_fields_preserved_byte_for_byte() {
    // 模拟 ~/.claude.json：大量其他顶层字段
    let src = r#"{
  "numStartups": 42,
  "projects": {
    "/home/u/p": {
      "allowedTools": [],
      "history": [{"display": "你好"}]
    }
  },
  "mcpServers": {
    "external": {
      "type": "stdio",
      "command": "ext",
      "args": []
    }
  },
  "userID": "abc"
}"#;
    let out = set_path(src, &["mcpServers", "loom"], &json!({"type": "stdio", "command": "npx", "args": ["-y", "pkg"]})).unwrap();
    let head = &src[..src.find("\"mcpServers\"").unwrap()];
    assert!(out.starts_with(head));
    assert!(out.ends_with("  },\n  \"userID\": \"abc\"\n}"));
    assert!(out.contains("\"external\": {\n      \"type\": \"stdio\",\n      \"command\": \"ext\",\n      \"args\": []\n    },\n    \"loom\": {"));
}
