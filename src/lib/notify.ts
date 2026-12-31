import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  isPermissionGranted,
  requestPermission,
  sendNotification,
} from "@tauri-apps/plugin-notification";

let granted: boolean | null = null;

export async function notifyIfUnfocused(body: string): Promise<void> {
  try {
    // Why: DESIGN.md mirrors transfer outcomes as OS notifications only while the window is unfocused; the in-app toast already covers the focused case.
    if (await getCurrentWindow().isFocused()) return;
    if (granted === null) {
      granted = await isPermissionGranted();
      if (!granted) granted = (await requestPermission()) === "granted";
    }
    if (!granted) return;
    sendNotification({ title: "lan-drop", body });
  } catch {
    // Why: notifications are best-effort; permission/plugin failures must never surface in the transfer flow (src/lib/notify.test.ts).
  }
}
