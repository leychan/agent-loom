// MCP 服务管理页：服务列表 + Agent 矩阵；编辑弹窗支持「表单」与「原始 JSON」两种模式，
// env / headers 的值默认掩码显示。

import { useEffect, useState } from "react";
import { Activity, ClipboardPaste, Eye, EyeOff, Plus, Save, Trash2, Pencil } from "lucide-react";
import { api } from "../lib/api";
import { useApp } from "../lib/app-context";
import { useHub } from "../lib/hooks";
import { AGENTS, type AgentId, type McpCatalog, type McpEntry, type McpHealth, type McpTransport } from "../lib/types";

type AgentMeta = (typeof AGENTS)[number];
import { agentColors, Badge, Button, Empty, Loading, MatrixCard, Modal, PageHeader } from "../components/ui";
import { useI18n } from "../lib/i18n";
import { McpHealthDetails, McpPasteDialog } from "../components/McpDiagnostics";

/** 只保留当前传输形态需要的字段，避免把 stdio 的 command 带进 http 配置 */
function normalizeEntry(e: McpEntry): McpEntry {
  const base = { transport: e.transport, agents: e.agents ?? [] };
  if (e.transport === "stdio") {
    return {
      ...base,
      command: (e.command ?? "").trim(),
      args: (e.args ?? []).filter((a) => a !== ""),
      env: e.env && Object.keys(e.env).length ? e.env : undefined,
    };
  }
  return { ...base, url: (e.url ?? "").trim(), headers: e.headers && Object.keys(e.headers).length ? e.headers : undefined };
}

/** 一行摘要：stdio 显示命令，远程显示 URL */
function summary(e: McpEntry) {
  if (e.transport === "stdio") return [e.command, ...(e.args ?? [])].filter(Boolean).join(" ");
  return e.url ?? "";
}

/** 键值对编辑器（env / headers），值默认掩码 */
function KeyValueEditor({ value, onChange, keyPlaceholder }: { value: Record<string, string>; onChange: (v: Record<string, string>) => void; keyPlaceholder: string }) {
  const { t } = useI18n();
  const [rows, setRows] = useState<[string, string][]>(Object.entries(value));
  const [shown, setShown] = useState<Record<number, boolean>>({});
  const push = (next: [string, string][]) => {
    setRows(next);
    onChange(Object.fromEntries(next.filter(([k]) => k.trim() !== "")));
  };
  return (
    <div className="space-y-1.5">
      {rows.map(([k, v], i) => (
        <div key={i} className="flex items-center gap-2">
          <input
            className="w-1/3 rounded-md border border-slate-300 dark:border-slate-600 px-2 py-1.5 font-mono text-xs"
            placeholder={keyPlaceholder}
            value={k}
            onChange={(e) => push(rows.map((r, j) => (j === i ? [e.target.value, r[1]] : r)))}
          />
          <input
            className="flex-1 rounded-md border border-slate-300 dark:border-slate-600 px-2 py-1.5 font-mono text-xs"
            type={shown[i] ? "text" : "password"}
            placeholder={t("值")}
            value={v}
            autoComplete="off"
            onChange={(e) => push(rows.map((r, j) => (j === i ? [r[0], e.target.value] : r)))}
          />
          <button className="rounded p-1 text-slate-400 hover:text-slate-600 dark:hover:text-slate-300" title={shown[i] ? t("隐藏") : t("显示")} onClick={() => setShown({ ...shown, [i]: !shown[i] })}>
            {shown[i] ? <EyeOff className="h-4 w-4" /> : <Eye className="h-4 w-4" />}
          </button>
          <button className="rounded p-1 text-slate-400 hover:text-rose-600 dark:hover:text-rose-300" onClick={() => push(rows.filter((_, j) => j !== i))}>
            <Trash2 className="h-4 w-4" />
          </button>
        </div>
      ))}
      <button className="text-xs text-indigo-600 dark:text-indigo-300 hover:underline" onClick={() => push([...rows, ["", ""]])}>
        {t("+ 添加一项")}
      </button>
    </div>
  );
}

/** 编辑弹窗 */
function EditDialog({
  initial,
  existingNames,
  agents,
  onClose,
  onSave,
}: {
  initial: { name: string; entry: McpEntry } | null;
  existingNames: string[];
  /** 已启用的 Agent（"分发到"只展示这些；停用 Agent 的已有勾选原样保留） */
  agents: AgentMeta[];
  onClose: () => void;
  onSave: (oldName: string | null, name: string, entry: McpEntry) => void;
}) {
  const { t } = useI18n();
  const isNew = !initial?.name;
  const [name, setName] = useState(initial?.name ?? "");
  const [entry, setEntry] = useState<McpEntry>(initial?.entry ?? { transport: "stdio", command: "", args: [], agents: agents.map((a) => a.id) });
  const [tab, setTab] = useState<"form" | "json">("form");
  const [json, setJson] = useState("");
  const [jsonErr, setJsonErr] = useState<string | null>(null);
  // 表单重新挂载用的 key（从 JSON 切回表单时刷新 KV 编辑器）
  const [formKey, setFormKey] = useState(0);

  const switchTab = (mode: "form" | "json") => {
    if (mode === tab) return;
    if (mode === "json") {
      const { agents: _agents, ...server } = normalizeEntry(entry);
      setJson(JSON.stringify(server, null, 2));
      setJsonErr(null);
      setTab("json");
    } else {
      try {
        const parsed = JSON.parse(json);
        setEntry({ ...parsed, transport: parsed.transport ?? "stdio", agents: entry.agents });
        setFormKey((k) => k + 1);
        setTab("form");
      } catch (e) {
        setJsonErr(t("JSON 格式错误：{0}", (e as Error).message));
      }
    }
  };

  const submit = () => {
    let final = entry;
    if (tab === "json") {
      try {
        const parsed = JSON.parse(json);
        final = { ...parsed, transport: parsed.transport ?? "stdio", agents: entry.agents };
      } catch (e) {
        setJsonErr(t("JSON 格式错误：{0}", (e as Error).message));
        return;
      }
    }
    const n = name.trim();
    if (!n) return alert(t("请填写服务名称"));
    if (n !== initial?.name && existingNames.includes(n)) return alert(t("已存在同名服务：{0}", n));
    final = normalizeEntry(final);
    if (final.transport === "stdio" && !final.command) return alert(t("stdio 服务需要填写 command"));
    if (final.transport !== "stdio" && !final.url) return alert(t("http / sse 服务需要填写 url"));
    onSave(initial?.name || null, n, final);
  };

  const input = "w-full rounded-lg border border-slate-300 dark:border-slate-600 px-3 py-2 text-sm font-mono focus:border-indigo-500 focus:outline-none";

  return (
    <Modal
      open
      onClose={onClose}
      title={isNew ? t("新增 MCP 服务") : t("编辑 MCP 服务：{0}", initial?.name)}
      width="max-w-2xl"
      footer={
        <>
          <Button onClick={onClose}>{t("取消")}</Button>
          <Button variant="primary" onClick={submit}>
            {t("确定")}
          </Button>
        </>
      }
    >
      <div className="space-y-4">
        <label className="block">
          <div className="mb-1 text-sm font-medium text-slate-700 dark:text-slate-200">{t("服务名称")}</div>
          <input className={input} value={name} onChange={(e) => setName(e.target.value)} placeholder={t("例如 codegraph")} />
        </label>
        <div className="flex gap-1 rounded-lg bg-slate-100 dark:bg-slate-800 p-1 text-sm">
          {(["form", "json"] as const).map((mode) => (
            <button key={mode} onClick={() => switchTab(mode)} className={`flex-1 rounded-md py-1.5 ${tab === mode ? "bg-white dark:bg-slate-900 font-medium shadow" : "text-slate-500 dark:text-slate-400"}`}>
              {mode === "form" ? t("表单编辑") : t("原始 JSON")}
            </button>
          ))}
        </div>

        {tab === "form" ? (
          <div key={formKey} className="space-y-4">
            <div>
              <div className="mb-1 text-sm font-medium text-slate-700 dark:text-slate-200">{t("传输形态")}</div>
              <div className="flex gap-2">
                {(["stdio", "http", "sse"] as McpTransport[]).map((transport) => (
                  <label key={transport} className={`flex cursor-pointer items-center gap-1.5 rounded-lg border px-3 py-1.5 text-sm ${entry.transport === transport ? "border-indigo-500 bg-indigo-50 dark:bg-indigo-950/60 text-indigo-700 dark:text-indigo-300" : "border-slate-300 dark:border-slate-600"}`}>
                    <input type="radio" className="hidden" checked={entry.transport === transport} onChange={() => setEntry({ ...entry, transport })} />
                    {transport === "stdio" ? t("stdio（本地进程）") : transport === "http" ? "http (Streamable)" : "sse"}
                  </label>
                ))}
              </div>
            </div>
            {entry.transport === "stdio" ? (
              <>
                <label className="block">
                  <div className="mb-1 text-sm font-medium text-slate-700 dark:text-slate-200">command</div>
                  <input className={input} value={entry.command ?? ""} onChange={(e) => setEntry({ ...entry, command: e.target.value })} placeholder="npx" />
                </label>
                <label className="block">
                  <div className="mb-1 text-sm font-medium text-slate-700 dark:text-slate-200">{t("args（每行一个参数）")}</div>
                  <textarea
                    className={`${input} h-24`}
                    value={(entry.args ?? []).join("\n")}
                    onChange={(e) => setEntry({ ...entry, args: e.target.value.split("\n") })}
                    placeholder={"-y\n@modelcontextprotocol/server-filesystem"}
                  />
                </label>
                <div>
                  <div className="mb-1 text-sm font-medium text-slate-700 dark:text-slate-200">{t("env（值默认隐藏）")}</div>
                  <KeyValueEditor value={entry.env ?? {}} onChange={(env) => setEntry({ ...entry, env })} keyPlaceholder={t("变量名")} />
                </div>
              </>
            ) : (
              <>
                <label className="block">
                  <div className="mb-1 text-sm font-medium text-slate-700 dark:text-slate-200">url</div>
                  <input className={input} value={entry.url ?? ""} onChange={(e) => setEntry({ ...entry, url: e.target.value })} placeholder="https://example.com/mcp" />
                </label>
                <div>
                  <div className="mb-1 text-sm font-medium text-slate-700 dark:text-slate-200">{t("headers（值默认隐藏）")}</div>
                  <KeyValueEditor value={entry.headers ?? {}} onChange={(headers) => setEntry({ ...entry, headers })} keyPlaceholder={t("Header 名")} />
                </div>
              </>
            )}
          </div>
        ) : (
          <div>
            <textarea className={`${input} h-72 text-xs`} value={json} spellCheck={false} onChange={(e) => setJson(e.target.value)} />
            {jsonErr && <div className="mt-1 text-xs text-rose-600 dark:text-rose-300">{jsonErr}</div>}
            <div className="mt-1 text-xs text-slate-400">
              {t("字段：transport（stdio / http / sse）、command、args、env、url、headers。注意：原始 JSON 中的密钥为明文。")}
            </div>
          </div>
        )}

        <div>
          <div className="mb-1 text-sm font-medium text-slate-700 dark:text-slate-200">{t("分发到")}</div>
          <div className="flex flex-wrap gap-3">
            {agents.map((a) => (
              <label key={a.id} className="flex items-center gap-1.5 text-sm">
                <input
                  type="checkbox"
                  className="accent-indigo-600"
                  checked={entry.agents.includes(a.id)}
                  onChange={(e) =>
                    setEntry({ ...entry, agents: e.target.checked ? [...entry.agents, a.id] : entry.agents.filter((x) => x !== a.id) })
                  }
                />
                {a.name}
              </label>
            ))}
          </div>
        </div>
      </div>
    </Modal>
  );
}

export default function McpPage() {
  const { t } = useI18n();
  const { toast, refreshKey, refresh, openSync } = useApp();
  const [catalog, setCatalog] = useState<McpCatalog | null>(null);
  const [dirty, setDirty] = useState(false);
  const [editing, setEditing] = useState<{ name: string; entry: McpEntry } | null | undefined>(undefined);
  const [saving, setSaving] = useState(false);
  const [pasteOpen, setPasteOpen] = useState(false);
  const [health, setHealth] = useState<Record<string, McpHealth>>({});
  const [checking, setChecking] = useState<{ name?: string } | null>(null);
  // 矩阵列只展示已启用的 Agent
  const { enabledAgents } = useHub();

  useEffect(() => {
    api
      .getMcp()
      .then((c) => {
        setCatalog(c);
        setDirty(false);
      })
      .catch((e) => toast("error", e.message));
  }, [refreshKey]);

  const update = (next: McpCatalog) => {
    setCatalog(next);
    setDirty(true);
  };

  const runHealthCheck = async (name?: string) => {
    if (checking || dirty) return;
    setChecking({ name });
    try {
      const results = name ? [await api.checkMcpHealth(name)] : await api.checkAllMcpHealth();
      setHealth((previous) => ({ ...previous, ...Object.fromEntries(results.map((result) => [result.name, result])) }));
    } catch (error) {
      toast("error", (error as Error).message);
    } finally {
      setChecking(null);
    }
  };

  const toggleCell = (name: string, a: AgentId) => {
    if (!catalog) return;
    const e = catalog.servers[name];
    const agents = e.agents.includes(a) ? e.agents.filter((x) => x !== a) : [...e.agents, a];
    update({ ...catalog, servers: { ...catalog.servers, [name]: { ...e, agents } } });
  };

  const toggleColumn = (a: AgentId) => {
    if (!catalog) return;
    const names = Object.keys(catalog.servers);
    const allOn = names.length > 0 && names.every((n) => catalog.servers[n].agents.includes(a));
    const servers = Object.fromEntries(
      names.map((n) => {
        const e = catalog.servers[n];
        return [n, { ...e, agents: allOn ? e.agents.filter((x) => x !== a) : Array.from(new Set([...e.agents, a])) }];
      }),
    );
    update({ ...catalog, servers });
  };

  const onSaveEntry = (oldName: string | null, name: string, entry: McpEntry) => {
    if (!catalog) return;
    const servers = { ...catalog.servers };
    if (oldName && oldName !== name) delete servers[oldName];
    servers[name] = entry;
    setHealth((previous) => {
      const next = { ...previous };
      delete next[name];
      if (oldName) delete next[oldName];
      return next;
    });
    update({ ...catalog, servers });
    setEditing(undefined);
  };

  const removeEntry = (name: string) => {
    if (!catalog || !window.confirm(t("确定删除 MCP 服务「{0}」吗？\n保存并同步后，会从已分发的 Agent 配置中移除。", name))) return;
    const servers = { ...catalog.servers };
    delete servers[name];
    update({ ...catalog, servers });
  };

  const save = async () => {
    if (!catalog) return;
    setSaving(true);
    try {
      await api.saveMcp(catalog);
      setDirty(false);
      toast("success", t("MCP 清单已保存到真源目录（尚未同步到各 Agent）"));
      refresh();
    } catch (e) {
      toast("error", (e as Error).message);
    } finally {
      setSaving(false);
    }
  };

  if (!catalog) return <Loading />;
  const names = Object.keys(catalog.servers).sort();

  return (
    <div>
      <PageHeader
        title={t("MCP 服务管理")}
        desc={t("统一维护 MCP 服务，用矩阵开关控制分发到哪些 Agent。同步时只改动本工具托管的条目，其它配置保持不变。")}
        actions={
          <>
            <Button onClick={() => setEditing(null)}>
              <Plus className="h-4 w-4" /> {t("新增服务")}
            </Button>
            <Button variant="primary" onClick={save} loading={saving} disabled={!dirty}>
              <Save className="h-4 w-4" /> {t("保存")}{dirty ? t("（有未保存修改）") : ""}
            </Button>
            <Button onClick={openSync} disabled={dirty} title={dirty ? t("请先保存") : ""}>
              {t("预览并同步")}
            </Button>
          </>
        }
      />
      <div className="mb-3 flex flex-wrap items-center gap-2">
        <Button onClick={() => runHealthCheck()} loading={checking !== null && !checking.name}
          disabled={dirty || !!checking || !names.length} title={dirty ? t("请先保存当前修改") : undefined}>
          <Activity className="h-4 w-4" /> {t("全部体检")}
        </Button>
        <Button onClick={() => setPasteOpen(true)} disabled={dirty || !!checking}
          title={dirty ? t("请先保存当前修改") : undefined}>
          <ClipboardPaste className="h-4 w-4" /> {t("粘贴导入")}
        </Button>
      </div>
      {names.length === 0 ? (
        <Empty>{t("还没有 MCP 服务。点「新增服务」，或在「导入与备份」页扫描本机已有配置。")}</Empty>
      ) : (
        <MatrixCard label={t("MCP 分发矩阵")}>
          <table className="w-full text-sm">
            <thead className="bg-slate-50 dark:bg-slate-800/70 text-xs text-slate-500 dark:text-slate-400">
              <tr>
                <th scope="col" className="min-w-64 px-4 py-2.5 text-left font-medium">{t("服务")}</th>
                {enabledAgents.map((a) => {
                  const allOn = names.every((n) => catalog.servers[n].agents.includes(a.id));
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
                <th className="w-20" />
              </tr>
            </thead>
            <tbody className="divide-y divide-slate-100 dark:divide-slate-800">
              {names.map((n) => {
                const e = catalog.servers[n];
                const secrets = Object.keys(e.transport === "stdio" ? e.env ?? {} : e.headers ?? {}).length;
                return (
                  <tr key={n} className="hover:bg-slate-50/60 dark:hover:bg-slate-800/60">
                    <td className="px-4 py-2.5">
                      <div className="flex items-center gap-2">
                        <span className="font-mono font-medium text-slate-800 dark:text-slate-100">{n}</span>
                        <Badge tone={e.transport === "stdio" ? "slate" : "blue"}>{e.transport}</Badge>
                        {secrets > 0 && <Badge tone="violet">{e.transport === "stdio" ? "env" : "headers"} × {secrets}{t("（已隐藏）")}</Badge>}
                      </div>
                      <div className="mt-0.5 max-w-xl truncate font-mono text-xs text-slate-500 dark:text-slate-400" title={summary(e)}>
                        {summary(e)}
                      </div>
                      {Object.hasOwn(health, n) && <McpHealthDetails result={health[n]} />}
                    </td>
                    {enabledAgents.map((a) => (
                      <td key={a.id} className="text-center">
                        <input type="checkbox" className="h-4 w-4 cursor-pointer accent-indigo-600" checked={e.agents.includes(a.id)} onChange={() => toggleCell(n, a.id)} />
                      </td>
                    ))}
                    <td className="whitespace-nowrap pr-3 text-right">
                      <Button size="sm" onClick={() => runHealthCheck(n)} loading={checking?.name === n}
                        disabled={dirty || !!checking} title={dirty ? t("请先保存当前修改") : undefined}>{t("测一下")}</Button>
                      <button className="rounded p-1 text-slate-400 hover:bg-slate-100 dark:hover:bg-slate-800 hover:text-slate-700 dark:hover:text-slate-200" title={t("编辑")} onClick={() => setEditing({ name: n, entry: e })}>
                        <Pencil className="h-4 w-4" />
                      </button>
                      <button className="rounded p-1 text-slate-400 hover:bg-rose-50 dark:hover:bg-rose-950/55 hover:text-rose-600 dark:hover:text-rose-300" title={t("删除")} onClick={() => removeEntry(n)}>
                        <Trash2 className="h-4 w-4" />
                      </button>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </MatrixCard>
      )}
      {editing !== undefined && (
        <EditDialog initial={editing} existingNames={names} agents={enabledAgents} onClose={() => setEditing(undefined)} onSave={onSaveEntry} />
      )}
      {pasteOpen && <McpPasteDialog existing={names} onClose={() => setPasteOpen(false)} onImported={(count) => {
        setPasteOpen(false);
        setHealth({});
        toast("success", t("已导入 {0} 个 MCP 服务到总库", count));
        refresh();
      }} />}
    </div>
  );
}
