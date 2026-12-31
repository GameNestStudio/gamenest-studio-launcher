import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AccountStatus, FriendsOverview } from "./types";

vi.mock("./api", () => ({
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
  getFriends: vi.fn(),
  errorText: (error: unknown) => String(error),
  UNSENT: "unsent",
  PAUSED: "paused",
  CANCELLED: "cancelled",
}));

import * as api from "./api";

const signedIn: AccountStatus = {
  signedIn: true, username: "leo",
  memberSince: null,
  online: true,
  offlineMode: false,
  pending: 0,
};
const signedOut: AccountStatus = {
  signedIn: false, username: null,
  memberSince: null,
  online: true,
  offlineMode: false,
  pending: 0,
};

function overview(name: string): FriendsOverview {
  const me = { userId: "u1", username: "leo", avatarVersion: null };
  return { me, friends: [{ userId: "u2", username: name, avatarVersion: null }], incoming: [], outgoing: [] };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const getFriends = vi.mocked(api.getFriends);

/** A fresh store per test; returns it together with the account-changed callback it registered. */
async function start(status: AccountStatus) {
  vi.resetModules();
  const { launcher } = await import("./launcher.svelte");
  vi.mocked(api.accountStatus).mockResolvedValue(status);
  await launcher.init();
  const [[onAccount]] = vi.mocked(api.onAccountChanged).mock.calls.slice(-1) as unknown as [
    [(status: AccountStatus) => void],
  ];
  return { launcher, onAccount };
}

describe("launcher friends wiring", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    getFriends.mockReset();
    vi.mocked(api.onAccountChanged).mockClear();
  });
  afterEach(() => vi.useRealTimers());

  it("asks for friends once when signed in at start", async () => {
    getFriends.mockResolvedValue(overview("anna"));
    const { launcher } = await start(signedIn);
    await vi.advanceTimersByTimeAsync(0);
    expect(getFriends).toHaveBeenCalledTimes(1);
    expect(launcher.friends?.friends[0]?.username).toBe("anna");
    expect(launcher.friendsOffline).toBe(false);
  });

  it("marks friends offline on failure without a notice", async () => {
    getFriends.mockRejectedValue(new Error("down"));
    const { launcher } = await start(signedIn);
    await vi.advanceTimersByTimeAsync(0);
    expect(launcher.friendsOffline).toBe(true);
    expect(launcher.notice).toBeNull();
  });

  it("drops an answer that arrives after sign-out", async () => {
    const pending = deferred<FriendsOverview>();
    getFriends.mockReturnValue(pending.promise);
    const { launcher, onAccount } = await start(signedIn);
    launcher.friendsOpen = true;

    onAccount(signedOut);
    pending.resolve(overview("anna"));
    await vi.advanceTimersByTimeAsync(0);

    expect(launcher.friends).toBeNull();
    expect(launcher.friendsOpen).toBe(false);
  });

  it("stops polling after sign-out", async () => {
    getFriends.mockResolvedValue(overview("anna"));
    const { onAccount } = await start(signedIn);
    await vi.advanceTimersByTimeAsync(0);
    expect(getFriends).toHaveBeenCalledTimes(1);

    onAccount(signedOut);
    await vi.advanceTimersByTimeAsync(240_000);
    expect(getFriends).toHaveBeenCalledTimes(1);
  });

  it("applies only the newest of two overlapping calls", async () => {
    const first = deferred<FriendsOverview>();
    const second = deferred<FriendsOverview>();
    getFriends.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
    const { launcher } = await start(signedIn); // call 1 (poller start)
    const again = launcher.refreshFriends(); // call 2

    second.resolve(overview("newer"));
    await again;
    first.resolve(overview("older"));
    await vi.advanceTimersByTimeAsync(0);

    expect(launcher.friends?.friends[0]?.username).toBe("newer");
  });

  it("an older failure does not mark offline over a newer answer", async () => {
    const first = deferred<FriendsOverview>();
    const second = deferred<FriendsOverview>();
    getFriends.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
    const { launcher } = await start(signedIn);
    const again = launcher.refreshFriends();

    second.resolve(overview("newer"));
    await again;
    first.reject(new Error("late"));
    await vi.advanceTimersByTimeAsync(0);

    expect(launcher.friendsOffline).toBe(false);
  });

  it("friendActionDone bumps socialTick, the poll does not", async () => {
    getFriends.mockResolvedValue(overview("anna"));
    const { launcher } = await start(signedIn);
    await vi.advanceTimersByTimeAsync(120_000);
    expect(launcher.socialTick).toBe(0);
    launcher.friendActionDone();
    expect(launcher.socialTick).toBe(1);
  });

  it("navigating closes the sidebar, and the sidebar does not open over the edit dialog", async () => {
    getFriends.mockResolvedValue(overview("anna"));
    const { launcher } = await start(signedIn);
    launcher.openFriends();
    expect(launcher.friendsOpen).toBe(true);
    launcher.navigate({ name: "shop" });
    expect(launcher.friendsOpen).toBe(false);

    launcher.editingProfile = true;
    launcher.openFriends();
    expect(launcher.friendsOpen).toBe(false);
  });
});
