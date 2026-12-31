<script lang="ts">
  import * as api from "../lib/api";
  import { launcher } from "../lib/launcher.svelte";
  import { formatLastPlayed, formatMonthYear, formatPlaytime } from "../lib/format";
  import { isOwnProfile, visibilityWord } from "../lib/profile-logic";
  import type { Person, ProfileView, Relation } from "../lib/types";
  import Avatar from "../components/Avatar.svelte";
  import Banner from "../components/Banner.svelte";
  import Cover from "../components/Cover.svelte";
  import EditProfileDialog from "../components/EditProfileDialog.svelte";
  import FriendButton from "../components/FriendButton.svelte";
  import Icon from "../components/Icon.svelte";

  let { username }: { username?: string } = $props();

  interface Recent {
    gameId: string;
    minutes: number;
    lastPlayedAt: string | null;
  }
  interface Badge {
    gameId: string;
    achievementId: string;
    unlockedAt: string;
  }
  interface Shown {
    games: number;
    minutes: number;
    achievements: number;
    recent: Recent[];
    badges: Badge[];
  }

  const MAX_BADGES = 24;

  const own = $derived(isOwnProfile(username, launcher.account?.username));
  const targetName = $derived(own ? (launcher.account?.username ?? null) : (username ?? null));

  // The server's view of the profile (pictures, visibility, friends; everything for other players).
  let view = $state<ProfileView | null>(null);
  let loadError = $state<string | null>(null);
  let loaded = $state(false);
  let reloads = $state(0);

  $effect(() => {
    const name = targetName;
    void reloads;
    // A friend action elsewhere (sidebar, button) changed relations: load the view again.
    // The current view stays on screen meanwhile, so nothing flashes.
    void launcher.socialTick;
    if (!name) {
      loaded = true;
      return;
    }
    const signedInAs = launcher.account?.username ?? null;
    let cancelled = false;
    api
      .getProfile(name)
      .then((result) => {
        if (cancelled || (launcher.account?.username ?? null) !== signedInAs) return;
        view = result;
        loadError = null;
      })
      .catch((error) => {
        if (cancelled || (launcher.account?.username ?? null) !== signedInAs) return;
        loadError = api.errorText(error);
      })
      .finally(() => {
        if (!cancelled) loaded = true;
      });
    return () => {
      cancelled = true;
    };
  });

  function reload(): void {
    reloads += 1;
  }

  function onRelationChange(relation: Relation): void {
    if (!view) return;
    const wasFriend = view.relation === "friend";
    view = { ...view, relation };
    // Details may appear or disappear with friendship.
    if (relation === "friend" || wasFriend) reload();
  }

  // ---------- own numbers (local library, works offline) ----------

  const totalMinutes = $derived(launcher.library.reduce((sum, entry) => sum + entry.playtimeMinutes, 0));
  const unlockedCount = $derived(
    launcher.library.reduce((sum, entry) => sum + Object.keys(entry.unlocked).length, 0),
  );
  const pending = $derived(launcher.account?.pending ?? 0);

  const shown = $derived.by((): Shown | null => {
    if (own) {
      return {
        games: launcher.library.length,
        minutes: totalMinutes,
        achievements: unlockedCount,
        recent: launcher.library
          .filter((entry) => entry.lastPlayedAt)
          .sort((a, b) => (b.lastPlayedAt ?? "").localeCompare(a.lastPlayedAt ?? ""))
          .map((entry) => ({ gameId: entry.gameId, minutes: entry.playtimeMinutes, lastPlayedAt: entry.lastPlayedAt })),
        badges: launcher.library
          .flatMap((entry) =>
            Object.entries(entry.unlocked).map(([achievementId, unlockedAt]) => ({
              gameId: entry.gameId,
              achievementId,
              unlockedAt,
            })),
          )
          .sort((a, b) => b.unlockedAt.localeCompare(a.unlockedAt)),
      };
    }
    const details = view?.details;
    if (!details) return null;
    return {
      games: details.games.length,
      minutes: Math.floor(details.playtimeSeconds / 60),
      achievements: details.achievements.total,
      recent: details.games
        .filter((game) => game.lastPlayedAt)
        .sort((a, b) => (b.lastPlayedAt ?? "").localeCompare(a.lastPlayedAt ?? ""))
        .map((game) => ({
          gameId: game.gameId,
          minutes: Math.floor(game.playtimeSeconds / 60),
          lastPlayedAt: game.lastPlayedAt,
        })),
      badges: details.achievements.recent,
    };
  });

  const name = $derived(view?.username ?? targetName ?? "Dein Konto");
  const headPerson = $derived<Person>(
    view
      ? { userId: view.userId, username: view.username, avatarVersion: view.avatarVersion }
      : { userId: "", username: name, avatarVersion: null },
  );
  const memberSince = $derived(view?.memberSince ?? (own ? launcher.account?.memberSince : null) ?? null);
  const visibilityLine = $derived(view?.visibility ? visibilityWord[view.visibility] : null);
  const friendList = $derived(view?.details?.friends ?? []);

  function badgeName(gameId: string, achievementId: string): string | null {
    return launcher.game(gameId)?.achievements.find((a) => a.id === achievementId)?.name ?? null;
  }

  let editing = $state(false);

  /** Something was saved: show the new pictures and visibility, and the new title bar avatar. */
  function onSaved(): void {
    reload();
    void launcher.refreshFriends();
  }
</script>

<div class="page scroll">
  {#if !own && !view}
    <div class="calm">
      {#if loaded && loadError}
        <Icon name="info" size={20} />
        <p>{loadError}</p>
      {:else}
        <p>Profil wird geladen …</p>
      {/if}
    </div>
  {:else if launcher.account}
    <Banner userId={view?.userId ?? ""} version={view?.bannerVersion ?? null} height={130} />

    <div class="body">
      <header class="head">
        <span class="avatar-ring"><Avatar person={headPerson} size={84} /></span>
        <div class="who">
          <h1>{name}</h1>
          <p class="sub">
            {#if memberSince}Mitglied seit {formatMonthYear(memberSince)}{/if}
            {#if own && visibilityLine}{memberSince ? " · " : ""}sichtbar für: {visibilityLine}{/if}
          </p>
          {#if own && pending > 0}
            <p class="pending">Noch nicht gesendet: {pending} {pending === 1 ? "Eintrag" : "Einträge"}</p>
          {/if}
        </div>
        <div class="actions">
          {#if own}
            <button class="btn btn-secondary" onclick={() => (editing = true)} disabled={!view}>
              <Icon name="pencil" size={16} />
              Profil bearbeiten
            </button>
            <!-- The same question as „Abmelden …“ in the title bar menu. -->
            <button class="btn btn-secondary" onclick={() => launcher.openDialog("signout")}>
              <Icon name="logout" size={16} />
              Abmelden
            </button>
          {:else if view && view.relation !== "self"}
            <FriendButton
              username={view.username}
              relation={view.relation}
              onchange={onRelationChange}
              onstale={reload}
            />
          {/if}
        </div>
      </header>

      {#if shown}
        <div class="columns">
          <div class="main">
            <div class="stats">
              <div class="stat">
                <span class="label"><Icon name="library" size={16} />Spiele</span>
                <span class="value">{shown.games}</span>
              </div>
              <div class="stat">
                <span class="label"><Icon name="clock" size={16} />Spielzeit gesamt</span>
                <span class="value">{formatPlaytime(shown.minutes)}</span>
              </div>
              <div class="stat">
                <span class="label"><Icon name="trophy" size={16} />Erfolge</span>
                <span class="value">{shown.achievements}</span>
              </div>
            </div>

            <h2>Zuletzt gespielt</h2>
            {#each shown.recent as item (item.gameId)}
              {@const game = launcher.game(item.gameId)}
              {#if launcher.owns(item.gameId)}
                <button class="recent" onclick={() => launcher.navigate({ name: "library", gameId: item.gameId })}>
                  {@render recentRow(item, game)}
                  <Icon name="chevronRight" size={16} />
                </button>
              {:else}
                <div class="recent static">
                  {@render recentRow(item, game)}
                  <span></span>
                </div>
              {/if}
            {:else}
              <p class="dim">Noch nichts gespielt.</p>
            {/each}

            <h2 class="spaced">Erfolge</h2>
            {#if shown.badges.length > 0}
              <div class="badges">
                {#each shown.badges.slice(0, MAX_BADGES) as badge (badge.gameId + ":" + badge.achievementId)}
                  {@const label = badgeName(badge.gameId, badge.achievementId)}
                  {#if label}
                    <span class="badge"><Icon name="trophy" size={14} />{label}</span>
                  {:else}
                    <span class="badge generic" title={badge.achievementId}><Icon name="trophy" size={14} /></span>
                  {/if}
                {/each}
              </div>
            {:else}
              <p class="dim">Noch keine Erfolge.</p>
            {/if}
          </div>

          <aside class="friends">
            <h2><Icon name="users" size={16} />Freunde</h2>
            {#if own && loadError}
              <p class="dim">Offline</p>
            {:else if !view}
              <!-- Still loading: say nothing rather than "no friends". -->
            {:else if friendList.length === 0}
              <p class="dim">{own ? "Noch keine Freunde." : "Keine Freunde."}</p>
            {:else}
              {#each friendList as friend (friend.userId)}
                <button class="friend" onclick={() => launcher.navigate({ name: "profile", username: friend.username })}>
                  <Avatar person={friend} size={28} />
                  <span class="friend-name">{friend.username}</span>
                </button>
              {/each}
            {/if}
          </aside>
        </div>
      {:else if !own && view?.hidden}
        <div class="lock">
          <Icon name="lock" size={22} />
          <div>
            <p class="lock-title">{view.hidden === "friends" ? "Nur für Freunde sichtbar" : "Privat"}</p>
            <p class="dim">
              {view.username} zeigt Spielzeit, Erfolge und Freunde {view.hidden === "friends" ? "nur Freunden" : "niemandem"}.
            </p>
          </div>
        </div>
      {/if}
    </div>
  {/if}
</div>

{#if editing && view}
  <EditProfileDialog profile={view} onclose={() => (editing = false)} onsaved={onSaved} />
{/if}

{#snippet recentRow(item: Recent, game: ReturnType<typeof launcher.game>)}
  <span class="thumb">{#if game}<Cover {game} />{/if}</span>
  <span class="recent-name">{game?.name ?? item.gameId}</span>
  <span class="dim">{formatPlaytime(item.minutes)}</span>
  <span class="dim">{formatLastPlayed(item.lastPlayedAt)}</span>
{/snippet}

<style>
  .page {
    height: 100%;
    padding-bottom: 48px;
  }

  .body {
    max-width: 1000px;
    padding: 0 40px;
  }

  .calm {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 48px 40px;
    color: var(--text-3);
  }

  .head {
    display: flex;
    align-items: flex-start;
    gap: 20px;
  }

  /* Only the avatar rises into the banner (38 of its 84 px); name and lines stay below it. */
  .avatar-ring {
    display: inline-flex;
    margin-top: -38px;
    flex-shrink: 0;
    border-radius: 50%;
    box-shadow: 0 0 0 4px var(--bg);
  }

  .who {
    flex: 1;
    min-width: 0;
    padding-top: 10px;
  }

  .actions {
    display: flex;
    gap: 8px;
    padding-top: 12px;
  }

  h1 {
    font-size: 30px;
    overflow-wrap: anywhere;
  }

  .sub {
    margin-top: 4px;
    color: var(--text-3);
  }

  .pending {
    margin-top: 6px;
    font-size: 12px;
    color: var(--text-4);
  }

  .btn:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .columns {
    display: grid;
    grid-template-columns: 1fr 200px;
    gap: 32px;
    margin-top: 28px;
    align-items: start;
  }

  .main {
    min-width: 0;
  }

  .stats {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 12px;
    margin-bottom: 32px;
  }

  .stat {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 16px 18px;
    border-radius: 14px;
    background: var(--panel);
    box-shadow: inset 0 0 0 1px var(--line-soft);
  }

  .label {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 13px;
    color: var(--text-3);
  }

  .value {
    font-family: var(--font-display);
    font-size: 26px;
    font-weight: 600;
    letter-spacing: -0.02em;
  }

  h2 {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 18px;
    margin-bottom: 12px;
  }

  h2.spaced {
    margin-top: 32px;
  }

  .recent {
    width: 100%;
    display: grid;
    grid-template-columns: 96px 1fr auto auto 16px;
    align-items: center;
    gap: 18px;
    padding: 10px 14px 10px 10px;
    border-radius: 12px;
    text-align: left;
    background: var(--panel);
    box-shadow: inset 0 0 0 1px var(--line-soft);
    color: var(--text-3);
    transition: background-color 120ms var(--ease);
  }

  button.recent:hover {
    background: var(--panel-2);
  }

  .recent + .recent {
    margin-top: 8px;
  }

  .thumb {
    position: relative;
    width: 96px;
    height: 54px;
    border-radius: 8px;
    overflow: hidden;
    background: var(--panel-2);
  }

  .recent-name {
    font-weight: 600;
    color: var(--text);
    overflow-wrap: anywhere;
  }

  .dim {
    color: var(--text-4);
    font-size: 13px;
  }

  .badges {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .badge {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 6px 12px;
    border-radius: 999px;
    font-size: 13px;
    color: var(--accent);
    background: var(--accent-soft);
    box-shadow: inset 0 0 0 1px var(--accent-line);
  }

  .badge.generic {
    padding: 6px 9px;
  }

  .friends {
    padding: 16px;
    border-radius: 14px;
    background: var(--panel);
    box-shadow: inset 0 0 0 1px var(--line-soft);
  }

  .friend {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 8px;
    border-radius: 8px;
    text-align: left;
    color: var(--text-2);
    transition: background-color 120ms var(--ease);
  }

  .friend:hover {
    background: var(--panel-2);
  }

  .friend-name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 14px;
  }

  .lock {
    display: flex;
    align-items: center;
    gap: 14px;
    margin-top: 32px;
    padding: 20px 22px;
    border-radius: 14px;
    color: var(--text-3);
    background: var(--panel);
    box-shadow: inset 0 0 0 1px var(--line-soft);
  }

  .lock-title {
    font-weight: 600;
    color: var(--text);
    margin-bottom: 2px;
  }
</style>
