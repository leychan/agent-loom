//! JSON / JSONC 无损局部编辑器。
//!
//! 设计目标：在修改 `~/.claude.json`、`~/.gemini/settings.json`、`opencode.jsonc` 等文件中
//! **某一个键**（例如 `mcpServers.<name>`）时，文件其余部分（注释、缩进、键顺序、其他顶层字段）
//! 保持**逐字节不变**。
//!
//! 实现思路（不依赖第三方 JSONC 库）：
//! 1. 先把注释替换为等长空格（保持字节偏移不变），得到可扫描文本 `nc`；
//! 2. 再把尾随逗号也替换为空格，得到严格 JSON 文本，交给 `serde_json` 做语义解析；
//! 3. 用一个极简扫描器在 `nc` 上定位目标键的"值区间"，只替换 / 插入 / 删除这一小段原文；
//! 4. 输出前再次完整解析，确保结果仍是合法 JSON(C)，否则拒绝写入。

use serde_json::{Map, Value};

/// 解析 JSONC 文本（支持 `//`、`/* */` 注释与尾随逗号）。空文本视为 `{}`。
pub fn parse(text: &str) -> Result<Value, String> {
    if text.trim().is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    let strict = strip_trailing_commas(&strip_comments(text));
    serde_json::from_str(&strict).map_err(|e| e.to_string())
}

/// 读取某个路径上的值（例如 `["mcp", "servers"]`）。
pub fn get_path<'a>(root: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut cur = root;
    for k in path {
        cur = cur.as_object()?.get(*k)?;
    }
    Some(cur)
}

/// 设置 `path` 上的值；中间对象不存在时自动创建。
///
/// 若原值与新值语义相同，则原样返回文本（避免无意义的格式变动）。
pub fn set_path(text: &str, path: &[&str], value: &Value) -> Result<String, String> {
    if path.is_empty() {
        return Err("路径不能为空".into());
    }
    let parsed = parse(text)?;
    if get_path(&parsed, path) == Some(value) {
        return Ok(text.to_string());
    }

    // 空文件：先补一个根对象
    let base: String = if text.trim().is_empty() {
        "{}\n".to_string()
    } else {
        text.to_string()
    };
    let nc = strip_comments(&base);
    let sc = Scanner::new(&nc);
    let unit = detect_indent_unit(&base);

    let mut obj_open = sc.root_object()?;
    for (depth, key) in path.iter().enumerate() {
        let (members, close) = sc.object_members(obj_open)?;
        let is_last = depth == path.len() - 1;
        if let Some(m) = members.iter().find(|m| m.key == *key) {
            if is_last {
                // 替换已有值
                let indent = member_indent(&base, m.key_start, obj_open, &unit);
                let rendered = render_value(value, &unit, &indent);
                let out = splice(&base, m.value_start, m.value_end, &rendered);
                return validate(out);
            }
            if base.as_bytes()[m.value_start] != b'{' {
                return Err(format!("键 `{key}` 不是对象，无法继续写入子键"));
            }
            obj_open = m.value_start;
            continue;
        }

        // 键不存在：把剩余路径构造成嵌套对象，插入当前对象
        let mut nested = value.clone();
        for k in path[depth + 1..].iter().rev() {
            let mut m = Map::new();
            m.insert((*k).to_string(), nested);
            nested = Value::Object(m);
        }
        let out = insert_member(&base, &nc, obj_open, close, &members, key, &nested, &unit)?;
        return validate(out);
    }
    unreachable!()
}

/// 删除 `path` 上的键；不存在时原样返回。
pub fn remove_path(text: &str, path: &[&str]) -> Result<String, String> {
    if path.is_empty() || text.trim().is_empty() {
        return Ok(text.to_string());
    }
    let nc = strip_comments(text);
    let sc = Scanner::new(&nc);
    let mut obj_open = sc.root_object()?;
    for (depth, key) in path.iter().enumerate() {
        let (members, _close) = sc.object_members(obj_open)?;
        let Some(idx) = members.iter().position(|m| m.key == *key) else {
            return Ok(text.to_string());
        };
        let m = &members[idx];
        if depth < path.len() - 1 {
            if text.as_bytes()[m.value_start] != b'{' {
                return Ok(text.to_string());
            }
            obj_open = m.value_start;
            continue;
        }
        // 计算删除区间
        let (start, end) = if let Some(comma) = m.comma {
            // 有逗号（后面还有成员或尾随逗号）：删除整行 "key": value,
            let s = line_start_if_blank_before(text, m.key_start);
            let e = eat_rest_of_line_if_blank(text, comma + 1);
            (s, e)
        } else if idx > 0 {
            // 最后一个成员：连同前一个成员后的逗号一起删除
            let prev = &members[idx - 1];
            let comma = prev.comma.unwrap_or(prev.value_end);
            let gap = &text[comma + 1..m.key_start];
            // 若逗号之后有注释（如前一字段的行尾注释），删除键时保留它。
            if !gap.trim().is_empty() {
                let retained = gap.trim_end_matches([' ', '\t']);
                return validate(splice(text, comma, m.value_end, retained));
            }
            (comma, m.value_end)
        } else {
            // 唯一成员
            let s = line_start_if_blank_before(text, m.key_start);
            let e = eat_rest_of_line_if_blank(text, m.value_end);
            (s, e)
        };
        let out = splice(text, start, end, "");
        return validate(out);
    }
    Ok(text.to_string())
}

// ---------------------------------------------------------------------------
// 内部实现
// ---------------------------------------------------------------------------

/// 把注释替换为等长空格（保留换行），字节偏移保持不变。
pub fn strip_comments(text: &str) -> String {
    let b = text.as_bytes();
    let n = b.len();
    let mut out = b.to_vec();
    let mut i = 0;
    let mut in_str = false;
    while i < n {
        let c = b[i];
        if in_str {
            if c == b'\\' {
                i += 2;
                continue;
            }
            if c == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if c == b'"' {
            in_str = true;
            i += 1;
        } else if c == b'/' && i + 1 < n && b[i + 1] == b'/' {
            while i < n && b[i] != b'\n' {
                out[i] = b' ';
                i += 1;
            }
        } else if c == b'/' && i + 1 < n && b[i + 1] == b'*' {
            let start = i;
            i += 2;
            while i + 1 < n && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            let end = (i + 2).min(n);
            for k in out.iter_mut().take(end).skip(start) {
                if *k != b'\n' {
                    *k = b' ';
                }
            }
            i = end;
        } else {
            i += 1;
        }
    }
    // 注释区间内的多字节字符被整段替换为 ASCII 空格，结果仍是合法 UTF-8
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// 把尾随逗号（`,` 后紧跟 `}` / `]`）替换为空格。
fn strip_trailing_commas(nc: &str) -> String {
    let b = nc.as_bytes();
    let mut out = b.to_vec();
    let mut in_str = false;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if in_str {
            if c == b'\\' {
                i += 2;
                continue;
            }
            if c == b'"' {
                in_str = false;
            }
        } else if c == b'"' {
            in_str = true;
        } else if c == b',' {
            let mut j = i + 1;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < b.len() && (b[j] == b'}' || b[j] == b']') {
                out[i] = b' ';
            }
        }
        i += 1;
    }
    String::from_utf8(out).unwrap_or_default()
}

/// 对象中的一个成员在原文中的位置信息。
#[derive(Debug)]
struct Member {
    key: String,
    key_start: usize,
    value_start: usize,
    value_end: usize,
    /// 成员后的逗号位置（含尾随逗号）
    comma: Option<usize>,
}

/// 极简 JSON 扫描器：只负责定位，不负责构造值。
struct Scanner<'a> {
    text: &'a str,
    b: &'a [u8],
}

impl<'a> Scanner<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text,
            b: text.as_bytes(),
        }
    }

    fn skip_ws(&self, mut i: usize) -> usize {
        while i < self.b.len() && self.b[i].is_ascii_whitespace() {
            i += 1;
        }
        i
    }

    fn root_object(&self) -> Result<usize, String> {
        // 跳过 UTF-8 BOM
        let mut i = 0;
        if self.text.starts_with('\u{feff}') {
            i = 3;
        }
        let i = self.skip_ws(i);
        if i < self.b.len() && self.b[i] == b'{' {
            Ok(i)
        } else {
            Err("根节点不是 JSON 对象".into())
        }
    }

    fn skip_string(&self, i: usize) -> Result<usize, String> {
        let mut j = i + 1;
        while j < self.b.len() {
            match self.b[j] {
                b'\\' => j += 2,
                b'"' => return Ok(j + 1),
                _ => j += 1,
            }
        }
        Err("字符串未闭合".into())
    }

    fn skip_value(&self, i: usize) -> Result<usize, String> {
        if i >= self.b.len() {
            return Err("意外的文件结尾".into());
        }
        match self.b[i] {
            b'"' => self.skip_string(i),
            b'{' | b'[' => {
                let mut depth = 0i32;
                let mut j = i;
                while j < self.b.len() {
                    match self.b[j] {
                        b'"' => {
                            j = self.skip_string(j)?;
                            continue;
                        }
                        b'{' | b'[' => depth += 1,
                        b'}' | b']' => {
                            depth -= 1;
                            if depth == 0 {
                                return Ok(j + 1);
                            }
                        }
                        _ => {}
                    }
                    j += 1;
                }
                Err("括号未闭合".into())
            }
            _ => {
                let mut j = i;
                while j < self.b.len() && !b",}] \t\r\n".contains(&self.b[j]) {
                    j += 1;
                }
                Ok(j)
            }
        }
    }

    /// 列出 `open`（指向 `{`）处对象的全部成员，并返回 `}` 的位置。
    fn object_members(&self, open: usize) -> Result<(Vec<Member>, usize), String> {
        let mut members = Vec::new();
        let mut i = open + 1;
        loop {
            i = self.skip_ws(i);
            if i >= self.b.len() {
                return Err("对象未闭合".into());
            }
            if self.b[i] == b'}' {
                return Ok((members, i));
            }
            if self.b[i] != b'"' {
                return Err(format!("位置 {i} 处应为键名"));
            }
            let key_start = i;
            let key_end = self.skip_string(i)?;
            let key: String =
                serde_json::from_str(&self.text[key_start..key_end]).map_err(|e| e.to_string())?;
            i = self.skip_ws(key_end);
            if i >= self.b.len() || self.b[i] != b':' {
                return Err(format!("键 `{key}` 后缺少冒号"));
            }
            let value_start = self.skip_ws(i + 1);
            let value_end = self.skip_value(value_start)?;
            let j = self.skip_ws(value_end);
            let comma = if j < self.b.len() && self.b[j] == b',' {
                i = j + 1;
                Some(j)
            } else {
                i = j;
                None
            };
            members.push(Member {
                key,
                key_start,
                value_start,
                value_end,
                comma,
            });
        }
    }
}

/// 检测文件使用的缩进单位（Tab 或若干空格），默认两个空格。
fn detect_indent_unit(text: &str) -> String {
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.len() == line.len() {
            continue;
        }
        let ws = &line[..line.len() - trimmed.len()];
        if ws.starts_with('\t') {
            return "\t".into();
        }
        return ws.to_string();
    }
    "  ".into()
}

/// 返回 `pos` 所在行的前导空白。
fn line_indent(text: &str, pos: usize) -> String {
    let line_start = text[..pos].rfind('\n').map(|p| p + 1).unwrap_or(0);
    text[line_start..]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect()
}

/// 计算成员应使用的缩进：成员独占一行时沿用其行缩进，否则为父对象缩进 + 单位缩进。
fn member_indent(text: &str, key_start: usize, obj_open: usize, unit: &str) -> String {
    if text[obj_open..key_start].contains('\n') {
        line_indent(text, key_start)
    } else {
        format!("{}{}", line_indent(text, obj_open), unit)
    }
}

/// 以指定缩进单位美化输出，并让续行对齐到 `base_indent`。
///
/// 风格贴近手写配置：对象逐行展开；只含标量且较短的数组保持单行（如 `["-y", "pkg"]`）。
fn render_value(value: &Value, unit: &str, base_indent: &str) -> String {
    let mut out = String::new();
    write_pretty(value, unit, base_indent, &mut out);
    out
}

fn write_pretty(value: &Value, unit: &str, indent: &str, out: &mut String) {
    match value {
        Value::Object(map) if !map.is_empty() => {
            let inner = format!("{indent}{unit}");
            out.push('{');
            for (i, (k, v)) in map.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push('\n');
                out.push_str(&inner);
                out.push_str(&serde_json::to_string(k).unwrap_or_default());
                out.push_str(": ");
                write_pretty(v, unit, &inner, out);
            }
            out.push('\n');
            out.push_str(indent);
            out.push('}');
        }
        Value::Array(arr) if !arr.is_empty() => {
            let all_scalar = arr.iter().all(|v| !v.is_object() && !v.is_array());
            let inline = serde_json::to_string(value).unwrap_or_default();
            if all_scalar && inline.len() <= 80 {
                // 单行数组：在逗号后补空格，更易读
                let parts: Vec<String> = arr.iter().map(|v| serde_json::to_string(v).unwrap_or_default()).collect();
                out.push('[');
                out.push_str(&parts.join(", "));
                out.push(']');
                return;
            }
            let inner = format!("{indent}{unit}");
            out.push('[');
            for (i, v) in arr.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push('\n');
                out.push_str(&inner);
                write_pretty(v, unit, &inner, out);
            }
            out.push('\n');
            out.push_str(indent);
            out.push(']');
        }
        other => out.push_str(&serde_json::to_string(other).unwrap_or_default()),
    }
}

fn splice(text: &str, start: usize, end: usize, with: &str) -> String {
    let mut out = String::with_capacity(text.len() + with.len());
    out.push_str(&text[..start]);
    out.push_str(with);
    out.push_str(&text[end..]);
    out
}

/// 在对象中插入新成员。
#[allow(clippy::too_many_arguments)]
fn insert_member(
    text: &str,
    nc: &str,
    open: usize,
    close: usize,
    members: &[Member],
    key: &str,
    value: &Value,
    unit: &str,
) -> Result<String, String> {
    let key_json = serde_json::to_string(key).map_err(|e| e.to_string())?;
    if let Some(last) = members.last() {
        let indent = member_indent(text, members[0].key_start, open, unit);
        let rendered = render_value(value, unit, &indent);
        if let Some(comma) = last.comma {
            // 末尾有尾随逗号：插在逗号之后，并保留尾随逗号风格
            let ins = format!("\n{indent}{key_json}: {rendered},");
            let at = comma + 1;
            Ok(splice(text, at, at, &ins))
        } else {
            let ins = format!(",\n{indent}{key_json}: {rendered}");
            Ok(splice(text, last.value_end, last.value_end, &ins))
        }
    } else {
        let parent_indent = line_indent(text, open);
        let indent = format!("{parent_indent}{unit}");
        let rendered = render_value(value, unit, &indent);
        let interior_blank = nc[open + 1..close].trim().is_empty()
            && text[open + 1..close].trim().is_empty();
        if interior_blank {
            let ins = format!("\n{indent}{key_json}: {rendered}\n{parent_indent}");
            Ok(splice(text, open + 1, close, &ins))
        } else {
            // 空对象里只有注释：插在 `{` 之后，保留注释
            let ins = format!("\n{indent}{key_json}: {rendered}");
            Ok(splice(text, open + 1, open + 1, &ins))
        }
    }
}

/// 如果 `pos` 之前到行首只有空白，返回行首位置，否则返回 `pos`。
fn line_start_if_blank_before(text: &str, pos: usize) -> usize {
    let line_start = text[..pos].rfind('\n').map(|p| p + 1).unwrap_or(0);
    if text[line_start..pos].trim().is_empty() {
        line_start
    } else {
        pos
    }
}

/// 如果 `pos` 之后到行尾只有空白，则把区间延伸到换行符之后。
fn eat_rest_of_line_if_blank(text: &str, pos: usize) -> usize {
    let rest = &text[pos..];
    let line_end = rest.find('\n').map(|p| pos + p + 1).unwrap_or(text.len());
    if text[pos..line_end].trim().is_empty() {
        line_end
    } else {
        pos
    }
}

/// 输出前的安全校验：结果必须仍可被完整解析。
fn validate(out: String) -> Result<String, String> {
    parse(&out).map_err(|e| format!("内部错误：编辑后的 JSON 无法解析（{e}），已放弃写入"))?;
    Ok(out)
}
