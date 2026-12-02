import { useState } from "react";
import { SlidersHorizontal } from "lucide-react";
import { api } from "../lib/api";
import { useApp } from "../lib/app-context";
import { useHub } from "../lib/hooks";
import type { ProfileDraft, ProfilePreset } from "../lib/types";
import { Button, Modal } from "./ui";

function editable(id: string, profile?: ProfilePreset): ProfileDraft {
  return {
    id,
    name: profile?.name ?? "",
    description: profile?.description ?? "",
    extraRule: profile?.extra_rule ?? "",
    captureCurrent: !profile,
  };
}

const field = "mt-1 w-full rounded-md border border-slate-300 px-3 py-2 text-sm focus:border-indigo-600 focus:outline-none";

export function ProfileControls() {
  const { hub } = useHub();
  const { refresh, toast, switchProfile, switchingProfile } = useApp();
  const [manage, setManage] = useState(false);
  const [editing, setEditing] = useState<ProfileDraft | null>(null);
  const [saving, setSaving] = useState(false);
  const busy = saving || switchingProfile;
  const [error, setError] = useState<string | null>(null);
  const profiles = Object.entries(hub?.profiles ?? {});
  const hasWork = !!hub?.profiles?.work;
  const hasPersonal = !!hub?.profiles?.personal;
  const showTemplates = !profiles.length || hasWork !== hasPersonal;

  const apply = async (id: string) => {
    if (!id || busy) return;
    if (await switchProfile(id)) setManage(false);
  };

  const save = async (draft: ProfileDraft) => {
    if (busy) return;
    setSaving(true);
    setError(null);
    try {
      const result = await api.saveProfile(draft);
      setEditing(null);
      refresh();
      toast("success", "已保存场景「" + result.name + "」");
    } catch (error) {
      setError((error as Error).message);
    } finally {
      setSaving(false);
    }
  };

  const remove = async (id: string, name: string) => {
    if (busy || !window.confirm("确定删除场景「" + name + "」？")) return;
    setSaving(true);
    setError(null);
    try {
      await api.deleteProfile(id);
      refresh();
    } catch (error) {
      setError((error as Error).message);
    } finally {
      setSaving(false);
    }
  };

  const close = () => {
    if (busy) return;
    setManage(false);
    setEditing(null);
    setError(null);
  };

  return (
    <>
      <div className="mb-3 px-3">
        <div className="mb-1 text-[11px] font-medium text-slate-500">场景</div>
        <div className="flex items-center gap-1">
          <select aria-label="切换场景" value={hub?.active_profile ?? ""} disabled={busy || !profiles.length}
            className="min-w-0 flex-1 rounded-md border border-slate-200 bg-slate-50 px-2 py-1.5 text-xs text-slate-700 disabled:text-slate-500"
            onChange={(event) => apply(event.target.value)}>
            <option value="" disabled>{profiles.length ? "选择场景" : "尚未创建场景"}</option>
            {profiles.map(([id, profile]) => <option value={id} key={id}>{profile.name}</option>)}
          </select>
          <button type="button" aria-label="管理场景" title="管理场景" disabled={!hub || busy} onClick={() => setManage(true)}
            className="rounded-md border border-slate-200 p-1.5 text-slate-600 hover:bg-slate-50 disabled:opacity-50">
            <SlidersHorizontal className="h-4 w-4" />
          </button>
        </div>
      </div>
      {manage && (
        <Modal open title={editing ? "编辑场景" : "管理场景"} width="max-w-2xl" onClose={close}
          footer={editing ? <>
            <Button disabled={busy} onClick={() => { setEditing(null); setError(null); }}>返回</Button>
            <Button variant="primary" loading={busy} disabled={!editing.name.trim()} onClick={() => save(editing)}>保存场景</Button>
          </> : <>
            <Button disabled={busy} onClick={close}>完成</Button>
            <Button variant="primary" disabled={busy} onClick={() => setEditing(editable(crypto.randomUUID()))}>新建场景</Button>
          </>}>
          {editing ? (
            <div className="space-y-3">
              <label className="block text-sm text-slate-700">名称
                <input autoFocus className={field} value={editing.name} onChange={(event) => setEditing({ ...editing, name: event.target.value })} />
              </label>
              <label className="block text-sm text-slate-700">说明
                <input className={field} value={editing.description}
                  onChange={(event) => setEditing({ ...editing, description: event.target.value })} />
              </label>
              <label className="block text-sm text-slate-700">场景附加规则（可选）
                <textarea className={field + " min-h-28 font-mono"} value={editing.extraRule ?? ""}
                  onChange={(event) => setEditing({ ...editing, extraRule: event.target.value })} />
              </label>
              <label className="flex items-center gap-2 text-sm text-slate-700">
                <input type="checkbox" className="accent-indigo-600" checked={editing.captureCurrent}
                  onChange={(event) => setEditing({ ...editing, captureCurrent: event.target.checked })} />
                记录当前 Agent、Skills 和 MCP 开关
              </label>
            </div>
          ) : profiles.length > 0 && (
            <ul className="divide-y divide-slate-100">
              {profiles.map(([id, profile]) => (
                <li key={id} className="flex items-center gap-2 py-2.5">
                  <div className="min-w-0 flex-1">
                    <div className="break-words text-sm font-medium text-slate-800">
                      {profile.name} {hub?.active_profile === id && <span className="ml-1 text-xs text-indigo-700">当前场景</span>}
                    </div>
                    {profile.description && <p className="text-xs text-slate-500">{profile.description}</p>}
                  </div>
                  <Button size="sm" onClick={() => apply(id)} disabled={busy}>切换</Button>
                  <Button size="sm" onClick={() => setEditing(editable(id, profile))} disabled={busy}>编辑</Button>
                  <Button size="sm" variant="ghost" onClick={() => remove(id, profile.name)} disabled={busy}>删除</Button>
                </li>
              ))}
            </ul>
          )}
          {!editing && showTemplates && (
            <div className="mt-3 space-y-3">
              {!profiles.length && <p className="text-sm text-slate-600">将常用的 Agent、Skills 和 MCP 开关存成场景，随时切换。</p>}
              <div className="flex flex-wrap gap-2">
                {!hasWork && <Button disabled={busy} onClick={() => save({
                  ...editable("work"), name: "💼 工作模式", description: "保存当前工作配置",
                })}>将当前配置存为「💼 工作模式」</Button>}
                {!hasPersonal && <Button disabled={busy} onClick={() => save({
                  ...editable("personal"), name: "🏠 个人模式", description: "关闭飞书等业务技能",
                  personalTemplate: true,
                })}>新建精简「🏠 个人模式」</Button>}
              </div>
            </div>
          )}
          {error && <p role="alert" className="mt-3 rounded bg-rose-50 p-2 text-sm text-rose-700">{error}</p>}
        </Modal>
      )}
    </>
  );
}
