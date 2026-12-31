<script lang="ts">
  import { launcher } from "../lib/launcher.svelte";
  import { formatBytes, formatDate, formatDuration, formatSpeed, percent } from "../lib/format";
  import { downloadLabel } from "../lib/download-labels";
  import Cover from "../components/Cover.svelte";
  import Icon from "../components/Icon.svelte";

  const active = $derived(launcher.activeDownloads);
  const finished = $derived(launcher.downloads.filter((job) => job.state === "done"));
</script>

<div class="page scroll">
  <h1>Downloads</h1>

  <section>
    <h2 class="eyebrow">Aktiv</h2>
    {#each active as job (job.gameId)}
      {@const game = launcher.game(job.gameId)}
      {#if game}
        <div class="row">
          <span class="thumb"><Cover {game} /></span>
          <div class="info">
            <div class="top">
              <span class="name">{game.name}</span>
              <span class="mono dim">{job.version}</span>
              <span
                class="state"
                class:paused={job.state === "paused" || job.state === "queued"}
                class:failed={job.state === "failed"}
              >
                {downloadLabel(job)}
              </span>
            </div>
            <div class="progress"><span style="width: {percent(job.doneBytes, job.totalBytes)}%"></span></div>
            {#if job.state === "failed" && job.error}
              <div class="error">{job.error}</div>
            {:else}
              <div class="meta mono">
                <span>{formatBytes(job.doneBytes)} von {formatBytes(job.totalBytes)}</span>
                {#if job.state === "downloading" && job.bytesPerSecond > 0}
                  <span>{formatSpeed(job.bytesPerSecond)}</span>
                  <span>noch {formatDuration((job.totalBytes - job.doneBytes) / job.bytesPerSecond)}</span>
                {/if}
              </div>
            {/if}
          </div>
          <div class="actions">
            {#if job.state === "paused" || job.state === "failed"}
              <button
                class="icon-btn"
                aria-label={job.state === "failed" ? "Erneut versuchen" : "Fortsetzen"}
                onclick={() => launcher.resume(job.gameId)}
              >
                <Icon name={job.state === "failed" ? "refresh" : "play"} size={16} filled={job.state !== "failed"} stroke={job.state === "failed" ? 1.8 : 1} />
              </button>
            {:else if job.phase !== "unpack"}
              <button class="icon-btn" aria-label="Pausieren" onclick={() => launcher.pause(job.gameId)}>
                <Icon name="pause" size={16} />
              </button>
            {/if}
            <button class="icon-btn" aria-label="Abbrechen" onclick={() => launcher.cancel(job.gameId)}>
              <Icon name="close" size={16} />
            </button>
          </div>
        </div>
      {/if}
    {:else}
      <p class="empty">Gerade lädt nichts. Installierst du ein Spiel oder ein Programm, siehst du hier den Fortschritt.</p>
    {/each}
  </section>

  {#if finished.length > 0}
    <section>
      <div class="section-head">
        <h2 class="eyebrow">Fertig</h2>
        <button class="btn btn-ghost btn-sm" onclick={() => launcher.clearFinishedDownloads()}>Liste leeren</button>
      </div>
      {#each finished as job, i (job.gameId + i)}
        {@const game = launcher.game(job.gameId)}
        {#if game}
          <div class="row done">
            <span class="thumb"><Cover {game} /></span>
            <div class="info">
              <div class="top">
                <span class="name">{game.name}</span>
                <span class="mono dim">{job.version}</span>
              </div>
              <span class="dim">
                {formatBytes(job.totalBytes)} · fertig am {job.finishedAt ? formatDate(job.finishedAt) : "–"}
              </span>
            </div>
            <span class="ok"><Icon name="check" size={18} stroke={2.4} /></span>
          </div>
        {/if}
      {/each}
    </section>
  {/if}
</div>

<style>
  .page {
    height: 100%;
    padding: 32px 40px 48px;
    max-width: 1100px;
  }

  h1 {
    font-size: 40px;
    margin-bottom: 12px;
  }

  section {
    margin-top: 24px;
  }

  .eyebrow {
    margin-bottom: 12px;
    font-family: var(--font-sans);
  }

  .section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 18px;
    padding: 14px 16px;
    border-radius: 14px;
    background: var(--panel);
    box-shadow: inset 0 0 0 1px var(--line-soft);
  }

  .row + .row {
    margin-top: 8px;
  }

  .thumb {
    position: relative;
    flex-shrink: 0;
    width: 112px;
    height: 63px;
    border-radius: 8px;
    overflow: hidden;
  }

  .info {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
  }

  .top {
    display: flex;
    align-items: baseline;
    gap: 10px;
  }

  .name {
    font-weight: 600;
    font-size: 15px;
  }

  .state {
    margin-left: auto;
    font-size: 12px;
    font-weight: 600;
    color: var(--accent);
  }

  .state.paused {
    color: var(--text-3);
  }

  .state.failed,
  .error {
    color: var(--danger);
  }

  .error {
    font-size: 13px;
  }

  .meta {
    display: flex;
    gap: 18px;
    font-size: 12px;
    color: var(--text-3);
  }

  .actions {
    display: flex;
    gap: 6px;
  }

  .icon-btn {
    display: grid;
    place-items: center;
    width: 36px;
    height: 36px;
    border-radius: var(--radius);
    color: var(--text-3);
    background: rgba(244, 244, 245, 0.05);
    transition: background-color 120ms var(--ease);
  }

  .icon-btn:hover {
    color: var(--text);
    background: rgba(244, 244, 245, 0.1);
  }

  .dim {
    color: var(--text-4);
    font-size: 13px;
  }

  .ok {
    color: var(--accent);
  }

  .empty {
    padding: 28px;
    border-radius: 14px;
    text-align: center;
    color: var(--text-3);
    box-shadow: inset 0 0 0 1px var(--line-soft);
  }
</style>
