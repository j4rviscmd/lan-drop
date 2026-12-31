import { subscribeUploads } from "@lib/sse";
import {
  applyDone,
  applyProgress,
  type Batch,
  type StartArgs,
  settleTransfers,
  startTransfer,
  type TransferMap,
  taskbarProgress,
} from "@lib/transfers";
import type { Transfer } from "@lib/types";
import { getCurrentWindow, ProgressBarStatus } from "@tauri-apps/api/window";
import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";

const TASKBAR_STATUS = {
  normal: ProgressBarStatus.Normal,
  indeterminate: ProgressBarStatus.Indeterminate,
  error: ProgressBarStatus.Error,
  none: ProgressBarStatus.None,
} as const;

export interface TransfersApi {
  transfers: Transfer[];
  /** Create an optimistic row (pull/push start before any SSE data). */
  track: (args: StartArgs) => void;
  settle: (root: string, status: "done" | "failed" | "cancelled", error?: string) => void;
  beginBatch: (b: Omit<Batch, "id">) => number;
  endBatch: () => void;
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
    (root: string, status: "done" | "failed" | "cancelled", error?: string) =>
      setMap((prev) => settleTransfers(prev, root, status, error)),
    [],
  );

  const [batch, setBatch] = useState<Batch | null>(null);
  const batchId = useRef(0);
  const beginBatch = useCallback((b: Omit<Batch, "id">) => {
    const id = ++batchId.current;
    setBatch({ id, ...b });
    return id;
  }, []);
  const endBatch = useCallback(() => setBatch(null), []);

  // SSE: transfer progress emitted by the Rust backend (USB pull/push).
  useEffect(() => {
    return subscribeUploads(loopbackPort, {
      progress: (e) => setMap((prev) => applyProgress(prev, e)),
      // Why: USB pull/push outcomes are toasted and notified by useUsbBrowser — adding a toast here would double-report them (DESIGN.md, Transfers).
      done: (e) => setMap((prev) => applyDone(prev, e)),
    });
  }, [loopbackPort]);

  const transfers = useMemo(() => [...map.values()].reverse(), [map]);

  useEffect(() => {
    const state = taskbarProgress(transfers, batch);
    void getCurrentWindow()
      .setProgressBar({
        status: TASKBAR_STATUS[state.status],
        progress: "progress" in state ? state.progress : undefined,
      })
      .catch(() => {});
  }, [transfers, batch]);

  const value = useMemo(
    () => ({ transfers, track, settle, beginBatch, endBatch }),
    [transfers, track, settle, beginBatch, endBatch],
  );

  return <TransfersContext.Provider value={value}>{children}</TransfersContext.Provider>;
}

export function useTransfers(): TransfersApi {
  const ctx = useContext(TransfersContext);
  if (!ctx) throw new Error("useTransfers must be used within TransfersProvider");
  return ctx;
}
