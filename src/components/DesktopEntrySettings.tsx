import { useEffect, useState } from "react";
import { AppWindow } from "lucide-react";
import { api } from "../lib/api";
import type { DesktopStatus } from "../lib/types";
import { useI18n } from "../lib/i18n";
import { Badge, Button, Card } from "./ui";

const labels = { installed: "已安装", outdated_path: "路径需要更新", not_installed: "未安装", unsupported: "当前平台不支持" };

export function DesktopEntrySettings() {
  const { t, diagnostic } = useI18n();
  const [desktop, setDesktop] = useState<DesktopStatus | null>(null);
  const [busy, setBusy] = useState<"install" | "uninstall" | null>(null);
  const [error, setError] = useState("");

  useEffect(() => {
    let active = true;
    api.getDesktopEntryStatus().then((value) => { if (active) setDesktop(value); },
      (error: Error) => { if (active) setError(error.message); });
    return () => { active = false; };
  }, []);

  const update = async (action: "install" | "uninstall") => {
    setBusy(action);
    setError("");
    try {
      setDesktop(await (action === "install" ? api.installDesktopEntry() : api.uninstallDesktopEntry()));
    } catch (error) { setError((error as Error).message); }
    finally { setBusy(null); }
  };

  return <Card className="mt-6 space-y-3 p-4">
    <h2 className="flex items-center gap-2 font-semibold text-slate-700 dark:text-slate-200">
      <AppWindow className="size-4 text-indigo-600 dark:text-indigo-300" /> {t("桌面快捷方式")}
      {desktop && <Badge tone={desktop.status === "installed" ? "green" : "slate"}>{t(labels[desktop.status])}</Badge>}
    </h2>
    {desktop && <p className="break-all text-xs text-slate-600 dark:text-slate-300">{t("当前可执行文件")} <code>{desktop.executable}</code></p>}
    {desktop?.is_linux && <div className="flex flex-wrap gap-2">
      <Button disabled={!!busy || desktop.status === "installed"} loading={busy === "install"} onClick={() => update("install")}>
        {desktop.status === "outdated_path" ? t("更新路径") : t("安装到应用菜单")}
      </Button>
      {(desktop.status === "installed" || desktop.status === "outdated_path") && (
        <Button disabled={!!busy} loading={busy === "uninstall"} onClick={() => update("uninstall")}>{t("卸载快捷方式")}</Button>
      )}
    </div>}
    {error && <p role="alert" className="text-sm text-rose-700 dark:text-rose-300">{diagnostic(error)}</p>}
  </Card>;
}
