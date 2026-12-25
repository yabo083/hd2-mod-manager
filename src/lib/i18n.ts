import i18n from "i18next";
import { initReactI18next } from "react-i18next";
import zhCN from "@/locales/zh-CN.json";
import enUS from "@/locales/en-US.json";

export type LanguageSetting = "system" | "zh-CN" | "en-US";
export type ResolvedLocale = "zh-CN" | "en-US";

// Compile-time structural parity guard: any missing/extra key between zh-CN.json and en-US.json
// fails `tsc --noEmit` immediately.
type ExactShape<T, U> = T extends U ? (U extends T ? true : never) : never;
const _localeParityCheck: ExactShape<typeof zhCN, typeof enUS> = true;
void _localeParityCheck;

export function resolveLocale(setting: LanguageSetting): ResolvedLocale {
  if (setting === "zh-CN" || setting === "en-US") return setting;
  const navLang = (typeof navigator !== "undefined" ? navigator.language : "zh-CN").toLowerCase();
  return navLang.startsWith("zh") ? "zh-CN" : "en-US";
}

export const defaultNS = "translation";
export const resources = {
  "zh-CN": { translation: zhCN },
  "en-US": { translation: enUS },
} as const;

declare module "i18next" {
  interface CustomTypeOptions {
    defaultNS: typeof defaultNS;
    resources: (typeof resources)["zh-CN"];
  }
}

void i18n.use(initReactI18next).init({
  resources,
  lng: resolveLocale("system"),
  fallbackLng: "zh-CN",
  defaultNS,
  interpolation: {
    escapeValue: false, // React already escapes all interpolated strings
  },
});

export function setAppLanguage(setting: LanguageSetting): void {
  const next = resolveLocale(setting);
  if (i18n.language !== next) {
    void i18n.changeLanguage(next);
  }
}

export default i18n;
