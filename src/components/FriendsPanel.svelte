<script lang="ts">
  import { onMount, type Snippet } from "svelte";
  import { SvelteSet } from "svelte/reactivity";
  import { fade, fly } from "svelte/transition";
  import * as api from "../lib/api";
  import { launcher } from "../lib/launcher.svelte";
  import { relationAfter, type FriendActionKind } from "../lib/profile-logic";
  import type { Person, SearchHit } from "../lib/types";
  import Avatar from "./Avatar.svelte";
  import Icon from "./Icon.svelte";

  const MIN_QUERY = 3;
  const DEBOUNCE_MS = 300;
  const FOCUSABLE = "button:not([disabled]), input:not([disabled])";

  let panel: HTMLElement;
  // Not there in offline mode.
  let input = $state<HTMLInputElement>();

  let query = $state("");
  // Hits remember the query they answer; they only show while it is still the current one.
  let found = $state<{ query: string; hits: SearchHit[] } | null>(null);
  // A search or action error stays inside the panel and never hides the lists.
  let searchError = $state<string | null>(null);
  const pending = new SvelteSet<string>();
  // Plain counter: only the newest search may show its answer.
  let searchTicket = 0;

  const trimmed = $derived(query.trim());
  const current = $derived(trimmed.length >= MIN_QUERY && found?.query === trimmed ? found : null);
  const overview = $derived(launcher.friends);

  onMount(() => (input ?? panel.querySelector<HTMLElement>(FOCUSABLE))?.focus());

  $effect(() => {
    const text = trimmed;
    const mine = ++searchTicket;
    if (text.length < MIN_QUERY) {
      searchError = null;
      return;
    }
    const timer = setTimeout(async () => {
      try {
        const hits = await api.searchPlayers(text);
        if (mine !== searchTicket) return;
        found = { query: text, hits: hits.filter((hit) => hit.relation !== "self") };
        searchError = null;
      } catch (error) {
        if (mine !== searchTicket) return;
        searchError = api.errorText(error);
      }
    }, DEBOUNCE_MS);
    return () => {
      clearTimeout(timer);
      // Also invalidates a search that is already running.
      searchTicket += 1;
    };
  });

  async function run(username: string, action: FriendActionKind): Promise<void> {
    if (pending.has(username)) return;
    pending.add(username);
    try {
      const returned = await api.friendAction(username, action);
      const relation = relationAfter(action, returned);
      if (found) {
        found = { ...found, hits: found.hits.map((hit) => (hit.username === username ? { ...hit, relation } : hit)) };
      }
    } catch (error) {
      launcher.showNotice(api.errorText(error));
    } finally {
      pending.delete(username);
      // Either way follow the server: the other side may have changed the lists.
      launcher.friendActionDone();
    }
  }

  function openProfile(person: Person): void {
    launcher.navigate({ name: "profile", username: person.username });
    launcher.closeFriends();
  }

  // Bubble phase on window: a dialog on top (capture phase, stops the event) gets Esc first.
  function onwindowkeydown(event: KeyboardEvent): void {
    if (event.key === "Escape") launcher.closeFriends();
  }

  // Keep Tab inside the panel.
  function onpanelkeydown(event: KeyboardEvent): void {
    if (event.key !== "Tab") return;
    const items = panel.querySelectorAll<HTMLElement>(FOCUSABLE);
    const first = items[0];
    const last = items[items.length - 1];
    if (!first || !last) return;
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  }
</script>

<svelte:window onkeydown={onwindowkeydown} />

<div class="layer">
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="backdrop" transition:fade|global={{ duration: 150 }} onclick={() => launcher.closeFriends()}></div>
  <div
    bind:this={panel}
    class="panel scroll"
    role="dialog"
    aria-modal="true"
    aria-labelledby="friends-title"
    tabindex="-1"
    onkeydown={onpanelkeydown}
    transition:fly|global={{ x: 290, duration: 200 }}
  >
    <div class="top">
      <h2 id="friends-title">Freunde</h2>
      <button class="close" aria-label="Schließen" onclick={() => launcher.closeFriends()}>
        <Icon name="close" size={16} />
      </button>
    </div>

    {#if launcher.offlineMode}
      <!-- Friends and the search need the GameNest server. -->
      <p class="dim">Im Offline-Modus siehst du deine Freunde nicht.</p>
    {:else}
      <input
        bind:this={input}
        bind:value={query}
        type="search"
        placeholder="Spieler suchen …"
        aria-label="Spieler suchen"
        autocomplete="off"
      />
      <p class="hint">Mindestens 3 Zeichen</p>

      {#if searchError}
        <p class="error" role="alert">{searchError}</p>
      {/if}

      {#if trimmed.length >= MIN_QUERY && current}
        {#if current.hits.length > 0}
          <ul>
            {#each current.hits as hit (hit.userId)}
              {@render row(hit, hitControls)}
            {/each}
          </ul>
        {:else}
          <p class="dim">Niemand gefunden.</p>
        {/if}
      {/if}

      {#if launcher.friendsOffline}
        <p class="offline">Offline</p>
      {/if}

      {#if overview}
        {#if overview.incoming.length > 0}
          <h3>Anfragen</h3>
          <ul>
            {#each overview.incoming as person (person.userId)}
              {@render row(person, incomingControls)}
            {/each}
          </ul>
        {/if}
        {#if overview.outgoing.length > 0}
          <h3>Gesendet</h3>
          <ul>
            {#each overview.outgoing as person (person.userId)}
              {@render row(person, outgoingControls)}
            {/each}
          </ul>
        {/if}
        <h3>Freunde</h3>
        {#if overview.friends.length > 0}
          <ul>
            {#each overview.friends as person (person.userId)}
              {@render row(person, null)}
            {/each}
          </ul>
        {:else}
          <p class="dim">Noch keine Freunde. Such oben nach einem Namen.</p>
        {/if}
      {:else if !launcher.friendsOffline}
        <p class="dim">Wird geladen …</p>
      {/if}
    {/if}
  </div>
</div>

{#snippet row(person: Person, controls: Snippet<[Person]> | null)}
  <li>
    <Avatar {person} size={28} />
    <button class="name" onclick={() => openProfile(person)}>{person.username}</button>
    {#if controls}
      <div class="controls">{@render controls(person)}</div>
    {/if}
  </li>
{/snippet}

{#snippet hitControls(person: Person)}
  {@const hit = person as SearchHit}
  {#if hit.relation === "none"}
    <button class="btn btn-sm btn-primary" disabled={pending.has(hit.username)} onclick={() => run(hit.username, "request")}>
      Hinzufügen
    </button>
  {:else if hit.relation === "incoming"}
    <button class="btn btn-sm btn-primary" disabled={pending.has(hit.username)} onclick={() => run(hit.username, "accept")}>
      Annehmen
    </button>
  {:else}
    <span class="state">{hit.relation === "friend" ? "✓ Befreundet" : "Anfrage gesendet"}</span>
  {/if}
{/snippet}

{#snippet incomingControls(person: Person)}
  <button
    class="btn btn-sm btn-primary"
    aria-label="Annehmen: {person.username}"
    disabled={pending.has(person.username)}
    onclick={() => run(person.username, "accept")}>✓</button
  >
  <button
    class="btn btn-sm btn-secondary"
    aria-label="Ablehnen: {person.username}"
    disabled={pending.has(person.username)}
    onclick={() => run(person.username, "decline")}>✕</button
  >
{/snippet}

{#snippet outgoingControls(person: Person)}
  <button
    class="btn btn-sm btn-secondary"
    aria-label="Zurückziehen: {person.username}"
    disabled={pending.has(person.username)}
    onclick={() => run(person.username, "cancel")}>Zurückziehen</button
  >
{/snippet}

<style>
  .layer {
    position: absolute;
    inset: 0;
    z-index: 15;
    overflow: hidden;
  }

  .backdrop {
    position: absolute;
    inset: 0;
    background: rgba(0, 0, 0, 0.55);
  }

  .panel {
    position: absolute;
    top: 0;
    right: 0;
    bottom: 0;
    width: 290px;
    max-width: 100%;
    padding: 16px;
    background: var(--bg-raised);
    border-left: 1px solid var(--line);
    box-shadow: -12px 0 32px rgba(0, 0, 0, 0.45);
  }

  .top {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  h2 {
    font-size: 18px;
  }

  h3 {
    margin: 20px 0 4px;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--text-4);
  }

  .close {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border-radius: 8px;
    color: var(--text-3);
  }

  .close:hover {
    background: rgba(255, 255, 255, 0.08);
    color: var(--text);
  }

  input {
    width: 100%;
    height: 38px;
    margin-top: 14px;
    padding: 0 12px;
    border-radius: var(--radius);
    background: var(--panel);
    box-shadow: inset 0 0 0 1px var(--line);
  }

  input::placeholder {
    color: var(--text-4);
  }

  .hint {
    margin-top: 4px;
    font-size: 12px;
    color: var(--text-4);
  }

  .error {
    margin-top: 10px;
    font-size: 13px;
    color: var(--danger);
  }

  .offline {
    display: inline-block;
    margin-top: 14px;
    padding: 3px 8px;
    border-radius: 6px;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.04em;
    color: #fbbf24;
    background: rgba(251, 191, 36, 0.1);
    border: 1px solid rgba(251, 191, 36, 0.25);
  }

  .dim {
    margin-top: 10px;
    font-size: 13px;
    color: var(--text-3);
  }

  ul {
    margin: 6px 0 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 5px 0;
  }

  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-align: left;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 14px;
    color: var(--text);
  }

  .name:hover {
    text-decoration: underline;
  }

  .controls {
    display: flex;
    flex-shrink: 0;
    gap: 6px;
  }

  .controls :global(.btn) {
    padding: 0 10px;
  }

  .controls :global(.btn:disabled) {
    opacity: 0.6;
    cursor: default;
  }

  .state {
    font-size: 12px;
    color: var(--text-3);
  }
</style>
