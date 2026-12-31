import type { UsbBrowser } from "@hooks/useUsbBrowser";
import { Button } from "@ui/button";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@ui/select";
import { useTranslation } from "react-i18next";

export function DeviceBar({ usb, onRefresh }: { usb: UsbBrowser; onRefresh?: () => void }) {
  const { t } = useTranslation();
  return (
    <div className="flex items-center gap-2">
      <Select value={usb.udid ?? undefined} onValueChange={usb.selectDevice}>
        <SelectTrigger size="sm" className="min-w-0 flex-1" disabled={usb.devices.length === 0}>
          <SelectValue placeholder={t("explorer.devicePlaceholder")} />
        </SelectTrigger>
        <SelectContent>
          {usb.devices.map((d) => (
            <SelectItem key={d.udid} value={d.udid}>
              {d.udid} ({d.connection})
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <Button
        variant="outline"
        size="sm"
        className="shrink-0"
        disabled={usb.connecting}
        onClick={() => (onRefresh ? onRefresh() : void usb.refresh())}
      >
        {t("explorer.refresh")}
      </Button>
    </div>
  );
}
