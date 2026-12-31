import type { UploadDone, UploadProgress } from "@lib/sse";
import {
  applyDone,
  applyProgress,
  type Batch,
  settleTransfers,
  startTransfer,
  type TaskbarState,
  type TransferMap,
  taskbarProgress,
} from "@lib/transfers";
import { describe, expect, it } from "vitest";

function ev(path: string, root: string, extra: Partial<UploadProgress> = {}): UploadProgress {
  return {
    file: path.split("/").pop() ?? path,
    path,
    root,
    dir: "in",
    total: 100,
    received: 50,
    ...extra,
  };
}

function done(path: string, root: string): UploadDone {
  return { file: path.split("/").pop() ?? path, path, root, dir: "in", size: 42 };
}

describe("startTransfer", () => {
  it("creates an active root row", () => {
    const retry = () => {};
    const map = startTransfer(new Map(), {
      path: "/DCIM/IMG_1.jpg",
      file: "IMG_1.jpg",
      direction: "in",
      retry,
    });
    expect(map.get("/DCIM/IMG_1.jpg")).toMatchObject({
      path: "/DCIM/IMG_1.jpg",
      root: "/DCIM/IMG_1.jpg",
      direction: "in",
      status: "active",
      retry,
    });
  });
  it("resets an existing row for a retry", () => {
    const retry = () => {};
    let map = startTransfer(new Map(), { path: "/a.jpg", file: "a.jpg", direction: "in" });
    map = settleTransfers(map, "/a.jpg", "failed", "boom");
    map = startTransfer(map, { path: "/a.jpg", file: "a.jpg", direction: "in", retry });
    expect([...map.keys()]).toEqual(["/a.jpg"]);
    expect(map.get("/a.jpg")).toMatchObject({ status: "active", retry });
    expect(map.get("/a.jpg")?.error).toBeUndefined();
  });
  it("drops stale children of the same root only", () => {
    let map = startTransfer(new Map(), { path: "/other", file: "other", direction: "in" });
    map = applyProgress(map, ev("/other/b.jpg", "/other"));
    map = startTransfer(map, { path: "/DCIM", file: "DCIM", direction: "in" });
    map = applyProgress(map, ev("/DCIM/a.jpg", "/DCIM"));
    expect(map.has("/DCIM/a.jpg")).toBe(true);
    map = startTransfer(map, { path: "/DCIM", file: "DCIM", direction: "in" });
    expect(map.has("/DCIM/a.jpg")).toBe(false);
    expect(map.has("/DCIM")).toBe(true);
    expect(map.has("/other/b.jpg")).toBe(true);
  });
});

describe("applyProgress", () => {
  it("keeps same-named files apart by path", () => {
    let map = startTransfer(new Map(), { path: "/x", file: "x", direction: "in" });
    map = applyProgress(map, ev("/x/a.jpg", "/x", { received: 10 }));
    map = applyProgress(map, ev("/y/a.jpg", "/y", { received: 20 }));
    expect(map.get("/x/a.jpg")?.received).toBe(10);
    expect(map.get("/y/a.jpg")?.received).toBe(20);
  });
  it("creates a child row with the event direction", () => {
    const map = applyProgress(new Map(), ev("/d/a.txt", "/d", { dir: "out" }));
    expect(map.get("/d/a.txt")).toMatchObject({
      file: "a.txt",
      root: "/d",
      direction: "out",
      status: "active",
    });
  });
  it("ignores events for a failed root", () => {
    let map = startTransfer(new Map(), { path: "/d", file: "d", direction: "in" });
    map = settleTransfers(map, "/d", "failed", "boom");
    const after = applyProgress(map, ev("/d/a.txt", "/d"));
    expect(after.has("/d/a.txt")).toBe(false);
    expect(after.get("/d")?.status).toBe("failed");
  });
  it("re-homes a row that was earlier transferred on its own", () => {
    let map = startTransfer(new Map(), { path: "/x/a.jpg", file: "a.jpg", direction: "in" });
    map = applyProgress(map, ev("/x/a.jpg", "/x"));
    map = settleTransfers(map, "/x", "failed", "boom");
    expect(map.get("/x/a.jpg")).toMatchObject({ root: "/x", status: "failed" });
  });
  it("revives a failed row that joins a new root", () => {
    let map = startTransfer(new Map(), { path: "/x/a.jpg", file: "a.jpg", direction: "in" });
    map = settleTransfers(map, "/x/a.jpg", "failed", "boom");
    map = startTransfer(map, { path: "/x", file: "x", direction: "in" });
    map = applyProgress(map, ev("/x/a.jpg", "/x"));
    expect(map.get("/x/a.jpg")).toMatchObject({ root: "/x", status: "active" });
    expect(map.get("/x/a.jpg")?.error).toBeUndefined();
  });
});

describe("applyDone", () => {
  it("marks the row done with the final size", () => {
    const map = applyDone(new Map(), {
      file: "a.jpg",
      path: "/x/a.jpg",
      root: "/x",
      dir: "in",
      size: 42,
    });
    expect(map.get("/x/a.jpg")).toMatchObject({
      status: "done",
      size: 42,
      received: 42,
      total: 42,
    });
  });
  it("ignores events for a failed root", () => {
    let map = startTransfer(new Map(), { path: "/d", file: "d", direction: "in" });
    map = settleTransfers(map, "/d", "failed", "boom");
    const after = applyDone(map, done("/d/a.txt", "/d"));
    expect(after.has("/d/a.txt")).toBe(false);
    expect(after.get("/d")?.status).toBe("failed");
  });
});

describe("settleTransfers", () => {
  it("fails every active row of the root", () => {
    let map = startTransfer(new Map(), { path: "/d", file: "d", direction: "in" });
    map = applyProgress(map, ev("/d/a.txt", "/d"));
    map = settleTransfers(map, "/d", "failed", "boom");
    expect(map.get("/d")).toMatchObject({ status: "failed", error: "boom" });
    expect(map.get("/d/a.txt")).toMatchObject({ status: "failed", error: "boom" });
  });
  it("leaves rows of other roots alone", () => {
    let map = startTransfer(new Map(), { path: "/a", file: "a", direction: "in" });
    map = startTransfer(map, { path: "/b", file: "b", direction: "in" });
    map = settleTransfers(map, "/a", "done");
    expect(map.get("/a")?.status).toBe("done");
    expect(map.get("/b")?.status).toBe("active");
  });
  it("keeps finished rows when the root fails", () => {
    let map = startTransfer(new Map(), { path: "/d", file: "d", direction: "in" });
    map = applyDone(map, done("/d/a.txt", "/d"));
    map = applyProgress(map, ev("/d/b.txt", "/d"));
    map = settleTransfers(map, "/d", "failed", "boom");
    expect(map.get("/d/a.txt")?.status).toBe("done");
    expect(map.get("/d/b.txt")).toMatchObject({ status: "failed", error: "boom" });
  });
  it("with an unknown root is a no-op", () => {
    expect(settleTransfers(new Map(), "/nope", "failed", "x").size).toBe(0);
  });
});

describe("map updates", () => {
  it("never mutate the input map", () => {
    let map = startTransfer(new Map(), { path: "/d", file: "d", direction: "in" });
    map = applyProgress(map, ev("/d/a.txt", "/d"));
    const before = [...map].map(([path, tr]) => [path, { ...tr }]);
    for (const next of [
      startTransfer(map, { path: "/d", file: "d", direction: "in" }),
      applyProgress(map, ev("/d/a.txt", "/d", { received: 99 })),
      applyDone(map, done("/d/b.txt", "/d")),
      settleTransfers(map, "/d", "failed", "boom"),
    ]) {
      expect(next).not.toBe(map);
    }
    expect([...map]).toEqual(before);
  });
});

describe("batch inheritance", () => {
  it("inherits the batch from the root row", () => {
    let map = startTransfer(new Map(), { path: "/d", file: "d", direction: "in", batch: 7 });
    expect(map.get("/d")?.batch).toBe(7);
    map = applyProgress(map, ev("/d/a.txt", "/d"));
    expect(map.get("/d/a.txt")?.batch).toBe(7);
  });
  it("re-homes a row into the batch root", () => {
    let map = startTransfer(new Map(), { path: "/x/a.jpg", file: "a.jpg", direction: "in" });
    map = startTransfer(map, { path: "/x", file: "x", direction: "in", batch: 1 });
    map = applyProgress(map, ev("/x/a.jpg", "/x"));
    expect(map.get("/x/a.jpg")?.batch).toBe(1);
  });
  it("clears the batch when a root is started without one", () => {
    let map = startTransfer(new Map(), { path: "/d", file: "d", direction: "in", batch: 7 });
    map = settleTransfers(map, "/d", "failed", "boom");
    map = startTransfer(map, { path: "/d", file: "d", direction: "in" });
    expect(map.get("/d")?.batch).toBeUndefined();
  });
});

describe("taskbarProgress", () => {
  const batch = { id: 1, totalBytes: 300, totalItems: 2 };
  const folderBatch = { id: 1, totalBytes: null, totalItems: 3 };

  function taskbarState(map: TransferMap, b: Batch | null = null): TaskbarState {
    return taskbarProgress([...map.values()].reverse(), b);
  }

  it("reports the active file's percent", () => {
    let map = startTransfer(new Map(), { path: "/a.jpg", file: "a.jpg", direction: "in" });
    map = applyProgress(map, ev("/a.jpg", "/a.jpg", { received: 50, total: 100 }));
    expect(taskbarState(map)).toEqual({
      status: "normal",
      progress: 50,
    });
  });

  it("is indeterminate while the active file's total is unknown", () => {
    const map = startTransfer(new Map(), { path: "/folder", file: "folder", direction: "in" });
    expect(taskbarState(map)).toEqual({
      status: "indeterminate",
    });
  });

  it("uses total bytes for a batch of files", () => {
    let map = startTransfer(new Map(), {
      path: "/a.jpg",
      file: "a.jpg",
      direction: "in",
      batch: 1,
    });
    map = applyDone(map, { file: "a.jpg", path: "/a.jpg", root: "/a.jpg", dir: "in", size: 100 });
    map = startTransfer(map, { path: "/b.jpg", file: "b.jpg", direction: "in", batch: 1 });
    map = applyProgress(map, ev("/b.jpg", "/b.jpg", { received: 50, total: 100 }));
    expect(taskbarState(map, batch)).toEqual({
      status: "normal",
      progress: 50,
    });
  });

  it("uses completed bytes when a batch has no active row", () => {
    let map = startTransfer(new Map(), {
      path: "/a.jpg",
      file: "a.jpg",
      direction: "in",
      batch: 1,
    });
    map = applyDone(map, { file: "a.jpg", path: "/a.jpg", root: "/a.jpg", dir: "in", size: 100 });
    expect(taskbarState(map, batch)).toEqual({
      status: "normal",
      progress: 33,
    });
  });

  it("falls back to item counts for a batch with folders", () => {
    let map = startTransfer(new Map(), { path: "/f1", file: "f1", direction: "in", batch: 1 });
    map = settleTransfers(map, "/f1", "done");
    map = startTransfer(map, { path: "/f2", file: "f2", direction: "in", batch: 1 });
    map = applyProgress(map, ev("/f2/a.txt", "/f2", { received: 50, total: 100 }));
    expect(taskbarState(map, folderBatch)).toEqual({
      status: "normal",
      progress: 50,
    });
  });

  it("is indeterminate in a folder batch before any total is known", () => {
    const map = startTransfer(new Map(), { path: "/f1", file: "f1", direction: "in", batch: 1 });
    expect(taskbarState(map, folderBatch)).toEqual({
      status: "indeterminate",
    });
  });

  it("keeps the count progress when a folder batch has no active row", () => {
    let map = startTransfer(new Map(), { path: "/f1", file: "f1", direction: "in", batch: 1 });
    map = settleTransfers(map, "/f1", "done");
    map = startTransfer(map, { path: "/f2", file: "f2", direction: "in", batch: 1 });
    map = settleTransfers(map, "/f2", "done");
    expect(taskbarState(map, folderBatch)).toEqual({
      status: "normal",
      progress: 67,
    });
  });

  it("ignores rows outside the batch", () => {
    let map = startTransfer(new Map(), { path: "/old.jpg", file: "old.jpg", direction: "in" });
    map = applyDone(map, {
      file: "old.jpg",
      path: "/old.jpg",
      root: "/old.jpg",
      dir: "in",
      size: 250,
    });
    map = startTransfer(map, { path: "/a.jpg", file: "a.jpg", direction: "in", batch: 1 });
    map = applyProgress(map, ev("/a.jpg", "/a.jpg", { received: 100, total: 100 }));
    expect(taskbarState(map, batch)).toEqual({
      status: "normal",
      progress: 33,
    });
  });

  it("shows error when the latest transfer failed with no batch", () => {
    let map = startTransfer(new Map(), { path: "/a.jpg", file: "a.jpg", direction: "in" });
    map = applyProgress(map, ev("/a.jpg", "/a.jpg", { received: 30, total: 60 }));
    map = settleTransfers(map, "/a.jpg", "failed", "boom");
    expect(taskbarState(map)).toEqual({
      status: "error",
      progress: 50,
    });
  });

  it("clears once a newer transfer succeeded", () => {
    let map = startTransfer(new Map(), { path: "/a.jpg", file: "a.jpg", direction: "in" });
    map = settleTransfers(map, "/a.jpg", "failed", "boom");
    map = startTransfer(map, { path: "/b.jpg", file: "b.jpg", direction: "in" });
    map = applyDone(map, { file: "b.jpg", path: "/b.jpg", root: "/b.jpg", dir: "in", size: 10 });
    expect(taskbarState(map)).toEqual({ status: "none" });
  });

  it("is none with no transfers", () => {
    expect(taskbarProgress([], null)).toEqual({ status: "none" });
  });

  it("uses item counts when a folder batch has zero total bytes", () => {
    const zeroBytesBatch = { id: 1, totalBytes: 0, totalItems: 3 };
    let map = startTransfer(new Map(), { path: "/f1", file: "f1", direction: "in", batch: 1 });
    map = settleTransfers(map, "/f1", "done");
    map = startTransfer(map, { path: "/f2", file: "f2", direction: "in", batch: 1 });
    map = applyProgress(map, ev("/f2/a.txt", "/f2", { received: 50, total: 100 }));
    expect(taskbarState(map, zeroBytesBatch)).toEqual({ status: "normal", progress: 50 });
  });

  it("caps byte progress at 100 when bytes exceed the batch total", () => {
    const smallBatch = { id: 1, totalBytes: 100, totalItems: 2 };
    let map = startTransfer(new Map(), {
      path: "/a.jpg",
      file: "a.jpg",
      direction: "in",
      batch: 1,
    });
    map = applyDone(map, { file: "a.jpg", path: "/a.jpg", root: "/a.jpg", dir: "in", size: 80 });
    map = startTransfer(map, { path: "/b.jpg", file: "b.jpg", direction: "in", batch: 1 });
    map = applyProgress(map, ev("/b.jpg", "/b.jpg", { received: 50, total: 100 }));
    expect(taskbarState(map, smallBatch)).toEqual({ status: "normal", progress: 100 });
  });

  it("reports 0 percent when the failed transfer has no total", () => {
    let map = startTransfer(new Map(), { path: "/a.jpg", file: "a.jpg", direction: "in" });
    map = settleTransfers(map, "/a.jpg", "failed", "boom");
    expect(taskbarState(map)).toEqual({ status: "error", progress: 0 });
  });

  it("reports the newest active transfer", () => {
    let map = startTransfer(new Map(), { path: "/a.jpg", file: "a.jpg", direction: "in" });
    map = applyProgress(map, ev("/a.jpg", "/a.jpg", { received: 10, total: 100 }));
    map = startTransfer(map, { path: "/b.jpg", file: "b.jpg", direction: "in" });
    map = applyProgress(map, ev("/b.jpg", "/b.jpg", { received: 50, total: 100 }));
    expect(taskbarState(map)).toEqual({ status: "normal", progress: 50 });
  });
});

describe("cancellation", () => {
  it("marks the root cancelled", () => {
    let map = startTransfer(new Map(), { path: "/a.jpg", file: "a.jpg", direction: "in" });
    map = settleTransfers(map, "/a.jpg", "cancelled");
    expect(map.get("/a.jpg")?.status).toBe("cancelled");
  });
  it("ignores late events for a cancelled root", () => {
    let map = startTransfer(new Map(), { path: "/d", file: "d", direction: "in" });
    map = settleTransfers(map, "/d", "cancelled");
    const after = applyProgress(map, ev("/d/a.txt", "/d"));
    expect(after.has("/d/a.txt")).toBe(false);
    expect(after.get("/d")?.status).toBe("cancelled");
  });
  it("clears the taskbar when the latest transfer was cancelled", () => {
    let map = startTransfer(new Map(), { path: "/a.jpg", file: "a.jpg", direction: "in" });
    map = applyProgress(map, ev("/a.jpg", "/a.jpg", { received: 40, total: 100 }));
    map = settleTransfers(map, "/a.jpg", "cancelled");
    expect(taskbarProgress([...map.values()].reverse(), null)).toEqual({ status: "none" });
  });
  it("restarts a cancelled row", () => {
    let map = startTransfer(new Map(), { path: "/a.jpg", file: "a.jpg", direction: "in" });
    map = settleTransfers(map, "/a.jpg", "cancelled");
    map = startTransfer(map, { path: "/a.jpg", file: "a.jpg", direction: "in" });
    expect(map.get("/a.jpg")?.status).toBe("active");
  });
  it("carries the cancel callback and resets it on retry", () => {
    const first = () => {};
    const second = () => {};
    let map = startTransfer(new Map(), {
      path: "/a.jpg",
      file: "a.jpg",
      direction: "in",
      cancel: first,
    });
    expect(map.get("/a.jpg")?.cancel).toBe(first);
    map = settleTransfers(map, "/a.jpg", "cancelled");
    map = startTransfer(map, { path: "/a.jpg", file: "a.jpg", direction: "in", cancel: second });
    expect(map.get("/a.jpg")?.cancel).toBe(second);
    map = startTransfer(map, { path: "/a.jpg", file: "a.jpg", direction: "in" });
    expect(map.get("/a.jpg")?.cancel).toBeUndefined();
  });
  it("ignores done events for a cancelled root", () => {
    let map = startTransfer(new Map(), { path: "/d", file: "d", direction: "in" });
    map = settleTransfers(map, "/d", "cancelled");
    const after = applyDone(map, done("/d/a.txt", "/d"));
    expect(after.has("/d/a.txt")).toBe(false);
    expect(after.get("/d")?.status).toBe("cancelled");
  });
  it("cancels only active rows of the root", () => {
    let map = startTransfer(new Map(), { path: "/d", file: "d", direction: "in" });
    map = applyDone(map, done("/d/a.txt", "/d"));
    map = applyProgress(map, ev("/d/b.txt", "/d"));
    map = settleTransfers(map, "/d", "cancelled");
    expect(map.get("/d/a.txt")?.status).toBe("done");
    expect(map.get("/d/b.txt")).toMatchObject({ status: "cancelled", error: undefined });
    expect(map.get("/d")).toMatchObject({ status: "cancelled", error: undefined });
  });
  it("keeps rows of other roots active", () => {
    let map = startTransfer(new Map(), { path: "/a", file: "a", direction: "in" });
    map = startTransfer(map, { path: "/b", file: "b", direction: "in" });
    map = settleTransfers(map, "/a", "cancelled");
    expect(map.get("/a")?.status).toBe("cancelled");
    expect(map.get("/b")?.status).toBe("active");
  });
});
