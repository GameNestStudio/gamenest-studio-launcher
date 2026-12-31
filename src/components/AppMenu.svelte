<script module lang="ts">
  import { launcher } from "../lib/launcher.svelte";
  import type { MenuAction } from "../lib/menu";

  /** What a chosen entry does. Entries with „…“ open their dialog. */
  export function runMenuAction(action: MenuAction): void {
    switch (action) {
      case "switch":
      case "signout":
      case "offline":
      case "update":
        launcher.openDialog(action);
        return;
      case "online":
        // No dialog to show a failure in: it becomes a notice.
        void launcher.setOfflineMode(false).then((failure) => failure && launcher.showNotice(failure));
        return;
      case "settings":
        launcher.navigate({ name: "settings" });
        return;
      case "quit":
        launcher.quit();
        return;
    }
  }
</script>

<script lang="ts">
  import { tick } from "svelte";
  import { menuEntries, nextIndex, type MenuEntry } from "../lib/menu";
  import HexMark from "./HexMark.svelte";
  import Icon from "./Icon.svelte";

  const id = $props.id();
  let open = $state(false);
  let wrap: HTMLElement;
  let trigger: HTMLButtonElement;
  let menu = $state<HTMLElement>();

  const entries = $derived(menuEntries({ signedIn: launcher.signedIn, offlineMode: launcher.offlineMode }));

  function items(): HTMLButtonElement[] {
    return [...(menu?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]') ?? [])];
  }

  async function show(): Promise<void> {
    open = true;
    await tick();
    items()[0]?.focus();
  }

  function hide(refocus: boolean): void {
    if (!open) return;
    open = false;
    if (refocus) trigger.focus();
  }

  // The trigger has the focus again before a dialog opens, so the dialog hands it back there.
  function choose(entry: MenuEntry): void {
    hide(true);
    runMenuAction(entry.action);
  }

  function ontriggerkeydown(event: KeyboardEvent): void {
    if (event.key !== "ArrowDown") return;
    event.preventDefault();
    void show();
  }

  function onmenukeydown(event: KeyboardEvent): void {
    const all = items();
    const next = nextIndex(all.indexOf(document.activeElement as HTMLButtonElement), event.key, all.length);
    if (next === null) return;
    event.preventDefault();
    all[next]?.focus();
  }

  // Window, capture phase: Esc and Tab reach the menu before a dialog below it or the friends sidebar.
  function onwindowkeydown(event: KeyboardEvent): void {
    if (!open || (event.key !== "Escape" && event.key !== "Tab")) return;
    event.stopPropagation();
    event.preventDefault();
    hide(true);
  }

  // A press anywhere else closes the menu, also on the title bar's drag region (which eats clicks).
  function onwindowpointerdown(event: PointerEvent): void {
    if (!open || wrap.contains(event.target as Node)) return;
    hide(false);
    // Unless the press put the focus somewhere, it goes back to the trigger.
    setTimeout(() => {
      if (document.activeElement === null || document.activeElement === document.body) trigger.focus();
    });
  }
</script>

<svelte:window onkeydowncapture={onwindowkeydown} onpointerdown={onwindowpointerdown} onblur={() => hide(false)} />

<div class="app-menu" bind:this={wrap}>
  <button
    bind:this={trigger}
    id="{id}-trigger"
    class="trigger"
    class:open
    aria-haspopup="menu"
    aria-expanded={open}
    aria-controls={open ? `${id}-menu` : undefined}
    onclick={() => (open ? hide(true) : void show())}
    onkeydown={ontriggerkeydown}
  >
    <HexMark size={26} />
    <span class="wordmark">GameNest</span>
    <span class="studio">Studio</span>
    <span class="chevron"><Icon name="chevronDown" size={14} /></span>
  </button>

  {#if open}
    <div
      bind:this={menu}
      id="{id}-menu"
      class="menu"
      role="menu"
      aria-labelledby="{id}-trigger"
      tabindex="-1"
      onkeydown={onmenukeydown}
    >
      {#each entries as entry, index (entry.action)}
        {#if index > 0 && entries[index - 1]?.group !== entry.group}
          <div class="separator" role="separator"></div>
        {/if}
        <!-- The pointer moves the focus too, so only one entry stands out. -->
        <button
          class="item"
          role="menuitem"
          tabindex="-1"
          onmouseenter={(event) => event.currentTarget.focus()}
          onclick={() => choose(entry)}
        >
          {entry.label}
        </button>
      {/each}
    </div>
  {/if}
</div>

<style>
  .app-menu {
    position: relative;
    margin: 0 12px 0 -10px;
  }

  .trigger {
    display: flex;
    align-items: center;
    gap: 9px;
    height: 40px;
    padding: 0 10px;
    border-radius: var(--radius);
    transition: background-color 120ms var(--ease);
  }

  .trigger:hover,
  .trigger.open {
    background: rgba(244, 244, 245, 0.07);
  }

  .wordmark {
    font-family: var(--font-display);
    font-weight: 600;
    font-size: 18px;
    letter-spacing: -0.035em;
  }

  .studio {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.12em;
    text-transform: uppercase;
    color: var(--accent);
    padding-top: 2px;
  }

  .chevron {
    margin-left: -2px;
    color: var(--text-3);
    transition: transform 160ms var(--ease);
  }

  .trigger.open .chevron {
    transform: rotate(180deg);
  }

  .menu {
    position: absolute;
    left: 0;
    top: calc(100% + 8px);
    width: 260px;
    padding: 4px;
    border-radius: var(--radius);
    background: var(--panel-2);
    box-shadow:
      inset 0 0 0 1px var(--line),
      0 12px 32px rgba(0, 0, 0, 0.45);
    animation: menu-in 120ms var(--ease);
  }

  .menu:focus {
    outline: none;
  }

  .item {
    display: flex;
    align-items: center;
    width: 100%;
    height: 34px;
    padding: 0 12px;
    border-radius: 7px;
    text-align: left;
    white-space: nowrap;
    font-size: 13px;
    color: var(--text-2);
  }

  .item:focus {
    background: var(--panel-hover);
    color: var(--text);
  }

  .item:focus-visible {
    outline-offset: -2px;
  }

  .separator {
    height: 1px;
    margin: 4px 8px;
    background: var(--line-soft);
  }

  @keyframes menu-in {
    from {
      opacity: 0;
      transform: translateY(-4px);
    }
  }
</style>
