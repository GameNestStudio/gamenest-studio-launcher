import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AccountStatus, FriendsOverview, KnownAccount, LibraryEntry, QuitRequest } from "./types";

vi.mock("./api", () => ({
  onInstallProgress: vi.fn(async () => () => {}),
  onGameExited: vi.fn(async () => () => {}),
  onLibraryChanged: vi.fn(async () => () => {}),
  onAccountChanged: vi.fn(async () => () => {}),
  onQuitRequested: vi.fn(async () => () => {}),
  accountStatus: vi.fn(),
  getCatalog: vi.fn(async () => ({ games: [], software: [], offline: false })),
  getLibrary: vi.fn(async () => []),
  getInstalls: vi.fn(async () => []),
  getRunningGame: vi.fn(async () => null),
  getFriends: vi.fn(),
  login: vi.fn(),
  logout: vi.fn(),
  listAccounts: vi.fn(async () => []),
  switchAccount: vi.fn(),
  forgetAccount: vi.fn(),
  setOfflineMode: vi.fn(),
  getSettings: vi.fn(async () => ({ offlineMode: false, minimizeOnPlay: true })),
  setMinimizeOnPlay: vi.fn(async () => {}),
  quitLauncher: vi.fn(async () => {}),
  errorText: (error: unknown) => String(error),
  UNSENT: "UNSENT",
  SIGN_IN_AGAIN: "SIGN_IN_AGAIN",
  PAUSED: "PAUSED",
  CANCELLED: "CANCELLED",
}));
vi.mock("./window", () => ({ closeWindow: vi.fn(async () => {}) }));

import * as api from "./api";
import { closeWindow } from "./window";

function status(username: string | null, offlineMode = false): AccountStatus {
  return { signedIn: username !== null, username, memberSince: null, online: true, offlineMode, pending: 0 };
}

function known(userId: string, username: string | null, active = false): KnownAccount {
  return { userId, email: `${userId}@example.test`, username, active, canSwitch: true, pending: 0 };
}

function entry(gameId: string): LibraryEntry {
  return { gameId, addedAt: "", playtimeMinutes: 0, lastPlayedAt: null, unlocked: {} };
}

function overview(name: string): FriendsOverview {
  const me = { userId: "u1", username: "leo", avatarVersion: null };
  return { me, friends: [{ userId: "u9", username: name, avatarVersion: null }], incoming: [], outgoing: [] };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => (resolve = res));
  return { promise, resolve };
}

const getFriends = vi.mocked(api.getFriends);
const getLibrary = vi.mocked(api.getLibrary);
const listAccounts = vi.mocked(api.listAccounts);
const switchAccount = vi.mocked(api.switchAccount);

type Store = (typeof import("./launcher.svelte"))["launcher"];

/** A fresh store per test, with the callbacks it registered. */
async function start(first: AccountStatus) {
  vi.resetModules();
  const { launcher } = await import("./launcher.svelte");
  vi.mocked(api.accountStatus).mockResolvedValue(first);
  await launcher.init();
  await vi.advanceTimersByTimeAsync(0);
  const onAccount = vi.mocked(api.onAccountChanged).mock.calls.at(-1)![0];
  const onQuit = vi.mocked(api.onQuitRequested).mock.calls.at(-1)![0];
  return { launcher, onAccount, onQuit };
}

describe("accounts, offline mode and quit in the store", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.clearAllMocks();
    getFriends.mockResolvedValue(overview("anna"));
    getLibrary.mockResolvedValue([]);
    listAccounts.mockResolvedValue([known("u1", "leo", true), known("u2", "kim")]);
  });
  afterEach(() => vi.useRealTimers());

  it("loads accounts and settings at the start", async () => {
    const { launcher } = await start(status("leo"));
    expect(launcher.accounts.map((account) => account.userId)).toEqual(["u1", "u2"]);
    expect(launcher.settings).toEqual({ offlineMode: false, minimizeOnPlay: true });
  });

  it("a switch to an expired account opens the sign-in with its e-mail", async () => {
    switchAccount.mockRejectedValue("SIGN_IN_AGAIN");
    const { launcher } = await start(status("leo"));
    launcher.openDialog("switch");

    expect(await launcher.switchAccount("u2")).toBeNull();

    expect(launcher.signInPrompt).toEqual({
      email: "u2@example.test",
      reason: "Die Anmeldung von kim ist abgelaufen. Bitte gib dein Passwort ein.",
    });
    expect(launcher.dialog).toBeNull();
    expect(launcher.account?.username).toBe("leo");
  });

  it("names an account without a username by its e-mail", async () => {
    listAccounts.mockResolvedValue([known("u1", "leo", true), known("u3", null)]);
    switchAccount.mockRejectedValue("SIGN_IN_AGAIN");
    const { launcher } = await start(status("leo"));

    await launcher.switchAccount("u3");

    expect(launcher.signInPrompt?.reason).toBe(
      "Die Anmeldung von u3@example.test ist abgelaufen. Bitte gib dein Passwort ein.",
    );
  });

  it("any other switch error comes back as its text", async () => {
    switchAccount.mockRejectedValue("Beende zuerst das laufende Spiel.");
    const { launcher } = await start(status("leo"));
    launcher.openDialog("switch");

    expect(await launcher.switchAccount("u2")).toBe("Beende zuerst das laufende Spiel.");
    expect(launcher.signInPrompt).toBeNull();
    expect(launcher.dialog).toBe("switch");
  });

  it("a successful switch drops the old friends and shows the library", async () => {
    getLibrary.mockResolvedValue([entry("alt")]);
    const { launcher } = await start(status("leo"));
    expect(launcher.friends?.friends[0]?.username).toBe("anna");
    launcher.navigate({ name: "library", gameId: "alt" });
    launcher.navigate({ name: "profile" });
    launcher.openFriends();
    launcher.openDialog("switch");
    getLibrary.mockResolvedValue([entry("neu")]);
    const late = deferred<FriendsOverview>();
    getFriends.mockReturnValue(late.promise);
    listAccounts.mockClear();
    switchAccount.mockResolvedValue(status("kim"));

    expect(await launcher.switchAccount("u2")).toBeNull();

    expect(switchAccount).toHaveBeenCalledWith("u2");
    expect(launcher.account?.username).toBe("kim");
    expect(launcher.friends).toBeNull();
    expect(launcher.friendsOpen).toBe(false);
    expect(launcher.dialog).toBeNull();
    expect(launcher.library).toEqual([entry("neu")]);
    expect(launcher.route).toEqual({ name: "library" });
    expect(listAccounts).toHaveBeenCalled();
  });

  it("a switch to an account with an empty library shows the shop", async () => {
    getLibrary.mockResolvedValue([entry("alt")]);
    const { launcher } = await start(status("leo"));
    getLibrary.mockResolvedValue([]);
    switchAccount.mockResolvedValue(status("kim"));

    await launcher.switchAccount("u2");

    expect(launcher.route).toEqual({ name: "shop" });
  });

  it("a switch is taken over even when the status looks the same", async () => {
    getLibrary.mockResolvedValue([entry("alt")]);
    const { launcher } = await start({ ...status("x"), username: null });
    launcher.navigate({ name: "downloads" });
    getFriends.mockReturnValue(new Promise(() => {}));
    getLibrary.mockResolvedValue([entry("neu")]);
    switchAccount.mockResolvedValue({ ...status("x"), username: null });

    await launcher.switchAccount("u2");

    expect(launcher.friends).toBeNull();
    expect(launcher.library).toEqual([entry("neu")]);
    expect(launcher.route).toEqual({ name: "library" });
  });

  it("an account change reported by Rust does the same", async () => {
    const { launcher, onAccount } = await start(status("leo"));
    launcher.addAccount();
    listAccounts.mockClear();
    getLibrary.mockResolvedValue([entry("neu")]);

    onAccount(status("kim"));
    await vi.advanceTimersByTimeAsync(0);

    expect(launcher.signInPrompt).toBeNull();
    expect(launcher.route).toEqual({ name: "library" });
    expect(listAccounts).toHaveBeenCalled();
  });

  // Rust reports the new account while its command still syncs; the answer comes later.
  it.each([
    ["switch", (launcher: Store) => launcher.switchAccount("u2"), switchAccount],
    ["login", (launcher: Store) => launcher.login("kim@example.test", "test"), vi.mocked(api.login)],
  ])("a late %s answer leaves alone what the player did since the event", async (_, act, command) => {
    const answer = deferred<AccountStatus>();
    command.mockReturnValue(answer.promise);
    const { launcher, onAccount } = await start(status("leo"));
    const done = act(launcher);

    onAccount(status("kim"));
    await vi.advanceTimersByTimeAsync(0);
    launcher.navigate({ name: "downloads" });
    launcher.openFriends();
    launcher.addAccount();
    launcher.openDialog("update");
    await vi.advanceTimersByTimeAsync(0);
    getFriends.mockClear();

    answer.resolve(status("kim"));
    expect(await done).toBeNull();
    await vi.advanceTimersByTimeAsync(0);

    expect(launcher.route).toEqual({ name: "downloads" });
    expect(launcher.signInPrompt).not.toBeNull();
    expect(launcher.dialog).toBe("update");
    expect(launcher.friendsOpen).toBe(true);
    expect(launcher.friends).not.toBeNull();
    expect(getFriends).not.toHaveBeenCalled();
  });

  it("a name that only arrives later leaves the page and the prompt alone", async () => {
    const { launcher, onAccount } = await start({ ...status("x"), username: null });
    launcher.navigate({ name: "downloads" });
    launcher.addAccount();

    onAccount(status("leo"));
    await vi.advanceTimersByTimeAsync(0);

    expect(launcher.route).toEqual({ name: "downloads" });
    expect(launcher.signInPrompt).not.toBeNull();
  });

  it("signing in clears the prompt and shows the new account", async () => {
    vi.mocked(api.login).mockResolvedValue(status("kim"));
    const { launcher } = await start(status("leo"));
    launcher.addAccount();
    expect(launcher.signInPrompt).toEqual({ email: "", reason: null });
    getLibrary.mockResolvedValue([entry("neu")]);

    expect(await launcher.login("kim@example.test", "test")).toBeNull();

    expect(launcher.signInPrompt).toBeNull();
    expect(launcher.route).toEqual({ name: "library" });
  });

  // The sign-in page shows the answer; the same prompt keeps the e-mail the player typed.
  it("adding an account while a game runs answers the reason and keeps the prompt", async () => {
    const refused = "Beende zuerst das laufende Spiel, dann kannst du das Konto wechseln.";
    vi.mocked(api.login).mockRejectedValue(refused);
    const { launcher } = await start(status("leo"));
    launcher.addAccount();
    const prompt = launcher.signInPrompt;

    expect(await launcher.login("kim@example.test", "test")).toBe(refused);

    expect(launcher.signInPrompt).toBe(prompt);
    expect(launcher.account?.username).toBe("leo");
    expect(launcher.notice).toBeNull();
  });

  it("navigating cancels a sign-in prompt and a dialog", async () => {
    const { launcher } = await start(status("leo"));
    launcher.addAccount();
    launcher.openDialog("update");

    launcher.navigate({ name: "settings" });

    expect(launcher.signInPrompt).toBeNull();
    expect(launcher.dialog).toBeNull();
    expect(launcher.route).toEqual({ name: "settings" });
  });

  it("cancels a sign-in prompt and closes a dialog on request", async () => {
    const { launcher } = await start(status("leo"));
    launcher.addAccount();
    launcher.cancelSignIn();
    expect(launcher.signInPrompt).toBeNull();
    launcher.openDialog("signout");
    launcher.closeDialog();
    expect(launcher.dialog).toBeNull();
  });

  it("forgetting reports unsent entries, then removes with force", async () => {
    const forget = vi.mocked(api.forgetAccount);
    forget.mockRejectedValueOnce("UNSENT").mockResolvedValueOnce(undefined);
    const { launcher } = await start(status("leo"));

    expect(await launcher.forgetAccount("u2", false)).toBe("unsent");
    listAccounts.mockResolvedValue([known("u1", "leo", true)]);
    expect(await launcher.forgetAccount("u2", true)).toBeNull();

    expect(forget).toHaveBeenLastCalledWith("u2", true);
    expect(launcher.accounts.map((account) => account.userId)).toEqual(["u1"]);
    expect(launcher.notice).toBeNull();
  });

  // The dialogs show these answers themselves and stay open; a notice would close nothing.
  it("a refused sign-out answers its reason and keeps the account", async () => {
    const refused = "Beende zuerst das laufende Spiel, dann kannst du dich abmelden.";
    vi.mocked(api.logout).mockRejectedValue(refused);
    const { launcher } = await start(status("leo"));
    vi.mocked(api.accountStatus).mockResolvedValue(status("leo"));
    launcher.openDialog("signout");

    expect(await launcher.logout(false)).toBe(refused);

    expect(launcher.signedIn).toBe(true);
    expect(launcher.dialog).toBe("signout");
    expect(launcher.notice).toBeNull();
  });

  it("a sign-out that failed after the account left still ends signed out", async () => {
    vi.mocked(api.logout).mockRejectedValue("Platte voll");
    const { launcher } = await start(status("leo"));
    vi.mocked(api.accountStatus).mockResolvedValue(status(null));
    launcher.openDialog("signout");

    expect(await launcher.logout(false)).toBe("Platte voll");

    expect(launcher.signedIn).toBe(false);
    expect(launcher.dialog).toBeNull();
  });

  it("a failed forget answers its reason and keeps the account listed", async () => {
    vi.mocked(api.forgetAccount).mockRejectedValue("Die Anmeldeinformationsverwaltung antwortet nicht.");
    const { launcher } = await start(status("leo"));
    listAccounts.mockClear();

    expect(await launcher.forgetAccount("u2", false)).toBe("Die Anmeldeinformationsverwaltung antwortet nicht.");

    expect(listAccounts).toHaveBeenCalled();
    expect(launcher.accounts.map((account) => account.userId)).toEqual(["u1", "u2"]);
    expect(launcher.notice).toBeNull();
  });

  it("a refused offline mode answers its reason and changes nothing", async () => {
    vi.mocked(api.setOfflineMode).mockRejectedValue("Platte voll");
    const { launcher } = await start(status("leo"));

    expect(await launcher.setOfflineMode(true)).toBe("Platte voll");

    expect(launcher.offlineMode).toBe(false);
    expect(launcher.notice).toBeNull();
  });

  it("offline mode skips the friends call", async () => {
    const { launcher } = await start(status("leo", true));
    expect(launcher.offlineMode).toBe(true);
    await launcher.refreshFriends();
    await vi.advanceTimersByTimeAsync(240_000);
    expect(getFriends).not.toHaveBeenCalled();
  });

  it("going offline drops the friends, going online loads them again", async () => {
    const setOffline = vi.mocked(api.setOfflineMode);
    setOffline.mockImplementation(async (on) => status("leo", on));
    const { launcher } = await start(status("leo"));
    expect(launcher.friends).not.toBeNull();

    await launcher.setOfflineMode(true);
    expect(launcher.offlineMode).toBe(true);
    expect(launcher.settings?.offlineMode).toBe(true);
    expect(launcher.friends).toBeNull();

    getFriends.mockClear();
    await launcher.setOfflineMode(false);
    await vi.advanceTimersByTimeAsync(0);
    expect(setOffline).toHaveBeenLastCalledWith(false);
    expect(getFriends).toHaveBeenCalledTimes(1);
    expect(launcher.friends).not.toBeNull();
  });

  it("keeps the minimize switch as saved", async () => {
    const { launcher } = await start(status("leo"));
    await launcher.setMinimizeOnPlay(false);
    expect(api.setMinimizeOnPlay).toHaveBeenCalledWith(false);
    expect(launcher.settings?.minimizeOnPlay).toBe(false);

    vi.mocked(api.setMinimizeOnPlay).mockRejectedValueOnce("Platte voll");
    await launcher.setMinimizeOnPlay(true);
    expect(launcher.settings?.minimizeOnPlay).toBe(false);
    expect(launcher.notice?.text).toBe("Platte voll");
  });

  it("a sign-out closes the menu dialog, the quit question stays", async () => {
    const { launcher, onAccount, onQuit } = await start(status("leo"));
    launcher.openDialog("switch");
    onQuit({ game: null, downloading: true });

    onAccount(status(null));
    await vi.advanceTimersByTimeAsync(0);

    expect(launcher.dialog).toBeNull();
    expect(launcher.quitRequest).toEqual({ game: null, downloading: true });
  });

  it("a status while signed out leaves the update dialog of the sign-in page open", async () => {
    const { launcher, onAccount } = await start(status(null));
    launcher.openDialog("update");

    onAccount({ ...status(null), online: false });
    await vi.advanceTimersByTimeAsync(0);

    expect(launcher.dialog).toBe("update");
  });

  it("a quit request from Rust opens the question", async () => {
    const { launcher, onQuit } = await start(status("leo"));
    const request: QuitRequest = { game: "Twisty Turvy", downloading: false };
    onQuit(request);
    expect(launcher.quitRequest).toEqual(request);
  });

  it("quit leaves the decision to Rust, forceQuit ends the launcher", async () => {
    const { launcher } = await start(status("leo"));
    launcher.quit();
    expect(closeWindow).toHaveBeenCalledTimes(1);
    expect(api.quitLauncher).not.toHaveBeenCalled();
    await launcher.forceQuit();
    expect(api.quitLauncher).toHaveBeenCalledTimes(1);
  });
});
