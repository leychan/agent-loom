// 与 Rust 端（src-tauri/src/*.rs）一一对应的 TypeScript 类型定义。
// 修改 Rust 结构体时请同步更新这里。

export type AgentId = "claude" | "codex" | "gemini" | "antigravity" | "opencode"
  | "cursor" | "windsurf" | "copilot" | "cline" | "kiro" | "qwen" | "deepseek" | "zcode" | "kimi";

/** 界面展示顺序（与 Rust AgentId::ALL 一致） */
export const AGENTS: { id: AgentId; name: string; short: string; mark: string; color: string; darkColor: string }[] = [
  { id: "claude", name: "Claude Code", short: "Claude", mark: "C", color: "#ab492e", darkColor: "#f6a78e" },
  { id: "codex", name: "Codex CLI", short: "Codex", mark: "C", color: "#04765c", darkColor: "#6ee7b7" },
  { id: "gemini", name: "Gemini CLI", short: "Gemini", mark: "G", color: "#245dc1", darkColor: "#93c5fd" },
  { id: "antigravity", name: "Antigravity", short: "Antigravity", mark: "A", color: "#6d36be", darkColor: "#c4b5fd" },
  { id: "opencode", name: "OpenCode", short: "OpenCode", mark: "O", color: "#915300", darkColor: "#fcd34d" },
  { id: "cursor", name: "Cursor", short: "Cursor", mark: "Cu", color: "#3a475d", darkColor: "#cbd5e1" },
  { id: "windsurf", name: "Windsurf", short: "Windsurf", mark: "W", color: "#086c77", darkColor: "#67e8f9" },
  { id: "copilot", name: "GitHub Copilot", short: "Copilot", mark: "Gh", color: "#3f46a8", darkColor: "#a5b4fc" },
  { id: "cline", name: "Cline", short: "Cline", mark: "Cl", color: "#365e10", darkColor: "#bef264" },
  { id: "kiro", name: "Kiro", short: "Kiro", mark: "K", color: "#8c2585", darkColor: "#f0abfc" },
  { id: "qwen", name: "Qwen Code", short: "Qwen", mark: "Q", color: "#5d36a8", darkColor: "#d8b4fe" },
  { id: "deepseek", name: "DeepSeek Harness", short: "DeepSeek", mark: "D", color: "#2450c4", darkColor: "#a5bfff" },
  { id: "zcode", name: "ZCode", short: "ZCode", mark: "Z", color: "#8f4822", darkColor: "#fdba91" },
  { id: "kimi", name: "Kimi Code CLI", short: "Kimi", mark: "Ki", color: "#2e527e", darkColor: "#9dd5f8" },
];

export const agentName = (id: AgentId) => AGENTS.find((a) => a.id === id)?.name ?? id;

// ---------------- hub.json ----------------

export type SkillSyncMode = "auto" | "symlink" | "copy";
export type ThemeMode = "system" | "light" | "dark";
export type Locale = "zh-CN" | "en";
export type LanguageMode = "system" | Locale;

export interface AgentSettings {
  enabled: boolean;
  rules_path?: string | null;
  skills_dir?: string | null;
  mcp_path?: string | null;
}

export interface HubConfig {
  version: number;
  skill_sync_mode: SkillSyncMode;
  theme: ThemeMode;
  language: LanguageMode;
  agents: Record<AgentId, AgentSettings>;
  skills: Record<string, AgentId[]>;
  profiles: Record<string, ProfilePreset>;
  active_profile: string | null;
  minimize_to_tray: boolean;
}

export type TrayAction = { kind: "open_sync" } | { kind: "switch_profile"; id: string };

export interface ProfilePreset {
  name: string;
  description: string;
  agents_enabled: Partial<Record<AgentId, boolean>>;
  skills: Record<string, AgentId[]>;
  mcp_agents: Record<string, AgentId[]>;
  extra_rule: string | null;
}

export interface ProfileDraft {
  id: string;
  name: string;
  description: string;
  extraRule: string | null;
  captureCurrent: boolean;
  personalTemplate?: boolean;
}

export interface WebDavConfig {
  url: string;
  username: string;
  password: string;
  remote_filename: string;
  encrypt_enabled: boolean;
  strip_mcp_secrets: boolean;
}

export interface WebDavSkill {
  name: string;
  source_type: "local" | "well-known" | "git";
  enabled_agents: AgentId[];
}

export interface WebDavPullPreview {
  fingerprint: string;
  encrypted: boolean;
  rules_changes: number;
  mcp_changes: number;
  scene_changes: number;
  theme_change: ThemeMode | null;
  language_change: LanguageMode | null;
  installed: WebDavSkill[];
  installable: WebDavSkill[];
  unavailable: WebDavSkill[];
}

export interface WebDavPullResult {
  backup_id: string;
  installed: string[];
  failed: { name: string; error: string }[];
}

export interface WebDavPushResult {
  bytes: number;
  encrypted: boolean;
  included: string[];
  excluded: string[];
}

export interface DesktopStatus {
  is_linux: boolean;
  executable: string;
  status: "installed" | "outdated_path" | "not_installed" | "unsupported";
}

/** 设置页使用：当前生效路径 + 默认路径 + hub.json 覆盖值 */
export interface AgentPathInfo {
  agent: AgentId;
  display_name: string;
  enabled: boolean;
  detected: boolean;
  rules: string;
  skills: string;
  mcp: string[];
  default_rules: string;
  default_skills: string;
  default_mcp: string;
  override_rules: string | null;
  override_skills: string | null;
  override_mcp: string | null;
}

// ---------------- 本机规则文件直编（Rust 端字段为 camelCase） ----------------

export interface LocalRuleInfo {
  agent: AgentId;
  displayName: string;
  path: string;
  displayPath: string;
  exists: boolean;
  isSymlink: boolean;
  symlinkTarget: string | null;
  symlinkTargetDisplay: string | null;
  content: string;
  enabled: boolean;
  detected: boolean;
}

export interface SaveLocalRuleReport {
  backupId: string;
  displayPath: string;
  unlinked: boolean;
}

// ---------------- MCP ----------------

export type McpTransport = "stdio" | "http" | "sse";

export interface McpServer {
  transport: McpTransport;
  command?: string;
  args?: string[];
  env?: Record<string, string>;
  url?: string;
  headers?: Record<string, string>;
}

/** servers.json 中的一条：服务定义 + 分发 Agent */
export interface McpEntry extends McpServer {
  agents: AgentId[];
}

export interface McpCatalog {
  version: number;
  servers: Record<string, McpEntry>;
}

export interface ParsedMcpServer {
  name: string | null;
  server: McpServer;
}

export interface McpHealth {
  name: string;
  status: "ok" | "error";
  latency_ms: number;
  tool_count: number | null;
  tools: string[];
  message: string | null;
}

// ---------------- 规则 ----------------

export interface RulesData {
  common: string;
  overrides: Partial<Record<AgentId, string>>;
}

export interface RulePreview {
  agent: AgentId;
  merged: string;
  target_path: string;
  current: string | null;
  diff: string;
}

// ---------------- Skills ----------------

export interface SkillInfo {
  name: string;
  title: string | null;
  description: string | null;
  path: string;
  has_skill_md: boolean;
  agents: AgentId[];
  modified: string | null;
}

export interface SkillDetail {
  skill_md: string | null;
  files: { path: string; size: number; readable: boolean }[];
}

export interface SkillInstallResult {
  installed: string[];
  backup_id: string | null;
}

export type SkillUpdateStatus = "up_to_date" | "update_available" | "local_newer" | "local_only" | "error";

export interface SkillUpdateItem {
  name: string;
  status: SkillUpdateStatus;
  source: {
    kind: "well_known" | "git" | "local";
    label: string;
    agent: AgentId | null;
    path: string | null;
    source: string | null;
    source_url: string | null;
    updated_at: string | null;
  };
  changes: { added: number; modified: number; removed: number; commits: number };
  error: string | null;
}

export interface SkillUpdatesReport {
  checked_at: string;
  skills: SkillUpdateItem[];
}

export interface SkillUpdateApplyResult {
  updated: string[];
  failed: { name: string; error: string }[];
  backup_id: string | null;
  needs_sync: boolean;
}

// ---------------- 同步 ----------------

export type FileAction = "create" | "modify" | "unchanged";
export type SkillAction =
  | "link"
  | "copy"
  | "update"
  | "adopt"
  | "overwrite"
  | "relink"
  | "remove"
  | "conflict"
  | "unchanged";
export type AgentStatus = "synced" | "pending" | "undetected" | "disabled";

export interface FileChange {
  category: "rules" | "mcp";
  path: string;
  display_path: string;
  action: FileAction;
  diff: string;
  note?: string;
}

export interface SkillChange {
  name: string;
  action: SkillAction;
  target: string;
  note?: string;
}

export interface AgentPlan {
  agent: AgentId;
  display_name: string;
  enabled: boolean;
  detected: boolean;
  status: AgentStatus;
  rules_path: string;
  skills_dir: string;
  mcp_paths: string[];
  files: FileChange[];
  skills: SkillChange[];
  warnings: string[];
  rules_synced: boolean;
  rules_exists: boolean;
  skills_desired: number;
  skills_synced: number;
  skills_local: number;
  mcp_desired: number;
  mcp_synced: number;
  mcp_local: number;
  pending: number;
}

export interface SyncPlan {
  generated_at: string;
  fingerprint: string;
  agents: AgentPlan[];
  total_changes: number;
}

export interface SyncReport {
  backup_id: string | null;
  files_written: string[];
  skill_ops: string[];
  warnings: string[];
}

export interface Overview {
  loom_home: string;
  agent_home: string;
  initialized: boolean;
  last_sync: string | null;
  plan: SyncPlan;
}

// ---------------- 导入 ----------------

export interface RuleCandidate {
  agents: AgentId[];
  path: string;
  content: string;
  modified: string | null;
  size: number;
}

export interface SkillSource {
  agents: AgentId[];
  path: string;
  display_path: string;
  modified: string | null;
  description: string | null;
  hash: string;
}

export interface SkillCandidate {
  name: string;
  sources: SkillSource[];
  recommended: number;
  identical: boolean;
  exists_in_loom: boolean;
  agents: AgentId[];
}

export interface McpVariant {
  server: McpServer;
  agents: AgentId[];
}

export interface McpCandidate {
  name: string;
  variants: McpVariant[];
  recommended: number;
  agents: AgentId[];
  exists_in_loom: boolean;
}

export interface ImportScan {
  rules: RuleCandidate[];
  skills: SkillCandidate[];
  mcp: McpCandidate[];
  warnings: string[];
}

export interface ImportSelection {
  rules_content: string | null;
  skills: { name: string; source_path: string; agents: AgentId[] }[];
  mcp: { name: string; server: McpServer; agents: AgentId[] }[];
}

export interface ImportReport {
  backup_id: string;
  rules_imported: boolean;
  skills_imported: number;
  mcp_imported: number;
}

// ---------------- 备份 ----------------

export type EntryKind = "missing" | "file" | "dir" | "symlink";

export interface BackupEntry {
  path: string;
  kind: EntryKind;
  stored?: string;
  link_target?: string;
  follow: boolean;
  label: string;
}

export interface BackupManifest {
  id: string;
  created_at: string;
  reason: string;
  entries: BackupEntry[];
}

export interface RestoreReport {
  restored: number;
  pre_restore_backup: string;
}
