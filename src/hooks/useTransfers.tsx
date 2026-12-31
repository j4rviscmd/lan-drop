import { subscribeUploads } from "@lib/sse";
import {
  applyDone,
  applyProgress,
  type StartArgs,
  settleTransfers,
  startTransfer,
  type TransferMap,
} from "@lib/transfers";
import type { Transfer } from "@lib/types";
import i18next from "i18next";
import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
} from "react";
import { toast } from "react-toastify";

export interface TransfersApi {
  transfers: Transfer[];
  /** Create an optimistic row (pull/push start before any SSE data). */
  track: (args: StartArgs) => void;
  settle: (root: string, status: "done" | "failed", error?: string) => void;
}

const TransfersContext = createContext<TransfersApi | null>(null);

export function TransfersProvider({
  loopbackPort,
  children,
}: {
  loopbackPort: number;
  children: ReactNode;
}) {
  // Insertion-ordered map keyed by transfer path — mirrors the old DOM
  // "prepend once, then update in place" behavior (newest first via reverse).
  const [map, setMap] = useState<TransferMap>(() => new Map());

  const track = useCallback((args: StartArgs) => setMap((prev) => startTransfer(prev, args)), []);

  const settle = useCallback(
    (root: string, status: "done" | "failed", error?: string) =>
      setMap((prev) => settleTransfers(prev, root, status, error)),
    [],
  );

  // SSE: transfer progress emitted by the Rust backend (USB pull/push).
  useEffect(() => {
    return subscribeUploads(loopbackPort, {
      progress: (e) => setMap((prev) => applyProgress(prev, e)),
      done: (e) => {
        setMap((prev) => applyDone(prev, e));
        // USB pulls are PC-initiated — useUsbBrowser already toasts
        // "Saved to …", so skip the duplicate "Received" toast here.
        if (!e.local) toast.success(i18next.t("transfers.received", { file: e.file }));
      },
    });
  }, [loopbackPort]);

  const transfers = useMemo(() => [...map.values()].reverse(), [map]);

  const value = useMemo(() => ({ transfers, track, settle }), [transfers, track, settle]);

  return <TransfersContext.Provider value={value}>{children}</TransfersContext.Provider>;
}

export function useTransfers(): TransfersApi {
  const ctx = useContext(TransfersContext);
  if (!ctx) throw new Error("useTransfers must be used within TransfersProvider");
  return ctx;
}
