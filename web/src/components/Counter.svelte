<script lang="ts">
  // A figure that eases to its new value instead of jumping, so a stat
  // that updates every second reads as moving, not flickering.
  import { untrack } from "svelte";

  interface Props {
    value: number;
    format?: (value: number) => string;
    /** How long a change takes, in ms. */
    duration?: number;
  }

  let { value, format = (n) => String(Math.round(n)), duration = 700 }: Props = $props();

  let shown = $state(untrack(() => value));

  $effect(() => {
    const to = value;
    const from = untrack(() => shown);
    if (
      from === to ||
      duration <= 0 ||
      window.matchMedia("(prefers-reduced-motion: reduce)").matches
    ) {
      shown = to;
      return;
    }
    const start = performance.now();
    let frame = requestAnimationFrame(function step(now) {
      const t = Math.min((now - start) / duration, 1);
      shown = from + (to - from) * (1 - (1 - t) ** 3);
      if (t < 1) frame = requestAnimationFrame(step);
    });
    return () => cancelAnimationFrame(frame);
  });
</script>

<span class="num">{format(shown)}</span>
