// The main window waits here until the launcher has checked for an update of itself
// (src-tauri/src/self_update). During an update this never resolves: the installer replaces
// the launcher, and the main window never appears. In a plain browser (vite dev) it is done at once.
import { invoke } from "@tauri-apps/api/core";
import { inTauri } from "./window";

export async function waitForStartup(): Promise<void> {
  if (!inTauri) return;
  await invoke("wait_for_startup");
}
