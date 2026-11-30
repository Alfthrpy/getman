<script lang="ts">
  // Stages: how the users change over a test. Each row says how long, and
  // how many users there are at its end; between two rows the number rises
  // or falls evenly. The line under the rows is the test as it will go.
  import { stageLine, stagePreset, type StageRow } from "../lib/load";
  import Icon from "./Icon.svelte";

  interface Props {
    rows: StageRow[];
    /** The users the presets scale to. */
    peak: number;
    disabled?: boolean;
  }

  let { rows = $bindable(), peak, disabled = false }: Props = $props();

  const W = 360;
  const H = 56;
  const line = $derived(stageLine(rows));
  const end = $derived(line.at(-1)?.[0] ?? 1);
  const top = $derived(Math.max(1, ...line.map(([, users]) => users)));
  const x = (t: number) => (t / Math.max(end, 1)) * W;
  const y = (users: number) => H - 4 - (users / top) * (H - 12);
  const path = $derived(line.map(([t, u], i) => `${i ? "L" : "M"}${x(t)} ${y(u)}`).join(" "));

  function add(): void {
    const last = rows.at(-1);
    rows = [...rows, { duration: "10", users: last?.users ?? "10" }];
  }

  function remove(at: number): void {
    rows = rows.filter((_, i) => i !== at);
  }
</script>

<div class="stages">
  <div class="presets">
    <span class="bitmap muted">Start from</span>
    <button type="button" class="chip" {disabled} onclick={() => (rows = stagePreset("step", peak))}
      >Step up</button
    >
    <button
      type="button"
      class="chip"
      {disabled}
      onclick={() => (rows = stagePreset("spike", peak))}>Spike</button
    >
    <button type="button" class="chip" {disabled} onclick={() => (rows = stagePreset("ramp", peak))}
      >Ramp and hold</button
    >
  </div>

  <ol>
    {#each rows as row, i (i)}
      <li>
        <span class="n muted num">{i + 1}</span>
        <span class="muted">Over</span>
        <input
          class="input short"
          inputmode="decimal"
          aria-label="Seconds of stage {i + 1}"
          bind:value={row.duration}
          {disabled}
        />
        <span class="muted">s go to</span>
        <input
          class="input short"
          inputmode="numeric"
          aria-label="Users at the end of stage {i + 1}"
          bind:value={row.users}
          {disabled}
        />
        <span class="muted">users</span>
        <button
          type="button"
          class="icon-btn"
          aria-label="Remove stage {i + 1}"
          title="Remove"
          {disabled}
          onclick={() => remove(i)}><Icon name="close" /></button
        >
      </li>
    {/each}
  </ol>

  <button type="button" class="btn quiet add" {disabled} onclick={add}
    ><Icon name="plus" /> Add stage</button
  >

  {#if line.length > 1}
    <svg
      viewBox="0 0 {W} {H}"
      preserveAspectRatio="none"
      role="img"
      aria-label="The users over time"
    >
      <path d="{path} L{W} {H - 4} L0 {H - 4} Z" class="fill" />
      <path d={path} class="line" />
    </svg>
    <p class="muted summary num">
      {rows.length}
      {rows.length === 1 ? "stage" : "stages"} · up to {top} users · {Math.round(end)} s
    </p>
  {/if}
</div>

<style>
  .stages {
    display: grid;
    gap: var(--s2);
    flex: 1 0 100%;
  }

  .presets {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--s2);
  }

  .chip {
    height: 24px;
    padding: 0 var(--s3);
    border: 0;
    border-radius: var(--r-full);
    background: var(--surface-container-high);
    color: var(--on-surface-variant);
    font-size: var(--fs-meta);
    font-weight: 500;
  }

  .chip:hover:not(:disabled) {
    background: var(--surface-container-highest);
    color: var(--on-surface);
  }

  ol {
    display: grid;
    gap: var(--s1);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: flex;
    align-items: center;
    gap: var(--s2);
  }

  .n {
    min-width: 2ch;
    text-align: right;
  }

  .short {
    width: 72px;
  }

  .add {
    justify-self: start;
  }

  svg {
    width: 100%;
    max-width: 480px;
    height: 56px;
  }

  .line {
    fill: none;
    stroke: var(--primary);
    stroke-width: 1.75;
    stroke-linejoin: round;
    vector-effect: non-scaling-stroke;
  }

  .fill {
    fill: var(--primary);
    fill-opacity: 0.12;
    stroke: none;
  }

  .summary {
    margin: 0;
    font-size: var(--fs-meta);
  }
</style>
