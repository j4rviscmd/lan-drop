import { ToggleGroup, ToggleGroupItem } from "@ui/toggle-group";
import { useTranslation } from "react-i18next";
import { type Lang, setLang } from "@/i18n";

export function LanguageSwitch() {
  const { t, i18n } = useTranslation();
  const current = i18n.resolvedLanguage ?? i18n.language;

  return (
    <ToggleGroup
      type="single"
      value={current}
      onValueChange={(v) => {
        // Why: Radix type="single" emits "" when the active item is clicked; ignore it so a language is always selected.
        if (v) setLang(v as Lang);
      }}
      variant="outline"
      size="sm"
      className="shrink-0"
      aria-label={t("language.label")}
    >
      {/* Note: language names are endonyms and intentionally not translated so each option stays recognizable from any UI language. */}
      <ToggleGroupItem value="en" title="English">
        English
      </ToggleGroupItem>
      <ToggleGroupItem value="ja" title="日本語">
        日本語
      </ToggleGroupItem>
    </ToggleGroup>
  );
}
