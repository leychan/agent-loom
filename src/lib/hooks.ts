// 通用数据 Hook。

import { useEffect, useMemo, useState } from "react";
import { api } from "./api";
import { useApp } from "./app-context";
import { AGENTS, type HubConfig } from "./types";

/**
 * 读取 hub.json，并给出"已启用的 Agent 列表"（保持界面展示顺序）。
 *
 * 全应用联动约定：Skills / MCP 矩阵列、规则页 Agent 列表都只展示已启用的 Agent；
 * 每次 refreshKey 变化（例如在设置页切换启用状态）都会重新加载。
 */
export function useHub() {
  const { refreshKey, toast } = useApp();
  const [hub, setHub] = useState<HubConfig | null>(null);
  useEffect(() => {
    api
      .getHub()
      .then(setHub)
      .catch((e) => toast("error", (e as Error).message));
  }, [refreshKey]);
  const enabledAgents = useMemo(() => (hub ? AGENTS.filter((a) => hub.agents[a.id]?.enabled !== false) : []), [hub]);
  return { hub, enabledAgents };
}
