import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Component } from "svelte";
import type { AccountStatus, DownloadJob, KnownAccount } from "../lib/types";

vi.mock("../lib/api", () => ({
  onInstallProgress: vi.fn(async () => () => {}),
  onGameExited: vi.fn(async () => () => {}),
  onLibraryChanged: vi.fn(async () => () => {}),
  onAccountChanged: vi.fn(async () => () => {}),
  onQuitRequested: vi.fn(async () => () => {}),
  accountStatus: vi.fn(),
  getLibrary: vi.fn(async () => []),
  getFriends: vi.fn(() => new Promise(() => {})),
  listAccounts: vi.fn(async () => []),
  setOfflineMode: vi.fn(),
  checkLauncherUpdate: vi.fn(() => new Promise(() => {})),
  installLauncherUpdate: vi.fn(),
  getProfileImage: vi.fn(() => new Promise(() => {})),
  openWebsite: vi.fn(async () => {}),
  searchPlayers: vi.fn(),
  friendAction: vi.fn(),
  errorText: (error: unknown) => String(error),
  UNSENT: "UNSENT",
  SIGN_IN_AGAIN: "SIGN_IN_AGAIN",
  PAUSED: "PAUSED",
  CANCELLED: "CANCELLED",
}));
vi.mock("../lib/window", () => ({
  inTauri: false,
  closeWindow: vi.fn(async () => {}),
  minimizeWindow: vi.fn(async () => {}),
  toggleMaximizeWindow: vi.fn(async () => {}),
  isWindowMaximized: vi.fn(async () => false),
  onWindowResized: vi.fn(async () => () => {}),
}));

import * as api from "../lib/api";
import { closeWindow } from "../lib/window";

function status(username: string | null, offlineMode = false, online = true): AccountStatus {
  return { signedIn: username !== null, username, memberSince: null, online, offlineMode, pending: 0 };
}

function known(userId: string, username: string | null, active = false, pending = 0): KnownAccount {
  return { userId, email: `${userId}@example.test`, username, active, canSwitch: true, pending };
}

function job(state: DownloadJob["state"]): DownloadJob {
  return {
    gameId: `g-${state}`,
    version: "v1",
    isUpdate: false,
    phase: "game",
    totalBytes: 10,
    doneBytes: 0,
    bytesPerSecond: 0,
    state,
    error: null,
    finishedAt: null,
  };
}

type Load = () => Promise<{ default: unknown }>;

/** A fresh store with this account status, and a server render of a component against it. */
async function fresh(account: AccountStatus) {
  vi.resetModules();
  const { launcher } = await import("../lib/launcher.svelte");
  launcher.account = account;
  const { render } = await import("svelte/server");
  const html = async (load: Load, props: Record<string, unknown> = {}) =>
    render((await load()).default as Component<Record<string, unknown>>, { props }).body;
  return { launcher, html };
}

const appMenu: Load = () => import("./AppMenu.svelte");
const titleBar: Load = () => import("./TitleBar.svelte");
const login: Load = () => import("../pages/Login.svelte");
const switcher: Load = () => import("./AccountSwitcher.svelte");
const menuDialogs: Load = () => import("./MenuDialogs.svelte");
const friendsPanel: Load = () => import("./FriendsPanel.svelte");

const GAME_BLOCKS_UPDATE = "Beende zuerst das laufende Spiel, dann kann sich der Launcher aktualisieren.";
const DOWNLOAD_BLOCKS_UPDATE = "Warte, bis der Download fertig ist, dann kann sich der Launcher aktualisieren.";

describe("the title bar menu", () => {
  beforeEach(() => vi.clearAllMocks());
  afterEach(() => vi.useRealTimers());

  it("the trigger names its menu", async () => {
    const { html } = await fresh(status("leo"));
    const body = await html(appMenu);
    const trigger = /<button[^>]*aria-haspopup="menu"[^>]*>[\s\S]*?<\/button>/.exec(body)?.[0] ?? "";
    expect(trigger).toContain('aria-expanded="false"');
    expect(trigger).toContain("GameNest");
    expect(trigger).toContain("Studio");
    // A drag region would swallow the click.
    expect(trigger).not.toContain("data-tauri-drag-region");
    expect(body).not.toContain('role="menu"');
  });

  it("each entry does its job", async () => {
    vi.useFakeTimers();
    vi.mocked(api.setOfflineMode).mockImplementation(async (on) => status("leo", on));
    const { launcher } = await fresh(status("leo", true));
    const { runMenuAction } = await import("./AppMenu.svelte");

    for (const name of ["switch", "signout", "offline", "update"] as const) {
      runMenuAction(name);
      expect(launcher.dialog).toBe(name);
    }
    launcher.friendsOpen = true;
    runMenuAction("settings");
    expect(launcher.route).toEqual({ name: "settings" });
    expect(launcher.dialog).toBeNull();
    expect(launcher.friendsOpen).toBe(false);

    runMenuAction("online");
    expect(api.setOfflineMode).toHaveBeenCalledWith(false);
    expect(launcher.dialog).toBeNull();

    runMenuAction("quit");
    expect(closeWindow).toHaveBeenCalledTimes(1);
  });

  it("a failed „Online gehen“ from the menu becomes a notice", async () => {
    vi.mocked(api.setOfflineMode).mockRejectedValue("Platte voll");
    const { launcher } = await fresh(status("leo", true));
    const { runMenuAction } = await import("./AppMenu.svelte");

    runMenuAction("online");
    await vi.waitFor(() => expect(launcher.notice?.text).toBe("Platte voll"));
    expect(launcher.offlineMode).toBe(true);
  });

  it("the title bar says Offline-Modus while offline mode is on", async () => {
    const offline = await fresh(status("leo", true));
    expect(await offline.html(titleBar)).toMatch(/>\s*Offline-Modus\s*</);

    const unreachable = await fresh(status("leo", false, false));
    const body = await unreachable.html(titleBar);
    expect(body).toMatch(/>\s*Offline\s*</);
    expect(body).not.toContain("Offline-Modus");
  });
});

describe("the sign-in page", () => {
  beforeEach(() => vi.clearAllMocks());

  it("the sign-in page lists sleeping accounts", async () => {
    const { launcher, html } = await fresh(status(null));
    launcher.accounts = [known("u2", "kim"), known("u3", null)];
    const body = await html(login);
    expect(body).toContain("Zuletzt auf diesem PC");
    expect(body).toContain("kim");
    // An account without a known name shows its e-mail.
    expect(body).toContain("u3@example.test");
  });

  it("looks as before without remembered accounts, and the active account is no tile", async () => {
    const signedOut = await fresh(status(null));
    expect(await signedOut.html(login)).not.toContain("Zuletzt auf diesem PC");

    const adding = await fresh(status("leo"));
    adding.launcher.accounts = [known("u1", "leo", true)];
    adding.launcher.addAccount();
    expect(await adding.html(login)).not.toContain("Zuletzt auf diesem PC");
  });

  it("the sign-in page fills in the e-mail of the prompt", async () => {
    const { launcher, html } = await fresh(status("leo"));
    const reason = "Die Anmeldung von kim ist abgelaufen. Bitte gib dein Passwort ein.";
    launcher.signInPrompt = { email: "kim@example.test", reason };
    const body = await html(login);
    const email = /<input[^>]*type="email"[^>]*>/.exec(body)?.[0] ?? "";
    expect(email).toContain('value="kim@example.test"');
    expect(body).toContain(reason);
    // Signed in: the player can go back to the account that stays active.
    expect(body).toMatch(/>\s*Abbrechen\s*</);
  });

  it("offers no way back while signed out", async () => {
    const { html } = await fresh(status(null));
    expect(await html(login)).not.toContain("Abbrechen");
  });

  it("the sign-in page in offline mode offers to go online", async () => {
    const { html } = await fresh(status(null, true));
    const body = await html(login);
    expect(body).toContain("Zum Anmelden musst du online sein.");
    expect(body).toMatch(/>\s*Online gehen\s*</);
    expect(body).not.toContain('type="password"');
  });
});

describe("the account switcher", () => {
  beforeEach(() => vi.clearAllMocks());

  it("the switcher marks the active account and offers to add one", async () => {
    const { launcher, html } = await fresh(status("leo"));
    launcher.accounts = [known("u1", "leo", true), known("u2", "kim"), known("u3", null)];
    const body = await html(switcher, { onclose: () => {} });

    expect(body).toContain('role="dialog"');
    expect(body).toContain("Konto wechseln");
    const [leo, signedIn, kim] = [body.indexOf("leo"), body.indexOf("angemeldet"), body.indexOf("kim")];
    expect(leo).toBeGreaterThan(-1);
    expect(signedIn).toBeGreaterThan(leo);
    expect(kim).toBeGreaterThan(signedIn);
    expect(body).toContain('aria-label="kim von diesem PC entfernen"');
    expect(body).toContain('aria-label="u3@example.test von diesem PC entfernen"');
    expect(body).not.toContain('aria-label="leo von diesem PC entfernen"');
    expect(body).toContain("Anderes Konto hinzufügen");
  });
});

describe("the menu dialogs", () => {
  beforeEach(() => vi.clearAllMocks());

  it("shows nothing while nothing is asked", async () => {
    const { html } = await fresh(status("leo"));
    expect(await html(menuDialogs)).not.toContain('role="dialog"');
  });

  it("the sign-out question names the account", async () => {
    const { launcher, html } = await fresh(status("leo"));
    launcher.openDialog("signout");
    const body = await html(menuDialogs);
    expect(body).toContain('aria-modal="true"');
    expect(body).toMatch(/aria-labelledby="[^"]+"/);
    expect(body).toContain(
      "Wirklich abmelden? leo wird von diesem PC entfernt. Zum Wiederkommen brauchst du dein Passwort.",
    );
    expect(body).toMatch(/>\s*Abmelden\s*</);
    expect(body).toMatch(/>\s*Abbrechen\s*</);
  });

  it("the offline question explains what stops", async () => {
    const { launcher, html } = await fresh(status("leo"));
    launcher.openDialog("offline");
    const body = await html(menuDialogs);
    expect(body).toContain(
      "Offline gehen? Du bleibst angemeldet und kannst spielen. Der Launcher spricht nicht mehr mit dem " +
        "GameNest-Server: Spielzeit und Erfolge werden gesammelt und gesendet, sobald du wieder online gehst. " +
        "Freunde und fremde Profile siehst du erst dann wieder.",
    );
    expect(body).toMatch(/>\s*Offline gehen\s*</);
    expect(body).toMatch(/>\s*Abbrechen\s*</);
  });

  it("the update dialog searches first", async () => {
    const { launcher, html } = await fresh(status(null));
    launcher.openDialog("update");
    expect(await html(menuDialogs)).toContain("Suche nach Updates …");
  });

  it("an update waits for the running game and the download, with the reasons of the Rust side", async () => {
    const { installBlocker } = await import("./MenuDialogs.svelte");
    expect(installBlocker(true, 0)).toBe(GAME_BLOCKS_UPDATE);
    expect(installBlocker(true, 2)).toBe(GAME_BLOCKS_UPDATE);
    expect(installBlocker(false, 1)).toBe(DOWNLOAD_BLOCKS_UPDATE);
    expect(installBlocker(false, 0)).toBeNull();
  });

  it("only a running download blocks the update, as Rust counts them", async () => {
    const { runningDownloads } = await import("./MenuDialogs.svelte");
    const states = ["queued", "downloading", "paused", "failed", "done"] as const;
    const jobs = states.map((state) => job(state));
    expect(runningDownloads(jobs)).toBe(1);
    expect(runningDownloads(jobs.filter((one) => one.state !== "downloading"))).toBe(0);
  });

  it("the quit question says what would be cut short", async () => {
    const { launcher, html } = await fresh(status("leo"));
    launcher.quitRequest = { game: "Twisty Turvy", downloading: true };
    const body = await html(menuDialogs);
    expect(body).toContain(
      "Twisty Turvy läuft noch. Wenn du den Launcher jetzt beendest, läuft das Spiel weiter, aber diese " +
        "Spielzeit wird nicht gezählt. Ein Download läuft noch und bricht ab.",
    );
    expect(body).toMatch(/>\s*Trotzdem beenden\s*</);
    expect(body).toMatch(/>\s*Abbrechen\s*</);
  });

  it("the forget question names the account and warns about unsent entries", async () => {
    const { html } = await fresh(status("leo"));
    const { askForget } = await import("./MenuDialogs.svelte");

    askForget(known("u2", "kim"));
    let body = await html(menuDialogs);
    expect(body).toContain("Konto vergessen");
    expect(body).toContain("kim von diesem PC entfernen? Du musst dich danach wieder mit Passwort anmelden.");
    expect(body).not.toContain("geht sie verloren");
    expect(body).toMatch(/>\s*Entfernen\s*</);

    askForget(known("u3", null, false, 2));
    body = await html(menuDialogs);
    expect(body).toContain("u3@example.test von diesem PC entfernen?");
    expect(body).toContain("geht sie verloren");
    expect(body).toMatch(/>\s*Trotzdem entfernen\s*</);
  });

  it("a sign-out takes the forget question away, the quit question stays", async () => {
    const { launcher, html } = await fresh(status(null));
    const { askForget } = await import("./MenuDialogs.svelte");
    askForget(known("u2", "kim"));
    launcher.quitRequest = { game: null, downloading: true };
    const body = await html(menuDialogs);
    expect(body).not.toContain("von diesem PC entfernen?");
    expect(body).toContain("Ein Download läuft noch und bricht ab.");
  });
});

describe("the friends sidebar", () => {
  beforeEach(() => vi.clearAllMocks());

  it("says why it shows no friends in offline mode", async () => {
    const { html } = await fresh(status("leo", true));
    const body = await html(friendsPanel);
    expect(body).toContain("Im Offline-Modus siehst du deine Freunde nicht.");
    expect(body).not.toContain("Wird geladen");
    expect(body).not.toContain('type="search"');
  });

  it("still loads its lists when online", async () => {
    const { html } = await fresh(status("leo"));
    const body = await html(friendsPanel);
    expect(body).not.toContain("Im Offline-Modus");
    expect(body).toContain("Wird geladen");
  });
});
