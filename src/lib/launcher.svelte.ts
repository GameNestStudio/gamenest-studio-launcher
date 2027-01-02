// App state for the whole launcher, built on Svelte 5 runes.
// The Rust side owns the truth (account, catalog, library, installs, running game); this mirrors
// it and keeps the download queue: one download at a time, the rest wait.
import * as api from "./api";
import { createPoller } from "./friends-poll";
import { closeWindow } from "./window";
import type {
  AccountStatus,
  CatalogView,
  DownloadJob,
  FriendsOverview,
  Game,
  GamesAccess,
  InstallProgress,
  Installation,
  KnownAccount,
  LibraryEntry,
  MenuDialog,
  QuitRequest,
  Route,
  RunningGame,
  Settings,
} from "./types";

export interface Notice {
  text: string;
  kind: "error" | "info";
}

const FRIENDS_POLL_MS = 120_000;
/** How often an open launcher asks for the list again, so new entries show up without a restart. */
export const CATALOG_POLL_MS = 30 * 60_000;

class Launcher {
  ready = $state(false);
  route = $state<Route>({ name: "library" });
  /** The games of the shop. */
  catalog = $state<Game[]>([]);
  /** The software of the shop. */
  software = $state<Game[]>([]);
  catalogOffline = $state(false);
  library = $state<LibraryEntry[]>([]);
  installs = $state<Installation[]>([]);
  downloads = $state<DownloadJob[]>([]);
  account = $state<AccountStatus | null>(null);
  running = $state<RunningGame | null>(null);
  notice = $state<Notice | null>(null);
  now = $state(Date.now());
  /** Friends, incoming and outgoing requests of the signed-in player; null until loaded. */
  friends = $state<FriendsOverview | null>(null);
  /** The last friends refresh failed (server not reachable). */
  friendsOffline = $state(false);
  /** The friends sidebar is open. */
  friendsOpen = $state(false);
  /** The profile edit dialog is open (it and the friends sidebar never show together). */
  editingProfile = $state(false);
  /**
   * Bumped after every friend action, so an open profile page reloads its view.
   * Not bumped by the 2-minute poll.
   */
  socialTick = $state(0);
  /** Whether the player asked for access to the games; null until the server answered. */
  gamesAccess = $state<GamesAccess | null>(null);
  /** The request for access is on its way. */
  requestingAccess = $state(false);
  /** The accounts remembered on this PC, the active one first. */
  accounts = $state<KnownAccount[]>([]);
  /** The sign-in page is wanted although someone is signed in (or with a filled-in e-mail). */
  signInPrompt = $state<{ email: string; reason: string | null } | null>(null);
  /** The dialog the title bar menu has open. */
  dialog = $state<MenuDialog | null>(null);
  /** Rust held the window open: the player has to confirm quitting. */
  quitRequest = $state<QuitRequest | null>(null);
  settings = $state<Settings | null>(null);

  signedIn = $derived(this.account?.signedIn ?? false);
  /** The GameNest server cannot be reached. */
  serverOffline = $derived(this.account ? !this.account.online : false);
  offlineMode = $derived(this.account?.offlineMode ?? false);
  /** Open friend requests that wait for an answer (the title bar badge). */
  incomingCount = $derived(this.friends?.incoming.length ?? 0);
  activeDownloads = $derived(this.downloads.filter((job) => job.state !== "done"));
  ownedGames = $derived(
    this.library
      .map((entry) => this.catalog.find((game) => game.id === entry.gameId))
      .filter((game): game is Game => game !== undefined),
  );
  installedSoftware = $derived(this.software.filter((item) => this.installation(item.id) !== undefined));

  #lastSelectedGameId: string | null = null;
  /** A start is on its way (`play` waits for `launch_game`). */
  #launching = false;
  #clock: ReturnType<typeof setInterval> | null = null;
  #noticeTimer: ReturnType<typeof setTimeout> | null = null;
  /** Bumped when the signed-in player changes, so late friends answers can be dropped. */
  #accountGeneration = 0;
  /** Numbers the friends calls; only the newest call's answer is applied. */
  #friendsCall = 0;
  /** Numbers the calls about access to the games; only the newest call's answer is applied. */
  #accessCall = 0;
  /** Numbers the account list calls; only the newest call's answer is applied. */
  #accountsCall = 0;
  /** Numbers the library loads after an account change; only the newest one is applied. */
  #homeCall = 0;
  /** Counts the changes to another player, to tell whether an event already reported one. */
  #playerChanges = 0;
  /** Asks the server for friends and requests every 2 minutes while signed in. */
  #friendsPoller = createPoller(() => this.refreshFriends(), FRIENDS_POLL_MS);
  /** Asks for the list of games and software right away and then every 30 minutes. */
  #catalogPoller = createPoller(() => this.refreshCatalog(), CATALOG_POLL_MS);

  async init(): Promise<void> {
    // Listen first, then ask: nothing the Rust side reports in between gets lost.
    await Promise.all([
      api.onInstallProgress((progress) => this.#onProgress(progress)),
      api.onGameExited((exit) => {
        this.running = null;
        this.#syncClock();
        if (exit.entry) this.#replaceEntry(exit.entry);
      }),
      api.onLibraryChanged((library) => (this.library = library)),
      api.onAccountChanged((status) => void this.#onAccount(status)),
      api.onQuitRequested((request) => (this.quitRequest = request)),
    ]);
    void this.#onAccount(await api.accountStatus());

    const [catalog, library, installs, running] = await Promise.all([
      api.getCatalog(false).catch((error) => {
        this.showNotice(`Shop konnte nicht geladen werden: ${api.errorText(error)}`);
        return null;
      }),
      api.getLibrary(),
      api.getInstalls(),
      api.getRunningGame(),
      this.refreshAccounts(),
      this.loadSettings(),
    ]);
    if (catalog) this.#showCatalog(catalog);
    this.library = library;
    this.installs = installs;
    if (running) {
      this.running = { gameId: running.gameId, startedAt: Date.now() - running.elapsedSeconds * 1000 };
      this.#syncClock();
    }
    if (this.library.length === 0) this.route = { name: "shop" };
    this.ready = true;

    // Startup used the cached catalog; now ask GitHub for new versions in the background,
    // and keep asking while the launcher stays open.
    this.#catalogPoller.start();
  }

  async refreshCatalog(): Promise<void> {
    try {
      const fresh = await api.getCatalog(true);
      this.#showCatalog(fresh);
      this.catalogOffline = fresh.offline;
    } catch (error) {
      this.catalogOffline = true;
      if (this.catalog.length === 0) this.showNotice(`Shop nicht erreichbar: ${api.errorText(error)}`);
    }
  }

  // ---------- lookups ----------

  /** A game or a program. */
  game(gameId: string): Game | undefined {
    return this.catalog.find((game) => game.id === gameId) ?? this.software.find((item) => item.id === gameId);
  }

  entry(gameId: string): LibraryEntry | undefined {
    return this.library.find((entry) => entry.gameId === gameId);
  }

  installation(gameId: string): Installation | undefined {
    return this.installs.find((install) => install.gameId === gameId);
  }

  activeDownload(gameId: string): DownloadJob | undefined {
    return this.downloads.find((job) => job.gameId === gameId && job.state !== "done");
  }

  updateAvailable(gameId: string): boolean {
    const installed = this.installation(gameId);
    const game = this.game(gameId);
    return Boolean(
      installed && game?.status === "available" && game.version && installed.version !== game.version,
    );
  }

  owns(gameId: string): boolean {
    return this.entry(gameId) !== undefined;
  }

  isRunning(gameId: string): boolean {
    return this.running?.gameId === gameId;
  }

  // ---------- navigation and notices ----------

  navigate(route: Route): void {
    this.friendsOpen = false;
    this.signInPrompt = null;
    this.dialog = null;
    if (route.name === "library") {
      const gameId =
        route.gameId ?? this.#lastSelectedGameId ?? this.installedSoftware[0]?.id ?? this.library[0]?.gameId;
      if (gameId) this.#lastSelectedGameId = gameId;
      this.route = { name: "library", gameId };
      return;
    }
    this.route = route;
  }

  showNotice(text: string, kind: Notice["kind"] = "error"): void {
    this.notice = { text, kind };
    if (this.#noticeTimer) clearTimeout(this.#noticeTimer);
    this.#noticeTimer = setTimeout(() => (this.notice = null), 7000);
  }

  dismissNotice(): void {
    this.notice = null;
  }

  // ---------- account ----------

  /** Signs in; the error text from the Rust side on failure, exactly as it is. */
  async login(email: string, password: string): Promise<string | null> {
    let status: AccountStatus;
    const playerChanges = this.#playerChanges;
    try {
      status = await api.login(email, password);
    } catch (error) {
      return api.errorText(error);
    }
    await this.#onAnswer(status, playerChanges);
    void this.refreshCatalog();
    return null;
  }

  /**
   * Null once signed out. "unsent": playtime still waits to be sent, ask before calling again with
   * `force`. Otherwise the error text from the Rust side, exactly as it is, for the caller to show.
   */
  async logout(force: boolean): Promise<string | null> {
    let failure: string | null = null;
    try {
      await api.logout(force);
    } catch (error) {
      const text = api.errorText(error);
      if (text === api.UNSENT) return "unsent";
      failure = text;
    }
    // Also after an error: the account may have left this PC before the step that failed.
    void this.#onAccount(await api.accountStatus());
    return failure;
  }

  async refreshAccounts(): Promise<void> {
    const call = ++this.#accountsCall;
    try {
      const accounts = await api.listAccounts();
      if (call === this.#accountsCall) this.accounts = accounts;
    } catch (error) {
      this.showNotice(api.errorText(error));
    }
  }

  /**
   * Makes a remembered account the active one; the error text on failure. An ended sign-in is no
   * error here: the sign-in page opens with the account's e-mail.
   */
  async switchAccount(userId: string): Promise<string | null> {
    const account = this.accounts.find((candidate) => candidate.userId === userId);
    let status: AccountStatus;
    const playerChanges = this.#playerChanges;
    try {
      status = await api.switchAccount(userId);
    } catch (error) {
      const text = api.errorText(error);
      if (text !== api.SIGN_IN_AGAIN) return text;
      const email = account?.email ?? "";
      this.dialog = null;
      this.signInPrompt = {
        email,
        reason: `Die Anmeldung von ${account?.username ?? email} ist abgelaufen. Bitte gib dein Passwort ein.`,
      };
      // Its saved sign-in is gone now.
      void this.refreshAccounts();
      return null;
    }
    await this.#onAnswer(status, playerChanges);
    return null;
  }

  /**
   * Null once the account is gone from this PC. "unsent": it still has playtime to send, ask before
   * calling again with `force`. Otherwise the error text, for the caller to show.
   */
  async forgetAccount(userId: string, force: boolean): Promise<string | null> {
    let failure: string | null = null;
    try {
      await api.forgetAccount(userId, force);
    } catch (error) {
      const text = api.errorText(error);
      if (text === api.UNSENT) return "unsent";
      failure = text;
    }
    await this.refreshAccounts();
    return failure;
  }

  /** Opens the sign-in page for one more account; the active one stays until that worked. */
  addAccount(): void {
    this.dialog = null;
    this.signInPrompt = { email: "", reason: null };
  }

  cancelSignIn(): void {
    this.signInPrompt = null;
  }

  /** The error text on failure, for the caller to show; nothing changes then. */
  async setOfflineMode(on: boolean): Promise<string | null> {
    try {
      void this.#onAccount(await api.setOfflineMode(on));
      return null;
    } catch (error) {
      return api.errorText(error);
    }
  }

  // ---------- settings, dialogs and quitting ----------

  async loadSettings(): Promise<void> {
    try {
      this.settings = await api.getSettings();
    } catch (error) {
      this.showNotice(api.errorText(error));
    }
  }

  async setMinimizeOnPlay(on: boolean): Promise<void> {
    try {
      await api.setMinimizeOnPlay(on);
      if (this.settings) this.settings = { ...this.settings, minimizeOnPlay: on };
    } catch (error) {
      this.showNotice(api.errorText(error));
    }
  }

  openDialog(name: MenuDialog): void {
    this.dialog = name;
  }

  closeDialog(): void {
    this.dialog = null;
  }

  /** Closes the window; Rust decides whether that quits at once or asks first (`quitRequest`). */
  quit(): void {
    void closeWindow();
  }

  async forceQuit(): Promise<void> {
    try {
      await api.quitLauncher();
    } catch (error) {
      this.showNotice(api.errorText(error));
    }
  }

  /** Loads friends and requests. Answers that arrive after sign-out or an account change are dropped. */
  async refreshFriends(): Promise<void> {
    if (!this.account?.signedIn || this.offlineMode) return;
    const generation = this.#accountGeneration;
    const call = ++this.#friendsCall;
    try {
      const overview = await api.getFriends();
      if (generation !== this.#accountGeneration || call !== this.#friendsCall) return;
      this.friends = overview;
      this.friendsOffline = false;
    } catch {
      if (generation !== this.#accountGeneration || call !== this.#friendsCall) return;
      this.friendsOffline = true;
    }
  }

  /** Asks whether this account already requested access to the games. Without an answer the button just stays. */
  async loadGamesAccess(): Promise<void> {
    if (!this.account?.signedIn || this.offlineMode || this.requestingAccess) return;
    const call = ++this.#accessCall;
    try {
      const access = await api.gamesAccess();
      if (call === this.#accessCall) this.gamesAccess = access;
    } catch {
      // The request itself says what is wrong.
    }
  }

  async requestGamesAccess(): Promise<void> {
    if (this.requestingAccess) return;
    const call = ++this.#accessCall;
    this.requestingAccess = true;
    this.dismissNotice();
    try {
      const access = await api.requestGamesAccess();
      if (call === this.#accessCall) this.gamesAccess = access;
    } catch (error) {
      if (call === this.#accessCall) this.showNotice(api.errorText(error));
    } finally {
      if (call === this.#accessCall) this.requestingAccess = false;
    }
  }

  /** A friend action finished: refresh the lists and let an open profile page reload. */
  friendActionDone(): void {
    this.socialTick += 1;
    void this.refreshFriends();
  }

  openFriends(): void {
    if (!this.signedIn || this.editingProfile) return;
    this.friendsOpen = true;
    void this.refreshFriends();
  }

  closeFriends(): void {
    this.friendsOpen = false;
  }

  // ---------- library ----------

  async claim(gameId: string): Promise<void> {
    try {
      this.library = await api.claimGame(gameId);
    } catch (error) {
      this.showNotice(api.errorText(error));
    }
  }

  // ---------- installs and downloads ----------

  install(gameId: string): void {
    const game = this.game(gameId);
    if (!game || game.status !== "available" || this.activeDownload(gameId)) return;
    const busy = this.downloads.some((job) => job.state === "downloading");
    this.downloads = [
      {
        gameId,
        version: game.version,
        isUpdate: this.installation(gameId) !== undefined,
        phase: "game",
        totalBytes: game.sizeBytes,
        doneBytes: 0,
        bytesPerSecond: 0,
        state: "queued",
        error: null,
        finishedAt: null,
      },
      ...this.downloads.filter((job) => job.gameId !== gameId || job.state === "done"),
    ];
    if (!busy) void this.#start(gameId);
  }

  pause(gameId: string): void {
    const job = this.activeDownload(gameId);
    if (!job) return;
    if (job.state === "downloading") {
      void api.pauseInstall(gameId);
    } else if (job.state === "queued") {
      this.#updateJob(gameId, { state: "paused" });
    }
  }

  resume(gameId: string): void {
    const job = this.activeDownload(gameId);
    if (!job || job.state === "downloading") return;
    const busy = this.downloads.some((candidate) => candidate.state === "downloading");
    this.#updateJob(gameId, { state: "queued", error: null });
    if (!busy) void this.#start(gameId);
  }

  cancel(gameId: string): void {
    const job = this.activeDownload(gameId);
    if (!job) return;
    void api.cancelInstall(gameId);
    if (job.state !== "downloading") {
      this.downloads = this.downloads.filter(
        (candidate) => !(candidate.gameId === gameId && candidate.state !== "done"),
      );
    }
  }

  clearFinishedDownloads(): void {
    this.downloads = this.downloads.filter((job) => job.state !== "done");
  }

  async uninstall(gameId: string): Promise<void> {
    // A waiting update would bring it straight back.
    const job = this.activeDownload(gameId);
    if (job?.state === "downloading") {
      this.showNotice("Das lädt gerade. Brich es zuerst unter Downloads ab.");
      return;
    }
    if (job) this.cancel(gameId);
    try {
      await api.uninstallGame(gameId);
      this.installs = this.installs.filter((install) => install.gameId !== gameId);
    } catch (error) {
      this.showNotice(api.errorText(error));
    }
  }

  // ---------- playing ----------

  async play(gameId: string): Promise<void> {
    // A second click while the first start still waits (for the sign-in token) does nothing.
    if (this.running || this.#launching) return;
    this.#launching = true;
    try {
      const info = await api.launchGame(gameId);
      this.running = { gameId: info.gameId, startedAt: Date.now() - info.elapsedSeconds * 1000 };
      this.#syncClock();
    } catch (error) {
      this.showNotice(api.errorText(error));
    } finally {
      this.#launching = false;
    }
  }

  /** Software runs next to everything else: no playtime, no waiting for a game. */
  async startSoftware(gameId: string): Promise<void> {
    try {
      await api.launchSoftware(gameId);
    } catch (error) {
      this.showNotice(api.errorText(error));
    }
  }

  async stop(): Promise<void> {
    try {
      await api.stopGame();
    } catch (error) {
      this.showNotice(api.errorText(error));
    }
  }

  // ---------- internals ----------

  #showCatalog(view: CatalogView): void {
    this.catalog = view.games;
    this.software = view.software;
  }

  async #start(gameId: string): Promise<void> {
    this.#updateJob(gameId, { state: "downloading", error: null });
    try {
      const installation = await api.installGame(gameId);
      this.installs = [...this.installs.filter((i) => i.gameId !== gameId), installation];
      this.#updateJob(gameId, {
        state: "done",
        phase: "done",
        bytesPerSecond: 0,
        finishedAt: new Date().toISOString(),
      });
    } catch (error) {
      const text = api.errorText(error);
      if (text === api.PAUSED) {
        this.#updateJob(gameId, { state: "paused", bytesPerSecond: 0 });
      } else if (text === api.CANCELLED) {
        this.downloads = this.downloads.filter((job) => !(job.gameId === gameId && job.state !== "done"));
      } else {
        this.#updateJob(gameId, { state: "failed", bytesPerSecond: 0, error: text });
        const name = this.game(gameId)?.name ?? gameId;
        this.showNotice(`${name}: ${text}`);
        // The file may have been replaced since the last look at the shop; the next try needs
        // its new checksum.
        void this.refreshCatalog();
      }
    }
    const next = this.downloads.findLast((job) => job.state === "queued");
    if (next && !this.downloads.some((job) => job.state === "downloading")) {
      void this.#start(next.gameId);
    }
  }

  #onProgress(progress: InstallProgress): void {
    if (progress.phase === "done") return;
    this.#updateJob(progress.gameId, {
      phase: progress.phase,
      doneBytes: progress.doneBytes,
      totalBytes: progress.totalBytes,
      bytesPerSecond: progress.bytesPerSecond,
    });
  }

  #updateJob(gameId: string, change: Partial<DownloadJob>): void {
    this.downloads = this.downloads.map((job) =>
      job.gameId === gameId && job.state !== "done" ? { ...job, ...change } : job,
    );
  }

  /**
   * Takes over the answer of a login or a switch. Rust reports the new account by event while the
   * command still syncs; if that happened, the answer must not reset what the player did since.
   * Without it the answer counts as a swap: two accounts can have the same status.
   */
  async #onAnswer(status: AccountStatus, playerChangesBefore: number): Promise<void> {
    const reported = this.#playerChanges !== playerChangesBefore && this.account?.username === status.username;
    if (!reported) this.dialog = null;
    await this.#onAccount(status, !reported);
  }

  /**
   * Takes over an account status. `swapped`: the window itself just signed in or switched, so this
   * is another account even when the status looks the same.
   */
  async #onAccount(status: AccountStatus, swapped = false): Promise<void> {
    const before = this.account;
    const changed = swapped || status.signedIn !== (before?.signedIn ?? false) || status.username !== before?.username;
    // Another player, not just a name that arrived after the sign-in.
    const otherPlayer =
      swapped ||
      (before !== null &&
        (status.signedIn !== before.signedIn || (before.username !== null && status.username !== before.username)));
    const wentOnline = (before?.offlineMode ?? false) && !status.offlineMode;
    if (changed) {
      this.#accountGeneration += 1;
      this.#friendsCall += 1;
      this.#accessCall += 1;
      this.gamesAccess = null;
      this.requestingAccess = false;
    }
    this.account = status;
    if (this.settings) this.settings = { ...this.settings, offlineMode: status.offlineMode };
    if (status.offlineMode) {
      this.#friendsCall += 1;
      this.friends = null;
      this.friendsOffline = false;
    }
    if (status.signedIn) {
      // A different player gets a fresh poll right away; the same player keeps the running timer.
      if (changed) {
        this.#friendsPoller.stop();
        this.friends = null;
        this.friendsOffline = false;
      }
      this.#friendsPoller.start();
      if (wentOnline && !changed) void this.refreshFriends();
    } else {
      // A sign-out, also one the server forced, closes the menu's dialog; the quit question stays.
      if (before?.signedIn) {
        this.dialog = null;
        // The sign-in page comes next; the settings page would take its place.
        if (this.route.name === "settings") this.route = { name: "library" };
      }
      this.#friendsPoller.stop();
      this.library = [];
      this.friends = null;
      this.friendsOffline = false;
      this.friendsOpen = false;
    }
    // At the very first status `init` loads the list and picks the page itself.
    if (changed && (swapped || before !== null)) void this.refreshAccounts();
    if (!otherPlayer) return;
    this.#playerChanges += 1;
    this.signInPrompt = null;
    this.friendsOpen = false;
    this.#lastSelectedGameId = null;
    if (status.signedIn) await this.#showHome();
  }

  /** The library of the account that just became active, or the shop when it is empty. */
  async #showHome(): Promise<void> {
    const call = ++this.#homeCall;
    let library: LibraryEntry[] = [];
    try {
      library = await api.getLibrary();
    } catch (error) {
      this.showNotice(api.errorText(error));
    }
    if (call !== this.#homeCall || !this.account?.signedIn) return;
    this.library = library;
    this.route = library.length === 0 ? { name: "shop" } : { name: "library" };
  }

  #replaceEntry(entry: LibraryEntry): void {
    this.library = this.library.map((existing) => (existing.gameId === entry.gameId ? entry : existing));
  }

  /** Ticks once a second only while a game runs, for the session timer. */
  #syncClock(): void {
    if (this.running && !this.#clock) {
      this.#clock = setInterval(() => (this.now = Date.now()), 1000);
    } else if (!this.running && this.#clock) {
      clearInterval(this.#clock);
      this.#clock = null;
    }
  }
}

export const launcher = new Launcher();
