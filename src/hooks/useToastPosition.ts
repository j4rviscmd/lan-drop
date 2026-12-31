import { useState } from "react";
import type { ToastPosition } from "react-toastify";

export const TOAST_POSITIONS = [
  "top-left",
  "top-center",
  "top-right",
  "bottom-left",
  "bottom-center",
  "bottom-right",
] as const satisfies readonly ToastPosition[];

const KEY = "toast-position";

function read(): ToastPosition {
  const stored = localStorage.getItem(KEY);
  // Why: bottom-right matches the pre-migration Toaster default (App.tsx before react-toastify).
  return TOAST_POSITIONS.find((p) => p === stored) ?? "bottom-right";
}

export function useToastPosition() {
  const [position, setPosition] = useState<ToastPosition>(read);
  function change(p: ToastPosition) {
    localStorage.setItem(KEY, p);
    setPosition(p);
  }
  return [position, change] as const;
}
