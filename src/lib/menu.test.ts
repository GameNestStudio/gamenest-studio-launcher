import { describe, expect, it } from "vitest";
import { menuEntries, nextIndex, quitText } from "./menu";

const rows = (state: { signedIn: boolean; offlineMode: boolean }) =>
  menuEntries(state).map((entry) => [entry.group, entry.action, entry.label]);

const lower = [
  [2, "update", "Nach Launcher-Updates suchen …"],
  [3, "settings", "Einstellungen"],
  [4, "quit", "Beenden"],
];

describe("menuEntries", () => {
  it("offers everything when signed in and online", () => {
    expect(rows({ signedIn: true, offlineMode: false })).toEqual([
      [1, "switch", "Account wechseln …"],
      [1, "signout", "Abmelden …"],
      [1, "offline", "Offline gehen …"],
      ...lower,
    ]);
  });

  it("offers to go online, without a question, while offline", () => {
    expect(rows({ signedIn: true, offlineMode: true })).toEqual([
      [1, "switch", "Account wechseln …"],
      [1, "signout", "Abmelden …"],
      [1, "online", "Online gehen"],
      ...lower,
    ]);
  });

  it("leaves out the account group when signed out", () => {
    expect(rows({ signedIn: false, offlineMode: false })).toEqual(lower);
    expect(rows({ signedIn: false, offlineMode: true })).toEqual(lower);
  });
});

describe("nextIndex", () => {
  it("walks down and up and wraps at both ends", () => {
    expect(nextIndex(0, "ArrowDown", 3)).toBe(1);
    expect(nextIndex(2, "ArrowDown", 3)).toBe(0);
    expect(nextIndex(2, "ArrowUp", 3)).toBe(1);
    expect(nextIndex(0, "ArrowUp", 3)).toBe(2);
  });

  it("starts at the first or the last entry when none has the focus", () => {
    expect(nextIndex(-1, "ArrowDown", 3)).toBe(0);
    expect(nextIndex(-1, "ArrowUp", 3)).toBe(2);
  });

  it("jumps with Home and End and ignores other keys", () => {
    expect(nextIndex(1, "Home", 3)).toBe(0);
    expect(nextIndex(1, "End", 3)).toBe(2);
    for (const key of ["Enter", "Escape", "Tab", " ", "a"]) expect(nextIndex(1, key, 3)).toBeNull();
  });

  it("has nowhere to go without entries", () => {
    for (const key of ["ArrowDown", "ArrowUp", "Home", "End"]) expect(nextIndex(-1, key, 0)).toBeNull();
  });
});

describe("quitText", () => {
  const game =
    "Twisty Turvy läuft noch. Wenn du den Launcher jetzt beendest, läuft das Spiel weiter, aber diese Spielzeit wird nicht gezählt.";
  const download = "Ein Download läuft noch und bricht ab.";

  it("names the running game", () => {
    expect(quitText({ game: "Twisty Turvy", downloading: false })).toBe(game);
  });

  it("warns about a running download", () => {
    expect(quitText({ game: null, downloading: true })).toBe(download);
  });

  it("says both, the game first", () => {
    expect(quitText({ game: "Twisty Turvy", downloading: true })).toBe(`${game} ${download}`);
  });
});
