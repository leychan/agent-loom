import { useEffect, useState } from "react";
import { ArrowDownToLine, ArrowUpFromLine, Cloud, Eye, EyeOff } from "lucide-react";
import { api } from "../lib/api";
import { useApp } from "../lib/app-context";
import { THEME_OPTIONS } from "../lib/theme";
import type { WebDavConfig, WebDavPullPreview, WebDavPullResult, WebDavPushResult, WebDavSkill } from "../lib/types";
import { LANGUAGE_OPTIONS, useI18n } from "../lib/i18n";
import { Badge, Button, Card, Modal } from "./ui";

const field = "mt-1 w-full rounded-lg border border-slate-300 dark:border-slate-600 px-2.5 py-1.5 text-sm focus:border-indigo-500 focus:outline-none";
const defaults: WebDavConfig = {
  url: "", username: "", password: "", remote_filename: "agent-loom-sync.json", encrypt_enabled: false, strip_mcp_secrets: false,
};

function SkillList({ label, items, collapsed }: { label: string; items: WebDavSkill[]; collapsed?: boolean }) {
  return <details open={!collapsed && items.length > 0} className="rounded-md border border-slate-200 dark:border-slate-700 p-2">
    <summary className="cursor-pointer font-medium text-slate-700 dark:text-slate-200">{label} ({items.length})</summary>
    {items.length > 0 && <ul className="mt-1 max-h-32 overflow-auto">
      {items.map((item) => <li className="break-all font-mono text-xs text-slate-600 dark:text-slate-300" key={item.name}>{item.name}
        {item.source_type !== "local" && <span className="ml-2 text-slate-500 dark:text-slate-400">{item.source_type}</span>}
      </li>)}
    </ul>}
  </details>;
}

export function WebDavSettings({ onViewBackups }: { onViewBackups: () => void }) {
  const { t, diagnostic, locale } = useI18n();
  const { refresh, openSync } = useApp();
  const [config, setConfig] = useState(defaults);
  const [saved, setSaved] = useState<WebDavConfig | null>(null);
  const [passphrase, setPassphrase] = useState("");
  const [showPassword, setShowPassword] = useState(false);
  const [busy, setBusy] = useState<"save" | "test" | "push" | "preview" | "pull" | null>(null);
  const [preview, setPreview] = useState<WebDavPullPreview | null>(null);
  const [autoInstall, setAutoInstall] = useState(false);
  const [pushed, setPushed] = useState<WebDavPushResult | null>(null);
  const [pulled, setPulled] = useState<WebDavPullResult | null>(null);
  const [message, setMessage] = useState("");
  const [error, setError] = useState("");
  const dirty = !!saved && JSON.stringify(saved) !== JSON.stringify(config);
  const canConnect = !!saved?.url && !dirty && !busy;

  useEffect(() => {
    let active = true;
    api.getWebDavConfig().then((loaded) => {
      if (active) { setConfig(loaded); setSaved(loaded); }
    }, (error: Error) => {
      if (active) { setSaved(defaults); setError(error.message); }
    });
    return () => { active = false; };
  }, []);

  const patch = (value: Partial<WebDavConfig>) => {
    setConfig((previous) => ({ ...previous, ...value }));
    setError("");
    setMessage("");
  };

  const run = async (operation: NonNullable<typeof busy>, execute: () => Promise<void>) => {
    setBusy(operation);
    setError("");
    setMessage("");
    setPushed(null);
    setPulled(null);
    try { await execute(); }
    catch (error) { setError((error as Error).message); }
    finally { setBusy(null); }
  };
  const save = () => run("save", async () => {
    const next = await api.saveWebDavConfig(config);
    setSaved(next);
    setConfig(next);
    setMessage(t("连接配置已保存。"));
  });
  const push = () => {
    const contents = config.strip_mcp_secrets ? t("MCP 环境变量和请求头只保留键名。") : t("同步包包含 MCP 环境变量和请求头的值。");
    if (window.confirm(t("推送会替换远端同名同步包。") + contents)) {
      void run("push", async () => setPushed(await api.webDavPush(passphrase || null)));
    }
  };
  const pull = () => {
    if (!preview) return;
    void run("pull", async () => {
      setPulled(await api.webDavPullApply(passphrase || null, autoInstall, preview.fingerprint));
      setPreview(null);
      refresh();
    });
  };

  return (
    <Card className="space-y-4 p-4">
      <div>
        <h2 className="flex items-center gap-2 font-semibold text-slate-700 dark:text-slate-200"><Cloud className="h-4 w-4 text-indigo-600 dark:text-indigo-300" /> {t("WebDAV 云同步")}</h2>
        <p className="mt-1 text-xs text-slate-600 dark:text-slate-300">{t("同步规则、MCP、场景、外观偏好和技能清单。技能文件按需从原来源补装。")}</p>
      </div>
      <div className="grid gap-3 sm:grid-cols-2">
        <label className="text-xs text-slate-700 dark:text-slate-200">{t("WebDAV 目录")}
          <input className={field} value={config.url} disabled={!!busy || !saved}
            placeholder="https://nas.example/dav/agent-loom/" onChange={(e) => patch({ url: e.target.value })} />
        </label>
        <label className="text-xs text-slate-700 dark:text-slate-200">{t("远端文件名")}
          <input className={field} value={config.remote_filename} disabled={!!busy || !saved}
            onChange={(e) => patch({ remote_filename: e.target.value })} />
        </label>
        <label className="text-xs text-slate-700 dark:text-slate-200">{t("用户名")}
          <input className={field} value={config.username} autoComplete="username" disabled={!!busy || !saved}
            onChange={(e) => patch({ username: e.target.value })} />
        </label>
        <div>
          <label htmlFor="webdav-password" className="text-xs text-slate-700 dark:text-slate-200">{t("应用密码")}</label>
          <div className="flex gap-2">
            <input id="webdav-password" className={field} type={showPassword ? "text" : "password"} autoComplete="off"
              value={config.password} disabled={!!busy || !saved} onChange={(e) => patch({ password: e.target.value })} />
            <Button type="button" variant="ghost" aria-label={showPassword ? t("隐藏应用密码") : t("显示应用密码")} onClick={() => setShowPassword(!showPassword)}>
              {showPassword ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
            </Button>
          </div>
        </div>
      </div>
      <div className="flex flex-wrap gap-4 text-sm text-slate-700 dark:text-slate-200">
        <label className="flex items-center gap-2">
          <input type="checkbox" className="accent-indigo-600" checked={config.encrypt_enabled} disabled={!!busy || !saved}
            onChange={(e) => patch({ encrypt_enabled: e.target.checked })} />
          {t("启用主密码 AES-256 加密")}
        </label>
        <label className="flex items-center gap-2">
          <input type="checkbox" className="accent-indigo-600" checked={config.strip_mcp_secrets} disabled={!!busy || !saved}
            onChange={(e) => patch({ strip_mcp_secrets: e.target.checked })} />
          {t("上传时剥离 MCP 环境变量和请求头的值")}
        </label>
      </div>
      <label className="block max-w-md text-xs text-slate-700 dark:text-slate-200">{t("同步包主密码（本次使用）")}
        <input className={field} type="password" autoComplete="off" value={passphrase} disabled={!!busy}
          placeholder={t("加密推送或拉取加密包时填写")} onChange={(e) => setPassphrase(e.target.value)} />
      </label>
      {config.url.trimStart().toLowerCase().startsWith("http:") && <p className="text-xs text-amber-800 dark:text-amber-300">{t("HTTP 不加密连接凭据。开启主密码只会加密同步包。")}</p>}
      <div className="flex flex-wrap gap-2">
        <Button onClick={save} disabled={!dirty || !!busy} loading={busy === "save"}>{t("保存配置")}</Button>
        <Button onClick={() => run("test", async () => setMessage(await api.testWebDavConnection()))} disabled={!canConnect} loading={busy === "test"}>{t("测试连接")}</Button>
        <Button onClick={push} disabled={!canConnect || (config.encrypt_enabled && !passphrase)} loading={busy === "push"}>
          <ArrowUpFromLine className="size-4" /> {t("推送到 WebDAV")}
        </Button>
        <Button variant="primary" onClick={() => run("preview", async () => {
          setPreview(await api.webDavPullPreview(passphrase || null));
          setAutoInstall(false);
        })} disabled={!canConnect} loading={busy === "preview"}><ArrowDownToLine className="size-4" /> {t("从 WebDAV 拉取（预览）")}</Button>
      </div>
      {message && <p role="status" className="text-sm text-emerald-700 dark:text-emerald-300">{diagnostic(message)}</p>}
      {error && !preview && <p role="alert" className="text-sm text-rose-700 dark:text-rose-300">{diagnostic(error)}</p>}
      {pushed && <div role="status" className="rounded bg-emerald-50 dark:bg-emerald-950/55 p-3 text-sm text-emerald-800 dark:text-emerald-300">
        <p>{t("已上传")} {pushed.bytes.toLocaleString(locale)} {t("字节 ·")} {pushed.encrypted ? t("已加密") : t("明文")}</p>
        <p>{t("包含")} {pushed.included.map(diagnostic).join(t("、"))}</p><p>{t("排除")} {pushed.excluded.map(diagnostic).join(t("、"))}</p>
      </div>}
      {pulled && <div role="status" className="space-y-2 rounded bg-emerald-50 dark:bg-emerald-950/55 p-3 text-sm text-emerald-800 dark:text-emerald-300">
        <p>{t("已更新总库 · 备份")} <code>{pulled.backup_id}</code></p>
        {pulled.installed.length > 0 && <p>{t("已补装")} {pulled.installed.join(t("、"))}</p>}
        {pulled.failed.map((item) => <p className="text-rose-700 dark:text-rose-300" key={item.name}>{item.name}　{diagnostic(item.error)}</p>)}
        <div className="flex flex-wrap gap-2">
          <Button size="sm" onClick={onViewBackups}>{t("查看备份")}</Button>
          <Button size="sm" onClick={openSync}>{t("预览并同步到本机 Agent")}</Button>
        </div>
      </div>}
      {preview && <Modal open title={t("WebDAV 拉取预览")} onClose={() => { if (!busy) setPreview(null); }} footer={<>
        <Button disabled={!!busy} onClick={() => setPreview(null)}>{t("取消")}</Button>
        <Button variant="primary" loading={busy === "pull"} onClick={pull}>{t("备份并应用")}</Button>
      </>}>
        <div className="space-y-3 text-sm">
          <div className="flex flex-wrap gap-2">
            <Badge>{t("规则变化")} {preview.rules_changes}</Badge><Badge>{t("MCP 变化")} {preview.mcp_changes}</Badge>
            <Badge>{t("场景变化")} {preview.scene_changes}</Badge>
            {preview.theme_change && <Badge>{t("外观将切换为")} {t(THEME_OPTIONS.find(({ mode }) => mode === preview.theme_change)?.label ?? "")}</Badge>}
            {preview.language_change && <Badge>{t("语言将切换为")} {t(LANGUAGE_OPTIONS.find(({ mode }) => mode === preview.language_change)?.label ?? "")}</Badge>}
            <Badge>{preview.encrypted ? t("已解密") : t("明文包")}</Badge>
          </div>
          <SkillList label={t("本机已有")} items={preview.installed} collapsed />
          <SkillList label={t("缺失，可联网补装")} items={preview.installable} />
          <SkillList label={t("缺失，无远端来源")} items={preview.unavailable} />
          <label className="flex items-center gap-2">
            <input type="checkbox" className="accent-indigo-600" checked={autoInstall} disabled={!!busy || !preview.installable.length}
              onChange={(e) => setAutoInstall(e.target.checked)} />
            {t("自动从清单中的来源补装缺失技能")}
          </label>
          <p className="text-xs text-slate-600 dark:text-slate-300">{t("应用会更新总库开关、规则与 MCP，并保留本机自定义路径。")}</p>
          {error && <p role="alert" className="text-rose-700 dark:text-rose-300">{diagnostic(error)}</p>}
        </div>
      </Modal>}
    </Card>
  );
}
