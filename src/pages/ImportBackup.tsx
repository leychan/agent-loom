// 导入与备份页：
// 1. 扫描导入向导：只读扫描本机已启用的 Agent，选择规则来源、解决同名 Skill 冲突、勾选 MCP，确认后写入真源目录；
// 2. 备份与回滚：列出每次同步 / 导入前的自动备份，支持一键恢复。
// 3. WebDAV 同步：配置、推送及预览后拉取总库。

import { lazy, Suspense, useEffect, useRef, useState, type KeyboardEvent } from "react";
import { ArchiveRestore, ChevronDown, ChevronRight, FolderSearch, History, Trash2, Star } from "lucide-react";
import { api, fmtTime } from "../lib/api";
import { useApp, type ImportBackupTab } from "../lib/app-context";
import type { BackupManifest, ImportScan, ImportSelection, McpServer } from "../lib/types";
import { useI18n } from "../lib/i18n";
import { AgentChip, Badge, Button, Card, Empty, Loading, PageHeader } from "../components/ui";

const WebDavSettings = lazy(() => import("../components/WebDavSettings").then((module) => ({ default: module.WebDavSettings })));
const TABS = [
  ["import", "扫描导入"],
  ["backup", "备份回滚"],
  ["webdav", "WebDAV 同步"],
] as const;

function mcpSummary(s: McpServer) {
  if (s.transport === "stdio") return [s.command, ...(s.args ?? [])].filter(Boolean).join(" ");
  return s.url ?? "";
}

/** 扫描导入向导 */
function ImportWizard() {
  const { t, diagnostic, locale } = useI18n();
  const { toast, refresh, pendingImport, clearPendingImport, openSync } = useApp();
  const [scan, setScan] = useState<ImportScan | null>(null);
  const [scanning, setScanning] = useState(false);
  const [applying, setApplying] = useState(false);
  // 用户选择
  const [ruleIdx, setRuleIdx] = useState<number>(-1); // -1 = 不导入
  const [skillPick, setSkillPick] = useState<Record<string, number | null>>({}); // null = 不导入
  const [mcpPick, setMcpPick] = useState<Record<string, number | null>>({});
  const [openRule, setOpenRule] = useState<number | null>(null);
  const handledAutoScan = useRef(false);

  const doScan = async () => {
    setScanning(true);
    try {
      const s = await api.scanImport();
      setScan(s);
      // 默认值：规则选第一个；Skills 选推荐（最新）来源，但已存在于总库的默认不导入；MCP 选推荐变体
      setRuleIdx(s.rules.length > 0 ? 0 : -1);
      setSkillPick(Object.fromEntries(s.skills.map((k) => [k.name, k.exists_in_loom ? null : k.recommended])));
      setMcpPick(Object.fromEntries(s.mcp.map((m) => [m.name, m.exists_in_loom ? null : m.recommended])));
    } catch (e) {
      toast("error", (e as Error).message);
    } finally {
      setScanning(false);
    }
  };

  useEffect(() => {
    if (!pendingImport) {
      handledAutoScan.current = false;
      return;
    }
    // 首页跳转只触发一次自动扫描，避免开发模式重复执行 effect 时发出两个请求。
    if (handledAutoScan.current) return;
    handledAutoScan.current = true;
    clearPendingImport();
    doScan();
  }, [pendingImport]);

  const apply = async () => {
    if (!scan) return;
    const sel: ImportSelection = {
      rules_content: ruleIdx >= 0 ? scan.rules[ruleIdx].content : null,
      skills: scan.skills
        .filter((s) => skillPick[s.name] != null)
        .map((s) => ({ name: s.name, source_path: s.sources[skillPick[s.name]!].path, agents: s.agents })),
      mcp: scan.mcp
        .filter((m) => mcpPick[m.name] != null)
        .map((m) => ({ name: m.name, server: m.variants[mcpPick[m.name]!].server, agents: m.agents })),
    };
    if (!sel.rules_content && sel.skills.length === 0 && sel.mcp.length === 0) {
      toast("info", t("没有选择任何内容"));
      return;
    }
    setApplying(true);
    try {
      const r = await api.applyImport(sel);
      toast("success", t("导入完成：规则 {0}、Skills {1}、MCP {2}（导入前备份 {3}）", r.rules_imported ? "1" : "0", r.skills_imported, r.mcp_imported, r.backup_id));
      setScan(null);
      refresh();
    } catch (e) {
      toast("error", (e as Error).message);
    } finally {
      setApplying(false);
    }
  };

  if (!scan) {
    return (
      <Card className="p-8 text-center">
        <FolderSearch className="mx-auto h-10 w-10 text-indigo-400" />
        <div className="mt-3 font-semibold text-slate-700 dark:text-slate-200">{t("扫描本机 Agent 配置")}</div>
        <p className="mx-auto mt-1 max-w-lg text-sm text-slate-500 dark:text-slate-400">
          {t("扫描已启用 Agent 的规则、Skills 与 MCP。确认后才会写入总库。")}
        </p>
        <Button variant="primary" className="mt-4" onClick={doScan} loading={scanning}>
          {t("开始扫描")}
        </Button>
      </Card>
    );
  }

  const selectedCount =
    (ruleIdx >= 0 ? 1 : 0) + Object.values(skillPick).filter((v) => v != null).length + Object.values(mcpPick).filter((v) => v != null).length;

  return (
    <div className="space-y-4">
      {scan.warnings.length > 0 && (
        <div className="rounded-lg bg-amber-50 dark:bg-amber-950/50 p-3 text-xs text-amber-800 dark:text-amber-300">
          {scan.warnings.map((w, i) => (
            <div key={i}>{diagnostic(w)}</div>
          ))}
        </div>
      )}

      {/* 规则来源 */}
      <Card className="p-4">
        <div className="mb-2 font-semibold text-slate-700 dark:text-slate-200">{t("① 规则来源（作为公共规则）")}</div>
        {scan.rules.length === 0 && <div className="text-sm text-slate-400">{t("未发现规则文件。")}</div>}
        <div className="space-y-1.5">
          {scan.rules.map((r, i) => (
            <div key={r.path} className="rounded-lg border border-slate-200 dark:border-slate-700">
              <label className="flex cursor-pointer items-center gap-2.5 px-3 py-2 text-sm">
                <input type="radio" checked={ruleIdx === i} onChange={() => setRuleIdx(i)} />
                <span className="flex gap-1">{r.agents.map((a) => <AgentChip key={a} id={a} />)}</span>
                <span className="font-mono text-xs text-slate-600 dark:text-slate-300">{r.path}</span>
                <span className="text-xs text-slate-400">· {r.size} {t("字节 ·")} {fmtTime(r.modified, locale)}</span>
                <button className="ml-auto text-xs text-indigo-600 dark:text-indigo-300 hover:underline" onClick={(e) => { e.preventDefault(); setOpenRule(openRule === i ? null : i); }}>
                  {openRule === i ? t("收起") : t("查看内容")}
                </button>
              </label>
              {openRule === i && <pre className="max-h-64 overflow-auto whitespace-pre-wrap border-t border-slate-100 dark:border-slate-800 bg-slate-50 dark:bg-slate-800/70 p-3 text-xs text-slate-600 dark:text-slate-300">{r.content}</pre>}
            </div>
          ))}
          <label className="flex cursor-pointer items-center gap-2.5 px-3 py-1 text-sm text-slate-500 dark:text-slate-400">
            <input type="radio" checked={ruleIdx === -1} onChange={() => setRuleIdx(-1)} /> {t("不导入规则")}
          </label>
        </div>
      </Card>

      {/* Skills */}
      <Card className="p-4">
        <div className="mb-2 font-semibold text-slate-700 dark:text-slate-200">{t("Skills（{0} 个）", scan.skills.length)}</div>
        {scan.skills.length === 0 && <div className="text-sm text-slate-400">{t("未发现 Skill。")}</div>}
        <div className="divide-y divide-slate-100 dark:divide-slate-800">
          {scan.skills.map((s) => {
            const pick = skillPick[s.name];
            const conflict = s.sources.length > 1 && !s.identical;
            return (
              <div key={s.name} className="py-2.5">
                <div className="flex items-center gap-2 text-sm">
                  <input
                    type="checkbox"
                    className="accent-indigo-600"
                    checked={pick != null}
                    onChange={(e) => setSkillPick({ ...skillPick, [s.name]: e.target.checked ? s.recommended : null })}
                  />
                  <span className="font-mono font-medium text-slate-800 dark:text-slate-100">{s.name}</span>
                  {conflict && <Badge tone="yellow">{t("同名冲突 ·")} {s.sources.length} {t("个版本")}</Badge>}
                  {s.sources.length > 1 && s.identical && <Badge tone="green">{t("多处内容一致")}</Badge>}
                  {s.exists_in_loom && <Badge tone="violet">{t("总库已存在（导入将覆盖）")}</Badge>}
                  <span className="ml-auto flex gap-1">{s.agents.map((a) => <AgentChip key={a} id={a} />)}</span>
                </div>
                {conflict ? (
                  <div className="ml-6 mt-1.5 space-y-1">
                    {s.sources.map((src, i) => (
                      <label key={src.path} className="flex cursor-pointer items-center gap-2 text-xs">
                        <input type="radio" disabled={pick == null} checked={pick === i} onChange={() => setSkillPick({ ...skillPick, [s.name]: i })} />
                        <span className="flex gap-1">{src.agents.map((a) => <AgentChip key={a} id={a} />)}</span>
                        <span className="font-mono text-slate-600 dark:text-slate-300">{src.display_path}</span>
                        <span className="text-slate-400">{t("修改于")} {fmtTime(src.modified, locale)}</span>
                        {i === s.recommended && (
                          <span className="inline-flex items-center gap-0.5 text-amber-600 dark:text-amber-300">
                            <Star className="h-3 w-3" /> {t("推荐（最新）")}
                          </span>
                        )}
                      </label>
                    ))}
                  </div>
                ) : (
                  <div className="ml-6 mt-0.5 truncate text-xs text-slate-400">{s.sources[0].description || s.sources[0].display_path}</div>
                )}
              </div>
            );
          })}
        </div>
      </Card>

      {/* MCP */}
      <Card className="p-4">
        <div className="mb-2 font-semibold text-slate-700 dark:text-slate-200">{t("MCP 服务（{0} 个，已按名称与定义去重）", scan.mcp.length)}</div>
        {scan.mcp.length === 0 && <div className="text-sm text-slate-400">{t("未发现 MCP 服务。")}</div>}
        <div className="divide-y divide-slate-100 dark:divide-slate-800">
          {scan.mcp.map((m) => {
            const pick = mcpPick[m.name];
            return (
              <div key={m.name} className="py-2.5">
                <div className="flex items-center gap-2 text-sm">
                  <input
                    type="checkbox"
                    className="accent-indigo-600"
                    checked={pick != null}
                    onChange={(e) => setMcpPick({ ...mcpPick, [m.name]: e.target.checked ? m.recommended : null })}
                  />
                  <span className="font-mono font-medium text-slate-800 dark:text-slate-100">{m.name}</span>
                  {m.variants.length > 1 && <Badge tone="yellow">{t("定义不一致 ·")} {m.variants.length} {t("个版本")}</Badge>}
                  {m.exists_in_loom && <Badge tone="violet">{t("总库已存在（导入将覆盖）")}</Badge>}
                </div>
                <div className="ml-6 mt-1 space-y-1">
                  {m.variants.map((v, i) => (
                    <label key={i} className="flex cursor-pointer items-center gap-2 text-xs">
                      {m.variants.length > 1 && (
                        <input type="radio" disabled={pick == null} checked={pick === i} onChange={() => setMcpPick({ ...mcpPick, [m.name]: i })} />
                      )}
                      <Badge tone={v.server.transport === "stdio" ? "slate" : "blue"}>{v.server.transport}</Badge>
                      <span className="max-w-md truncate font-mono text-slate-600 dark:text-slate-300">{mcpSummary(v.server)}</span>
                      <span className="flex gap-1">{v.agents.map((a) => <AgentChip key={a} id={a} />)}</span>
                      {m.variants.length > 1 && i === m.recommended && <span className="text-amber-600 dark:text-amber-300">{t("推荐（使用最多）")}</span>}
                    </label>
                  ))}
                </div>
              </div>
            );
          })}
        </div>
      </Card>

      <div className="sticky bottom-0 flex items-center justify-end gap-2 rounded-xl border border-slate-200 dark:border-slate-700 bg-white/95 dark:bg-slate-900/95 p-3 shadow-sm backdrop-blur">
        <span className="mr-auto text-sm text-slate-500 dark:text-slate-400">{t("已选择")} {selectedCount} {t("项，写入前会自动备份真源目录中将被覆盖的内容。")}</span>
        <Button onClick={doScan} loading={scanning}>
          {t("重新扫描")}
        </Button>
        <Button variant="primary" onClick={apply} loading={applying}>
          {t("确认导入到真源目录")}
        </Button>
        <Button variant="ghost" onClick={openSync}>
          {t("预览并同步")}
        </Button>
      </div>
    </div>
  );
}

/** 备份与回滚列表 */
function BackupList() {
  const { t, diagnostic, locale } = useI18n();
  const { toast, refreshKey, refresh } = useApp();
  const [list, setList] = useState<BackupManifest[] | null>(null);
  const [open, setOpen] = useState<Record<string, boolean>>({});
  const [busy, setBusy] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    api
      .listBackups()
      .then((backups) => { if (active) setList(backups); })
      .catch((e: Error) => { if (active) toast("error", e.message); });
    return () => { active = false; };
  }, [refreshKey]);

  const restore = async (b: BackupManifest) => {
    if (!window.confirm(t("确定回滚到「{0}」的备份吗？\n将恢复 {1} 个路径；当前状态会先自动备份，可再次撤销。", fmtTime(b.created_at, locale), b.entries.length))) return;
    setBusy(b.id);
    try {
      const r = await api.restoreBackup(b.id);
      toast("success", t("已恢复 {0} 个路径；回滚前状态已备份为 {1}", r.restored, r.pre_restore_backup));
      refresh();
    } catch (e) {
      toast("error", (e as Error).message);
    } finally {
      setBusy(null);
    }
  };

  const remove = async (b: BackupManifest) => {
    if (!window.confirm(t("确定删除备份 {0} 吗？删除后无法用它回滚。", b.id))) return;
    try {
      await api.deleteBackup(b.id);
      refresh();
    } catch (e) {
      toast("error", (e as Error).message);
    }
  };

  if (!list) return <Loading />;
  if (list.length === 0) return <Empty>{t("还没有备份。每次同步或导入前都会自动创建备份。")}</Empty>;

  const kindText = { missing: t("原本不存在"), file: t("文件"), dir: t("目录"), symlink: t("软链接") } as const;

  return (
    <div className="space-y-2">
      {list.map((b) => (
        <Card key={b.id}>
          <div className="flex items-center gap-3 px-4 py-3">
            <button onClick={() => setOpen({ ...open, [b.id]: !open[b.id] })} className="text-slate-400">
              {open[b.id] ? <ChevronDown className="h-4 w-4" /> : <ChevronRight className="h-4 w-4" />}
            </button>
            <History className="h-4 w-4 text-slate-400" />
            <div>
              <div className="text-sm font-medium text-slate-700 dark:text-slate-200">{fmtTime(b.created_at, locale)}</div>
              <div className="text-xs text-slate-400">
                {diagnostic(b.reason)} · {b.entries.length} {t("个路径 ·")} <span className="font-mono">{b.id}</span>
              </div>
            </div>
            <div className="ml-auto flex gap-2">
              <Button size="sm" variant="primary" onClick={() => restore(b)} loading={busy === b.id}>
                <ArchiveRestore className="h-3.5 w-3.5" /> {t("一键恢复")}
              </Button>
              <Button size="sm" variant="ghost" onClick={() => remove(b)}>
                <Trash2 className="h-3.5 w-3.5" />
              </Button>
            </div>
          </div>
          {open[b.id] && (
            <div className="border-t border-slate-100 dark:border-slate-800 px-4 py-2">
              <table className="w-full text-xs">
                <tbody>
                  {b.entries.map((e) => (
                    <tr key={e.path} className="border-b border-slate-50 dark:border-slate-800/70 last:border-0">
                      <td className="py-1 pr-3 text-slate-500 dark:text-slate-400">{diagnostic(e.label)}</td>
                      <td className="py-1 pr-3 font-mono text-slate-600 dark:text-slate-300">{e.path}</td>
                      <td className="py-1 text-right text-slate-400">{kindText[e.kind]}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </Card>
      ))}
    </div>
  );
}

export default function ImportBackupPage({ tab, onTabChange }: {
  tab: ImportBackupTab;
  onTabChange: (tab: ImportBackupTab) => void;
}) {
  const { t } = useI18n();
  const [visitedWebDav, setVisitedWebDav] = useState(false);
  useEffect(() => {
    if (tab === "webdav") setVisitedWebDav(true);
  }, [tab]);

  const handleTabKeys = (event: KeyboardEvent<HTMLButtonElement>, index: number) => {
    let next: number;
    switch (event.key) {
      case "ArrowLeft": next = (index - 1 + TABS.length) % TABS.length; break;
      case "ArrowRight": next = (index + 1) % TABS.length; break;
      case "Home": next = 0; break;
      case "End": next = TABS.length - 1; break;
      default: return;
    }
    event.preventDefault();
    const [id] = TABS[next];
    onTabChange(id);
    document.getElementById("import-backup-tab-" + id)?.focus();
  };

  return (
    <div>
      <PageHeader title={t("导入与备份")} desc={t("导入本机 Agent 配置、查看备份或使用 WebDAV 同步总库。")} />
      <div role="tablist" aria-label={t("导入与备份")} className="mb-4 flex gap-1 border-b border-slate-200 dark:border-slate-700">
        {TABS.map(([id, label], index) => (
          <button
            key={id}
            id={"import-backup-tab-" + id}
            type="button"
            role="tab"
            aria-selected={tab === id}
            aria-controls={"import-backup-panel-" + id}
            tabIndex={tab === id ? 0 : -1}
            onClick={() => onTabChange(id)}
            onKeyDown={(event) => handleTabKeys(event, index)}
            className={`-mb-px border-b-2 px-4 py-2 text-sm ${tab === id ? "border-indigo-600 font-medium text-indigo-700 dark:text-indigo-300" : "border-transparent text-slate-500 dark:text-slate-400 hover:text-slate-700 dark:hover:text-slate-200"}`}
          >
            {t(label)}
          </button>
        ))}
      </div>
      <section role="tabpanel" id="import-backup-panel-import" aria-labelledby="import-backup-tab-import" hidden={tab !== "import"}>
        {tab === "import" && <ImportWizard />}
      </section>
      <section role="tabpanel" id="import-backup-panel-backup" aria-labelledby="import-backup-tab-backup" hidden={tab !== "backup"}>
        {/* 每次进入都重新读取快照，WebDAV 拉取产生的备份也会即时显示。 */}
        {tab === "backup" && <BackupList />}
      </section>
      <section role="tabpanel" id="import-backup-panel-webdav" aria-labelledby="import-backup-tab-webdav" hidden={tab !== "webdav"}>
        {/* 查看备份后返回时保留未保存的配置与本次拉取结果。 */}
        {(tab === "webdav" || visitedWebDav) && (
          <Suspense fallback={<Loading />}><WebDavSettings onViewBackups={() => onTabChange("backup")} /></Suspense>
        )}
      </section>
    </div>
  );
}
