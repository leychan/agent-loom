//! 规则合并：公共规则 + 各 Agent 专属补充 -> 最终写入 Agent 的规则文件内容。
//!
//! 合并规则（简单、可预期）：
//! - 有专属补充：`公共规则` + 空行 + 分隔标记注释 + 空行 + `专属补充`；
//! - 无专属补充：直接输出公共规则；
//! - 两者都为空：输出空字符串（同步时会跳过，避免把用户已有规则清空）。
//!
//! 分隔标记是 HTML 注释，Markdown 渲染时不可见；扫描导入时会据此只取"公共部分"。

use crate::model::AgentId;

/// 专属补充分隔标记前缀。
pub const OVERRIDE_MARKER_PREFIX: &str = "<!-- agent-loom:override";
const PROFILE_MARKER: &str = "<!-- agent-loom:profile -->";

/// 生成某个 Agent 的分隔标记行。
pub fn override_marker(agent: AgentId) -> String {
    format!(
        "{OVERRIDE_MARKER_PREFIX} {} -->\n<!-- 以下为 {} 专属补充（来源：~/.agent-loom/rules/overrides/{}.md） -->",
        agent.as_str(),
        agent.display_name(),
        agent.as_str()
    )
}

/// 合并公共规则与专属补充。
pub fn merge_rules(common: &str, override_text: Option<&str>, agent: AgentId) -> String {
    let common = common.trim_end();
    let ov = override_text.map(str::trim).filter(|s| !s.is_empty());
    match ov {
        None if common.trim().is_empty() => String::new(),
        None => format!("{common}\n"),
        Some(ov) if common.trim().is_empty() => format!("{}\n\n{ov}\n", override_marker(agent)),
        Some(ov) => format!("{common}\n\n{}\n\n{ov}\n", override_marker(agent)),
    }
}

/// 场景规则位于公共规则与 Agent 补充之间，标记用于反向导入时识别边界。
pub fn merge_profile_rules(common: &str, extra: Option<&str>, override_text: Option<&str>, agent: AgentId) -> String {
    let Some(extra) = extra.map(str::trim).filter(|rule| !rule.is_empty()) else {
        return merge_rules(common, override_text, agent);
    };
    let prefix = common.trim_end();
    let combined = if prefix.is_empty() {
        format!("{PROFILE_MARKER}\n\n{extra}")
    } else {
        format!("{prefix}\n\n{PROFILE_MARKER}\n\n{extra}")
    };
    merge_rules(&combined, override_text, agent)
}

/// 拆分已合并的规则文件：返回（公共部分，专属补充部分）。
///
/// 用于扫描导入：如果目标文件是本工具生成的，只把公共部分导入为 common.md。
pub fn split_merged(text: &str) -> (String, Option<String>) {
    match text.find(OVERRIDE_MARKER_PREFIX) {
        None => (without_profile(text), None),
        Some(pos) => {
            let common = without_profile(&text[..pos]).trim_end().to_string();
            // 跳过两行标记注释
            let rest = &text[pos..];
            let body: String = rest
                .lines()
                .skip_while(|l| l.trim_start().starts_with("<!--"))
                .collect::<Vec<_>>()
                .join("\n");
            let body = body.trim().to_string();
            let common = if common.is_empty() { common } else { format!("{common}\n") };
            (common, (!body.is_empty()).then_some(body))
        }
    }
}

fn without_profile(text: &str) -> String {
    match text.split_once(PROFILE_MARKER) {
        Some((common, _)) if common.trim().is_empty() => String::new(),
        Some((common, _)) => format!("{}\n", common.trim_end()),
        None => text.to_string(),
    }
}
