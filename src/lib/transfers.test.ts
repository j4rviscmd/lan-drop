import type { UploadDone, UploadProgress } from "@lib/sse";
import { applyDone, applyProgress, settleTransfers, startTransfer } from "@lib/transfers";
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
      local: true,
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
