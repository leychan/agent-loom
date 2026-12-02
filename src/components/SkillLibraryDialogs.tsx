import { useEffect, useState } from "react";
import { FileText, X } from "lucide-react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { api } from "../lib/api";
import type { SkillDetail, SkillInstallResult } from "../lib/types";
import { Button, Loading, Modal } from "./ui";

export function SkillDetailDrawer({ name, onClose }: { name: string; onClose: () => void }) {
  const [detail, setDetail] = useState<SkillDetail | null>(null);
  const [path, setPath] = useState("SKILL.md");
  const [content, setContent] = useState<string | null>(null);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [fileError, setFileError] = useState<string | null>(null);

  useEffect(() => {
    let current = true;
    api.readSkillDetail(name).then(
      (value) => { if (current) setDetail(value); },
      (error: Error) => { if (current) setDetailError(error.message); },
    );
    return () => { current = false; };
  }, [name]);

  useEffect(() => {
    if (path === "SKILL.md") return;
    let current = true;
    api.readSkillFile(name, path).then(
      (value) => { if (current) setContent(value); },
      (error: Error) => { if (current) setFileError(error.message); },
    );
    return () => { current = false; };
  }, [name, path]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => { if (event.key === "Escape") onClose(); };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const text = path === "SKILL.md" ? detail?.skill_md : content;
  return (
    <div className="fixed inset-0 z-40 flex justify-end bg-slate-900/35" onMouseDown={onClose}>
      <section role="dialog" aria-modal="true" aria-label={name}
        className="flex h-full w-full max-w-4xl flex-col bg-white shadow-2xl motion-safe:animate-[skill-drawer-in_180ms_ease-out]"
        onMouseDown={(event) => event.stopPropagation()}>
        <header className="flex items-center gap-2 border-b border-slate-200 px-5 py-4">
          <FileText className="h-5 w-5 shrink-0 text-indigo-600" />
          <h2 className="min-w-0 flex-1 truncate font-semibold text-slate-800">{name}</h2>
          <button type="button" autoFocus aria-label="关闭技能预览" onClick={onClose} className="rounded p-1.5 text-slate-500 hover:bg-slate-100">
            <X className="h-5 w-5" />
          </button>
        </header>
        {detailError && <p className="p-5 text-sm text-rose-700">{detailError}</p>}
        {!detail && !detailError && <Loading text="正在读取技能文件…" />}
        {detail && (
          <div className="flex min-h-0 flex-1">
            <nav aria-label="技能文件" className="w-48 shrink-0 space-y-0.5 overflow-auto border-r border-slate-200 bg-slate-50 p-2">
              {detail.files.length === 0 && <p className="p-2 text-xs text-slate-500">目录中没有文件</p>}
              {detail.files.map((file) => (
                <button key={file.path} type="button" disabled={!file.readable} aria-current={path === file.path ? "true" : undefined}
                  title={file.readable ? file.path : "此文件无法作为文本预览"}
                  className={path === file.path
                    ? "block w-full rounded bg-indigo-50 px-2 py-1.5 text-left text-indigo-700"
                    : "block w-full rounded px-2 py-1.5 text-left text-slate-600 hover:bg-slate-100 disabled:opacity-50"}
                  onClick={() => {
                    if (path === file.path) return;
                    setContent(null);
                    setFileError(null);
                    setPath(file.path);
                  }}>
                  <span className="block truncate font-mono text-xs">{file.path}</span>
                  <span className="text-[11px] text-slate-500">{file.size.toLocaleString()} B</span>
                </button>
              ))}
            </nav>
            <div className="min-w-0 flex-1 overflow-auto p-5">
              <p className="mb-4 break-all text-xs font-medium text-slate-500">{path}</p>
              {fileError && <p className="text-sm text-rose-700">{fileError}</p>}
              {path === "SKILL.md" && text === null && <p className="text-sm text-slate-500">SKILL.md 不可预览。</p>}
              {path !== "SKILL.md" && text === null && !fileError && <Loading text="正在读取文件…" />}
              {typeof text === "string" && (
                /\.(md|markdown)$/i.test(path)
                  ? <div className="md-preview"><ReactMarkdown skipHtml remarkPlugins={[remarkGfm]}
                      components={{ img: ({ alt }) => <span>{alt}</span>, a: ({ children, href }) => <span title={href}>{children}</span> }}>
                      {text}
                    </ReactMarkdown></div>
                  : <pre className="whitespace-pre-wrap break-words font-mono text-xs text-slate-700">{text}</pre>
              )}
            </div>
          </div>
        )}
      </section>
    </div>
  );
}

export function SkillLinkDialog({ onClose, onInstall }: {
  onClose: () => void;
  onInstall: (result: SkillInstallResult) => void;
}) {
  const [url, setUrl] = useState("");
  const [overwrite, setOverwrite] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<SkillInstallResult | null>(null);

  const install = async () => {
    if (busy || !url.trim()) return;
    setBusy(true);
    setError(null);
    try {
      const installed = await api.installSkillFromUrl(url, overwrite);
      setResult(installed);
      onInstall(installed);
    } catch (error) {
      setError((error as Error).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal open title="从链接安装" width="max-w-lg" onClose={() => { if (!busy) onClose(); }}
      footer={result ? <Button variant="primary" onClick={onClose}>完成</Button> : <>
        <Button disabled={busy} onClick={onClose}>取消</Button>
        <Button variant="primary" loading={busy} disabled={!url.trim()} onClick={install}>安装到总库</Button>
      </>}>
      {result ? (
        <div className="space-y-2 text-sm text-slate-700">
          <p>已安装 {result.installed.length} 个 Skill。</p>
          <ul className="max-h-48 overflow-auto break-all rounded-lg bg-slate-50 p-3 font-mono text-xs">
            {result.installed.map((name) => <li key={name}>{name}</li>)}
          </ul>
          {result.backup_id && <p>备份编号 <code>{result.backup_id}</code>，可在「导入与备份」回滚。</p>}
        </div>
      ) : (
        <div className="space-y-3 text-sm">
          <label className="block text-slate-700">
            Skill 站点、SKILL.md 或 Git 仓库链接
            <input autoFocus value={url} disabled={busy} onChange={(event) => setUrl(event.target.value)}
              placeholder="https://example.com/.well-known/skills/index.json"
              className="mt-1 w-full rounded-md border border-slate-300 px-3 py-2 font-mono text-xs" />
          </label>
          <p className="text-xs text-slate-500">站点和索引链接会安装其中的全部技能。</p>
          <label className="flex items-center gap-2 text-slate-700">
            <input type="checkbox" className="accent-indigo-600" checked={overwrite} disabled={busy}
              onChange={(event) => setOverwrite(event.target.checked)} />
            覆盖同名 Skill（先自动备份）
          </label>
          {error && <p role="alert" className="rounded bg-rose-50 p-2 text-rose-700">{error}</p>}
        </div>
      )}
    </Modal>
  );
}
