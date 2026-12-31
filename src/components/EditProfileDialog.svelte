<script lang="ts">
  import { onMount, untrack } from "svelte";
  import * as api from "../lib/api";
  import { launcher } from "../lib/launcher.svelte";
  import { ACCEPTED_TYPES, EncodeError, encodeImage, type EncodeErrorCode } from "../lib/crop";
  import { profileImages } from "../lib/profile-images.svelte";
  import type { ImageKind, ProfileView, Visibility } from "../lib/types";
  import Icon from "./Icon.svelte";

  let { profile, onclose, onsaved }: { profile: ProfileView; onclose: () => void; onsaved: () => void } = $props();

  const KINDS: ImageKind[] = ["avatar", "banner"];
  const OPTIONS: { value: Visibility; label: string }[] = [
    { value: "everyone", label: "Alle angemeldeten Spieler" },
    { value: "friends", label: "Nur Freunde" },
    { value: "private", label: "Nur ich" },
  ];
  const FILE_ERRORS: Record<EncodeErrorCode, string> = {
    file_too_large: "Die Datei ist größer als 5 MB.",
    file_unsupported: "Bitte ein JPG, PNG oder WebP wählen.",
    file_unreadable: "Das Bild ließ sich nicht lesen.",
  };
  const COPY: Record<ImageKind, { title: string; hint: string }> = {
    avatar: { title: "Profilbild", hint: "JPG, PNG oder WebP, höchstens 5 MB. Wird quadratisch zugeschnitten." },
    banner: { title: "Banner", hint: "Breites Bild, wird auf 3 : 1 zugeschnitten." },
  };

  interface Pick {
    /** What „Speichern“ does with this picture. */
    change: "none" | "remove" | "upload";
    base64: string | null;
    dataUrl: string | null;
    /** The chosen file is still being encoded. */
    encoding: boolean;
    error: string | null;
    /** The change was already sent to the server; „Speichern“ must not repeat it. */
    done: boolean;
  }

  const blank = (): Pick => ({ change: "none", base64: null, dataUrl: null, encoding: false, error: null, done: false });
  let picks = $state<Record<ImageKind, Pick>>({ avatar: blank(), banner: blank() });
  // Per kind: only the newest chosen file may fill the preview.
  const tickets: Record<ImageKind, number> = { avatar: 0, banner: 0 };
  const inputs: Partial<Record<ImageKind, HTMLInputElement>> = {};

  let visibility = $state<Visibility>(untrack(() => profile.visibility ?? "friends"));
  // What the server has; a visibility that was already sent is not sent again.
  let savedVisibility = untrack(() => profile.visibility ?? "friends");
  let busy = $state(false);
  let error = $state<string | null>(null);

  const encoding = $derived(KINDS.some((kind) => picks[kind].encoding));
  const versions = $derived<Record<ImageKind, number | null>>({
    avatar: profile.avatarVersion,
    banner: profile.bannerVersion,
  });

  let dialog: HTMLElement;
  // The button that opened the dialog gets the focus back.
  const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;

  onMount(() => {
    launcher.editingProfile = true;
    launcher.closeFriends();
    dialog.querySelector<HTMLElement>("button")?.focus();
    // Capture phase + stopPropagation: Esc closes only this dialog, not the friends sidebar below.
    const onkey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.stopPropagation();
      if (!busy) onclose();
    };
    document.addEventListener("keydown", onkey, true);
    return () => {
      document.removeEventListener("keydown", onkey, true);
      launcher.editingProfile = false;
      opener?.focus();
    };
  });

  function previewOf(kind: ImageKind): string | null {
    const pick = picks[kind];
    if (pick.change === "upload") return pick.dataUrl;
    if (pick.change === "remove") return null;
    return profileImages.url(profile.userId, kind, versions[kind]);
  }

  function hasPicture(kind: ImageKind): boolean {
    const pick = picks[kind];
    return pick.change === "upload" || (pick.change === "none" && versions[kind] !== null);
  }

  async function choose(kind: ImageKind, event: Event): Promise<void> {
    const target = event.currentTarget as HTMLInputElement;
    const file = target.files?.[0];
    target.value = "";
    if (!file) return;
    const ticket = ++tickets[kind];
    const pick = picks[kind];
    pick.encoding = true;
    pick.error = null;
    try {
      const encoded = await encodeImage(file, kind);
      if (ticket !== tickets[kind]) return;
      pick.change = "upload";
      pick.base64 = encoded.base64;
      pick.dataUrl = encoded.dataUrl;
      pick.done = false;
    } catch (failure) {
      if (ticket !== tickets[kind]) return;
      pick.error = failure instanceof EncodeError ? FILE_ERRORS[failure.code] : FILE_ERRORS.file_unreadable;
    } finally {
      if (ticket === tickets[kind]) pick.encoding = false;
    }
  }

  function remove(kind: ImageKind): void {
    tickets[kind] += 1; // a file that is still being encoded no longer counts
    picks[kind] = { ...blank(), change: "remove" };
  }

  async function save(): Promise<void> {
    if (busy || encoding) return;
    busy = true;
    error = null;
    let progressed = false;
    let failed = false;
    try {
      for (const kind of KINDS) {
        const pick = picks[kind];
        if (pick.done) continue;
        if (pick.change === "remove") {
          await api.removeProfileImage(kind);
        } else if (pick.change === "upload" && pick.base64) {
          await api.setProfileImage(kind, pick.base64);
        } else {
          continue;
        }
        pick.done = true;
        progressed = true;
      }
      if (visibility !== savedVisibility) {
        await api.setProfileVisibility(visibility);
        savedVisibility = visibility;
        progressed = true;
      }
    } catch (failure) {
      failed = true;
      error = api.errorText(failure);
    }
    busy = false;
    // Whatever was saved shows on the page, also when a later step failed.
    if (progressed) onsaved();
    if (!failed) onclose();
  }

  async function openRules(): Promise<void> {
    try {
      await api.openWebsite("rules");
    } catch (failure) {
      error = api.errorText(failure);
    }
  }

  // Keep Tab inside the dialog.
  function ontab(event: KeyboardEvent): void {
    if (event.key !== "Tab") return;
    const items = dialog.querySelectorAll<HTMLElement>("button:not([disabled]), input:not([disabled])");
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

<div class="layer">
  <div
    bind:this={dialog}
    class="dialog"
    role="dialog"
    aria-modal="true"
    aria-labelledby="edit-title"
    tabindex="-1"
    onkeydown={ontab}
  >
    <h2 id="edit-title">Profil bearbeiten</h2>

    {#each KINDS as kind (kind)}
      {@const pick = picks[kind]}
      {@const preview = previewOf(kind)}
      <section class="pic">
        <div class="preview" class:round={kind === "avatar"} class:wide={kind === "banner"}>
          {#if preview}
            <img src={preview} alt="" draggable="false" />
          {:else if kind === "avatar"}
            <span aria-hidden="true">{profile.username.charAt(0).toUpperCase()}</span>
          {/if}
        </div>
        <div class="pic-body">
          <h3>{COPY[kind].title}</h3>
          <p class="dim">{COPY[kind].hint}</p>
          <div class="pic-actions">
            <button class="btn btn-sm btn-secondary" disabled={busy} onclick={() => inputs[kind]?.click()}>
              Hochladen
            </button>
            <button
              class="btn btn-sm btn-ghost"
              disabled={busy || !hasPicture(kind)}
              onclick={() => remove(kind)}
            >
              Entfernen
            </button>
          </div>
          {#if pick.error}
            <p class="error" role="alert">{pick.error}</p>
          {/if}
          <input
            bind:this={inputs[kind]}
            class="file"
            type="file"
            accept={ACCEPTED_TYPES.join(",")}
            tabindex="-1"
            aria-label="{COPY[kind].title}: Datei wählen"
            onchange={(event) => choose(kind, event)}
          />
        </div>
      </section>
    {/each}

    <fieldset disabled={busy}>
      <legend>Wer sieht deine Spielzeit, Erfolge und Freunde?</legend>
      {#each OPTIONS as option (option.value)}
        <label class="option">
          <input type="radio" name="visibility" value={option.value} bind:group={visibility} />
          {option.label}
        </label>
      {/each}
      <p class="dim">Name, Profilbild und Banner sehen immer alle angemeldeten Spieler.</p>
    </fieldset>

    <button class="rules" onclick={openRules}>
      Regeln für Profile
      <Icon name="externalLink" size={13} />
    </button>

    {#if error}
      <p class="error" role="alert">{error}</p>
    {/if}

    <div class="footer">
      <button class="btn btn-ghost" disabled={busy} onclick={() => onclose()}>Abbrechen</button>
      <button class="btn btn-primary" disabled={busy || encoding} onclick={save}>
        {encoding ? "Bild wird vorbereitet …" : "Speichern"}
      </button>
    </div>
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
    width: min(520px, 100%);
    max-height: 100%;
    overflow-y: auto;
    padding: 22px 24px;
    border-radius: var(--radius-lg);
    background: var(--panel);
    box-shadow:
      inset 0 0 0 1px var(--line),
      0 24px 64px rgba(0, 0, 0, 0.6);
  }

  h2 {
    font-size: 20px;
    margin-bottom: 14px;
  }

  h3 {
    font-size: 14px;
  }

  .dim {
    margin-top: 2px;
    font-size: 12px;
    color: var(--text-4);
  }

  .pic {
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 12px 0;
    border-top: 1px solid var(--line-soft);
  }

  .preview {
    display: grid;
    place-items: center;
    flex-shrink: 0;
    overflow: hidden;
    background: var(--accent-soft);
    color: var(--accent);
    font-size: 28px;
    font-weight: 700;
    box-shadow: inset 0 0 0 1px var(--accent-line);
  }

  .preview.round {
    width: 72px;
    height: 72px;
    border-radius: 50%;
  }

  .preview.wide {
    width: 132px;
    height: 44px;
    border-radius: 8px;
    background: linear-gradient(135deg, var(--panel-2), var(--accent-soft));
  }

  .preview img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .pic-body {
    flex: 1;
    min-width: 0;
  }

  .pic-actions {
    display: flex;
    gap: 8px;
    margin-top: 8px;
  }

  .file {
    display: none;
  }

  .error {
    margin-top: 8px;
    font-size: 13px;
    color: var(--danger);
  }

  fieldset {
    margin: 0;
    padding: 12px 0;
    border: 0;
    border-top: 1px solid var(--line-soft);
  }

  legend {
    padding: 0;
    margin-bottom: 8px;
    font-size: 14px;
    font-weight: 600;
  }

  .option {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 5px 0;
    cursor: pointer;
  }

  .option input {
    accent-color: var(--accent);
  }

  .rules {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 13px;
    color: var(--accent);
  }

  .rules:hover {
    text-decoration: underline;
  }

  .footer {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 18px;
  }

  .btn:disabled {
    opacity: 0.6;
    cursor: default;
  }
</style>
