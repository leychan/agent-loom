// 「预览并同步」弹窗（Dry-run Diff）。
// 预览和确认同步使用同一个覆盖选项，确认时同时传入本次预览的指纹。

import { useEffect, useState } from "react";
import { AlertTriangle, CheckCircle2, ChevronDown, ChevronRight, FileText, Link2, RefreshCw } from "lucide-react";
import { api } from "../lib/api";
import { useApp } from "../lib/app-context";
import type { AgentPlan, SkillAction, SyncPlan, SyncReport } from "../lib/types";
import { AgentChip, Badge, Button, Loading, Modal } from "./ui";
import { DiffView } from "./DiffView";

/** Skill 操作的中文名与配色 */
export const SKILL_ACTION_LABEL: Record<SkillAction, { text: string; tone: "green" | "yellow" | "red" | "blue" | "slate" | "violet" }> = {
  link: { text: "新建软链", tone: "green" },
  copy: { text: "受管复制", tone: "green" },
  update: { text: "更新", tone: "blue" },
  adopt: { text: "接管", tone: "violet" },
  overwrite: { text: "覆盖", tone: "red" },
  relink: { text: "重新链接", tone: "blue" },
  remove: { text: "移除", tone: "red" },
  conflict: { text: "跳过（冲突）", tone: "yellow" },
  unchanged: { text: "已同步", tone: "slate" },
};

function AgentSection({ plan }: { plan: AgentPlan }) {
  const changedFiles = plan.files.filter((f) => f.action !== "unchanged");
  const skillOps = plan.skills.filter((s) => s.action !== "unchanged");
  const hasConflict = skillOps.some((s) => s.action === "conflict");
  const [open, setOpen] = useState(plan.pending > 0 || hasConflict);
  const [openDiff, setOpenDiff] = useState<Record<string, boolean>>({});

  return (
    <div className="rounded-xl border border-slate-200">
      <button className="flex w-full items-center gap-3 px-4 py-3 text-left" onClick={() => setOpen(!open)}>
        {open ? <ChevronDown className="h-4 w-4 text-slate-400" /> : <ChevronRight className="h-4 w-4 text-slate-400" />}
        <AgentChip id={plan.agent} />
        <span className="font-medium text-slate-700">{plan.display_name}</span>
        <span className="ml-auto flex items-center gap-2">
          {plan.status === "disabled" && <Badge>已停用</Badge>}
          {plan.status === "undetected" && <Badge>未检测到</Badge>}
          {plan.pending > 0 ? <Badge tone="yellow">{plan.pending} 项变更</Badge> : plan.status === "synced" && <Badge tone="green">无变更</Badge>}
          {hasConflict && <Badge tone="yellow">Skill 冲突</Badge>}
        </span>
      </button>
      {open && (
        <div className="space-y-3 border-t border-slate-100 px-4 py-3">
          {plan.warnings.map((w, i) => (
            <div key={i} className="flex items-start gap-2 rounded-lg bg-amber-50 px-3 py-2 text-xs text-amber-800">
              <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" /> {w}
            </div>
          ))}
          {changedFiles.length === 0 && skillOps.length === 0 && plan.warnings.length === 0 && (
            <div className="text-xs text-slate-400">该 Agent 已与真源一致。</div>
          )}
          {changedFiles.map((f) => (
            <div key={f.path}>
              <button
                className="flex w-full items-center gap-2 text-left text-sm"
                onClick={() => setOpenDiff({ ...openDiff, [f.path]: !openDiff[f.path] })}
              >
                <FileText className="h-4 w-4 text-slate-400" />
                <Badge tone={f.action === "create" ? "green" : "blue"}>{f.action === "create" ? "新建" : "修改"}</Badge>
                <Badge>{f.category === "rules" ? "规则" : "MCP"}</Badge>
                <span className="font-mono text-xs text-slate-600">{f.display_path}</span>
                <span className="ml-auto text-xs text-indigo-600">{openDiff[f.path] ? "收起 Diff" : "查看 Diff"}</span>
              </button>
              {openDiff[f.path] && (
                <div className="mt-2">
                  <DiffView diff={f.diff} />
                </div>
              )}
            </div>
          ))}
          {plan.files
            .filter((f) => f.action === "unchanged" && f.note)
            .map((f) => (
              <div key={f.path + "note"} className="text-xs text-slate-400">
                {f.display_path}：{f.note}
              </div>
            ))}
          {skillOps.length > 0 && (
            <div>
              <div className="mb-1.5 flex items-center gap-1.5 text-xs font-medium text-slate-500">
                <Link2 className="h-3.5 w-3.5" /> Skills 变更（{plan.skills_dir}）
              </div>
              <div className="space-y-1">
                {skillOps.map((s) => (
                  <div key={s.target} className="flex items-center gap-2 text-xs">
                    <Badge tone={SKILL_ACTION_LABEL[s.action].tone}>{SKILL_ACTION_LABEL[s.action].text}</Badge>
                    <span className="font-mono text-slate-700">{s.name}</span>
                    {s.note && <span className="text-slate-400">— {s.note}</span>}
                  </div>
                ))}
              </div>
            </div>
          )}
        </div>
      )}
    </div>
  );
}

export function SyncPreviewModal({ onClose }: { onClose: () => void }) {
  const { toast, refresh } = useApp();
  const [plan, setPlan] = useState<SyncPlan | null>(null);
  const [overwriteSkillConflicts, setOverwriteSkillConflicts] = useState(false);
  const [recalculation, setRecalculation] = useState(0);
  const [loading, setLoading] = useState(true);
  const [applying, setApplying] = useState(false);
  const [report, setReport] = useState<SyncReport | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    // 关闭弹窗后忽略仍在返回的预览，下一次打开会重新按默认选项计算。
    let active = true;
    setLoading(true);
    setError(null);
    api.planSync(overwriteSkillConflicts)
      .then((nextPlan) => { if (active) setPlan(nextPlan); })
      .catch((e: Error) => { if (active) setError(e.message); })
      .finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [overwriteSkillConflicts, recalculation]);

  const skillConflicts = plan?.agents.some((a) =>
    a.skills.some((s) => s.action === "conflict" || s.action === "overwrite"),
  );
  const canApply = plan && plan.total_changes > 0 && !loading && !error;
  const close = () => { if (!applying) onClose(); };

  const apply = async () => {
    if (!plan || !canApply || applying) return;
    setApplying(true);
    try {
      const r = await api.applySync(plan.fingerprint, overwriteSkillConflicts);
      setReport(r);
      toast("success", r.backup_id ? `同步完成，已自动备份（${r.backup_id}）` : "已是最新，无需同步");
      refresh();
    } catch (e) {
      toast("error", (e as Error).message);
    } finally {
      setApplying(false);
    }
  };

  return (
    <Modal
      open
      onClose={close}
      title="同步预览（Dry-run）"
      width="max-w-5xl"
      footer={
        report ? (
          <Button variant="primary" onClick={onClose}>
            完成
          </Button>
        ) : (
          <>
            <Button variant="ghost" onClick={() => {
              setLoading(true);
              setRecalculation((previous) => previous + 1);
            }} disabled={loading || applying}>
              <RefreshCw className="h-4 w-4" /> 重新计算
            </Button>
            <Button onClick={close} disabled={applying}>取消</Button>
            <Button variant="primary" onClick={apply} loading={applying} disabled={!canApply}>
              确认同步{plan && !loading && !error ? `（${plan.total_changes} 项变更）` : ""}
            </Button>
          </>
        )
      }
    >
      {!report && (skillConflicts || overwriteSkillConflicts) && (
        <label className="mb-4 flex items-center gap-2 rounded-lg border border-amber-200 bg-amber-50 p-3 text-sm font-medium text-amber-900">
          <input
            type="checkbox"
            className="h-4 w-4 shrink-0 accent-amber-600"
            checked={overwriteSkillConflicts}
            disabled={loading || applying}
            onChange={(e) => {
              setLoading(true);
              setOverwriteSkillConflicts(e.target.checked);
            }}
          />
          以总库强制覆盖冲突的 Skill（覆盖前会自动备份原目录）
        </label>
      )}
      {loading && <Loading text="正在计算变更…" />}
      {error && <div className="rounded-lg bg-rose-50 p-3 text-sm text-rose-700">{error}</div>}
      {report && (
        <div className="space-y-3">
          <div className="flex items-center gap-2 rounded-lg bg-emerald-50 p-3 text-sm text-emerald-800">
            <CheckCircle2 className="h-5 w-5" />
            {report.backup_id ? (
              <span>
                同步完成！同步前状态已备份为 <code className="font-mono">{report.backup_id}</code>，可在「导入与备份」页一键回滚。
              </span>
            ) : (
              <span>所有 Agent 均已同步，无需变更。</span>
            )}
          </div>
          {report.files_written.length > 0 && (
            <div>
              <div className="mb-1 text-xs font-medium text-slate-500">已写入文件</div>
              <ul className="space-y-0.5 font-mono text-xs text-slate-600">
                {report.files_written.map((f) => (
                  <li key={f}>{f}</li>
                ))}
              </ul>
            </div>
          )}
          {report.skill_ops.length > 0 && (
            <div>
              <div className="mb-1 text-xs font-medium text-slate-500">Skills 操作</div>
              <ul className="space-y-0.5 font-mono text-xs text-slate-600">
                {report.skill_ops.map((f) => (
                  <li key={f}>{f}</li>
                ))}
              </ul>
            </div>
          )}
          {report.warnings.length > 0 && (
            <div>
              <div className="mb-1 text-xs font-medium text-slate-500">提示</div>
              <ul className="space-y-0.5 text-xs text-amber-700">
                {report.warnings.map((w, i) => (
                  <li key={i}>{w}</li>
                ))}
              </ul>
            </div>
          )}
        </div>
      )}
      {!loading && !error && !report && plan && (
        <div className="space-y-3">
          <div className="text-sm text-slate-600">
            {plan.total_changes > 0 ? (
              <>
                共 <b className="text-slate-800">{plan.total_changes}</b> 项变更。确认后会先自动备份所有将被修改的文件，再写入。
              </>
            ) : skillConflicts ? (
              "当前计划会跳过冲突的 Skill。"
            ) : (
              "所有 Agent 均已与真源一致，没有需要同步的内容。"
            )}
          </div>
          {plan.agents
            .filter((a) => a.enabled)
            .map((a) => (
              <AgentSection key={a.agent} plan={a} />
            ))}
          {plan.agents.some((a) => !a.enabled) && (
            <div className="text-xs text-slate-400">
              已停用（不会写入）：{plan.agents.filter((a) => !a.enabled).map((a) => a.display_name).join("、")}
            </div>
          )}
        </div>
      )}
    </Modal>
  );
}
