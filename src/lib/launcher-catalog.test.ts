import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CatalogView, Game, Kind } from "./types";

vi.mock("./api", () => ({
  onInstallProgress: vi.fn(async () => () => {}),
  onGameExited: vi.fn(async () => () => {}),
  onLibraryChanged: vi.fn(async () => () => {}),
  onAccountChanged: vi.fn(async () => () => {}),
  onQuitRequested: vi.fn(async () => () => {}),
  listAccounts: vi.fn(async () => []),
  getSettings: vi.fn(async () => ({ offlineMode: false, minimizeOnPlay: true })),
  accountStatus: vi.fn(async () => ({
    signedIn: false,
    username: null,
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
  errorText: (error: unknown) => String(error),
  UNSENT: "unsent",
  PAUSED: "paused",
  CANCELLED: "cancelled",
}));

import * as api from "./api";

const getCatalog = vi.mocked(api.getCatalog);

function item(id: string, kind: Kind): Game {
  return {
    id,
    kind,
    name: id,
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

function list(...software: string[]): CatalogView {
  return {
    games: [item("spiel", "game")],
    software: software.map((id) => item(id, "software")),
    offline: false,
    fetchedAt: null,
    error: null,
  };
}

/** A fresh launcher whose list holds NestClick, started and past its first refresh. */
async function start() {
  vi.resetModules();
  const module = await import("./launcher.svelte");
  getCatalog.mockResolvedValue(list("nestclick"));
  await module.launcher.init();
  await vi.advanceTimersByTimeAsync(0);
  return module;
}

const refreshes = () => getCatalog.mock.calls.filter(([refresh]) => refresh).length;

describe("the shop of an open launcher", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    getCatalog.mockReset();
  });
  afterEach(() => vi.useRealTimers());

  it("shows the kept list first and asks for a fresh one right after the start", async () => {
    await start();
    expect(getCatalog.mock.calls).toEqual([[false], [true]]);
  });

  it("shows a new entry of the list without a restart", async () => {
    const { launcher, CATALOG_POLL_MS } = await start();
    getCatalog.mockResolvedValue(list("nestclick", "werkzeug"));

    await vi.advanceTimersByTimeAsync(CATALOG_POLL_MS - 1);
    expect(refreshes()).toBe(1);
    expect(launcher.software.map((game) => game.id)).toEqual(["nestclick"]);

    await vi.advanceTimersByTimeAsync(1);
    expect(refreshes()).toBe(2);
    expect(launcher.software.map((game) => game.id)).toEqual(["nestclick", "werkzeug"]);
  });

  it("keeps the shop when a refresh fails, and asks again the next time", async () => {
    const { launcher, CATALOG_POLL_MS } = await start();
    getCatalog.mockRejectedValueOnce(new Error("offline"));
    await vi.advanceTimersByTimeAsync(CATALOG_POLL_MS);
    expect(launcher.software.map((game) => game.id)).toEqual(["nestclick"]);
    expect(launcher.catalogOffline).toBe(true);

    getCatalog.mockResolvedValue(list("nestclick", "werkzeug"));
    await vi.advanceTimersByTimeAsync(CATALOG_POLL_MS);
    expect(refreshes()).toBe(3);
    expect(launcher.software.map((game) => game.id)).toEqual(["nestclick", "werkzeug"]);
    expect(launcher.catalogOffline).toBe(false);
  });
});
