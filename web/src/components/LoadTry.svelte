<script lang="ts">
  // What one pass of the requests came back with, tried before the test:
  // each request with how it went, and for those that failed, what was
  // sent and what the server said.
  import { methodClass } from "../lib/format";
  import { count, latency } from "../lib/load";
  import type { LoadReport } from "../lib/types";
  import Icon from "./Icon.svelte";
  import LoadErrors from "./LoadErrors.svelte";

  let { report, onClose }: { report: LoadReport; onClose: () => void } = $props();

  const failed = $derived(report.total.failed);
  const sent = $derived(report.total.requests);
  const headline = $derived(
    sent === 0
      ? "Nothing was sent"
      : failed === 0
        ? `All ${count(sent)} ${sent === 1 ? "request" : "requests"} came back well`
        : `${count(failed)} of ${count(sent)} ${sent === 1 ? "request" : "requests"} failed`,
  );
</script>

<section class="tried" class:bad={failed > 0 || sent === 0} aria-label="One pass of the requests">
  <div class="head">
    <h3 aria-live="polite">{headline}</h3>
    <button class="btn quiet" onclick={onClose}>Dismiss</button>
  </div>
  {#if report.per_request.length}
    <ul>
      {#each report.per_request as row (row.path)}
        <li class:bad={row.failed > 0}>
          <Icon name={row.failed > 0 ? "close" : "check"} size={16} />
          <span class="method {methodClass(row.method)}">{row.method}</span>
          <span class="name">{row.name}</span>
          <span class="num">{row.requests ? latency(row.latency.max) : "–"}</span>
        </li>
      {/each}
    </ul>
  {/if}
  {#if report.failures.length}
    <LoadErrors failures={report.failures} {failed} others={0} saved={false} />
  {/if}
</section>

<style>
  .tried {
    overflow: hidden;
    border-radius: var(--r-md);
    background: var(--surface-container-low);
  }

  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    min-height: 44px;
    padding: 0 var(--s3) 0 var(--s4);
  }

  h3 {
    margin: 0;
    color: var(--ok);
    font-size: var(--fs-title);
    font-weight: 500;
  }

  .bad h3 {
    color: var(--error);
  }

  ul {
    margin: 0;
    padding: 0 0 var(--s2);
    list-style: none;
  }

  li {
    display: flex;
    align-items: center;
    gap: var(--s2);
    min-height: var(--row);
    padding: 0 var(--s4);
  }

  li :global(.icon) {
    flex: none;
    color: var(--ok);
  }

  li.bad :global(.icon) {
    color: var(--error);
  }

  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .num {
    color: var(--on-surface-variant);
  }
</style>
