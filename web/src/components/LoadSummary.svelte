<script lang="ts">
  // The head of a load test's results, set like the head of a response:
  // the verdict in its tone on a faint tint of it, then the measurements
  // as label and value pairs.
  import { count, latency, perSecond } from "../lib/load";
  import type { LoadTab } from "../lib/store.svelte";
  import Icon from "./Icon.svelte";

  let { tab }: { tab: LoadTab } = $props();

  const report = $derived(tab.running ? null : tab.report);
  const total = $derived(tab.total);
  const elapsed = $derived(report?.elapsed_s ?? tab.series.at(-1)?.at ?? 0);
  const planned = $derived(tab.shape?.duration_s ?? null);
  const tone = $derived(!report ? "idle" : report.passed ? "ok" : "bad");
  const verdict = $derived(
    !report ? "Running" : report.stopped ? "Stopped" : report.passed ? "Passed" : "Failed",
  );

  /** Whether a threshold on this metric was missed. */
  const missed = (metric: string) =>
    report?.thresholds.some((t) => !t.passed && t.threshold.startsWith(metric)) ?? false;
</script>

<section class="summary {tone}" aria-label="Results">
  {#if tab.running}
    <div
      class="progress"
      role="progressbar"
      aria-label="Time passed"
      aria-valuemin="0"
      aria-valuemax={planned ?? undefined}
      aria-valuenow={planned ? Math.min(Math.round(elapsed), planned) : undefined}
      style:--done="{planned ? Math.min(elapsed / planned, 1) * 100 : 0}%"
    ></div>
  {/if}
  <div class="line">
    <h3 aria-live="polite">{verdict}</h3>
    <span class="when num">
      {#if tab.running}
        {total
          ? `${Math.round(elapsed)}${planned ? ` of ${planned}` : ""} s · ${tab.series.at(-1)?.vus ?? 0} users busy`
          : "Starting the users…"}
      {:else if report}
        {Math.round(report.elapsed_s * 10) / 10} s · {report.shape.vus} users{report.shape.rate
          ? ` · ${report.shape.rate}/s`
          : ""}
      {/if}
    </span>
    {#if report?.thresholds.length}
      <ul aria-label="Thresholds">
        {#each report.thresholds as threshold, i (i)}
          <li
            class:bad={!threshold.passed}
            title={threshold.actual === null ? "Nothing measured" : `Was ${threshold.actual}`}
          >
            <Icon name={threshold.passed ? "check" : "close"} size={16} />
            <span class="mono">{threshold.threshold}</span>
            <span class="sr-only">{threshold.passed ? "met" : "missed"}</span>
          </li>
        {/each}
      </ul>
    {/if}
  </div>
  <dl>
    <div>
      <dt>Requests</dt>
      <dd class="num">{total ? count(total.requests) : "–"}</dd>
    </div>
    <div>
      <dt>Throughput</dt>
      <dd class="num" class:bad={missed("rps")}>{total ? `${perSecond(total.rps)}/s` : "–"}</dd>
    </div>
    {#each ["p50", "p95", "p99", "max"] as const as metric (metric)}
      <div>
        <dt>{metric === "max" ? "Slowest" : metric}</dt>
        <dd class="num" class:bad={missed(metric)}>
          {total ? latency(total.latency[metric]) : "–"}
        </dd>
      </div>
    {/each}
    <div>
      <dt>Failed</dt>
      <dd class="num" class:bad={(total?.failed ?? 0) > 0}>
        {#if total}
          {count(total.failed)}
          {#if total.failed}<span class="share">({total.error_rate}%)</span>{/if}
        {:else}
          –
        {/if}
      </dd>
    </div>
  </dl>
</section>

<style>
  .summary {
    --tone: var(--on-surface-variant);
    position: relative;
    display: grid;
    gap: var(--s3);
    padding: var(--s3) var(--s4);
    border-bottom: 1px solid var(--divider);
    background: color-mix(in srgb, var(--tone) 6%, var(--surface));
    transition: background-color var(--dur-medium) var(--ease);
  }

  .summary.ok {
    --tone: var(--ok);
  }

  .summary.bad {
    --tone: var(--error);
  }

  .summary.idle {
    background: var(--surface-container-low);
  }

  /* Material's linear progress indicator, as far along as the test. */
  .progress {
    position: absolute;
    inset: 0 0 auto;
    height: 3px;
    background: var(--primary-container);
  }

  .progress::after {
    content: "";
    position: absolute;
    inset: 0 auto 0 0;
    width: var(--done);
    border-radius: 3px;
    background: var(--primary);
    transition: width 1s linear;
  }

  .line {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: var(--s1) var(--s3);
  }

  h3 {
    margin: 0;
    font-size: var(--fs-title-large);
    font-weight: 500;
    line-height: 1.2;
    color: var(--tone);
  }

  .idle h3 {
    color: var(--on-surface);
  }

  .when {
    color: var(--on-surface-variant);
  }

  ul {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s1) var(--s2);
    margin: 0 0 0 auto;
    padding: 0;
    list-style: none;
  }

  li {
    display: flex;
    align-items: center;
    gap: var(--s1);
    height: 22px;
    padding: 0 var(--s2) 0 var(--s1);
    border: 1px solid var(--divider);
    border-radius: var(--r-sm);
    background: var(--surface);
  }

  li :global(.icon) {
    color: var(--ok);
  }

  li.bad :global(.icon),
  li.bad .mono {
    color: var(--error);
  }

  li .mono {
    font-size: var(--fs-meta);
  }

  dl {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s2) var(--s5);
    margin: 0;
  }

  dl div {
    display: grid;
    gap: 2px;
    min-width: 56px;
  }

  dt {
    font-size: var(--fs-meta);
    font-weight: 500;
    line-height: 1.3;
    color: var(--on-surface-variant);
  }

  dd {
    margin: 0;
    font-size: var(--fs-title);
    font-weight: 600;
    line-height: 1.3;
  }

  dd.bad {
    color: var(--error);
  }

  .share {
    font-size: var(--fs-meta);
    font-weight: 400;
  }
</style>
