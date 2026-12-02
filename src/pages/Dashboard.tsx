// 总览页：已启用 Agent 的状态卡片 + 主操作（扫描导入 / 预览并同步）。
// 已停用的 Agent 不参与统计，折叠在底部低调展示；启用 / 停用与路径设置统一在「设置」页完成。

import { useEffect, useState } from "react";
import { FolderSearch, RefreshCw, Settings2, FileText, Puzzle, Server, AlertTriangle, ChevronDown, ChevronRight } from "lucide-react";
import { api, fmtTime } from "../lib/api";
import { useApp } from "../lib/app-context";
import { AGENTS, type AgentPlan, type Overview } from "../lib/types";
import { Badge, Button, Card, Empty, Loading, PageHeader } from "../components/ui";

const STATUS_STYLE: Record<AgentPlan["status"], { text: string; dot: string; ring: string }> = {
  synced: { text: "已同步", dot: "bg-emerald-500", ring: "border-emerald-200" },
  pending: { text: "待同步 / 有偏移", dot: "bg-amber-500", ring: "border-amber-200" },
  undetected: { text: "未检测到", dot: "bg-slate-300", ring: "border-slate-200" },
  disabled: { text: "已停用", dot: "bg-slate-300", ring: "border-slate-200" },
};

/** 一行统计：图标 + 名称 + 命中数 */
function StatRow({ icon: Icon, label, value, ok }: { icon: typeof FileText; label: string; value: string; ok: boolean | null }) {
  return (
    <div className="flex items-center gap-2 text-sm">
      <Icon className="h-4 w-4 text-slate-400" />
      <span className="text-slate-500">{label}</span>
      <span className={`ml-auto font-medium ${ok === null ? "text-slate-400" : ok ? "text-emerald-600" : "text-amber-600"}`}>{value}</span>
    </div>
  );
}

function AgentCard({ plan, onSettings }: { plan: AgentPlan; onSettings: () => void }) {
  const meta = AGENTS.find((a) => a.id === plan.agent)!;
  const st = STATUS_STYLE[plan.status];
  const active = plan.status === "synced" || plan.status === "pending";
  return (
    <Card className={`flex flex-col border-2 p-4 ${st.ring}`}>
      <div className="flex items-center gap-2.5">
        <div className="flex h-9 w-9 items-center justify-center rounded-lg text-sm font-bold text-white" style={{ background: meta.color }}>
          {meta.short[0]}
        </div>
        <div className="min-w-0">
          <div className="font-semibold text-slate-800">{plan.display_name}</div>
          <div className="flex items-center gap-1.5 text-xs text-slate-500">
            <span className={`h-2 w-2 rounded-full ${st.dot}`} /> {st.text}
            {plan.pending > 0 && <span className="text-amber-600">· {plan.pending} 项变更</span>}
          </div>
        </div>
      </div>
      <div className="mt-4 space-y-2">
        <StatRow
          icon={FileText}
          label="规则"
          value={!active ? (plan.rules_exists ? "已存在" : "—") : plan.rules_synced ? "已同步" : plan.rules_exists ? "待同步" : "待创建"}
          ok={active ? plan.rules_synced : null}
        />
        <StatRow
          icon={Puzzle}
          label="Skills"
          value={active ? `${plan.skills_synced}/${plan.skills_desired}（本地 ${plan.skills_local}）` : `本地 ${plan.skills_local}`}
          ok={active ? plan.skills_synced === plan.skills_desired : null}
        />
        <StatRow
          icon={Server}
          label="MCP"
          value={active ? `${plan.mcp_synced}/${plan.mcp_desired}（本地 ${plan.mcp_local}）` : `本地 ${plan.mcp_local}`}
          ok={active ? plan.mcp_synced === plan.mcp_desired : null}
        />
      </div>
      {plan.warnings.length > 0 && plan.status !== "undetected" && (
        <div className="mt-3 flex items-start gap-1.5 text-xs text-amber-700" title={plan.warnings.join("\n")}>
          <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
          <span className="line-clamp-2">{plan.warnings[0]}</span>
        </div>
      )}
      <div className="mt-auto pt-3">
        <div className="truncate font-mono text-[11px] text-slate-400" title={plan.rules_path}>
          {plan.rules_path}
        </div>
        <button className="mt-1 inline-flex items-center gap-1 text-xs text-indigo-600 hover:underline" onClick={onSettings}>
          <Settings2 className="h-3 w-3" /> 路径与启用设置
        </button>
      </div>
    </Card>
  );
}

export default function Dashboard() {
  const { navigate, openSync, toast, refreshKey } = useApp();
  const [ov, setOv] = useState<Overview | null>(null);
  const [loading, setLoading] = useState(true);
  const [showDisabled, setShowDisabled] = useState(false);

  const load = async () => {
    setLoading(true);
    try {
      setOv(await api.getOverview());
    } catch (e) {
      toast("error", (e as Error).message);
    } finally {
      setLoading(false);
    }
  };
  useEffect(() => {
    load();
  }, [refreshKey]);

  // 只统计已启用的 Agent；停用的单独折叠展示
  const enabled = ov?.plan.agents.filter((a) => a.enabled) ?? [];
  const disabled = ov?.plan.agents.filter((a) => !a.enabled) ?? [];
  const pendingTotal = enabled.reduce((n, a) => n + a.pending, 0);
  const syncedCount = enabled.filter((a) => a.status === "synced").length;

  return (
    <div>
      <PageHeader
        title="总览"
        desc={
          ov ? (
            <>
              真源目录 <code className="font-mono">{ov.loom_home}</code> · 上次同步 {fmtTime(ov.last_sync)}
            </>
          ) : (
            "查看各 Agent 的同步状态"
          )
        }
        actions={
          <>
            <Button variant="ghost" onClick={load} title="刷新">
              <RefreshCw className="h-4 w-4" />
            </Button>
            <Button onClick={() => navigate("import", { startImport: true })}>
              <FolderSearch className="h-4 w-4" /> 扫描导入
            </Button>
            <Button variant="primary" onClick={openSync}>
              <RefreshCw className="h-4 w-4" /> 预览并同步全部
              {pendingTotal > 0 && <span className="rounded-full bg-white/25 px-1.5 text-xs">{pendingTotal}</span>}
            </Button>
          </>
        }
      />

      {loading && !ov && <Loading />}
      {ov && (
        <>
          <div className="mb-3 flex flex-wrap items-center gap-2 text-sm text-slate-500">
            已纳管 <b className="text-slate-700">{enabled.length}</b> 个 Agent · 已同步 {syncedCount} 个 · 待同步变更 {pendingTotal} 项
            <span className="ml-2 flex flex-wrap gap-1.5">
              <Badge tone="green">绿：已同步</Badge>
              <Badge tone="yellow">黄：待同步 / 本地有偏移</Badge>
              <Badge>灰：未检测到</Badge>
            </span>
          </div>

          {enabled.length === 0 ? (
            <Empty>
              当前没有启用任何 Agent。请到{" "}
              <button className="text-indigo-600 hover:underline" onClick={() => navigate("settings")}>
                设置
              </button>{" "}
              页选择要纳管的 Agent。
            </Empty>
          ) : (
            <div className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3 2xl:grid-cols-5">
              {enabled.map((p) => (
                <AgentCard key={p.agent} plan={p} onSettings={() => navigate("settings")} />
              ))}
            </div>
          )}

          {disabled.length > 0 && (
            <div className="mt-5 rounded-xl border border-dashed border-slate-300 bg-slate-50/60">
              <div className="flex items-center gap-2 px-4 py-2.5 text-sm text-slate-500">
                <button className="flex items-center gap-2 text-left" onClick={() => setShowDisabled(!showDisabled)}>
                  {showDisabled ? <ChevronDown className="h-4 w-4" /> : <ChevronRight className="h-4 w-4" />}
                  已停用 {disabled.length} 个：{disabled.map((d) => d.display_name).join("、")}（不参与扫描与同步）
                </button>
                <button className="ml-auto text-xs text-indigo-600 hover:underline" onClick={() => navigate("settings")}>
                  前往设置启用
                </button>
              </div>
              {showDisabled && (
                <div className="grid grid-cols-1 gap-2 px-4 pb-3 md:grid-cols-2 xl:grid-cols-3">
                  {disabled.map((d) => (
                    <div key={d.agent} className="rounded-lg border border-slate-200 bg-white/70 px-3 py-2 text-xs text-slate-400">
                      <div className="font-medium text-slate-500">
                        {d.display_name} <Badge>已停用</Badge>
                      </div>
                      <div className="mt-1 truncate font-mono">{d.rules_path}</div>
                      <div className="mt-0.5">本地 Skills {d.skills_local} · 本地 MCP {d.mcp_local}</div>
                    </div>
                  ))}
                </div>
              )}
            </div>
          )}

          <Card className="mt-6 p-4">
            <div className="mb-2 font-semibold text-slate-700">使用提示</div>
            <ol className="list-decimal space-y-1.5 pl-5 text-sm text-slate-600">
              <li>先在「设置」页选择要纳管的 Agent；停用的 Agent 不会被扫描，也绝不会被写入。</li>
              <li>首次使用点「扫描导入」，把本机现有规则、Skills、MCP 收拢到真源目录。</li>
              <li>在规则 / Skills / MCP 页编辑内容，用矩阵开关决定分发给哪些 Agent；也可以在规则页「本机文件直编」直接改某个 Agent 的规则文件。</li>
              <li>点「预览并同步」查看每个文件的 Diff，确认后才会写入；每次写入前都会自动备份，可一键回滚。</li>
            </ol>
          </Card>
        </>
      )}
    </div>
  );
}
