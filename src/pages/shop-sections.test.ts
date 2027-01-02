import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Component } from "svelte";
import type { Game, Installation, Kind, LibraryEntry } from "../lib/types";

vi.mock("../lib/api", () => ({
  onInstallProgress: vi.fn(async () => () => {}),
  onGameExited: vi.fn(async () => () => {}),
  onLibraryChanged: vi.fn(async () => () => {}),
  onAccountChanged: vi.fn(async () => () => {}),
  onQuitRequested: vi.fn(async () => () => {}),
  listAccounts: vi.fn(async () => []),
  getSettings: vi.fn(async () => ({ offlineMode: false, minimizeOnPlay: true })),
  accountStatus: vi.fn(async () => ({
    signedIn: true,
    username: "leo",
    memberSince: null,
    online: true,
    offlineMode: false,
    pending: 0,
  })),
  getCatalog: vi.fn(),
  getLibrary: vi.fn(),
  getInstalls: vi.fn(),
  getRunningGame: vi.fn(async () => null),
  getFriends: vi.fn(async () => ({ me: null, friends: [], incoming: [], outgoing: [] })),
  gamesAccess: vi.fn(async () => "none"),
  requestGamesAccess: vi.fn(async () => "requested"),
  errorText: (error: unknown) => String(error),
  UNSENT: "unsent",
  PAUSED: "paused",
  CANCELLED: "cancelled",
}));

import * as api from "../lib/api";

function item(id: string, name: string, kind: Kind): Game {
  return {
    id,
    kind,
    name,
    tagline: "",
    description: "",
    status: "available",
    version: "v1",
    sizeBytes: 10,
    tags: [],
    palette: ["#000", "#fff"],
    achievements: [],
    releaseNotes: [],
  };
}

const entry: LibraryEntry = {
  gameId: "tight-lines",
  addedAt: "2026-12-28T10:00:00Z",
  playtimeMinutes: 0,
  lastPlayedAt: null,
  unlocked: {},
};
const installed: Installation = {
  gameId: "nestclick",
  kind: "software",
  version: "v1",
  installedAt: "2026-12-28T10:00:00Z",
  exe: "nestclick.exe",
};

/** A fresh store that knows one game and one program. */
async function start({ library = [] as LibraryEntry[], installs = [] as Installation[] } = {}) {
  vi.resetModules();
  const { launcher } = await import("../lib/launcher.svelte");
  vi.mocked(api.getCatalog).mockResolvedValue({
    games: [item("tight-lines", "Tight Lines", "game")],
    software: [item("nestclick", "NestClick", "software")],
    offline: false,
    fetchedAt: null,
    error: null,
  });
  vi.mocked(api.getLibrary).mockResolvedValue(library);
  vi.mocked(api.getInstalls).mockResolvedValue(installs);
  await launcher.init();
  return launcher;
}

async function html<Props extends Record<string, unknown>>(
  load: () => Promise<{ default: Component<Props> }>,
  props: Props,
): Promise<string> {
  const { render } = await import("svelte/server");
  return render((await load()).default as Component<Record<string, unknown>>, { props }).body;
}

/** What a reader sees: the text without tags and comments. */
function text(body: string): string {
  return body
    .replace(/<!--.*?-->/gs, "")
    .replace(/<[^>]+>/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

describe("the shop's two areas", () => {
  beforeEach(() => vi.clearAllMocks());

  it("puts software first and games second", async () => {
    await start();
    const body = await html(() => import("./Shop.svelte"), { section: "software" });
    const labels = [...body.matchAll(/<button aria-pressed="(true|false)"[^>]*>(.*?)<\/button>/gs)];
    expect(labels.map(([, pressed, label]) => [text(label!), pressed])).toEqual([
      ["Software", "true"],
      ["Spiele", "false"],
    ]);
  });

  it("opens with software", async () => {
    await start();
    const seen = text(await html(() => import("./Shop.svelte"), {}));
    expect(seen).toContain("NestClick");
    expect(seen).not.toContain("Tight Lines");
  });

  it("shows nothing but coming soon and the button for games, whatever the list holds", async () => {
    await start();
    const seen = text(await html(() => import("./Shop.svelte"), { section: "game" }));
    expect(seen).toBe("Software Spiele Coming soon Request access");
  });

  it("says so once access was requested", async () => {
    const launcher = await start();
    await launcher.requestGamesAccess();
    const body = await html(() => import("./Shop.svelte"), { section: "game" });
    expect(text(body)).toBe("Software Spiele Coming soon Angefragt");
    expect(body).toMatch(/<button[^>]*\bdisabled\b[^>]*>(?:(?!<\/button>).)*Angefragt/s);
  });
});

describe("the library", () => {
  beforeEach(() => vi.clearAllMocks());

  it("lists software above the games and keeps games the player already has", async () => {
    await start({ library: [entry], installs: [installed] });
    const seen = text(await html(() => import("./Library.svelte"), {}));
    expect(seen.indexOf("Software · 1")).toBeGreaterThan(-1);
    expect(seen.indexOf("Alle Spiele · 1")).toBeGreaterThan(seen.indexOf("Software · 1"));
    expect(seen).toContain("Tight Lines");
  });

  it("opens with the first program", async () => {
    const launcher = await start({ library: [entry], installs: [installed] });
    launcher.navigate({ name: "library" });
    expect(launcher.route).toEqual({ name: "library", gameId: "nestclick" });
  });

  it("opens with the first game when no program is installed", async () => {
    const launcher = await start({ library: [entry] });
    launcher.navigate({ name: "library" });
    expect(launcher.route).toEqual({ name: "library", gameId: "tight-lines" });
  });

  it("does not promise a game while it is empty", async () => {
    await start();
    const seen = text(await html(() => import("./Library.svelte"), {}));
    expect(seen).toContain("Hol dir dein erstes Programm im Shop.");
  });
});
