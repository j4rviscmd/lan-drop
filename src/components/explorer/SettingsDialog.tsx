import { TOAST_POSITIONS } from "@hooks/useToastPosition";
import type { StartPath } from "@lib/types";
import { Button } from "@ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@ui/dialog";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@ui/select";
import { Settings2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { ToastPosition } from "react-toastify";

const TOAST_POSITION_KEYS = {
  "top-left": "explorer.toastPositions.topLeft",
  "top-center": "explorer.toastPositions.topCenter",
  "top-right": "explorer.toastPositions.topRight",
  "bottom-left": "explorer.toastPositions.bottomLeft",
  "bottom-center": "explorer.toastPositions.bottomCenter",
  "bottom-right": "explorer.toastPositions.bottomRight",
} as const;

export function SettingsDialog({
  startPath,
  canRegisterCurrent,
  onSave,
  onClear,
  toastPosition,
  onToastPositionChange,
}: {
  startPath: StartPath | null;
  /** False while the explorer sits on the app grid — there is nothing to register. */
  canRegisterCurrent: boolean;
  onSave: () => void;
  onClear: () => void;
  toastPosition: ToastPosition;
  onToastPositionChange: (position: ToastPosition) => void;
}) {
  const { t } = useTranslation();
  /** Human-readable form of a saved launch location ("VLC · Documents / Movies"). */
  // Note: app scopes always display under "Documents" — VendDocuments roots the
  // AFC session at the app container with only /Documents readable (see rel()
  // in useUsbBrowser), so every app path is implicitly inside it.
  function formatStartPath(sp: StartPath | null): string {
    if (!sp) return t("explorer.startupFolderUnset");
    const base =
      sp.scope.type === "app"
        ? t("explorer.appDocuments", { name: sp.scope.name })
        : sp.scope.type === "library"
          ? t("library.title")
          : t("common.mediaPartition");
    const segs =
      sp.scope.type === "library"
        ? sp.cwd.map((seg) =>
            seg === "songs"
              ? t("library.songs")
              : seg === "videos"
                ? t("library.videos")
                : seg === "playlists"
                  ? t("library.playlists")
                  : seg,
          )
        : sp.cwd;
    return segs.length ? `${base} / ${segs.join(" / ")}` : base;
  }

  return (
    <Dialog>
      <DialogTrigger asChild>
        <Button
          variant="outline"
          size="sm"
          className="size-8 shrink-0 p-0"
          aria-label={t("explorer.settings")}
          title={t("explorer.settings")}
        >
          <Settings2 className="size-4" strokeWidth={1.7} />
        </Button>
      </DialogTrigger>
      <DialogContent className="sm:max-w-[425px]">
        <DialogHeader>
          <DialogTitle>{t("explorer.settings")}</DialogTitle>
          <DialogDescription>{t("explorer.settingsDescription")}</DialogDescription>
        </DialogHeader>
        <div className="flex flex-col gap-1.5">
          <span className="text-[13px] font-medium">{t("explorer.startupFolder")}</span>
          <p className="text-xs leading-relaxed text-muted-foreground">
            {t("explorer.startupFolderHint")}
          </p>
          <code className="rounded-md bg-muted px-2 py-1.5 text-xs [overflow-wrap:anywhere]">
            {formatStartPath(startPath)}
          </code>
          {!canRegisterCurrent ? (
            <p className="text-xs text-muted-foreground">{t("explorer.registerHint")}</p>
          ) : null}
        </div>
        <div className="flex flex-col gap-1.5">
          <span className="text-[13px] font-medium">{t("explorer.toastPosition")}</span>
          <Select
            value={toastPosition}
            onValueChange={(v) => onToastPositionChange(v as ToastPosition)}
          >
            <SelectTrigger size="sm" className="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {TOAST_POSITIONS.map((p) => (
                <SelectItem key={p} value={p}>
                  {t(TOAST_POSITION_KEYS[p])}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
        <DialogFooter>
          {startPath ? (
            <Button variant="outline" size="sm" onClick={onClear}>
              {t("explorer.clear")}
            </Button>
          ) : null}
          <Button size="sm" disabled={!canRegisterCurrent} onClick={onSave}>
            {t("explorer.useCurrentFolder")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
