import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { api, inTauri } from "./api";
import { english } from "./messages.en";
import { diagnosticInEnglish } from "./diagnostics.en";
import type { LanguageMode, Locale } from "./types";

export const LANGUAGE_OPTIONS = [
  { mode: "system", label: "跟随系统" },
  { mode: "zh-CN", label: "简体中文" },
  { mode: "en", label: "English" },
] as const;

const CACHE_KEY = "agent-loom-language";
type MessageArg = string | number | boolean | null | undefined;

function systemLocale(): Locale {
  return /^zh/i.test(navigator.languages?.[0] || navigator.language || "") ? "zh-CN" : "en";
}

export function useLanguage(refreshKey: number, onError: (message: string) => void) {
  const [language, setLanguageState] = useState<LanguageMode>(() => {
    const initial = document.documentElement.dataset.language;
    return initial === "zh-CN" || initial === "en" ? initial : "system";
  });
  const [system, setSystem] = useState(systemLocale);
  const [savingLanguage, setSavingLanguage] = useState(false);
  const saving = useRef(false);
  const locale = language === "system" ? system : language;

  useEffect(() => {
    const update = () => setSystem(systemLocale());
    window.addEventListener("languagechange", update);
    return () => window.removeEventListener("languagechange", update);
  }, []);

  useEffect(() => {
    if (!inTauri() || savingLanguage) return;
    let active = true;
    api.getHub().then((hub) => {
      if (active && !saving.current) setLanguageState(hub.language ?? "system");
    }).catch((error: Error) => {
      if (active) onError(error.message);
    });
    return () => { active = false; };
  }, [refreshKey, savingLanguage, onError]);

  useEffect(() => {
    document.documentElement.lang = locale;
    document.documentElement.dataset.language = language;
    try { localStorage.setItem(CACHE_KEY, language); } catch { /* 无缓存时仍可使用磁盘偏好。 */ }
  }, [locale, language]);

  useEffect(() => {
    // 明确告诉后端 WebView 的系统语言。后端只在语言偏好为 system 时采用它。
    if (inTauri()) void api.setBrowserLocale(system).catch(() => {});
  }, [system]);

  const setLanguage = useCallback(async (next: LanguageMode) => {
    if (next === language || saving.current) return;
    saving.current = true;
    setSavingLanguage(true);
    try {
      if (inTauri()) await api.setLanguageMode(next);
      setLanguageState(next);
    } catch (error) {
      onError((error as Error).message);
    } finally {
      saving.current = false;
      setSavingLanguage(false);
    }
  }, [language, onError]);

  const t = useCallback((message: string, ...args: MessageArg[]) => {
    const translated = locale === "en" && Object.hasOwn(english, message) ? english[message] : message;
    return args.length ? translated.replace(/\{(\d+)\}/g, (_, index: string) => String(args[Number(index)] ?? "")) : translated;
  }, [locale]);
  // 后端诊断和界面文案分别处理，用户的规则、路径和场景名称保留原文。
  const diagnostic = useCallback((message: string) => locale === "en" ? diagnosticInEnglish(message) : message, [locale]);

  return useMemo(() => ({
    locale, language, savingLanguage, setLanguage, t, diagnostic,
  }), [locale, language, savingLanguage, setLanguage, t, diagnostic]);
}

export const I18nContext = createContext<ReturnType<typeof useLanguage> | null>(null);

export function useI18n() {
  const context = useContext(I18nContext);
  if (!context) throw new Error("An I18nContext provider is required");
  return context;
}
