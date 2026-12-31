<script lang="ts">
  // The GameNest hex mark, same geometry as the desktop app and gamenest.cc.
  let { size = 26 }: { size?: number } = $props();
</script>

<svg width={size} height={size} viewBox="0 0 32 32" fill="none" aria-hidden="true">
  <path
    d="M16 3 27 9.3v13.4L16 29 5 22.7V9.3z"
    stroke="#34d399"
    stroke-width="1.8"
    stroke-opacity="0.9"
    stroke-linejoin="round"
  />
  <circle cx="16" cy="16" r="6.4" stroke="#34d399" stroke-opacity="0.4" stroke-width="1.2" />
  <circle cx="16" cy="16" r="3.6" fill="#34d399" />
</svg>
