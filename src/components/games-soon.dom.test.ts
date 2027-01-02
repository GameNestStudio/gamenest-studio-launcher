import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushSync, mount, unmount } from "svelte";
import type { AccountStatus } from "../lib/types";

vi.mock("../lib/api", () => ({
  onInstallProgress: vi.fn(async () => () => {}),
  onGameExited: vi.fn(async () => () => {}),
  onLibraryChanged: vi.fn(async () => () => {}),
  onAccountChanged: vi.fn(async () => () => {}),
  onQuitRequested: vi.fn(async () => () => {}),
  listAccounts: vi.fn(async () => []),
  getSettings: vi.fn(async () => ({ offlineMode: false, minimizeOnPlay: true })),
  accountStatus: vi.fn(),
  getCatalog: vi.fn(async () => ({ games: [], software: [], offline: false })),
  getLibrary: vi.fn(async () => []),
  getInstalls: vi.fn(async () => []),
  getRunningGame: vi.fn(async () => null),
  getFriends: vi.fn(async () => ({ me: null, friends: [], incoming: [], outgoing: [] })),
  gamesAccess: vi.fn(),
  requestGamesAccess: vi.fn(),
  errorText: (error: unknown) => String(error),
  UNSENT: "unsent",
  PAUSED: "paused",
  CANCELLED: "cancelled",
}));

import * as api from "../lib/api";
import { launcher } from "../lib/launcher.svelte";
import GamesSoon from "./GamesSoon.svelte";

const ask = vi.mocked(api.gamesAccess);
const request = vi.mocked(api.requestGamesAccess);

function signedIn(username: string): AccountStatus {
  return { signedIn: true, username, memberSince: null, online: true, offlineMode: false, pending: 0 };
}

let page: ReturnType<typeof mount>;
let player = 0;

/** Opens the area for an account this run has not seen, so nothing is known about it yet. */
async function open(): Promise<(status: AccountStatus) => void> {
  vi.mocked(api.accountStatus).mockResolvedValue(signedIn(`spieler${++player}`));
  await launcher.init();
  page = mount(GamesSoon, { target: document.body });
  flushSync();
  return vi.mocked(api.onAccountChanged).mock.calls.at(-1)![0] as (status: AccountStatus) => void;
}

const button = () => document.querySelector("button")!;

describe("the games area in the window", () => {
  beforeEach(() => {
    ask.mockReset();
    request.mockReset();
  });
  afterEach(() => unmount(page));

  it("shows an earlier request without a click", async () => {
    ask.mockResolvedValue("requested");
    await open();

    await vi.waitFor(() => expect(button().textContent).toContain("Angefragt"));
    expect(button().disabled).toBe(true);
    expect(ask).toHaveBeenCalledTimes(1);
  });

  it("sends one request and then looks done, not clickable", async () => {
    ask.mockResolvedValue("none");
    let answer!: (access: "requested") => void;
    request.mockReturnValue(new Promise((resolve) => (answer = resolve)));
    await open();
    expect(button().classList).toContain("btn-primary");

    button().click();
    flushSync();
    expect(button().disabled).toBe(true);
    button().click();
    answer("requested");

    await vi.waitFor(() => expect(button().textContent).toContain("Angefragt"));
    expect(request).toHaveBeenCalledTimes(1);
    expect(button().classList).not.toContain("btn-primary");
  });

  it("asks again for another account", async () => {
    ask.mockResolvedValueOnce("requested").mockResolvedValueOnce("none");
    const onAccount = await open();
    await vi.waitFor(() => expect(button().textContent).toContain("Angefragt"));

    onAccount(signedIn("kim"));

    await vi.waitFor(() => expect(ask).toHaveBeenCalledTimes(2));
    await vi.waitFor(() => expect(button().textContent).toContain("Request access"));
    expect(button().disabled).toBe(false);
  });
});
