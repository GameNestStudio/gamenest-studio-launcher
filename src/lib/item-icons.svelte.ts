import { SvelteMap } from "svelte/reactivity";
import { getItemIcon } from "./api";

/** A failed load is tried again after this long. */
export const RETRY_AFTER_MS = 60_000;

/**
 * What a cover shows for an entry: "none" draws the generated pattern (no logo in the list, or
 * it could not be loaded), "loading" an empty dark tile, "ready" the logo.
 */
export type ItemIcon = { status: "none" } | { status: "loading" } | { status: "ready"; dataUrl: string };

const NONE: ItemIcon = { status: "none" };
const LOADING: ItemIcon = { status: "loading" };

// Written only when a load ends. Reading them in of() makes callers re-render at that moment.
const ready = new SvelteMap<string, ItemIcon>();
const failedAt = new SvelteMap<string, number>();
// A plain Map on purpose: of() is called from templates and $derived, where writing reactive
// state would throw state_unsafe_mutation.
const loading = new Map<string, Promise<void>>();

/** PNG bytes as a data: URL; the window's content policy allows pictures from nowhere else. */
export function toDataUrl(bytes: ArrayBuffer | number[]): string {
  const view = Array.isArray(bytes) ? Uint8Array.from(bytes) : new Uint8Array(bytes);
  let binary = "";
  // In pieces: one call takes only so many arguments.
  for (let i = 0; i < view.length; i += 0x8000) {
    binary += String.fromCharCode(...view.subarray(i, i + 0x8000));
  }
  return `data:image/png;base64,${btoa(binary)}`;
}

function load(key: string, id: string) {
  const promise = getItemIcon(id)
    .then(
      (bytes) => toDataUrl(bytes),
      () => null,
    )
    .then((dataUrl) => {
      loading.delete(key);
      if (dataUrl === null) {
        failedAt.set(key, Date.now());
      } else {
        failedAt.delete(key);
        ready.set(key, { status: "ready", dataUrl });
      }
    });
  loading.set(key, promise);
}

export const itemIcons = {
  /**
   * The logo of a game or a program. The address from the list is part of the key, so a new
   * address loads a new picture. After a failed load the pattern stays until a later try works.
   */
  of(item: { id: string; icon?: string | null }): ItemIcon {
    if (!item.icon) return NONE;
    const key = `${item.id}\n${item.icon}`;
    // Both are read before any early return, so that either answer re-renders the caller.
    const done = ready.get(key);
    const failed = failedAt.get(key);
    if (done) return done;
    if (loading.has(key)) return failed === undefined ? LOADING : NONE;
    if (failed !== undefined && Date.now() - failed < RETRY_AFTER_MS) return NONE;
    load(key, item.id);
    return failed === undefined ? LOADING : NONE;
  },
};
