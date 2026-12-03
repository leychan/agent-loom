// 通用 UI 组件：按钮、弹窗、开关、徽标、提示等。
// 统一使用 Tailwind 样式，保持界面风格一致。

import { useEffect, type CSSProperties, type ReactNode } from "react";
import { X, Loader2 } from "lucide-react";
import { AGENTS, type AgentId } from "../lib/types";
import { useI18n } from "../lib/i18n";

type BtnVariant = "primary" | "secondary" | "ghost" | "danger";

const btnStyles: Record<BtnVariant, string> = {
  primary: "bg-indigo-600 text-white hover:bg-indigo-700 disabled:bg-indigo-300 dark:disabled:bg-indigo-900",
  secondary: "bg-white dark:bg-slate-900 text-slate-700 dark:text-slate-200 border border-slate-300 dark:border-slate-600 hover:bg-slate-50 dark:hover:bg-slate-800/70 disabled:text-slate-400",
  ghost: "text-slate-600 dark:text-slate-300 hover:bg-slate-100 dark:hover:bg-slate-800 disabled:text-slate-300 dark:disabled:text-slate-500",
  danger: "bg-rose-600 text-white hover:bg-rose-700 disabled:bg-rose-300 dark:disabled:bg-rose-900",
};

/** 按钮 */
export function Button({
  children,
  variant = "secondary",
  size = "md",
  loading,
  className = "",
  ...rest
}: React.ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: BtnVariant;
  size?: "sm" | "md";
  loading?: boolean;
}) {
  const sz = size === "sm" ? "px-2.5 py-1 text-xs" : "px-3.5 py-2 text-sm";
  return (
    <button
      {...rest}
      disabled={rest.disabled || loading}
      className={`inline-flex items-center gap-1.5 rounded-lg font-medium transition-colors disabled:cursor-not-allowed ${sz} ${btnStyles[variant]} ${className}`}
    >
      {loading && <Loader2 className="h-4 w-4 animate-spin" />}
      {children}
    </button>
  );
}

/** 模态弹窗（Esc 关闭） */
export function Modal({
  open,
  title,
  onClose,
  children,
  footer,
  width = "max-w-4xl",
}: {
  open: boolean;
  title: ReactNode;
  onClose: () => void;
  children: ReactNode;
  footer?: ReactNode;
  width?: string;
}) {
  useEffect(() => {
    if (!open) return;
    const h = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", h);
    return () => window.removeEventListener("keydown", h);
  }, [open, onClose]);
  if (!open) return null;
  return (
    <div className="fixed inset-0 z-40 flex items-center justify-center bg-slate-900/40 dark:bg-black/60 p-6" onMouseDown={onClose}>
      <div
        className={`flex max-h-full w-full ${width} flex-col overflow-hidden rounded-2xl bg-white dark:bg-slate-900 shadow-2xl`}
        onMouseDown={(e) => e.stopPropagation()}
      >
        <div className="flex items-center justify-between border-b border-slate-200 dark:border-slate-700 px-5 py-3.5">
          <div className="text-base font-semibold text-slate-800 dark:text-slate-100">{title}</div>
          <button className="rounded-md p-1 text-slate-400 hover:bg-slate-100 dark:hover:bg-slate-800 hover:text-slate-600 dark:hover:text-slate-300" onClick={onClose}>
            <X className="h-5 w-5" />
          </button>
        </div>
        <div className="min-h-0 flex-1 overflow-auto p-5">{children}</div>
        {footer && <div className="flex justify-end gap-2 border-t border-slate-200 dark:border-slate-700 bg-slate-50 dark:bg-slate-800/70 px-5 py-3">{footer}</div>}
      </div>
    </div>
  );
}

/** 开关 */
export function Toggle({
  checked,
  onChange,
  disabled,
  title,
}: {
  checked: boolean;
  onChange: (v: boolean) => void;
  disabled?: boolean;
  title?: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={title}
      title={title}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={`relative inline-flex h-5 w-9 shrink-0 items-center rounded-full transition-colors disabled:opacity-40 ${
        checked ? "bg-indigo-600" : "bg-slate-300 dark:bg-slate-600"
      }`}
    >
      <span
        className={`inline-block h-4 w-4 transform rounded-full bg-white dark:bg-slate-200 shadow transition-transform ${
          checked ? "translate-x-4.5" : "translate-x-0.5"
        }`}
      />
    </button>
  );
}

/** 小徽标 */
export function Badge({ children, tone = "slate" }: { children: ReactNode; tone?: "slate" | "green" | "yellow" | "red" | "blue" | "violet" }) {
  const tones = {
    slate: "bg-slate-100 dark:bg-slate-800 text-slate-600 dark:text-slate-300",
    green: "bg-emerald-100 dark:bg-emerald-950 text-emerald-700 dark:text-emerald-300",
    yellow: "bg-amber-100 dark:bg-amber-950 text-amber-700 dark:text-amber-300",
    red: "bg-rose-100 dark:bg-rose-950 text-rose-700 dark:text-rose-300",
    blue: "bg-sky-100 dark:bg-sky-950 text-sky-700 dark:text-sky-300",
    violet: "bg-violet-100 dark:bg-violet-950 text-violet-700 dark:text-violet-300",
  };
  return <span className={`inline-flex items-center rounded-md px-1.5 py-0.5 text-xs font-medium ${tones[tone]}`}>{children}</span>;
}

/** Agent 彩色小标签 */
export function AgentChip({ id, dim }: { id: AgentId; dim?: boolean }) {
  const a = AGENTS.find((x) => x.id === id)!;
  return (
    <span
      className={`agent-chip inline-flex items-center gap-1 rounded-md border px-1.5 py-0.5 text-xs ${dim ? "saturate-0" : ""}`}
      style={agentColors(a)}
    >
      <span className="h-1.5 w-1.5 rounded-full bg-current" />
      {a.short}
    </span>
  );
}

/** 品牌色分日间与夜间两档，矩阵里的小字同样清晰。 */
export function agentColors(agent: (typeof AGENTS)[number]): CSSProperties {
  return { "--agent-light": agent.color, "--agent-dark": agent.darkColor } as CSSProperties;
}

export function AgentMark({ id, muted }: { id: AgentId; muted?: boolean }) {
  const agent = AGENTS.find((item) => item.id === id)!;
  return (
    <span aria-hidden className={`agent-mark flex h-9 w-9 shrink-0 items-center justify-center rounded-lg text-sm font-bold ${muted ? "saturate-0" : ""}`} style={agentColors(agent)}>
      {agent.mark}
    </span>
  );
}

/** 矩阵列头和单元格使用同一列宽，容器负责横向滚动。 */
export function MatrixCard({ label, children }: { label: string; children: ReactNode }) {
  return (
    <Card className="overflow-hidden">
      <div role="region" aria-label={label} tabIndex={0} className="overflow-x-auto focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-indigo-500">
        {children}
      </div>
    </Card>
  );
}

/** 页面标题栏 */
export function PageHeader({ title, desc, actions }: { title: string; desc?: ReactNode; actions?: ReactNode }) {
  return (
    <div className="mb-5 flex items-start justify-between gap-4">
      <div>
        <h1 className="text-xl font-bold text-slate-800 dark:text-slate-100">{title}</h1>
        {desc && <p className="mt-1 text-sm text-slate-500 dark:text-slate-400">{desc}</p>}
      </div>
      {actions && <div className="flex shrink-0 items-center gap-2">{actions}</div>}
    </div>
  );
}

/** 卡片容器 */
export function Card({ children, className = "" }: { children: ReactNode; className?: string }) {
  return <div className={`rounded-xl border border-slate-200 dark:border-slate-700 bg-white dark:bg-slate-900 ${className}`}>{children}</div>;
}

/** 空状态 */
export function Empty({ children }: { children: ReactNode }) {
  return <div className="rounded-xl border border-dashed border-slate-300 dark:border-slate-600 p-10 text-center text-sm text-slate-400">{children}</div>;
}

/** 加载中 */
export function Loading({ text }: { text?: string }) {
  const { t } = useI18n();
  return (
    <div className="flex items-center justify-center gap-2 p-10 text-sm text-slate-400">
      <Loader2 className="h-4 w-4 animate-spin" /> {text ?? t("加载中…")}
    </div>
  );
}
