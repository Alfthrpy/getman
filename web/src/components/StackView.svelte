<script lang="ts">
  import { onMount, tick } from "svelte";
  import { anyRunning, amount, outdated, readLimit, serviceState, totals } from "../lib/stack";
  import {
    refreshContainers,
    refreshStack,
    removeStackData,
    setLimit,
    setReady,
    showLogs,
    stack,
    startStack,
    stopStack,
  } from "../lib/stack.svelte";
  import type { StackService } from "../lib/types";
  import Icon from "./Icon.svelte";

  /** Why a service's fields were not saved. */
  let invalid = $state<Record<string, string>>({});
  let outputView = $state<HTMLPreElement>();

  onMount(() => {
    void refreshStack();
    const timer = setInterval(() => {
      if (document.visibilityState === "visible" && stack.answer?.inspection && !stack.job) {
        void refreshContainers();
      }
    }, 4000);
    return () => clearInterval(timer);
  });

  $effect(() => {
    void stack.output.length;
    void tick().then(() => outputView?.scrollTo({ top: outputView.scrollHeight }));
  });

  const inspection = $derived(stack.answer?.inspection);
  const running = $derived(anyRunning(stack.containers));
  const stale = $derived(inspection?.services.some((s) => outdated(s, stack.containers)) ?? false);
  const sum = $derived(totals(inspection?.services ?? []));
  const busy = $derived(stack.job !== "" || stack.answer?.busy === true);

  function change(service: StackService, row: HTMLElement): void {
    const field = (name: string) => row.querySelector<HTMLInputElement>(`[name="${name}"]`)!;
    const cpus = field("cpus");
    // A number field with text in it that is no number has an empty value.
    const typed = cpus.validity.badInput ? "?" : cpus.value;
    const read = readLimit(typed, field("memory").value);
    if ("error" in read) {
      invalid[service.name] = read.error;
      return;
    }
    delete invalid[service.name];
    setLimit(service.name, read.limit);
  }
</script>

<div class="stack-view">
  <header>
    <div>
      <h2>Stack</h2>
      <p class="file">
        {#if inspection}
          {inspection.project} · {inspection.files.join(", ")}
        {:else}
          The repository's compose file, run by Podman
        {/if}
      </p>
    </div>
    <div class="go">
      <button class="btn quiet" onclick={() => void refreshStack()} disabled={stack.loading || busy}
        >Refresh</button
      >
      {#if inspection}
        <button class="btn" onclick={stopStack} disabled={busy || stack.containers.length === 0}>
          <Icon name="stop" />
          {stack.job === "down" ? "Stopping…" : "Stop"}
        </button>
        <button class="btn primary" onclick={() => void startStack()} disabled={busy}>
          <Icon name="play" />
          {stack.job === "up" ? "Starting…" : running && stale ? "Apply limits" : "Start"}
        </button>
      {/if}
    </div>
  </header>

  {#if stack.error}
    <p class="error" role="alert">{stack.error}</p>
  {/if}

  {#if stack.answer?.unsupported}
    <div class="empty">
      <h2>Stacks are not available here</h2>
      <p>{stack.answer.unsupported}</p>
    </div>
  {:else if inspection}
    <dl class="capacity" aria-label="This machine">
      <div>
        <dt class="bitmap">CPUs limited</dt>
        <dd class="num">
          {sum.cpus}{inspection.capacity.cpus ? ` of ${inspection.capacity.cpus}` : ""}
        </dd>
      </div>
      <div>
        <dt class="bitmap">Memory limited</dt>
        <dd class="num">
          {amount(sum.memory)}{inspection.capacity.memory_total
            ? ` of ${amount(inspection.capacity.memory_total)}`
            : ""}
        </dd>
      </div>
      {#if inspection.capacity.memory_available !== null}
        <div>
          <dt class="bitmap">Memory free</dt>
          <dd class="num">{amount(inspection.capacity.memory_available)}</dd>
        </div>
      {/if}
      {#if sum.unlimited > 0}
        <div>
          <dt class="bitmap">Without a full limit</dt>
          <dd class="num">{sum.unlimited} of {inspection.services.length}</dd>
        </div>
      {/if}
    </dl>

    {#if inspection.warnings.length}
      <ul class="warnings" aria-label="Warnings">
        {#each inspection.warnings as warning, i (i)}
          <li>
            <Icon name="warning" size={16} />
            <span>
              {#if warning.service}<strong>{warning.service}</strong>{" "}{/if}{warning.message}
            </span>
          </li>
        {/each}
      </ul>
    {/if}

    <section class="services">
      <table>
        <thead class="bitmap">
          <tr>
            <th scope="col">Service</th>
            <th scope="col">CPUs</th>
            <th scope="col">Memory</th>
            <th scope="col">State</th>
          </tr>
        </thead>
        <tbody>
          {#each inspection.services as service (service.name)}
            {@const state = serviceState(service.name, stack.containers)}
            <tr>
              <th scope="row">
                <span class="name">{service.name}</span>
                <span class="image mono muted"
                  >{service.image ?? (service.build ? "built here" : "")}{service.ports.length
                    ? ` · port ${service.ports.join(", ")}`
                    : ""}{service.replicas !== 1 ? ` · ${service.replicas} replicas` : ""}</span
                >
              </th>
              <td>
                <input
                  class="input mono"
                  name="cpus"
                  type="number"
                  min="0.01"
                  step="any"
                  aria-label="CPUs for {service.name}"
                  placeholder={service.cpus === null ? "No limit" : String(service.cpus)}
                  value={service.limit.cpus ?? ""}
                  disabled={busy}
                  onchange={(event) => change(service, event.currentTarget.closest("tr")!)}
                />
              </td>
              <td>
                <input
                  class="input mono"
                  name="memory"
                  aria-label="Memory for {service.name}"
                  placeholder={service.memory ?? "No limit"}
                  value={service.limit.memory ?? ""}
                  disabled={busy}
                  onchange={(event) => change(service, event.currentTarget.closest("tr")!)}
                />
              </td>
              <td>
                <span class="state {state.tone}">{state.text}</span>
                {#if outdated(service, stack.containers)}
                  <span class="pending muted">New limits apply at the next start</span>
                {/if}
              </td>
            </tr>
            {#if invalid[service.name]}
              <tr class="invalid">
                <td colspan="4"><span role="alert">{invalid[service.name]}</span></td>
              </tr>
            {/if}
          {/each}
        </tbody>
      </table>
      <p class="hint muted">
        An empty field keeps what the compose file says, shown in grey. Memory takes a unit, such as <span
          class="mono">512m</span
        >
        or <span class="mono">2g</span>. Limits are kept in
        <span class="mono">.getman/stack.yaml</span>; the compose file is not changed.
      </p>
      <label class="ready">
        <span class="bitmap">Ready when this answers</span>
        <input
          class="input mono"
          placeholder="http://localhost:8080/health (optional)"
          value={stack.answer?.config?.ready ?? ""}
          disabled={busy}
          onchange={(event) => setReady(event.currentTarget.value.trim())}
        />
      </label>
    </section>

    {#if stack.output.length}
      <section class="output" aria-label="Compose output">
        <div class="head">
          <h3 class="bitmap">Compose output</h3>
          {#if !busy}
            <button class="btn quiet" onclick={() => (stack.output = [])}>Hide</button>
          {/if}
        </div>
        <pre class="mono" bind:this={outputView}>{stack.output.join("\n")}</pre>
      </section>
    {/if}

    <section class="output" aria-label="Service logs">
      <div class="head">
        <h3 class="bitmap">Logs</h3>
        <select class="select" aria-label="Service to show" bind:value={stack.logs.service}>
          <option value="">Every service</option>
          {#each inspection.services as service (service.name)}
            <option value={service.name}>{service.name}</option>
          {/each}
        </select>
        <button
          class="btn quiet"
          onclick={() => void showLogs(stack.logs.service)}
          disabled={stack.logs.loading || stack.containers.length === 0}
          >{stack.logs.shown ? "Reload" : "Show"}</button
        >
        <span class="fill"></span>
        <button class="btn quiet danger" onclick={removeStackData} disabled={busy}>
          <Icon name="trash" /> Remove with data
        </button>
      </div>
      {#if stack.logs.shown}
        <pre class="mono">{stack.logs.loading
            ? "Loading…"
            : stack.logs.text || "Nothing logged."}</pre>
      {/if}
    </section>
  {:else if stack.answer?.error}
    <div class="empty">
      <h2>No stack to show</h2>
      <p class="reason">{stack.answer.error}</p>
      <button class="btn" onclick={() => void refreshStack()}>Try again</button>
    </div>
  {:else}
    <p class="loading muted" aria-busy="true">Reading the compose file…</p>
  {/if}
</div>

<style>
  .stack-view {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
    overflow: auto;
  }

  .stack-view > * {
    flex: none;
  }

  header {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: space-between;
    gap: var(--s3);
    padding: var(--s4) var(--s4) var(--s3);
  }

  header h2 {
    margin: 0;
    font-size: var(--fs-headline);
    font-weight: 400;
    line-height: 1;
  }

  .file {
    margin: 6px 0 0;
    color: var(--on-surface-variant);
    font-size: var(--fs-meta);
    overflow-wrap: anywhere;
  }

  .go {
    display: flex;
    gap: var(--s2);
  }

  .error {
    margin: 0 var(--s4) var(--s3);
    padding: var(--s2) var(--s3);
    border-radius: var(--r-sm);
    background: var(--error-container);
    color: var(--on-error-container);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .capacity {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s3) var(--s6);
    margin: 0;
    padding: 0 var(--s4) var(--s3);
    border-bottom: 1px solid var(--divider);
  }

  .capacity dt {
    color: var(--on-surface-variant);
  }

  .capacity dd {
    margin: 4px 0 0;
    font-size: var(--fs-title);
  }

  .warnings {
    display: grid;
    gap: var(--s1);
    margin: 0;
    padding: var(--s3) var(--s4);
    border-bottom: 1px solid var(--divider);
    list-style: none;
    color: var(--warn);
  }

  .warnings li {
    display: flex;
    align-items: flex-start;
    gap: var(--s2);
  }

  .warnings span {
    color: var(--on-surface);
    overflow-wrap: anywhere;
  }

  .services {
    padding: var(--s3) var(--s4);
    border-bottom: 1px solid var(--divider);
    overflow-x: auto;
  }

  table {
    width: 100%;
    border-collapse: collapse;
  }

  th,
  td {
    padding: var(--s1) var(--s3) var(--s1) 0;
    text-align: left;
    vertical-align: middle;
  }

  thead th {
    color: var(--on-surface-variant);
    font-weight: 500;
  }

  tbody th {
    font-weight: 500;
  }

  .name,
  .image,
  .state,
  .pending {
    display: block;
  }

  .image {
    font-size: var(--fs-meta);
    font-weight: 400;
    overflow-wrap: anywhere;
  }

  td .input {
    width: 110px;
  }

  .state.ok {
    color: var(--ok);
  }

  .state.warn {
    color: var(--warn);
  }

  .state.bad {
    color: var(--error);
  }

  .state.idle {
    color: var(--on-surface-variant);
  }

  .pending {
    font-size: var(--fs-meta);
  }

  .invalid td {
    color: var(--error);
    font-size: var(--fs-meta);
  }

  .hint {
    max-width: 72ch;
    margin: var(--s3) 0;
    font-size: var(--fs-meta);
  }

  .ready {
    display: grid;
    gap: 6px;
    max-width: 460px;
  }

  .ready > .bitmap {
    color: var(--on-surface-variant);
  }

  .output {
    padding: var(--s3) var(--s4);
    border-bottom: 1px solid var(--divider);
  }

  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--s2);
  }

  h3 {
    margin: 0;
    color: var(--on-surface-variant);
  }

  .fill {
    flex: 1;
  }

  pre {
    max-height: 280px;
    margin: var(--s2) 0 0;
    padding: var(--s2) var(--s3);
    overflow: auto;
    border-radius: var(--r-sm);
    background: var(--surface-container-low);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .reason {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .loading {
    padding: 0 var(--s4);
  }
</style>
