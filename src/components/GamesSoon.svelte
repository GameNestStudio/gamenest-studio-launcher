<!-- The games area while the games are not public yet: a heading and the request for access. -->
<script lang="ts">
  import { launcher } from "../lib/launcher.svelte";
  import Icon from "./Icon.svelte";

  const requested = $derived(launcher.gamesAccess === "requested");

  $effect(() => {
    if (launcher.signedIn && !launcher.offlineMode && launcher.gamesAccess === null) void launcher.loadGamesAccess();
  });
</script>

<section class="soon">
  <h1>Coming soon</h1>
  <div aria-live="polite">
    <button
      class="btn btn-lg {requested ? 'btn-secondary done' : 'btn-primary'}"
      disabled={requested || launcher.requestingAccess}
      onclick={() => launcher.requestGamesAccess()}
    >
      {#if requested}<Icon name="check" size={18} stroke={2.2} />Angefragt{:else}Request access{/if}
    </button>
  </div>
</section>

<style>
  .soon {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 24px;
    text-align: center;
  }

  h1 {
    font-size: 56px;
  }

  /* Only says what happened; it must not look or feel like something to press. */
  .done {
    pointer-events: none;
    color: var(--accent);
  }
</style>
