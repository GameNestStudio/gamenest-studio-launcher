<script lang="ts">
  import { profileImages } from "../lib/profile-images.svelte";
  import type { Person } from "../lib/types";

  let { person, size }: { person: Person | null; size: number } = $props();

  const src = $derived(person ? profileImages.url(person.userId, "avatar", person.avatarVersion) : null);
  const letter = $derived(person?.username.charAt(0).toUpperCase() ?? "");
</script>

<span class="avatar" style:width="{size}px" style:height="{size}px" style:font-size="{Math.round(size * 0.46)}px">
  {#if src}
    <img {src} alt="" draggable="false" />
  {:else}
    <span aria-hidden="true">{letter}</span>
  {/if}
</span>

<style>
  .avatar {
    display: grid;
    place-items: center;
    flex-shrink: 0;
    overflow: hidden;
    border-radius: 50%;
    font-weight: 700;
    background: var(--accent-soft);
    color: var(--accent);
    box-shadow: inset 0 0 0 1px var(--accent-line);
  }

  img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
</style>
