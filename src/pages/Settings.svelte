<script module lang="ts">
  import * as api from "../lib/api";
  import { launcher } from "../lib/launcher.svelte";
  import type { StorageInfo } from "../lib/types";

  // Kept between visits, so the page shows the last answer while it asks again.
  let storage = $state<StorageInfo | null>(null);
  let storageError = $state<string | null>(null);
  let folderError = $state<string | null>(null);
  let version = $state<string | null>(null);
  let versionError = $state<string | null>(null);
  let offlineBusy = $state(false);
  let offlineError = $state<string | null>(null);

  export async function loadStorage(): Promise<void> {
    storageError = null;
    try {
      storage = await api.storageInfo();
    } catch (error) {
      storageError = api.errorText(error);
    }
  }

  export async function loadVersion(): Promise<void> {
    versionError = null;
    try {
      version = await api.launcherVersion();
    } catch (error) {
      versionError = api.errorText(error);
    }
  }

  export async function openFolder(): Promise<void> {
    folderError = null;
    try {
      await api.openGamesFolder();
    } catch (error) {
      folderError = api.errorText(error);
    }
  }

  /** The offline switch acts at once; the sentence under it says what that means. */
  export async function switchOffline(on: boolean): Promise<void> {
    if (offlineBusy) return;
    offlineBusy = true;
    offlineError = null;
    const failure = await launcher.setOfflineMode(on);
    offlineBusy = false;
    if (failure === null) return;
    // The player may have left meanwhile: the error must not get lost with the page.
    if (launcher.route.name === "settings" && !launcher.signInPrompt) offlineError = failure;
    else launcher.showNotice(failure);
  }
</script>

<script lang="ts">
  import { onMount } from "svelte";
  import Avatar from "../components/Avatar.svelte";
  import { askForget } from "../components/MenuDialogs.svelte";
  import { formatBytes } from "../lib/format";
  import type { KnownAccount } from "../lib/types";

  const active = $derived(launcher.accounts.find((account) => account.active) ?? null);
  // Rust lists them last used first.
  const sleeping = $derived(launcher.accounts.filter((account) => !account.active));
  const minimize = $derived(launcher.settings?.minimizeOnPlay ?? true);

  const nameOf = (account: KnownAccount) => account.username ?? account.email;
  const initialOf = (account: KnownAccount) => nameOf(account).charAt(0).toUpperCase();

  onMount(() => {
    offlineError = null;
    folderError = null;
    void loadStorage();
    void loadVersion();
    // `pending` may have changed since the list was loaded.
    if (launcher.signedIn) void launcher.refreshAccounts();
  });
</script>

<div class="page scroll">
  <div class="column">
    {#if !launcher.signedIn}
      <!-- The title bar has no tabs while signed out: this is the way back. -->
      <button class="btn btn-secondary back" onclick={() => launcher.navigate({ name: "library" })}>
        Zur Anmeldung
      </button>
    {/if}

    <h1>Einstellungen</h1>

    {#if launcher.signedIn}
      <section aria-labelledby="settings-accounts">
        <h2 id="settings-accounts" class="eyebrow">Konten auf diesem PC</h2>
        <div class="card">
          <ul class="accounts">
            {#if active}
              <li class="row">
                {#if launcher.friends?.me}
                  <Avatar person={launcher.friends.me} size={32} />
                {:else}
                  <span class="initial" aria-hidden="true">{initialOf(active)}</span>
                {/if}
                <span class="name">{nameOf(active)}</span>
                <span class="state"><span class="dot" aria-hidden="true">●</span> angemeldet</span>
              </li>
            {/if}
            {#each sleeping as account (account.userId)}
              <li class="row">
                <span class="initial" aria-hidden="true">{initialOf(account)}</span>
                <span class="name">{nameOf(account)}</span>
                <button
                  class="btn btn-ghost btn-sm"
                  aria-label="{nameOf(account)} vergessen"
                  onclick={() => askForget(account)}
                >
                  Vergessen
                </button>
              </li>
            {/each}
          </ul>
          <div class="buttons">
            <button class="btn btn-secondary" onclick={() => launcher.openDialog("switch")}>
              Account wechseln …
            </button>
            <button class="btn btn-ghost" onclick={() => launcher.openDialog("signout")}>Abmelden …</button>
          </div>
        </div>
      </section>
    {/if}

    <section aria-labelledby="settings-connection">
      <h2 id="settings-connection" class="eyebrow">Verbindung</h2>
      <div class="card">
        <div class="setting">
          <div class="text">
            <span id="offline-label" class="label">Offline-Modus</span>
            <p id="offline-hint" class="hint">
              Im Offline-Modus spricht der Launcher nicht mit dem GameNest-Server. Spielzeit und Erfolge werden
              gesammelt und gesendet, sobald du wieder online gehst; Freunde und fremde Profile siehst du erst dann
              wieder.
            </p>
          </div>
          <button
            class="switch"
            role="switch"
            aria-checked={launcher.offlineMode}
            aria-labelledby="offline-label"
            aria-describedby="offline-hint"
            disabled={offlineBusy}
            onclick={() => switchOffline(!launcher.offlineMode)}
          >
            <span class="knob" aria-hidden="true"></span>
          </button>
        </div>
        {#if offlineError}
          <p class="error" role="alert">{offlineError}</p>
        {/if}
      </div>
    </section>

    <section aria-labelledby="settings-play">
      <h2 id="settings-play" class="eyebrow">Beim Spielen</h2>
      <div class="card">
        <div class="setting">
          <div class="text">
            <span id="minimize-label" class="label">Launcher beim Spielstart minimieren</span>
            <p id="minimize-hint" class="hint">Ausgeschaltet bleibt der Launcher beim Spielstart, wie er ist.</p>
          </div>
          <button
            class="switch"
            role="switch"
            aria-checked={minimize}
            aria-labelledby="minimize-label"
            aria-describedby="minimize-hint"
            disabled={launcher.settings === null}
            onclick={() => launcher.setMinimizeOnPlay(!minimize)}
          >
            <span class="knob" aria-hidden="true"></span>
          </button>
        </div>
      </div>
    </section>

    <section aria-labelledby="settings-storage">
      <h2 id="settings-storage" class="eyebrow">Speicher</h2>
      <div class="card">
        <div class="setting">
          <div class="text">
            {#if storage}
              <span class="folder mono">{storage.folder}</span>
              <p class="hint">{formatBytes(storage.usedBytes)} belegt</p>
            {:else if !storageError}
              <p class="hint">Wird berechnet …</p>
            {/if}
          </div>
          <button class="btn btn-secondary" onclick={openFolder}>Ordner öffnen</button>
        </div>
        {#if storageError}
          <p class="error" role="alert">{storageError}</p>
        {/if}
        {#if folderError}
          <p class="error" role="alert">{folderError}</p>
        {/if}
      </div>
    </section>

    <section aria-labelledby="settings-launcher">
      <h2 id="settings-launcher" class="eyebrow">Launcher</h2>
      <div class="card">
        <div class="setting">
          <span class="label text">GameNest Studio {version ?? ""}</span>
          <button class="btn btn-secondary" onclick={() => launcher.openDialog("update")}>
            Nach Updates suchen …
          </button>
        </div>
        {#if versionError}
          <p class="error" role="alert">{versionError}</p>
        {/if}
      </div>
    </section>
  </div>
</div>

<style>
  .page {
    height: 100%;
    padding: 32px;
  }

  .column {
    display: flex;
    flex-direction: column;
    gap: 24px;
    width: min(640px, 100%);
    margin: 0 auto;
  }

  .back {
    align-self: flex-start;
  }

  h1 {
    font-size: 30px;
  }

  h2 {
    margin-bottom: 10px;
  }

  .card {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 16px 20px;
    border-radius: var(--radius-lg);
    background: var(--panel);
    box-shadow: inset 0 0 0 1px var(--line-soft);
  }

  .setting {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 20px;
  }

  .text {
    flex: 1;
    min-width: 0;
  }

  .label {
    font-weight: 500;
  }

  .hint {
    font-size: 13px;
    color: var(--text-3);
  }

  .folder {
    display: block;
    overflow-wrap: anywhere;
    font-size: 13px;
    user-select: text;
  }

  .accounts {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 44px;
  }

  .initial {
    display: grid;
    place-items: center;
    flex-shrink: 0;
    width: 32px;
    height: 32px;
    border-radius: 50%;
    font-size: 14px;
    font-weight: 700;
    background: var(--accent-soft);
    color: var(--accent);
    box-shadow: inset 0 0 0 1px var(--accent-line);
  }

  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 500;
  }

  .state {
    font-size: 12px;
    color: var(--text-3);
  }

  .dot {
    color: var(--accent);
  }

  .buttons {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .switch {
    flex-shrink: 0;
    width: 44px;
    height: 24px;
    padding: 3px;
    border-radius: 12px;
    background: rgba(244, 244, 245, 0.08);
    box-shadow: inset 0 0 0 1px var(--line);
    transition: background-color 120ms var(--ease);
  }

  .knob {
    display: block;
    width: 18px;
    height: 18px;
    border-radius: 50%;
    background: var(--text-3);
    transition: transform 120ms var(--ease);
  }

  .switch[aria-checked="true"] {
    background: var(--accent);
  }

  .switch[aria-checked="true"] .knob {
    background: var(--accent-ink);
    transform: translateX(20px);
  }

  .switch:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .error {
    padding: 10px 12px;
    border-radius: var(--radius);
    font-size: 13px;
    color: #fecaca;
    background: #2a1416;
    box-shadow: inset 0 0 0 1px rgba(248, 113, 113, 0.35);
  }
</style>
