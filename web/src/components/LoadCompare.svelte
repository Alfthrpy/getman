<script lang="ts">
  // Two kept tests side by side: each figure of the earlier one, of the
  // later one, and how it moved, in the tone of what that means for the
  // service. The setup that differs is said first, since a change in users
  // or rate explains most of what follows.
  import { compareReports, setupNotes } from "../lib/load";
  import type { StoredLoad } from "../lib/types";

  interface Props {
    from: StoredLoad;
    to: StoredLoad;
    onClose: () => void;
  }

  let { from, to, onClose }: Props = $props();

  const rows = $derived(compareReports(from.report, to.report));
  const notes = $derived(setupNotes(from.report.shape, to.report.shape));
  const name = (kept: StoredLoad) => kept.label || new Date(kept.about.started).toLocaleString();
</script>

<section class="compare" aria-label="Comparison of two tests">
  <div class="head">
    <h3>Comparing two tests</h3>
    <button class="btn quiet" onclick={onClose}>Close</button>
  </div>
  {#if notes.length}
    <p class="setup">
      <span class="muted">Set up differently:</span>
      {notes.join(" · ")}
    </p>
  {/if}
  <table class="num">
    <thead>
      <tr>
        <th scope="col"></th>
        <th scope="col" title={new Date(from.about.started).toLocaleString()}>
          {name(from)}
          {#if from.baseline}<span class="tag">Baseline</span>{/if}
        </th>
        <th scope="col" title={new Date(to.about.started).toLocaleString()}>{name(to)}</th>
        <th scope="col">Change</th>
      </tr>
    </thead>
    <tbody>
      {#each rows as row (row.name)}
        <tr>
          <th scope="row">{row.name}</th>
          <td>{row.from}</td>
          <td>{row.to}</td>
          <td class={row.change.verdict}>{row.change.text}</td>
        </tr>
      {/each}
    </tbody>
  </table>
</section>

<style>
  .compare {
    margin: var(--s3) var(--s4);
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
    font-size: var(--fs-title);
    font-weight: 500;
  }

  .setup {
    margin: 0;
    padding: 0 var(--s4) var(--s3);
  }

  table {
    width: 100%;
    border-collapse: collapse;
  }

  th,
  td {
    height: var(--row);
    padding: 0 var(--s4);
    text-align: right;
    white-space: nowrap;
  }

  th:first-child,
  td:first-child {
    text-align: left;
  }

  thead th {
    color: var(--on-surface-variant);
    font-weight: 500;
  }

  tbody th {
    font-weight: 400;
  }

  tbody tr {
    border-top: 1px solid var(--divider);
  }

  .tag {
    margin-left: var(--s1);
    padding: 1px var(--s2);
    border-radius: var(--r-sm);
    background: var(--secondary-container);
    color: var(--on-secondary-container);
    font-size: 11px;
  }

  td.better {
    color: var(--ok);
    font-weight: 500;
  }

  td.worse {
    color: var(--error);
    font-weight: 500;
  }

  td.same {
    color: var(--on-surface-variant);
  }
</style>
