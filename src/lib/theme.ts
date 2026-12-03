import { useCallback, useEffect, useRef, useState } from "react";
import { api, inTauri } from "./api";
import type { ThemeMode } from "./types";

export const THEME_OPTIONS = [
  { mode: "system", label: "跟随系统" },
  { mode: "light", label: "日间" },
  { mode: "dark", label: "夜间" },
] as const;

export function useTheme(refreshKey: number, onError: (message: string) => void) {
  const [theme, setThemeState] = useState<ThemeMode>(() => {
    const initial = document.documentElement.dataset.themeMode;
    return initial === "light" || initial === "dark" ? initial : "system";
  });
  const [savingTheme, setSavingTheme] = useState(false);
  const saving = useRef(false);

  // 磁盘配置是最终依据。WebDAV 拉取和备份恢复后也重新读取偏好。
  useEffect(() => {
    if (!inTauri() || savingTheme) return;
    let active = true;
    api.getHub().then((hub) => {
      if (active && !saving.current) setThemeState(hub.theme);
    }).catch((error: Error) => {
      if (active) onError(error.message);
    });
    return () => { active = false; };
  }, [refreshKey, savingTheme, onError]);

  useEffect(() => {
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const root = document.documentElement;
    const apply = () => {
      const dark = theme === "dark" || (theme === "system" && media.matches);
      root.classList.toggle("dark", dark);
      root.style.colorScheme = dark ? "dark" : "light";
    };
    apply();
    root.dataset.themeMode = theme;
    try { localStorage.setItem("agent-loom-theme", theme); } catch { /* 缓存不可用时仍可正常切换。 */ }
    let active = true;
    if (inTauri()) {
      // 原生窗口自行跟随系统。WebView 由上面的媒体查询负责。
      void import("@tauri-apps/api/window").then(({ getCurrentWindow }) => {
        if (active) return getCurrentWindow().setTheme(theme === "system" ? null : theme);
      }).catch(() => {});
    }
    if (theme === "system") media.addEventListener("change", apply);
    return () => {
      active = false;
      media.removeEventListener("change", apply);
    };
  }, [theme]);

  const setTheme = useCallback(async (next: ThemeMode) => {
    if (saving.current || next === theme) return;
    saving.current = true;
    setSavingTheme(true);
    try {
      if (inTauri()) await api.setThemeMode(next);
      setThemeState(next);
    } catch (error) {
      onError((error as Error).message);
    } finally {
      saving.current = false;
      setSavingTheme(false);
    }
  }, [onError, theme]);

  return { theme, savingTheme, setTheme };
}
