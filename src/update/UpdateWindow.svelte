<script lang="ts">
  // Shows what Rust reports while a new launcher downloads. Nothing to click, like Steam.
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import HexMark from "../components/HexMark.svelte";
  import { inTauri } from "../lib/window";

  type UpdateProgress = { fraction: number | null; label: string };

  let progress = $state<UpdateProgress>({ fraction: null, label: "" });

  onMount(() => {
    if (!inTauri) return;
    const stop = listen<UpdateProgress>("update-progress", (event) => {
      progress = event.payload;
    });
    return () => void stop.then((unlisten) => unlisten());
  });
</script>

<main>
  <div class="head">
    <HexMark size={28} />
    <p class="title">GameNest wird aktualisiert …</p>
  </div>
  <div
    class="bar"
    class:unknown={progress.fraction === null}
    role="progressbar"
    aria-label="Fortschritt des Updates"
    aria-valuemin="0"
    aria-valuemax="100"
    aria-valuenow={progress.fraction === null ? undefined : Math.round(progress.fraction * 100)}
  >
    <span style:width={progress.fraction === null ? undefined : `${progress.fraction * 100}%`}></span>
  </div>
  <p class="label" aria-live="polite">{progress.label}</p>
</main>

<style>
  main {
    height: 100%;
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 14px;
    padding: 22px 26px;
    background: var(--bg-raised);
    border: 1px solid var(--line);
  }

  .head {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .title {
    margin: 0;
    font-family: var(--font-display);
    font-weight: 600;
    font-size: 17px;
    letter-spacing: -0.02em;
  }

  .bar {
    position: relative;
    height: 6px;
    border-radius: 999px;
    background: var(--panel-2);
    overflow: hidden;
  }

  .bar span {
    position: absolute;
    inset: 0 auto 0 0;
    border-radius: inherit;
    background: var(--accent);
    transition: width 200ms var(--ease);
  }

  /* Size unknown: a short piece moves along the bar. */
  .bar.unknown span {
    width: 30%;
    animation: travel 1.4s var(--ease) infinite;
  }

  @keyframes travel {
    from {
      left: -30%;
    }
    to {
      left: 100%;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .bar.unknown span {
      animation: none;
      left: 0;
      width: 100%;
      opacity: 0.35;
    }
  }

  .label {
    margin: 0;
    min-height: 1.5em;
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--text-3);
  }
</style>
