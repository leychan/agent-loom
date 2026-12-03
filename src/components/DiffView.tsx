// Unified Diff 渲染组件：按行着色，并可对疑似密钥的值做掩码显示。

import { useMemo, useState } from "react";
import { useI18n } from "../lib/i18n";
import { Eye, EyeOff } from "lucide-react";

/** 键名中包含这些词的行，其值会被掩码（仅影响显示，不影响实际写入） */
const SECRET_RE = /(token|secret|password|passwd|api[_-]?key|authorization|bearer|cookie|credential|private)/i;

/** 把一行中 "KEY": "value" / KEY = "value" 形式的敏感值替换为 •••• */
export function maskLine(line: string): string {
  if (!SECRET_RE.test(line)) return line;
  return line
    .replace(/("[^"]*(?:token|secret|password|passwd|api[_-]?key|authorization|cookie|credential|private)[^"]*"\s*:\s*)"[^"]*"/gi, '$1"••••••"')
    .replace(/(\b[\w.-]*(?:token|secret|password|passwd|api[_-]?key|authorization|cookie|credential|private)[\w.-]*\s*=\s*)"[^"]*"/gi, '$1"••••••"')
    .replace(/(Bearer\s+)[A-Za-z0-9._\-+/=]+/g, "$1••••••");
}

export function DiffView({ diff, maxHeight = "max-h-96" }: { diff: string; maxHeight?: string }) {
  const { t } = useI18n();
  const [masked, setMasked] = useState(true);
  const lines = useMemo(() => diff.replace(/\n$/, "").split("\n"), [diff]);
  if (!diff.trim()) {
    return <div className="rounded-lg bg-slate-50 dark:bg-slate-800/70 p-3 text-xs text-slate-400">{t("无差异")}</div>;
  }
  return (
    <div className="relative overflow-hidden rounded-lg border border-slate-200 dark:border-slate-700">
      <button
        className="absolute right-2 top-2 z-10 inline-flex items-center gap-1 rounded bg-white/90 dark:bg-slate-800/95 px-2 py-0.5 text-xs text-slate-500 dark:text-slate-400 shadow hover:text-slate-700 dark:hover:text-slate-200"
        onClick={() => setMasked(!masked)}
        title={t("切换敏感值掩码")}
      >
        {masked ? <EyeOff className="h-3 w-3" /> : <Eye className="h-3 w-3" />}
        {masked ? t("已掩码") : t("明文")}
      </button>
      <pre className={`${maxHeight} overflow-auto bg-white dark:bg-slate-900 text-xs leading-5`}>
        {lines.map((l, i) => {
          let cls = "text-slate-600 dark:text-slate-300";
          if (l.startsWith("+++") || l.startsWith("---")) cls = "text-slate-500 dark:text-slate-400 font-semibold bg-slate-50 dark:bg-slate-800/70";
          else if (l.startsWith("@@")) cls = "text-sky-700 dark:text-sky-300 bg-sky-50 dark:bg-sky-950/50";
          else if (l.startsWith("+")) cls = "text-emerald-800 dark:text-emerald-300 bg-emerald-50 dark:bg-emerald-950/55";
          else if (l.startsWith("-")) cls = "text-rose-800 dark:text-rose-300 bg-rose-50 dark:bg-rose-950/55";
          return (
            <div key={i} className={`whitespace-pre px-3 ${cls}`}>
              {(masked ? maskLine(l) : l) || " "}
            </div>
          );
        })}
      </pre>
    </div>
  );
}
