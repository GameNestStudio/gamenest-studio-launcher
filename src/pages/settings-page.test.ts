import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Component } from "svelte";
import type { AccountStatus, KnownAccount } from "../lib/types";

vi.mock("../lib/api", () => ({
  accountStatus: vi.fn(),
  getLibrary: vi.fn(async () => []),
  getFriends: vi.fn(() => new Promise(() => {})),
  listAccounts: vi.fn(async () => []),
  logout: vi.fn(async () => {}),
  setOfflineMode: vi.fn(),
  storageInfo: vi.fn(),
  openGamesFolder: vi.fn(),
  launcherVersion: vi.fn(),
  getProfileImage: vi.fn(() => new Promise(() => {})),
  errorText: (error: unknown) => String(error),
  UNSENT: "UNSENT",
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

function status(username: string | null, offlineMode = false): AccountStatus {
  return { signedIn: username !== null, username, memberSince: null, online: true, offlineMode, pending: 0 };
}

function known(userId: string, username: string | null, active = false): KnownAccount {
  return { userId, email: `${userId}@example.test`, username, active, canSwitch: true, pending: 0 };
}

/** A fresh store on the settings page, and server renders against it. */
async function fresh(account: AccountStatus) {
  vi.resetModules();
  const { launcher } = await import("../lib/launcher.svelte");
  launcher.account = account;
  launcher.settings = { offlineMode: account.offlineMode, minimizeOnPlay: true };
  launcher.route = { name: "settings" };
  launcher.ready = true;
  const page = await import("./Settings.svelte");
  const { render } = await import("svelte/server");
  const html = () => render(page.default as Component).body;
  const app = async () => render((await import("../App.svelte")).default as unknown as Component).body;
  return { launcher, page, html, app };
}

const headings = (body: string) => [...body.matchAll(/<h2[^>]*>([^<]*)<\/h2>/g)].map((match) => (match[1] ?? "").trim());

/** The markup of the section with this heading. */
function section(body: string, heading: string): string {
  return body.split("<section").find((part) => new RegExp(`>\\s*${heading}\\s*</h2>`).test(part)) ?? "";
}

function toggle(body: string, label: string): string {
  return [...body.matchAll(/<button[^>]*role="switch"[^>]*>/g)]
    .map((match) => match[0])
    .find((tag) => {
      const id = /aria-labelledby="([^"]+)"/.exec(tag)?.[1];
      return id !== undefined && new RegExp(`id="${id}"[^>]*>\\s*${label}\\s*<`).test(body);
    }) ?? "";
}

const LOGIN = /<input[^>]*type="password"/;

beforeEach(() => vi.clearAllMocks());

describe("the settings page", () => {
  it("has all five sections in order while signed in", async () => {
    const { html } = await fresh(status("leo"));
    expect(headings(html())).toEqual([
      "Konten auf diesem PC",
      "Verbindung",
      "Beim Spielen",
      "Speicher",
      "Launcher",
    ]);
    expect(html()).not.toContain("Zur Anmeldung");
  });

  it("leaves out the accounts while signed out and offers the way to the sign-in", async () => {
    const { html } = await fresh(status(null));
    expect(headings(html())).toEqual(["Verbindung", "Beim Spielen", "Speicher", "Launcher"]);
    expect(html()).toMatch(/>\s*Zur Anmeldung\s*</);
  });

  it("lists the accounts, only sleeping ones can be forgotten", async () => {
    const { launcher, html } = await fresh(status("leo"));
    launcher.accounts = [known("u1", "leo", true), known("u2", "kim"), known("u3", null)];
    const accounts = section(html(), "Konten auf diesem PC");
    expect(accounts).toContain("angemeldet");
    expect(accounts).toContain('aria-label="kim vergessen"');
    expect(accounts).toContain('aria-label="u3@example.test vergessen"');
    expect(accounts).not.toContain('aria-label="leo vergessen"');
    expect(accounts).toMatch(/>\s*Vergessen\s*</);
    expect(accounts).toMatch(/>\s*Account wechseln …\s*</);
    expect(accounts).toMatch(/>\s*Abmelden …\s*</);
  });

  it("the switches show the settings", async () => {
    const { launcher, html } = await fresh(status("leo"));
    expect(toggle(html(), "Launcher beim Spielstart minimieren")).toContain('aria-checked="true"');
    expect(toggle(html(), "Offline-Modus")).toContain('aria-checked="false"');

    launcher.settings = { offlineMode: false, minimizeOnPlay: false };
    expect(toggle(html(), "Launcher beim Spielstart minimieren")).toContain('aria-checked="false"');

    const offline = await fresh(status("leo", true));
    expect(toggle(offline.html(), "Offline-Modus")).toContain('aria-checked="true"');
  });

  it("the minimize switch waits until the settings are loaded", async () => {
    const { launcher, html } = await fresh(status("leo"));
    launcher.settings = null;
    expect(toggle(html(), "Launcher beim Spielstart minimieren")).toContain("disabled");
  });

  it("the offline switch acts at once and explains what it does", async () => {
    vi.mocked(api.setOfflineMode).mockImplementation(async (on) => status("leo", on));
    const { launcher, page, html } = await fresh(status("leo"));
    expect(section(html(), "Verbindung")).toContain(
      "Im Offline-Modus spricht der Launcher nicht mit dem GameNest-Server.",
    );
    await page.switchOffline(true);
    expect(api.setOfflineMode).toHaveBeenCalledWith(true);
    expect(launcher.dialog).toBeNull();
    expect(toggle(html(), "Offline-Modus")).toContain('aria-checked="true"');
  });

  it("a refused offline switch says why in its section", async () => {
    vi.mocked(api.setOfflineMode).mockRejectedValue("Platte voll");
    const { launcher, page, html } = await fresh(status("leo"));
    await page.switchOffline(true);
    expect(section(html(), "Verbindung")).toMatch(/role="alert"[^>]*>\s*Platte voll/);
    expect(toggle(html(), "Offline-Modus")).toContain('aria-checked="false"');
    expect(launcher.notice).toBeNull();
  });

  it("a failure that arrives after the page is gone becomes a notice", async () => {
    vi.mocked(api.setOfflineMode).mockRejectedValue("Platte voll");
    const { launcher, page } = await fresh(status("leo"));
    const pending = page.switchOffline(true);
    launcher.navigate({ name: "downloads" });
    await pending;
    expect(launcher.notice?.text).toBe("Platte voll");
  });

  it("shows where the games are and how much room they take", async () => {
    vi.mocked(api.storageInfo).mockResolvedValue({ folder: "C:\\GameNest", usedBytes: 2_500_000_000 });
    const { page, html } = await fresh(status("leo"));
    await page.loadStorage();
    const storage = section(html(), "Speicher");
    expect(storage).toContain("C:\\GameNest");
    expect(storage).toContain("2,5 GB belegt");
    expect(storage).toMatch(/>\s*Ordner öffnen\s*</);
  });

  it("says why the storage or the folder failed", async () => {
    vi.mocked(api.storageInfo).mockRejectedValue("Kein Zugriff");
    vi.mocked(api.openGamesFolder).mockRejectedValue("Ordner lässt sich nicht öffnen: weg");
    const { page, html } = await fresh(status("leo"));
    await page.loadStorage();
    await page.openFolder();
    const storage = section(html(), "Speicher");
    expect(storage).toContain("Kein Zugriff");
    expect(storage).toContain("Ordner lässt sich nicht öffnen: weg");
  });

  it("shows the launcher version and the update search", async () => {
    vi.mocked(api.launcherVersion).mockResolvedValue("9.8.7");
    const { page, html } = await fresh(status("leo"));
    await page.loadVersion();
    const about = section(html(), "Launcher");
    expect(about).toContain("GameNest Studio 9.8.7");
    expect(about).toMatch(/>\s*Nach Updates suchen …\s*</);
  });

  it("says why the version is missing", async () => {
    vi.mocked(api.launcherVersion).mockRejectedValue("Keine Antwort");
    const { page, html } = await fresh(status("leo"));
    await page.loadVersion();
    expect(section(html(), "Launcher")).toContain("Keine Antwort");
  });
});

describe("the settings route", () => {
  it("shows the page while signed out, and only that route", async () => {
    const { launcher, app } = await fresh(status(null));
    let body = await app();
    expect(headings(body)).toContain("Verbindung");
    expect(body).not.toMatch(LOGIN);

    launcher.navigate({ name: "library" });
    body = await app();
    expect(body).toMatch(LOGIN);
    expect(headings(body)).not.toContain("Verbindung");
  });

  it("gives way to an open sign-in prompt", async () => {
    const signedOut = await fresh(status(null));
    signedOut.launcher.signInPrompt = { email: "kim@example.test", reason: null };
    expect(await signedOut.app()).toMatch(LOGIN);

    const adding = await fresh(status("leo"));
    adding.launcher.addAccount();
    expect(await adding.app()).toMatch(LOGIN);
  });

  it("is shown while signed in", async () => {
    const { app } = await fresh(status("leo"));
    expect(headings(await app())).toContain("Konten auf diesem PC");
  });

  it("a sign-out on the page leads to the sign-in page", async () => {
    vi.mocked(api.accountStatus).mockResolvedValue(status(null));
    const { launcher, app } = await fresh(status("leo"));
    await launcher.logout(false);
    await vi.waitFor(() => expect(launcher.signedIn).toBe(false));
    expect(launcher.route.name).not.toBe("settings");
    expect(await app()).toMatch(LOGIN);
  });
});
