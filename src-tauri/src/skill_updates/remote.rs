//! .well-known Skills 协议。每批更新共享索引和 HTTP 客户端，并限制同时下载的文件数。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use reqwest::{blocking::Client, Url};
use serde::Deserialize;
use serde_json::Value;

use crate::fsutil::sha256_hex;

use super::FileHashes;

type RemoteResult<T> = Result<T, String>;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_INDEX_BYTES: u64 = 4 * 1024 * 1024;
const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct LockEntry {
    pub source: Option<String>,
    pub source_base_url: Option<String>,
    pub source_url: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Deserialize)]
struct Index {
    // 分开解析各条目的文件清单，某个 Skill 的清单损坏时其他 Skill 仍能检查。
    skills: Vec<Value>,
}

#[derive(Deserialize)]
struct IndexSkill {
    files: Vec<String>,
}

pub(super) fn base_url(entry: &LockEntry) -> RemoteResult<Url> {
    let value = entry.source_base_url.as_deref().unwrap_or_default();
    let mut url = Url::parse(value).map_err(|_| "远程来源缺少有效的 sourceBaseUrl".to_string())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("远程来源必须是无凭据、查询参数及片段的 HTTP(S) URL".into());
    }
    let base_path = url.path().trim_end_matches('/').to_owned();
    url.set_path(&format!("{base_path}/"));
    Ok(url)
}

/// 按 URL 路径段编码，远程清单的文件名不能改变协议、主机或父路径。
fn endpoint(base: &Url, segments: impl IntoIterator<Item = impl AsRef<str>>) -> Url {
    let mut url = base.clone();
    url.path_segments_mut()
        .expect("已验证为 HTTP(S) URL")
        .pop_if_empty()
        .extend([".well-known", "skills"])
        .extend(segments);
    url
}

/// 只接受普通相对路径组件，拒绝 Windows 盘符、设备名和编码后的分隔符。
pub(crate) fn portable_component(part: &str) -> bool {
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    let device = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(*prefix).is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    });
    !part.is_empty()
        && !device
        && !part.ends_with(['.', ' '])
        && !part
            .chars()
            .any(|c| c.is_control() || "\\:%<>\"|?*".contains(c))
        && !part.eq_ignore_ascii_case(".git")
}

fn list_files(index: &Index, name: &str) -> RemoteResult<Vec<String>> {
    if !portable_component(name) || name.contains('/') {
        return Err("Skill 名称包含不安全的路径字符".into());
    }
    let mut matching = index
        .skills
        .iter()
        .filter(|entry| entry.get("name").and_then(Value::as_str) == Some(name));
    let entry = matching
        .next()
        .ok_or_else(|| "远程索引中没有此 Skill".to_string())?;
    if matching.next().is_some() {
        return Err("远程索引包含重复的 Skill".into());
    }
    let IndexSkill { files } =
        serde_json::from_value(entry.clone()).map_err(|_| "远程文件清单无效".to_string())?;
    if !files.iter().any(|file| file == "SKILL.md") {
        return Err("远程文件清单缺少 SKILL.md".into());
    }
    let mut paths = BTreeSet::new();
    for file in &files {
        if !file.split('/').all(portable_component) || !paths.insert(file.to_lowercase()) {
            return Err(format!("远程文件路径不安全或重复：{file}"));
        }
    }
    for path in &paths {
        if path
            .match_indices('/')
            .any(|(end, _)| paths.contains(&path[..end]))
        {
            return Err("远程文件路径与目录路径冲突".into());
        }
    }
    Ok(files)
}

fn network_error(error: reqwest::Error) -> String {
    if error.is_timeout() {
        "网络请求超时".into()
    } else if error.is_connect() {
        "无法连接技能来源".into()
    } else {
        "网络请求失败".into()
    }
}

fn fetch_bytes(client: &Client, url: Url, size_limit: u64) -> RemoteResult<Vec<u8>> {
    let response = client.get(url).send().map_err(network_error)?;
    if !response.status().is_success() {
        return Err(format!("服务器返回 HTTP {}", response.status().as_u16()));
    }
    let mut bytes = Vec::new();
    response
        .take(size_limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "文件下载中断或超时".to_string())?;
    if bytes.len() as u64 > size_limit {
        return Err("下载内容超过大小限制".into());
    }
    Ok(bytes)
}

fn fetch_file(
    client: &Client,
    base: &Url,
    name: &str,
    file: &str,
    staging: Option<&Path>,
) -> RemoteResult<String> {
    let url = endpoint(base, std::iter::once(name).chain(file.split('/')));
    let bytes = fetch_bytes(client, url, MAX_FILE_BYTES)?;
    if file == "SKILL.md" && bytes.is_empty() {
        return Err("SKILL.md 为空".into());
    }
    if let Some(staging) = staging {
        let path = staging.join(name).join(file);
        let parent = path.parent().expect("已验证为文件路径");
        fs::create_dir_all(parent).map_err(|e| format!("创建暂存目录失败：{e}"))?;
        // create_new 防止大小写或文件系统规范化造成的路径冲突覆盖已下载文件。
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut output| output.write_all(&bytes))
            .map_err(|e| format!("写入暂存文件失败：{e}"))?;
    }
    Ok(sha256_hex(&bytes))
}

/// 所有来源共享同一组有界工作线程，避免多个大清单同时耗尽网络连接。
pub(crate) fn parallel_map<T: Sync, R: Send>(jobs: &[T], run: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let workers = jobs.len().min(12);
    thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|i| {
                let run = &run;
                scope.spawn(move || {
                    jobs.iter()
                        .skip(i)
                        .step_by(workers)
                        .map(run)
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().expect("更新工作线程异常退出"))
            .collect()
    })
}

/// 下载同批的远程清单和文件。传入暂存目录时，在算哈希的同时保存每个文件。
pub(super) fn fetch_skills(
    sources: &BTreeMap<String, Url>,
    staging: Option<&Path>,
) -> BTreeMap<String, RemoteResult<FileHashes>> {
    if sources.is_empty() {
        return BTreeMap::new();
    }
    let client = match http_client(sources.values()) {
        Ok(client) => client,
        Err(error) => {
            return sources
                .keys()
                .map(|name| (name.clone(), Err(error.clone())))
                .collect()
        }
    };
    let bases: Vec<_> = sources
        .values()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let indexes = parallel_map(&bases, |base| (base.clone(), fetch_index(&client, base)))
        .into_iter()
        .collect();
    fetch_indexed_skills(&client, sources, &indexes, staging)
}

fn http_client<'a>(sources: impl IntoIterator<Item = &'a Url>) -> RemoteResult<Client> {
    // 下载与健康检查共用 rustls 的 TLS 提供者。
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut builder = Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .connect_timeout(REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none());
    // 本地来源直接连接，避免把本机请求交给系统代理。
    if sources
        .into_iter()
        .all(|url| matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost")))
    {
        builder = builder.no_proxy();
    }
    builder
        .build()
        .map_err(|_| "无法初始化 Skill 网络客户端".into())
}

fn fetch_index(client: &Client, base: &Url) -> RemoteResult<Index> {
    fetch_bytes(client, endpoint(base, ["index.json"]), MAX_INDEX_BYTES)
        .and_then(|bytes| serde_json::from_slice(&bytes).map_err(|_| "远程索引 JSON 无效".into()))
}

fn fetch_indexed_skills(
    client: &Client,
    sources: &BTreeMap<String, Url>,
    indexes: &BTreeMap<Url, RemoteResult<Index>>,
    staging: Option<&Path>,
) -> BTreeMap<String, RemoteResult<FileHashes>> {
    let mut results = BTreeMap::new();
    let mut jobs = Vec::new();
    for (name, base) in sources {
        match indexes[base]
            .as_ref()
            .map_err(|e| format!("读取远程索引失败：{e}"))
            .and_then(|index| list_files(index, name))
        {
            Ok(files) => {
                results.insert(name.clone(), Ok(BTreeMap::new()));
                jobs.extend(files.into_iter().map(|file| (name, base, file)));
            }
            Err(error) => {
                results.insert(name.clone(), Err(error));
            }
        }
    }
    let downloaded = parallel_map(&jobs, |(name, base, file)| {
        let hash = fetch_file(client, base, name, file, staging);
        (name.to_string(), PathBuf::from(file), hash)
    });
    for (name, file, result) in downloaded {
        let entry = results.get_mut(&name).expect("每个下载任务都已有结果条目");
        if let Ok(hashes) = entry {
            match result {
                Ok(hash) => {
                    hashes.insert(file, hash);
                }
                Err(error) => *entry = Err(format!("{}：{error}", file.display())),
            }
        }
    }
    results
}

/// 站点与 index.json 安装整个索引，单个 well-known SKILL.md 仅安装对应目录及其资源。
pub(crate) fn stage_site(url: &Url, staging: &Path) -> RemoteResult<Vec<String>> {
    let mut endpoint_path = None;
    let mut origin = url.clone();
    if let Some((prefix, suffix)) = url.path().split_once("/.well-known/skills/") {
        if suffix != "index.json" {
            if !suffix.ends_with("/SKILL.md") {
                return Err("不支持的 well-known Skill 地址".into());
            }
            endpoint_path = Some(url.path());
        }
        origin.set_path(prefix);
    }
    let base = base_url(&LockEntry {
        source_base_url: Some(origin.to_string()),
        ..Default::default()
    })?;
    let client = http_client([&base])?;
    let index = fetch_index(&client, &base)?;
    let mut sources = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for entry in &index.skills {
        let Some(name) = entry.get("name").and_then(Value::as_str) else {
            continue;
        };
        if endpoint_path.is_some_and(|path| endpoint(&base, [name, "SKILL.md"]).path() != path) {
            continue;
        }
        crate::skills::validate_skill_name(name).map_err(|e| e.to_string())?;
        if !seen.insert(name.to_lowercase()) {
            return Err("远程索引包含重复的 Skill 名称".into());
        }
        sources.insert(name.to_owned(), base.clone());
    }
    if sources.is_empty() {
        return Err("远程索引中没有可安装的 Skill".into());
    }
    let results = fetch_indexed_skills(
        &client,
        &sources,
        &BTreeMap::from([(base, Ok(index))]),
        Some(staging),
    );
    results
        .into_iter()
        .map(|(name, result)| {
            result
                .map(|_| name.clone())
                .map_err(|error| format!("{name}：{error}"))
        })
        .collect()
}

/// 普通的 SKILL.md 直链只包含这一个文件。
pub(crate) fn stage_single_file(url: &Url, staging: &Path, name: &str) -> RemoteResult<()> {
    let client = http_client([url])?;
    let bytes = fetch_bytes(&client, url.clone(), MAX_FILE_BYTES)?;
    if bytes.is_empty() {
        return Err("SKILL.md 为空".into());
    }
    let path = staging.join(name);
    fs::create_dir(&path)
        .and_then(|()| fs::write(path.join("SKILL.md"), bytes))
        .map_err(|e| format!("写入暂存目录失败：{e}"))
}
