import type { UploadDone, UploadProgress } from "@lib/sse";
import type { Transfer, TransferDirection } from "@lib/types";

export type TransferMap = Map<string, Transfer>;

export interface StartArgs {
  path: string;
  file: string;
  direction: TransferDirection;
  retry?: () => void;
  cancel?: () => void;
  batch?: number;
}

export function startTransfer(map: TransferMap, args: StartArgs): TransferMap {
  const next = new Map(map);
  // Why: re-tracking a root (e.g. Retry) must drop child rows left over from its
  // previous run — but only that root's children, not other transfers
  // (transfers.test.ts "drops stale children of the same root only").
  for (const [path, tr] of next) {
    if (tr.root === args.path && path !== args.path) next.delete(path);
  }
  next.set(args.path, {
    path: args.path,
    file: args.file,
    root: args.path,
    direction: args.direction,
    status: "active",
    received: 0,
    total: 0,
    size: 0,
    retry: args.retry,
    cancel: args.cancel,
    batch: args.batch,
  });
  return next;
}

type TransferEvent = UploadProgress | UploadDone;

function rowOf(map: TransferMap, e: TransferEvent): Transfer {
  const cur = map.get(e.path);
  // Why: SSE events carry only path/root, never a batch id — rows inherit their batch from the root row tracked with beginBatch (DESIGN.md, Transfers).
  // Why: a path pulled on its own earlier may now sit in a folder transfer; settle follows root.
  if (cur) return { ...cur, root: e.root, direction: e.dir, batch: map.get(e.root)?.batch };
  return {
    path: e.path,
    file: e.file,
    root: e.root,
    direction: e.dir,
    status: "active",
    received: 0,
    total: 0,
    size: 0,
    batch: map.get(e.root)?.batch,
  };
}

// Why: SSE delivery can trail the command result, so late events for an already
// failed or cancelled root must not resurrect its rows — it stays that way until retried
// (transfers.test.ts "ignores events for a failed root").
export function applyProgress(map: TransferMap, e: UploadProgress): TransferMap {
  const settled = map.get(e.root)?.status;
  if (settled === "failed" || settled === "cancelled") return map;
  const next = new Map(map);
  next.set(e.path, {
    ...rowOf(map, e),
    error: undefined,
    status: "active",
    received: e.received,
    total: e.total,
  });
  return next;
}

export function applyDone(map: TransferMap, e: UploadDone): TransferMap {
  const settled = map.get(e.root)?.status;
  if (settled === "failed" || settled === "cancelled") return map;
  const next = new Map(map);
  // Why: "done" can arrive without a final progress event — backfill
  // total/received from the final size so the bar renders full (vanilla-JS parity).
  next.set(e.path, {
    ...rowOf(map, e),
    error: undefined,
    status: "done",
    size: e.size,
    received: e.size,
    total: e.size,
  });
  return next;
}

export function settleTransfers(
  map: TransferMap,
  root: string,
  status: "done" | "failed" | "cancelled",
  error?: string,
): TransferMap {
  const next = new Map(map);
  for (const [path, tr] of next) {
    if (tr.root !== root || tr.status !== "active") continue;
    next.set(path, { ...tr, status, error });
  }
  return next;
}

export interface Batch {
  id: number;
  totalBytes: number | null;
  totalItems: number;
}

export type TaskbarState =
  | { status: "normal"; progress: number }
  | { status: "indeterminate" }
  | { status: "error"; progress: number }
  | { status: "none" };

function percent(part: number, whole: number): number {
  return Math.min(100, Math.round((part / whole) * 100));
}

export function taskbarProgress(transfers: Transfer[], batch: Batch | null): TaskbarState {
  if (batch) {
    const rows = transfers.filter((t) => t.batch === batch.id);
    const done = rows.filter((t) => t.status === "done");
    const active = rows.filter((t) => t.status === "active");
    // Note: falsy check is intentional — totalBytes 0 (e.g. only empty files) also falls through to item counts (test: "uses item counts when a folder batch has zero total bytes").
    if (batch.totalBytes) {
      const doneBytes = done.reduce((n, t) => n + t.size, 0);
      const liveBytes = active.reduce((n, t) => n + t.received, 0);
      return { status: "normal", progress: percent(doneBytes + liveBytes, batch.totalBytes) };
    }
    const doneItems = done.filter((t) => t.path === t.root).length;
    const total = active.reduce((n, t) => n + t.total, 0);
    if (total === 0 && doneItems === 0) return { status: "indeterminate" };
    const received = active.reduce((n, t) => n + t.received, 0);
    const items = doneItems + (total > 0 ? received / total : 0);
    return { status: "normal", progress: percent(items, batch.totalItems) };
  }
  const current = transfers.find((t) => t.status === "active" && t.total > 0);
  if (current) return { status: "normal", progress: percent(current.received, current.total) };
  if (transfers.some((t) => t.status === "active")) return { status: "indeterminate" };
  const latest = transfers[0];
  if (latest?.status === "failed") {
    const progress = latest.total > 0 ? percent(latest.received, latest.total) : 0;
    return { status: "error", progress };
  }
  return { status: "none" };
}
