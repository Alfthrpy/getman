<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { smoothed } from "../lib/chart";
  import { copyText } from "../lib/clipboard";
  import { ago, methodClass } from "../lib/format";
  import {
    baselineFor,
    count,
    latency,
    listingSetup,
    loadCommand,
    missReason,
    optionsSummary,
    perSecond,
    readStages,
    stagePreset,
    serviceUse,
    shownServices,
    usersVary,
    type ServiceUse,
  } from "../lib/load";
  import {
    compareLoads,
    forgetLoad,
    loadTargets,
    pastLoads,
    pickLoad,
    attachLoad,
    checkElsewhere,
    elsewhere,
    forgetProfile,
    openProfile,
    profiles,
    refreshProfiles,
    saveProfile,
    refreshLoads,
    refreshPreflight,
    renameLoad,
    reopenLoad,
    saveReport,
    startLoad,
    stopElsewhere,
    stopLoad,
    toggleBaseline,
    tryLoad,
  } from "../lib/load.svelte";
  import { planFor, refreshPlan } from "../lib/plan";
  import { runWhat } from "../lib/runs.svelte";
  import { amount, anyRunning } from "../lib/stack";
  import { refreshContainers, stack } from "../lib/stack.svelte";
  import { findNode, selectTab, tabs, tabTitle, ws, type LoadTab } from "../lib/store.svelte";
  import Icon from "./Icon.svelte";
  import Menu, { type MenuItem } from "./Menu.svelte";
  import LoadChart from "./LoadChart.svelte";
  import LoadCompare from "./LoadCompare.svelte";
  import LoadErrors from "./LoadErrors.svelte";
  import LoadResponses from "./LoadResponses.svelte";
  import LoadServices from "./LoadServices.svelte";
  import LoadStages from "./LoadStages.svelte";
  import LoadSummary from "./LoadSummary.svelte";
  import LoadTry from "./LoadTry.svelte";
  import RequestPlan from "./RequestPlan.svelte";

  let { tab }: { tab: LoadTab } = $props();

  /** The errors the overview shows before sending you to the rest. */
  const TOP_ERRORS = 3;

  let planOpen = $state(false);
  let cursor = $state(-1);

  let profileMenu = $state<{ x: number; y: number } | null>(null);
  const profileItems = $derived<(MenuItem | "separator")[]>([
    ...profiles.list.map((profile): MenuItem => ({
      label: profile.name,
      icon: "file",
      hint: "Open",
      action: () => void openProfile(profile.id),
    })),
    ...(profiles.list.length ? (["separator"] as const) : []),
    {
      label: "Save these settings as a profile…",
      icon: "save",
      disabled: tab.running,
      action: () => saveProfile(tab),
    },
    ...(profiles.list.length ? (["separator"] as const) : []),
    ...profiles.list.map((profile): MenuItem => ({
      label: `Delete ${profile.name}`,
      icon: "trash",
      danger: true,
      action: () => forgetProfile(profile),
    })),
  ]);

  onMount(() => {
    void refreshProfiles();
    void checkElsewhere();
    void refreshLoads();
    void refreshContainers();
    untrack(() => (tab.plan = refreshPlan(tab.plan, planFor(ws.tree, tab.target))));
  });

  // What the test would send and where, read again as the choice changes.
  $effect(() => {
    void [
      tab.target,
      tab.form.environment,
      tab.plan.map((item) => `${item.path}:${item.include}`).join(),
    ];
    if (tab.running) return;
    const timer = setTimeout(() => void refreshPreflight(tab), 250);
    return () => clearTimeout(timer);
  });

  /** The load test running in another tab: only one runs at a time. */
  const blocker = $derived(
    tabs.list.find((t) => t.kind === "load" && t.running && t.id !== tab.id),
  );

  /** The baseline of the same requests and environment, to put this test against. */
  const baseline = $derived.by(() => {
    if (!tab.report || tab.running) return null;
    const targets = tab.reopened ? tab.reopened.targets : loadTargets(tab);
    const environment = tab.reopened
      ? tab.reopened.environment
      : (ws.environments.find((e) => e.id === tab.form.environment)?.name ?? null);
    return baselineFor(pastLoads.list, targets, environment, tab.shown);
  });

  const title = $derived(tab.target === "" ? ws.name : (findNode(tab.target)?.name ?? tab.target));
  const ticked = $derived(tab.plan.filter((item) => item.include).length);
  const command = $derived(loadCommand(tab.form, loadTargets(tab)));
  const options = $derived(optionsSummary(tab.form));
  /** How many of the tucked away settings are set, to say so while shut. */
  const changed = $derived(options ? options.split(" · ").length : 0);
  /** The stages as read, when the test has them. */
  const staged = $derived(tab.form.stages.length ? readStages(tab.form.stages) : null);
  const stackRuns = $derived(anyRunning(stack.containers));
  const seconds = $derived(tab.series.map((p) => p.at));
  /** While a test runs, its charts grow toward its planned end. */
  const until = $derived(tab.running ? (tab.shape?.duration_s ?? null) : null);
  const shape = (values: (number | null)[]) => (tab.smooth ? smoothed(values) : values);
  const measured = (pick: (p: (typeof tab.series)[number]) => number) =>
    shape(tab.series.map((p) => (p.requests > 0 ? pick(p) : null)));

  const services = $derived(serviceUse(tab.series));
  const shown = $derived(shownServices(services, tab.services));

  const views = $derived(
    (
      [
        { id: "overview", label: "Overview", note: 0, bad: false },
        { id: "errors", label: "Errors", note: tab.total?.failed ?? 0, bad: true },
        { id: "requests", label: "Requests", note: 0, bad: false },
        { id: "services", label: "Services", note: services.length, bad: false },
        { id: "past", label: "Past tests", note: 0, bad: false },
      ] as const
    ).filter((v) => {
      if (v.id === "services") return services.length > 0;
      return v.id === "overview" || v.id === "past" || tab.total !== null;
    }),
  );
  /** The chosen tab, or the overview while that one is not there. */
  const view = $derived(views.some((v) => v.id === tab.view) ? tab.view : "overview");
  const charted = $derived((view === "overview" || view === "services") && tab.series.length > 0);
  const varying = $derived(usersVary(tab.series));
  const behind = $derived(Math.max(0, ...tab.series.map((p) => p.lag_ms)));

  function resetPlan(): void {
    tab.plan = planFor(ws.tree, tab.target);
  }

  const whole = (value: number) => String(Math.round(value));
  const cpus = (value: number) => `${Math.round(value * 100) / 100} CPU`;
  const percent = (value: number) => `${Math.round(value)}%`;
  const MIB = 1024 ** 2;
  const inMegabytes = (bytes: number | null) => (bytes === null ? null : bytes / MIB);
  const megabytes = (value: number) => amount(value * MIB);
  /** How much of its limit a service reached, from 0 to 1. */
  const reached = (used: number, limit: number | null) => (limit ? Math.min(used / limit, 1) : 0);
</script>

{#snippet cpuChart(service: ServiceUse, label: string)}
  <LoadChart
    title={label}
    {seconds}
    {until}
    bind:cursor
    live={tab.running}
    format={cpus}
    series={[{ label: "In use", style: "main", values: shape(service.cpus) }]}
    limit={service.cpuLimit === null ? null : { label: "Limit", value: service.cpuLimit }}
  />
{/snippet}

{#snippet meter(share: number)}
  <span class="meter" class:full={share >= 0.9} aria-hidden="true">
    <span style:width="{share * 100}%"></span>
  </span>
{/snippet}

{#snippet gauge(label: string, text: string, limit: string, share: number)}
  <div class="gauge">
    <span class="muted">{label}</span>
    <span class="num">{text} <span class="muted">{limit}</span></span>
    {@render meter(share)}
  </div>
{/snippet}

<div class="load">
  <header>
    <h2><span class="muted">Load test</span> {title}</h2>
    <div class="actions">
      <button
        class="btn quiet"
        title="Settings kept in load-profiles/, to commit and run again"
        aria-haspopup="menu"
        aria-expanded={profileMenu !== null}
        onclick={(event) => {
          const box = (event.currentTarget as HTMLElement).getBoundingClientRect();
          profileMenu = { x: box.left, y: box.bottom + 4 };
        }}
      >
        <Icon name="file" /> Profiles
        {#if profiles.list.length}<span class="count num">{profiles.list.length}</span>{/if}
      </button>
      <button
        class="btn quiet"
        title={command}
        onclick={() => void copyText(command, "Command copied")}
      >
        <Icon name="copy" /> Copy command
      </button>
      {#if tab.report && !tab.running}
        <button class="btn quiet" onclick={() => saveReport(tab)}>
          <Icon name="import" /> Download JSON
        </button>
      {/if}
    </div>
  </header>

  <form
    onsubmit={(event) => {
      event.preventDefault();
      void startLoad(tab);
    }}
  >
    <!-- Set like the request line: one filled field, the action beside it. -->
    <div class="bar">
      <div class="line">
        <label class="part grow">
          <span class="sr-only">Environment</span>
          <Icon name="globe" size={16} />
          <select bind:value={tab.form.environment} disabled={tab.running}>
            <option value="">No environment</option>
            {#each ws.environments as environment (environment.id)}
              <option value={environment.id}>{environment.name}</option>
            {/each}
          </select>
        </label>
        {#if tab.form.stages.length}
          <button
            type="button"
            class="part"
            title="The users change over the test: edit the stages under Options"
            onclick={() => (tab.optionsOpen = true)}
          >
            <Icon name="sort" size={16} />
            <span class="muted">Stages</span>
            <span class="num"
              >{#if staged && "peak" in staged}{tab.form.stages.length} · up to {staged.peak} users ·
                {Math.round(staged.total)} s{:else}needs a look{/if}</span
            >
          </button>
        {:else}
          <label class="part">
            <span class="muted">Users</span>
            <input
              class="mono"
              inputmode="numeric"
              size="4"
              bind:value={tab.form.vus}
              disabled={tab.running}
            />
          </label>
          <label class="part">
            <span class="muted">For</span>
            <input
              class="mono"
              inputmode="decimal"
              size="4"
              aria-label="Duration in seconds"
              bind:value={tab.form.duration}
              disabled={tab.running}
            />
            <span class="muted">s</span>
          </label>
        {/if}
        <button
          type="button"
          class="part"
          aria-expanded={tab.optionsOpen}
          title={options || "Ramp-up, rate, thresholds and cookies"}
          onclick={() => (tab.optionsOpen = !tab.optionsOpen)}
        >
          <Icon name="gear" size={16} />
          <span>Options</span>
          {#if changed}<span class="count num">{changed}</span>{/if}
          <Icon name={tab.optionsOpen ? "chevronDown" : "chevronRight"} size={16} />
        </button>
      </div>
      {#if tab.running}
        <button type="button" class="btn go" onclick={() => void stopLoad(tab)}
          ><Icon name="stop" /> Stop</button
        >
      {:else}
        <button
          class="btn primary go"
          disabled={ticked === 0 || tab.starting || !!blocker || !!elsewhere.test}
          ><Icon name="play" /> Start</button
        >
      {/if}
    </div>
    {#if tab.optionsOpen}
      <div class="options">
        <div class="shape" role="radiogroup" aria-label="How the users change">
          <button
            type="button"
            role="radio"
            aria-checked={!tab.form.stages.length}
            class:on={!tab.form.stages.length}
            disabled={tab.running}
            onclick={() => (tab.form.stages = [])}>Steady</button
          >
          <button
            type="button"
            role="radio"
            aria-checked={tab.form.stages.length > 0}
            class:on={tab.form.stages.length > 0}
            disabled={tab.running}
            onclick={() => {
              if (!tab.form.stages.length)
                tab.form.stages = stagePreset("step", Number(tab.form.vus) || 10);
            }}
            title="Change the users over the test, to see where the service gives way"
            >Stages</button
          >
        </div>
        {#if tab.form.stages.length}
          <LoadStages
            bind:rows={tab.form.stages}
            peak={Number(tab.form.vus) || 10}
            disabled={tab.running}
          />
        {:else}
          <label title="Time over which the users, or the rate, build up">
            <span class="bitmap">Ramp-up</span>
            <span class="unit">
              <input
                class="input short"
                inputmode="decimal"
                bind:value={tab.form.rampUp}
                disabled={tab.running}
              />
              <span class="muted">s</span>
            </span>
          </label>
          <label title="Iterations to start a second; empty to send as fast as the users can">
            <span class="bitmap">Rate</span>
            <span class="unit">
              <input
                class="input short"
                inputmode="decimal"
                placeholder="None"
                bind:value={tab.form.rate}
                disabled={tab.running}
              />
              <span class="muted">/s</span>
            </span>
          </label>
        {/if}
        <label>
          <span class="bitmap">p95 below</span>
          <span class="unit">
            <input
              class="input short"
              inputmode="decimal"
              placeholder="Any"
              bind:value={tab.form.p95}
              disabled={tab.running}
            />
            <span class="muted">ms</span>
          </span>
        </label>
        <label>
          <span class="bitmap">Errors below</span>
          <span class="unit">
            <input
              class="input short"
              inputmode="decimal"
              placeholder="Any"
              bind:value={tab.form.errors}
              disabled={tab.running}
            />
            <span class="muted">%</span>
          </span>
        </label>
        <label>
          <span class="bitmap">More thresholds</span>
          <input
            class="input mono"
            placeholder="p99<1s, rps>200"
            bind:value={tab.form.more}
            disabled={tab.running}
          />
        </label>
        <label
          title="Stops the test when more than this share of the requests in a second fail, for 5 seconds in a row"
        >
          <span class="bitmap">Stop early above</span>
          <span class="unit">
            <input
              class="input short"
              inputmode="decimal"
              placeholder="Off"
              bind:value={tab.form.abortErrors}
              disabled={tab.running}
            />
            <span class="muted">% errors</span>
          </span>
        </label>
        <label
          class="toggle"
          title="Hitting a server that is down shows nothing: the test stops after 5 seconds in which every request failed"
        >
          <input
            type="checkbox"
            class="check"
            bind:checked={tab.form.failFast}
            disabled={tab.running}
          />
          Stop if nothing succeeds
        </label>
        <label class="toggle" title="Each user keeps cookies of its own">
          <input
            type="checkbox"
            class="check"
            bind:checked={tab.form.cookies}
            disabled={tab.running}
          />
          Keep cookies
        </label>
        {#if stackRuns}
          <label class="toggle">
            <input
              type="checkbox"
              class="check"
              bind:checked={tab.form.watchStack}
              disabled={tab.running}
            />
            Show stack usage
          </label>
        {/if}
      </div>
    {/if}
  </form>

  {#if blocker}
    <p class="busy">
      Another load test is running, in
      <button class="link" onclick={() => selectTab(blocker.id)}>{tabTitle(blocker)}</button>. One
      runs at a time.
    </p>
  {/if}

  {#if elsewhere.test && !blocker && !tab.running}
    <p class="busy">
      A load test that another page started is running.
      <button class="link" onclick={() => void attachLoad(tab, elsewhere.test!.id)}
        >Follow it here</button
      >
      or
      <button class="link" onclick={() => void stopElsewhere()}>stop it</button>.
    </p>
  {/if}

  {#if tab.error}
    <p class="error" role="alert">{tab.error}</p>
  {/if}

  <RequestPlan
    bind:plan={tab.plan}
    bind:open={planOpen}
    id={tab.id}
    running={tab.running}
    hint="Each user sends the ticked requests from top to bottom, again and again."
    onReset={resetPlan}
  />

  {#if tab.total || tab.running}
    <LoadSummary
      {tab}
      {baseline}
      onCompare={tab.shown && baseline
        ? () => {
            tab.view = "past";
            void compareLoads(tab, [baseline.id, tab.shown]);
          }
        : undefined}
    />
  {/if}

  <div class="tabs-row">
    <div class="tablist" role="tablist" aria-label="Results">
      {#each views as item (item.id)}
        <button
          class="tab"
          role="tab"
          aria-selected={view === item.id}
          onclick={() => (tab.view = item.id)}
        >
          {item.label}
          {#if item.note}<span class="count" class:bad={item.bad}>{count(item.note)}</span>{/if}
        </button>
      {/each}
    </div>
    {#if charted}
      <div class="modes" role="radiogroup" aria-label="How the charts are drawn">
        <button
          role="radio"
          aria-checked={tab.smooth}
          class:on={tab.smooth}
          title="Each point is the average of the 5 seconds up to it"
          onclick={() => (tab.smooth = true)}>Smoothed</button
        >
        <button
          role="radio"
          aria-checked={!tab.smooth}
          class:on={!tab.smooth}
          title="Exactly what was measured in each second"
          onclick={() => (tab.smooth = false)}>Every second</button
        >
      </div>
    {/if}
  </div>

  {#if tab.reopened && view !== "past"}
    <p class="note muted">
      A past test, from {new Date(tab.reopened.started).toLocaleString()}, of
      {runWhat(tab.reopened, ws.name)}{tab.reopened.environment
        ? ` with ${tab.reopened.environment}`
        : ""}. Start runs a new one.
    </p>
  {/if}

  {#if view === "overview"}
    {#if tab.total || tab.running}
      {#if tab.warnings.length}
        <ul class="warnings" aria-label="Warnings">
          {#each tab.warnings as warning, i (i)}
            <li><Icon name="warning" size={16} /><span>{warning}</span></li>
          {/each}
        </ul>
      {/if}

      {#if tab.series.length}
        <section class="charts" aria-label="Charts">
          <div class="cell wide">
            <LoadChart
              title="Latency"
              height={190}
              area
              live={tab.running}
              {seconds}
              {until}
              bind:cursor
              format={latency}
              series={[
                { label: "p50", style: "quiet", values: measured((p) => p.latency.p50) },
                { label: "p95", style: "main", values: measured((p) => p.latency.p95) },
                { label: "p99", style: "dashed", values: measured((p) => p.latency.p99) },
              ]}
            />
          </div>
          <div class="cell" class:wide={!tab.total?.failed}>
            <LoadChart
              title="Requests a second"
              live={tab.running}
              {seconds}
              {until}
              bind:cursor
              format={perSecond}
              series={[
                { label: "Sent", style: "main", values: shape(tab.series.map((p) => p.rps)) },
              ]}
            />
          </div>
          {#if varying}
            <div class="cell">
              <LoadChart
                title="Users busy"
                live={tab.running}
                {seconds}
                {until}
                bind:cursor
                format={whole}
                series={[{ label: "Users", style: "dashed", values: tab.series.map((p) => p.vus) }]}
              />
            </div>
          {/if}
          {#if tab.total?.failed}
            <div class="cell">
              <LoadChart
                title="Failures a second"
                live={tab.running}
                {seconds}
                {until}
                bind:cursor
                format={perSecond}
                series={[
                  {
                    label: "Failed",
                    style: "bad",
                    values: shape(
                      tab.series.map((p) => (p.requests ? (p.rps * p.failed) / p.requests : 0)),
                    ),
                  },
                ]}
              />
            </div>
          {/if}
        </section>
      {/if}

      {#if services.length}
        <section class="strip" aria-label="What the services used">
          <div class="heading">
            <h3 class="bitmap">Services</h3>
            <button class="btn quiet" onclick={() => (tab.view = "services")}
              >Charts and details</button
            >
          </div>
          <ul>
            {#each services as service (service.name)}
              <li>
                <span class="sname">
                  {service.name}
                  {#if service.killed}<span class="bad">killed: out of memory</span>{/if}
                </span>
                {@render gauge(
                  "CPU peak",
                  cpus(service.cpuPeak),
                  service.cpuLimit === null ? "no limit" : `of ${service.cpuLimit}`,
                  reached(service.cpuPeak, service.cpuLimit),
                )}
                {@render gauge(
                  "Memory peak",
                  amount(service.memoryPeak),
                  service.memoryLimit === null ? "no limit" : `of ${amount(service.memoryLimit)}`,
                  reached(service.memoryPeak, service.memoryLimit),
                )}
              </li>
            {/each}
          </ul>
        </section>
      {/if}

      {#if tab.failures.length && tab.total}
        <section class="errors" aria-label="Most frequent errors">
          <div class="heading">
            <h3 class="bitmap">Most frequent errors</h3>
            {#if tab.failures.length > TOP_ERRORS}
              <button class="btn quiet" onclick={() => (tab.view = "errors")}
                >All {tab.failures.length} kinds</button
              >
            {/if}
          </div>
          <LoadErrors
            failures={tab.failures}
            failed={tab.total.failed}
            others={0}
            saved={tab.reopened !== null}
            limit={TOP_ERRORS}
          />
        </section>
      {/if}

      {#if tab.shape?.rate && behind > 100}
        <p class="note muted">
          Starts ran up to {latency(behind)} behind schedule: add users, or lower the rate.
        </p>
      {/if}
      {#if tab.series.length}
        <details class="figures">
          <summary>Show the figures as a table</summary>
          <div class="scroll">
            <table class="num">
              <thead class="bitmap">
                <tr>
                  <th scope="col">Second</th>
                  <th scope="col">Users</th>
                  <th scope="col">Requests</th>
                  <th scope="col">Failed</th>
                  <th scope="col">p50</th>
                  <th scope="col">p95</th>
                  <th scope="col">p99</th>
                  {#each services as service (service.name)}
                    <th scope="col">{service.name} CPU</th>
                    <th scope="col">{service.name} memory</th>
                  {/each}
                </tr>
              </thead>
              <tbody>
                {#each tab.series as point, i (i)}
                  <tr>
                    <td>{Math.round(point.at * 10) / 10}</td>
                    <td>{point.vus}</td>
                    <td>{count(point.requests)}</td>
                    <td>{count(point.failed)}</td>
                    <td>{latency(point.latency.p50)}</td>
                    <td>{latency(point.latency.p95)}</td>
                    <td>{latency(point.latency.p99)}</td>
                    {#each services as service (service.name)}
                      {@const used = service.cpus[i]}
                      {@const held = service.memory[i]}
                      <td>{used === null || used === undefined ? "–" : cpus(used)}</td>
                      <td>{held === null || held === undefined ? "–" : amount(held)}</td>
                    {/each}
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        </details>
      {/if}
    {:else}
      <div class="ready">
        <h2>Ready when you are</h2>
        <p>
          Many users send the ticked requests at once, with their checks and captures. Scripts do
          not run.
        </p>

        {#if tab.preflight}
          <section class="sends" aria-label="Where the requests go">
            <h3 class="bitmap">This test sends to</h3>
            <ul class="hosts">
              {#each tab.preflight.targets as target (target.address)}
                <li class:remote={!target.local}>
                  <Icon name={target.local ? "globe" : "warning"} size={16} />
                  <span class="mono">{target.address}</span>
                  <span class="muted"
                    >{target.local ? "this machine" : "another machine: you are asked first"}</span
                  >
                </li>
              {/each}
            </ul>
            {#if tab.preflight.warnings.length}
              <ul class="notes" aria-label="Warnings">
                {#each tab.preflight.warnings as warning, i (i)}
                  <li><Icon name="warning" size={16} /><span>{warning}</span></li>
                {/each}
              </ul>
            {/if}
          </section>
        {:else if tab.preflightError}
          <p class="error" role="alert">{tab.preflightError}</p>
        {/if}

        <div class="try">
          <button
            class="btn"
            onclick={() => void tryLoad(tab)}
            disabled={ticked === 0 || tab.trying || tab.starting || !!blocker}
          >
            <Icon name="play" />
            {tab.trying ? "Sending…" : "Try one pass"}
          </button>
          <span class="muted">Sends each request once, as one user. Nothing is kept.</span>
        </div>
        {#if tab.tried}
          <LoadTry report={tab.tried} onClose={() => (tab.tried = null)} />
        {/if}

        <p class="muted">The same test from a terminal:</p>
        <pre class="mono">{command}</pre>
      </div>
    {/if}
  {:else if view === "errors" && tab.total}
    <LoadErrors
      failures={tab.failures}
      failed={tab.total.failed}
      others={tab.report?.other_failures ?? 0}
      saved={tab.reopened !== null}
    />
  {:else if view === "requests"}
    {#if tab.total}
      <LoadResponses total={tab.total} rated={tab.shape?.rate != null} />
    {/if}
    {#if tab.perRequest.length}
      <section class="table" aria-label="Figures by request">
        <div class="scroll">
          <table class="num">
            <thead class="bitmap">
              <tr>
                <th scope="col">Request</th>
                <th scope="col">Count</th>
                <th scope="col">Failed</th>
                <th scope="col">p50</th>
                <th scope="col">p95</th>
                <th scope="col">p99</th>
                <th scope="col">Max</th>
              </tr>
            </thead>
            <tbody>
              {#each tab.perRequest as row, i (i)}
                <tr>
                  <th scope="row">
                    <span class="method {methodClass(row.method)}">{row.method}</span>
                    {row.name}
                  </th>
                  <td>{count(row.requests)}</td>
                  <td class:bad={row.failed > 0}>{count(row.failed)}</td>
                  <td>{latency(row.latency.p50)}</td>
                  <td>{latency(row.latency.p95)}</td>
                  <td>{latency(row.latency.p99)}</td>
                  <td>{latency(row.latency.max)}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      </section>
    {:else}
      <p class="none muted">Each request's figures show here while a test runs.</p>
    {/if}
  {:else if view === "services"}
    <section class="block" aria-label="What the services used">
      <LoadServices {services} bind:chosen={tab.services} />
      <div class="scroll">
        <table class="num">
          <thead class="bitmap">
            <tr>
              <th scope="col">Service</th>
              <th scope="col">CPU average</th>
              <th scope="col">CPU peak of limit</th>
              <th scope="col">Memory peak of limit</th>
              <th scope="col" title="The share of time the CPU limit held it back">Held back</th>
            </tr>
          </thead>
          <tbody>
            {#each shown as service (service.name)}
              <tr>
                <th scope="row">
                  {service.name}
                  {#if service.killed}<span class="bad">killed: out of memory</span>{/if}
                </th>
                <td>{cpus(service.cpuAverage)}</td>
                <td>
                  {cpus(service.cpuPeak)}
                  <span class="muted"
                    >{service.cpuLimit === null ? "no limit" : `of ${service.cpuLimit}`}</span
                  >
                  {@render meter(reached(service.cpuPeak, service.cpuLimit))}
                </td>
                <td>
                  {amount(service.memoryPeak)}
                  <span class="muted"
                    >{service.memoryLimit === null
                      ? "no limit"
                      : `of ${amount(service.memoryLimit)}`}</span
                  >
                  {@render meter(reached(service.memoryPeak, service.memoryLimit))}
                </td>
                <td>{service.held === null ? "–" : percent(service.held)}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    </section>
    {#each shown as service (service.name)}
      <section class="service" aria-label={service.name}>
        <h3>{service.name}</h3>
        <div class="charts inner">
          <div class="cell">{@render cpuChart(service, "CPU")}</div>
          <div class="cell">
            <LoadChart
              title="Memory"
              {seconds}
              {until}
              bind:cursor
              format={megabytes}
              series={[
                { label: "In use", style: "main", values: shape(service.memory.map(inMegabytes)) },
              ]}
              limit={service.memoryLimit === null
                ? null
                : { label: "Limit", value: service.memoryLimit / MIB }}
            />
          </div>
          {#if service.throttled}
            <div class="cell">
              <LoadChart
                title="Held back by the CPU limit"
                {seconds}
                {until}
                bind:cursor
                format={percent}
                max={100}
                series={[{ label: "Of the time", style: "main", values: shape(service.throttled) }]}
              />
            </div>
          {/if}
        </div>
      </section>
    {/each}
  {:else}
    <section class="past" aria-label="Past tests">
      {#if tab.comparing}
        <LoadCompare
          from={tab.comparing.from}
          to={tab.comparing.to}
          onClose={() => (tab.comparing = null)}
        />
      {/if}
      {#if pastLoads.list.length === 0}
        <p class="none muted">
          {pastLoads.loaded
            ? "None yet. Tests from here are kept in .getman/loads, the newest 20."
            : "Loading…"}
        </p>
      {:else}
        {#if tab.picked.length}
          <div class="picked">
            <span>{tab.picked.length} of 2 ticked to compare</span>
            <span class="spacer"></span>
            <button class="btn quiet" onclick={() => (tab.picked = [])}>Clear</button>
            <button
              class="btn"
              disabled={tab.picked.length !== 2}
              onclick={() => void compareLoads(tab, tab.picked)}>Compare</button
            >
          </div>
        {/if}
        <ol>
          {#each pastLoads.list as past (past.id)}
            {@const reason = missReason(past)}
            <li class:current={tab.shown === past.id}>
              <input
                type="checkbox"
                class="check"
                aria-label="Tick to compare"
                checked={tab.picked.includes(past.id)}
                onchange={() => pickLoad(tab, past.id)}
              />
              <button
                class="past-line"
                onclick={() => void reopenLoad(tab, past.id)}
                disabled={tab.running}
                title="Show this test's results"
              >
                <span
                  class="mark"
                  class:bad={!past.passed}
                  aria-label={past.passed ? "passed" : "failed"}
                  ><Icon name={past.passed ? "check" : "close"} size={16} /></span
                >
                <span class="name">
                  <span class="title">
                    {past.label || runWhat(past.about, ws.name)}
                    {#if past.baseline}<span class="tag">Baseline</span>{/if}
                  </span>
                  <span class="muted">
                    {past.label ? `${runWhat(past.about, ws.name)} · ` : ""}{past.about.environment
                      ? `${past.about.environment} · `
                      : ""}{listingSetup(past)}
                  </span>
                  {#if reason}<span class="why">{reason}</span>{/if}
                </span>
                <span class="num">{perSecond(past.rps)}/s</span>
                <span class="num">p95 {latency(past.p95)}</span>
                <span class="num" class:bad={past.error_rate > 0}>{past.error_rate}%</span>
                <span class="muted when" title={new Date(past.about.started).toLocaleString()}
                  >{ago(past.about.started)}</span
                >
              </button>
              <button
                class="icon-btn"
                class:on={past.baseline}
                aria-label={past.baseline ? "Stop using as the baseline" : "Use as the baseline"}
                aria-pressed={past.baseline}
                title={past.baseline
                  ? "Stop using as the baseline"
                  : "Use as the baseline: later tests are compared with it"}
                onclick={() => void toggleBaseline(past)}
              >
                <Icon name="bookmark" />
              </button>
              <button
                class="icon-btn"
                aria-label="Name this test"
                title="Name this test"
                onclick={() => renameLoad(past)}
              >
                <Icon name="pencil" />
              </button>
              <button
                class="icon-btn"
                aria-label="Forget this test"
                title="Forget"
                onclick={() => void forgetLoad(tab, past.id)}
              >
                <Icon name="trash" />
              </button>
            </li>
          {/each}
        </ol>
      {/if}
    </section>
  {/if}
</div>

{#if profileMenu}
  <Menu
    items={profileItems}
    x={profileMenu.x}
    y={profileMenu.y}
    label="Load profiles"
    onClose={() => (profileMenu = null)}
  />
{/if}

<style>
  .load {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
    overflow: auto;
  }

  .load > * {
    flex: none;
  }

  /* The title row and run line sit as a request's do. */
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--s3);
    padding: var(--s2) var(--s3) 0 var(--s4);
  }

  .actions {
    display: flex;
    flex: none;
    gap: var(--s1);
  }

  h2 {
    margin: 0;
    overflow: hidden;
    font-size: var(--fs-title);
    font-weight: 500;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  h2 .muted {
    font-weight: 400;
  }

  .bar {
    display: flex;
    gap: var(--s2);
    margin: var(--s2) var(--s3) var(--s3) var(--s4);
  }

  .line {
    display: flex;
    flex: 1;
    min-width: 0;
    min-height: 40px;
    overflow: hidden;
    border: 1px solid transparent;
    border-radius: var(--r-sm);
    background: var(--fill);
  }

  .line:focus-within {
    border-color: var(--primary);
  }

  .part {
    display: flex;
    flex: none;
    align-items: center;
    gap: var(--s2);
    padding: 0 var(--s3);
    border: 0;
    background: none;
    white-space: nowrap;
  }

  .part + .part {
    border-left: 1px solid var(--divider);
  }

  .part:hover {
    background: var(--fill-hover);
  }

  .part.grow {
    flex: 1;
    min-width: 0;
  }

  .part :global(.icon) {
    flex: none;
    color: var(--on-surface-variant);
  }

  .part input,
  .part select {
    min-width: 0;
    border: 0;
    border-radius: var(--r-xs);
    background: transparent;
  }

  .part input {
    width: 6ch;
    padding: 2px 4px;
  }

  .part select {
    flex: 1;
    height: 100%;
    cursor: pointer;
  }

  .part select option {
    background: var(--surface-container);
  }

  .actions .count,
  .part .count {
    min-width: 18px;
    padding: 0 5px;
    border-radius: var(--r-full);
    background: var(--secondary-container);
    color: var(--on-secondary-container);
    font-size: 11px;
    line-height: 18px;
    text-align: center;
  }

  .go {
    height: auto;
    min-width: 96px;
    border-radius: var(--r-sm);
  }

  .options {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: var(--s3) var(--s4);
    margin: 0 var(--s3) var(--s3) var(--s4);
    padding: var(--s3);
    border-radius: var(--r-sm);
    background: var(--surface-container-low);
  }

  .options label {
    display: grid;
    gap: 6px;
  }

  .options label > .bitmap {
    color: var(--on-surface-variant);
  }

  .short {
    width: 80px;
  }

  .shape {
    display: flex;
    flex: 0 0 auto;
    gap: 2px;
    padding: 2px;
    border-radius: var(--r-full);
    background: var(--fill);
  }

  .shape button {
    height: 24px;
    padding: 0 var(--s3);
    border: 0;
    border-radius: var(--r-full);
    background: none;
    color: var(--on-surface-variant);
    font-size: var(--fs-meta);
    font-weight: 500;
  }

  .shape button.on {
    background: var(--secondary-container);
    color: var(--on-secondary-container);
  }

  .unit {
    display: flex;
    align-items: center;
    gap: var(--s2);
  }

  .options .toggle {
    display: flex;
    align-items: center;
    gap: var(--s2);
    height: var(--control);
  }

  .busy {
    margin: 0 var(--s4) var(--s3);
    padding: var(--s2) var(--s3);
    border-radius: var(--r-sm);
    background: var(--secondary-container);
    color: var(--on-secondary-container);
  }

  .busy .link {
    padding: 0;
    border: 0;
    background: none;
    color: inherit;
    font-weight: 500;
    text-decoration: underline;
  }

  .error {
    margin: 0 var(--s4) var(--s3);
    padding: var(--s2) var(--s3);
    border-radius: var(--r-sm);
    background: var(--error-container);
    color: var(--on-error-container);
    overflow-wrap: anywhere;
  }

  .tabs-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    border-bottom: 1px solid var(--divider);
  }

  .tablist {
    flex: 1;
    min-width: 0;
    padding: 0 var(--s2);
    border-bottom: 0;
  }

  .modes {
    display: flex;
    gap: 2px;
    margin: 0 var(--s3);
    padding: 2px;
    border-radius: var(--r-full);
    background: var(--fill);
  }

  .modes button {
    height: 22px;
    padding: 0 10px;
    border: 0;
    border-radius: var(--r-full);
    background: none;
    color: var(--on-surface-variant);
    font-size: var(--fs-meta);
    font-weight: 500;
  }

  .modes button:hover:not(.on) {
    background: color-mix(in srgb, var(--on-surface) var(--hover), transparent);
    color: var(--on-surface);
  }

  .modes button.on {
    background: var(--secondary-container);
    color: var(--on-secondary-container);
  }

  .note {
    margin: 0;
    padding: var(--s2) var(--s4);
    font-size: var(--fs-meta);
  }

  .warnings {
    display: grid;
    gap: var(--s1);
    margin: 0;
    padding: var(--s2) var(--s4);
    border-bottom: 1px solid var(--divider);
    color: var(--warn);
    font-size: var(--fs-meta);
    list-style: none;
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

  /* Charts side by side where there is room, parted by dividers drawn
     around each, so a slot left empty stays plain. */
  .charts {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(360px, 100%), 1fr));
    gap: var(--s3);
    padding: 0 var(--s4) var(--s3);
  }

  .cell {
    min-width: 0;
    padding: var(--s3) var(--s4) var(--s2);
    border-radius: var(--r-md);
    background: var(--surface-container-low);
  }

  .cell.wide {
    grid-column: 1 / -1;
  }

  .charts.inner {
    padding-top: var(--s3);
  }

  /* A service's CPU, memory and throttling fit one row sooner. */
  .service .charts {
    grid-template-columns: repeat(auto-fit, minmax(min(280px, 100%), 1fr));
  }

  .block {
    border-bottom: 1px solid var(--divider);
  }

  .block > :global(.filter) {
    padding: var(--s3) var(--s4) var(--s2);
  }

  .service {
    border-bottom: 1px solid var(--divider);
  }

  .service h3 {
    margin: 0;
    padding: var(--s3) var(--s4) 0;
    font-size: var(--fs-title);
    font-weight: 500;
  }

  .errors,
  .strip {
    margin: 0 var(--s4) var(--s3);
    overflow: hidden;
    border-radius: var(--r-md);
    background: var(--surface-container-low);
  }

  .errors :global(li:last-child),
  .strip li:last-child {
    border-bottom: 0;
  }

  .strip .heading,
  .errors .heading {
    display: flex;
    align-items: center;
    justify-content: space-between;
    min-height: 40px;
    padding: 0 var(--s3) 0 var(--s4);
    border-bottom: 1px solid var(--divider);
  }

  .errors h3,
  .strip h3 {
    margin: 0;
    color: var(--on-surface-variant);
  }

  .strip ul {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(260px, 100%), 1fr));
    gap: var(--s3);
    margin: 0;
    padding: var(--s3) var(--s4) var(--s4);
    list-style: none;
  }

  .strip li {
    display: grid;
    gap: var(--s2);
    padding: var(--s3);
    border-radius: var(--r-sm);
    background: var(--surface);
  }

  .sname {
    font-weight: 500;
  }

  .gauge {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 4px var(--s3);
    font-size: var(--fs-meta);
  }

  .gauge :global(.meter) {
    grid-column: 1 / -1;
    width: 100%;
    margin: 0;
  }

  .figures {
    padding: var(--s3) var(--s4);
  }

  summary {
    cursor: pointer;
    color: var(--primary);
  }

  .scroll {
    max-height: 360px;
    overflow: auto;
  }

  table {
    width: 100%;
    border-collapse: collapse;
  }

  th,
  td {
    height: var(--row);
    padding: 0 var(--s3);
    text-align: right;
    white-space: nowrap;
  }

  th:first-child,
  td:first-child {
    padding-left: var(--s4);
    text-align: left;
  }

  th:last-child,
  td:last-child {
    padding-right: var(--s4);
  }

  thead th {
    position: sticky;
    top: 0;
    z-index: 1;
    background: var(--surface);
    color: var(--on-surface-variant);
  }

  tbody th {
    font-weight: 400;
  }

  tbody tr {
    border-top: 1px solid var(--divider);
  }

  tbody tr:hover {
    background: var(--surface-container-low);
  }

  .bad {
    color: var(--error);
  }

  .meter {
    display: inline-block;
    width: 56px;
    height: 4px;
    margin-left: var(--s2);
    overflow: hidden;
    border-radius: var(--r-full);
    background: var(--surface-container-highest);
    vertical-align: middle;
  }

  .meter span {
    display: block;
    height: 100%;
    background: var(--primary);
    transition: width var(--dur-long) var(--ease);
  }

  .meter.full span {
    background: var(--warn);
  }

  .none {
    margin: 0;
    padding: var(--s4);
  }

  /* Before a test: what it does, and the same test as a command. */
  .ready {
    display: grid;
    justify-items: stretch;
    gap: var(--s3);
    max-width: 760px;
    padding: var(--s5) var(--s4);
    color: var(--on-surface-variant);
  }

  .ready h2 {
    margin: 0;
    color: var(--on-surface);
    font-size: var(--fs-headline);
    font-weight: 400;
  }

  .ready p {
    margin: 0;
    max-width: 52ch;
  }

  .sends {
    padding: var(--s3) var(--s4);
    border-radius: var(--r-md);
    background: var(--surface-container-low);
  }

  .sends h3 {
    margin: 0 0 var(--s2);
  }

  .hosts,
  .notes {
    display: grid;
    gap: var(--s1);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .hosts li,
  .notes li {
    display: flex;
    align-items: flex-start;
    gap: var(--s2);
  }

  .hosts li :global(.icon) {
    color: var(--on-surface-variant);
  }

  .hosts li.remote :global(.icon),
  .notes li :global(.icon) {
    color: var(--warn);
  }

  .notes {
    margin-top: var(--s2);
    padding-top: var(--s2);
    border-top: 1px solid var(--divider);
    color: var(--on-surface);
  }

  .notes span {
    overflow-wrap: anywhere;
  }

  .try {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--s3);
  }

  .ready .error {
    margin: 0;
  }

  .ready pre {
    margin: 0;
    padding: var(--s2) var(--s3);
    border-radius: var(--r-sm);
    background: var(--surface-container-low);
    color: var(--on-surface);
    overflow-wrap: anywhere;
    white-space: pre-wrap;
  }

  .past ol {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .past li {
    display: flex;
    align-items: center;
    gap: 2px;
    padding-right: var(--s3);
    border-bottom: 1px solid var(--divider);
  }

  .past li.current {
    background: var(--secondary-container);
  }

  .picked {
    display: flex;
    align-items: center;
    gap: var(--s2);
    min-height: 44px;
    padding: 0 var(--s3) 0 var(--s4);
    background: var(--secondary-container);
    color: var(--on-secondary-container);
  }

  .spacer {
    flex: 1;
  }

  .past li > .check {
    flex: none;
    margin-left: var(--s4);
  }

  .past-line {
    display: grid;
    grid-template-columns: 16px minmax(0, 1fr) auto 100px 56px 90px;
    align-items: center;
    gap: var(--s3);
    flex: 1;
    min-width: 0;
    padding: 6px var(--s4);
    border: 0;
    background: none;
    color: var(--on-surface);
    text-align: left;
  }

  .past-line:hover:not(:disabled) {
    background: color-mix(in srgb, var(--on-surface) var(--hover), transparent);
  }

  .past-line .num,
  .when {
    text-align: right;
    white-space: nowrap;
  }

  .past-line .name {
    display: grid;
    min-width: 0;
  }

  .past-line .name > * {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .past-line .title {
    font-weight: 500;
  }

  .past-line .why {
    color: var(--error);
    font-size: var(--fs-meta);
  }

  .tag {
    margin-left: var(--s1);
    padding: 1px var(--s2);
    border-radius: var(--r-sm);
    background: var(--secondary-container);
    color: var(--on-secondary-container);
    font-size: 11px;
    font-weight: 400;
  }

  .past :global(.icon-btn.on) {
    color: var(--primary);
  }

  .mark {
    color: var(--ok);
  }

  .mark.bad {
    color: var(--error);
  }

  @media (max-width: 640px) {
    .bar {
      flex-direction: column;
    }

    .line {
      flex-wrap: wrap;
    }

    .part {
      min-height: 38px;
    }

    .go {
      min-height: var(--control);
    }

    .part.grow {
      flex-basis: 100%;
    }

    .part.grow + .part {
      border-top: 1px solid var(--divider);
      border-left: 0;
    }

    .part.grow ~ .part {
      flex: 1;
      border-top: 1px solid var(--divider);
    }

    .tablist {
      flex-basis: 100%;
    }

    .modes {
      margin: var(--s2) var(--s4);
    }

    .past-line {
      grid-template-columns: 16px minmax(0, 1fr) auto;
    }

    .past-line .num:nth-of-type(n + 4),
    .when {
      display: none;
    }
  }
</style>
