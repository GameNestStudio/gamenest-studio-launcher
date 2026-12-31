<script lang="ts">
  import { launcher } from "../lib/launcher.svelte";
  import { formatDate, percent } from "../lib/format";
  import Cover from "../components/Cover.svelte";
  import Icon from "../components/Icon.svelte";

  type Filter = "all" | "unlocked" | "locked";
  let filter = $state<Filter>("all");

  const groups = $derived(
    launcher.ownedGames
      .filter((game) => game.achievements.length > 0)
      .map((game) => {
        const unlocked = launcher.entry(game.id)?.unlocked ?? {};
        const items = game.achievements
          .map((achievement) => ({ ...achievement, unlockedAt: unlocked[achievement.id] ?? null }))
          .sort((a, b) => Number(Boolean(b.unlockedAt)) - Number(Boolean(a.unlockedAt)));
        return {
          game,
          total: items.length,
          done: items.filter((item) => item.unlockedAt).length,
          items: items.filter((item) =>
            filter === "all" ? true : filter === "unlocked" ? item.unlockedAt : !item.unlockedAt,
          ),
        };
      }),
  );
  const total = $derived(groups.reduce((sum, group) => sum + group.total, 0));
  const done = $derived(groups.reduce((sum, group) => sum + group.done, 0));

  const filters: { id: Filter; label: string }[] = [
    { id: "all", label: "Alle" },
    { id: "unlocked", label: "Freigeschaltet" },
    { id: "locked", label: "Noch offen" },
  ];
</script>

<div class="page scroll">
  <header class="head">
    <div>
      <h1>Erfolge</h1>
      <p class="sub">Alle Erfolge aus deinen Spielen, gespeichert in deinem GameNest-Konto.</p>
    </div>
    <div class="summary">
      <div class="ring" style="--p: {percent(done, total)}">
        <span class="mono">{percent(done, total)} %</span>
      </div>
      <div>
        <span class="summary-value">{done} von {total}</span>
        <span class="summary-label">freigeschaltet</span>
      </div>
    </div>
  </header>

  <div class="filters" role="tablist" aria-label="Filter">
    {#each filters as item (item.id)}
      <button
        role="tab"
        aria-selected={filter === item.id}
        class="filter"
        class:on={filter === item.id}
        onclick={() => (filter = item.id)}
      >
        {item.label}
      </button>
    {/each}
  </div>

  {#each groups as group (group.game.id)}
    <section class="group">
      <div class="group-head">
        <span class="thumb"><Cover game={group.game} /></span>
        <div class="group-title">
          <h2>{group.game.name}</h2>
          <span class="dim">{group.done} von {group.total}</span>
        </div>
        <div class="progress group-bar">
          <span style="width: {percent(group.done, group.total)}%"></span>
        </div>
      </div>

      <div class="grid">
        {#each group.items as achievement (achievement.id)}
          <div class="achievement" class:locked={!achievement.unlockedAt}>
            <span class="medal">
              <Icon name={achievement.unlockedAt ? "trophy" : "lock"} size={22} stroke={1.7} />
            </span>
            <span class="text">
              <span class="name">{achievement.name}</span>
              <span class="desc">{achievement.description}</span>
              {#if achievement.unlockedAt}
                <span class="date">Freigeschaltet am {formatDate(achievement.unlockedAt)}</span>
              {/if}
            </span>
          </div>
        {:else}
          <p class="dim">Hier ist gerade nichts.</p>
        {/each}
      </div>
    </section>
  {:else}
    <div class="empty">
      <Icon name="trophy" size={34} stroke={1.4} />
      <p>Sobald deine Spiele Erfolge an den Launcher melden, erscheinen sie hier.</p>
      <button class="btn btn-secondary" onclick={() => launcher.navigate({ name: "library" })}>Zur Bibliothek</button>
    </div>
  {/each}
</div>

<style>
  .page {
    height: 100%;
    padding: 32px 40px 48px;
  }

  .head {
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    gap: 24px;
  }

  h1 {
    font-size: 40px;
  }

  .sub {
    margin-top: 8px;
    color: var(--text-3);
  }

  .summary {
    display: flex;
    align-items: center;
    gap: 14px;
  }

  .ring {
    --p: 0;
    display: grid;
    place-items: center;
    width: 64px;
    height: 64px;
    border-radius: 50%;
    background:
      radial-gradient(closest-side, var(--bg) 78%, transparent 80%),
      conic-gradient(var(--accent) calc(var(--p) * 1%), rgba(244, 244, 245, 0.08) 0);
    font-size: 13px;
    font-weight: 600;
  }

  .summary-value {
    display: block;
    font-family: var(--font-display);
    font-size: 22px;
    font-weight: 600;
  }

  .summary-label {
    color: var(--text-3);
    font-size: 13px;
  }

  .filters {
    display: flex;
    gap: 6px;
    margin: 28px 0 8px;
  }

  .filter {
    height: 32px;
    padding: 0 14px;
    border-radius: 16px;
    font-weight: 500;
    color: var(--text-3);
    background: rgba(244, 244, 245, 0.05);
    transition: background-color 120ms var(--ease);
  }

  .filter:hover {
    color: var(--text);
  }

  .filter.on {
    background: var(--accent-soft);
    color: var(--accent);
    box-shadow: inset 0 0 0 1px var(--accent-line);
  }

  .group {
    margin-top: 28px;
  }

  .group-head {
    display: flex;
    align-items: center;
    gap: 14px;
    margin-bottom: 14px;
  }

  .thumb {
    position: relative;
    width: 72px;
    height: 40px;
    border-radius: 8px;
    overflow: hidden;
  }

  .group-title {
    display: flex;
    flex-direction: column;
  }

  h2 {
    font-size: 20px;
  }

  .group-bar {
    flex: 0 1 260px;
    margin-left: auto;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(300px, 1fr));
    gap: 10px;
  }

  .achievement {
    display: flex;
    gap: 14px;
    padding: 14px;
    border-radius: 12px;
    background: var(--panel);
    box-shadow: inset 0 0 0 1px var(--line-soft);
  }

  .medal {
    display: grid;
    place-items: center;
    flex-shrink: 0;
    width: 48px;
    height: 48px;
    border-radius: 12px;
    background: var(--accent-soft);
    color: var(--accent);
    box-shadow: inset 0 0 0 1px var(--accent-line);
  }

  .achievement.locked .medal {
    background: rgba(244, 244, 245, 0.04);
    color: var(--text-4);
    box-shadow: inset 0 0 0 1px var(--line-soft);
  }

  .text {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .name {
    font-weight: 600;
  }

  .locked .name {
    color: var(--text-3);
  }

  .desc {
    font-size: 13px;
    color: var(--text-3);
  }

  .date {
    margin-top: 4px;
    font-size: 12px;
    color: var(--accent);
  }

  .dim {
    color: var(--text-4);
    font-size: 13px;
  }

  .empty {
    margin-top: 80px;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 12px;
    color: var(--text-3);
  }
</style>
