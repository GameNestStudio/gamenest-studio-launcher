<script lang="ts">
  import { icons, type IconName } from "../lib/icons";

  let {
    name,
    size = 18,
    stroke = 1.8,
    filled = false,
  }: { name: IconName; size?: number; stroke?: number; filled?: boolean } = $props();
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill={filled ? "currentColor" : "none"}
  stroke="currentColor"
  stroke-width={stroke}
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
>
  <path d={icons[name]} />
</svg>

<style>
  svg {
    flex-shrink: 0;
    display: block;
  }
</style>
