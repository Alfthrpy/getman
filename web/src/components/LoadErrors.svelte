<script lang="ts">
  // What failed in a load test: one line for each sort of failure, which
  // opens to what was sent and what came back.
  import { methodClass } from "../lib/format";
  import { count, failureKeys, kindLabel } from "../lib/load";
  import type { LoadFailure } from "../lib/types";
  import Icon from "./Icon.svelte";

  interface Props {
    failures: LoadFailure[];
    /** All failed requests, of which each line has its share. */
    failed: number;
    /** Failures of sorts too many to list. */
    others: number;
    /** Whether this is a saved report, which keeps no bodies. */
    saved: boolean;
    /** Show only this many, the most frequent. */
    limit?: number;
  }

  let { failures, failed, others, saved, limit = Infinity }: Props = $props();

  const keys = $derived(failureKeys(failures));

  const share = (n: number) => {
    const percent = failed ? (n / failed) * 100 : 0;
    return percent < 1 ? "<1%" : `${Math.round(percent)}%`;
  };

  /** JSON laid out to be read; other text as it is. */
  function pretty(body: string): string {
    try {
      return JSON.stringify(JSON.parse(body), null, 2);
    } catch {
      return body;
    }
  }
</script>

{#if failures.length === 0}
  <p class="none muted">No request has failed.</p>
{:else}
  <ul>
    {#each failures.slice(0, limit) as failure, i (keys[i])}
      <li>
        <details>
          <summary>
            <span class="twisty" aria-hidden="true"><Icon name="chevronRight" size={16} /></span>
            <span class="badge num">{failure.status ?? "–"}</span>
            <span class="what">
              <span class="message">{failure.message}</span>
              <span class="where muted">
                <span class="method {methodClass(failure.method)}">{failure.method}</span>
                {failure.request} · {kindLabel(failure.kind)}
              </span>
            </span>
            {#if failure.count}
              <span class="times num">
                {count(failure.count)}×
                <span class="muted">{share(failure.count)}</span>
              </span>
            {/if}
          </summary>
          <div class="detail">
            <dl>
              {#if failure.url}
                <dt>Sent to</dt>
                <dd class="mono">{failure.method} {failure.url}</dd>
              {/if}
              <dt>Message</dt>
              <dd>{failure.message}</dd>
              {#if failure.count}
                <dt>First seen</dt>
                <dd class="num">{failure.first_at} s into the test</dd>
              {/if}
            </dl>
            {#if failure.body}
              <p class="muted label">Response body of the first one</p>
              <pre class="mono">{pretty(failure.body)}</pre>
            {:else if failure.status !== null}
              <p class="muted label">
                {saved
                  ? "Saved reports keep no response bodies. Run the test again to see it."
                  : "No body: it was empty, or the response succeeded and nothing in the request reads it."}
              </p>
            {/if}
          </div>
        </details>
      </li>
    {/each}
  </ul>
  {#if others && limit === Infinity}
    <p class="none muted">
      {count(others)} more failures were of other sorts, too many to list.
    </p>
  {/if}
{/if}

<style>
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    border-bottom: 1px solid var(--divider);
  }

  summary {
    display: flex;
    align-items: center;
    gap: var(--s3);
    padding: var(--s2) var(--s4);
    cursor: pointer;
    list-style: none;
  }

  summary::-webkit-details-marker {
    display: none;
  }

  summary:hover {
    background: color-mix(in srgb, var(--on-surface) var(--hover), transparent);
  }

  .twisty {
    flex: none;
    color: var(--on-surface-variant);
    transition: transform var(--dur-short) var(--ease);
  }

  details[open] .twisty {
    transform: rotate(90deg);
  }

  .badge {
    flex: none;
    min-width: 44px;
    padding: 2px var(--s2);
    border-radius: var(--r-sm);
    background: var(--error-container);
    color: var(--on-error-container);
    font-weight: 500;
    text-align: center;
  }

  .what {
    display: grid;
    flex: 1;
    min-width: 0;
  }

  .message,
  .where {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .where {
    font-size: var(--fs-meta);
  }

  .times {
    flex: none;
    font-weight: 500;
    text-align: right;
  }

  .times .muted {
    display: inline-block;
    min-width: 5ch;
    font-weight: 400;
  }

  .detail {
    padding: 0 var(--s4) var(--s3) calc(var(--s4) + 28px);
  }

  dl {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    gap: var(--s1) var(--s4);
    margin: 0;
  }

  dt {
    color: var(--on-surface-variant);
  }

  dd {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .label {
    margin: var(--s3) 0 var(--s1);
    font-size: var(--fs-meta);
  }

  pre {
    max-height: 260px;
    margin: 0;
    padding: var(--s2) var(--s3);
    overflow: auto;
    border-radius: var(--r-sm);
    background: var(--surface-container-low);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .none {
    margin: 0;
    padding: var(--s4);
  }
</style>
