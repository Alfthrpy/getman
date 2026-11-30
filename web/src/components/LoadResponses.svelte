<script lang="ts">
  // What the service answered, as a bar of the classes of answer and the
  // status codes behind it, then what moved: data, passes, connections.
  import { answerClasses, count, dataSize, topStatuses, type AnswerClass } from "../lib/load";
  import type { LoadTotals } from "../lib/types";

  let { total, rated }: { total: LoadTotals; rated: boolean } = $props();

  const classes = $derived(answerClasses(total.statuses, total.failures));
  const answered = $derived(classes.reduce((sum, c) => sum + c.count, 0));
  const codes = $derived(topStatuses(total.statuses));
  const share = (c: AnswerClass) => {
    const percent = answered ? (c.count / answered) * 100 : 0;
    return percent < 1 ? "<1%" : `${Math.round(percent)}%`;
  };
</script>

<section class="responses" aria-label="Responses and traffic">
  <h3 class="bitmap">Responses</h3>
  {#if classes.length}
    <div
      class="bar"
      role="img"
      aria-label={classes.map((c) => `${c.label} ${count(c.count)}`).join(", ")}
    >
      {#each classes as c (c.id)}
        <span class={c.id} style:flex-grow={c.count}></span>
      {/each}
    </div>
    <ul class="legend">
      {#each classes as c (c.id)}
        <li>
          <span class="swatch {c.id}" aria-hidden="true"></span>
          <span>{c.label}</span>
          <span class="num">{count(c.count)}</span>
          <span class="num muted">{share(c)}</span>
        </li>
      {/each}
    </ul>
    {#if codes.length > 1}
      <p class="codes">
        {#each codes as [code, n] (code)}
          <span class="code"
            ><span class="mono">{code}</span> <span class="num">{count(n)}</span></span
          >
        {/each}
      </p>
    {/if}
  {:else}
    <p class="muted none">Nothing has come back yet.</p>
  {/if}

  <dl>
    <div>
      <dt>Data received</dt>
      <dd class="num">{dataSize(total.bytes)}</dd>
    </div>
    <div>
      <dt>Passes</dt>
      <dd class="num">{count(total.iterations)}</dd>
    </div>
    <div>
      <dt>Connections opened</dt>
      <dd class="num">{count(total.connections)}</dd>
    </div>
    {#if rated || total.missed > 0}
      <div>
        <dt title="Passes that were due but could not be started: add users or lower the rate">
          Missed
        </dt>
        <dd class="num" class:bad={total.missed > 0}>{count(total.missed)}</dd>
      </div>
    {/if}
  </dl>
</section>

<style>
  .responses {
    display: grid;
    gap: var(--s3);
    margin: 0 var(--s4) var(--s3);
    padding: var(--s3) var(--s4) var(--s4);
    border-radius: var(--r-md);
    background: var(--surface-container-low);
  }

  h3 {
    margin: 0;
    color: var(--on-surface-variant);
  }

  .bar {
    display: flex;
    gap: 2px;
    height: 12px;
    overflow: hidden;
    border-radius: var(--r-full);
  }

  .bar span {
    min-width: 4px;
  }

  .ok {
    background: var(--ok);
  }

  .redirect {
    background: var(--info);
  }

  .client {
    background: color-mix(in srgb, var(--error) 55%, var(--surface));
  }

  .server {
    background: var(--error);
  }

  .none {
    background: var(--outline);
  }

  p.none {
    margin: 0;
    background: none;
  }

  .legend {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s1) var(--s5);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .legend li {
    display: flex;
    align-items: center;
    gap: var(--s2);
  }

  .swatch {
    width: 10px;
    height: 10px;
    border-radius: 3px;
  }

  .codes {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s1) var(--s2);
    margin: 0;
  }

  .code {
    display: inline-flex;
    gap: var(--s2);
    padding: 2px var(--s2);
    border-radius: var(--r-sm);
    background: var(--surface);
    font-size: var(--fs-meta);
  }

  .code .num {
    color: var(--on-surface-variant);
  }

  dl {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s2) var(--s6);
    margin: 0;
    padding-top: var(--s3);
    border-top: 1px solid var(--divider);
  }

  dl div {
    display: grid;
    gap: 2px;
  }

  dt {
    color: var(--on-surface-variant);
    font-size: var(--fs-meta);
    font-weight: 500;
  }

  dd {
    margin: 0;
    font-size: var(--fs-title);
    font-weight: 500;
  }

  dd.bad {
    color: var(--error);
  }
</style>
