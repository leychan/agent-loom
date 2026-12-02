// 设置页：选择要纳管哪些 Agent（启用 / 停用，持久化到 hub.json）、查看本机检测状态、
// 自定义规则 / Skills / MCP 路径（支持一键恢复默认），以及 Skills 同步模式。

import { useEffect, useState } from "react";
import { RotateCcw, Save, CheckCircle2, CircleDashed } from "lucide-react";
import { api } from "../lib/api";
import { useApp } from "../lib/app-context";
import { AGENTS, type AgentId, type AgentPathInfo, type HubConfig, type SkillSyncMode } from "../lib/types";
import { Badge, Button, Card, Loading, PageHeader, Toggle } from "../components/ui";
import { DesktopEntrySettings } from "../components/DesktopEntrySettings";

/** 单个路径输入行：留空 = 使用默认路径 */
function PathField({
  label,
  value,
  current,
  def,
  onChange,
}: {
  label: string;
  value: string;
  current: string;
  def: string;
  onChange: (v: string) => void;
}) {
  return (
    <div>
      <div className="mb-1 flex items-center gap-2 text-xs font-medium text-slate-600">
        {label}
        {value.trim() ? <Badge tone="violet">已自定义</Badge> : <Badge>默认</Badge>}
      </div>
      <div className="flex items-center gap-2">
        <input
          className="min-w-0 flex-1 rounded-lg border border-slate-300 px-3 py-1.5 font-mono text-xs focus:border-indigo-500 focus:outline-none"
          placeholder={`默认：${def}`}
          value={value}
          onChange={(e) => onChange(e.target.value)}
        />
        <Button size="sm" variant="ghost" disabled={!value.trim()} onClick={() => onChange("")} title="恢复默认路径">
          <RotateCcw className="h-3.5 w-3.5" /> 恢复默认
        </Button>
      </div>
      <div className="mt-0.5 truncate font-mono text-[11px] text-slate-400" title={current}>
        当前生效：{current}
      </div>
    </div>
  );
}

type Draft = { rules_path: string; skills_dir: string; mcp_path: string };

function AgentSettingsCard({
  info,
  hub,
  onSaved,
}: {
  info: AgentPathInfo;
  hub: HubConfig;
  onSaved: () => void;
}) {
  const { toast } = useApp();
  const meta = AGENTS.find((a) => a.id === info.agent)!;
  const initial: Draft = {
    rules_path: info.override_rules ?? "",
    skills_dir: info.override_skills ?? "",
    mcp_path: info.override_mcp ?? "",
  };
  const [draft, setDraft] = useState<Draft>(initial);
  const [saving, setSaving] = useState(false);
  useEffect(() => setDraft(initial), [info.override_rules, info.override_skills, info.override_mcp]);
  const dirty = draft.rules_path !== initial.rules_path || draft.skills_dir !== initial.skills_dir || draft.mcp_path !== initial.mcp_path;

  /** 写入 hub.json（只修改本 Agent 的设置） */
  const persist = async (patch: Partial<HubConfig["agents"][AgentId]>, msg: string) => {
    setSaving(true);
    try {
      await api.saveHub({ ...hub, agents: { ...hub.agents, [info.agent]: { ...hub.agents[info.agent], ...patch } } });
      toast("success", msg);
      onSaved();
    } catch (e) {
      toast("error", (e as Error).message);
    } finally {
      setSaving(false);
    }
  };

  const clean = (s: string) => (s.trim() ? s.trim() : null);
  const savePaths = () =>
    persist(
      { rules_path: clean(draft.rules_path), skills_dir: clean(draft.skills_dir), mcp_path: clean(draft.mcp_path) },
      `${info.display_name} 路径设置已保存`,
    );

  return (
    <Card className={`p-4 ${info.enabled ? "" : "bg-slate-50"}`}>
      <div className="flex items-center gap-3">
        <div className="flex h-9 w-9 items-center justify-center rounded-lg text-sm font-bold text-white" style={{ background: info.enabled ? meta.color : "#94a3b8" }}>
          {meta.short[0]}
        </div>
        <div>
          <div className="font-semibold text-slate-800">{info.display_name}</div>
          <div className="mt-0.5 flex items-center gap-1.5 text-xs">
            {info.detected ? (
              <span className="inline-flex items-center gap-1 text-emerald-600">
                <CheckCircle2 className="h-3.5 w-3.5" /> 本机已检测到
              </span>
            ) : (
              <span className="inline-flex items-center gap-1 text-slate-400">
                <CircleDashed className="h-3.5 w-3.5" /> 本机未检测到
              </span>
            )}
            {!info.enabled && <Badge>已停用 · 不参与扫描与同步</Badge>}
          </div>
        </div>
        <div className="ml-auto flex items-center gap-2 text-sm text-slate-500">
          {info.enabled ? "已启用" : "已停用"}
          <Toggle
            checked={info.enabled}
            disabled={saving}
            onChange={(v) => persist({ enabled: v }, v ? `已启用 ${info.display_name}` : `已停用 ${info.display_name}，之后不会再对它写入`)}
          />
        </div>
      </div>
      <div className={`mt-4 grid grid-cols-1 gap-3 lg:grid-cols-3 ${info.enabled ? "" : "opacity-60"}`}>
        <PathField label="规则文件" value={draft.rules_path} current={info.rules} def={info.default_rules} onChange={(v) => setDraft({ ...draft, rules_path: v })} />
        <PathField label="Skills 目录" value={draft.skills_dir} current={info.skills} def={info.default_skills} onChange={(v) => setDraft({ ...draft, skills_dir: v })} />
        <PathField label="MCP 配置文件" value={draft.mcp_path} current={info.mcp[0] ?? ""} def={info.default_mcp} onChange={(v) => setDraft({ ...draft, mcp_path: v })} />
      </div>
      {info.mcp.length > 1 && <div className="mt-2 text-[11px] text-slate-400">附加 MCP 目标：{info.mcp.slice(1).join("、")}</div>}
      <div className="mt-3 flex justify-end gap-2">
        {dirty && (
          <Button size="sm" variant="ghost" onClick={() => setDraft(initial)}>
            撤销修改
          </Button>
        )}
        <Button size="sm" variant="primary" disabled={!dirty} loading={saving} onClick={savePaths}>
          <Save className="h-3.5 w-3.5" /> 保存路径
        </Button>
      </div>
    </Card>
  );
}

export default function SettingsPage() {
  const { toast, refreshKey, refresh } = useApp();
  const [hub, setHub] = useState<HubConfig | null>(null);
  const [paths, setPaths] = useState<AgentPathInfo[] | null>(null);
  const [savingTray, setSavingTray] = useState(false);

  useEffect(() => {
    Promise.all([api.getHub(), api.getAgentPaths()])
      .then(([h, p]) => {
        setHub(h);
        setPaths(p);
      })
      .catch((e) => toast("error", (e as Error).message));
  }, [refreshKey]);

  const setMode = async (m: SkillSyncMode) => {
    if (!hub) return;
    try {
      await api.saveHub({ ...hub, skill_sync_mode: m });
      refresh();
    } catch (e) {
      toast("error", (e as Error).message);
    }
  };

  const setTrayBehavior = async (enabled: boolean) => {
    setSavingTray(true);
    try {
      await api.setMinimizeToTray(enabled);
      setHub((current) => current && { ...current, minimize_to_tray: enabled });
      refresh();
    } catch (error) {
      toast("error", (error as Error).message);
    } finally {
      setSavingTray(false);
    }
  };

  if (!hub || !paths) return <Loading />;
  const enabledCount = paths.filter((p) => p.enabled).length;

  return (
    <div>
      <PageHeader
        title="设置"
        desc={
          <>
            选择要纳管的 Agent（当前启用 {enabledCount}/{paths.length} 个）。停用的 Agent 不会被扫描导入，也绝不会被同步写入。Agent 设置保存在 hub.json。
          </>
        }
      />
      <div className="space-y-3">
        {paths.map((p) => (
          <AgentSettingsCard key={p.agent} info={p} hub={hub} onSaved={refresh} />
        ))}
      </div>

      <Card className="mt-6 p-4">
        <div className="mb-3 font-semibold text-slate-700">Skills 同步模式</div>
        <div className="grid grid-cols-1 gap-2 md:grid-cols-3">
          {(
            [
              ["auto", "自动（推荐）", "按单个 skill 建软链接，失败时自动降级为受管复制"],
              ["symlink", "仅软链接", "始终尝试软链接（失败仍会降级并提示）"],
              ["copy", "受管复制", "复制目录 + 内容哈希清单，适合 Windows 无软链权限"],
            ] as [SkillSyncMode, string, string][]
          ).map(([m, label, desc]) => (
            <label key={m} className={`flex cursor-pointer items-start gap-2.5 rounded-lg border p-3 ${hub.skill_sync_mode === m ? "border-indigo-400 bg-indigo-50" : "border-slate-200 hover:bg-slate-50"}`}>
              <input type="radio" className="mt-1" checked={hub.skill_sync_mode === m} onChange={() => setMode(m)} />
              <div>
                <div className="text-sm font-medium text-slate-700">{label}</div>
                <div className="text-xs text-slate-400">{desc}</div>
              </div>
            </label>
          ))}
        </div>
      </Card>
      <Card className="mt-6 p-4">
        <label className="flex cursor-pointer items-start gap-2.5">
          <input type="checkbox" role="switch" className="mt-0.5 h-4 w-4 accent-indigo-600"
            checked={hub.minimize_to_tray} disabled={savingTray}
            onChange={(event) => setTrayBehavior(event.target.checked)} />
          <span>
            <span className="block text-sm font-medium text-slate-700">关闭窗口时最小化到系统托盘</span>
            <span className="mt-0.5 block text-xs text-slate-500">可随时通过托盘菜单显示窗口或退出应用。</span>
          </span>
        </label>
      </Card>
      <DesktopEntrySettings />
    </div>
  );
}
