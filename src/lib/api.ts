// 前端调用 Rust 命令的统一封装。
// 每个函数对应 src-tauri/src/commands.rs 中的一个 #[tauri::command]。

import { invoke } from "@tauri-apps/api/core";
import type {
  AgentId,
  AgentPathInfo,
  BackupManifest,
  HubConfig,
  LanguageMode,
  Locale,
  ImportReport,
  LocalRuleInfo,
  ImportScan,
  ImportSelection,
  McpCatalog,
  McpHealth,
  McpServer,
  Overview,
  ParsedMcpServer,
  ProfileDraft,
  ProfilePreset,
  RestoreReport,
  RulePreview,
  RulesData,
  SaveLocalRuleReport,
  SkillInfo,
  SkillDetail,
  SkillInstallResult,
  SkillUpdateApplyResult,
  SkillUpdatesReport,
  SyncPlan,
  SyncReport,
  ThemeMode,
  TrayAction,
  DesktopStatus,
  WebDavConfig,
  WebDavPullPreview,
  WebDavPullResult,
  WebDavPushResult,
} from "./types";

/** 是否运行在 Tauri 壳内（纯浏览器打开 vite 页面时为 false） */
export const inTauri = () => typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

/** 调用命令；Rust 端返回的错误是中文字符串，这里统一包装成 Error */
async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!inTauri()) {
    throw new Error("当前不在 Agent Loom 桌面环境中，请使用 `pnpm tauri dev` 启动");
  }
  try {
    return await invoke<T>(cmd, args);
  } catch (e) {
    throw new Error(typeof e === "string" ? e : String(e));
  }
}

export const api = {
  // 总览 & 设置
  getOverview: () => call<Overview>("get_overview"),
  getHub: () => call<HubConfig>("get_hub"),
  saveHub: (hub: HubConfig) => call<void>("save_hub", { hub }),
  setMinimizeToTray: (enabled: boolean) => call<void>("set_minimize_to_tray", { enabled }),
  setThemeMode: (theme: ThemeMode) => call<void>("set_theme_mode", { theme }),
  setLanguageMode: (language: LanguageMode) => call<void>("set_language_mode", { language }),
  setBrowserLocale: (locale: Locale) => call<void>("set_browser_locale", { locale }),
  takeTrayActions: () => call<TrayAction[]>("take_tray_actions"),
  saveProfile: (draft: ProfileDraft) => call<ProfilePreset>("save_profile", { ...draft }),
  deleteProfile: (id: string) => call<void>("delete_profile", { id }),
  applyProfile: (id: string) => call<{ backup_id: string }>("apply_profile", { id }),
  getWebDavConfig: () => call<WebDavConfig>("get_webdav_config"),
  saveWebDavConfig: (config: WebDavConfig) => call<WebDavConfig>("save_webdav_config", { config }),
  testWebDavConnection: () => call<string>("test_webdav_connection"),
  webDavPush: (passphrase: string | null) => call<WebDavPushResult>("webdav_push", { passphrase }),
  webDavPullPreview: (passphrase: string | null) => call<WebDavPullPreview>("webdav_pull_preview", { passphrase }),
  webDavPullApply: (passphrase: string | null, autoInstallMissingSkills: boolean, fingerprint: string) =>
    call<WebDavPullResult>("webdav_pull_apply", { passphrase, autoInstallMissingSkills, fingerprint }),
  getDesktopEntryStatus: () => call<DesktopStatus>("get_desktop_entry_status"),
  installDesktopEntry: () => call<DesktopStatus>("install_desktop_entry"),
  uninstallDesktopEntry: () => call<DesktopStatus>("uninstall_desktop_entry"),
  getAgentPaths: () => call<AgentPathInfo[]>("get_agent_paths"),

  // 规则
  getRules: () => call<RulesData>("get_rules"),
  saveRule: (agent: AgentId | null, content: string) => call<void>("save_rule", { agent, content }),
  previewRule: (agent: AgentId, common: string, overrideText: string | null) =>
    call<RulePreview>("preview_rule", { agent, common, overrideText }),

  // 本机规则文件直编
  readAgentLocalRule: (agent: AgentId) => call<LocalRuleInfo>("read_agent_local_rule", { agent }),
  saveAgentLocalRule: (agent: AgentId, content: string, unlinkSymlink: boolean) =>
    call<SaveLocalRuleReport>("save_agent_local_rule", { agent, content, unlinkSymlink }),

  // Skills
  listSkills: () => call<SkillInfo[]>("list_skills"),
  readSkillDetail: (name: string) => call<SkillDetail>("read_skill_detail", { name }),
  readSkillFile: (name: string, relPath: string) => call<string>("read_skill_file", { name, relPath }),
  installSkillFromUrl: (url: string, overwrite: boolean) =>
    call<SkillInstallResult>("install_skill_from_url", { url, overwrite }),
  saveSkillMatrix: (matrix: Record<string, AgentId[]>) => call<void>("save_skill_matrix", { matrix }),
  importSkill: (path: string, overwrite = false) => call<string>("import_skill", { path, overwrite }),
  deleteSkill: (name: string) => call<string>("delete_skill", { name }),
  checkSkillUpdates: () => call<SkillUpdatesReport>("check_skill_updates"),
  updateSkills: (names: string[]) => call<SkillUpdateApplyResult>("update_skills", { names }),

  // MCP
  getMcp: () => call<McpCatalog>("get_mcp"),
  saveMcp: (catalog: McpCatalog) => call<void>("save_mcp", { catalog }),
  parseMcpSnippet: (raw: string) => call<ParsedMcpServer[]>("parse_mcp_snippet", { raw }),
  importMcpServers: (entries: Record<string, McpServer>, overwrite: boolean) =>
    call<void>("import_mcp_servers", { entries, overwrite }),
  checkMcpHealth: (name: string) => call<McpHealth>("check_mcp_health", { name }),
  checkAllMcpHealth: () => call<McpHealth[]>("check_all_mcp_health"),

  // 导入 / 同步 / 备份
  scanImport: () => call<ImportScan>("scan_import"),
  applyImport: (selection: ImportSelection) => call<ImportReport>("apply_import", { selection }),
  planSync: (overwriteSkillConflicts = false) => call<SyncPlan>("plan_sync", { overwriteSkillConflicts }),
  applySync: (fingerprint: string, overwriteSkillConflicts = false) =>
    call<SyncReport>("apply_sync", { fingerprint, overwriteSkillConflicts }),
  listBackups: () => call<BackupManifest[]>("list_backups"),
  restoreBackup: (id: string) => call<RestoreReport>("restore_backup", { id }),
  deleteBackup: (id: string) => call<void>("delete_backup", { id }),
};

/** 把 RFC3339 时间格式化为本地可读字符串 */
export function fmtTime(s: string | null | undefined, locale: Locale): string {
  if (!s) return "—";
  const d = new Date(s);
  if (Number.isNaN(d.getTime())) return s;
  return d.toLocaleString(locale, { hour12: false });
}
