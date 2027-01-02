import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Component } from "svelte";
import type { DownloadJob, DownloadState, Game, Installation, Kind, LibraryEntry } from "./types";

vi.mock("./api", () => ({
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
  getLibrary: vi.fn(async () => []),
  getInstalls: vi.fn(async () => []),
  getRunningGame: vi.fn(async () => null),
  getFriends: vi.fn(async () => ({ me: null, friends: [], incoming: [], outgoing: [] })),
  installGame: vi.fn(),
  uninstallGame: vi.fn(async () => {}),
  cancelInstall: vi.fn(async () => {}),
  launchSoftware: vi.fn(async () => {}),
  errorText: (error: unknown) => String(error),
  UNSENT: "unsent",
  PAUSED: "paused",
  CANCELLED: "cancelled",
}));

import * as api from "./api";

function item(id: string, name: string, kind: Kind, version = "v1"): Game {
  return {
    id,
    kind,
    name,
    tagline: "",
    description: "",
    status: "available",
    version,
    sizeBytes: 10,
    tags: [],
    palette: ["#000", "#fff"],
    achievements: [],
    releaseNotes: [],
  };
}

function installation(gameId: string, kind: Kind, version = "v1"): Installation {
  return { gameId, kind, version, installedAt: "2026-12-28T10:00:00Z", exe: `${gameId}.exe` };
}

const entry: LibraryEntry = {
  gameId: "spiel",
  addedAt: "2026-12-28T10:00:00Z",
  playtimeMinutes: 0,
  lastPlayedAt: null,
  unlocked: {},
};

/** A fresh store per test: "Spiel" is a game in the library, NestClick is software. */
async function start(installs: Installation[] = [], version = "v1") {
  vi.resetModules();
  const { launcher } = await import("./launcher.svelte");
  vi.mocked(api.getCatalog).mockResolvedValue({
    games: [item("spiel", "Spiel", "game")],
    software: [item("nestclick", "NestClick", "software", version)],
    offline: false,
    fetchedAt: null,
    error: null,
  });
  vi.mocked(api.getLibrary).mockResolvedValue([entry]);
  vi.mocked(api.getInstalls).mockResolvedValue(installs);
  await launcher.init();
  return launcher;
}

function job(state: DownloadState): DownloadJob {
  return {
    gameId: "nestclick",
    version: "v2",
    isUpdate: true,
    phase: "game",
    totalBytes: 10,
    doneBytes: 5,
    bytesPerSecond: 0,
    state,
    error: null,
    finishedAt: null,
  };
}

const running = { gameId: "spiel", startedAt: 0 };

describe("software in the store", () => {
  beforeEach(() => vi.clearAllMocks());

  it("keeps games and software apart, and finds both by id", async () => {
    const launcher = await start();
    expect(launcher.catalog.map((game) => game.id)).toEqual(["spiel"]);
    expect(launcher.software.map((game) => game.id)).toEqual(["nestclick"]);
    expect(launcher.game("spiel")?.name).toBe("Spiel");
    expect(launcher.game("nestclick")?.name).toBe("NestClick");
  });

  it("lists software as installed only when it is", async () => {
    expect((await start()).installedSoftware).toEqual([]);
    const launcher = await start([installation("spiel", "game"), installation("nestclick", "software")]);
    expect(launcher.installedSoftware.map((game) => game.id)).toEqual(["nestclick"]);
  });

  it("starts software while a game runs, and leaves that game alone", async () => {
    const launcher = await start([installation("nestclick", "software")]);
    launcher.running = { ...running };
    await launcher.startSoftware("nestclick");
    expect(api.launchSoftware).toHaveBeenCalledWith("nestclick");
    expect(launcher.running?.gameId).toBe("spiel");
    expect(launcher.notice).toBeNull();
  });

  it("says why software did not start", async () => {
    const launcher = await start([installation("nestclick", "software")]);
    vi.mocked(api.launchSoftware).mockRejectedValueOnce("Dein Virenschutz hat NestClick blockiert.");
    await launcher.startSoftware("nestclick");
    expect(launcher.notice?.text).toBe("Dein Virenschutz hat NestClick blockiert.");
  });

  it("installs software without a library entry", async () => {
    const launcher = await start();
    vi.mocked(api.installGame).mockResolvedValue(installation("nestclick", "software"));
    launcher.install("nestclick");
    await vi.waitFor(() => expect(launcher.installedSoftware).toHaveLength(1));
    expect(launcher.owns("nestclick")).toBe(false);
  });

  it("drops a waiting update when the program goes", async () => {
    const launcher = await start([installation("nestclick", "software")], "v2");
    launcher.downloads = [job("queued")];
    await launcher.uninstall("nestclick");
    expect(api.uninstallGame).toHaveBeenCalledWith("nestclick");
    expect(launcher.downloads).toEqual([]);
    expect(launcher.installedSoftware).toEqual([]);
  });

  it("does not uninstall what is loading right now", async () => {
    const launcher = await start([installation("nestclick", "software")], "v2");
    launcher.downloads = [job("downloading")];
    await launcher.uninstall("nestclick");
    expect(api.uninstallGame).not.toHaveBeenCalled();
    expect(launcher.notice?.text).toBe("Das lädt gerade. Brich es zuerst unter Downloads ab.");
  });

  it("asks for the current files after a failed install", async () => {
    const launcher = await start();
    await vi.waitFor(() => expect(api.getCatalog).toHaveBeenCalledTimes(2)); // cached, then fresh
    vi.mocked(api.installGame).mockRejectedValueOnce("Der Download ist beschädigt.");
    launcher.install("nestclick");
    await vi.waitFor(() => expect(api.getCatalog).toHaveBeenCalledTimes(3));
    expect(api.getCatalog).toHaveBeenLastCalledWith(true);
    expect(launcher.activeDownload("nestclick")?.state).toBe("failed");
  });
});

/** A component as the player sees it: its HTML and the text in it. */
async function show<Props extends Record<string, unknown>>(
  load: () => Promise<{ default: Component<Props> }>,
  props: Props,
) {
  // Both from the same fresh modules as the store.
  const { render } = await import("svelte/server");
  const html = render((await load()).default as Component<Record<string, unknown>>, { props }).body;
  const text = html.replace(/<!--[\s\S]*?-->|<[^>]+>/g, " ").replace(/\s+/g, " ").trim();
  return { html, text };
}

describe("the button for software", () => {
  const button = (launcher: Awaited<ReturnType<typeof start>>) =>
    show(() => import("../components/GameAction.svelte"), { game: launcher.software[0]! });

  it("offers to install, never to claim", async () => {
    expect((await button(await start())).text).toBe("Installieren");
  });

  it("starts, also while a game runs", async () => {
    const launcher = await start([installation("nestclick", "software")]);
    launcher.running = { ...running };
    const { html, text } = await button(launcher);
    expect(text).toBe("Starten");
    expect(html).not.toContain("disabled");
  });

  it("offers the new version and the old one", async () => {
    const { html, text } = await button(await start([installation("nestclick", "software")], "v2"));
    expect(text).toBe("Aktualisieren auf v2 Starten");
    expect(html).toContain("Mit Version v1 starten");
  });

  it("still starts while an update waits, loads or has failed", async () => {
    const launcher = await start([installation("nestclick", "software")], "v2");
    for (const state of ["queued", "downloading", "paused", "failed"] as const) {
      launcher.downloads = [job(state)];
      expect((await button(launcher)).text, state).toMatch(/Starten$/);
    }
    launcher.installs = [];
    expect((await button(launcher)).text).not.toContain("Starten");
  });

  it("still starts what is installed when the shop has no file for it", async () => {
    const launcher = await start([installation("nestclick", "software"), installation("spiel", "game")], "v2");
    launcher.software = launcher.software.map((item) => ({ ...item, status: "coming-soon" }));
    launcher.catalog = launcher.catalog.map((item) => ({ ...item, status: "coming-soon", version: "v2" }));
    expect((await button(launcher)).text).toBe("Starten");
    const game = () => show(() => import("../components/GameAction.svelte"), { game: launcher.catalog[0]! });
    expect((await game()).text).toBe("Spielen");
    launcher.installs = [];
    expect((await button(launcher)).text).toBe("Demnächst");
    expect((await game()).text).toBe("Demnächst");
  });
});

describe("software in the library", () => {
  const library = (gameId?: string) => show(() => import("../pages/Library.svelte"), { gameId });
  const nestclick = installation("nestclick", "software");

  it("has its own group above the games", async () => {
    await start([nestclick]);
    expect((await library()).text).toMatch(/Software · 1 NestClick Installiert .*Alle Spiele · 1/);
  });

  it("shows no group without installed software", async () => {
    await start();
    expect((await library()).text).not.toContain("Software");
  });

  it("is about the program, not about playing", async () => {
    await start([nestclick]);
    const { text } = await library("nestclick");
    expect(text).toContain("Über NestClick");
    expect(text).toContain("Deinstallieren");
    for (const word of ["Spielzeit", "Zuletzt gespielt", "Erfolge", "Godot", "In der Bibliothek seit"]) {
      expect(text).not.toContain(word);
    }
  });

  it("names Godot only for Godot games", async () => {
    await start([installation("spiel", "game")]);
    expect((await library("spiel")).text).not.toContain("Godot");
    await start([{ ...installation("spiel", "game"), exe: undefined, packFile: "a.pck", runtime: "4.7" }]);
    expect((await library("spiel")).text).toContain("Läuft mit Godot 4.7");
  });

  it("is empty only without games and software", async () => {
    const launcher = await start([nestclick]);
    launcher.library = [];
    expect((await library()).text).toContain("Über NestClick");
    launcher.installs = [];
    expect((await library()).text).toContain("Deine Bibliothek ist noch leer");
  });
});
