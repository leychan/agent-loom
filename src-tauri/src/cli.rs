//! 在启动 Tauri 前分流命令行。只输出允许公开的字段，避免透传配置、子进程报错和下载地址。
use crate::{
    backup::{self, BackupTarget},
    error::{LoomError, LoomResult},
    fsutil, mcp_health, mcp_snippet,
    model::AgentId,
    paths::LoomContext,
    skill_library, skill_updates, skills, store, sync,
};
use clap::{Parser, Subcommand};
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Parser)]
#[command(
    name = "agent-loom",
    version,
    about = "Agent Loom · 无参数打开桌面应用，写入请加 --yes"
)]
struct Cli {
    #[arg(long, global = true)]
    json: bool,
    /// 确认写入或执行 MCP 健康检查
    #[arg(long, global = true)]
    yes: bool,
    /// 仅预览，安装和更新可能访问网络
    #[arg(long, global = true)]
    dry_run: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(subcommand)]
    Skill(Skill),
    #[command(subcommand)]
    Rules(Rules),
    #[command(subcommand)]
    Mcp(Mcp),
    /// 预览或分发变更到已启用且已检测到的 Agent
    Sync(Scope),
    /// 查看 Agent 检测结果和待同步变更
    Status(Scope),
    /// 查看可回滚的备份
    Backups,
    /// 恢复指定备份，操作前自动创建反向备份
    Rollback { id: String },
}

fn parse_agent(s: &str) -> Result<AgentId, String> {
    AgentId::parse(s).ok_or_else(|| "未知 Agent，请用 status 查看可选项".into())
}
#[derive(clap::Args)]
struct Scope {
    #[arg(long,value_parser=parse_agent)]
    agent: Option<AgentId>,
}
#[derive(clap::Args)]
struct Target {
    name: String,
    #[arg(long,value_parser=parse_agent)]
    agent: AgentId,
}
#[derive(Subcommand)]
enum Skill {
    List(Scope),
    Install {
        url: String,
    },
    Enable(Target),
    Disable(Target),
    Update {
        #[arg(long, required = true)]
        all: bool,
    },
    Remove {
        name: String,
    },
}
#[derive(Subcommand)]
enum Rules {
    List,
    Get(Scope),
    Set {
        #[arg(long)]
        file: PathBuf,
        #[command(flatten)]
        scope: Scope,
    },
    Diff(Scope),
}
#[derive(Subcommand)]
enum Mcp {
    List(Scope),
    Add {
        #[arg(long)]
        file: PathBuf,
        #[arg(long)]
        name: Option<String>,
        #[command(flatten)]
        scope: Scope,
    },
    Enable(Target),
    Disable(Target),
    Check {
        name: Option<String>,
    },
    Remove {
        name: String,
    },
}

pub fn run() -> i32 {
    let cli = match Cli::try_parse() {
        Ok(c) => c,
        Err(e) if !e.use_stderr() => {
            let _ = e.print();
            return 0;
        }
        Err(_) => {
            let json = std::env::args_os().any(|s| s == "--json");
            return emit(
                json,
                2,
                json!({"error":"参数错误，请查看对应命令的 --help"}),
            );
        }
    };
    match cli.execute() {
        Ok(data) => {
            let code = if data["failed"] == true { 1 } else { 0 };
            emit(cli.json, code, json!({"dry_run":cli.dry_run,"data":data}))
        }
        Err(e) => {
            let (code, message) = match e {
                LoomError::Conflict(_) => (3, "写入冲突，请检查同名条目或稍后重试"),
                LoomError::NotFound(_) => (4, "未找到指定条目"),
                LoomError::Invalid(ref s) if s == "--yes" => {
                    (2, "请先 --dry-run 预览，确认后加 --yes")
                }
                LoomError::Invalid(_) => (1, "操作失败，请检查输入、来源或配置"),
                LoomError::Io { .. } => (1, "文件操作失败，请检查路径和权限"),
                _ => (1, "配置解析失败"),
            };
            emit(cli.json, code, json!({"error":message}))
        }
    }
}

fn emit(machine: bool, code: i32, mut value: Value) -> i32 {
    value["ok"] = json!(code == 0);
    value["code"] = json!(code);
    if machine {
        println!("{value}")
    } else if let Some(error) = value["error"].as_str() {
        eprintln!("{error}")
    } else if let Some(s) = value["data"].as_str() {
        println!("{s}")
    } else {
        println!("{}", serde_json::to_string_pretty(&value["data"]).unwrap())
    }
    code
}

fn read(path: &PathBuf) -> LoomResult<String> {
    std::fs::read_to_string(path).map_err(LoomError::io(path))
}
fn missing() -> LoomError {
    LoomError::NotFound("条目".into())
}

impl Cli {
    fn execute(&self) -> LoomResult<Value> {
        use Command::*;
        let ctx = LoomContext::from_env()?;
        let write = !matches!(
            self.command,
            Status(_)
                | Backups
                | Skill(self::Skill::List(_))
                | Rules(self::Rules::Get(_) | self::Rules::List | self::Rules::Diff(_))
                | Mcp(self::Mcp::List(_) | self::Mcp::Check { .. })
        );
        // 检查 MCP 会执行外部程序，单独要求确认。
        let _lock =
            if !self.dry_run && (write || matches!(self.command, Mcp(self::Mcp::Check { .. }))) {
                if !self.yes {
                    return Err(LoomError::Invalid("--yes".into()));
                }
                if write {
                    let file = store::lock_writes(&ctx)?;
                    store::ensure_layout(&ctx)?;
                    Some(file)
                } else {
                    None
                }
            } else {
                None
            };
        match &self.command {
            Skill(cmd) => self.skill(&ctx, cmd),
            Mcp(cmd) => self.mcp(&ctx, cmd),
            Rules(cmd) => self.rules(&ctx, cmd),
            Backups => Ok(json!(backup::list_backups(&ctx)?
                .iter()
                .map(|b| json!({"id":b.id,"created_at":b.created_at,"entries":b.entries.len()}))
                .collect::<Vec<_>>())),
            Rollback { id } => {
                let b = backup::load_manifest(&ctx, id)?;
                if self.dry_run {
                    return Ok(json!({"id":id,"entries":b.entries.len()}));
                }
                let r = backup::restore_backup(&ctx, id)?;
                Ok(json!({"restored":r.restored,"backup_id":r.pre_restore_backup}))
            }
            Status(scope) | Sync(scope) => {
                let plan = sync::plan_selected(&ctx, false, scope.agent)?;
                if matches!(self.command, Sync(_)) && !self.dry_run {
                    let r =
                        sync::apply_selected(&ctx, Some(&plan.fingerprint), false, scope.agent)?;
                    return Ok(
                        json!({"backup_id":r.backup_id,"files":r.files_written.len(),"skills":r.skill_ops.len(),"warnings":r.warnings.len()}),
                    );
                }
                let agents = plan.agents.iter().map(|a| json!({
                    "agent":a.agent,"enabled":a.enabled,"detected":a.detected,"status":a.status,"pending":a.pending,
                    "files":a.files.iter().map(|f|json!({"category":f.category,"action":f.action})).collect::<Vec<_>>(),
                    "skills":a.skills.iter().map(|s|json!({"name":s.name,"action":s.action})).collect::<Vec<_>>(),
                    "warnings":a.warnings.len()
                })).collect::<Vec<_>>();
                Ok(
                    json!({"initialized":store::is_initialized(&ctx),"last_sync":store::load_state(&ctx)?.last_sync,"total_changes":plan.total_changes,"agents":agents}),
                )
            }
        }
    }

    /// 真源编辑前备份全部受影响的条目，失败时一起恢复。
    fn change(
        &self,
        ctx: &LoomContext,
        targets: &[BackupTarget],
        mut data: Value,
        apply: impl FnOnce() -> LoomResult<()>,
    ) -> LoomResult<Value> {
        if !self.dry_run {
            let b = backup::create_backup(ctx, "CLI 编辑前自动备份", targets)?;
            if let Err(error) = apply() {
                backup::restore_backup(ctx, &b.id)?;
                return Err(error);
            }
            data["backup_id"] = json!(b.id);
        }
        Ok(data)
    }

    fn skill(&self, ctx: &LoomContext, cmd: &Skill) -> LoomResult<Value> {
        use Skill::*;
        let mut hub = store::load_hub(ctx)?;
        let targets = BackupTarget::file(ctx.hub_file(), "hub.json");
        match cmd {
            List(scope) => Ok(json!(skills::list_skills(ctx, &hub)
                .iter()
                .filter(|s| scope.agent.map_or(true, |a| s.agents.contains(&a)))
                .map(|s| json!({"name":s.name,"agents":s.agents,"has_skill_md":s.has_skill_md}))
                .collect::<Vec<_>>())),
            Install { url } => {
                let prepared = skill_library::prepare_install(url)?;
                if self.dry_run {
                    if prepared
                        .names
                        .iter()
                        .any(|n| fsutil::exists_no_follow(&ctx.skills_dir().join(n)))
                    {
                        return Err(LoomError::Conflict("重名".into()));
                    }
                    return Ok(json!({"installed":prepared.names}));
                }
                let r = skill_library::apply_install(ctx, prepared, false)?;
                Ok(json!({"installed":r.installed,"backup_id":r.backup_id}))
            }
            Update { .. } => {
                use skill_updates::SkillUpdateStatus::*;
                let report = skill_updates::check_skill_updates(ctx)?;
                let mut failed = report.skills.iter().any(|s| s.status == Error);
                let names = report
                    .skills
                    .iter()
                    .filter(|s| matches!(s.status, UpdateAvailable | LocalNewer))
                    .map(|s| s.name.clone())
                    .collect();
                if self.dry_run {
                    return Ok(json!({"available":names,"failed":failed}));
                }
                let r = skill_updates::update_skills(ctx, names)?;
                failed |= !r.failed.is_empty();
                Ok(
                    json!({"updated":r.updated,"failed":failed,"backup_id":r.backup_id,"needs_sync":r.needs_sync}),
                )
            }
            Enable(Target { name, .. }) | Disable(Target { name, .. }) | Remove { name } => {
                skills::validate_skill_name(name)?;
                let dir = ctx.skills_dir().join(name);
                if !skills::list_skill_dirs(&ctx.skills_dir()).contains(name) {
                    return Err(missing());
                }
                let mut files = vec![targets];
                if let Enable(t) | Disable(t) = cmd {
                    let set = hub.skills.entry(name.clone()).or_default();
                    if matches!(cmd, Enable(_)) {
                        set.insert(t.agent);
                    } else {
                        set.remove(&t.agent);
                    }
                    if set.is_empty() {
                        hub.skills.remove(name);
                    }
                } else {
                    hub.skills.remove(name);
                    files.push(BackupTarget::entry(&dir, "Skill"));
                }
                let remove = matches!(cmd, Remove { .. });
                let data = json!({"name":name,"agents":hub.skills.get(name),"remove":remove});
                self.change(ctx, &files, data, || {
                    if remove {
                        fsutil::remove_path(&dir)?;
                    }
                    store::save_hub(ctx, &hub)
                })
            }
        }
    }

    fn rules(&self, ctx: &LoomContext, cmd: &Rules) -> LoomResult<Value> {
        use Rules::*;
        let common = store::load_common_rule(ctx)?;
        let overrides = store::load_overrides(ctx)?;
        let get = |agent: Option<AgentId>| match agent {
            Some(a) => overrides.get(&a).map(String::as_str).unwrap_or_default(),
            None => common.as_str(),
        };
        match cmd {
            List => Ok(
                json!({"common":ctx.common_rule_file().exists(),"overrides":overrides.keys().collect::<Vec<_>>()}),
            ),
            Get(scope) => Ok(json!(redact(get(scope.agent)))),
            Set { file, scope } => {
                let text = read(file)?;
                let path = scope
                    .agent
                    .map_or_else(|| ctx.common_rule_file(), |a| store::override_file(ctx, a));
                let diff = sync::unified_diff(get(scope.agent), &text, "rules");
                self.change(
                    ctx,
                    &[BackupTarget::file(path, "rules")],
                    json!({"agent":scope.agent,"diff":redact(&diff)}),
                    || match scope.agent {
                        Some(a) => store::save_override(ctx, a, &text),
                        None => store::save_common_rule(ctx, &text),
                    },
                )
            }
            Diff(scope) => {
                let hub = store::load_hub(ctx)?;
                let mut result = BTreeMap::new();
                for a in AgentId::ALL
                    .into_iter()
                    .filter(|a| scope.agent.map_or(true, |id| id == *a))
                {
                    let paths = crate::adapters::resolve_paths(ctx, a, &hub.agent(a));
                    let current = fsutil::read_text_opt(&paths.rules)?.unwrap_or_default();
                    let merged = crate::rules::merge_profile_rules(
                        &common,
                        hub.profile_rule(),
                        overrides.get(&a).map(String::as_str),
                        a,
                    );
                    result.insert(
                        a,
                        redact(&sync::unified_diff(&current, &merged, a.as_str())),
                    );
                }
                Ok(json!(result))
            }
        }
    }

    fn mcp(&self, ctx: &LoomContext, cmd: &Mcp) -> LoomResult<Value> {
        use Mcp::*;
        let mut catalog = store::load_catalog(ctx)?;
        let data = match cmd {
            List(scope) => {
                let servers = catalog
                    .servers
                    .iter()
                    .filter(|(_, s)| scope.agent.map_or(true, |a| s.agents.contains(&a)))
                    .map(|(name, s)| {
                        json!({
                            "name":name,
                            "agents":s.agents,
                            "transport":s.server.transport
                        })
                    })
                    .collect::<Vec<_>>();
                return Ok(json!(servers));
            }
            Check { name } => {
                if name
                    .as_ref()
                    .is_some_and(|n| !catalog.servers.contains_key(n))
                {
                    return Err(missing());
                }
                if self.dry_run {
                    return Ok(json!({"check":name}));
                }
                let rt = crate::build_async_runtime().map_err(LoomError::io("runtime"))?;
                let results = match name {
                    Some(n) => vec![rt.block_on(mcp_health::check_mcp_health(ctx, n))?],
                    None => rt.block_on(mcp_health::check_all_mcp_health(ctx))?,
                };
                let failed = results
                    .iter()
                    .any(|r| r.status == mcp_health::McpHealthStatus::Error);
                let servers = results
                    .iter()
                    .map(|r| {
                        json!({
                            "name":r.name,
                            "status":r.status,
                            "latency_ms":r.latency_ms,
                            "tool_count":r.tool_count
                        })
                    })
                    .collect::<Vec<_>>();
                return Ok(json!({"failed":failed,"servers":servers}));
            }
            Add { file, name, scope } => {
                let parsed = mcp_snippet::parse_mcp_snippet(&read(file)?)?;
                if name.is_some() && parsed.len() != 1 {
                    return Err(LoomError::Invalid("仅单个服务可指定名称".into()));
                }
                let mut servers = BTreeMap::new();
                for p in parsed {
                    let n = name
                        .clone()
                        .or(p.name)
                        .ok_or_else(|| LoomError::Invalid("需要 --name".into()))?;
                    if servers.insert(n, p.server).is_some() {
                        return Err(LoomError::Conflict("重名".into()));
                    }
                }
                let names: Vec<_> = servers.keys().cloned().collect();
                mcp_snippet::merge_servers(&mut catalog, servers, false)?;
                if let Some(a) = scope.agent {
                    for n in &names {
                        catalog.servers.get_mut(n).unwrap().agents.insert(a);
                    }
                }
                json!({"added":names,"agent":scope.agent})
            }
            Enable(t) | Disable(t) => {
                let entry = catalog.servers.get_mut(&t.name).ok_or_else(missing)?;
                if matches!(cmd, Enable(_)) {
                    entry.agents.insert(t.agent);
                } else {
                    entry.agents.remove(&t.agent);
                }
                json!({"name":t.name,"agents":entry.agents})
            }
            Remove { name } => {
                catalog.servers.remove(name).ok_or_else(missing)?;
                json!({"removed":name})
            }
        };
        self.change(
            ctx,
            &[BackupTarget::file(ctx.mcp_file(), "MCP")],
            data,
            || store::save_catalog(ctx, &catalog),
        )
    }
}

// 规则是自由文本，只能识别常见凭据。整行屏蔽以免泄露引号或空格后的值。
fn redact(text: &str) -> String {
    static SECRET: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?im)^.*(?:token|secret|password|passwd|api[_ -]?key|authorization|bearer |sk-[\w-]{8}|://[^/\s]+@|密码|密钥).*$").unwrap()
    });
    SECRET.replace_all(text, "[REDACTED]").into_owned()
}
