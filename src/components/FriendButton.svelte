<script lang="ts">
  import * as api from "../lib/api";
  import { launcher } from "../lib/launcher.svelte";
  import { relationAfter, type FriendActionKind } from "../lib/profile-logic";
  import type { Relation } from "../lib/types";
  import Icon from "./Icon.svelte";

  let {
    username,
    relation,
    onchange,
    onstale,
  }: {
    username: string;
    relation: Relation;
    onchange: (relation: Relation) => void;
    /** The action failed; the relation may have changed on the other side, so reload the view. */
    onstale?: () => void;
  } = $props();

  let busy = $state(false);
  let menuOpen = $state(false);

  async function run(action: FriendActionKind): Promise<void> {
    if (busy) return;
    busy = true;
    menuOpen = false;
    try {
      const returned = await api.friendAction(username, action);
      onchange(relationAfter(action, returned));
    } catch (error) {
      launcher.showNotice(api.errorText(error));
      onstale?.();
    } finally {
      busy = false;
      launcher.friendActionDone();
    }
  }

  function onkeydown(event: KeyboardEvent): void {
    if (event.key === "Escape" && menuOpen) {
      event.stopPropagation();
      menuOpen = false;
    }
  }
</script>

<svelte:window onclick={() => (menuOpen = false)} />

<div class="friend" {onkeydown} role="presentation">
  {#if relation === "none"}
    <button class="btn btn-primary" disabled={busy} onclick={() => run("request")}>
      <Icon name="plus" size={16} />
      Freund hinzufügen
    </button>
  {:else if relation === "incoming"}
    <div class="pair">
      <button class="btn btn-primary" disabled={busy} onclick={() => run("accept")}>Anfrage annehmen</button>
      <button class="btn btn-secondary" disabled={busy} onclick={() => run("decline")}>Ablehnen</button>
    </div>
  {:else if relation === "outgoing" || relation === "friend"}
    <div class="menu-wrap">
      <button
        class="btn btn-secondary"
        aria-haspopup="menu"
        aria-expanded={menuOpen}
        disabled={busy}
        onclick={(event) => {
          event.stopPropagation();
          menuOpen = !menuOpen;
        }}
      >
        {relation === "outgoing" ? "Anfrage gesendet" : "✓ Befreundet"}
        <Icon name="chevronDown" size={14} />
      </button>
      {#if menuOpen}
        <div class="menu" role="menu">
          <button
            class="item"
            role="menuitem"
            disabled={busy}
            onclick={() => run(relation === "outgoing" ? "cancel" : "remove")}
          >
            {relation === "outgoing" ? "Zurückziehen" : "Freund entfernen"}
          </button>
        </div>
      {/if}
    </div>
  {/if}
</div>

<style>
  .friend {
    display: inline-flex;
  }

  .pair {
    display: flex;
    gap: 8px;
  }

  .btn:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .menu-wrap {
    position: relative;
  }

  .menu {
    position: absolute;
    right: 0;
    top: calc(100% + 6px);
    z-index: 10;
    min-width: 100%;
    padding: 4px;
    border-radius: 10px;
    background: var(--panel-2);
    box-shadow:
      inset 0 0 0 1px var(--line),
      0 12px 32px rgba(0, 0, 0, 0.45);
  }

  .item {
    width: 100%;
    padding: 8px 12px;
    border-radius: 7px;
    text-align: left;
    white-space: nowrap;
    font-size: 13px;
    color: var(--text-2);
  }

  .item:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.07);
    color: var(--text);
  }

  .item:disabled {
    opacity: 0.6;
  }
</style>
