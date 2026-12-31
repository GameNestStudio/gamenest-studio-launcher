<script lang="ts">
  import { onMount } from "svelte";
  import { launcher } from "../lib/launcher.svelte";
  import { isOwnProfile } from "../lib/profile-logic";
  import type { Route } from "../lib/types";
  import type { IconName } from "../lib/icons";
  import { inTauri, isWindowMaximized, minimizeWindow, onWindowResized, toggleMaximizeWindow } from "../lib/window";
  import AppMenu from "./AppMenu.svelte";
  import Avatar from "./Avatar.svelte";
  import Icon from "./Icon.svelte";

  const tabs: { label: string; icon: IconName; route: Route; match: Route["name"][] }[] = [
    { label: "Shop", icon: "store", route: { name: "shop" }, match: ["shop", "shop-game"] },
    { label: "Bibliothek", icon: "library", route: { name: "library" }, match: ["library"] },
    { label: "Erfolge", icon: "trophy", route: { name: "achievements" }, match: ["achievements"] },
    { label: "Downloads", icon: "download", route: { name: "downloads" }, match: ["downloads"] },
  ];

  let maximized = $state(false);
  const activeCount = $derived(launcher.activeDownloads.length);
  const name = $derived(launcher.account?.username ?? "Profil");
  const initial = $derived(launcher.account?.username?.charAt(0).toUpperCase() ?? "?");
  const offlineHint = $derived(
    launcher.offlineMode
      ? "Der Launcher spricht nicht mit dem GameNest-Server. Spielzeit und Erfolge werden gesendet, sobald du wieder online gehst."
      : launcher.serverOffline
        ? "Keine Verbindung zum GameNest-Server. Spielzeit wird gesendet, sobald du wieder online bist."
        : "Der Shop konnte nicht aktualisiert werden. Du siehst den zuletzt geladenen Stand.",
  );

  onMount(() => {
    let unlisten: (() => void) | undefined;
    const refresh = async () => {
      maximized = await isWindowMaximized();
    };
    refresh();
    onWindowResized(refresh).then((stop) => (unlisten = stop));
    return () => unlisten?.();
  });
</script>

<header class="titlebar" data-tauri-drag-region>
  <!-- The menu's trigger is no drag region: dragging would swallow its click. -->
  <AppMenu />

  {#if launcher.signedIn}
    <nav aria-label="Hauptbereiche">
      {#each tabs as tab (tab.label)}
        {@const active = tab.match.includes(launcher.route.name)}
        <button
          class="tab"
          class:active
          aria-current={active ? "page" : undefined}
          onclick={() => launcher.navigate(tab.route)}
        >
          <Icon name={tab.icon} size={17} />
          {tab.label}
          {#if tab.label === "Downloads" && activeCount > 0}
            <span class="badge mono">{activeCount}</span>
          {/if}
        </button>
      {/each}
    </nav>
  {/if}

  <div class="spacer" data-tauri-drag-region></div>

  {#if launcher.signedIn}
    {#if launcher.offlineMode || launcher.serverOffline || launcher.catalogOffline}
      <span class="sample" title={offlineHint}>{launcher.offlineMode ? "Offline-Modus" : "Offline"}</span>
    {/if}

    <button
      class="friends"
      class:active={launcher.friendsOpen}
      aria-label="Freunde"
      aria-expanded={launcher.friendsOpen}
      aria-haspopup="dialog"
      onclick={() => (launcher.friendsOpen ? launcher.closeFriends() : launcher.openFriends())}
    >
      <Icon name="users" size={19} />
      {#if launcher.incomingCount > 0}
        <span class="badge mono">{launcher.incomingCount}</span>
      {/if}
    </button>

    <button
      class="profile"
      class:active={launcher.route.name === "profile" &&
        isOwnProfile(launcher.route.username, launcher.account?.username)}
      onclick={() => launcher.navigate({ name: "profile" })}
    >
      {#if launcher.friends?.me}
        <Avatar person={launcher.friends.me} size={28} />
      {:else}
        <span class="avatar">{initial}</span>
      {/if}
      <span>{name}</span>
    </button>
  {/if}

  {#if inTauri}
    <div class="controls">
      <button aria-label="Minimieren" onclick={minimizeWindow}><Icon name="minimize" size={16} stroke={1.5} /></button>
      <button aria-label={maximized ? "Verkleinern" : "Maximieren"} onclick={toggleMaximizeWindow}>
        <Icon name={maximized ? "restore" : "maximize"} size={14} stroke={1.5} />
      </button>
      <!-- Rust decides whether that quits at once or asks first. -->
      <button class="close" aria-label="Schließen" onclick={() => launcher.quit()}>
        <Icon name="close" size={16} stroke={1.5} />
      </button>
    </div>
  {/if}
</header>

<style>
  /* Above the friends sidebar and the dialogs, so the open menu is never covered. */
  .titlebar {
    position: relative;
    z-index: 40;
    display: flex;
    align-items: center;
    gap: 6px;
    height: var(--titlebar-h);
    padding-left: 18px;
    background: rgba(12, 12, 15, 0.92);
    border-bottom: 1px solid var(--line-soft);
  }

  nav {
    display: flex;
    align-items: stretch;
    height: 100%;
    gap: 2px;
  }

  .tab {
    position: relative;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 14px;
    color: var(--text-3);
    font-weight: 500;
    transition: color 120ms var(--ease);
  }

  .tab:hover {
    color: var(--text);
  }

  .tab.active {
    color: var(--text);
  }

  .tab::after {
    content: "";
    position: absolute;
    left: 14px;
    right: 14px;
    bottom: -1px;
    height: 2px;
    border-radius: 2px;
    background: var(--accent);
    transform: scaleX(0);
    transition: transform 160ms var(--ease);
  }

  .tab.active::after {
    transform: scaleX(1);
  }

  .badge {
    min-width: 18px;
    height: 18px;
    padding: 0 5px;
    border-radius: 9px;
    font-size: 11px;
    line-height: 18px;
    text-align: center;
    background: var(--accent);
    color: var(--accent-ink);
  }

  .spacer {
    flex: 1;
    height: 100%;
  }

  .sample {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.04em;
    color: #fbbf24;
    background: rgba(251, 191, 36, 0.1);
    border: 1px solid rgba(251, 191, 36, 0.25);
    padding: 3px 8px;
    border-radius: 6px;
    margin-right: 8px;
  }

  .friends {
    position: relative;
    display: grid;
    place-items: center;
    width: 38px;
    height: 38px;
    border-radius: 50%;
    color: var(--text-3);
    transition: background-color 120ms var(--ease);
  }

  .friends:hover,
  .friends.active {
    background: rgba(244, 244, 245, 0.07);
    color: var(--text);
  }

  .friends .badge {
    position: absolute;
    top: 0;
    right: -2px;
    min-width: 16px;
    height: 16px;
    padding: 0 4px;
    font-size: 10px;
    line-height: 16px;
  }

  .profile {
    display: flex;
    align-items: center;
    gap: 9px;
    height: 38px;
    padding: 0 12px 0 5px;
    border-radius: 19px;
    color: var(--text-2);
    font-weight: 500;
    transition: background-color 120ms var(--ease);
  }

  .profile:hover,
  .profile.active {
    background: rgba(244, 244, 245, 0.07);
    color: var(--text);
  }

  .avatar {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border-radius: 50%;
    font-size: 13px;
    font-weight: 700;
    background: var(--accent-soft);
    color: var(--accent);
    box-shadow: inset 0 0 0 1px var(--accent-line);
  }

  .controls {
    display: flex;
    height: 100%;
    margin-left: 10px;
  }

  .controls button {
    display: grid;
    place-items: center;
    width: 46px;
    height: 100%;
    color: var(--text-3);
    transition: background-color 100ms linear;
  }

  .controls button:hover {
    background: rgba(244, 244, 245, 0.08);
    color: var(--text);
  }

  .controls .close:hover {
    background: #e81123;
    color: #fff;
  }
</style>
