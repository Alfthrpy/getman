// Starting, stopping and reopening load tests, and the list of past ones.

import { api } from "./api";
import { loadArgs } from "./load";
import { runTargets, planFor, refreshPlan } from "./plan";
import { anyRunning } from "./stack";
import { stack } from "./stack.svelte";
import { confirmDialog, message, notify, ws, type LoadTab } from "./store.svelte";
import type { LoadEvent, LoadListing } from "./types";

export const pastLoads = $state({ list: [] as LoadListing[], loaded: false });

export async function refreshLoads(): Promise<void> {
  try {
    pastLoads.list = await api.loads();
    pastLoads.loaded = true;
  } catch {
    // The list is a convenience; keep what is shown.
  }
}

/** The folders and requests a tab's test sends, in order. */
export function loadTargets(tab: LoadTab): string[] {
  const picked = runTargets(tab.target, tab.plan, planFor(ws.tree, tab.target));
  return picked.targets ?? (tab.target ? [tab.target] : []);
}

function take(tab: LoadTab, event: LoadEvent): boolean {
  switch (event.event) {
    case "start":
      tab.shape = event.shape;
      tab.warnings = event.warnings;
      return false;
    case "tick":
      tab.series.push(event.point);
      tab.total = event.total;
      tab.perRequest = event.per_request;
      tab.failures = event.failures;
      return false;
    case "finish":
      tab.report = event.report;
      tab.series = event.report.series;
      tab.total = event.report.total;
      tab.perRequest = event.report.per_request;
      tab.failures = event.report.failures;
      tab.warnings = event.report.warnings;
      return true;
    case "error":
      tab.error = event.error;
      return true;
  }
}

async function run(tab: LoadTab, args: Parameters<typeof api.loadStart>[0]): Promise<void> {
  if (tab.running) return;
  tab.running = true;
  tab.error = "";
  tab.series = [];
  tab.total = null;
  tab.perRequest = [];
  tab.failures = [];
  tab.view = "overview";
  tab.report = null;
  tab.reopened = null;
  tab.warnings = [];
  tab.shown = "";
  let finished = false;
  let id = "";
  try {
    await api.loadStart(
      args,
      (event) => (finished = take(tab, event) || finished),
      (loadId) => (tab.loadId = id = loadId),
    );
    if (!finished) tab.error = "The connection ended before the test was done.";
    else if (tab.report) tab.shown = id;
  } catch (error) {
    tab.error = message(error);
  } finally {
    tab.running = false;
    tab.loadId = "";
    await refreshLoads();
  }
}

/** Starts the tab's test, asking first about servers beyond this machine. */
export async function startLoad(tab: LoadTab): Promise<void> {
  if (tab.running || tab.starting) return;
  tab.error = "";
  tab.plan = refreshPlan(tab.plan, planFor(ws.tree, tab.target));
  if (!tab.plan.some((item) => item.include)) {
    tab.error = "Tick at least one request to send.";
    return;
  }
  const read = loadArgs(tab.form, loadTargets(tab));
  if ("error" in read) {
    tab.error = read.error;
    return;
  }
  const args = {
    ...read.args,
    watch_stack: tab.form.watchStack && anyRunning(stack.containers),
  };
  tab.starting = true;
  try {
    const plan = await api.loadPlan(args);
    const remote = plan.targets.filter((t) => !t.local).map((t) => t.address);
    if (remote.length === 0) {
      void run(tab, args);
      return;
    }
    confirmDialog({
      title: "Load test another machine?",
      body:
        `This test sends heavy traffic to ${remote.join(", ")}. Only test servers you are ` +
        "allowed to: it can slow them down or take them offline for others.",
      confirm: "Start the test",
      danger: true,
      onConfirm: () => void run(tab, { ...args, allow_hosts: remote }),
    });
  } catch (error) {
    tab.error = message(error);
  } finally {
    tab.starting = false;
  }
}

export async function stopLoad(tab: LoadTab): Promise<void> {
  if (!tab.loadId) return;
  try {
    await api.loadCancel(tab.loadId);
  } catch (error) {
    notify(message(error), "error");
  }
}

/** Shows a kept test's report in a tab. */
export async function reopenLoad(tab: LoadTab, id: string): Promise<void> {
  if (tab.running) return;
  try {
    const stored = await api.readLoad(id);
    take(tab, { event: "finish", report: stored.report });
    tab.shape = stored.report.shape;
    tab.error = "";
    tab.shown = id;
    tab.reopened = stored.about;
    tab.view = "overview";
  } catch (error) {
    notify(message(error), "error");
  }
}

export async function forgetLoad(id: string): Promise<void> {
  try {
    await api.deleteLoad(id);
    await refreshLoads();
  } catch (error) {
    notify(message(error), "error");
  }
}
