//! DeepSeek Harness 的 Cordis patch 使用 YAML 语法树做局部编辑。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use yaml_edit::{Mapping, Sequence, YamlFile, YamlNode, YamlValue};

use crate::error::{LoomError, LoomResult};
use crate::model::{McpServer, McpTransport};

const PLUGIN: &str = "@deepseek-ai/dsh-mcp-client";
const PREFIX: &str = "agent-loom-mcp-";
const MANAGED_KEYS: [&str; 7] = [
    "serverName",
    "transport",
    "command",
    "args",
    "env",
    "url",
    "headers",
];

fn parse(text: &str, path: &Path) -> LoomResult<(YamlFile, Option<Sequence>)> {
    let invalid = |message: &dyn std::fmt::Display| {
        LoomError::Invalid(format!("YAML 解析失败（{}）：{message}", path.display()))
    };
    let yaml = YamlFile::parse(text)
        .to_result()
        .map_err(|error| invalid(&error))?;
    let mut documents = yaml.documents();
    let patches = documents
        .next()
        .map(|document| {
            document
                .as_sequence()
                .ok_or_else(|| invalid(&"Cordis patch 必须是 YAML 序列"))
        })
        .transpose()?;
    if documents.next().is_some() {
        return Err(invalid(&"Cordis patch 只支持单一 YAML 文档"));
    }
    drop(documents);
    Ok((yaml, patches))
}

fn scalar(node: &YamlNode) -> String {
    node.as_scalar()
        .map_or_else(|| node.to_string(), |value| value.as_string())
}

fn field(mapping: &Mapping, key: &str) -> Option<String> {
    mapping.get(key).as_ref().map(scalar)
}

fn mcp_row(node: &YamlNode) -> Option<(Mapping, String)> {
    let row = node.as_mapping()?;
    if field(row, "name").as_deref() != Some(PLUGIN) {
        return None;
    }
    let config = row.get_mapping("config")?;
    let name = field(&config, "serverName")
        .or_else(|| field(row, "id").and_then(|id| id.strip_prefix(PREFIX).map(str::to_owned)))?;
    Some((config, name))
}

fn read_server(config: &Mapping) -> Option<McpServer> {
    let read_map = |key| {
        config
            .get_mapping(key)
            .map(|entries| {
                entries
                    .iter()
                    .map(|(key, value)| (scalar(&key), scalar(&value)))
                    .collect()
            })
            .unwrap_or_default()
    };
    match field(config, "transport").as_deref() {
        Some("stdio") => Some(McpServer {
            command: field(config, "command"),
            args: config
                .get_sequence("args")
                .map(|args| args.values().map(|arg| scalar(&arg)).collect())
                .unwrap_or_default(),
            env: read_map("env"),
            ..Default::default()
        }),
        Some("streamable-http") => Some(McpServer {
            transport: McpTransport::Http,
            url: field(config, "url"),
            headers: read_map("headers"),
            ..Default::default()
        }),
        _ => None,
    }
}

pub(crate) fn read_servers(text: &str, path: &Path) -> LoomResult<BTreeMap<String, McpServer>> {
    let (_, patches) = parse(text, path)?;
    let mut result = BTreeMap::new();
    if let Some(patches) = patches {
        for patch in patches.values() {
            if let Some(rows) = patch
                .as_mapping()
                .and_then(|mapping| mapping.get_sequence("insert"))
            {
                for row in rows.values() {
                    if let Some((config, name)) = mcp_row(&row) {
                        if let Some(server) = read_server(&config) {
                            result.insert(name, server);
                        }
                    }
                }
            }
        }
    }
    Ok(result)
}

pub(crate) fn normalize(server: &McpServer) -> McpServer {
    if server.is_remote() {
        McpServer {
            transport: McpTransport::Http,
            url: server.url.clone(),
            headers: server.headers.clone(),
            ..Default::default()
        }
    } else {
        McpServer {
            command: server.command.clone(),
            args: server.args.clone(),
            env: server.env.clone(),
            ..Default::default()
        }
    }
}

fn config_values(name: &str, server: &McpServer) -> BTreeMap<String, YamlValue> {
    let to_map = |values: &BTreeMap<String, String>| {
        YamlValue::Mapping(
            values
                .iter()
                .map(|(key, value)| (key.clone(), value.clone().into()))
                .collect(),
        )
    };
    let mut fields = BTreeMap::from([("serverName".into(), name.into())]);
    if server.is_remote() {
        fields.insert("transport".into(), "streamable-http".into());
        fields.insert(
            "url".into(),
            server.url.as_deref().unwrap_or_default().into(),
        );
        if !server.headers.is_empty() {
            fields.insert("headers".into(), to_map(&server.headers));
        }
    } else {
        fields.insert("transport".into(), "stdio".into());
        fields.insert(
            "command".into(),
            server.command.as_deref().unwrap_or_default().into(),
        );
        if !server.args.is_empty() {
            fields.insert(
                "args".into(),
                YamlValue::Sequence(server.args.iter().cloned().map(Into::into).collect()),
            );
        }
        if !server.env.is_empty() {
            fields.insert("env".into(), to_map(&server.env));
        }
    }
    fields
}

pub(crate) fn apply_servers(
    text: &str,
    path: &Path,
    desired: &BTreeMap<String, McpServer>,
    remove: &BTreeSet<String>,
) -> LoomResult<String> {
    let (yaml, patches) = parse(text, path)?;
    let mut remaining = desired.clone();
    // 倒序遍历保证删除后仍能使用原索引。新项放在独立的 insert 块中。
    if let Some(patches) = &patches {
        for index in (0..patches.len()).rev() {
            let Some(patch) = patches.get(index) else {
                continue;
            };
            let Some(mapping) = patch.as_mapping() else {
                continue;
            };
            let Some(rows) = mapping.get_sequence("insert") else {
                continue;
            };
            let had_rows = !rows.is_empty();
            for row_index in (0..rows.len()).rev() {
                let Some((config, name)) = rows.get(row_index).as_ref().and_then(mcp_row) else {
                    continue;
                };
                if let Some(server) = remaining.remove(&name) {
                    if read_server(&config).as_ref() == Some(&normalize(&server)) {
                        continue;
                    }
                    let fields = config_values(&name, &server);
                    for key in MANAGED_KEYS {
                        if let Some(value) = fields.get(key) {
                            if !config.get(key).is_some_and(|node| node.yaml_eq(value)) {
                                config.set(key, value);
                            }
                        } else {
                            config.remove(key);
                        }
                    }
                } else if remove.contains(&name) && !desired.contains_key(&name) {
                    rows.remove(row_index);
                }
            }
            if had_rows && rows.is_empty() && mapping.len() == 1 {
                patches.remove(index);
            }
        }
    }
    if !remaining.is_empty() {
        let rows = remaining
            .iter()
            .map(|(name, server)| {
                YamlValue::Mapping(BTreeMap::from([
                    ("id".into(), format!("{PREFIX}{name}").into()),
                    ("name".into(), PLUGIN.into()),
                    (
                        "config".into(),
                        YamlValue::Mapping(config_values(name, server)),
                    ),
                ]))
            })
            .collect();
        let insert = YamlValue::Mapping(BTreeMap::from([(
            "insert".into(),
            YamlValue::Sequence(rows),
        )]));
        if let Some(patches) = patches {
            patches.push(insert);
        } else {
            let document = yaml_edit::SequenceBuilder::new()
                .item(insert)
                .build_document();
            yaml.push_document(document);
        }
    }
    let updated = yaml.to_string();
    // 校验编辑后的 YAML，避免写入缺少分隔符等问题的补丁。
    parse(&updated, path)?;
    Ok(updated)
}
