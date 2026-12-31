<script lang="ts">
  import { launcher } from "../lib/launcher.svelte";
  import { formatBytes, formatDate } from "../lib/format";
  import { shopTexts } from "../lib/shop-texts";
  import type { Kind } from "../lib/types";
  import Cover from "../components/Cover.svelte";
  import GameAction from "../components/GameAction.svelte";
  import Icon from "../components/Icon.svelte";

  // `kind` is known even when the shop no longer has the entry.
  let { gameId, kind = "game" }: { gameId: string; kind?: Kind } = $props();
  const game = $derived(launcher.game(gameId));
</script>

<div class="page scroll">
  <button class="back btn btn-ghost btn-sm" onclick={() => launcher.navigate({ name: "shop", section: kind })}>
    <Icon name="chevronLeft" size={16} stroke={2} />Shop
  </button>

  {#if game}
    <section class="banner">
      <Cover {game} wide />
      <div class="shade"></div>
      <div class="banner-body">
        <h1>{game.name}</h1>
        <p class="tagline">{game.tagline}</p>
      </div>
    </section>

    <div class="layout">
      <div class="main">
        <div class="tags">
          {#each game.tags as tag (tag)}
            <span class="chip">{tag}</span>
          {/each}
        </div>
        <p class="description">{game.description}</p>

        {#if game.releaseNotes.length > 0}
          <h2>Was ist neu</h2>
          {#each game.releaseNotes as note (note.version)}
            <div class="note">
              <div class="note-head">
                <span class="mono">{note.version}</span>
                {#if note.date}<span class="muted">{formatDate(note.date)}</span>{/if}
              </div>
              {#if note.title}<p class="note-title">{note.title}</p>{/if}
              <ul>
                {#each note.items as item (item)}
                  <li>{item}</li>
                {/each}
              </ul>
            </div>
          {/each}
        {/if}
      </div>

      <aside class="side">
        <span class="price">{game.status === "coming-soon" ? "Bald verfügbar" : "Kostenlos"}</span>
        {#if launcher.owns(game.id)}
          <button
            class="btn btn-primary btn-lg wide"
            onclick={() => launcher.navigate({ name: "library", gameId: game.id })}
          >
            <Icon name="check" size={18} stroke={2.2} />In der Bibliothek
          </button>
        {:else}
          <GameAction {game} stacked />
        {/if}
        <dl>
          {#if game.version}
            <div><dt>Version</dt><dd class="mono">{game.version}</dd></div>
          {/if}
          {#if game.sizeBytes > 0}
            <div><dt>Größe</dt><dd class="mono">{formatBytes(game.sizeBytes)}</dd></div>
          {/if}
          {#if game.kind === "game"}
            <div>
              <dt>Erfolge</dt>
              <dd>{game.achievements.length > 0 ? game.achievements.length : "Folgen"}</dd>
            </div>
          {/if}
          <div><dt>Plattform</dt><dd>Windows</dd></div>
        </dl>
      </aside>
    </div>
  {:else}
    <p class="muted">{shopTexts[kind].missing}</p>
  {/if}
</div>

<style>
  .page {
    height: 100%;
    padding: 16px 32px 48px;
  }

  .back {
    margin: 0 0 12px -8px;
  }

  .banner {
    position: relative;
    height: 300px;
    border-radius: var(--radius-lg);
    overflow: hidden;
    box-shadow: inset 0 0 0 1px var(--line-soft);
  }

  .shade {
    position: absolute;
    inset: 0;
    background: linear-gradient(0deg, rgba(9, 9, 11, 0.85) 0%, rgba(9, 9, 11, 0) 60%);
  }

  .banner-body {
    position: absolute;
    left: 36px;
    bottom: 28px;
  }

  h1 {
    font-size: 48px;
  }

  .tagline {
    margin-top: 6px;
    font-size: 16px;
    color: var(--text-2);
  }

  .layout {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 300px;
    gap: 40px;
    margin-top: 28px;
  }

  .tags {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
  }

  .description {
    margin-top: 16px;
    font-size: 16px;
    line-height: 1.65;
    color: var(--text-2);
    max-width: 640px;
  }

  h2 {
    font-size: 20px;
    margin: 36px 0 14px;
  }

  .note {
    padding: 16px 18px;
    border-radius: 12px;
    background: var(--panel);
    box-shadow: inset 0 0 0 1px var(--line-soft);
  }

  .note-head {
    display: flex;
    gap: 12px;
    font-weight: 600;
  }

  .note-title {
    margin-top: 6px;
    font-weight: 600;
  }

  ul {
    margin: 10px 0 0;
    padding-left: 18px;
    color: var(--text-2);
  }

  li + li {
    margin-top: 4px;
  }

  .muted {
    color: var(--text-4);
    font-weight: 400;
  }

  .side {
    display: flex;
    flex-direction: column;
    gap: 16px;
    align-self: start;
    padding: 20px;
    border-radius: 14px;
    background: var(--panel);
    box-shadow: inset 0 0 0 1px var(--line-soft);
  }

  .price {
    font-family: var(--font-display);
    font-size: 22px;
    font-weight: 600;
  }

  .wide {
    width: 100%;
  }

  dl {
    margin: 4px 0 0;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  dl div {
    display: flex;
    justify-content: space-between;
    padding-top: 10px;
    border-top: 1px solid var(--line-soft);
  }

  dt {
    color: var(--text-3);
  }

  dd {
    margin: 0;
    color: var(--text);
  }
</style>
