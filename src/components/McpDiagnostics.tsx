import { useState } from "react";
import { api } from "../lib/api";
import type { McpHealth, McpServer } from "../lib/types";
import { Badge, Button, Modal } from "./ui";

export function McpHealthDetails({ result }: { result: McpHealth }) {
  return (
    <div className="mt-1 flex flex-wrap items-center gap-2 text-xs" role="status">
      <Badge tone={result.status === "ok" ? "green" : "red"}>
        {result.status === "error" ? "异常" : result.tool_count === null ? "连接可达" : "可用"}
        {result.tool_count !== null && " · " + result.tool_count + " 个工具"}
        {" · " + result.latency_ms + "ms"}
      </Badge>
      {result.message && <span className={result.status === "error" ? "text-rose-700" : "text-slate-600"}>{result.message}</span>}
      {result.tools.length > 0 && (
        <details className="text-slate-600">
          <summary className="cursor-pointer text-indigo-700">查看工具</summary>
          <ul className="mt-1 max-h-40 list-disc space-y-0.5 overflow-auto pl-4 font-mono">
            {result.tools.map((tool, i) => <li key={i}>{tool}</li>)}
          </ul>
        </details>
      )}
    </div>
  );
}

export function McpPasteDialog({ existing, onClose, onImported }: {
  existing: string[];
  onClose: () => void;
  onImported: (count: number) => void;
}) {
  const [raw, setRaw] = useState("");
  const [drafts, setDrafts] = useState<{ name: string; server: McpServer }[] | null>(null);
  const [overwrite, setOverwrite] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const names = drafts?.map((draft) => draft.name.trim()) ?? [];
  const conflicts = names.some((name) => existing.includes(name));
  const invalid = names.some((name) => !name) || new Set(names).size !== names.length;

  const preview = async () => {
    setBusy(true);
    setError(null);
    try {
      const result = await api.parseMcpSnippet(raw);
      setOverwrite(false);
      setDrafts(result.map((item) => ({ ...item, name: item.name ?? "" })));
    } catch (error) {
      setError((error as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const confirm = async () => {
    if (!drafts || invalid || (conflicts && !overwrite)) return;
    setBusy(true);
    setError(null);
    try {
      await api.importMcpServers(Object.fromEntries(drafts.map((draft) => [draft.name.trim(), draft.server])), overwrite);
      onImported(drafts.length);
    } catch (error) {
      setError((error as Error).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal open title="粘贴导入 MCP" width="max-w-2xl" onClose={() => { if (!busy) onClose(); }}
      footer={<>
        <Button disabled={busy} onClick={() => { if (drafts) { setDrafts(null); setError(null); } else onClose(); }}>
          {drafts ? "返回修改" : "取消"}
        </Button>
        {drafts
          ? <Button variant="primary" loading={busy} disabled={invalid || (conflicts && !overwrite)} onClick={confirm}>确认导入总库</Button>
          : <Button variant="primary" loading={busy} disabled={!raw.trim()} onClick={preview}>解析并预览</Button>}
      </>}>
      {drafts ? (
        <div className="space-y-3">
          {drafts.map((draft, index) => (
            <div key={index} className="rounded-lg border border-slate-200 p-3">
              <div className="flex flex-wrap items-center gap-2">
                <input aria-label={"服务名称 " + (index + 1)} value={draft.name} disabled={busy} placeholder="填写服务名称"
                  className="min-w-0 flex-1 rounded border border-slate-300 px-2 py-1 font-mono text-sm"
                  onChange={(event) => setDrafts(drafts.map((entry, i) => i === index ? { ...entry, name: event.target.value } : entry))} />
                <Badge>{draft.server.transport}</Badge>
                {existing.includes(draft.name.trim()) && <Badge tone="yellow">总库同名</Badge>}
                {names.filter((name) => name && name === draft.name.trim()).length > 1 && <Badge tone="red">名称重复</Badge>}
              </div>
              <p className="mt-1 break-all text-xs text-slate-500">
                {draft.server.transport === "stdio"
                  ? (draft.server.command ?? "") + " · " + (draft.server.args?.length ?? 0) + " 个参数"
                  : draft.server.url ? new URL(draft.server.url).origin : ""}
              </p>
            </div>
          ))}
          {conflicts && (
            <label className="flex items-center gap-2 text-sm text-slate-700">
              <input type="checkbox" className="accent-indigo-600" checked={overwrite} disabled={busy}
                onChange={(event) => setOverwrite(event.target.checked)} />
              覆盖同名服务，保留原分发设置
            </label>
          )}
        </div>
      ) : (
        <label className="block text-sm text-slate-700">
          MCP JSON 或命令
          <textarea autoFocus value={raw} disabled={busy} onChange={(event) => setRaw(event.target.value)}
            placeholder="claude mcp add example -- npx -y @pkg/mcp-server"
            className="mt-1 h-52 w-full rounded-md border border-slate-300 px-3 py-2 font-mono text-xs" />
        </label>
      )}
      {error && <p role="alert" className="mt-3 rounded bg-rose-50 p-2 text-sm text-rose-700">{error}</p>}
    </Modal>
  );
}
