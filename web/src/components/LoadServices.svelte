<script lang="ts">
  // The chips that choose which of the stack's services a load test shows.
  import { toggleService, type ServiceUse } from "../lib/load";

  interface Props {
    services: ServiceUse[];
    chosen: string[];
  }

  let { services, chosen = $bindable() }: Props = $props();

  /** Past this many, the chips can be searched. */
  const MANY = 8;
  let query = $state("");

  const names = $derived(services.map((s) => s.name));
  const picked = $derived(chosen.filter((c) => names.includes(c)));
  const listed = $derived(
    names.filter((n) => picked.includes(n) || n.toLowerCase().includes(query.trim().toLowerCase())),
  );
</script>

<div class="filter" role="group" aria-label="Services to show">
  <span class="bitmap muted">Services</span>
  {#if names.length > MANY}
    <input
      class="input"
      placeholder="Find a service"
      aria-label="Find a service"
      bind:value={query}
    />
  {/if}
  <button
    type="button"
    class="chip bitmap"
    class:on={picked.length === 0}
    aria-pressed={picked.length === 0}
    onclick={() => (chosen = [])}>All {names.length}</button
  >
  {#each listed as name (name)}
    {@const service = services.find((s) => s.name === name)}
    <button
      type="button"
      class="chip bitmap"
      class:on={picked.includes(name)}
      aria-pressed={picked.includes(name)}
      onclick={() => (chosen = toggleService(picked, name, names))}
    >
      {name}
      {#if service?.killed}<span class="dot" title="Killed: out of memory"></span>{/if}
    </button>
  {/each}
</div>

<style>
  .filter {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--s1) 6px;
  }

  .filter > .bitmap:first-child {
    margin-right: var(--s1);
  }

  .input {
    width: 150px;
    height: 24px;
  }

  .chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 24px;
    padding: 0 var(--s2);
    border: 1px solid var(--divider);
    border-radius: var(--r-sm);
    background: none;
    color: var(--on-surface-variant);
  }

  .chip:hover:not(.on) {
    background: color-mix(in srgb, var(--on-surface) var(--hover), transparent);
    color: var(--on-surface);
  }

  .chip.on {
    border-color: var(--secondary-container);
    background: var(--secondary-container);
    color: var(--on-secondary-container);
  }

  .dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--error);
  }
</style>
