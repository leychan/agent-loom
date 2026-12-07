// 应用外壳：左侧导航 + 右侧工作区；同时承载全局 toast 与同步预览弹窗。

import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { CheckCircle2, FileText, Home, Info, Layers, Puzzle, RefreshCw, Server, XCircle, ArchiveRestore, Settings } from "lucide-react";
import { AppContext, type AppCtx, type ImportBackupTab, type PageId, type Toast } from "./lib/app-context";
import { api, inTauri } from "./lib/api";
import { useTheme } from "./lib/theme";
import { I18nContext, useLanguage } from "./lib/i18n";
import { SyncPreviewModal } from "./components/SyncPreview";
import { ProfileControls } from "./components/ProfileControls";
import { Loading } from "./components/ui";
import Dashboard from "./pages/Dashboard";

const RulesPage = lazy(() => import("./pages/Rules"));
const SkillsPage = lazy(() => import("./pages/Skills"));
const McpPage = lazy(() => import("./pages/Mcp"));
const ImportBackupPage = lazy(() => import("./pages/ImportBackup"));
const SettingsPage = lazy(() => import("./pages/Settings"));

const NAV: { id: PageId; label: string; icon: typeof Home }[] = [
  { id: "dashboard", label: "总览", icon: Home },
  { id: "rules", label: "规则管理", icon: FileText },
  { id: "skills", label: "Skills 技能库", icon: Puzzle },
  { id: "mcp", label: "MCP 服务", icon: Server },
  { id: "import", label: "导入与备份", icon: ArchiveRestore },
  { id: "settings", label: "设置", icon: Settings },
];

export default function App() {
  const [page, setPage] = useState<PageId>("dashboard");
  const [pendingImport, setPendingImport] = useState(false);
  const [importTab, setImportTab] = useState<ImportBackupTab>("import");
  const [syncOpen, setSyncOpen] = useState(false);
  const [profileRevision, setProfileRevision] = useState(0);
  const [switchingProfile, setSwitchingProfile] = useState(false);
  const profileInFlight = useRef(false);
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [refreshKey, setRefreshKey] = useState(0);

  const toast = useCallback((kind: Toast["kind"], text: string) => {
    const id = Date.now() + Math.random();
    setToasts((t) => [...t, { id, kind, text }]);
    setTimeout(() => setToasts((t) => t.filter((x) => x.id !== id)), kind === "error" ? 8000 : 4000);
  }, []);
  const showPreferenceError = useCallback((message: string) => toast("error", message), [toast]);
  const { theme, savingTheme, setTheme } = useTheme(refreshKey, showPreferenceError);
  const i18n = useLanguage(refreshKey, showPreferenceError);
  const { diagnostic, t } = i18n;

  const openSync = useCallback(() => setSyncOpen(true), []);

  const switchProfile = useCallback(async (id: string) => {
    if (!id || profileInFlight.current) return false;
    profileInFlight.current = true;
    setSwitchingProfile(true);
    try {
      const result = await api.applyProfile(id);
      toast("success", t("场景已切换，备份编号 ") + result.backup_id);
      setRefreshKey((key) => key + 1);
      // 即使旧预览仍在打开，也重新生成当前场景的 Diff。
      setProfileRevision((key) => key + 1);
      openSync();
      return true;
    } catch (error) {
      toast("error", (error as Error).message);
      return false;
    } finally {
      profileInFlight.current = false;
      setSwitchingProfile(false);
    }
  }, [openSync, toast, t]);

  const trayHandlersRef = useRef({ openSync, switchProfile, toast });
  trayHandlersRef.current = { openSync, switchProfile, toast };

  useEffect(() => {
    if (!inTauri()) return;
    let active = true;
    let unlisten: (() => void) | undefined;
    let pending = Promise.resolve();
    const drain = () => {
      pending = pending.then(async () => {
        if (!active) return;
        for (const action of await api.takeTrayActions()) {
          if (!active) return;
          if (action.kind === "switch_profile") await trayHandlersRef.current.switchProfile(action.id);
          else trayHandlersRef.current.openSync();
        }
      }).catch((error: Error) => { if (active) trayHandlersRef.current.toast("error", error.message); });
    };
    // 监听绑定在窗口整个生命周期，避免窗口按需重建首帧读取语言配置导致重订阅、丢失已取出的托盘动作。
    // 先注册监听再 drain：窗口重建时由挂载 drain 消费，窗口已存在时由事件唤醒消费；后端原子清空不会重复执行。
    listen("agent-loom-tray-action", drain).then((stop) => {
      if (!active) { stop(); return; }
      unlisten = stop;
      drain();
    }).catch((error: Error) => { if (active) trayHandlersRef.current.toast("error", error.message); });
    return () => { active = false; unlisten?.(); };
  }, []);

  const ctx: AppCtx = useMemo(
    () => ({
      page,
      navigate: (p, opts) => {
        setPage(p);
        if (p === "import" && (page !== "import" || opts)) {
          setImportTab(opts?.startImport ? "import" : opts?.importTab ?? "import");
          setPendingImport(!!opts?.startImport);
        }
      },
      pendingImport,
      clearPendingImport: () => setPendingImport(false),
      openSync,
      switchProfile,
      switchingProfile,
      theme,
      savingTheme,
      setTheme,
      toast,
      refreshKey,
      refresh: () => setRefreshKey((k) => k + 1),
    }),
    [page, pendingImport, openSync, switchProfile, switchingProfile, theme, savingTheme, setTheme, toast, refreshKey],
  );

  return (
    <I18nContext.Provider value={i18n}>
    <AppContext.Provider value={ctx}>
      <div className="flex h-full">
        {/* 左侧导航 */}
        <aside className="flex w-56 shrink-0 flex-col border-r border-slate-200 dark:border-slate-700 bg-white dark:bg-slate-950">
          <div className="flex items-center gap-2.5 px-5 py-5">
            <div className="flex h-9 w-9 items-center justify-center rounded-xl bg-gradient-to-br from-indigo-500 to-sky-500 text-white shadow">
              <Layers className="h-5 w-5" />
            </div>
            <div>
              <div className="text-base font-bold text-slate-800 dark:text-slate-100">Agent Loom</div>
              <div className="text-[11px] text-slate-400">{t("多 Agent 配置统一管理")}</div>
            </div>
          </div>
          <ProfileControls />
          <nav className="flex-1 space-y-0.5 px-3">
            {NAV.map((n) => {
              const Icon = n.icon;
              const active = page === n.id;
              return (
                <button
                  key={n.id}
                  onClick={() => ctx.navigate(n.id)}
                  className={`flex w-full items-center gap-2.5 rounded-lg px-3 py-2 text-sm transition-colors ${
                    active ? "bg-indigo-50 dark:bg-indigo-950/60 font-medium text-indigo-700 dark:text-indigo-300" : "text-slate-600 dark:text-slate-300 hover:bg-slate-50 dark:hover:bg-slate-800/70"
                  }`}
                >
                  <Icon className="h-4 w-4" />
                  {t(n.label)}
                </button>
              );
            })}
          </nav>
          <div className="p-3">
            <button
              onClick={() => setSyncOpen(true)}
              className="flex w-full items-center justify-center gap-2 rounded-lg bg-indigo-600 px-3 py-2 text-sm font-medium text-white hover:bg-indigo-700"
            >
              <RefreshCw className="h-4 w-4" /> {t("预览并同步")}
            </button>
          </div>
        </aside>

        {/* 右侧工作区 */}
        <main className="min-w-0 flex-1 overflow-auto">
          {!inTauri() && (
            <div className="m-4 flex items-center gap-2 rounded-lg bg-amber-50 dark:bg-amber-950/50 p-3 text-sm text-amber-800 dark:text-amber-300">
              <Info className="h-4 w-4" /> {t("当前在浏览器中预览界面，数据接口不可用。请使用")} <code>pnpm tauri dev</code> {t("启动桌面应用。")}
            </div>
          )}
          <div className="mx-auto max-w-7xl p-6">
            <Suspense fallback={<Loading />}>
            {page === "dashboard" && <Dashboard />}
            {page === "rules" && <RulesPage />}
            {page === "skills" && <SkillsPage />}
            {page === "mcp" && <McpPage />}
            {page === "import" && <ImportBackupPage tab={importTab} onTabChange={setImportTab} />}
            {page === "settings" && <SettingsPage />}
            </Suspense>
          </div>
        </main>
      </div>

      {syncOpen && <SyncPreviewModal key={profileRevision} onClose={() => setSyncOpen(false)} />}

      {/* 全局提示 */}
      <div className="pointer-events-none fixed bottom-5 right-5 z-50 flex w-96 flex-col gap-2">
        {toasts.map((t) => (
          <div
            key={t.id}
            className={`pointer-events-auto flex items-start gap-2 rounded-xl px-4 py-3 text-sm shadow-lg ${
              t.kind === "success" ? "bg-emerald-600 dark:bg-emerald-800 text-white" : t.kind === "error" ? "bg-rose-600 dark:bg-rose-800 text-white" : "bg-slate-800 dark:bg-slate-700 text-white"
            }`}
          >
            {t.kind === "success" ? <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0" /> : t.kind === "error" ? <XCircle className="mt-0.5 h-4 w-4 shrink-0" /> : <Info className="mt-0.5 h-4 w-4 shrink-0" />}
            <span className="break-words">{t.kind === "error" ? diagnostic(t.text) : t.text}</span>
          </div>
        ))}
      </div>
    </AppContext.Provider>
    </I18nContext.Provider>
  );
}
