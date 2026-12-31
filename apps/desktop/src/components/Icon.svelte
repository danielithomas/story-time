<script lang="ts">
  import { icons, type IconName } from "../lib/icons";

  /** An icon beside words that say the same, so a screen reader passes over it. It takes the colour of its text. */
  let { name, size = 16 }: { name: IconName; size?: number } = $props();
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width="2"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true">{@html icons[name]}</svg
>

<style>
  svg {
    flex: none;
  }
</style>
