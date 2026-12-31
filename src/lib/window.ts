// Window controls for the custom title bar. In a plain browser (vite dev) they do nothing.
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

export const inTauri = isTauri();

export async function showWindow(): Promise<void> {
  if (!inTauri) return;
  const win = getCurrentWindow();
  await win.show();
  await win.setFocus();
}

export async function minimizeWindow(): Promise<void> {
  if (inTauri) await getCurrentWindow().minimize();
}

export async function toggleMaximizeWindow(): Promise<void> {
  if (inTauri) await getCurrentWindow().toggleMaximize();
}

export async function closeWindow(): Promise<void> {
  if (inTauri) await getCurrentWindow().close();
}

export async function isWindowMaximized(): Promise<boolean> {
  return inTauri ? getCurrentWindow().isMaximized() : false;
}

export async function onWindowResized(callback: () => void): Promise<() => void> {
  if (!inTauri) return () => {};
  return getCurrentWindow().onResized(callback);
}
