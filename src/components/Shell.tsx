import { useTransfers } from "@hooks/useTransfers";
import { useUsbBrowser } from "@hooks/useUsbBrowser";
import type { ServerInfo } from "@lib/types";
import { cn } from "@lib/utils";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import type { ToastPosition } from "react-toastify";

import { ExplorerCard } from "./ExplorerCard";
import { LanguageSwitch } from "./LanguageSwitch";
import { SelectionCard } from "./SelectionCard";
import { StorageCard } from "./StorageCard";
import { SyncPage } from "./sync/SyncPage";
import { TransfersCard } from "./TransfersCard";

type Tab = "files" | "sync";

function readTab(): Tab {
  try {
    return localStorage.getItem("tab") === "sync" ? "sync" : "files";
  } catch {
    return "files";
  }
}

/**
 * Two-column layout: cards left, explorer owning the right side.
 * The page never scrolls at ≥860px — the left column and the file list
 * scroll internally.
 *
 * Shell owns the USB browser so the left-rail SelectionCard and the
 * ExplorerCard share one ticked basket.
 */
export function Shell({
  info,
  onUploadDirChanged,
  toastPosition,
  onToastPositionChange,
}: {
  info: ServerInfo;
  onUploadDirChanged: () => void;
  toastPosition: ToastPosition;
  onToastPositionChange: (position: ToastPosition) => void;
}) {
  const { t } = useTranslation();
  const transfers = useTransfers();
  const usb = useUsbBrowser(info.upload_dir, transfers);
  const [tab, setTabState] = useState<Tab>(readTab);
  const setTab = (next: Tab) => {
    setTabState(next);
    try {
      localStorage.setItem("tab", next);
    } catch (e) {
      console.warn("could not save tab", e);
    }
  };

  return (
    <div className="mx-auto flex min-h-dvh max-w-[640px] flex-col p-5 pb-8 min-[860px]:h-dvh min-[860px]:max-w-none min-[860px]:overflow-hidden min-[860px]:pb-4">
      <header className="flex shrink-0 items-center justify-between">
        <h1 className="m-0 text-[22px] font-semibold">
          lan<span className="text-primary">·</span>drop
        </h1>
        <LanguageSwitch />
      </header>
      <div className="mt-3 flex shrink-0 gap-1 border-b">
        <button
          type="button"
          onClick={() => setTab("files")}
          className={cn(
            "cursor-pointer border-b-2 px-3 py-1.5 text-[13px] transition-colors",
            tab === "files"
              ? "border-primary font-medium text-foreground"
              : "border-transparent text-muted-foreground hover:text-foreground",
          )}
        >
          {t("tab.files")}
        </button>
        <button
          type="button"
          onClick={() => setTab("sync")}
          className={cn(
            "cursor-pointer border-b-2 px-3 py-1.5 text-[13px] transition-colors",
            tab === "sync"
              ? "border-primary font-medium text-foreground"
              : "border-transparent text-muted-foreground hover:text-foreground",
          )}
        >
          {t("tab.itunesSync")}
        </button>
      </div>
      <div className="mt-3 grid flex-1 gap-3.5 min-[860px]:grid-cols-[400px_minmax(0,1fr)] min-[860px]:min-h-0">
        <div className="flex flex-col gap-3.5 min-[860px]:min-h-0 min-[860px]:overflow-y-auto">
          <StorageCard info={info} onUploadDirChanged={onUploadDirChanged} />
          {usb.selected.size > 0 ? (
            <SelectionCard
              selection={usb.selected}
              onRemove={usb.removeSelected}
              onClear={usb.clearSelection}
              onDelete={() => void usb.deleteSelected()}
            />
          ) : null}
          <TransfersCard />
        </div>
        {tab === "sync" ? (
          <SyncPage usb={usb} />
        ) : (
          <ExplorerCard
            usb={usb}
            toastPosition={toastPosition}
            onToastPositionChange={onToastPositionChange}
          />
        )}
      </div>
    </div>
  );
}
