// Skills 技能库页：总库列表 + Agent 矩阵开关 + 搜索 / 按列全选 / 从文件夹导入。

import { Fragment, useEffect, useMemo, useRef, useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { AlertTriangle, ChevronDown, ChevronRight, Download, FolderPlus, Link2, RefreshCw, Search, Trash2 } from "lucide-react";
import { api, fmtTime } from "../lib/api";
import { useApp } from "../lib/app-context";
import { useHub } from "../lib/hooks";
import { AGENTS, type AgentId, type SkillInfo, type SkillUpdateApplyResult, type SkillUpdateItem, type SkillUpdateStatus, type SkillUpdatesReport } from "../lib/types";
import { agentColors, Badge, Button, Empty, Loading, MatrixCard, Modal, PageHeader } from "../components/ui";
import { useI18n } from "../lib/i18n";
import { SkillDetailDrawer, SkillLinkDialog } from "../components/SkillLibraryDialogs";

function groupSkills(skills: SkillInfo[]) {
  const byPrefix = new Map<string, SkillInfo[]>();
  for (const skill of skills) {
    const prefix = skill.name.includes("-") ? skill.name.split("-", 1)[0] : "";
    const rows = byPrefix.get(prefix) ?? [];
    rows.push(skill);
    byPrefix.set(prefix, rows);
  }
  const groups = Array.from(byPrefix).filter(([prefix, rows]) => prefix && rows.length >= 2);
  const other = Array.from(byPrefix).flatMap(([prefix, rows]) => !prefix || rows.length < 2 ? rows : []);
  groups.sort(([a], [b]) => a.localeCompare(b));
  if (other.length) groups.push(["", other]);
  return groups;
}

function GroupCheckbox({ checked, mixed, label, onChange }: {
  checked: boolean; mixed: boolean; label: string; onChange: () => void;
}) {
  const ref = useRef<HTMLInputElement>(null);
  useEffect(() => { if (ref.current) ref.current.indeterminate = mixed; }, [mixed]);
  return <input ref={ref} type="checkbox" checked={checked} aria-checked={mixed ? "mixed" : checked}
    aria-label={label} className="h-4 w-4 cursor-pointer accent-indigo-600" onChange={onChange} />;
}

const updateStatusLabels: Record<SkillUpdateStatus, { text: string; tone: "green" | "yellow" | "slate" | "red" }> = {
  up_to_date: { text: "已是最新", tone: "green" },
  update_available: { text: "可更新", tone: "yellow" },
  local_newer: { text: "可更新", tone: "yellow" },
  local_only: { text: "本地技能", tone: "slate" },
  error: { text: "检查失败", tone: "red" },
};

const canUpdateSkill = (status: SkillUpdateStatus) => status === "update_available" || status === "local_newer";

function SkillUpdateDetails({ item }: { item: SkillUpdateItem }) {
  const { t, diagnostic } = useI18n();
  const status = updateStatusLabels[item.status];
  const agent = AGENTS.find((a) => a.id === item.source.agent);
  const { added, modified, removed, commits } = item.changes;
  return (
    <div className="mt-1 flex flex-wrap items-center gap-1.5 text-xs text-slate-500 dark:text-slate-400">
      <span title={item.source.path ?? item.source.source_url ?? undefined}>
        <Badge tone="blue">{agent ? `${diagnostic(item.source.label)} · ${agent.short}` : diagnostic(item.source.label)}</Badge>
      </span>
      <Badge tone={status.tone}>{t(status.text)}</Badge>
      {canUpdateSkill(item.status) && (
        <span title={commits ? undefined : t("新增 {0}、修改 {1}、删除 {2}", added, modified, removed)}>
          {commits ? t("落后上游 {0} 次提交", commits) : t("{0} 个文件有变化", added + modified + removed)}
        </span>
      )}
      {item.error && <span className="break-words text-rose-700 dark:text-rose-300">{diagnostic(item.error)}</span>}
    </div>
  );
}

export default function SkillsPage() {
  const { t, diagnostic, locale } = useI18n();
  const { toast, refreshKey, refresh, openSync, navigate } = useApp();
  const [skills, setSkills] = useState<SkillInfo[] | null>(null);
  const [q, setQ] = useState("");
  const [importDir, setImportDir] = useState<string | null>(null);
  const [overwrite, setOverwrite] = useState(false);
  const [importing, setImporting] = useState(false);
  const [importError, setImportError] = useState<string | null>(null);
  const [drawer, setDrawer] = useState<string | null>(null);
  const [linkOpen, setLinkOpen] = useState(false);
  const [collapsed, setCollapsed] = useState<Set<string>>(() => new Set());
  const [checking, setChecking] = useState(false);
  const [updating, setUpdating] = useState(false);
  const [updateReport, setUpdateReport] = useState<SkillUpdatesReport | null>(null);
  const [updateResult, setUpdateResult] = useState<SkillUpdateApplyResult | null>(null);
  // 矩阵列只展示「设置」中已启用的 Agent；停用 Agent 的已有勾选会原样保留
  const { enabledAgents } = useHub();

  const load = () =>
    api
      .listSkills()
      .then(setSkills)
      .catch((e) => toast("error", e.message));
  useEffect(() => {
    load();
  }, [refreshKey]);

  const filtered = useMemo(() => {
    const kw = q.trim().toLowerCase();
    if (!skills) return [];
    if (!kw) return skills;
    return skills.filter((s) =>
      [s.name, s.title ?? "", s.description ?? ""].some((x) => x.toLowerCase().includes(kw)),
    );
  }, [skills, q]);
  const groups = useMemo(() => groupSkills(skills ?? []), [skills]);
  const filteredNames = new Set(filtered.map((skill) => skill.name));
  const visibleGroups = groups.filter(([, rows]) => rows.some((skill) => filteredNames.has(skill.name)));

  const checkedSkills = useMemo(() => {
    const names = new Set(skills?.map((s) => s.name));
    return new Map(updateReport?.skills.filter((s) => names.has(s.name)).map((s) => [s.name, s]));
  }, [skills, updateReport]);
  const checked = Array.from(checkedSkills.values());
  const available = checked.filter((s) => canUpdateSkill(s.status)).map((s) => s.name);
  const countStatus = (status: SkillUpdateStatus) => checked.filter((s) => s.status === status).length;

  const checkUpdates = async () => {
    setChecking(true);
    try {
      setUpdateReport(await api.checkSkillUpdates());
    } catch (e) {
      setUpdateReport(null);
      toast("error", (e as Error).message);
    } finally {
      setChecking(false);
    }
  };

  const applyUpdates = async (names: string[]) => {
    if (updating || checking || !names.length) return;
    setUpdating(true);
    setUpdateResult(null);
    try {
      const result = await api.updateSkills(names);
      setUpdateResult(result);
      if (result.updated.length > 0) {
        toast("success", t("已更新 {0} 个 Skill，备份编号 {1}", result.updated.length, result.backup_id));
      } else if (result.failed.length > 0) {
        toast("error", t("{0} 个 Skill 更新失败", result.failed.length));
      }
      // 更新命令会重新核对来源，已被外部更新到最新的 Skill 也从候选中移除。
      const failed = new Set(result.failed.map((item) => item.name));
      const completed = new Set(names.filter((name) => !failed.has(name)));
      setUpdateReport((previous) => previous && ({
        ...previous,
        skills: previous.skills.map((item) => completed.has(item.name) ? {
          ...item,
          status: item.source.kind === "local" ? "local_only" : "up_to_date",
          changes: { added: 0, modified: 0, removed: 0, commits: 0 },
          error: null,
        } : item),
      }));
      if (result.updated.length) refresh();
    } catch (e) {
      toast("error", (e as Error).message);
    } finally {
      setUpdating(false);
    }
  };

  /** 保存若干行的矩阵变更（立即写入 hub.json） */
  const saveRows = async (rows: Record<string, AgentId[]>) => {
    if (!skills) return;
    // 乐观更新
    setSkills((current) => current?.map((s) => (Object.hasOwn(rows, s.name) ? { ...s, agents: rows[s.name] } : s)) ?? null);
    try {
      await api.saveSkillMatrix(rows);
    } catch (e) {
      toast("error", (e as Error).message);
      load();
    }
  };

  const toggleCell = (s: SkillInfo, a: AgentId) => {
    const has = s.agents.includes(a);
    saveRows({ [s.name]: has ? s.agents.filter((x) => x !== a) : [...s.agents, a] });
  };

  /** 按列全选 / 取消（只作用于当前筛选结果） */
  const toggleColumn = (a: AgentId, targets = filtered) => {
    const allOn = targets.length > 0 && targets.every((s) => s.agents.includes(a));
    const rows = Object.fromEntries(targets.map((s) => [
      s.name, allOn ? s.agents.filter((x) => x !== a) : Array.from(new Set([...s.agents, a])),
    ]));
    saveRows(rows);
  };

  const chooseFolder = async () => {
    try {
      const dir = await openDialog({ directory: true, multiple: false, title: t("选择包含 SKILL.md 的 Skill 文件夹") });
      if (!dir || Array.isArray(dir)) return;
      setOverwrite(false);
      setImportError(null);
      setImportDir(dir);
    } catch (e) {
      toast("error", (e as Error).message);
    }
  };

  const importFolder = async () => {
    if (!importDir || importing) return;
    setImporting(true);
    setImportError(null);
    try {
      const name = await api.importSkill(importDir, overwrite);
      setUpdateReport((previous) => previous && ({ ...previous, skills: previous.skills.filter((item) => item.name !== name) }));
      setImportDir(null);
      toast("success", t("已导入 Skill：{0}", name));
      refresh();
    } catch (e) {
      setImportError((e as Error).message);
    } finally {
      setImporting(false);
    }
  };

  const closeImport = () => { if (!importing) setImportDir(null); };

  const remove = async (s: SkillInfo) => {
    if (!window.confirm(t("确定从总库删除 Skill「{0}」吗？\n删除前会自动备份；已分发的软链接会在下次同步时清理。", s.name))) return;
    try {
      const id = await api.deleteSkill(s.name);
      toast("success", t("已删除，备份 ID：{0}", id));
      refresh();
    } catch (e) {
      toast("error", (e as Error).message);
    }
  };

  return (
    <div>
      <PageHeader
        title={t("Skills 技能库")}
        desc={<>{t("总库目录下每个子目录是一个 Skill。勾选矩阵决定分发给哪些 Agent，同步时按单个 Skill 建软链（或受管复制）。")}</>}
        actions={
          <>
            <Button onClick={chooseFolder}>
              <FolderPlus className="h-4 w-4" /> {t("从文件夹导入")}
            </Button>
            <Button onClick={() => setLinkOpen(true)} disabled={updating}>
              <Link2 className="h-4 w-4" /> {t("从链接安装")}
            </Button>
            <Button variant="primary" onClick={openSync}>
              {t("预览并同步")}
            </Button>
          </>
        }
      />
      <div className="mb-3 flex flex-wrap items-center gap-2">
        <Button onClick={checkUpdates} loading={checking} disabled={updating || !skills?.length}>
          {!checking && <RefreshCw className="h-4 w-4" />} {t("检查更新")}
        </Button>
        <Button
          variant="primary"
          loading={updating}
          disabled={checking || available.length === 0}
          onClick={() => {
            if (window.confirm(t("确定更新 {0} 个 Skill？旧版会自动备份。", available.length))) applyUpdates(available);
          }}
        >
          {!updating && <Download className="h-4 w-4" />} {t("一键更新全部（{0}）", available.length)}
        </Button>
        {updateReport && (
          <p className="text-xs text-slate-600 dark:text-slate-300" role="status" title={t("检查时间 {0}", fmtTime(updateReport.checked_at, locale))}>
            {t("已检查")} {checked.length} {t("个技能 ·")} {available.length} {t("个可更新 ·")} {countStatus("up_to_date")} {t("个最新 ·")} {countStatus("local_only")} {t("个本地技能")}
            {countStatus("error") > 0 && t(" · {0} 个检查失败", countStatus("error"))}
          </p>
        )}
      </div>
      {updateResult && (
        <div role="status" className="mb-3 rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800/70 px-3 py-2 text-sm text-slate-700 dark:text-slate-200">
          <div className="flex flex-wrap items-center gap-2">
            <span>{updateResult.updated.length || updateResult.failed.length
              ? t("已更新 {0} 个 Skill · {1} 个失败", updateResult.updated.length, updateResult.failed.length)
              : t("所选 Skill 已是最新")}</span>
            {updateResult.backup_id && (
              <>
                <span>{t("备份编号")} <code>{updateResult.backup_id}</code></span>
                <Button size="sm" onClick={() => navigate("import", { importTab: "backup" })}>{t("查看备份与回滚")}</Button>
              </>
            )}
            {updateResult.needs_sync && <Button size="sm" onClick={openSync}>{t("预览并同步")}</Button>}
          </div>
          {updateResult.needs_sync && <p className="mt-1 text-xs text-slate-500 dark:text-slate-400">{t("部分 Agent 需要同步此更新。")}</p>}
          {updateResult.failed.length > 0 && (
            <ul className="mt-1 space-y-0.5 text-xs text-rose-700 dark:text-rose-300">
              {updateResult.failed.map(({ name, error }) => <li key={name}>{name}: {diagnostic(error)}</li>)}
            </ul>
          )}
        </div>
      )}
      <div className="mb-3 flex items-center gap-2">
        <div className="relative w-80">
          <Search className="absolute left-3 top-2.5 h-4 w-4 text-slate-400" />
          <input
            className="w-full rounded-lg border border-slate-300 dark:border-slate-600 py-2 pl-9 pr-3 text-sm focus:border-indigo-500 focus:outline-none"
            placeholder={t("搜索名称或描述…")}
            value={q}
            onChange={(e) => setQ(e.target.value)}
          />
        </div>
        {groups.length > 0 && (
          <div className="flex shrink-0 gap-1">
            <Button size="sm" variant="ghost" onClick={() => setCollapsed(new Set())}>{t("全部展开")}</Button>
            <Button size="sm" variant="ghost" onClick={() => setCollapsed(new Set(groups.map(([prefix]) => prefix)))}>{t("全部折叠")}</Button>
          </div>
        )}
        {enabledAgents.length < AGENTS.length && (
          <span className="text-xs text-slate-400">{t("已停用的 Agent 不显示在矩阵中（可在「设置」页启用）")}</span>
        )}
        {skills && (
          <span className="ml-auto text-sm text-slate-400">
            {t("共")} {skills.length} {t("个")}{q && t("，筛选出 {0} 个", filtered.length)}
          </span>
        )}
      </div>

      {!skills && <Loading />}
      {skills && skills.length === 0 && <Empty>{t("总库中还没有 Skill。可以「从文件夹导入」，或在「导入与备份」页扫描本机已有的 Skills。")}</Empty>}
      {skills && skills.length > 0 && (
        <MatrixCard label={t("Skills 分发矩阵")}>
          <table className="w-full text-sm">
            <thead className="bg-slate-50 dark:bg-slate-800/70 text-xs text-slate-500 dark:text-slate-400">
              <tr>
                <th scope="col" className="min-w-64 px-4 py-2.5 text-left font-medium">Skill</th>
                {enabledAgents.map((a) => {
                  const allOn = filtered.length > 0 && filtered.every((s) => s.agents.includes(a.id));
                  return (
                    <th key={a.id} scope="col" className="w-24 min-w-24 whitespace-nowrap px-2 py-2.5 text-center font-medium">
                      <div className="flex flex-col items-center gap-1">
                        <span className="agent-accent" style={agentColors(a)}>{a.short}</span>
                        <button className="text-[11px] text-indigo-600 dark:text-indigo-300 hover:underline" onClick={() => toggleColumn(a.id)}>
                          {allOn ? t("取消全部") : t("全选")}
                        </button>
                      </div>
                    </th>
                  );
                })}
                <th className="w-12" />
              </tr>
            </thead>
            <tbody className="divide-y divide-slate-100 dark:divide-slate-800">
              {visibleGroups.map(([prefix, rows]) => {
                const title = prefix ? prefix + "-*" : t("其他技能");
                const expanded = !collapsed.has(prefix);
                return (
                  <Fragment key={prefix}>
                    <tr className="bg-slate-100/80 dark:bg-slate-800/90">
                      <th scope="row" className="px-4 py-2 text-left">
                        <button type="button" aria-expanded={expanded} className="flex items-center gap-1.5 text-sm font-semibold text-slate-700 dark:text-slate-200"
                          onClick={() => setCollapsed((previous) => {
                            const next = new Set(previous);
                            if (next.has(prefix)) next.delete(prefix);
                            else next.add(prefix);
                            return next;
                          })}>
                          {expanded ? <ChevronDown className="h-4 w-4" /> : <ChevronRight className="h-4 w-4" />}
                          {title} <span className="ml-1 text-xs text-slate-500 dark:text-slate-400">({rows.length})</span>
                        </button>
                      </th>
                      {enabledAgents.map((agent) => {
                        const on = rows.filter((skill) => skill.agents.includes(agent.id)).length;
                        return <td key={agent.id} className="text-center">
                          <GroupCheckbox checked={on === rows.length} mixed={on > 0 && on < rows.length}
                            label={title + " · " + agent.name + t(" 整组选中")} onChange={() => toggleColumn(agent.id, rows)} />
                        </td>;
                      })}
                      <td />
                    </tr>
                    {expanded && rows.filter((skill) => filteredNames.has(skill.name)).map((s) => {
                      const update = checkedSkills.get(s.name);
                      return (
                        <tr key={s.name} className="hover:bg-slate-50/60 dark:hover:bg-slate-800/60">
                          <td className="px-4 py-2.5">
                            <div className="flex items-center gap-2">
                              <button type="button" onClick={() => setDrawer(s.name)}
                                className="font-mono font-medium text-indigo-700 dark:text-indigo-300 hover:underline">{s.name}</button>
                              {s.title && s.title !== s.name && <span className="text-xs text-slate-400">({s.title})</span>}
                              {!s.has_skill_md && (
                                <span className="inline-flex items-center gap-0.5 text-xs text-amber-600 dark:text-amber-300">
                                  <AlertTriangle className="h-3 w-3" /> {t("缺少 SKILL.md")}
                                </span>
                              )}
                            </div>
                            <div className="mt-0.5 line-clamp-2 text-xs text-slate-500 dark:text-slate-400" title={s.description ?? ""}>
                              {s.description || t("（无描述）")}
                            </div>
                            {update && <SkillUpdateDetails item={update} />}
                            <div className="mt-0.5 text-[11px] text-slate-400">{t("修改于")} {fmtTime(s.modified, locale)}</div>
                          </td>
                          {enabledAgents.map((a) => (
                            <td key={a.id} className="text-center">
                              <input
                                type="checkbox"
                                className="h-4 w-4 cursor-pointer accent-indigo-600"
                                checked={s.agents.includes(a.id)}
                                onChange={() => toggleCell(s, a.id)}
                              />
                            </td>
                          ))}
                          <td className="pr-3 text-right">
                            <div className="flex items-center justify-end gap-1 whitespace-nowrap">
                              {update && canUpdateSkill(update.status) && (
                                <Button size="sm" onClick={() => applyUpdates([s.name])} disabled={checking || updating}>{t("更新")}</Button>
                              )}
                              <button className="rounded p-1 text-slate-400 hover:bg-rose-50 dark:hover:bg-rose-950/55 hover:text-rose-600 dark:hover:text-rose-300" title={t("从总库删除")} onClick={() => remove(s)} disabled={updating}>
                                <Trash2 className="h-4 w-4" />
                              </button>
                            </div>
                          </td>
                        </tr>
                      );
                    })}
                  </Fragment>
                );
              })}
            </tbody>
          </table>
        </MatrixCard>
      )}
      {drawer && <SkillDetailDrawer key={drawer} name={drawer} onClose={() => setDrawer(null)} />}
      {linkOpen && <SkillLinkDialog onClose={() => setLinkOpen(false)} onInstall={(result) => {
        const installed = new Set(result.installed);
        setUpdateReport((previous) => previous && ({ ...previous, skills: previous.skills.filter((item) => !installed.has(item.name)) }));
        refresh();
      }} />}
      <Modal
        open={importDir !== null}
        onClose={closeImport}
        title={t("从文件夹导入 Skill")}
        width="max-w-lg"
        footer={
          <>
            <Button onClick={closeImport} disabled={importing}>{t("取消")}</Button>
            <Button variant="primary" onClick={importFolder} loading={importing}>{t("导入")}</Button>
          </>
        }
      >
        <div className="mb-4 break-all font-mono text-sm text-slate-600 dark:text-slate-300">{importDir}</div>
        <label className="flex items-center gap-2 text-sm text-slate-700 dark:text-slate-200">
          <input
            type="checkbox"
            className="h-4 w-4 shrink-0 accent-indigo-600"
            checked={overwrite}
            disabled={importing}
            onChange={(e) => {
              setOverwrite(e.target.checked);
              setImportError(null);
            }}
          />
          {t("覆盖已有同名 Skill（覆盖前会自动备份旧版）")}
        </label>
        {importError && <div className="mt-3 rounded-lg bg-rose-50 dark:bg-rose-950/55 p-3 text-sm text-rose-700 dark:text-rose-300">{diagnostic(importError)}</div>}
      </Modal>
    </div>
  );
}
