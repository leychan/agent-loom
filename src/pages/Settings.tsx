// 设置页：选择要纳管哪些 Agent（启用 / 停用，持久化到 hub.json）、查看本机检测状态、
// 自定义规则 / Skills / MCP 路径（支持一键恢复默认），以及 Skills 同步模式。

import { useEffect, useState } from "react";
import { RotateCcw, Save, CheckCircle2, CircleDashed } from "lucide-react";
import { api } from "../lib/api";
import { useApp } from "../lib/app-context";
import { THEME_OPTIONS } from "../lib/theme";
import type { AgentId, AgentPathInfo, HubConfig, SkillSyncMode } from "../lib/types";
import { AgentMark, Badge, Button, Card, Empty, Loading, PageHeader, Toggle } from "../components/ui";
import { LANGUAGE_OPTIONS, useI18n } from "../lib/i18n";
import { DesktopEntrySettings } from "../components/DesktopEntrySettings";

/** 两种偏好共用原生单选组，支持方向键切换。 */
function PreferenceSwitch<T extends string>({ name, options, value, disabled, onChange, label }: {
  name: string;
  label: string;
  options: readonly { mode: T; label: string }[];
  value: T;
  disabled: boolean;
  onChange: (mode: T) => void;
}) {
  const { t } = useI18n();
  return (
    <fieldset disabled={disabled}>
      <legend className="mb-2 text-sm font-medium text-slate-700 dark:text-slate-200">{t(label)}</legend>
      <div className="inline-flex rounded-lg bg-slate-100 dark:bg-slate-800 p-1">
        {options.map(({ mode, label: optionLabel }) => (
          <label key={mode} className="relative cursor-pointer">
            <input type="radio" name={name} value={mode} className="peer sr-only" checked={mode === value} onChange={() => onChange(mode)} />
            <span className="block rounded-md px-3 py-1.5 text-sm text-slate-600 dark:text-slate-300 peer-checked:bg-white dark:peer-checked:bg-slate-900 peer-checked:font-medium peer-checked:text-indigo-700 dark:peer-checked:text-indigo-300 peer-checked:shadow-sm peer-focus-visible:outline-2 peer-focus-visible:outline-indigo-500 peer-disabled:opacity-60">
              {t(optionLabel)}
            </span>
          </label>
        ))}
      </div>
    </fieldset>
  );
}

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
  const { t } = useI18n();
  return (
    <div>
      <div className="mb-1 flex items-center gap-2 text-xs font-medium text-slate-600 dark:text-slate-300">
        {label}
        {value.trim() ? <Badge tone="violet">{t("已自定义")}</Badge> : <Badge>{t("默认")}</Badge>}
      </div>
      <div className="flex items-center gap-2">
        <input
          className="min-w-0 flex-1 rounded-lg border border-slate-300 dark:border-slate-600 px-3 py-1.5 font-mono text-xs focus:border-indigo-500 focus:outline-none"
          placeholder={t("默认：{0}", def)}
          value={value}
          onChange={(e) => onChange(e.target.value)}
        />
        <Button size="sm" variant="ghost" disabled={!value.trim()} onClick={() => onChange("")} title={t("恢复默认路径")}>
          <RotateCcw className="h-3.5 w-3.5" /> {t("恢复默认")}
        </Button>
      </div>
      <div className="mt-0.5 truncate font-mono text-[11px] text-slate-400" title={current}>
        {t("当前生效：")}{current}
      </div>
    </div>
  );
}

type Draft = { rules_path: string; skills_dir: string; mcp_path: string };
const AGENT_FILTERS = [
  { id: "all", label: "全部" },
  { id: "enabled", label: "已启用" },
  { id: "detected", label: "本机已检测到" },
] as const;

function AgentSettingsCard({
  info,
  hub,
  onSaved,
}: {
  info: AgentPathInfo;
  hub: HubConfig;
  onSaved: () => void;
}) {
  const { t, diagnostic } = useI18n();
  const { toast } = useApp();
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
      t("{0} 路径设置已保存", info.display_name),
    );

  return (
    <Card className={`p-4 ${info.enabled ? "" : "border-dashed"}`}>
      <div className="flex items-center gap-3">
        <AgentMark id={info.agent} muted={!info.enabled} />
        <div>
          <div className="font-semibold text-slate-800 dark:text-slate-100">{info.display_name}</div>
          <div className="mt-0.5 flex items-center gap-1.5 text-xs">
            {info.detected ? (
              <span className="inline-flex items-center gap-1 text-emerald-600 dark:text-emerald-300">
                <CheckCircle2 className="h-3.5 w-3.5" /> {t("本机已检测到")}
              </span>
            ) : (
              <span className="inline-flex items-center gap-1 text-slate-400">
                <CircleDashed className="h-3.5 w-3.5" /> {t("本机未检测到")}
              </span>
            )}
            {!info.enabled && <Badge>{t("已停用 · 不参与扫描与同步")}</Badge>}
          </div>
        </div>
        <div className="ml-auto flex items-center gap-2 text-sm text-slate-500 dark:text-slate-400">
          {info.enabled ? t("已启用") : t("已停用")}
          <Toggle
            title={t("启用 {0}", info.display_name)}
            checked={info.enabled}
            disabled={saving}
            onChange={(v) => persist({ enabled: v }, v ? t("已启用 {0}", info.display_name) : t("已停用 {0}，之后不会再对它写入", info.display_name))}
          />
        </div>
      </div>
      <div className="mt-4 grid grid-cols-1 gap-3 lg:grid-cols-3">
        <PathField label={t("规则文件")} value={draft.rules_path} current={info.rules} def={info.default_rules} onChange={(v) => setDraft({ ...draft, rules_path: v })} />
        <PathField label={t("Skills 目录")} value={draft.skills_dir} current={info.skills} def={info.default_skills} onChange={(v) => setDraft({ ...draft, skills_dir: v })} />
        <PathField label={t("MCP 配置文件")} value={draft.mcp_path} current={info.mcp[0] ?? ""} def={info.default_mcp} onChange={(v) => setDraft({ ...draft, mcp_path: v })} />
      </div>
      {info.mcp.length > 1 && <div className="mt-2 text-[11px] text-slate-400">{t("附加 MCP 目标：")} {info.mcp.slice(1).map(diagnostic).join(t("、"))}</div>}
      <div className="mt-3 flex justify-end gap-2">
        {dirty && (
          <Button size="sm" variant="ghost" onClick={() => setDraft(initial)}>
            {t("撤销修改")}
          </Button>
        )}
        <Button size="sm" variant="primary" disabled={!dirty} loading={saving} onClick={savePaths}>
          <Save className="h-3.5 w-3.5" /> {t("保存路径")}
        </Button>
      </div>
    </Card>
  );
}

export default function SettingsPage() {
  const { t, language, savingLanguage, setLanguage } = useI18n();
  const { toast, refreshKey, refresh, theme, savingTheme, setTheme } = useApp();
  const [hub, setHub] = useState<HubConfig | null>(null);
  const [paths, setPaths] = useState<AgentPathInfo[] | null>(null);
  const [savingTray, setSavingTray] = useState(false);
  const [filter, setFilter] = useState<(typeof AGENT_FILTERS)[number]["id"]>("all");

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

  const enabledCount = paths?.filter((p) => p.enabled).length;
  const visiblePaths = paths?.filter((p) => filter === "all" || p[filter]) ?? [];

  return (
    <div>
      <PageHeader
        title={t("设置")}
        desc={
          <>
            {t("选择要纳管的 Agent")}{paths && t("（当前启用 {0}/{1} 个）", enabledCount, paths.length)}{t("。停用的 Agent 不会被扫描导入，也绝不会被同步写入。Agent 设置保存在 hub.json。")}
          </>
        }
      />
      <Card className="mb-6 p-4">
        <h2 className="mb-3 font-semibold text-slate-700 dark:text-slate-200">{t("外观与偏好")}</h2>
        <div className="flex flex-wrap gap-x-8 gap-y-4">
          <PreferenceSwitch name="theme" label="外观主题" options={THEME_OPTIONS} value={theme} disabled={savingTheme} onChange={(mode) => void setTheme(mode)} />
          <PreferenceSwitch name="language" label="界面语言" options={LANGUAGE_OPTIONS} value={language} disabled={savingLanguage} onChange={(mode) => void setLanguage(mode)} />
        </div>
      </Card>
      {!hub || !paths ? <Loading /> : (
        <>
          <div className="mb-3 flex flex-wrap items-center gap-2" role="group" aria-label={t("筛选 Agent")}>
            {AGENT_FILTERS.map(({ id, label }) => (
              <Button key={id} size="sm" variant={filter === id ? "primary" : "secondary"}
                aria-pressed={filter === id} onClick={() => setFilter(id)}>{t(label)}</Button>
            ))}
          </div>
          <div className="space-y-3">
            {visiblePaths.map((p) => (
              <AgentSettingsCard key={p.agent} info={p} hub={hub} onSaved={refresh} />
            ))}
            {visiblePaths.length === 0 && <Empty>{t("没有符合筛选条件的 Agent。")}</Empty>}
          </div>

          <Card className="mt-6 p-4">
            <div className="mb-3 font-semibold text-slate-700 dark:text-slate-200">{t("Skills 同步模式")}</div>
            <div className="grid grid-cols-1 gap-2 md:grid-cols-3">
              {(
                [
                  ["auto", t("自动（推荐）"), t("按单个 skill 建软链接，失败时自动降级为受管复制")],
                  ["symlink", t("仅软链接"), t("始终尝试软链接（失败仍会降级并提示）")],
                  ["copy", t("受管复制"), t("复制目录 + 内容哈希清单，适合 Windows 无软链权限")],
                ] as [SkillSyncMode, string, string][]
              ).map(([m, label, desc]) => (
                <label key={m} className={`flex cursor-pointer items-start gap-2.5 rounded-lg border p-3 ${hub.skill_sync_mode === m ? "border-indigo-400 bg-indigo-50 dark:bg-indigo-950/60" : "border-slate-200 dark:border-slate-700 hover:bg-slate-50 dark:hover:bg-slate-800/70"}`}>
                  <input type="radio" className="mt-1" checked={hub.skill_sync_mode === m} onChange={() => setMode(m)} />
                  <div>
                    <div className="text-sm font-medium text-slate-700 dark:text-slate-200">{label}</div>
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
                <span className="block text-sm font-medium text-slate-700 dark:text-slate-200">{t("关闭窗口时最小化到系统托盘")}</span>
                <span className="mt-0.5 block text-xs text-slate-500 dark:text-slate-400">{t("可随时通过托盘菜单显示窗口或退出应用。")}</span>
              </span>
            </label>
          </Card>
          <DesktopEntrySettings />
        </>
      )}
    </div>
  );
}
