<script lang="ts">
  import { profileImages } from "../lib/profile-images.svelte";

  let { userId, version, height }: { userId: string; version: number | null; height: number } = $props();

  const src = $derived(profileImages.url(userId, "banner", version));
</script>

<div class="banner" style:height="{height}px">
  {#if src}
    <img {src} alt="" draggable="false" />
  {/if}
</div>

<style>
  .banner {
    width: 100%;
    overflow: hidden;
    background: linear-gradient(135deg, var(--panel), var(--accent-soft));
  }

  img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
</style>
