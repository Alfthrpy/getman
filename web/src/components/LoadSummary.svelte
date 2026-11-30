<script lang="ts">
  // The head of a load test's results. While the test runs it is the live
  // view: the traffic as it flows, the three figures that matter moving,
  // and how far along it is. When it ends the same card turns into the
  // verdict, with the reason in words, since a red band alone says nothing.
  import {
    count,
    latency,
    perSecond,
    phaseOf,
    thresholdActual,
    thresholdMetric,
  } from "../lib/load";
  import type { LoadTab } from "../lib/store.svelte";
  import Counter from "./Counter.svelte";
  import Icon from "./Icon.svelte";
  import LoadStream from "./LoadStream.svelte";

  let { tab }: { tab: LoadTab } = $props();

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

  const RING = 2 * Math.PI * 20;
  const results = $derived(report?.thresholds ?? []);
  const missed = $derived(results.filter((t) => !t.passed));
  /** Whether a threshold on this metric was missed. */
  const missing = (metric: string) => missed.some((t) => thresholdMetric(t.threshold) === metric);

  const sub = $derived.by(() => {
    if (!report) {
      if (!total) return "Starting the users…";
      const phase = phaseOf(elapsed, tab.shape?.ramp_up_s ?? 0, planned);
      return `${phase} · ${last?.vus ?? 0} of ${tab.shape?.vus ?? "?"} users busy`;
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

  const share = $derived(last && last.requests > 0 ? last.failed / last.requests : 0);
  const percent = (n: number) => `${Math.round(n * 100) / 100}%`;
  const rate = (n: number) => `${perSecond(n)}/s`;
  const whole = (n: number) => count(Math.round(n));
</script>

<section class="hero {tone}" aria-label="Results">
  <div class="head">
    {#key verdict}
      <div class="badge" aria-hidden="true">
        {#if tab.running}
          <svg viewBox="0 0 48 48" class="ring" class:open={planned === null}>
            <circle cx="24" cy="24" r="20" class="track" />
            <circle
              cx="24"
              cy="24"
              r="20"
              class="fill"
              stroke-dasharray={RING}
              stroke-dashoffset={planned === null ? RING * 0.72 : RING * (1 - done)}
            />
          </svg>
          <span class="pulse"></span>
        {:else}
          <Icon name={report?.passed ? "check" : "close"} size={24} />
        {/if}
      </div>
    {/key}
    <div class="words">
      <h3 aria-live="polite">{verdict}</h3>
      <p class="sub num">{sub}</p>
    </div>
    {#if tab.running && planned}
      <div class="left num" aria-label="Time left">
        <strong
          ><Counter
            value={Math.max(0, planned - elapsed)}
            format={(n) => String(Math.ceil(n))}
          /></strong
        >
        s left
      </div>
    {/if}
  </div>

  {#if tab.running}
    <div
      class="stream"
      role="progressbar"
      aria-label="Time passed"
      aria-valuemin="0"
      aria-valuemax={planned ?? undefined}
      aria-valuenow={planned ? Math.min(Math.round(elapsed), planned) : undefined}
    >
      <LoadStream
        rps={last?.rps ?? 0}
        {share}
        latency={last?.latency.p50 ?? 100}
        vus={last?.vus ?? 1}
      />
    </div>
  {/if}

  {#if results.length}
    <ul class="thresholds" aria-label="Thresholds">
      {#each [...missed, ...results.filter((t) => t.passed)] as threshold, i (threshold.threshold)}
        <li class:bad={!threshold.passed} style:--i={i}>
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
      <div style:--i="0">
        <dt>Throughput</dt>
        <dd class:bad={missing("rps")}>
          {#if total}<Counter value={total.rps} format={rate} />{:else}–{/if}
        </dd>
      </div>
      <div style:--i="1">
        <dt>p95 latency</dt>
        <dd class:bad={missing("p95")}>
          {#if total}<Counter value={total.latency.p95} format={latency} />{:else}–{/if}
        </dd>
      </div>
      <div style:--i="2">
        <dt>Failed</dt>
        <dd class:bad={(total?.failed ?? 0) > 0 || missing("error_rate")}>
          {#if total}
            <Counter value={total.error_rate} format={percent} />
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
        <dd>
          {#if total}<Counter value={total.requests} format={whole} />{:else}–{/if}
        </dd>
      </div>
      {#each ["p50", "p99", "max"] as const as metric (metric)}
        <div>
          <dt>{metric === "max" ? "Slowest" : metric}</dt>
          <dd class:bad={missing(metric)}>
            {#if total}<Counter value={total.latency[metric]} format={latency} />{:else}–{/if}
          </dd>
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
    animation: rise var(--dur-long) var(--ease-out) both;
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

  /* The ring fills as the test goes; at the end it turns to the verdict. */
  .badge {
    position: relative;
    display: grid;
    flex: none;
    place-items: center;
    width: 48px;
    height: 48px;
    border-radius: 50%;
    color: var(--on-primary);
    animation: pop var(--dur-long) var(--ease-out) both;
  }

  .ok .badge,
  .bad .badge {
    background: var(--tone);
  }

  .ring {
    position: absolute;
    inset: 0;
    transform: rotate(-90deg);
  }

  .ring circle {
    fill: none;
    stroke-width: 4;
  }

  .ring .track {
    stroke: color-mix(in srgb, var(--tone) 18%, transparent);
  }

  .ring .fill {
    stroke: var(--tone);
    stroke-linecap: round;
    transition: stroke-dashoffset 1s linear;
  }

  .ring.open {
    animation: turn 1.4s linear infinite;
  }

  .pulse {
    width: 12px;
    height: 12px;
    border-radius: 50%;
    background: var(--tone);
    animation: breathe 1.6s var(--ease) infinite;
  }

  .words {
    min-width: 0;
    flex: 1;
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

  .left {
    flex: none;
    color: var(--on-surface-variant);
    text-align: right;
  }

  .left strong {
    color: var(--on-surface);
    font-size: var(--fs-title-large);
    font-weight: 500;
  }

  .stream {
    margin: 0 calc(var(--s2) * -1);
    border-radius: var(--r-sm);
    background: color-mix(in srgb, var(--surface) 55%, transparent);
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
    animation: rise var(--dur-medium) var(--ease-out) both;
    animation-delay: calc(var(--i, 0) * 60ms);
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

  dl {
    display: flex;
    flex-wrap: wrap;
    margin: 0;
  }

  dl div {
    display: grid;
    gap: 2px;
    animation: rise var(--dur-medium) var(--ease-out) both;
    animation-delay: calc(var(--i, 0) * 70ms);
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
    font-size: 28px;
    font-weight: 500;
    line-height: 1.15;
    min-width: 5ch;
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

  @keyframes rise {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
  }

  @keyframes pop {
    0% {
      opacity: 0;
      transform: scale(0.5);
    }
    60% {
      transform: scale(1.12);
    }
  }

  @keyframes breathe {
    50% {
      opacity: 0.35;
      transform: scale(0.7);
    }
  }

  @keyframes turn {
    to {
      transform: rotate(270deg);
    }
  }
</style>
