// The title bar menu without its looks: which entries there are, how the keys walk through them,
// and what the question before quitting says.
import type { QuitRequest } from "./types";

export type MenuAction = "switch" | "signout" | "offline" | "online" | "update" | "settings" | "quit";

export interface MenuEntry {
  action: MenuAction;
  label: string;
  /** Entries of different groups are separated by a line. */
  group: number;
}

export function menuEntries(state: { signedIn: boolean; offlineMode: boolean }): MenuEntry[] {
  const account: MenuEntry[] = [
    { action: "switch", label: "Account wechseln …", group: 1 },
    { action: "signout", label: "Abmelden …", group: 1 },
    state.offlineMode
      ? { action: "online", label: "Online gehen", group: 1 }
      : { action: "offline", label: "Offline gehen …", group: 1 },
  ];
  return [
    ...(state.signedIn ? account : []),
    { action: "update", label: "Nach Launcher-Updates suchen …", group: 2 },
    { action: "settings", label: "Einstellungen", group: 3 },
    { action: "quit", label: "Beenden", group: 4 },
  ];
}

/** The entry that gets the focus after `key`; `null` for keys that do not move it. */
export function nextIndex(current: number, key: string, count: number): number | null {
  if (count === 0) return null;
  switch (key) {
    case "ArrowDown":
      return (current + 1) % count;
    case "ArrowUp":
      return current <= 0 ? count - 1 : current - 1;
    case "Home":
      return 0;
    case "End":
      return count - 1;
    default:
      return null;
  }
}

export function quitText(request: QuitRequest): string {
  const parts: string[] = [];
  if (request.game) {
    parts.push(
      `${request.game} läuft noch. Wenn du den Launcher jetzt beendest, läuft das Spiel weiter, aber diese Spielzeit wird nicht gezählt.`,
    );
  }
  if (request.downloading) parts.push("Ein Download läuft noch und bricht ab.");
  return parts.join(" ");
}
