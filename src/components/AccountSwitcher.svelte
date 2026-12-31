<script lang="ts">
  import { onMount } from "svelte";
  import { launcher } from "../lib/launcher.svelte";
  import type { KnownAccount } from "../lib/types";
  import Avatar from "./Avatar.svelte";
  import Dialog from "./Dialog.svelte";
  import Icon from "./Icon.svelte";
  import { askForget } from "./MenuDialogs.svelte";

  let { onclose }: { onclose: () => void } = $props();

  /** The account being switched to. */
  let switching = $state<string | null>(null);
  let error = $state<string | null>(null);

  const active = $derived(launcher.accounts.find((account) => account.active) ?? null);
  // Rust lists them last used first.
  const sleeping = $derived(launcher.accounts.filter((account) => !account.active));

  // `pending` and `canSwitch` may have changed since the list was loaded.
  onMount(() => void launcher.refreshAccounts());

  const nameOf = (account: KnownAccount) => account.username ?? account.email;
  const initialOf = (account: KnownAccount) => nameOf(account).charAt(0).toUpperCase();

  async function pick(account: KnownAccount): Promise<void> {
    if (switching) return;
    switching = account.userId;
    error = null;
    // Null: switched, or the sign-in page opened because the saved sign-in has ended. Either way the
    // page changes, which closes the friends sidebar (as `navigate` does).
    const answer = await launcher.switchAccount(account.userId);
    switching = null;
    if (answer === null) {
      launcher.closeFriends();
      onclose();
    } else {
      error = answer;
    }
  }

  function add(): void {
    launcher.addAccount();
    launcher.closeFriends();
    onclose();
  }

  function close(): void {
    if (!switching) onclose();
  }
</script>

<Dialog title="Konto wechseln" onclose={close}>
  <ul class="accounts" aria-busy={switching !== null}>
    {#if active}
      <li class="row current">
        <span class="who">
          {#if launcher.friends?.me}
            <Avatar person={launcher.friends.me} size={32} />
          {:else}
            <span class="initial" aria-hidden="true">{initialOf(active)}</span>
          {/if}
          <span class="name">{nameOf(active)}</span>
        </span>
        <span class="state"><span class="dot" aria-hidden="true">●</span> angemeldet</span>
      </li>
    {/if}
    {#each sleeping as account (account.userId)}
      <li class="row">
        <button class="who pick" disabled={switching !== null} onclick={() => pick(account)}>
          <span class="initial" aria-hidden="true">{initialOf(account)}</span>
          <span class="name">{nameOf(account)}</span>
          {#if switching === account.userId}
            <span class="state">Wird gewechselt …</span>
          {/if}
        </button>
        <button
          class="forget"
          aria-label="{nameOf(account)} von diesem PC entfernen"
          disabled={switching !== null}
          onclick={() => askForget(account)}
        >
          <Icon name="close" size={14} />
        </button>
      </li>
    {/each}
    <li class="row">
      <button class="who pick" disabled={switching !== null} onclick={add}>
        <span class="initial plus" aria-hidden="true"><Icon name="plus" size={16} /></span>
        <span class="name">Anderes Konto hinzufügen</span>
      </button>
    </li>
  </ul>

  {#if error}
    <p class="error" role="alert">{error}</p>
  {/if}

  {#snippet actions()}
    <button class="btn btn-ghost" disabled={switching !== null} onclick={close}>Schließen</button>
  {/snippet}
</Dialog>

<style>
  .accounts {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin: 0 -8px;
    padding: 0;
    list-style: none;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .who {
    display: flex;
    align-items: center;
    gap: 12px;
    flex: 1;
    min-width: 0;
    min-height: 48px;
    padding: 0 8px;
    border-radius: var(--radius);
    text-align: left;
    color: var(--text);
  }

  .current .who {
    padding-right: 0;
  }

  .pick {
    transition: background-color 120ms var(--ease);
  }

  .pick:hover:not(:disabled) {
    background: var(--panel-hover);
  }

  .pick:disabled {
    cursor: default;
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

  .initial.plus {
    background: rgba(244, 244, 245, 0.06);
    color: var(--text-3);
    box-shadow: inset 0 0 0 1px var(--line);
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
    flex-shrink: 0;
    padding-right: 8px;
    font-size: 12px;
    color: var(--text-3);
  }

  .dot {
    color: var(--accent);
  }

  .forget {
    display: grid;
    place-items: center;
    flex-shrink: 0;
    width: 32px;
    height: 32px;
    margin-right: 8px;
    border-radius: 8px;
    color: var(--text-4);
    transition: background-color 120ms var(--ease);
  }

  .forget:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.08);
    color: var(--text);
  }

  .forget:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .error {
    margin-top: 12px;
    padding: 10px 12px;
    border-radius: var(--radius);
    font-size: 13px;
    color: #fecaca;
    background: #2a1416;
    box-shadow: inset 0 0 0 1px rgba(248, 113, 113, 0.35);
  }
</style>
