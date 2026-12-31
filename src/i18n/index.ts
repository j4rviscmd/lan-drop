import i18next from "i18next";
import { initReactI18next } from "react-i18next";

import { en } from "./en";
import { ja } from "./ja";
import { LANG_STORAGE_KEY, type Lang, resolveLang } from "./resolveLang";

export type { Lang } from "./resolveLang";

function readSavedLang(): string | null {
  try {
    return localStorage.getItem(LANG_STORAGE_KEY);
  } catch {
    return null;
  }
}

function persistLang(lang: Lang): void {
  try {
    localStorage.setItem(LANG_STORAGE_KEY, lang);
  } catch (e) {
    console.warn("could not save language", e);
  }
}

void i18next.use(initReactI18next).init({
  lng: resolveLang(readSavedLang(), navigator.language),
  fallbackLng: "en",
  supportedLngs: ["en", "ja"],
  resources: {
    en: { translation: en },
    ja: { translation: ja },
  },
  // Why: React escapes rendered output already; escaping again would double-encode quotes and ampersands.
  interpolation: { escapeValue: false },
});

// Why: keep <html lang> in sync for screen readers and locale-aware text layout;
// languageChanged fires only on switches, so the initial value is set separately below.
i18next.on("languageChanged", (lng) => {
  document.documentElement.lang = lng;
});

document.documentElement.lang = i18next.resolvedLanguage ?? i18next.language;

export function setLang(lang: Lang): void {
  persistLang(lang);
  void i18next.changeLanguage(lang);
}
