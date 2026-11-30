<script lang="ts">
  // A line chart over the seconds of a load test. The charts of a test
  // share one cursor, so a peak in one can be read against the others.
  import { untrack } from "svelte";
  import { alignTo, blend, linePath, nearest, niceMax, ticks } from "../lib/chart";

  interface Series {
    label: string;
    values: (number | null)[];
    /** How the line is told apart: its weight and dashes, not color alone. */
    style: "main" | "quiet" | "dashed" | "bad";
  }

  interface Props {
    title: string;
    /** The second each value belongs to. */
    seconds: number[];
    series: Series[];
    format: (value: number) => string;
    /** A line the values must be read against, such as a CPU limit. */
    limit?: { label: string; value: number } | null;
    /** The top of the axis, where the values have a natural one. */
    max?: number | null;
    /** The second the axis runs to, so a running test grows into it. */
    until?: number | null;
    height?: number;
    /** The index the pointer or the keyboard is on, or -1. */
    cursor: number;
    /** Whether the test is still running: the newest point is marked. */
    live?: boolean;
    /** Tint the ground under the main line; for the chart that matters most. */
    area?: boolean;
  }

  let {
    title,
    seconds,
    series,
    format,
    limit = null,
    max = null,
    until = null,
    height = 120,
    cursor = $bindable(),
    live = false,
    area = false,
  }: Props = $props();

  const uid = $props.id();

  const LEFT = 56;
  const RIGHT = 4;
  const TOP = 8;
  const BOTTOM = 20;

  let width = $state(600);
  /** Whether the pointer or the keyboard is on this chart. The others
      show the same second in their captions, without a tooltip each. */
  let active = $state(false);

  /** The top the values call for: where the axis is going. */
  const goal = $derived(
    max ??
      niceMax(
        Math.max(limit?.value ?? 0, ...series.flatMap((s) => s.values.map((v) => v ?? 0))) * 1.05,
      ),
  );

  // What is drawn trails what was measured by under a second and eases
  // toward it, so a new point grows out of the end of the line instead of
  // appearing, and a smoothed curve settles instead of jumping. A new
  // reading arriving mid-way starts from where the drawing is, never from
  // where it was meant to be, so nothing ever jumps.
  let drawnSeconds = $state(untrack(() => seconds.slice()));
  let drawnValues = $state(untrack(() => series.map((s) => s.values.slice())));
  let drawnTop = $state(untrack(() => goal));
  let frame = 0;
  let updated = 0;

  $effect(() => {
    const toSeconds = seconds.slice();
    const toValues = series.map((s) => s.values.slice());
    const toTop = goal;
    const running = live;
    untrack(() => {
      cancelAnimationFrame(frame);
      const now = performance.now();
      const gap = now - updated;
      updated = now;
      const still =
        !running ||
        drawnSeconds.length === 0 ||
        toSeconds.length === 0 ||
        window.matchMedia("(prefers-reduced-motion: reduce)").matches;
      if (still) {
        drawnSeconds = toSeconds;
        drawnValues = toValues;
        drawnTop = toTop;
        return;
      }
      // About as long as readings take to come, so there is always motion.
      const duration = Math.min(Math.max(gap, 300), 1500);
      const fromSeconds = alignTo(drawnSeconds, toSeconds.length);
      const fromValues = toValues.map((values, k) =>
        alignTo(drawnValues[k] ?? values, values.length),
      );
      const fromTop = drawnTop;
      const begun = now;
      frame = requestAnimationFrame(function step(at) {
        const t = Math.min((at - begun) / duration, 1);
        drawnSeconds = blend(fromSeconds, toSeconds, t) as number[];
        drawnValues = toValues.map((values, k) => blend(fromValues[k] ?? values, values, t));
        drawnTop = fromTop + (toTop - fromTop) * t;
        if (t < 1) frame = requestAnimationFrame(step);
      });
    });
    return () => cancelAnimationFrame(frame);
  });

  /** The lines as drawn, which the tooltip does not use: it reads the measured values. */
  const drawn = $derived(
    series.map((line, k) => ({ ...line, values: drawnValues[k] ?? line.values })),
  );
  const first = $derived(drawnSeconds[0] ?? 0);
  const last = $derived(Math.max(until ?? 0, drawnSeconds.at(-1) ?? 0));
  const span = $derived(Math.max(last - first, 1));
  const x = (i: number) =>
    LEFT + (((drawnSeconds[i] ?? 0) - first) / span) * (width - LEFT - RIGHT);
  const y = (value: number) => TOP + (1 - value / drawnTop) * (height - TOP - BOTTOM);
  const shown = $derived(cursor >= 0 && cursor < seconds.length ? cursor : -1);
  /** The tooltip sits on the side of the cursor with more room. */
  const flipped = $derived(shown >= 0 && x(shown) > width / 2);

  const lead = $derived((drawn.find((s) => s.style === "main") ?? drawn[0])?.values ?? []);
  /** The newest value of the main line, where the pulse sits. */
  const newest = $derived.by(() => {
    for (let i = lead.length - 1; i >= 0; i--) if (lead[i] !== null) return i;
    return -1;
  });
  /** The ground under the main line, when it has no gaps. */
  const ground = $derived(
    area && lead.length > 1 && lead.every((v) => v !== null)
      ? `${linePath(lead, x, y)} L${x(lead.length - 1).toFixed(1)} ${y(0).toFixed(1)} L${x(0).toFixed(1)} ${y(0).toFixed(1)} Z`
      : "",
  );

  function leave(): void {
    active = false;
    cursor = -1;
  }

  function point(event: PointerEvent): void {
    active = true;
    const left = (event.currentTarget as Element).getBoundingClientRect().left;
    cursor = nearest(
      seconds.map((_, i) => x(i)),
      event.clientX - left,
    );
  }

  function keys(event: KeyboardEvent): void {
    const end = seconds.length - 1;
    const from = shown >= 0 ? shown : end;
    const to =
      event.key === "ArrowLeft"
        ? from - 1
        : event.key === "ArrowRight"
          ? from + 1
          : event.key === "Home"
            ? 0
            : event.key === "End"
              ? end
              : null;
    if (event.key === "Escape") leave();
    if (to === null) return;
    event.preventDefault();
    active = true;
    cursor = Math.min(end, Math.max(0, to));
  }
</script>

{#snippet swatch(style: string)}
  <svg width="14" height="6" aria-hidden="true"
    ><line x1="1" y1="3" x2="13" y2="3" class={style} /></svg
  >
{/snippet}

<figure>
  <figcaption>
    <span class="title">{title}</span>
    <span class="legend">
      {#if series.length > 1 || (shown >= 0 && !active)}
        {#each series as line (line.label)}
          {@const value = line.values[shown]}
          <span class="key">
            {@render swatch(line.style)}{line.label}
            {#if shown >= 0 && !active}
              <span class="num reading"
                >{value === null || value === undefined ? "–" : format(value)}</span
              >
            {/if}
          </span>
        {/each}
      {/if}
      {#if limit}
        <span class="key">{@render swatch("limit")}{limit.label} {format(limit.value)}</span>
      {/if}
    </span>
  </figcaption>
  <div class="plot" bind:clientWidth={width}>
    <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
    <svg
      {width}
      {height}
      role="img"
      aria-label="{title} over time. The arrow keys read one second after another."
      tabindex="0"
      onpointermove={point}
      onpointerdown={point}
      onpointerleave={leave}
      onblur={leave}
      onkeydown={keys}
    >
      {#each ticks(goal, 2) as tick (tick)}
        <line x1={LEFT} x2={width - RIGHT} y1={y(tick)} y2={y(tick)} class="grid" />
        <text x={LEFT - 8} y={y(tick)} class="axis" text-anchor="end" dominant-baseline="middle"
          >{format(tick)}</text
        >
      {/each}
      {#if seconds.length}
        {#if last - first >= 4}
          <text x={(LEFT + width - RIGHT) / 2} y={height - 4} class="axis" text-anchor="middle"
            >{Math.round((first + last) / 2)} s</text
          >
        {/if}
        <text x={LEFT} y={height - 4} class="axis">{Math.round(first)} s</text>
        <text x={width - RIGHT} y={height - 4} class="axis" text-anchor="end"
          >{Math.round(last)} s</text
        >
      {/if}
      {#if limit}
        <line x1={LEFT} x2={width - RIGHT} y1={y(limit.value)} y2={y(limit.value)} class="limit" />
      {/if}
      {#if ground}
        <defs>
          <linearGradient id="{uid}-ground" x1="0" x2="0" y1="0" y2="1">
            <stop offset="0" class="ground-top" />
            <stop offset="1" class="ground-bottom" />
          </linearGradient>
        </defs>
        <path d={ground} style:fill="url(#{uid}-ground)" class="ground" />
      {/if}
      {#each drawn as line (line.label)}
        <path d={linePath(line.values, x, y)} class={line.style} />
      {/each}
      {#if live && newest >= 0}
        {@const at = lead[newest] ?? 0}
        <circle cx={x(newest)} cy={y(at)} r="3.5" class="beat" />
      {/if}
      {#if shown >= 0}
        <line x1={x(shown)} x2={x(shown)} y1={TOP} y2={height - BOTTOM} class="cursor" />
        {#each drawn as line (line.label)}
          {@const value = line.values[shown]}
          {#if value !== null && value !== undefined}
            <circle cx={x(shown)} cy={y(value)} r="4" class="dot {line.style}" />
          {/if}
        {/each}
      {/if}
    </svg>
    {#if shown >= 0 && active}
      <div class="tip" class:flipped style:left="{x(shown)}px" aria-live="polite">
        <span class="when num">{Math.round(seconds[shown] ?? 0)} s</span>
        {#each series as line (line.label)}
          {@const value = line.values[shown]}
          <span class="key">
            {@render swatch(line.style)}
            <span>{line.label}</span>
            <span class="num value"
              >{value === null || value === undefined ? "–" : format(value)}</span
            >
          </span>
        {/each}
      </div>
    {/if}
  </div>
</figure>

<style>
  figure {
    margin: 0;
    min-width: 0;
  }

  figcaption {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--s1) var(--s4);
    margin-bottom: var(--s1);
  }

  .title {
    color: var(--on-surface-variant);
    font-size: var(--b1);
    font-weight: 500;
    letter-spacing: 0.01em;
  }

  .legend {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s1) var(--s3);
    color: var(--on-surface-variant);
    font-size: var(--fs-meta);
  }

  .key {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .reading {
    color: var(--on-surface);
    font-weight: 500;
  }

  .plot {
    position: relative;
    min-width: 0;
  }

  .plot > svg {
    display: block;
    overflow: visible;
    touch-action: pan-y;
  }

  .tip {
    position: absolute;
    top: var(--s1);
    z-index: 1;
    display: grid;
    gap: 2px;
    min-width: 130px;
    padding: var(--s2) var(--s3);
    border-radius: var(--r-xs);
    background: var(--surface-container);
    box-shadow: var(--elevation-2);
    font-size: var(--fs-meta);
    white-space: nowrap;
    pointer-events: none;
    transform: translateX(12px);
  }

  .tip.flipped {
    transform: translateX(calc(-100% - 12px));
  }

  .when {
    color: var(--on-surface-variant);
  }

  .value {
    margin-left: auto;
    padding-left: var(--s3);
    font-weight: 500;
  }

  path,
  line {
    fill: none;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .main {
    stroke: var(--primary);
    stroke-width: 1.75;
  }

  .quiet {
    stroke: var(--outline);
    stroke-width: 1.25;
  }

  .dashed {
    stroke: var(--on-surface-variant);
    stroke-width: 1.25;
    stroke-dasharray: 3 4;
  }

  .bad {
    stroke: var(--error);
    stroke-width: 1.75;
  }

  .limit {
    stroke: var(--on-surface-variant);
    stroke-width: 1;
    stroke-dasharray: 8 4;
  }

  path.ground {
    stroke: none;
  }

  .ground-top {
    stop-color: var(--primary);
    stop-opacity: 0.2;
  }

  .ground-bottom {
    stop-color: var(--primary);
    stop-opacity: 0;
  }

  .beat {
    fill: var(--primary);
    stroke: none;
  }

  .grid {
    stroke: var(--divider);
    stroke-width: 1;
  }

  .cursor {
    stroke: var(--outline);
    stroke-width: 1;
  }

  .axis {
    fill: var(--on-surface-variant);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
  }

  .dot {
    stroke: var(--surface);
    stroke-width: 2;
    stroke-dasharray: none;
  }

  .dot.main {
    fill: var(--primary);
  }

  .dot.quiet {
    fill: var(--outline);
  }

  .dot.dashed {
    fill: var(--on-surface-variant);
  }

  .dot.bad {
    fill: var(--error);
  }
</style>
