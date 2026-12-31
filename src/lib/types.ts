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
}

export interface UsbApp {
  bundle_id: string;
  name: string;
}

/** null = app grid (initial view); media = media partition; app = app Documents. */
export type Scope = null | { type: "media" } | { type: "app"; id: string; name: string };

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
