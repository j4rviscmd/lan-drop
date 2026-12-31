import type { UsbEntry } from "@lib/types";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuTrigger,
} from "@ui/context-menu";
import { useTranslation } from "react-i18next";
import { toast } from "react-toastify";

interface EntryMenuProps {
  entry: UsbEntry;
  onOpen: (entry: UsbEntry) => void;
  onPull: (entry: UsbEntry) => void;
  onDelete?: (entry: UsbEntry) => void;
  children: React.ReactNode;
}

/** Right-click menu shared by the tile and row cards. Name copy is local
 * (clipboard + toast); open/pull/delete route to useUsbBrowser callbacks. */
export function EntryMenu({ entry, onOpen, onPull, onDelete, children }: EntryMenuProps) {
  const { t } = useTranslation();
  const copyName = async () => {
    try {
      await navigator.clipboard.writeText(entry.name);
      toast.success(t("entry.copied", { name: entry.name }));
    } catch (e) {
      toast.error(t("entry.copyFailed", { error: String(e) }));
    }
  };

  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>{children}</ContextMenuTrigger>
      <ContextMenuContent>
        {entry.is_dir ? (
          <ContextMenuItem onSelect={() => onOpen(entry)}>{t("entry.open")}</ContextMenuItem>
        ) : null}
        <ContextMenuItem onSelect={() => onPull(entry)}>
          {entry.is_dir ? t("entry.downloadFolder") : t("entry.saveToPc")}
        </ContextMenuItem>
        <ContextMenuItem onSelect={() => void copyName()}>
          {entry.is_dir ? t("entry.copyFolderName") : t("entry.copyFileName")}
        </ContextMenuItem>
        {onDelete ? (
          <ContextMenuItem variant="destructive" onSelect={() => onDelete(entry)}>
            {entry.is_dir ? t("entry.deleteFolder") : t("entry.deleteFromDevice")}
          </ContextMenuItem>
        ) : null}
      </ContextMenuContent>
    </ContextMenu>
  );
}
