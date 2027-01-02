<script lang="ts">
  import { launcher } from "../lib/launcher.svelte";
  import { shopTexts } from "../lib/shop-texts";
  import type { Game, Kind } from "../lib/types";
  import Cover from "../components/Cover.svelte";
  import GameAction from "../components/GameAction.svelte";
  import GamesSoon from "../components/GamesSoon.svelte";
  import Icon from "../components/Icon.svelte";

  const sections: Kind[] = ["software", "game"];

  let { section = "software" }: { section?: Kind } = $props();
  const texts = $derived(shopTexts[section]);
  const items = $derived(section === "software" ? launcher.software : launcher.catalog);
  const featured = $derived(items.find((game) => game.status === "available") ?? items[0]);

  function has(game: Game): boolean {
    return game.kind === "software" ? launcher.installation(game.id) !== undefined : launcher.owns(game.id);
  }

  function open(game: Game) {
    launcher.navigate({ name: "shop-game", gameId: game.id, kind: game.kind });
  }
</script>

<div class="page scroll" class:games={section === "game"}>
  <div class="switch" role="group" aria-label="Bereich">
    {#each sections as kind (kind)}
      <button aria-pressed={section === kind} onclick={() => launcher.navigate({ name: "shop", section: kind })}>
        {shopTexts[kind].tab}
      </button>
    {/each}
  </div>

  {#if section === "game"}
    <!-- The games are not public yet; the list still holds them for those who already have one. -->
    <GamesSoon />
  {:else}
    {#if featured}
      <section class="hero">
        <Cover game={featured} wide />
        <div class="hero-shade"></div>
        <div class="hero-body">
          <div class="hero-tags">
            <span class="chip chip-accent">Kostenlos</span>
            {#each featured.tags as tag (tag)}
              <span class="chip">{tag}</span>
            {/each}
          </div>
          <h1>{featured.name}</h1>
          <p class="hero-text">{featured.description}</p>
          <div class="hero-actions">
            {#if launcher.owns(featured.id)}
              <button
                class="btn btn-primary btn-lg"
                onclick={() => launcher.navigate({ name: "library", gameId: featured.id })}
              >
                Zur Bibliothek <Icon name="chevronRight" size={18} stroke={2} />
              </button>
            {:else}
              <GameAction game={featured} />
            {/if}
            <button
              class="btn btn-secondary btn-lg"
              onclick={() => open(featured)}
            >
              Mehr erfahren
            </button>
          </div>
        </div>
      </section>
    {/if}

    <section class="section">
      <div class="section-head">
        <h2>{texts.all}</h2>
        <span class="count">{texts.count(items.length)}</span>
      </div>

      <div class="grid">
        {#each items as game (game.id)}
          <button class="card" onclick={() => open(game)}>
            <div class="card-art">
              <Cover {game} />
              {#if has(game)}
                <span class="card-flag"><Icon name="check" size={14} stroke={2.4} />{texts.owned}</span>
              {:else if game.status === "coming-soon"}
                <span class="card-flag soon">Demnächst</span>
              {/if}
            </div>
            <div class="card-body">
              <span class="card-title">{game.name}</span>
              <span class="card-sub">{game.tagline}</span>
              <span class="card-price">{game.status === "coming-soon" ? "Bald verfügbar" : "Kostenlos"}</span>
            </div>
          </button>
        {/each}

        <div class="card placeholder">
          <div class="placeholder-inner">
            <Icon name="sparkles" size={26} stroke={1.5} />
            <span>{texts.more}</span>
          </div>
        </div>
      </div>
    </section>
  {/if}
</div>

<style>
  .page {
    height: 100%;
    padding: 24px 32px 48px;
  }

  .page.games {
    display: flex;
    flex-direction: column;
  }

  .games .switch {
    align-self: flex-start;
  }

  .switch {
    display: inline-flex;
    gap: 4px;
    margin-bottom: 20px;
    padding: 4px;
    border-radius: 12px;
    background: var(--panel);
    box-shadow: inset 0 0 0 1px var(--line-soft);
  }

  .switch button {
    height: 36px;
    padding: 0 18px;
    border-radius: 8px;
    font-weight: 600;
    color: var(--text-3);
    transition:
      background-color 120ms var(--ease),
      color 120ms var(--ease);
  }

  .switch button:hover {
    color: var(--text);
  }

  .switch button[aria-pressed="true"] {
    background: var(--accent-soft);
    color: var(--accent);
  }

  .hero {
    position: relative;
    height: clamp(340px, 52vh, 480px);
    border-radius: var(--radius-lg);
    overflow: hidden;
    box-shadow: inset 0 0 0 1px var(--line-soft);
    isolation: isolate;
  }

  .hero-shade {
    position: absolute;
    inset: 0;
    background:
      linear-gradient(90deg, rgba(9, 9, 11, 0.92) 0%, rgba(9, 9, 11, 0.55) 45%, rgba(9, 9, 11, 0) 75%),
      linear-gradient(0deg, rgba(9, 9, 11, 0.6) 0%, rgba(9, 9, 11, 0) 40%);
  }

  .hero-body {
    position: absolute;
    left: 44px;
    bottom: 40px;
    max-width: 520px;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .hero-tags {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  h1 {
    font-size: 56px;
  }

  .hero-text {
    font-size: 16px;
    color: var(--text-2);
    max-width: 460px;
  }

  .hero-actions {
    display: flex;
    gap: 10px;
    margin-top: 6px;
  }

  .section {
    margin-top: 36px;
  }

  .section-head {
    display: flex;
    align-items: baseline;
    gap: 12px;
    margin-bottom: 16px;
  }

  h2 {
    font-size: 24px;
  }

  .count {
    color: var(--text-4);
    font-size: 13px;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(260px, 1fr));
    gap: 18px;
  }

  .card {
    display: flex;
    flex-direction: column;
    text-align: left;
    border-radius: 14px;
    overflow: hidden;
    background: var(--panel);
    box-shadow: inset 0 0 0 1px var(--line-soft);
    transition:
      transform 160ms var(--ease),
      background-color 160ms var(--ease);
  }

  .card:hover {
    transform: translateY(-3px);
    background: var(--panel-2);
  }

  .card-art {
    position: relative;
    aspect-ratio: 16 / 9;
    overflow: hidden;
  }

  .card-flag {
    position: absolute;
    left: 10px;
    top: 10px;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 24px;
    padding: 0 9px;
    border-radius: 6px;
    font-size: 12px;
    font-weight: 600;
    background: rgba(9, 9, 11, 0.8);
    color: var(--accent);
  }

  .card-flag.soon {
    color: var(--text-2);
  }

  .card-body {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 14px 16px 16px;
  }

  .card-title {
    font-family: var(--font-display);
    font-size: 18px;
    font-weight: 600;
    letter-spacing: -0.02em;
  }

  .card-sub {
    color: var(--text-3);
    font-size: 13px;
  }

  .card-price {
    margin-top: 8px;
    font-size: 13px;
    font-weight: 600;
    color: var(--accent);
  }

  .placeholder {
    background: transparent;
    box-shadow: inset 0 0 0 1px var(--line-soft);
    border: 1px dashed transparent;
  }

  .placeholder:hover {
    transform: none;
    background: transparent;
  }

  .placeholder-inner {
    flex: 1;
    min-height: 220px;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    color: var(--text-4);
    font-weight: 500;
  }
</style>
