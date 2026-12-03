// 应用级上下文：页面导航、全局提示（toast）、打开同步预览、数据刷新信号。

import { createContext, useContext } from "react";
import type { ThemeMode } from "./types";

export type PageId = "dashboard" | "rules" | "skills" | "mcp" | "import" | "settings";
export type ImportBackupTab = "import" | "backup" | "webdav";

export interface Toast {
  id: number;
  kind: "success" | "error" | "info";
  text: string;
}

export interface AppCtx {
  page: PageId;
  navigate: (p: PageId, opts?: { startImport?: boolean; importTab?: ImportBackupTab }) => void;
  /** 导入页是否需要自动开始扫描（由总览页「扫描导入」触发） */
  pendingImport: boolean;
  clearPendingImport: () => void;
  /** 打开「预览并同步」弹窗 */
  openSync: () => void;
  switchProfile: (id: string) => Promise<boolean>;
  switchingProfile: boolean;
  theme: ThemeMode;
  savingTheme: boolean;
  setTheme: (theme: ThemeMode) => Promise<void>;
  toast: (kind: Toast["kind"], text: string) => void;
  /** 任何写操作完成后递增，页面据此重新加载数据 */
  refreshKey: number;
  refresh: () => void;
}

export const AppContext = createContext<AppCtx | null>(null);

export function useApp(): AppCtx {
  const c = useContext(AppContext);
  if (!c) throw new Error("useApp must be called inside AppContext.Provider");
  return c;
}
