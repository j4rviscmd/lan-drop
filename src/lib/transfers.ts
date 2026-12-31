import type { UploadDone, UploadProgress } from "@lib/sse";
import type { Transfer, TransferDirection } from "@lib/types";

export type TransferMap = Map<string, Transfer>;

export interface StartArgs {
  path: string;
  file: string;
  direction: TransferDirection;
  retry?: () => void;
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
  });
  return next;
}

type TransferEvent = UploadProgress | UploadDone;

function rowOf(map: TransferMap, e: TransferEvent): Transfer {
  const cur = map.get(e.path);
  // Why: a path pulled on its own earlier may now sit in a folder transfer; settle follows root.
  if (cur) return { ...cur, root: e.root, direction: e.dir };
  return {
    path: e.path,
    file: e.file,
    root: e.root,
    direction: e.dir,
    status: "active",
    received: 0,
    total: 0,
    size: 0,
  };
}

// Why: SSE delivery can trail the command result, so late events for an already
// failed root must not resurrect its rows — it stays failed until retried
// (transfers.test.ts "ignores events for a failed root").
export function applyProgress(map: TransferMap, e: UploadProgress): TransferMap {
  if (map.get(e.root)?.status === "failed") return map;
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
  if (map.get(e.root)?.status === "failed") return map;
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
  status: "done" | "failed",
  error?: string,
): TransferMap {
  const next = new Map(map);
  for (const [path, tr] of next) {
    if (tr.root !== root || tr.status !== "active") continue;
    next.set(path, { ...tr, status, error });
  }
  return next;
}
