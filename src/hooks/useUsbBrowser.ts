import type { TransfersApi } from "@hooks/useTransfers";
import { api } from "@lib/api";
import { notifyIfUnfocused } from "@lib/notify";
import type {
  MediaItem,
  MediaLibrary,
  Scope,
  SelectedEntry,
  StartPath,
  UsbApp,
  UsbDeviceEntry,
  UsbEntry,
} from "@lib/types";
import { confirm } from "@tauri-apps/plugin-dialog";
import i18next from "i18next";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { toast } from "react-toastify";

export type UsbView = "grid" | "list";

// Why: status is stored as a translation key + params instead of a rendered string
// so the explorer status bar re-renders live when the language changes (DESIGN.md, Localization).
export type UsbStatus =
  | { raw: string }
  | { key: "usb.checkingPairing" }
  | { key: "usb.pairedInfo"; params: { name: string; version: string } }
  | { key: "usb.notPaired" }
  | { key: "usb.noIphone" }
  | { key: "usb.lookingForDevices" }
  | { key: "usb.pairing" }
  | { key: "usb.paired" }
  | { key: "usb.pairingFailed"; params: { error: string } }
  | { key: "usb.noSharedDocuments"; params: { name: string } }
  | { key: "explorer.noAccess"; params: { name: string } }
  | { key: "usb.startupUnavailable" }
  | { key: "usb.cannotBrowse"; params: { error: string } }
  | { key: "usb.pulling"; params: { name: string } }
  | { key: "usb.savedTo"; params: { dest: string } }
  | { key: "usb.pullFailed"; params: { error: string } }
  | { key: "usb.pulledCount"; params: { ok: number; total: number; dest: string } }
  | { key: "usb.deleteFailed"; params: { error: string } }
  | { key: "usb.deleteFailedItem"; params: { name: string; error: string } }
  | { key: "usb.sending"; params: { src: string } }
  | { key: "usb.sentIntoApp"; params: { name: string } }
  | { key: "usb.sentMedia" }
  | { key: "usb.pushFailed"; params: { error: string } };

export function statusText(s: UsbStatus): string {
  if ("raw" in s) return s.raw;
  if ("params" in s) return i18next.t(s.key, s.params);
  return i18next.t(s.key);
}

/// Why: only 'list' is persisted — grid is the default view, and any other
/// stored value (or none) falls back to it.
function initialView(): UsbView {
  return localStorage.getItem("usb-view") === "list" ? "list" : "grid";
}

const START_PATH_KEY = "usb-start-path";

// Why: localStorage is untrusted — a malformed or outdated entry must read
// as "unset" instead of breaking the launch navigation.
function parseScope(raw: unknown): Exclude<Scope, null> | null {
  if (typeof raw !== "object" || raw === null || !("type" in raw)) return null;
  if (raw.type === "library") return { type: "library" };
  if (raw.type === "media") return { type: "media" };
  if (
    raw.type === "app" &&
    "id" in raw &&
    typeof raw.id === "string" &&
    "name" in raw &&
    typeof raw.name === "string"
  ) {
    return { type: "app", id: raw.id, name: raw.name };
  }
  return null;
}

function readStartPath(): StartPath | null {
  try {
    const raw: unknown = JSON.parse(localStorage.getItem(START_PATH_KEY) ?? "null");
    if (typeof raw !== "object" || raw === null || !("scope" in raw)) return null;
    const scope = parseScope(raw.scope);
    if (!scope) return null;
    const cw = "cwd" in raw && Array.isArray(raw.cwd) ? raw.cwd : [];
    return { scope, cwd: cw.filter((c): c is string => typeof c === "string") };
  } catch {
    return null;
  }
}

// VendDocuments roots the AFC session at the app container but only exposes
// the Documents subtree — so app-scope paths live under /Documents.
function rel(s: Scope, cw: string[]): string {
  if (s?.type === "app") {
    return `/Documents${cw.length ? `/${cw.join("/")}` : ""}`;
  }
  return `/${cw.join("/")}`;
}

/** Stable identity of a place on the device: "media", "library" or "app:<bundle id>". */
function scopeKeyOf(s: Scope): string {
  if (s?.type === "app") return `app:${s.id}`;
  if (s?.type === "library") return "library";
  return "media";
}

// Why: read-only virtual projection of the device MediaLibrary DB; display names
// double as basket keys, so duplicate Artist - Title names get a numeric
// suffix.
function libraryEntries(lib: MediaLibrary, cwd: string[]): UsbEntry[] {
  const byPid = new Map(lib.items.map((m) => [m.pid, m]));
  const unique = (items: MediaItem[]): UsbEntry[] => {
    const used = new Map<string, number>();
    return items.map((m) => {
      const ext = m.path.includes(".") ? (m.path.split(".").pop() ?? "").toLowerCase() : "";
      const base = m.artist ? `${m.artist} - ${m.title}` : m.title;
      const full = ext ? `${base}.${ext}` : base;
      const n = (used.get(full) ?? 0) + 1;
      used.set(full, n);
      return {
        name: n === 1 ? full : `${full} (${n})`,
        is_dir: false,
        size: m.size,
        device_path: m.path,
      };
    });
  };
  if (cwd.length === 0) {
    return [
      { name: "songs", is_dir: true, size: 0 },
      { name: "videos", is_dir: true, size: 0 },
      { name: "playlists", is_dir: true, size: 0 },
    ];
  }
  if (cwd[0] === "songs") return unique(lib.items.filter((m) => m.kind === "song"));
  if (cwd[0] === "videos") return unique(lib.items.filter((m) => m.kind === "video"));
  if (cwd[0] === "playlists") {
    if (cwd.length === 1) {
      return lib.playlists.map((p) => ({ name: p.name, is_dir: true, size: 0 }));
    }
    const p = lib.playlists.find((pl) => pl.name === cwd[1]);
    if (!p) return [];
    return unique(
      p.item_pids.map((pid) => byPid.get(pid)).filter((m): m is MediaItem => m !== undefined),
    );
  }
  return [];
}

/** Basket key — unique per (scope, folder, name); the JSON form can't be
 *  forged by a file name containing separators. */
export function selKey(s: Scope, cw: string[], name: string): string {
  return JSON.stringify([scopeKeyOf(s), cw, name]);
}

/** True when both (scope, cwd) pairs name the same device folder. */
function samePlace(s1: Scope, cw1: string[], s2: Scope, cw2: string[]): boolean {
  if (scopeKeyOf(s1) !== scopeKeyOf(s2)) return false;
  return cw1.length === cw2.length && cw1.every((c, i) => c === cw2[i]);
}

/** Absolute device path of an entry. */
export function pathOf(s: Scope, cw: string[], name: string): string {
  const r = rel(s, cw);
  return `${r === "/" ? "" : r}/${name}`;
}

/** The USB browser API consumed by Shell, ExplorerCard and SelectionCard. */
export interface UsbBrowser {
  devices: UsbDeviceEntry[];
  udid: string | null;
  paired: boolean;
  checking: boolean;
  scope: Scope;
  cwd: string[];
  navigate: (s: Scope, cw: string[]) => void;
  pathFor: (name: string) => string;
  noAccess: ReadonlySet<string>;
  view: UsbView;
  status: UsbStatus | null;
  loading: boolean;
  connecting: boolean;
  apps: UsbApp[] | null;
  entries: UsbEntry[] | null;
  /** Cross-folder ticked basket — key = selKey(scope, cwd, name). */
  selected: ReadonlyMap<string, SelectedEntry>;
  /** Ticked names in the current folder (row checkboxes, "x/y here"). */
  selectedHere: ReadonlySet<string>;
  toggleSelect: (en: UsbEntry) => void;
  toggleAll: (list: UsbEntry[], on: boolean) => void;
  removeSelected: (key: string) => void;
  clearSelection: () => void;
  deleteSelected: () => Promise<void>;
  pullSelected: () => Promise<void>;
  pull: (en: UsbEntry) => Promise<boolean>;
  deleteEntry: (en: UsbEntry) => Promise<void>;
  refresh: () => Promise<void>;
  pair: () => Promise<void>;
  selectDevice: (ud: string) => void;
  openRoot: () => void;
  openApp: (app: UsbApp) => void;
  openMedia: () => void;
  openLibrary: () => void;
  openEntry: (en: UsbEntry) => void;
  pushPath: (src: string) => Promise<void>;
  pickAndPush: () => Promise<void>;
  setView: (v: UsbView) => void;
  startPath: StartPath | null;
  saveStartPath: () => void;
  clearStartPath: () => void;
}

/**
 * The USB browser state machine — a port of the vanilla-JS flow in the old
 * src/main.js. Status copy (src/i18n/en.ts), error regexes and the /Documents
 * app-scope prefix are behavioral contracts; change them only with device testing.
 *
 * `ud` is passed explicitly through every action so a device switch can
 * browse with the new udid before React commits the state update.
 */
export function useUsbBrowser(uploadDir: string, transfers: TransfersApi): UsbBrowser {
  const { track, settle, beginBatch, endBatch } = transfers;
  const [devices, setDevices] = useState<UsbDeviceEntry[]>([]);
  const [udid, setUdid] = useState<string | null>(null);
  const [paired, setPaired] = useState(false);
  const [checking, setChecking] = useState(false);
  const [scope, setScope] = useState<Scope>(null);
  const [cwd, setCwd] = useState<string[]>([]);
  // Apps that rejected house_arrest this session (iOS hides non-file-sharing apps).
  const [noAccess, setNoAccess] = useState<ReadonlySet<string>>(() => new Set());
  const [view, setViewState] = useState<UsbView>(initialView);
  const [startPath, setStartPath] = useState<StartPath | null>(readStartPath);
  const [status, setStatus] = useState<UsbStatus | null>(null);
  const [loading, setLoading] = useState(false);
  const [connecting, setConnecting] = useState(false);
  /** apps = the initial scope tile grid; entries = a browsed directory. */
  const [apps, setApps] = useState<UsbApp[] | null>(null);
  const [entries, setEntries] = useState<UsbEntry[] | null>(null);
  /** Ticked entries across folders — a basket that survives navigation so
   *  one bulk pull/delete can span paths. Key = selKey(scope, cwd, name). */
  const [selected, setSelected] = useState<ReadonlyMap<string, SelectedEntry>>(() => new Map());

  // Generation guard: fast navigation can outpace usb_list/usb_apps
  // responses; stale responses must not clobber the newer view.
  const gen = useRef(0);
  // Latest browsed location — lets a finishing push refresh the grid only
  // when the drop-time folder is still on screen (a mid-push navigation
  // must not be yanked back to it).
  const locRef = useRef<{ s: Scope; cw: string[] } | null>(null);
  const knownUdids = useRef<Set<string>>(new Set());

  const noteDevices = useCallback((devs: UsbDeviceEntry[]) => {
    if (devs.some((d) => !knownUdids.current.has(d.udid))) {
      toast.success(i18next.t("usb.iphoneConnected"));
    }
    knownUdids.current = new Set(devs.map((d) => d.udid));
  }, []);

  const browse = useCallback(async (ud: string, s: Scope, cw: string[], fallback = false) => {
    const g = ++gen.current;
    locRef.current = { s, cw };
    setLoading(true);
    // Navigation resets the listing; the ticked basket survives it.
    setApps(null);
    setEntries(null);
    try {
      if (!s) {
        const list = await api.usbApps(ud);
        if (g !== gen.current) return;
        setApps(list);
        return;
      }
      if (s.type === "library") {
        const lib = await api.mediaLibrary(ud);
        if (g !== gen.current) return;
        setEntries(libraryEntries(lib, cw));
        return;
      }
      const list = await api.usbList(ud, rel(s, cw), s.type === "app" ? s.id : null);
      if (g !== gen.current) return;
      setEntries(list);
    } catch (e) {
      if (g !== gen.current) return;
      // Fresh installs may not have a Documents folder yet.
      if (s?.type === "app" && cw.length === 0 && /not found|no such/i.test(String(e))) {
        setEntries([]);
        setStatus({ key: "usb.noSharedDocuments", params: { name: s.name } });
        return;
      }
      // iOS reports non-file-sharing apps to house_arrest as InstallationLookupFailed.
      if (s?.type === "app" && String(e).includes("InstallationLookupFailed")) {
        setNoAccess((prev) => new Set(prev).add(s.id));
        setScope(null);
        setCwd([]);
        setStatus({ key: "explorer.noAccess", params: { name: s.name } });
        await browse(ud, null, []);
        return;
      }
      // Saved startup folder is stale (folder/app gone): land on its
      // scope root, or the app grid when the scope root itself failed.
      if (fallback && s) {
        setStatus({ key: "usb.startupUnavailable" });
        const next = cw.length > 0 ? s : null;
        setScope(next);
        setCwd([]);
        await browse(ud, next, []);
        return;
      }
      setStatus({ key: "usb.cannotBrowse", params: { error: String(e) } });
    } finally {
      if (g === gen.current) setLoading(false);
    }
  }, []);

  /** Every navigation funnels through here: set scope + cwd, then browse. */
  const go = useCallback(
    async (ud: string, s: Scope, cw: string[] = [], fallback = false) => {
      setScope(s);
      setCwd(cw);
      await browse(ud, s, cw, fallback);
    },
    [browse],
  );

  const checkPaired = useCallback(
    async (ud: string) => {
      // Why: the lockdown session (usb_device_info, src-tauri/src/usb.rs)
      // opens inside this callback, so `connecting` must stay true across
      // refresh → adoptDevices → here for refresh's early-return guard to hold.
      setConnecting(true);
      setStatus({ key: "usb.checkingPairing" });
      setChecking(true);
      try {
        const info = await api.usbDeviceInfo(ud);
        setStatus({
          key: "usb.pairedInfo",
          params: { name: info.name, version: info.version },
        });
        setPaired(true);
        // Startup default: open the saved folder instead of the app grid.
        await (startPath ? go(ud, startPath.scope, startPath.cwd, true) : go(ud, null));
      } catch {
        setStatus({ key: "usb.notPaired" });
        setPaired(false);
      } finally {
        setChecking(false);
        setConnecting(false);
      }
    },
    [go, startPath],
  );

  /** Publish a device set and select the first device (or clear when none) —
   *  the shared tail of refresh() and the pushed-set handler. */
  const adoptDevices = useCallback(
    async (devs: UsbDeviceEntry[]) => {
      noteDevices(devs);
      setDevices(devs);
      // A new or vanished device invalidates every ticked path.
      setSelected(new Map());
      if (devs.length === 0) {
        // No "then Refresh" nudge: the backend watch picks devices up on its own.
        setStatus({ key: "usb.noIphone" });
        setUdid(null);
        setPaired(false);
        return;
      }
      setUdid(devs[0].udid);
      await checkPaired(devs[0].udid);
    },
    [checkPaired, noteDevices],
  );

  const refresh = useCallback(async () => {
    // Why: each run ends in a lockdown session (adoptDevices → checkPaired →
    // usb_device_info, src-tauri/src/usb.rs); the early-return prevents a
    // second concurrent session from being opened against the same device.
    // Note: the usbmuxd watch path (applyDevices) deliberately ignores this
    // flag — it is the recovery route after a stuck connection; accepted
    // limitation: a device that accepts the connection but never replies
    // leaves `connecting` true until replug.
    if (connecting) return;
    setConnecting(true);
    setStatus({ key: "usb.lookingForDevices" });
    try {
      const devs = await api.usbDevices();
      await adoptDevices(devs);
    } catch (e) {
      setStatus({ raw: String(e) });
    } finally {
      setConnecting(false);
    }
  }, [adoptDevices, connecting]);

  /** React to a backend-pushed device set (usbmuxd watch). Keeps an intact
   *  selection silent — no status churn, no navigation reset; the full
   *  select+checkPaired flow runs only when a device appears with none
   *  selected or the selection vanished. */
  const applyDevices = useCallback(
    async (devs: UsbDeviceEntry[]) => {
      if (udid && devs.some((d) => d.udid === udid)) {
        noteDevices(devs);
        setDevices(devs);
        return;
      }
      await adoptDevices(devs);
    },
    [udid, adoptDevices, noteDevices],
  );

  const pair = useCallback(async () => {
    if (!udid) return;
    // Why: usb_pair blocks until the user taps Trust on the device
    // (src-tauri/src/usb.rs); keep the flag up across that whole wait so a
    // concurrent refresh cannot open a second lockdown session mid-pairing.
    setConnecting(true);
    setStatus({ key: "usb.pairing" });
    try {
      await api.usbPair(udid);
      setStatus({ key: "usb.paired" });
      await checkPaired(udid);
    } catch (e) {
      setStatus({ key: "usb.pairingFailed", params: { error: String(e) } });
    } finally {
      setConnecting(false);
    }
  }, [udid, checkPaired]);

  /** Switching devices keeps the browser open (vanilla-JS parity). */
  const selectDevice = useCallback(
    (ud: string) => {
      setUdid(ud);
      setSelected(new Map()); // Paths are device-bound.
      void go(ud, null);
    },
    [go],
  );

  const openRoot = useCallback(() => {
    if (!udid) return;
    void go(udid, null);
  }, [udid, go]);

  const openApp = useCallback(
    (app: UsbApp) => {
      if (!udid) return;
      if (noAccess.has(app.bundle_id)) {
        setStatus({ key: "explorer.noAccess", params: { name: app.name } });
        return;
      }
      void go(udid, { type: "app", id: app.bundle_id, name: app.name });
    },
    [udid, noAccess, go],
  );

  const openMedia = useCallback(() => {
    if (!udid) return;
    void go(udid, { type: "media" });
  }, [udid, go]);

  const openLibrary = useCallback(() => {
    if (!udid) return;
    void go(udid, { type: "library" });
  }, [udid, go]);

  /** Navigate to an arbitrary (scope, cwd) — used by the breadcrumbs. */
  const navigate = useCallback(
    (s: Scope, cw: string[]) => {
      if (!udid) return;
      void go(udid, s, cw);
    },
    [udid, go],
  );

  const fullPath = useCallback((name: string) => pathOf(scope, cwd, name), [scope, cwd]);

  const pullPath = useCallback(
    async (
      req: { path: string; app: string | null; name: string; saveAs?: string | null },
      quiet = false,
      batch?: number,
    ): Promise<"ok" | "failed" | "cancelled"> => {
      if (!udid) return "failed";
      // Why: bulk pull passes quiet to suppress per-file toasts/notifications; one summary covers the batch (DESIGN.md, Transfers).
      if (!quiet) setStatus({ key: "usb.pulling", params: { name: req.name } });
      track({
        path: req.path,
        file: req.name,
        direction: "in",
        retry: () => void pullPathRef.current(req),
        cancel: () => void api.usbCancel(req.path),
        batch,
      });
      try {
        const dest = await api.usbPull(udid, req.path, req.app, uploadDir, req.saveAs ?? null);
        settle(req.path, "done");
        if (!quiet) {
          const msg = i18next.t("usb.savedTo", { dest });
          setStatus({ key: "usb.savedTo", params: { dest } });
          toast.success(msg);
          void notifyIfUnfocused(msg);
        }
        return "ok";
      } catch (e) {
        const error = String(e);
        // Why: Rust returns exactly usb::CANCELLED ("cancelled") for a user stop
        // (src-tauri/src/usb.rs); treat it as deliberate — an info toast, no OS
        // notification — rather than a failure (DESIGN.md, Transfers).
        if (error === "cancelled") {
          setStatus(null);
          settle(req.path, "cancelled");
          if (!quiet) toast.info(i18next.t("transfers.cancelled"));
          return "cancelled";
        }
        settle(req.path, "failed", error);
        if (!quiet) {
          const msg = i18next.t("usb.pullFailed", { error });
          setStatus({ key: "usb.pullFailed", params: { error } });
          toast.error(msg);
          void notifyIfUnfocused(msg);
        }
        return "failed";
      }
    },
    [udid, uploadDir, track, settle],
  );
  // Note: retry closures live in transfer state (src/lib/transfers.ts) and must not
  // capture a stale pullPath/pushTo; the ref always points at the latest callback
  // (same pattern for pushToRef below).
  const pullPathRef = useRef(pullPath);
  useEffect(() => {
    pullPathRef.current = pullPath;
  }, [pullPath]);

  /** Pull one basket item to the PC — single save and bulk pull share this. */
  const pullItem = useCallback(
    (it: SelectedEntry, quiet = false, batch?: number): Promise<"ok" | "failed" | "cancelled"> =>
      pullPath(
        {
          path: it.device_path ?? pathOf(it.scope, it.cwd, it.name),
          app: it.scope.type === "app" ? it.scope.id : null,
          name: it.name,
          saveAs: it.scope.type === "library" ? it.name : null,
        },
        quiet,
        batch,
      ),
    [pullPath],
  );

  const pull = useCallback(
    async (en: UsbEntry): Promise<boolean> => {
      if (!scope) return false;
      if (scope.type === "library" && en.is_dir) return false;
      return (
        (await pullItem({
          scope,
          cwd,
          name: en.name,
          is_dir: en.is_dir,
          size: en.size,
          device_path: en.device_path,
        })) === "ok"
      );
    },
    [scope, cwd, pullItem],
  );

  const openEntry = useCallback(
    (en: UsbEntry) => {
      if (en.is_dir) navigate(scope, [...cwd, en.name]);
    },
    [scope, cwd, navigate],
  );

  /** Tick/untick one file or folder — remembers its folder so the basket
   *  survives navigation (checkbox UI). */
  const toggleSelect = useCallback(
    (en: UsbEntry) => {
      if (!scope) return;
      if (scope.type === "library" && en.is_dir) return;
      const k = selKey(scope, cwd, en.name);
      setSelected((prev) => {
        const next = new Map(prev);
        if (next.has(k)) next.delete(k);
        else
          next.set(k, {
            scope,
            cwd,
            name: en.name,
            is_dir: en.is_dir,
            size: en.size,
            device_path: en.device_path,
          });
        return next;
      });
    },
    [scope, cwd],
  );

  /** Select-all checkbox for the visible listing: ticks every given entry,
   *  or unticks just this folder's ticks (other folders keep theirs). */
  const toggleAll = useCallback(
    (list: UsbEntry[], on: boolean) => {
      if (!scope) return;
      const targets = scope.type === "library" ? list.filter((en) => !en.is_dir) : list;
      setSelected((prev) => {
        const next = new Map(prev);
        for (const en of targets) {
          const k = selKey(scope, cwd, en.name);
          if (on)
            next.set(k, {
              scope,
              cwd,
              name: en.name,
              is_dir: en.is_dir,
              size: en.size,
              device_path: en.device_path,
            });
          else next.delete(k);
        }
        return next;
      });
    },
    [scope, cwd],
  );

  /** Untick one basket item (the × row button in the Selected card). */
  const removeSelected = useCallback((k: string) => {
    setSelected((prev) => {
      const next = new Map(prev);
      next.delete(k);
      return next;
    });
  }, []);

  const clearSelection = useCallback(() => setSelected(new Map()), []);

  /** Pull every ticked entry sequentially — one AFC session at a time
   *  (a ticked folder recurses inside usb_pull, not here). Successfully
   *  pulled items untick; failures stay ticked for a retry. */
  const pullSelected = useCallback(async () => {
    if (!udid) return;
    const items = [...selected.values()];
    if (items.length === 0) return;
    // Why: folder contents are only known once usb_pull walks them at pull time, so a selection containing folders passes totalBytes null and the taskbar falls back to item counts (DESIGN.md, Transfers).
    const allFiles = items.every((it) => !it.is_dir);
    const totalBytes = allFiles ? items.reduce((n, it) => n + it.size, 0) : null;
    const batch = beginBatch({ totalBytes, totalItems: items.length });
    let ok = 0;
    let cancelled = false;
    try {
      for (const it of items) {
        const outcome = await pullItem(it, true, batch);
        // Why: Cancel stops the whole batch pull; remaining entries stay ticked
        // for a retry.
        if (outcome === "cancelled") {
          cancelled = true;
          break;
        }
        if (outcome === "ok") {
          ok++;
          removeSelected(selKey(it.scope, it.cwd, it.name));
        }
      }
    } finally {
      endBatch();
    }
    const params = { ok, total: items.length, dest: uploadDir };
    const msg = i18next.t("usb.pulledCount", params);
    setStatus({ key: "usb.pulledCount", params });
    if (cancelled) toast.info(msg);
    else if (ok === items.length) toast.success(msg);
    else toast.error(msg);
    void notifyIfUnfocused(msg);
  }, [udid, selected, pullItem, removeSelected, uploadDir, beginBatch, endBatch]);

  /** Native-confirm, delete on the device, then reload the listing. */
  const deleteEntry = useCallback(
    async (en: UsbEntry) => {
      if (!udid || scope?.type === "library") return;
      const msg = i18next.t(en.is_dir ? "usb.deleteConfirmFolder" : "usb.deleteConfirmFile", {
        name: en.name,
      });
      if (!(await confirm(msg, { title: i18next.t("usb.deleteTitle"), kind: "warning" }))) return;
      try {
        await api.usbDelete(udid, fullPath(en.name), scope?.type === "app" ? scope.id : null);
        toast.success(i18next.t("usb.deletedItem", { name: en.name }));
        // Drop the tick too — navigation no longer clears the basket.
        if (scope) removeSelected(selKey(scope, cwd, en.name));
        // Reload the current folder so the listing drops the deleted entry.
        navigate(scope, cwd);
      } catch (e) {
        const error = String(e);
        setStatus({ key: "usb.deleteFailed", params: { error } });
        toast.error(i18next.t("usb.deleteFailed", { error }));
      }
    },
    [udid, scope, cwd, fullPath, navigate, removeSelected],
  );

  /** One native confirm for the whole basket, then delete each item on the
   *  device. Failures stay ticked; the current folder reloads on success. */
  const deleteSelected = useCallback(async () => {
    if (!udid) return;
    const items = [...selected.values()].filter((i) => i.scope.type !== "library");
    if (items.length === 0) return;
    const n = items.length;
    const folders = items.some((i) => i.is_dir);
    const keys = folders
      ? ({ one: "usb.deleteSelectedOneFolders", many: "usb.deleteSelectedManyFolders" } as const)
      : ({ one: "usb.deleteSelectedOne", many: "usb.deleteSelectedMany" } as const);
    const msg = i18next.t(n === 1 ? keys.one : keys.many, { n });
    if (!(await confirm(msg, { title: i18next.t("usb.deleteTitle"), kind: "warning" }))) return;
    let ok = 0;
    for (const it of items) {
      try {
        await api.usbDelete(
          udid,
          pathOf(it.scope, it.cwd, it.name),
          it.scope.type === "app" ? it.scope.id : null,
        );
        ok++;
        removeSelected(selKey(it.scope, it.cwd, it.name));
      } catch (e) {
        setStatus({
          key: "usb.deleteFailedItem",
          params: { name: it.name, error: String(e) },
        });
        toast.error(i18next.t("usb.deleteFailedItemToast", { name: it.name }));
      }
    }
    if (ok > 0) {
      toast.success(i18next.t("usb.deletedCount", { ok, total: n }));
      if (scope) navigate(scope, cwd);
    }
  }, [udid, selected, scope, cwd, navigate, removeSelected]);

  const pushTo = useCallback(
    async (req: {
      src: string;
      afcDir: string;
      app: string | null;
      appName: string | null;
    }): Promise<void> => {
      if (!udid) return;
      setStatus({ key: "usb.sending", params: { src: req.src } });
      track({
        path: req.src,
        file: req.src.split(/[\\/]/).pop() ?? req.src,
        direction: "out",
        retry: () => void pushToRef.current(req),
        cancel: () => void api.usbCancel(req.src),
      });
      try {
        await api.usbPush(udid, req.src, req.afcDir, req.app);
        settle(req.src, "done");
        const sent: UsbStatus = req.appName
          ? { key: "usb.sentIntoApp", params: { name: req.appName } }
          : { key: "usb.sentMedia" };
        const msg = statusText(sent);
        setStatus(sent);
        toast.success(msg);
        void notifyIfUnfocused(msg);
        // Why: the grid shows a stale listing otherwise — the pushed file
        // only reappeared after a reconnect (checkPaired re-lists). Refresh
        // only the drop-time folder, and only while it is still the
        // current view.
        const loc = locRef.current;
        if (loc && loc.s === scope && loc.cw.join("/") === cwd.join("/")) {
          await browse(udid, scope, cwd);
        }
      } catch (e) {
        const error = String(e);
        if (error === "cancelled") {
          setStatus(null);
          settle(req.src, "cancelled");
          toast.info(i18next.t("transfers.cancelled"));
          return;
        }
        settle(req.src, "failed", error);
        const msg = i18next.t("usb.pushFailed", { error });
        setStatus({ key: "usb.pushFailed", params: { error } });
        toast.error(msg);
        void notifyIfUnfocused(msg);
      }
    },
    [udid, scope, cwd, browse, track, settle],
  );
  const pushToRef = useRef(pushTo);
  useEffect(() => {
    pushToRef.current = pushTo;
  }, [pushTo]);

  const pushPath = useCallback(
    (src: string): Promise<void> => {
      if (scope?.type === "library") return Promise.resolve();
      const inApp = scope?.type === "app";
      return pushTo({
        src,
        afcDir: inApp ? "/Documents" : "/lan-drop",
        app: inApp ? scope.id : null,
        appName: inApp ? scope.name : null,
      });
    },
    [scope, pushTo],
  );

  const pickAndPush = useCallback(async () => {
    const file = await api.pickFile();
    if (!file) return;
    await pushPath(file);
  }, [pushPath]);

  const setView = useCallback((v: UsbView) => {
    setViewState(v);
    localStorage.setItem("usb-view", v);
  }, []);

  /** Register the currently browsed location as the launch default. */
  const saveStartPath = useCallback(() => {
    if (!scope) return;
    const sp: StartPath = { scope, cwd };
    localStorage.setItem(START_PATH_KEY, JSON.stringify(sp));
    setStartPath(sp);
    toast.success(i18next.t("usb.startupSaved"));
  }, [scope, cwd]);

  const clearStartPath = useCallback(() => {
    localStorage.removeItem(START_PATH_KEY);
    setStartPath(null);
  }, []);

  // Ticked names in the current folder — drives the row checkboxes and the
  // "x/y here" counter; the full cross-folder basket renders in the
  // SelectionCard.
  const selectedHere = useMemo(() => {
    const here = new Set<string>();
    if (!scope) return here;
    for (const it of selected.values()) {
      if (samePlace(it.scope, it.cwd, scope, cwd)) here.add(it.name);
    }
    return here;
  }, [selected, scope, cwd]);

  // Mount-only: the initial device scan.
  // biome-ignore lint/correctness/useExhaustiveDependencies: mount-only initial scan; refresh identity intentionally excluded.
  useEffect(() => {
    void refresh();
  }, []);

  // Backend "usb-devices" pushes (3s usbmuxd watch in Rust — the frontend
  // never polls). Cleanup also covers listen() resolving after unmount.
  useEffect(() => {
    const unlisten = api.onUsbDevices((devs) => void applyDevices(devs));
    return () => {
      void unlisten.then((f) => f());
    };
  }, [applyDevices]);

  return {
    devices,
    udid,
    paired,
    checking,
    scope,
    cwd,
    navigate,
    pathFor: fullPath,
    noAccess,
    view,
    status,
    loading,
    connecting,
    apps,
    entries,
    selected,
    selectedHere,
    toggleSelect,
    toggleAll,
    removeSelected,
    clearSelection,
    deleteSelected,
    pullSelected,
    pull,
    deleteEntry,
    refresh,
    pair,
    selectDevice,
    openRoot,
    openApp,
    openMedia,
    openLibrary,
    openEntry,
    pushPath,
    pickAndPush,
    setView,
    startPath,
    saveStartPath,
    clearStartPath,
  };
}
