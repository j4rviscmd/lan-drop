import type { notifyIfUnfocused } from "@lib/notify";
import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  isFocused: vi.fn<() => Promise<boolean>>(),
  isPermissionGranted: vi.fn<() => Promise<boolean>>(),
  requestPermission: vi.fn<() => Promise<"granted" | "denied">>(),
  sendNotification: vi.fn(),
}));

vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ isFocused: mocks.isFocused }),
}));
vi.mock("@tauri-apps/plugin-notification", () => ({
  isPermissionGranted: mocks.isPermissionGranted,
  requestPermission: mocks.requestPermission,
  sendNotification: mocks.sendNotification,
}));

async function load(): Promise<{ notifyIfUnfocused: typeof notifyIfUnfocused }> {
  vi.resetModules();
  return import("@lib/notify");
}

describe("notifyIfUnfocused", () => {
  beforeEach(() => {
    mocks.isFocused.mockReset();
    mocks.isPermissionGranted.mockReset();
    mocks.requestPermission.mockReset();
    mocks.sendNotification.mockReset();
  });

  it("does nothing while the window is focused", async () => {
    mocks.isFocused.mockResolvedValue(true);
    const { notifyIfUnfocused } = await load();
    await notifyIfUnfocused("Saved");
    expect(mocks.isPermissionGranted).not.toHaveBeenCalled();
    expect(mocks.sendNotification).not.toHaveBeenCalled();
  });

  it("notifies with the app title when the window is unfocused", async () => {
    mocks.isFocused.mockResolvedValue(false);
    mocks.isPermissionGranted.mockResolvedValue(true);
    const { notifyIfUnfocused } = await load();
    await notifyIfUnfocused("Saved to /tmp");
    expect(mocks.requestPermission).not.toHaveBeenCalled();
    expect(mocks.sendNotification).toHaveBeenCalledWith({
      title: "lan-drop",
      body: "Saved to /tmp",
    });
  });

  it("asks for permission once and caches the result", async () => {
    mocks.isFocused.mockResolvedValue(false);
    mocks.isPermissionGranted.mockResolvedValue(false);
    mocks.requestPermission.mockResolvedValue("granted");
    const { notifyIfUnfocused } = await load();
    await notifyIfUnfocused("one");
    await notifyIfUnfocused("two");
    expect(mocks.isPermissionGranted).toHaveBeenCalledTimes(1);
    expect(mocks.requestPermission).toHaveBeenCalledTimes(1);
    expect(mocks.sendNotification).toHaveBeenCalledTimes(2);
  });

  it("stays quiet when permission is denied", async () => {
    mocks.isFocused.mockResolvedValue(false);
    mocks.isPermissionGranted.mockResolvedValue(false);
    mocks.requestPermission.mockResolvedValue("denied");
    const { notifyIfUnfocused } = await load();
    await notifyIfUnfocused("one");
    await notifyIfUnfocused("two");
    expect(mocks.requestPermission).toHaveBeenCalledTimes(1);
    expect(mocks.sendNotification).not.toHaveBeenCalled();
  });

  it("never rejects when the plugin fails", async () => {
    mocks.isFocused.mockRejectedValue(new Error("boom"));
    const { notifyIfUnfocused } = await load();
    await expect(notifyIfUnfocused("x")).resolves.toBeUndefined();
  });

  it("never rejects when the permission request fails", async () => {
    mocks.isFocused.mockResolvedValue(false);
    mocks.isPermissionGranted.mockResolvedValue(false);
    mocks.requestPermission.mockRejectedValue(new Error("boom"));
    const { notifyIfUnfocused } = await load();
    await expect(notifyIfUnfocused("x")).resolves.toBeUndefined();
    expect(mocks.sendNotification).not.toHaveBeenCalled();
  });

  it("never rejects when sending fails", async () => {
    mocks.isFocused.mockResolvedValue(false);
    mocks.isPermissionGranted.mockResolvedValue(true);
    mocks.sendNotification.mockImplementation(() => {
      throw new Error("boom");
    });
    const { notifyIfUnfocused } = await load();
    await expect(notifyIfUnfocused("x")).resolves.toBeUndefined();
  });
});
