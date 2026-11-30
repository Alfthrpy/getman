<script lang="ts">
  // The head of a load test's results. While the test runs it shows how far
  // along it is and the figures so far; when it ends the same card holds the
  // verdict, with the reason in words, since a red band alone says nothing.
  import {
    changeOf,
    count,
    latency,
    perSecond,
    phaseOf,
    thresholdActual,
    thresholdMetric,
  } from "../lib/load";
  import type { LoadTab } from "../lib/store.svelte";
  import type { LoadListing } from "../lib/types";
  import { ago } from "../lib/format";
  import Icon from "./Icon.svelte";

  interface Props {
    tab: LoadTab;
    /** The kept test this one is compared with, if there is one. */
    baseline?: LoadListing | null;
    onCompare?: () => void;
  }

  let { tab, baseline = null, onCompare }: Props = $props();

  const report = $derived(tab.running ? null : tab.report);
  const total = $derived(tab.total);
  const last = $derived(tab.series.at(-1));
  const elapsed = $derived(report?.elapsed_s ?? last?.at ?? 0);
  const planned = $derived(tab.shape?.duration_s ?? null);
  const done = $derived(planned ? Math.min(elapsed / planned, 1) : 0);
  const tone = $derived(!report ? "live" : report.passed ? "ok" : "bad");
  const verdict = $derived(
    !report ? "Running" : report.stopped ? "Stopped" : report.passed ? "Passed" : "Failed",
  );

  const results = $derived(report?.thresholds ?? []);
  const missed = $derived(results.filter((t) => !t.passed));
  /** The thresholds missed first, since they are why the test failed. */
  const ordered = $derived([...missed, ...results.filter((t) => t.passed)]);
  /** Whether a threshold on this metric was missed. */
  const missing = (metric: string) => missed.some((t) => thresholdMetric(t.threshold) === metric);

  const sub = $derived.by(() => {
    if (!report) {
      if (!total) return "Starting the users…";
      const phase = phaseOf(elapsed, tab.shape?.ramp_up_s ?? 0, planned, tab.shape?.stages ?? []);
      const left = planned ? ` · ${Math.max(0, Math.ceil(planned - elapsed))} s left` : "";
      const nothing = total.requests > 0 && total.failed === total.requests;
      return `${phase} · ${last?.vus ?? 0} of ${tab.shape?.vus ?? "?"} users busy${left}${
        nothing ? " · nothing has succeeded yet" : ""
      }`;
    }
    const took = `${Math.round(report.elapsed_s * 10) / 10} s · ${report.shape.vus} users${
      report.shape.rate ? ` · ${report.shape.rate}/s` : ""
    }`;
    if (report.stopped) return `${took} · ${report.stopped}`;
    if (!results.length) return took;
    return missed.length
      ? `${took} · ${missed.length} of ${results.length} ${results.length === 1 ? "threshold" : "thresholds"} missed`
      : `${took} · every threshold met`;
  });

  /** How this test came out against the baseline, figure by figure. */
  const against = $derived(
    report && baseline
      ? [
          { name: "p95", ...changeOf(baseline.p95, report.total.latency.p95, "lower") },
          { name: "throughput", ...changeOf(baseline.rps, report.total.rps, "higher") },
          {
            name: "failed",
            ...changeOf(baseline.error_rate, report.total.error_rate, "lower", "points"),
          },
        ]
      : [],
  );

  const percent = (n: number) => `${Math.round(n * 100) / 100}%`;
</script>

<section class="hero {tone}" aria-label="Results">
  <div class="head">
    <div class="badge" aria-hidden="true">
      <Icon name={!report ? "clock" : report.passed ? "check" : "close"} size={22} />
    </div>
    <div class="words">
      <h3 aria-live="polite">{verdict}</h3>
      <p class="sub num">{sub}</p>
    </div>
  </div>

  {#if baseline && against.length}
    <p class="against">
      <span class="muted"
        >Against the baseline{baseline.label ? ` “${baseline.label}”` : ""}, {ago(
          baseline.about.started,
        )}:</span
      >
      {#each against as item (item.name)}
        <span class="delta {item.verdict}">{item.name} <strong>{item.text}</strong></span>
      {/each}
      {#if onCompare}<button class="btn quiet" onclick={onCompare}>Compare</button>{/if}
    </p>
  {/if}

  {#if tab.running && planned}
    <div
      class="progress"
      role="progressbar"
      aria-label="Time passed"
      aria-valuemin="0"
      aria-valuemax={planned}
      aria-valuenow={Math.min(Math.round(elapsed), planned)}
      style:--done="{done * 100}%"
    ></div>
  {/if}

  {#if report?.breakpoint}
    <p class="broke">
      <Icon name="warning" size={16} />
      <span>
        Went past <span class="mono">{report.breakpoint.threshold}</span> from
        <span class="num">{Math.round(report.breakpoint.at_s)} s</span>, with
        <span class="num">{report.breakpoint.vus}</span>
        {report.breakpoint.vus === 1 ? "user" : "users"} busy.
      </span>
    </p>
  {/if}

  {#if ordered.length}
    <ul class="thresholds" aria-label="Thresholds">
      {#each ordered as threshold (threshold.threshold)}
        <li class:bad={!threshold.passed}>
          <Icon name={threshold.passed ? "check" : "close"} size={16} />
          <span class="mono">{threshold.threshold}</span>
          <span class="reached num"
            >{threshold.passed
              ? "met"
              : `was ${thresholdActual(threshold.threshold, threshold.actual)}`}</span
          >
        </li>
      {/each}
    </ul>
  {/if}

  <div class="figures">
    <dl class="main">
      <div>
        <dt>Throughput</dt>
        <dd class:bad={missing("rps")}>{total ? `${perSecond(total.rps)}/s` : "–"}</dd>
      </div>
      <div>
        <dt>p95 latency</dt>
        <dd class:bad={missing("p95")}>{total ? latency(total.latency.p95) : "–"}</dd>
      </div>
      <div>
        <dt>Failed</dt>
        <dd class:bad={(total?.failed ?? 0) > 0 || missing("error_rate")}>
          {#if total}
            {percent(total.error_rate)}
            {#if total.failed}<span class="share num">{count(total.failed)} requests</span>{/if}
          {:else}
            –
          {/if}
        </dd>
      </div>
    </dl>

    <dl class="more">
      <div>
        <dt>Requests</dt>
        <dd>{total ? count(total.requests) : "–"}</dd>
      </div>
      {#each ["p50", "p99", "max"] as const as metric (metric)}
        <div>
          <dt>{metric === "max" ? "Slowest" : metric}</dt>
          <dd class:bad={missing(metric)}>{total ? latency(total.latency[metric]) : "–"}</dd>
        </div>
      {/each}
    </dl>
  </div>
</section>

<style>
  .hero {
    --tone: var(--primary);
    display: grid;
    flex: none;
    container-type: inline-size;
    gap: var(--s3);
    margin: 0 var(--s4) var(--s3);
    padding: var(--s4);
    overflow: hidden;
    border-radius: var(--r-md);
    background: color-mix(in srgb, var(--tone) 7%, var(--surface-container-low));
    transition: background-color var(--dur-long) var(--ease);
  }

  .hero.ok {
    --tone: var(--ok);
  }

  .hero.bad {
    --tone: var(--error);
  }

  .head {
    display: flex;
    align-items: center;
    gap: var(--s3);
  }

  .badge {
    display: grid;
    flex: none;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: 50%;
    background: var(--primary-container);
    color: var(--on-primary-container);
    transition:
      background-color var(--dur-long) var(--ease),
      color var(--dur-long) var(--ease);
  }

  .ok .badge,
  .bad .badge {
    background: var(--tone);
    color: var(--on-primary);
  }

  .words {
    min-width: 0;
  }

  h3 {
    margin: 0;
    color: var(--tone);
    font-size: var(--fs-title-large);
    font-weight: 500;
    line-height: 1.2;
  }

  .sub {
    margin: 2px 0 0;
    color: var(--on-surface-variant);
  }

  .against {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--s1) var(--s4);
    margin: 0;
  }

  .delta.better strong {
    color: var(--ok);
  }

  .delta.worse strong {
    color: var(--error);
  }

  .delta.same strong {
    color: var(--on-surface-variant);
  }

  /* Material's linear progress indicator, as far along as the test. */
  .progress {
    height: 4px;
    overflow: hidden;
    border-radius: var(--r-full);
    background: var(--primary-container);
  }

  .progress::after {
    content: "";
    display: block;
    width: var(--done);
    height: 100%;
    border-radius: var(--r-full);
    background: var(--primary);
    transition: width 1s linear;
  }

  .broke {
    display: flex;
    align-items: flex-start;
    gap: var(--s2);
    margin: 0;
  }

  .broke :global(.icon) {
    flex: none;
    color: var(--warn);
  }

  .thresholds {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s2);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .thresholds li {
    display: flex;
    align-items: center;
    gap: var(--s2);
    height: 26px;
    padding: 0 var(--s3) 0 var(--s2);
    border-radius: var(--r-sm);
    background: var(--surface);
  }

  .thresholds li :global(.icon) {
    color: var(--ok);
  }

  .thresholds li.bad {
    background: var(--error-container);
    color: var(--on-error-container);
  }

  .thresholds li.bad :global(.icon) {
    color: var(--error);
  }

  .thresholds .mono {
    font-size: var(--fs-meta);
  }

  .reached {
    color: var(--on-surface-variant);
    font-size: var(--fs-meta);
  }

  .bad .reached {
    color: inherit;
    font-weight: 600;
  }

  .figures {
    display: grid;
    gap: var(--s3);
  }

  /* Wide enough, the quiet figures stand beside the three that count. */
  @container (min-width: 760px) {
    .figures {
      grid-template-columns: auto 1fr;
      align-items: end;
      gap: var(--s6);
    }

    .more {
      justify-content: flex-end;
      padding: 0 0 4px var(--s6);
      border-top: 0;
      border-left: 1px solid var(--divider);
    }
  }

  dl {
    display: flex;
    flex-wrap: wrap;
    margin: 0;
  }

  dl div {
    display: grid;
    gap: 2px;
  }

  dt {
    color: var(--on-surface-variant);
    font-size: var(--fs-meta);
    font-weight: 500;
    line-height: 1.3;
  }

  dd {
    margin: 0;
    font-variant-numeric: tabular-nums;
  }

  dd.bad {
    color: var(--error);
  }

  /* The three figures that decide the test, large. */
  .main {
    gap: var(--s3) var(--s6);
  }

  .main dd {
    min-width: 5ch;
    font-size: 28px;
    font-weight: 500;
    line-height: 1.15;
  }

  .share {
    margin-left: var(--s2);
    color: var(--on-surface-variant);
    font-size: var(--fs-meta);
    font-weight: 400;
  }

  /* The rest, quiet, for when the three are not the question. */
  .more {
    gap: var(--s2) var(--s5);
    padding-top: var(--s3);
    border-top: 1px solid var(--divider);
  }

  .more dd {
    font-size: var(--fs-title);
    font-weight: 500;
  }
</style>
