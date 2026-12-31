import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Component } from "svelte";
import type { Game, Installation } from "../lib/types";

vi.mock("../lib/api", () => ({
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
  getInstalls: vi.fn(),
  getRunningGame: vi.fn(async () => null),
  getFriends: vi.fn(async () => ({ me: null, friends: [], incoming: [], outgoing: [] })),
  // Never answers: every tile with a logo stays the dark tile, which is enough to see where it sits.
  getItemIcon: vi.fn(() => new Promise(() => {})),
  errorText: (error: unknown) => String(error),
  UNSENT: "unsent",
  PAUSED: "paused",
  CANCELLED: "cancelled",
}));

import * as api from "../lib/api";

const nestclick: Game = {
  id: "nestclick",
  kind: "software",
  name: "NestClick",
  tagline: "",
  description: "",
  status: "available",
  version: "v1",
  sizeBytes: 10,
  tags: [],
  palette: ["#d81f2f", "#ff918b"],
  achievements: [],
  releaseNotes: [],
  icon: "https://a.test/i.png",
};

const installed: Installation = {
  gameId: "nestclick",
  kind: "software",
  version: "v1",
  installedAt: "2026-12-28T10:00:00Z",
  exe: "nestclick.exe",
};

/** The logo tiles of a page: one entry per tile, true where it is the banner kind. */
async function tiles<Props extends Record<string, unknown>>(
  load: () => Promise<{ default: Component<Props> }>,
  props: Props,
): Promise<boolean[]> {
  vi.resetModules();
  const { launcher } = await import("../lib/launcher.svelte");
  vi.mocked(api.getCatalog).mockResolvedValue({ games: [], software: [nestclick], offline: false, fetchedAt: null, error: null });
  vi.mocked(api.getInstalls).mockResolvedValue([installed]);
  await launcher.init();
  const { render } = await import("svelte/server");
  const html = render((await load()).default as Component<Record<string, unknown>>, { props }).body;
  return [...html.matchAll(/class="(logo[^"]*)"/g)].map(([, classes]) => classes!.split(" ").includes("wide"));
}

describe("where a logo sits", () => {
  beforeEach(() => vi.clearAllMocks());

  it("at the side in the shop's banner, in the middle of its card", async () => {
    expect(await tiles(() => import("./Shop.svelte"), { section: "software" })).toEqual([true, false]);
  });

  it("at the side in the banner of the product page", async () => {
    expect(await tiles(() => import("./ShopGame.svelte"), { gameId: "nestclick", kind: "software" })).toEqual([true]);
  });

  it("in the middle of the library's list, at the side in its banner", async () => {
    expect(await tiles(() => import("./Library.svelte"), { gameId: "nestclick" })).toEqual([false, true]);
  });
});
