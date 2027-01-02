import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AccountStatus, GamesAccess } from "./types";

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
  getFriends: vi.fn(async () => ({ me: null, friends: [], incoming: [], outgoing: [] })),
  gamesAccess: vi.fn(),
  requestGamesAccess: vi.fn(),
  errorText: (error: unknown) => String(error),
  UNSENT: "unsent",
  PAUSED: "paused",
  CANCELLED: "cancelled",
}));

import * as api from "./api";

const ask = vi.mocked(api.gamesAccess);
const request = vi.mocked(api.requestGamesAccess);

function signedIn(username: string, offlineMode = false): AccountStatus {
  return { signedIn: true, username, memberSince: null, online: true, offlineMode, pending: 0 };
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

async function start(status = signedIn("leo")) {
  vi.resetModules();
  const { launcher } = await import("./launcher.svelte");
  vi.mocked(api.accountStatus).mockResolvedValue(status);
  await launcher.init();
  const [[onAccount]] = vi.mocked(api.onAccountChanged).mock.calls.slice(-1) as unknown as [
    [(status: AccountStatus) => void],
  ];
  return { launcher, onAccount };
}

describe("access to the games", () => {
  beforeEach(() => {
    ask.mockReset();
    request.mockReset();
  });

  it("knows nothing until asked, then what the server says", async () => {
    ask.mockResolvedValue("requested");
    const { launcher } = await start();
    expect(launcher.gamesAccess).toBeNull();

    await launcher.loadGamesAccess();

    expect(launcher.gamesAccess).toBe("requested");
  });

  it("stays quiet when the state cannot be loaded", async () => {
    ask.mockRejectedValue("Keine Verbindung zum GameNest-Server.");
    const { launcher } = await start();

    await launcher.loadGamesAccess();

    expect(launcher.gamesAccess).toBeNull();
    expect(launcher.notice).toBeNull();
  });

  it("asks nothing in offline mode", async () => {
    const { launcher } = await start(signedIn("leo", true));

    await launcher.loadGamesAccess();

    expect(ask).not.toHaveBeenCalled();
  });

  it("remembers a request", async () => {
    request.mockResolvedValue("requested");
    const { launcher } = await start();

    await launcher.requestGamesAccess();

    expect(launcher.gamesAccess).toBe("requested");
    expect(launcher.requestingAccess).toBe(false);
  });

  it("sends one request for a double click", async () => {
    const answer = deferred<GamesAccess>();
    request.mockReturnValue(answer.promise);
    const { launcher } = await start();

    const first = launcher.requestGamesAccess();
    const second = launcher.requestGamesAccess();
    expect(launcher.requestingAccess).toBe(true);
    answer.resolve("requested");
    await Promise.all([first, second]);

    expect(request).toHaveBeenCalledTimes(1);
  });

  it("says why a request failed and lets the player try again", async () => {
    request.mockRejectedValueOnce("Keine Verbindung zum GameNest-Server.").mockResolvedValueOnce("requested");
    const { launcher } = await start();

    await launcher.requestGamesAccess();
    expect(launcher.notice?.text).toBe("Keine Verbindung zum GameNest-Server.");
    expect(launcher.gamesAccess).toBeNull();

    await launcher.requestGamesAccess();
    expect(launcher.gamesAccess).toBe("requested");
    expect(launcher.notice).toBeNull();
  });

  it("keeps the request when the older question is answered late", async () => {
    const late = deferred<GamesAccess>();
    ask.mockReturnValue(late.promise);
    request.mockResolvedValue("requested");
    const { launcher } = await start();

    const loading = launcher.loadGamesAccess();
    await launcher.requestGamesAccess();
    late.resolve("none");
    await loading;

    expect(launcher.gamesAccess).toBe("requested");
  });

  it("starts over for another account and drops the old one's answer", async () => {
    const late = deferred<GamesAccess>();
    request.mockReturnValueOnce(late.promise).mockResolvedValueOnce("requested");
    const { launcher, onAccount } = await start();

    const old = launcher.requestGamesAccess();
    onAccount(signedIn("kim"));
    expect(launcher.requestingAccess).toBe(false);
    late.resolve("requested");
    await old;
    expect(launcher.gamesAccess).toBeNull();

    await launcher.requestGamesAccess();
    expect(launcher.gamesAccess).toBe("requested");
    onAccount(signedIn("leo"));
    expect(launcher.gamesAccess).toBeNull();
  });
});
