<script lang="ts">
  import { launcher } from "../lib/launcher.svelte";
  import { formatDate, formatLastPlayed, formatPlaytime, percent } from "../lib/format";
  import type { Game } from "../lib/types";
  import Cover from "../components/Cover.svelte";
  import GameAction from "../components/GameAction.svelte";
  import Icon from "../components/Icon.svelte";

  let { gameId }: { gameId?: string } = $props();
  let query = $state("");

  // Above the player's games: what is installed on this PC but belongs to no account.
  const all = $derived([...launcher.installedSoftware, ...launcher.ownedGames]);
  const groups = $derived(
    [
      { label: "Software", items: launcher.installedSoftware },
      { label: "Alle Spiele", items: launcher.ownedGames },
    ]
      .map((group) => ({ ...group, total: group.items.length, items: group.items.filter(matches) }))
      .filter((group) => group.items.length > 0),
  );
  const game = $derived(all.find((item) => item.id === gameId) ?? all[0]);
  const entry = $derived(game ? launcher.entry(game.id) : undefined);
  const installed = $derived(game ? launcher.installation(game.id) : undefined);
  const unlockedCount = $derived(
    game && entry ? game.achievements.filter((a) => entry.unlocked[a.id]).length : 0,
  );
  const sortedAchievements = $derived(
    game && entry
      ? [...game.achievements].sort(
          (a, b) => Number(Boolean(entry.unlocked[b.id])) - Number(Boolean(entry.unlocked[a.id])),
        )
      : [],
  );

  function matches(item: Game): boolean {
    return item.name.toLowerCase().includes(query.trim().toLowerCase());
  }

  function statusLine(id: string): string {
    if (launcher.isRunning(id)) return "Läuft";
    const job = launcher.activeDownload(id);
    if (job) {
      if (job.state === "paused") return "Pausiert";
      if (job.state === "queued") return "Wartet";
      if (job.state === "failed") return "Fehlgeschlagen";
      if (job.phase === "unpack") return "Entpackt";
      return `Lädt ${percent(job.doneBytes, job.totalBytes)} %`;
    }
    if (launcher.updateAvailable(id)) return "Update verfügbar";
    return launcher.installation(id) ? "Installiert" : "Nicht installiert";
  }
</script>

{#if !game}
  <div class="empty">
    <h2>Deine Bibliothek ist noch leer</h2>
    <p>Hol dir dein erstes Programm im Shop. Alles ist kostenlos.</p>
    <button class="btn btn-primary btn-lg" onclick={() => launcher.navigate({ name: "shop" })}>
      <Icon name="store" size={18} />Zum Shop
    </button>
  </div>
{:else}
  <div class="library">
    <aside class="list">
      <label class="search">
        <Icon name="search" size={16} />
        <input bind:value={query} placeholder="Bibliothek durchsuchen" spellcheck="false" />
      </label>
      <div class="items scroll">
        {#each groups as group (group.label)}
          <span class="eyebrow list-label">{group.label} · {group.total}</span>
          {#each group.items as item (item.id)}
            {@const status = statusLine(item.id)}
            <button
              class="item"
              class:active={item.id === game.id}
              onclick={() => launcher.navigate({ name: "library", gameId: item.id })}
            >
              <span class="thumb"><Cover game={item} /></span>
              <span class="item-text">
                <span class="item-name">{item.name}</span>
                <span class="item-status" class:live={status === "Läuft"} class:dim={status === "Nicht installiert"}>
                  {status}
                </span>
              </span>
            </button>
          {/each}
        {:else}
          <p class="no-hit">Nichts passt zu „{query}“.</p>
        {/each}
      </div>
    </aside>

    <section class="detail scroll">
      <div class="banner">
        <Cover {game} wide />
        <div class="shade"></div>
        <h1>{game.name}</h1>
      </div>

      <div class="bar">
        <GameAction {game} />
        {#if entry}
          <div class="stats">
            <div class="stat">
              <span class="stat-label"><Icon name="clock" size={15} />Spielzeit</span>
              <span class="stat-value">{formatPlaytime(entry.playtimeMinutes)}</span>
            </div>
            <div class="stat">
              <span class="stat-label">Zuletzt gespielt</span>
              <span class="stat-value">{formatLastPlayed(entry.lastPlayedAt)}</span>
            </div>
            {#if game.achievements.length > 0}
              <div class="stat wide">
                <span class="stat-label"><Icon name="trophy" size={15} />Erfolge</span>
                <span class="stat-value">
                  {unlockedCount} von {game.achievements.length}
                </span>
                <div class="progress">
                  <span style="width: {percent(unlockedCount, game.achievements.length)}%"></span>
                </div>
              </div>
            {/if}
          </div>
        {/if}
      </div>

      <div class="columns">
        <div>
          {#if !entry}
            <h2 class="block-title">Über {game.name}</h2>
            <p class="about">{game.description}</p>
          {:else if game.achievements.length > 0}
            <div class="block-head">
              <h2>Erfolge</h2>
              <button class="btn btn-ghost btn-sm" onclick={() => launcher.navigate({ name: "achievements" })}>
                Alle ansehen <Icon name="chevronRight" size={14} stroke={2} />
              </button>
            </div>
            <div class="achievements">
              {#each sortedAchievements as achievement (achievement.id)}
                {@const unlockedAt = entry.unlocked[achievement.id]}
                <div class="achievement" class:locked={!unlockedAt}>
                  <span class="medal">
                    <Icon name={unlockedAt ? "trophy" : "lock"} size={20} stroke={1.7} />
                  </span>
                  <span class="achievement-text">
                    <span class="achievement-name">{achievement.name}</span>
                    <span class="achievement-desc">{achievement.description}</span>
                    {#if unlockedAt}
                      <span class="achievement-date">{formatDate(unlockedAt)}</span>
                    {/if}
                  </span>
                </div>
              {/each}
            </div>
          {:else}
            <h2 class="block-title">Erfolge</h2>
            <div class="soon-panel">
              <Icon name="trophy" size={22} stroke={1.5} />
              <span>Die Erfolge aus {game.name} erscheinen hier, sobald das Spiel sie an den Launcher meldet.</span>
            </div>
          {/if}
        </div>

        <div>
          {#if game.releaseNotes.length > 0}
            <h2 class="block-title">Was ist neu</h2>
            {#each game.releaseNotes as note (note.version)}
              <div class="note">
                <div class="note-head">
                  <span class="mono">{note.version}</span>
                  {#if note.date}<span class="dim">{formatDate(note.date)}</span>{/if}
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

          <h2 class="block-title">Verwalten</h2>
          <div class="manage">
            <div class="manage-row">
              <span class="dim">Installiert</span>
              <span class="mono">{installed ? installed.version : "–"}</span>
            </div>
            <div class="manage-row">
              <span class="dim">Neueste Version</span>
              <span class="mono">{game.version || "–"}</span>
            </div>
            {#if installed?.runtime}
              <div class="manage-row">
                <span class="dim">Läuft mit</span>
                <span class="mono">Godot {installed.runtime}</span>
              </div>
            {/if}
            {#if entry}
              <div class="manage-row">
                <span class="dim">In der Bibliothek seit</span>
                <span>{formatDate(entry.addedAt)}</span>
              </div>
            {/if}
            {#if installed}
              <button
                class="btn btn-ghost btn-sm danger"
                onclick={() => launcher.uninstall(game.id)}
                disabled={launcher.isRunning(game.id)}
              >
                <Icon name="trash" size={15} />Deinstallieren
              </button>
            {/if}
          </div>
        </div>
      </div>
    </section>
  </div>
{/if}

<style>
  .library {
    display: grid;
    grid-template-columns: 272px minmax(0, 1fr);
    height: 100%;
  }

  .list {
    display: flex;
    flex-direction: column;
    min-height: 0;
    padding: 16px 10px 16px 16px;
    border-right: 1px solid var(--line-soft);
    background: rgba(12, 12, 15, 0.5);
  }

  .search {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 38px;
    padding: 0 12px;
    border-radius: var(--radius);
    background: var(--panel);
    color: var(--text-4);
    box-shadow: inset 0 0 0 1px var(--line-soft);
    margin-right: 6px;
  }

  .search:focus-within {
    box-shadow: inset 0 0 0 1px var(--accent-line);
  }

  .search input {
    flex: 1;
    min-width: 0;
    border: 0;
    outline: none;
    background: transparent;
    user-select: text;
  }

  .search input::placeholder {
    color: var(--text-4);
  }

  .list-label {
    margin: 8px 0 6px 6px;
  }

  .list-label:not(:first-child) {
    margin-top: 20px;
  }

  .items {
    flex: 1;
    margin-top: 10px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding-right: 2px;
  }

  .item {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px;
    border-radius: var(--radius);
    text-align: left;
    transition: background-color 120ms var(--ease);
  }

  .item:hover {
    background: rgba(244, 244, 245, 0.05);
  }

  .item.active {
    background: var(--panel-2);
    box-shadow: inset 0 0 0 1px var(--line-soft);
  }

  .thumb {
    position: relative;
    flex-shrink: 0;
    width: 64px;
    height: 36px;
    border-radius: 6px;
    overflow: hidden;
  }

  .item-text {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .item-name {
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .item-status {
    font-size: 12px;
    color: var(--accent);
  }

  .item-status.dim {
    color: var(--text-4);
  }

  .item-status.live {
    color: var(--accent);
    font-weight: 600;
  }

  .no-hit {
    padding: 12px 8px;
    color: var(--text-4);
    font-size: 13px;
  }

  .detail {
    min-height: 0;
    padding-bottom: 48px;
  }

  .banner {
    position: relative;
    height: clamp(220px, 34vh, 320px);
    overflow: hidden;
  }

  .shade {
    position: absolute;
    inset: 0;
    background: linear-gradient(0deg, var(--bg) 0%, rgba(9, 9, 11, 0) 70%);
  }

  .banner h1 {
    position: absolute;
    left: 32px;
    bottom: 18px;
    font-size: 46px;
  }

  .bar {
    display: flex;
    align-items: center;
    gap: 36px;
    margin: 8px 32px 0;
    padding: 18px 22px;
    border-radius: 14px;
    background: var(--panel);
    box-shadow: inset 0 0 0 1px var(--line-soft);
  }

  .stats {
    display: flex;
    gap: 32px;
    flex: 1;
  }

  .stat {
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .stat.wide {
    min-width: 180px;
    flex: 0 1 220px;
  }

  .stat-label {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    color: var(--text-3);
  }

  .stat-value {
    font-weight: 600;
    font-size: 15px;
  }

  .stat .progress {
    margin-top: 4px;
  }

  .columns {
    display: grid;
    grid-template-columns: minmax(0, 1.5fr) minmax(280px, 1fr);
    gap: 32px;
    margin: 28px 32px 0;
  }

  .block-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 12px;
  }

  h2 {
    font-size: 20px;
  }

  .block-title {
    margin-bottom: 12px;
  }

  .block-title:not(:first-child) {
    margin-top: 28px;
  }

  .achievements {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
    gap: 8px;
  }

  .achievement {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 12px;
    border-radius: 12px;
    background: var(--panel);
    box-shadow: inset 0 0 0 1px var(--line-soft);
  }

  .medal {
    display: grid;
    place-items: center;
    flex-shrink: 0;
    width: 40px;
    height: 40px;
    border-radius: 10px;
    background: var(--accent-soft);
    color: var(--accent);
    box-shadow: inset 0 0 0 1px var(--accent-line);
  }

  .achievement.locked .medal {
    background: rgba(244, 244, 245, 0.04);
    color: var(--text-4);
    box-shadow: inset 0 0 0 1px var(--line-soft);
  }

  .achievement-text {
    display: flex;
    flex-direction: column;
    min-width: 0;
    flex: 1;
  }

  .achievement-name {
    font-weight: 600;
  }

  .achievement.locked .achievement-name {
    color: var(--text-3);
  }

  .achievement-desc {
    font-size: 12px;
    color: var(--text-3);
  }

  .achievement.locked .achievement-desc {
    color: var(--text-4);
  }

  .achievement-date {
    margin-top: 3px;
    font-size: 11px;
    color: var(--accent);
  }

  .note {
    padding: 14px 16px;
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
    color: var(--text);
  }

  .about {
    max-width: 640px;
    font-size: 16px;
    line-height: 1.65;
    color: var(--text-2);
  }

  .soon-panel {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 18px;
    border-radius: 12px;
    color: var(--text-3);
    box-shadow: inset 0 0 0 1px var(--line-soft);
  }

  ul {
    margin: 8px 0 0;
    padding-left: 18px;
    color: var(--text-2);
  }

  .dim {
    color: var(--text-4);
    font-weight: 400;
  }

  .manage {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 14px 16px;
    border-radius: 12px;
    background: var(--panel);
    box-shadow: inset 0 0 0 1px var(--line-soft);
  }

  .manage-row {
    display: flex;
    justify-content: space-between;
  }

  .danger {
    align-self: flex-start;
    margin-left: -10px;
  }

  .danger:hover {
    color: var(--danger);
  }

  .danger:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .empty {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    text-align: center;
  }

  .empty h2 {
    font-size: 28px;
  }

  .empty p {
    color: var(--text-3);
    margin-bottom: 8px;
  }
</style>
