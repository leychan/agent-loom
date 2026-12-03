// 规则管理页，两种模式：
// 1. 总库规则：编辑 ~/.agent-loom 中的公共规则 + 各 Agent 专属补充，经「预览并同步」分发；
// 2. 本机文件直编：直接读写某个 Agent 的本机规则文件（保存前自动备份，可断开软链）。
// 两种模式下都只列出「设置」页中已启用的 Agent。

import { useEffect, useMemo, useRef, useState } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { Save, Link2, Copy, Info, RefreshCw, AlertTriangle } from "lucide-react";
import { api } from "../lib/api";
import { useApp } from "../lib/app-context";
import { useHub } from "../lib/hooks";
import { AGENTS, type AgentId, type LocalRuleInfo, type RulePreview } from "../lib/types";
import { agentColors, AgentChip, Badge, Button, Card, Empty, Loading, PageHeader } from "../components/ui";
import { useI18n } from "../lib/i18n";
import { DiffView } from "../components/DiffView";

type RulesMode = "library" | "local";
type AgentMeta = (typeof AGENTS)[number];

/** Agent Loom 合并规则时插入的分隔标记（与 Rust 端 rules.rs 保持一致） */
const OVERRIDE_MARKER = "<!-- agent-loom:override";

/** 拆分由 Agent Loom 生成的合并规则：返回公共部分与专属补充部分 */
function splitMerged(text: string): { common: string; override: string | null } {
  const pos = text.indexOf(OVERRIDE_MARKER);
  if (pos < 0) return { common: text, override: null };
  const common = text.slice(0, pos).trimEnd();
  const lines = text.slice(pos).split("\n");
  let i = 0;
  while (i < lines.length && lines[i].trimStart().startsWith("<!--")) i++;
  const body = lines.slice(i).join("\n").trim();
  return { common: common ? common + "\n" : "", override: body || null };
}

/** Markdown 预览区 */
function MdPreview({ text, height = "h-[520px]" }: { text: string; height?: string }) {
  const { t } = useI18n();
  return (
    <div className={`md-preview ${height} overflow-auto rounded-lg border border-slate-200 dark:border-slate-700 p-4`}>
      {text.trim() ? <ReactMarkdown remarkPlugins={[remarkGfm]}>{text}</ReactMarkdown> : <div className="text-slate-400">{t("（空）")}</div>}
    </div>
  );
}

// ===========================================================================
// 模式一：总库规则（公共 + 专属补充）
// ===========================================================================

type Target = "common" | AgentId;
type ViewMode = "edit" | "preview" | "merged" | "diff";

function LibraryRules({ agents, onSwitchLocal }: { agents: AgentMeta[]; onSwitchLocal: () => void }) {
  const { t } = useI18n();
  const { toast, refreshKey, refresh, navigate } = useApp();
  const [loaded, setLoaded] = useState(false);
  // 磁盘上的已保存内容
  const [saved, setSaved] = useState<{ common: string; overrides: Partial<Record<AgentId, string>> }>({ common: "", overrides: {} });
  // 编辑中的草稿
  const [draft, setDraft] = useState<{ common: string; overrides: Partial<Record<AgentId, string>> }>({ common: "", overrides: {} });
  const [target, setTarget] = useState<Target>("common");
  const [mode, setMode] = useState<ViewMode>("edit");
  // 合并结果 / Diff 针对哪个 Agent（只在已启用 Agent 中选择）
  const [previewAgent, setPreviewAgent] = useState<AgentId>(agents[0]?.id ?? "claude");
  const [preview, setPreview] = useState<RulePreview | null>(null);
  const [saving, setSaving] = useState(false);
  const timer = useRef<number | undefined>(undefined);

  useEffect(() => {
    api
      .getRules()
      .then((r) => {
        setSaved({ common: r.common, overrides: r.overrides });
        setDraft({ common: r.common, overrides: { ...r.overrides } });
        setLoaded(true);
      })
      .catch((e) => toast("error", e.message));
  }, [refreshKey]);

  // 启用列表变化后，确保当前选择仍然有效
  useEffect(() => {
    if (agents.length && !agents.some((a) => a.id === previewAgent)) setPreviewAgent(agents[0].id);
    if (target !== "common" && !agents.some((a) => a.id === target)) setTarget("common");
  }, [agents]);

  // 切换到某个 Agent 的专属补充时，预览 Agent 跟随
  useEffect(() => {
    if (target !== "common") setPreviewAgent(target);
  }, [target]);

  // 草稿变化后，防抖重新计算合并结果与 Diff（基于未保存内容实时计算）
  useEffect(() => {
    if (!loaded || (mode !== "merged" && mode !== "diff") || agents.length === 0) return;
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => {
      api
        .previewRule(previewAgent, draft.common, draft.overrides[previewAgent] ?? null)
        .then(setPreview)
        .catch((e) => toast("error", e.message));
    }, 250);
  }, [draft, previewAgent, mode, loaded]);

  const text = target === "common" ? draft.common : draft.overrides[target] ?? "";
  const setText = (v: string) =>
    setDraft((d) => (target === "common" ? { ...d, common: v } : { ...d, overrides: { ...d.overrides, [target]: v } }));

  const dirty = useMemo(() => {
    const isDirty = (t: Target) =>
      t === "common" ? draft.common !== saved.common : (draft.overrides[t] ?? "") !== (saved.overrides[t] ?? "");
    return { any: (["common", ...AGENTS.map((a) => a.id)] as Target[]).some(isDirty), of: isDirty };
  }, [draft, saved]);

  const save = async () => {
    setSaving(true);
    try {
      if (dirty.of("common")) await api.saveRule(null, draft.common);
      for (const a of AGENTS) {
        if (dirty.of(a.id)) await api.saveRule(a.id, draft.overrides[a.id] ?? "");
      }
      setSaved({ common: draft.common, overrides: { ...draft.overrides } });
      toast("success", t("规则已保存到真源目录（尚未同步到各 Agent）"));
      refresh();
    } catch (e) {
      toast("error", (e as Error).message);
    } finally {
      setSaving(false);
    }
  };

  if (!loaded) return <Loading />;

  // 总库规则为空时的轻量引导
  const libraryEmpty = !saved.common.trim() && Object.values(saved.overrides).every((v) => !(v ?? "").trim());

  const tabs: { id: ViewMode; label: string }[] = [
    { id: "edit", label: t("编辑") },
    { id: "preview", label: t("预览") },
    { id: "merged", label: t("合并结果") },
    { id: "diff", label: t("与本机 Diff") },
  ];

  return (
    <div>
      {libraryEmpty && (
        <div className="mb-3 flex items-center gap-2 rounded-lg bg-sky-50 dark:bg-sky-950/50 px-3 py-2 text-sm text-sky-800 dark:text-sky-300">
          <Info className="h-4 w-4 shrink-0" />
          {t("总库规则还是空的：可以")}
          <button className="font-medium underline" onClick={() => navigate("import", { startImport: true })}>
            {t("扫描导入本机规则")}
          </button>
          {t("，或切换到")}
          <button className="font-medium underline" onClick={onSwitchLocal}>
            {t("本机文件直编")}
          </button>
          {t("直接修改某个 Agent 的规则文件。")}
        </div>
      )}
      <div className="flex gap-4">
        {/* 左侧：编辑对象列表 */}
        <Card className="w-56 shrink-0 p-2">
          <button
            onClick={() => setTarget("common")}
            className={`flex w-full items-center justify-between rounded-lg px-3 py-2 text-left text-sm ${target === "common" ? "bg-indigo-50 dark:bg-indigo-950/60 font-medium text-indigo-700 dark:text-indigo-300" : "text-slate-600 dark:text-slate-300 hover:bg-slate-50 dark:hover:bg-slate-800/70"}`}
          >
            {t("公共规则")} {dirty.of("common") && <span className="h-2 w-2 rounded-full bg-amber-500" />}
          </button>
          <div className="mt-2 px-3 pb-1 pt-2 text-xs font-medium text-slate-400">{t("专属补充")}</div>
          {agents.length === 0 && <div className="px-3 py-2 text-xs text-slate-400">{t("没有已启用的 Agent")}</div>}
          {agents.map((a) => (
            <button
              key={a.id}
              onClick={() => setTarget(a.id)}
              className={`flex w-full items-center gap-2 rounded-lg px-3 py-2 text-left text-sm ${target === a.id ? "bg-indigo-50 dark:bg-indigo-950/60 font-medium text-indigo-700 dark:text-indigo-300" : "text-slate-600 dark:text-slate-300 hover:bg-slate-50 dark:hover:bg-slate-800/70"}`}
            >
              <span className="agent-accent h-2 w-2 rounded-full bg-current" style={agentColors(a)} />
              {a.name}
              <span className="ml-auto flex items-center gap-1">
                {(draft.overrides[a.id] ?? "").trim() && <Badge>{t("有")}</Badge>}
                {dirty.of(a.id) && <span className="h-2 w-2 rounded-full bg-amber-500" />}
              </span>
            </button>
          ))}
        </Card>

        {/* 右侧：编辑区 */}
        <Card className="flex min-w-0 flex-1 flex-col">
          <div className="flex items-center gap-1 border-b border-slate-200 dark:border-slate-700 px-3 py-2">
            {tabs.map((t) => (
              <button
                key={t.id}
                onClick={() => setMode(t.id)}
                className={`rounded-md px-3 py-1.5 text-sm ${mode === t.id ? "bg-slate-800 dark:bg-slate-700 text-white" : "text-slate-600 dark:text-slate-300 hover:bg-slate-100 dark:hover:bg-slate-800"}`}
              >
                {t.label}
              </button>
            ))}
            {(mode === "merged" || mode === "diff") && agents.length > 0 && (
              <div className="ml-auto flex items-center gap-2 text-sm text-slate-500 dark:text-slate-400">
                {t("目标 Agent")}
                <select className="rounded-md border border-slate-300 dark:border-slate-600 px-2 py-1 text-sm" value={previewAgent} onChange={(e) => setPreviewAgent(e.target.value as AgentId)}>
                  {agents.map((a) => (
                    <option key={a.id} value={a.id}>
                      {a.name}
                    </option>
                  ))}
                </select>
              </div>
            )}
            <Button className="ml-auto" size="sm" variant="primary" onClick={save} loading={saving} disabled={!dirty.any}>
              <Save className="h-3.5 w-3.5" /> {t("保存")}{dirty.any ? t("（有未保存修改）") : ""}
            </Button>
          </div>

          <div className="min-h-[520px] flex-1 p-3">
            {mode === "edit" && (
              <textarea
                className="code h-[520px] w-full resize-none rounded-lg border border-slate-200 dark:border-slate-700 p-3 text-sm leading-6 focus:border-indigo-400 focus:outline-none"
                value={text}
                spellCheck={false}
                onChange={(e) => setText(e.target.value)}
                placeholder={
                  target === "common"
                    ? t("在这里编写所有 Agent 共享的规则（Markdown）…")
                    : t("在这里编写只给 {0} 的补充规则；留空表示无专属补充。", AGENTS.find((a) => a.id === target)?.name)
                }
              />
            )}
            {mode === "preview" && <MdPreview text={text} />}
            {(mode === "merged" || mode === "diff") && agents.length === 0 && <Empty>{t("没有已启用的 Agent，请先到「设置」页启用。")}</Empty>}
            {mode === "merged" && agents.length > 0 && (
              <div>
                <div className="mb-2 flex items-center gap-2 text-xs text-slate-500 dark:text-slate-400">
                  <AgentChip id={previewAgent} /> {t("最终写入：")}<code className="font-mono">{preview?.target_path}</code>
                </div>
                <pre className="h-[490px] overflow-auto whitespace-pre-wrap rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800/70 p-3 text-xs leading-5 text-slate-700 dark:text-slate-200">
                  {preview ? preview.merged || t("（合并结果为空，同步时会跳过规则文件）") : t("计算中…")}
                </pre>
              </div>
            )}
            {mode === "diff" && agents.length > 0 && (
              <div>
                <div className="mb-2 flex items-center gap-2 text-xs text-slate-500 dark:text-slate-400">
                  <AgentChip id={previewAgent} /> {t("本机文件")} <code className="font-mono">{preview?.target_path}</code>
                  {preview && preview.current === null && <Badge tone="green">{t("文件不存在，将新建")}</Badge>}
                </div>
                {preview ? <DiffView diff={preview.diff} maxHeight="max-h-[490px]" /> : <Loading text={t("计算中…")} />}
              </div>
            )}
          </div>
        </Card>
      </div>
    </div>
  );
}

// ===========================================================================
// 模式二：本机文件直编
// ===========================================================================

/** 文件状态标签：存在 / 未创建 / 软链 */
function FileStatus({ info }: { info: LocalRuleInfo }) {
  const { t } = useI18n();
  return (
    <span className="flex flex-wrap gap-1">
      {info.exists ? <Badge tone="green">{t("存在")}</Badge> : <Badge>{t("未创建")}</Badge>}
      {info.isSymlink && <Badge tone="violet">{t("软链")}</Badge>}
    </span>
  );
}

function LocalRules({ agents }: { agents: AgentMeta[] }) {
  const { t } = useI18n();
  const { toast, refresh } = useApp();
  const [infos, setInfos] = useState<Partial<Record<AgentId, LocalRuleInfo>>>({});
  const [selected, setSelected] = useState<AgentId | null>(agents[0]?.id ?? null);
  const [draft, setDraft] = useState("");
  const [view, setView] = useState<"edit" | "preview">("edit");
  const [unlink, setUnlink] = useState(false);
  const [saving, setSaving] = useState(false);
  const [loading, setLoading] = useState(false);

  const info = selected ? infos[selected] : undefined;
  const dirty = !!info && draft !== info.content;

  /** 读取一个 Agent 的本机文件；`select` 为 true 时同时载入编辑器 */
  const loadOne = async (id: AgentId, select: boolean) => {
    const r = await api.readAgentLocalRule(id);
    setInfos((m) => ({ ...m, [id]: r }));
    if (select) {
      setDraft(r.content);
      setUnlink(false);
    }
    return r;
  };

  // 进入页面 / 启用列表变化时读取所有已启用 Agent 的文件状态（只读）
  const agentKey = agents.map((a) => a.id).join(",");
  useEffect(() => {
    if (!agents.length) return;
    setLoading(true);
    const cur = selected && agents.some((a) => a.id === selected) ? selected : agents[0].id;
    setSelected(cur);
    Promise.all(agents.map((a) => loadOne(a.id, a.id === cur)))
      .catch((e) => toast("error", (e as Error).message))
      .finally(() => setLoading(false));
  }, [agentKey]);

  const choose = (id: AgentId) => {
    if (id === selected) return;
    if (dirty && !window.confirm(t("当前文件有未保存的修改，切换后将丢失，确定切换吗？"))) return;
    setSelected(id);
    const cached = infos[id];
    if (cached) {
      setDraft(cached.content);
      setUnlink(false);
    }
    // 切换时重新读取，确保看到磁盘上的最新内容
    loadOne(id, true).catch((e) => toast("error", (e as Error).message));
  };

  const reload = () => {
    if (!selected) return;
    if (dirty && !window.confirm(t("重新读取会丢弃未保存的修改，确定吗？"))) return;
    loadOne(selected, true).catch((e) => toast("error", (e as Error).message));
  };

  const save = async () => {
    if (!selected || !info) return;
    const doUnlink = info.isSymlink && unlink;
    const msg = doUnlink
      ? t("将断开软链接，把 {0} 保存为独立文件（原目标 {1} 不受影响）。\n保存前会自动备份，确定吗？", info.displayPath, info.symlinkTargetDisplay)
      : info.isSymlink
        ? t("{0} 是软链接，保存会写入其指向的 {1}（共享该文件的其他 Agent 也会看到变化）。\n保存前会自动备份，确定吗？", info.displayPath, info.symlinkTargetDisplay)
        : t("将直接写入 {0}，保存前会自动备份，确定吗？", info.displayPath);
    if (!window.confirm(msg)) return;
    setSaving(true);
    try {
      const r = await api.saveAgentLocalRule(selected, draft, doUnlink);
      toast("success", t("已保存 {0}{1}，备份编号：{2}", r.displayPath, r.unlinked ? t("（已断开软链）") : "", r.backupId));
      await loadOne(selected, true);
      refresh();
    } catch (e) {
      toast("error", (e as Error).message);
    } finally {
      setSaving(false);
    }
  };

  /** 复制到总库：公共规则取"公共部分"；专属补充若文件含 Agent Loom 标记则取补充段，否则取全文 */
  const copyToLibrary = async (kind: "common" | "override") => {
    if (!selected) return;
    const parts = splitMerged(draft);
    const content = kind === "common" ? parts.common : parts.override ?? draft;
    const name = AGENTS.find((a) => a.id === selected)?.name;
    const where = kind === "common" ? t("总库公共规则") : t("{0} 的专属补充", name);
    if (!window.confirm(t("将用编辑器中的内容覆盖「{0}」（保存到 ~/.agent-loom，不会立即同步到各 Agent），确定吗？", where))) return;
    try {
      await api.saveRule(kind === "common" ? null : selected, content);
      toast("success", t("已复制到{0}", where));
      refresh();
    } catch (e) {
      toast("error", (e as Error).message);
    }
  };

  if (agents.length === 0) return <Empty>{t("没有已启用的 Agent，请先到「设置」页启用。")}</Empty>;

  return (
    <div className="flex gap-4">
      {/* 左侧：已启用 Agent 及其真实路径与状态 */}
      <Card className="w-72 shrink-0 p-2">
        <div className="px-3 pb-1 pt-1 text-xs font-medium text-slate-400">{t("已启用的 Agent")}</div>
        {agents.map((a) => {
          const i = infos[a.id];
          return (
            <button
              key={a.id}
              onClick={() => choose(a.id)}
              className={`w-full rounded-lg px-3 py-2 text-left ${selected === a.id ? "bg-indigo-50 dark:bg-indigo-950/60" : "hover:bg-slate-50 dark:hover:bg-slate-800/70"}`}
            >
              <div className={`flex items-center gap-2 text-sm ${selected === a.id ? "font-medium text-indigo-700 dark:text-indigo-300" : "text-slate-700 dark:text-slate-200"}`}>
                <span className="agent-accent h-2 w-2 rounded-full bg-current" style={agentColors(a)} />
                {a.name}
                <span className="ml-auto">{i && <FileStatus info={i} />}</span>
              </div>
              <div className="mt-0.5 truncate pl-4 font-mono text-[11px] text-slate-400" title={i?.displayPath}>
                {i?.displayPath ?? t("读取中…")}
              </div>
            </button>
          );
        })}
      </Card>

      {/* 右侧：直接编辑该文件 */}
      <Card className="flex min-w-0 flex-1 flex-col">
        {loading && !info && <Loading />}
        {info && (
          <>
            <div className="flex flex-wrap items-center gap-2 border-b border-slate-200 dark:border-slate-700 px-3 py-2">
              {(["edit", "preview"] as const).map((v) => (
                <button
                  key={v}
                  onClick={() => setView(v)}
                  className={`rounded-md px-3 py-1.5 text-sm ${view === v ? "bg-slate-800 dark:bg-slate-700 text-white" : "text-slate-600 dark:text-slate-300 hover:bg-slate-100 dark:hover:bg-slate-800"}`}
                >
                  {v === "edit" ? t("编辑") : t("预览")}
                </button>
              ))}
              <code className="ml-2 truncate font-mono text-xs text-slate-500 dark:text-slate-400">{info.displayPath}</code>
              <FileStatus info={info} />
              {dirty && <Badge tone="yellow">{t("未保存")}</Badge>}
              <div className="ml-auto flex items-center gap-1.5">
                <Button size="sm" variant="ghost" onClick={reload} title={t("重新读取磁盘内容")}>
                  <RefreshCw className="h-3.5 w-3.5" />
                </Button>
                <Button size="sm" onClick={() => copyToLibrary("common")} title={t("把当前内容保存为总库公共规则")}>
                  <Copy className="h-3.5 w-3.5" /> {t("复制到总库公共规则")}
                </Button>
                <Button size="sm" onClick={() => copyToLibrary("override")} title={t("把当前内容保存为该 Agent 的专属补充")}>
                  <Copy className="h-3.5 w-3.5" /> {t("复制到该 Agent 专属补充")}
                </Button>
                <Button size="sm" variant="primary" onClick={save} loading={saving} disabled={!dirty && !(info.isSymlink && unlink)}>
                  <Save className="h-3.5 w-3.5" /> {t("保存（自动备份）")}
                </Button>
              </div>
            </div>

            {info.isSymlink && (
              <div className="mx-3 mt-3 rounded-lg border border-violet-200 dark:border-violet-800/70 bg-violet-50 dark:bg-violet-950/50 px-3 py-2 text-sm text-violet-800 dark:text-violet-300">
                <div className="flex items-center gap-1.5">
                  <Link2 className="h-4 w-4" />
                  {t("该文件是软链接，指向")} <code className="font-mono">{info.symlinkTargetDisplay ?? t("（无法解析）")}</code>
                  {!info.exists && <span className="text-rose-600 dark:text-rose-300">{t("（目标不存在）")}</span>}
                </div>
                <div className="mt-1 text-xs text-violet-700 dark:text-violet-300">{t("默认保存会写入被指向的目标文件，共享该文件的其他 Agent 也会受影响。")}</div>
                <label className="mt-1.5 flex cursor-pointer items-center gap-2 text-xs font-medium">
                  <input type="checkbox" className="accent-violet-600" checked={unlink} onChange={(e) => setUnlink(e.target.checked)} />
                  {t("断开软链并保存为独立文件（原目标文件保持不变，可在备份页回滚恢复软链）")}
                </label>
              </div>
            )}
            {!info.exists && !info.isSymlink && (
              <div className="mx-3 mt-3 flex items-center gap-1.5 rounded-lg bg-slate-50 dark:bg-slate-800/70 px-3 py-2 text-xs text-slate-500 dark:text-slate-400">
                <AlertTriangle className="h-3.5 w-3.5" /> {t("文件尚未创建，保存时会自动创建（包括缺失的父目录）。")}
              </div>
            )}

            <div className="flex-1 p-3">
              {view === "edit" ? (
                <textarea
                  className="code h-[500px] w-full resize-none rounded-lg border border-slate-200 dark:border-slate-700 p-3 text-sm leading-6 focus:border-indigo-400 focus:outline-none"
                  value={draft}
                  spellCheck={false}
                  onChange={(e) => setDraft(e.target.value)}
                  placeholder={t("在这里直接编辑该 Agent 的规则文件（Markdown）…")}
                />
              ) : (
                <MdPreview text={draft} height="h-[500px]" />
              )}
              <div className="mt-1.5 text-xs text-slate-400">
                {t("提示：直编只修改本机文件，不会改动总库；若之后执行「预览并同步」，总库规则会覆盖这里的修改（同步前同样会自动备份）。")}
              </div>
            </div>
          </>
        )}
      </Card>
    </div>
  );
}

// ===========================================================================
// 页面
// ===========================================================================

export default function RulesPage() {
  const { t } = useI18n();
  const { enabledAgents, hub } = useHub();
  const [mode, setMode] = useState<RulesMode>("library");

  return (
    <div>
      <PageHeader
        title={t("规则管理")}
        desc={
          mode === "library"
            ? t("公共规则会分发给所有已启用的 Agent；专属补充只追加到对应 Agent 的规则文件末尾。")
            : t("直接读写各 Agent 的本机规则文件；每次保存前都会自动备份，可在「导入与备份」页一键回滚。")
        }
        actions={
          <div className="flex gap-1 rounded-lg bg-slate-100 dark:bg-slate-800 p-1 text-sm">
            {(
              [
                ["library", t("总库规则（公共 + 专属补充）")],
                ["local", t("本机文件直编")],
              ] as [RulesMode, string][]
            ).map(([m, label]) => (
              <button key={m} onClick={() => setMode(m)} className={`rounded-md px-3 py-1.5 ${mode === m ? "bg-white dark:bg-slate-900 font-medium text-indigo-700 dark:text-indigo-300 shadow" : "text-slate-500 dark:text-slate-400 hover:text-slate-700 dark:hover:text-slate-200"}`}>
                {label}
              </button>
            ))}
          </div>
        }
      />
      {!hub ? (
        <Loading />
      ) : mode === "library" ? (
        <LibraryRules agents={enabledAgents} onSwitchLocal={() => setMode("local")} />
      ) : (
        <LocalRules agents={enabledAgents} />
      )}
    </div>
  );
}
