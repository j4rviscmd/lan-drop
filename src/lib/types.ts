// Wire types mirror the Rust structs exactly (serde snake_case, no renames).
// Keep field names byte-identical with src-tauri/src/lib.rs and usb.rs.

export interface ServerInfo {
  /** Loopback plain-HTTP port for the desktop webview's EventSource. */
  loopback_port: number;
  upload_dir: string;
  // Why: upload_dir must stay a real, path-usable value (fed back to
  // set_upload_dir, used as USB Pull destDir) while UI text shows the
  // ~-shortened home form.
  // Note: display-only — never send upload_dir_display back as a path
  // (contract: display()/real() doc comments in src-tauri/src/server.rs).
  upload_dir_display: string;
}

export interface UsbDeviceEntry {
  udid: string;
  /** Debug string of the idevice ConnectionType, e.g. "Usb" / "Network". */
  connection: string;
}

export interface UsbDeviceInfo {
  name: string;
  version: string;
}

export interface UsbEntry {
  name: string;
  is_dir: boolean;
  size: number;
  device_path?: string;
}

export interface UsbApp {
  bundle_id: string;
  name: string;
}

export type Pid = string;

export interface MediaItem {
  pid: Pid;
  title: string;
  artist: string;
  album: string;
  kind: "song" | "video" | "other";
  total_time_ms: number;
  size: number;
  path: string;
}

export interface MediaPlaylist {
  pid: Pid;
  name: string;
  item_pids: Pid[];
}

export interface MediaLibrary {
  items: MediaItem[];
  playlists: MediaPlaylist[];
  other_count: number;
}

/** null = app grid (initial view); media = media partition; app = app Documents; library = device music library. */
export type Scope =
  | null
  | { type: "media" }
  | { type: "app"; id: string; name: string }
  | { type: "library" };

/** Saved USB-explorer launch location; null = "unset" (launch on the app grid). */
export interface StartPath {
  scope: Exclude<Scope, null>;
  cwd: string[];
}

/** A ticked device item — carries its own location so the selection basket
 *  survives navigation and one bulk pull/delete can span folders. */
export interface SelectedEntry {
  scope: Exclude<Scope, null>;
  cwd: string[];
  name: string;
  is_dir: boolean;
  size: number;
  device_path?: string;
}

export type TrackKind = "song" | "video";

export interface PlaylistSummary {
  pid: Pid;
  name: string;
  track_count: number;
}

export interface NameCount {
  name: string;
  count: number;
}

export interface AlbumSummary {
  album: string;
  artist: string;
  count: number;
}

export interface UnitLists {
  artists: NameCount[];
  albums: AlbumSummary[];
  genres: NameCount[];
}

export interface LibrarySummary {
  path: string;
  version: string;
  songs: number;
  videos: number;
  missing_files: number;
  unsupported: number;
  playlists: PlaylistSummary[];
  song_units: UnitLists;
  video_units: UnitLists;
}

export interface Selection {
  playlists: Pid[];
  artists: string[];
  albums: { album: string; artist: string }[];
  genres: string[];
}

export type KindTarget = "All" | { Selected: Selection };

export interface SyncTarget {
  songs: KindTarget;
  videos: KindTarget;
}

export interface ItunesSyncSettings {
  library: LibrarySummary | null;
  target: SyncTarget;
}

export interface DiffItem {
  pid: Pid;
  title: string;
  artist: string;
  kind: TrackKind;
  size: number;
}

export interface Diff {
  adds: DiffItem[];
  updates: DiffItem[];
  removes: DiffItem[];
  adopts: number;
  first_sync_for_ios: boolean;
  free_bytes: number | null;
  ios_version: string | null;
}

export interface SyncProgress {
  phase: "backup" | "copy" | "write" | "cleanup";
  done: number;
  total: number;
  current: string;
}

export interface SyncSkip {
  adds: Pid[];
  updates: Pid[];
  removes: Pid[];
}

export interface RunSummary {
  added: number;
  updated: number;
  removed: number;
  cancelled: boolean;
  backup_dir: string | null;
}

export interface LastSync {
  time: string;
  backup_dir: string;
  added: number;
  updated: number;
  removed: number;
}

/** in = arriving on the PC (upload / pull); out = leaving the PC (push). */
export type TransferDirection = "in" | "out";

export type TransferStatus = "active" | "done" | "failed" | "cancelled";

export interface Transfer {
  // Note: row key — the device path for pulls, the local source path for pushes (DESIGN.md "Transfers").
  path: string;
  file: string;
  root: string;
  direction: TransferDirection;
  status: TransferStatus;
  received: number;
  total: number;
  /** Final byte size, set when done. */
  size: number;
  error?: string;
  retry?: () => void;
  cancel?: () => void;
  batch?: number;
}
