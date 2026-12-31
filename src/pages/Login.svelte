<script lang="ts">
  import { launcher } from "../lib/launcher.svelte";
  import * as api from "../lib/api";
  import type { KnownAccount } from "../lib/types";
  import HexMark from "../components/HexMark.svelte";

  // Filled in by a sign-in prompt (an ended sign-in) or a tile without saved sign-in; the player can
  // still change it.
  let email = $derived(launcher.signInPrompt?.email ?? "");
  let password = $state("");
  let busy = $state(false);
  let error = $state<string | null>(null);
  let passwordField = $state<HTMLInputElement>();

  // The remembered accounts besides the active one, last used first.
  const sleeping = $derived(launcher.accounts.filter((account) => !account.active));
  const reason = $derived(launcher.signInPrompt?.reason ?? null);

  const nameOf = (account: KnownAccount) => account.username ?? account.email;

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (busy) return;
    if (!email.trim() || !password) {
      error = "Bitte gib E-Mail und Passwort ein.";
      return;
    }
    busy = true;
    error = null;
    error = await launcher.login(email, password);
    busy = false;
    if (!error) password = "";
  }

  /** A tile: switches when the account still has its sign-in, otherwise asks for its password. */
  async function pick(account: KnownAccount): Promise<void> {
    if (busy) return;
    error = null;
    if (!account.canSwitch) {
      email = account.email;
      password = "";
      passwordField?.focus();
      return;
    }
    busy = true;
    error = await launcher.switchAccount(account.userId);
    busy = false;
  }

  async function goOnline(): Promise<void> {
    if (busy) return;
    busy = true;
    error = await launcher.setOfflineMode(false);
    busy = false;
  }

  function open(page: "signup" | "reset"): void {
    api.openWebsite(page).catch((failure) => (error = api.errorText(failure)));
  }
</script>

<div class="page">
  <div class="column">
    {#if sleeping.length > 0}
      <section class="known" aria-labelledby="known-title">
        <h2 id="known-title" class="eyebrow">Zuletzt auf diesem PC</h2>
        <div class="tiles">
          {#each sleeping as account (account.userId)}
            <button class="tile" disabled={busy} onclick={() => pick(account)}>
              <span class="initial" aria-hidden="true">{nameOf(account).charAt(0).toUpperCase()}</span>
              <span class="tile-name">{nameOf(account)}</span>
            </button>
          {/each}
        </div>
      </section>
    {/if}

    {#if launcher.offlineMode}
      <div class="card" aria-busy={busy}>
        <HexMark size={40} />
        <h1>Anmelden</h1>
        <p class="sub">Zum Anmelden musst du online sein.</p>
        {#if error}
          <p class="error" role="alert">{error}</p>
        {/if}
        <div class="buttons">
          <button class="btn btn-primary btn-lg" disabled={busy} onclick={goOnline}>Online gehen</button>
          {#if launcher.signedIn}
            <button class="btn btn-ghost btn-lg" disabled={busy} onclick={() => launcher.cancelSignIn()}>
              Abbrechen
            </button>
          {/if}
        </div>
      </div>
    {:else}
      <form class="card" onsubmit={submit} novalidate aria-busy={busy}>
        <HexMark size={40} />
        <h1>Anmelden</h1>
        <p class="sub">Mit deinem GameNest-Konto, demselben wie auf gamenest.cc und in der GameNest-App.</p>

        {#if reason}
          <p class="reason" role="status">{reason}</p>
        {/if}

        <label>
          <span>E-Mail</span>
          <input type="email" autocomplete="username" spellcheck="false" bind:value={email} disabled={busy} />
        </label>
        <label>
          <span>Passwort</span>
          <input
            bind:this={passwordField}
            type="password"
            autocomplete="current-password"
            bind:value={password}
            disabled={busy}
          />
        </label>

        {#if error}
          <p class="error" role="alert">{error}</p>
        {/if}

        <div class="buttons">
          <button class="btn btn-primary btn-lg" type="submit" disabled={busy}>Anmelden</button>
          {#if launcher.signedIn}
            <button type="button" class="btn btn-ghost btn-lg" disabled={busy} onclick={() => launcher.cancelSignIn()}>
              Abbrechen
            </button>
          {/if}
        </div>

        <div class="links">
          <button type="button" class="link" onclick={() => open("signup")} disabled={busy}>Konto erstellen</button>
          <button type="button" class="link" onclick={() => open("reset")} disabled={busy}>Passwort vergessen</button>
        </div>
      </form>
    {/if}
  </div>
</div>

<style>
  .page {
    display: grid;
    height: 100%;
    padding: 32px;
    overflow-y: auto;
  }

  /* Auto margins centre it and still let a tall page scroll to its top. */
  .column {
    margin: auto;
    display: flex;
    flex-direction: column;
    gap: 20px;
    width: min(400px, 100%);
  }

  .known h2 {
    margin-bottom: 10px;
  }

  .tiles {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 10px;
  }

  .tile {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    min-width: 0;
    padding: 14px 10px 12px;
    border-radius: var(--radius);
    background: var(--panel);
    box-shadow: inset 0 0 0 1px var(--line-soft);
    transition: background-color 120ms var(--ease);
  }

  .tile:hover:not(:disabled) {
    background: var(--panel-hover);
  }

  .tile:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .initial {
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: 50%;
    font-size: 17px;
    font-weight: 700;
    background: var(--accent-soft);
    color: var(--accent);
    box-shadow: inset 0 0 0 1px var(--accent-line);
  }

  .tile-name {
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 13px;
    font-weight: 500;
    color: var(--text-2);
  }

  .card {
    display: flex;
    flex-direction: column;
    gap: 16px;
    padding: 36px 32px 28px;
    border-radius: var(--radius-lg);
    background: var(--panel);
    box-shadow:
      inset 0 0 0 1px var(--line-soft),
      0 24px 60px rgba(0, 0, 0, 0.35);
  }

  h1 {
    font-size: 30px;
    margin-top: 4px;
  }

  .sub {
    margin-top: -8px;
    color: var(--text-3);
  }

  .reason {
    padding: 10px 12px;
    border-radius: var(--radius);
    font-size: 13px;
    color: var(--text-2);
    background: var(--accent-soft);
    box-shadow: inset 0 0 0 1px var(--accent-line);
  }

  label {
    display: flex;
    flex-direction: column;
    gap: 6px;
    font-size: 13px;
    font-weight: 500;
    color: var(--text-2);
  }

  input {
    height: 42px;
    padding: 0 12px;
    border: 0;
    border-radius: var(--radius);
    background: var(--bg-raised);
    box-shadow: inset 0 0 0 1px var(--line);
    font-size: 14px;
    user-select: text;
    transition: box-shadow 120ms var(--ease);
  }

  input:focus {
    outline: none;
    box-shadow: inset 0 0 0 1px var(--accent-line);
  }

  input:disabled {
    opacity: 0.6;
  }

  .error {
    padding: 10px 12px;
    border-radius: var(--radius);
    font-size: 13px;
    color: #fecaca;
    background: #2a1416;
    box-shadow: inset 0 0 0 1px rgba(248, 113, 113, 0.35);
  }

  .buttons {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .btn:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .links {
    display: flex;
    justify-content: space-between;
    margin-top: 2px;
  }

  .link {
    font-size: 13px;
    color: var(--text-3);
  }

  .link:hover:not(:disabled) {
    color: var(--accent);
  }
</style>
