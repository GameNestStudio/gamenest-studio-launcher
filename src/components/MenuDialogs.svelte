<script module lang="ts">
  import type { DownloadJob, KnownAccount } from "../lib/types";

  /** The sleeping account whose removal is being asked about, with the state of that question. */
  let forget = $state<{ account: KnownAccount; unsent: boolean; busy: boolean; error: string | null } | null>(
    null,
  );

  /** Asks whether to remove a sleeping account from this PC (the × in the account switcher). */
  export function askForget(account: KnownAccount): void {
    forget = { account, unsent: account.pending > 0, busy: false, error: null };
  }

  /**
   * The downloads Rust counts before an update (`state.jobs`): a job is there only while
   * `install_game` runs, which is `downloading` here. Queued jobs have not asked yet; paused, failed
   * and finished ones have returned, so they never block.
   */
  export function runningDownloads(jobs: DownloadJob[]): number {
    return jobs.filter((job) => job.state === "downloading").length;
  }

  /** Why „Jetzt installieren“ is off, in the words the Rust side uses when it refuses. */
  export function installBlocker(gameRunning: boolean, downloads: number): string | null {
    if (gameRunning) return "Beende zuerst das laufende Spiel, dann kann sich der Launcher aktualisieren.";
    if (downloads > 0) return "Warte, bis der Download fertig ist, dann kann sich der Launcher aktualisieren.";
    return null;
  }
</script>

<script lang="ts">
  import { untrack } from "svelte";
  import * as api from "../lib/api";
  import { launcher } from "../lib/launcher.svelte";
  import { quitText } from "../lib/menu";
  import AccountSwitcher from "./AccountSwitcher.svelte";
  import Dialog from "./Dialog.svelte";

  type Search =
    | { phase: "searching" }
    | { phase: "current"; version: string }
    | { phase: "available"; version: string }
    | { phase: "failed"; text: string };

  const UNSENT_WARNING = "Du hast noch Spielzeit, die nicht gesendet ist. Wenn du dich jetzt abmeldest, geht sie verloren.";
  const OFFLINE_QUESTION =
    "Offline gehen? Du bleibst angemeldet und kannst spielen. Der Launcher spricht nicht mehr mit dem " +
    "GameNest-Server: Spielzeit und Erfolge werden gesammelt und gesendet, sobald du wieder online gehst. " +
    "Freunde und fremde Profile siehst du erst dann wieder.";

  // State of the dialog named by `launcher.dialog`; it starts fresh each time one opens.
  let busy = $state(false);
  let unsent = $state(false);
  /** Why the last step of the open dialog failed, in the words of the Rust side. */
  let problem = $state<string | null>(null);
  let search = $state<Search>({ phase: "searching" });
  let installError = $state<string | null>(null);
  /** „Jetzt installieren“ worked: the installer is about to end this launcher. */
  let installStarted = $state(false);
  let quitting = $state(false);
  /** Bumped when another dialog opens: a late answer for the one before is dropped. */
  let opened = 0;

  const activeName = $derived(
    launcher.account?.username ?? launcher.accounts.find((account) => account.active)?.email ?? "Dein Konto",
  );
  const blocker = $derived(installBlocker(launcher.running !== null, runningDownloads(launcher.downloads)));
  const searchText = $derived.by(() => {
    switch (search.phase) {
      case "searching":
        return "Suche nach Updates …";
      case "current":
        return `GameNest Studio ist aktuell (Version ${search.version}).`;
      case "available":
        return `Version ${search.version} ist da. Der Launcher schließt sich kurz und startet neu.`;
      case "failed":
        return search.text;
    }
  });

  $effect.pre(() => {
    const name = launcher.dialog;
    untrack(() => {
      opened += 1;
      busy = false;
      unsent = false;
      problem = null;
      installError = null;
      installStarted = false;
      if (name === "update") void searchUpdate(opened);
    });
  });

  // Signed out (also by the server): the question about a sleeping account goes too.
  $effect(() => {
    if (!launcher.signedIn) forget = null;
  });

  function close(): void {
    if (!busy) launcher.closeDialog();
  }

  /**
   * Runs a step of the open dialog. The step answers null when done (the dialog closes), `true` to
   * stay as it is, or an error text: then the dialog stays open and shows it.
   */
  async function step(work: () => Promise<string | true | null>): Promise<void> {
    if (busy) return;
    const name = launcher.dialog;
    const mine = opened;
    busy = true;
    problem = null;
    let answer: string | true | null;
    try {
      answer = await work();
    } catch (error) {
      answer = api.errorText(error);
    }
    // The dialog went meanwhile (a sign-out closes it): the error must not get lost with it.
    if (launcher.dialog !== name || mine !== opened) {
      if (typeof answer === "string") launcher.showNotice(answer);
      return;
    }
    busy = false;
    if (answer === null) launcher.closeDialog();
    else if (answer !== true) problem = answer;
  }

  function signOut(force: boolean): Promise<void> {
    return step(async () => {
      const answer = await launcher.logout(force);
      if (answer !== "unsent") return answer;
      unsent = true;
      return true;
    });
  }

  function goOffline(): Promise<void> {
    return step(() => launcher.setOfflineMode(true));
  }

  async function searchUpdate(mine: number): Promise<void> {
    search = { phase: "searching" };
    try {
      const check = await api.checkLauncherUpdate();
      if (mine !== opened) return;
      search = check.available
        ? { phase: "available", version: check.available }
        : { phase: "current", version: check.current };
    } catch (error) {
      if (mine !== opened) return;
      search = { phase: "failed", text: api.errorText(error) };
    }
  }

  // On success the installer ends this launcher and starts the new one, so the button stays off.
  async function install(): Promise<void> {
    if (busy || installStarted || blocker) return;
    const mine = opened;
    busy = true;
    installError = null;
    try {
      await api.installLauncherUpdate();
      if (mine === opened) installStarted = true;
    } catch (error) {
      if (mine === opened) installError = api.errorText(error);
    }
    if (mine === opened) busy = false;
  }

  function closeForget(): void {
    if (!forget?.busy) forget = null;
  }

  async function confirmForget(): Promise<void> {
    const asked = forget;
    if (!asked || asked.busy) return;
    asked.busy = true;
    asked.error = null;
    const answer = await launcher.forgetAccount(asked.account.userId, asked.unsent);
    if (forget !== asked) {
      if (answer !== null && answer !== "unsent") launcher.showNotice(answer);
      return;
    }
    asked.busy = false;
    if (answer === null) forget = null;
    else if (answer === "unsent") asked.unsent = true;
    else asked.error = answer;
  }

  function dismissQuit(): void {
    if (!quitting) launcher.quitRequest = null;
  }

  async function quitAnyway(): Promise<void> {
    if (quitting) return;
    quitting = true;
    await launcher.forceQuit();
    quitting = false;
  }
</script>

{#if launcher.dialog === "switch"}
  <AccountSwitcher onclose={() => launcher.closeDialog()} />
{:else if launcher.dialog === "signout"}
  <Dialog title="Abmelden" onclose={close}>
    <p>Wirklich abmelden? {activeName} wird von diesem PC entfernt. Zum Wiederkommen brauchst du dein Passwort.</p>
    {#if unsent}
      <p class="warning" role="alert">{UNSENT_WARNING}</p>
    {/if}
    {#if problem}
      <p class="error" role="alert">{problem}</p>
    {/if}
    {#snippet actions()}
      <button class="btn btn-ghost" disabled={busy} onclick={close}>Abbrechen</button>
      <button class="btn danger" disabled={busy} onclick={() => signOut(unsent)}>
        {unsent ? "Trotzdem abmelden" : "Abmelden"}
      </button>
    {/snippet}
  </Dialog>
{:else if launcher.dialog === "offline"}
  <Dialog title="Offline gehen" onclose={close} wide>
    <p>{OFFLINE_QUESTION}</p>
    {#if problem}
      <p class="error" role="alert">{problem}</p>
    {/if}
    {#snippet actions()}
      <button class="btn btn-ghost" disabled={busy} onclick={close}>Abbrechen</button>
      <button class="btn btn-primary" disabled={busy} onclick={goOffline}>Offline gehen</button>
    {/snippet}
  </Dialog>
{:else if launcher.dialog === "update"}
  <Dialog title="Nach Launcher-Updates suchen" onclose={close}>
    <!-- One live region for every step of the search, so each answer is read out. -->
    <p role="status">{searchText}</p>
    {#if search.phase === "available"}
      {#if blocker}
        <p id="update-blocker" class="hint">{blocker}</p>
      {/if}
      {#if installError}
        <p class="error" role="alert">{installError}</p>
      {/if}
    {/if}
    <!-- The first button stays the same element, so it keeps the focus when the answer comes. -->
    {#snippet actions()}
      <button
        class="btn {search.phase === 'available' ? 'btn-ghost' : 'btn-secondary'}"
        disabled={busy}
        onclick={close}
      >
        {search.phase === "available" ? "Später" : "Schließen"}
      </button>
      {#if search.phase === "available"}
        <button
          class="btn btn-primary"
          disabled={busy || installStarted || blocker !== null}
          aria-describedby={blocker ? "update-blocker" : undefined}
          onclick={install}
        >
          Jetzt installieren
        </button>
      {/if}
    {/snippet}
  </Dialog>
{/if}

{#if forget && launcher.signedIn}
  {@const name = forget.account.username ?? forget.account.email}
  <Dialog title="Konto vergessen" onclose={closeForget}>
    <p>{name} von diesem PC entfernen? Du musst dich danach wieder mit Passwort anmelden.</p>
    {#if forget.unsent}
      <p class="warning" role="alert">{name} hat noch Spielzeit, die nicht gesendet ist. Wenn du das Konto jetzt entfernst, geht sie verloren.</p>
    {/if}
    {#if forget.error}
      <p class="error" role="alert">{forget.error}</p>
    {/if}
    {#snippet actions()}
      <button class="btn btn-ghost" disabled={forget?.busy} onclick={closeForget}>Abbrechen</button>
      <button class="btn danger" disabled={forget?.busy} onclick={confirmForget}>
        {forget?.unsent ? "Trotzdem entfernen" : "Entfernen"}
      </button>
    {/snippet}
  </Dialog>
{/if}

<!-- Last, so it lies above any other dialog. -->
{#if launcher.quitRequest}
  {@const request = launcher.quitRequest}
  <Dialog title="Beenden" onclose={dismissQuit}>
    <p>{quitText(request)}</p>
    {#snippet actions()}
      <button class="btn btn-ghost" disabled={quitting} onclick={dismissQuit}>Abbrechen</button>
      <button class="btn danger" disabled={quitting} onclick={quitAnyway}>Trotzdem beenden</button>
    {/snippet}
  </Dialog>
{/if}

<style>
  .warning {
    padding: 10px 12px;
    border-radius: var(--radius);
    font-size: 13px;
    color: #fcd34d;
    background: rgba(251, 191, 36, 0.08);
    box-shadow: inset 0 0 0 1px rgba(251, 191, 36, 0.22);
  }

  .hint {
    font-size: 13px;
    color: var(--text-3);
  }

  .error {
    padding: 10px 12px;
    border-radius: var(--radius);
    font-size: 13px;
    color: #fecaca;
    background: #2a1416;
    box-shadow: inset 0 0 0 1px rgba(248, 113, 113, 0.35);
  }

  .danger {
    background: rgba(248, 113, 113, 0.14);
    color: #fecaca;
    box-shadow: inset 0 0 0 1px rgba(248, 113, 113, 0.35);
  }

  .danger:hover:not(:disabled) {
    background: rgba(248, 113, 113, 0.22);
  }
</style>
