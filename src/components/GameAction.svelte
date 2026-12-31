<script lang="ts">
  // The one main button for a game or a program. What it says depends on account, PC and download state.
  import { launcher } from "../lib/launcher.svelte";
  import { formatDuration, percent } from "../lib/format";
  import { downloadLabel } from "../lib/download-labels";
  import type { Game } from "../lib/types";
  import Icon from "./Icon.svelte";

  // `stacked`: one below the other over the full width, for narrow places.
  let { game, stacked = false }: { game: Game; stacked?: boolean } = $props();

  // Software needs no place in the library, and runs next to a game.
  const software = $derived(game.kind === "software");
  const owned = $derived(software || launcher.owns(game.id));
  const start = $derived(software ? "Starten" : "Spielen");
  const installed = $derived(launcher.installation(game.id));
  const update = $derived(launcher.updateAvailable(game.id));
  const job = $derived(launcher.activeDownload(game.id));
  const running = $derived(launcher.isRunning(game.id));
  const sessionSeconds = $derived(
    running && launcher.running ? (launcher.now - launcher.running.startedAt) / 1000 : 0,
  );

  function run() {
    void (software ? launcher.startSoftware(game.id) : launcher.play(game.id));
  }
</script>

{#snippet startInstalled(version: string)}
  <button class="btn btn-secondary btn-lg" title="Mit Version {version} {start.toLowerCase()}" onclick={run}>
    <Icon name="play" size={16} filled stroke={1} />{start}
  </button>
{/snippet}

<div class="action" class:stacked>
  {#if game.status === "coming-soon" && !(owned && installed)}
    <span class="soon"><Icon name="hourglass" size={18} />Demnächst</span>
  {:else if !owned}
    <button class="btn btn-primary btn-lg" onclick={() => launcher.claim(game.id)}>
      <Icon name="plus" size={18} stroke={2.2} />Holen
    </button>
  {:else if running}
    <div class="running">
      <span class="pulse" aria-hidden="true"></span>
      <span>Läuft <span class="mono">{formatDuration(sessionSeconds)}</span></span>
    </div>
    <button class="btn btn-secondary btn-lg" onclick={() => launcher.stop()}>
      <Icon name="stop" size={16} />Beenden
    </button>
  {:else if job}
    <div class="download">
      <div class="download-top">
        <span class:failed={job.state === "failed"}>{downloadLabel(job)}</span>
        {#if job.state !== "failed"}
          <span class="mono">{percent(job.doneBytes, job.totalBytes)} %</span>
        {/if}
      </div>
      <div class="progress"><span style="width: {percent(job.doneBytes, job.totalBytes)}%"></span></div>
    </div>
    {#if job.state === "failed"}
      <button class="btn btn-primary btn-lg" onclick={() => launcher.resume(game.id)}>
        <Icon name="refresh" size={16} />Erneut versuchen
      </button>
    {:else if job.state === "paused"}
      <button class="btn btn-secondary btn-lg" onclick={() => launcher.resume(game.id)}>
        <Icon name="play" size={16} filled stroke={1} />Fortsetzen
      </button>
    {:else if job.phase !== "unpack"}
      <button class="btn btn-secondary btn-lg" onclick={() => launcher.pause(game.id)}>
        <Icon name="pause" size={16} />Pausieren
      </button>
    {/if}
    {#if software && installed}
      {@render startInstalled(installed.version)}
    {/if}
  {:else if installed && update}
    <button class="btn btn-primary btn-lg" onclick={() => launcher.install(game.id)}>
      <Icon name="download" size={18} stroke={2} />Aktualisieren auf {game.version}
    </button>
    {@render startInstalled(installed.version)}
  {:else if installed}
    <button
      class="btn btn-primary btn-lg play"
      disabled={!software && launcher.running !== null}
      title={!software && launcher.running ? "Ein anderes Spiel läuft gerade" : undefined}
      onclick={run}
    >
      <Icon name="play" size={18} filled stroke={1} />{start}
    </button>
  {:else}
    <button class="btn btn-primary btn-lg" onclick={() => launcher.install(game.id)}>
      <Icon name="download" size={18} stroke={2} />Installieren
    </button>
  {/if}
</div>

<style>
  .action {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .stacked {
    flex-direction: column;
    align-items: stretch;
  }

  .play {
    min-width: 168px;
  }

  .play:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .soon {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    height: 48px;
    padding: 0 20px;
    border-radius: var(--radius);
    font-weight: 600;
    color: var(--text-2);
    background: rgba(244, 244, 245, 0.06);
    box-shadow: inset 0 0 0 1px var(--line);
  }

  .running {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 48px;
    padding: 0 18px;
    border-radius: var(--radius);
    font-weight: 600;
    color: var(--accent);
    background: var(--accent-soft);
    box-shadow: inset 0 0 0 1px var(--accent-line);
  }

  .pulse {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--accent);
    animation: pulse 1.6s ease-in-out infinite;
  }

  @keyframes pulse {
    50% {
      opacity: 0.35;
    }
  }

  .download {
    width: 260px;
  }

  .stacked .download {
    width: auto;
  }

  .stacked .soon {
    justify-content: center;
  }

  .download-top {
    display: flex;
    justify-content: space-between;
    font-size: 13px;
    color: var(--text-2);
    margin-bottom: 8px;
  }

  .failed {
    color: var(--danger);
  }
</style>
