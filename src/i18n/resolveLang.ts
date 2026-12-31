export type Lang = "en" | "ja";

export const LANG_STORAGE_KEY = "lang";

export function resolveLang(saved: string | null, browserLang: string): Lang {
  if (saved === "en" || saved === "ja") return saved;
  return browserLang.toLowerCase().startsWith("ja") ? "ja" : "en";
}
