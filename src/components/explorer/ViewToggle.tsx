import type { UsbView } from "@hooks/useUsbBrowser";

import { ToggleGroup, ToggleGroupItem } from "@ui/toggle-group";
import { LayoutGrid, List } from "lucide-react";
import { useTranslation } from "react-i18next";

/** Grid/list toggle; the value persists to localStorage via the hook. */
export function ViewToggle({ view, onChange }: { view: UsbView; onChange: (v: UsbView) => void }) {
  const { t } = useTranslation();
  return (
    <ToggleGroup
      type="single"
      value={view}
      onValueChange={(v) => {
        // Note: Radix single toggle-group emits "" when the active item is
        // re-clicked (deselect); ignore it so a view is always selected.
        if (v) onChange(v as UsbView);
      }}
      variant="outline"
      size="sm"
      className="shrink-0"
      aria-label={t("explorer.viewLabel")}
    >
      <ToggleGroupItem
        value="grid"
        aria-label={t("explorer.gridView")}
        title={t("explorer.gridView")}
      >
        <LayoutGrid className="size-4" strokeWidth={1.7} />
      </ToggleGroupItem>
      <ToggleGroupItem
        value="list"
        aria-label={t("explorer.listView")}
        title={t("explorer.listView")}
      >
        <List className="size-4" strokeWidth={1.7} />
      </ToggleGroupItem>
    </ToggleGroup>
  );
}
