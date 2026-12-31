<script lang="ts" module>
  let instance = 0;

  function hash(text: string): number {
    let h = 2166136261;
    for (let i = 0; i < text.length; i++) {
      h ^= text.charCodeAt(i);
      h = Math.imul(h, 16777619);
    }
    return h >>> 0;
  }

  function rng(seed: number): () => number {
    let a = seed;
    return () => {
      a = (a + 0x6d2b79f5) | 0;
      let t = Math.imul(a ^ (a >>> 15), 1 | a);
      t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
  }

  function hexPoints(cx: number, cy: number, r: number): string {
    const points: string[] = [];
    for (let i = 0; i < 6; i++) {
      const angle = (Math.PI / 3) * i - Math.PI / 2;
      points.push(`${(cx + r * Math.cos(angle)).toFixed(1)},${(cy + r * Math.sin(angle)).toFixed(1)}`);
    }
    return points.join(" ");
  }

  interface Cell {
    points: string;
    opacity: number;
    filled: boolean;
  }

  function buildArt(id: string) {
    const random = rng(hash(id));
    const cx = 380 + random() * 150;
    const cy = 120 + random() * 110;
    const r = 34;
    const w = Math.sqrt(3) * r;
    const cells: Cell[] = [];
    for (let row = -4; row <= 4; row++) {
      for (let col = -5; col <= 5; col++) {
        const x = cx + col * w + (row % 2 !== 0 ? w / 2 : 0);
        const y = cy + row * r * 1.5;
        const distance = Math.hypot(x - cx, y - cy);
        if (distance > 230 || random() < 0.18) continue;
        cells.push({
          points: hexPoints(x, y, r - 3),
          opacity: Math.max(0.05, 0.55 - distance / 420),
          filled: random() < 0.12,
        });
      }
    }
    return {
      cx,
      cy,
      glowX: 10 + random() * 25,
      glowY: 70 + random() * 30,
      cells,
      core: hexPoints(cx, cy, 70),
      coreInner: hexPoints(cx, cy, 44),
    };
  }
</script>

<script lang="ts">
  import { itemIcons } from "../lib/item-icons.svelte";
  import type { Game } from "../lib/types";

  // `wide`: a banner that lays a title over its left half. There a logo sits at the right, where
  // the generated pattern has its centre too; thumbs and cards keep it in the middle.
  let { game, wide = false }: { game: Game; wide?: boolean } = $props();

  const uid = `cover-${instance++}`;
  // An entry with a logo shows only that; all others keep the generated pattern.
  const logo = $derived(itemIcons.of(game));
  const art = $derived(buildArt(game.id));
  const primary = $derived(game.palette[0]);
  const secondary = $derived(game.palette[1]);
</script>

{#if logo.status !== "none"}
  <div class="logo" class:wide aria-hidden="true">
    {#if logo.status === "ready"}
      <img src={logo.dataUrl} alt="" draggable="false" />
    {/if}
  </div>
{:else}
<svg viewBox="0 0 640 360" preserveAspectRatio="xMidYMid slice" aria-hidden="true">
  <defs>
    <radialGradient id="{uid}-a" cx={art.cx / 640} cy={art.cy / 360} r="0.6">
      <stop offset="0" stop-color={primary} stop-opacity="0.6" />
      <stop offset="1" stop-color={primary} stop-opacity="0" />
    </radialGradient>
    <radialGradient id="{uid}-b" cx="{art.glowX}%" cy="{art.glowY}%" r="0.55">
      <stop offset="0" stop-color={secondary} stop-opacity="0.4" />
      <stop offset="1" stop-color={secondary} stop-opacity="0" />
    </radialGradient>
  </defs>
  <rect width="640" height="360" fill="#0c0c11" />
  <rect width="640" height="360" fill="url(#{uid}-b)" />
  <rect width="640" height="360" fill="url(#{uid}-a)" />
  {#each art.cells as cell, i (i)}
    <polygon
      points={cell.points}
      fill={cell.filled ? primary : "none"}
      fill-opacity={cell.filled ? cell.opacity * 0.5 : 0}
      stroke={primary}
      stroke-opacity={cell.opacity}
      stroke-width="1.5"
    />
  {/each}
  <polygon points={art.core} fill={primary} fill-opacity="0.18" stroke={secondary} stroke-width="3" />
  <polygon points={art.coreInner} fill="none" stroke={primary} stroke-opacity="0.7" stroke-width="2" />
</svg>
{/if}

<style>
  svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    display: block;
  }

  .logo {
    position: absolute;
    inset: 0;
    background: #0c0c11;
  }

  /* A box of 78 % of the tile, placed by hand: a percentage height inside a grid or flex
     container is measured against the picture itself, not against the tile. */
  .logo img {
    position: absolute;
    top: 11%;
    left: 11%;
    width: 78%;
    height: 78%;
    object-fit: contain;
  }

  /* In a banner: at most 34 % of the width, at the right edge, so that it stays clear of the
     title and the text at the left in every window size. */
  .logo.wide img {
    left: auto;
    right: 6%;
    width: 34%;
    object-position: 100% 50%;
  }
</style>
