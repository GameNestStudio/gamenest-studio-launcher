import { SvelteMap } from "svelte/reactivity";
import { getProfileImage } from "./api";
import type { ImageKind } from "./types";

/** A failed load is tried again after this long. */
export const RETRY_AFTER_MS = 60_000;

// Finished server answers (data URL, or null for "no picture"). Reading it in url() makes callers
// re-render when a result arrives.
const results = new SvelteMap<string, string | null>();
// In-flight loads and failure times. Plain Maps on purpose: url() is called from templates and
// $derived, where writing reactive state would throw state_unsafe_mutation.
const loading = new Map<string, Promise<void>>();
const failedAt = new Map<string, number>();

function load(key: string, userId: string, kind: ImageKind) {
  const promise = getProfileImage(userId, kind)
    .then(
      (image) => ({ ok: true as const, dataUrl: image?.dataUrl ?? null }),
      () => ({ ok: false as const, dataUrl: null }),
    )
    .then((outcome) => {
      loading.delete(key);
      if (outcome.ok) {
        failedAt.delete(key);
        results.set(key, outcome.dataUrl);
      } else {
        failedAt.set(key, Date.now());
      }
    });
  loading.set(key, promise);
}

export const profileImages = {
  /**
   * The picture as a data: URL, or null while it loads, when there is none, or when loading
   * failed. A "no picture" answer is remembered until the version changes; a failed load is
   * tried again by a later call after one minute.
   */
  url(userId: string, kind: ImageKind, version: number | null): string | null {
    if (version === null) return null;
    const key = `${userId}:${kind}:${version}`;
    if (results.has(key)) return results.get(key) ?? null;
    if (loading.has(key)) return null;
    const failed = failedAt.get(key);
    if (failed !== undefined && Date.now() - failed < RETRY_AFTER_MS) return null;
    load(key, userId, kind);
    return null;
  },
};
