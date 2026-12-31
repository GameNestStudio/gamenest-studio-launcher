<script module lang="ts">
  /** The open dialogs, the topmost last: only that one takes Esc and Tab (a question above the switcher). */
  const open: HTMLElement[] = [];
</script>

<script lang="ts">
  import { onMount, type Snippet } from "svelte";

  let {
    title,
    onclose,
    children,
    actions,
    wide = false,
  }: { title: string; onclose: () => void; children: Snippet; actions?: Snippet; wide?: boolean } = $props();

  const FOCUSABLE = 'button:not([disabled]), input:not([disabled]), [href], [tabindex]:not([tabindex="-1"])';
  const id = $props.id();
  let dialog: HTMLElement;

  onMount(() => {
    // The element that opened the dialog gets the focus back.
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    open.push(dialog);
    (dialog.querySelector<HTMLElement>(FOCUSABLE) ?? dialog).focus();
    // Capture phase + stopPropagation: Esc closes only this dialog, not the friends sidebar below.
    const onkey = (event: KeyboardEvent) => {
      if (open.at(-1) !== dialog) return;
      if (event.key === "Tab") {
        keepTabInside(event);
      } else if (event.key === "Escape") {
        event.stopPropagation();
        onclose();
      }
    };
    document.addEventListener("keydown", onkey, true);
    return () => {
      document.removeEventListener("keydown", onkey, true);
      open.splice(open.indexOf(dialog), 1);
      // The opener may be gone (the row of a forgotten account): then the dialog below takes it.
      if (opener?.isConnected) opener.focus();
      else open.at(-1)?.focus();
    };
  });

  // Keep Tab inside the dialog. Watched on the document: a button that was switched off or replaced
  // while it had the focus leaves the focus outside, and the next Tab brings it back in.
  function keepTabInside(event: KeyboardEvent): void {
    const items = [...dialog.querySelectorAll<HTMLElement>(FOCUSABLE)];
    const first = items[0];
    const last = items.at(-1);
    const at = document.activeElement;
    if (!first || !last) {
      event.preventDefault();
      dialog.focus();
    } else if (!(at instanceof HTMLElement) || !items.includes(at)) {
      event.preventDefault();
      (event.shiftKey ? last : first).focus();
    } else if (event.shiftKey && at === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && at === last) {
      event.preventDefault();
      first.focus();
    }
  }
</script>

<div class="layer">
  <div
    bind:this={dialog}
    class="dialog"
    class:wide
    role="dialog"
    aria-modal="true"
    aria-labelledby="{id}-title"
    tabindex="-1"
  >
    <h2 id="{id}-title">{title}</h2>
    <div class="body">
      {@render children()}
    </div>
    {#if actions}
      <div class="actions">
        {@render actions()}
      </div>
    {/if}
  </div>
</div>

<style>
  .layer {
    position: absolute;
    inset: 0;
    z-index: 30;
    display: grid;
    place-items: center;
    padding: 24px;
    background: rgba(0, 0, 0, 0.6);
  }

  .dialog {
    width: min(440px, 100%);
    max-height: 100%;
    overflow-y: auto;
    padding: 22px 24px;
    border-radius: var(--radius-lg);
    background: var(--panel);
    box-shadow:
      inset 0 0 0 1px var(--line),
      0 24px 64px rgba(0, 0, 0, 0.6);
  }

  .dialog.wide {
    width: min(560px, 100%);
  }

  .dialog:focus {
    outline: none;
  }

  h2 {
    font-size: 20px;
    margin-bottom: 14px;
  }

  .body {
    color: var(--text-2);
  }

  .body :global(p + p) {
    margin-top: 10px;
  }

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 20px;
  }

  .dialog :global(.btn:disabled) {
    opacity: 0.6;
    cursor: default;
  }
</style>
