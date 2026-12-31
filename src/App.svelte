<script lang="ts">
  import { fade, fly } from "svelte/transition";
  import { launcher } from "./lib/launcher.svelte";
  import FriendsPanel from "./components/FriendsPanel.svelte";
  import Icon from "./components/Icon.svelte";
  import MenuDialogs from "./components/MenuDialogs.svelte";
  import TitleBar from "./components/TitleBar.svelte";
  import Achievements from "./pages/Achievements.svelte";
  import Downloads from "./pages/Downloads.svelte";
  import Library from "./pages/Library.svelte";
  import Login from "./pages/Login.svelte";
  import Profile from "./pages/Profile.svelte";
  import Settings from "./pages/Settings.svelte";
  import Shop from "./pages/Shop.svelte";
  import ShopGame from "./pages/ShopGame.svelte";

  const pageKey = $derived(
    launcher.route.name === "shop-game"
      ? `shop-game:${launcher.route.gameId}`
      : launcher.route.name === "profile"
        ? `profile:${launcher.route.username ?? ""}`
        : launcher.route.name,
  );
</script>

<div class="shell">
  <TitleBar />
  <main>
    <!-- Signed out, only the settings page takes its place. Also while signed in, to add an account or
         renew an ended sign-in. -->
    {#if launcher.ready && (launcher.signInPrompt || (!launcher.signedIn && launcher.route.name !== "settings"))}
      <div class="view" in:fade={{ duration: 120 }}>
        <Login />
      </div>
    {:else if launcher.ready}
      {#key pageKey}
        <div class="view" in:fade={{ duration: 120 }}>
          {#if launcher.route.name === "shop"}
            <Shop section={launcher.route.section} />
          {:else if launcher.route.name === "shop-game"}
            <ShopGame gameId={launcher.route.gameId} kind={launcher.route.kind} />
          {:else if launcher.route.name === "library"}
            <Library gameId={launcher.route.gameId} />
          {:else if launcher.route.name === "achievements"}
            <Achievements />
          {:else if launcher.route.name === "downloads"}
            <Downloads />
          {:else if launcher.route.name === "profile"}
            <Profile username={launcher.route.username} />
          {:else if launcher.route.name === "settings"}
            <Settings />
          {/if}
        </div>
      {/key}
    {/if}

    {#if launcher.signedIn && launcher.friendsOpen}
      <FriendsPanel />
    {/if}

    <MenuDialogs />

    {#if launcher.notice}
      <div class="notice" class:info={launcher.notice.kind === "info"} role="alert" transition:fly={{ y: 16, duration: 160 }}>
        <Icon name={launcher.notice.kind === "info" ? "info" : "alert"} size={18} />
        <span>{launcher.notice.text}</span>
        <button aria-label="Hinweis schließen" onclick={() => launcher.dismissNotice()}>
          <Icon name="close" size={16} />
        </button>
      </div>
    {/if}
  </main>
</div>

<style>
  .shell {
    position: relative;
    display: flex;
    flex-direction: column;
    height: 100%;
  }

  main {
    position: relative;
    flex: 1;
    min-height: 0;
  }

  .view {
    position: absolute;
    inset: 0;
  }

  .notice {
    position: absolute;
    left: 50%;
    bottom: 24px;
    transform: translateX(-50%);
    /* Above the dialogs: an error of a dialog's step must stay readable. */
    z-index: 35;
    display: flex;
    align-items: center;
    gap: 10px;
    max-width: min(640px, calc(100% - 48px));
    padding: 12px 12px 12px 16px;
    border-radius: 12px;
    background: #2a1416;
    color: #fecaca;
    box-shadow:
      inset 0 0 0 1px rgba(248, 113, 113, 0.35),
      0 12px 32px rgba(0, 0, 0, 0.45);
  }

  .notice.info {
    background: var(--panel-2);
    color: var(--text);
    box-shadow:
      inset 0 0 0 1px var(--line),
      0 12px 32px rgba(0, 0, 0, 0.45);
  }

  .notice button {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border-radius: 8px;
    opacity: 0.8;
  }

  .notice button:hover {
    opacity: 1;
    background: rgba(255, 255, 255, 0.08);
  }
</style>
