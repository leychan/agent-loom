//! 规则合并测试。

use agent_loom_lib::model::AgentId;
use agent_loom_lib::rules::{merge_rules, split_merged, OVERRIDE_MARKER_PREFIX};

#[test]
fn merge_without_override_outputs_common_only() {
    let out = merge_rules("# 公共规则\n\n- 用中文回答\n\n\n", None, AgentId::Codex);
    assert_eq!(out, "# 公共规则\n\n- 用中文回答\n");
    assert!(!out.contains(OVERRIDE_MARKER_PREFIX));
}

#[test]
fn merge_with_override_concatenates_clearly() {
    let out = merge_rules("# 公共规则\n- A\n", Some("\n- Claude 专属：使用 TodoWrite\n"), AgentId::Claude);
    let common_pos = out.find("# 公共规则").unwrap();
    let marker_pos = out.find(OVERRIDE_MARKER_PREFIX).unwrap();
    let ov_pos = out.find("Claude 专属").unwrap();
    assert!(common_pos < marker_pos && marker_pos < ov_pos, "顺序应为 公共 -> 标记 -> 专属");
    assert!(out.contains("claude"), "标记中应包含 Agent ID");
    assert!(out.ends_with("使用 TodoWrite\n"));
}

#[test]
fn blank_override_is_ignored() {
    assert_eq!(merge_rules("X\n", Some("   \n"), AgentId::Gemini), "X\n");
}

#[test]
fn both_empty_gives_empty() {
    assert_eq!(merge_rules("  \n", None, AgentId::Opencode), "");
}

#[test]
fn override_only() {
    let out = merge_rules("", Some("仅专属"), AgentId::Antigravity);
    assert!(out.starts_with(OVERRIDE_MARKER_PREFIX));
    assert!(out.ends_with("仅专属\n"));
}

#[test]
fn split_merged_roundtrip() {
    let merged = merge_rules("# 公共\n- A\n", Some("- 专属 B"), AgentId::Claude);
    let (common, ov) = split_merged(&merged);
    assert_eq!(common, "# 公共\n- A\n");
    assert_eq!(ov.as_deref(), Some("- 专属 B"));

    let (plain, none) = split_merged("普通文件\n");
    assert_eq!(plain, "普通文件\n");
    assert!(none.is_none());
}
