<script lang="ts">
  // The requests a run or a load test sends: ticked or not, in the order
  // they go.
  import { tick } from "svelte";
  import { methodClass } from "../lib/format";
  import { moveTo, type PlanItem } from "../lib/plan";
  import Icon from "./Icon.svelte";

  interface Props {
    plan: PlanItem[];
    open: boolean;
    /** Tells the lists of two tabs apart. */
    id: string;
    running: boolean;
    /** What leaving a request out and ordering them is for. */
    hint: string;
    onReset: () => void;
  }

  let { plan = $bindable(), open = $bindable(), id, running, hint, onReset }: Props = $props();

  let dragFrom = $state(-1);
  let dropAt = $state(-1);
  const ticked = $derived(plan.filter((item) => item.include).length);

  function tickAll(include: boolean): void {
    plan = plan.map((item) => ({ ...item, include }));
  }

  async function move(from: number, to: number): Promise<void> {
    if (to < 0 || to >= plan.length) return;
    const path = plan[from]?.path;
    plan = moveTo(plan, from, to);
    await tick();
    document.querySelector<HTMLButtonElement>(`[data-grip="${CSS.escape(path ?? "")}"]`)?.focus();
  }

  function gripKeys(event: KeyboardEvent, index: number): void {
    if (event.key === "ArrowUp" || event.key === "ArrowDown") {
      event.preventDefault();
      void move(index, index + (event.key === "ArrowUp" ? -1 : 1));
    }
  }

  function drop(event: DragEvent, index: number): void {
    event.preventDefault();
    if (dragFrom >= 0) plan = moveTo(plan, dragFrom, index);
    dragFrom = -1;
    dropAt = -1;
  }
</script>

<section class="plan" aria-label="Requests to run">
  <div class="plan-head">
    <button
      class="fold"
      aria-expanded={open}
      onclick={() => (open = !open)}
      aria-controls="plan-{id}"
    >
      <Icon name={open ? "chevronDown" : "chevronRight"} size={16} />
      <span class="bitmap">Requests</span>
      <span class="bitmap muted">{ticked}/{plan.length}</span>
    </button>
    {#if open}
      <span class="plan-tools">
        <button class="btn quiet" onclick={() => tickAll(true)} disabled={running}>All</button>
        <button class="btn quiet" onclick={() => tickAll(false)} disabled={running}>None</button>
        <button class="btn quiet" onclick={onReset} disabled={running}>Reset order</button>
      </span>
    {/if}
  </div>
  {#if open}
    {#if plan.length === 0}
      <p class="none">There are no requests here yet.</p>
    {:else}
      <p class="hint muted">
        {hint} Drag a request, or focus its handle and press <kbd>↑</kbd>
        <kbd>↓</kbd>, to change the order. The files are not changed.
      </p>
      <ol class="plan-list" id="plan-{id}">
        {#each plan as item, index (item.path)}
          <li
            class:off={!item.include}
            class:drop={dropAt === index && dragFrom !== index}
            draggable={!running}
            ondragstart={(event) => {
              dragFrom = index;
              event.dataTransfer?.setData("text/plain", item.path);
              if (event.dataTransfer) event.dataTransfer.effectAllowed = "move";
            }}
            ondragover={(event) => {
              event.preventDefault();
              dropAt = index;
            }}
            ondrop={(event) => drop(event, index)}
            ondragend={() => ((dragFrom = -1), (dropAt = -1))}
          >
            <button
              class="grip"
              data-grip={item.path}
              aria-label="Move {item.name}: arrow keys"
              title="Drag, or press the arrow keys, to move"
              disabled={running}
              onkeydown={(event) => gripKeys(event, index)}
            >
              <span aria-hidden="true"></span>
            </button>
            <label class="pick">
              <input type="checkbox" class="check" bind:checked={item.include} disabled={running} />
              <span class="method {methodClass(item.method)}">{item.method}</span>
              <span class="name">{item.name}</span>
              <span class="path mono muted">{item.path}</span>
            </label>
          </li>
        {/each}
      </ol>
    {/if}
  {/if}
</section>

<style>
  .plan {
    border-bottom: 1px solid var(--rule-2);
  }

  .plan-head {
    display: flex;
    align-items: center;
    gap: var(--s2);
    flex-wrap: wrap;
    padding: var(--s2) var(--s3);
  }

  .fold {
    display: flex;
    align-items: center;
    gap: var(--s2);
    height: var(--control);
    padding: 0 var(--s2);
    border: 0;
    background: none;
    color: var(--ink);
  }

  .fold:hover {
    background: var(--sunken);
  }

  .plan-tools {
    display: flex;
    gap: 2px;
    margin-left: auto;
  }

  .hint {
    margin: 0;
    padding: 0 var(--s4) var(--s2);
    font-size: var(--fs-meta);
  }

  .none {
    margin: 0;
    padding: 0 var(--s4) var(--s3);
    color: var(--ink-3);
  }

  .plan-list {
    list-style: none;
    margin: 0;
    padding: 0 0 var(--s3);
    max-height: 320px;
    overflow: auto;
  }

  .plan-list li {
    display: flex;
    align-items: center;
    gap: var(--s1);
    padding: 0 var(--s4) 0 var(--s2);
    border-top: 2px solid transparent;
  }

  .plan-list li:hover {
    background: var(--sunken);
  }

  .plan-list li.drop {
    border-top-color: var(--accent);
  }

  .plan-list li.off .name,
  .plan-list li.off .method {
    color: var(--ink-3);
    text-decoration: line-through;
  }

  .grip {
    display: grid;
    place-items: center;
    width: 20px;
    height: var(--control);
    padding: 0;
    border: 0;
    background: none;
    color: var(--ink-3);
    cursor: grab;
  }

  .grip span {
    width: 6px;
    height: 10px;
    background-image: radial-gradient(circle, currentColor 0.9px, transparent 1.3px);
    background-size: 3px 3px;
  }

  .grip:hover:not(:disabled),
  .grip:focus-visible {
    color: var(--ink);
  }

  .pick {
    display: grid;
    grid-template-columns: 14px 56px minmax(0, max-content) minmax(0, 1fr);
    align-items: center;
    gap: var(--s3);
    flex: 1;
    min-width: 0;
    height: var(--control);
  }

  .pick .path {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    font-size: var(--fs-meta);
  }

  @media (max-width: 640px) {
    .pick {
      grid-template-columns: 14px 48px minmax(0, 1fr);
    }

    .pick .path {
      display: none;
    }
  }
</style>
