// Starting, stopping and reopening load tests, and the list of past ones.

import { api, type LoadArgs } from "./api";
import { download } from "./importing";
import { formOf, loadArgs, profileOf } from "./load";
import { runTargets, planFor, refreshPlan } from "./plan";
import { anyRunning } from "./stack";
import { stack } from "./stack.svelte";
import {
  confirmDialog,
  findNode,
  message,
  notify,
  openLoad,
  promptDialog,
  tabs,
  ws,
  type LoadTab,
} from "./store.svelte";
import type { LoadEvent, LoadListing, LoadProfileSummary, RunAbout } from "./types";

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

/** Opens the stream of a test's events; `onStart` hears the test's id. */
type Open = (onEvent: (event: LoadEvent) => void, onStart: (id: string) => void) => Promise<void>;

/**
 * Shows a test in the tab as it goes, from whichever stream carries it.
 * If the stream breaks while the test is still running, as when the
 * connection drops, it is followed again from where the server has it.
 */
async function follow(tab: LoadTab, open: Open): Promise<void> {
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
  tab.tried = null;
  tab.resume = "";
  let finished = false;
  let id = "";
  try {
    await open(
      (event) => (finished = take(tab, event) || finished),
      (loadId) => (tab.loadId = id = loadId),
    );
    // A broken stream is not an ended test: the server goes on without us.
    for (let tries = 0; !finished && id && tries < 5; tries++) {
      const there = await api.loadRunning().catch(() => null);
      if (there?.id !== id) break;
      tab.series = [];
      await api.loadAttach(
        id,
        (event) => (finished = take(tab, event) || finished),
        () => {},
      );
    }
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

async function run(tab: LoadTab, args: LoadArgs): Promise<void> {
  await follow(tab, (onEvent, onStart) => api.loadStart(args, onEvent, onStart));
}

/** Follows a test that is running on the server from its start: one this page started before it was reloaded, or another page did. */
export async function attachLoad(tab: LoadTab, id: string): Promise<void> {
  await follow(tab, async (onEvent, onStart) => {
    onStart(id);
    await api.loadAttach(id, onEvent, onStart);
  });
}

/** Picks up the test a tab was running when the page went, if it still is. */
export async function resumeLoad(tab: LoadTab): Promise<void> {
  const id = tab.resume;
  if (!id || tab.running) return;
  tab.resume = "";
  const there = await api.loadRunning().catch(() => null);
  if (there?.id === id) {
    await attachLoad(tab, id);
    return;
  }
  tab.error = "This test ended while the page was away. What it measured is under Past tests.";
  await refreshLoads();
}

/** Picks up every load test that was running when the page went. */
export function resumeLoads(): void {
  for (const tab of tabs.list) if (tab.kind === "load" && tab.resume) void resumeLoad(tab);
}

/** The test running on the server that no tab here is following, such as one another page started. */
export const elsewhere = $state({ test: null as { id: string; about: RunAbout } | null });

export async function checkElsewhere(): Promise<void> {
  const there = await api.loadRunning().catch(() => null);
  const known = tabs.list.some((t) => t.kind === "load" && t.running && t.loadId === there?.id);
  elsewhere.test = there && !known ? there : null;
}

/** Stops the test running elsewhere. */
export async function stopElsewhere(): Promise<void> {
  if (!elsewhere.test) return;
  try {
    await api.loadCancel(elsewhere.test.id);
  } catch (error) {
    notify(message(error), "error");
  }
  elsewhere.test = null;
}

/** What the tab's form asks for, or says why it asks for nothing. */
function asked(tab: LoadTab): LoadArgs | null {
  tab.error = "";
  tab.plan = refreshPlan(tab.plan, planFor(ws.tree, tab.target));
  if (!tab.plan.some((item) => item.include)) {
    tab.error = "Tick at least one request to send.";
    return null;
  }
  const read = loadArgs(tab.form, loadTargets(tab));
  if ("error" in read) {
    tab.error = read.error;
    return null;
  }
  return {
    ...read.args,
    watch_stack: tab.form.watchStack && anyRunning(stack.containers),
  };
}

/**
 * Goes on with `args` once the person has agreed to every server beyond
 * this machine that they send to, asking first when there is one.
 */
async function agreeing(
  args: LoadArgs,
  ask: { title: string; body: (servers: string) => string; confirm: string },
  go: (args: LoadArgs) => void,
): Promise<void> {
  const plan = await api.loadPlan(args);
  const remote = plan.targets.filter((t) => !t.local).map((t) => t.address);
  if (remote.length === 0) {
    go(args);
    return;
  }
  confirmDialog({
    title: ask.title,
    body: ask.body(remote.join(", ")),
    confirm: ask.confirm,
    danger: true,
    onConfirm: () => go({ ...args, allow_hosts: remote }),
  });
}

/** Starts the tab's test, asking first about servers beyond this machine. */
export async function startLoad(tab: LoadTab): Promise<void> {
  if (tab.running || tab.starting) return;
  const args = asked(tab);
  if (!args) return;
  tab.starting = true;
  try {
    await agreeing(
      args,
      {
        title: "Load test another machine?",
        body: (servers) =>
          `This test sends heavy traffic to ${servers}. Only test servers you are ` +
          "allowed to: it can slow them down or take them offline for others.",
        confirm: "Start the test",
      },
      (agreed) => void run(tab, agreed),
    );
  } catch (error) {
    tab.error = message(error);
    void checkElsewhere();
  } finally {
    tab.starting = false;
  }
}

/**
 * Sends every request once, as one user, before the test: to see that the
 * addresses, variables and logins work. Nothing is kept.
 */
export async function tryLoad(tab: LoadTab): Promise<void> {
  if (tab.running || tab.starting || tab.trying) return;
  const args = asked(tab);
  if (!args) return;
  const go = async (agreed: LoadArgs) => {
    tab.trying = true;
    try {
      tab.tried = await api.loadTry(agreed);
    } catch (error) {
      tab.error = message(error);
    } finally {
      tab.trying = false;
    }
  };
  try {
    await agreeing(
      args,
      {
        title: "Send to another machine?",
        body: (servers) => `Each request is sent once to ${servers}, which is not on this machine.`,
        confirm: "Send once",
      },
      (agreed) => void go(agreed),
    );
  } catch (error) {
    tab.error = message(error);
  }
}

/** Reads what the tab's test would send and where, without sending it. */
export async function refreshPreflight(tab: LoadTab): Promise<void> {
  if (tab.plan.every((item) => !item.include)) {
    tab.preflight = null;
    tab.preflightError = "";
    return;
  }
  const read = loadArgs(tab.form, loadTargets(tab));
  if ("error" in read) return;
  try {
    tab.preflight = await api.loadPlan(read.args);
    tab.preflightError = "";
  } catch (error) {
    tab.preflight = null;
    tab.preflightError = message(error);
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

/** Offers the shown test's report as a JSON file: the `report` of what `--reporter json` writes. */
export function saveReport(tab: LoadTab): void {
  if (!tab.report) return;
  const when = new Date(tab.reopened?.started ?? Date.now());
  const stamp = when.toISOString().slice(0, 19).replace(/[:T]/g, "-");
  download(`getman-load-${stamp}.json`, `${JSON.stringify(tab.report, null, 2)}\n`);
}

/** Asks for a name for a kept test, such as `before the cache`. */
export function renameLoad(past: LoadListing): void {
  promptDialog({
    title: "Name this test",
    label: "Name",
    value: past.label,
    confirm: "Save",
    onSubmit: async (value) => {
      try {
        await api.labelLoad(past.id, value);
        await refreshLoads();
      } catch (error) {
        notify(message(error), "error");
      }
    },
  });
}

/** Makes a kept test the one others are compared with, or stops it being so. */
export async function toggleBaseline(past: LoadListing): Promise<void> {
  try {
    await api.baselineLoad(past.id, !past.baseline);
    await refreshLoads();
  } catch (error) {
    notify(message(error), "error");
  }
}

/** Ticks or unticks a kept test for comparing; two at most, the newest ticks kept. */
export function pickLoad(tab: LoadTab, id: string): void {
  tab.picked = tab.picked.includes(id)
    ? tab.picked.filter((p) => p !== id)
    : [...tab.picked, id].slice(-2);
}

/** Puts two kept tests side by side, the baseline or else the earlier one first. */
export async function compareLoads(tab: LoadTab, ids: string[]): Promise<void> {
  if (ids.length !== 2) return;
  try {
    const [a, b] = await Promise.all(ids.map((id) => api.readLoad(id)));
    const earlier = a!.baseline || (!b!.baseline && a!.about.started <= b!.about.started);
    tab.comparing = earlier ? { from: a!, to: b! } : { from: b!, to: a! };
  } catch (error) {
    notify(message(error), "error");
  }
}

export const profiles = $state({ list: [] as LoadProfileSummary[], loaded: false });

export async function refreshProfiles(): Promise<void> {
  try {
    profiles.list = await api.loadProfiles();
    profiles.loaded = true;
  } catch {
    // The list is a convenience; keep what is shown.
  }
}

/** Opens a profile's settings in the Load test view of its requests. */
export async function openProfile(id: string): Promise<void> {
  try {
    const profile = await api.readLoadProfile(id);
    const { form, notes } = formOf(profile);
    const targets = profile.targets ?? [];
    openLoad(targets.length === 1 ? targets[0]! : "", { form, targets });
    for (const note of notes) notify(note, "info");
  } catch (error) {
    notify(message(error), "error");
  }
}

/** Writes the tab's settings to a file in `load-profiles/`, asking for a name first. */
export function saveProfile(tab: LoadTab): void {
  const base = tab.target === "" ? ws.name : (findNode(tab.target)?.name ?? tab.target);
  promptDialog({
    title: "Save these settings as a profile",
    label: "Name",
    value: `${base} load test`,
    confirm: "Save",
    onSubmit: async (given) => {
      const name = given.trim();
      const made = profileOf(tab.form, loadTargets(tab), name);
      if ("error" in made) {
        notify(made.error, "error");
        return;
      }
      // A profile of that name is replaced, after asking.
      const same = profiles.list.find((p) => p.name.toLowerCase() === name.toLowerCase());
      const write = async () => {
        try {
          const saved = await api.saveLoadProfile(made.profile, same?.id);
          await refreshProfiles();
          notify(`Saved as load-profiles/${saved.id}.yaml`, "ok");
        } catch (error) {
          notify(message(error), "error");
        }
      };
      if (same) {
        confirmDialog({
          title: "Replace this profile?",
          body: `load-profiles/${same.id}.yaml already has this name. Saving replaces it.`,
          confirm: "Replace",
          danger: true,
          onConfirm: () => void write(),
        });
      } else {
        await write();
      }
    },
  });
}

export function forgetProfile(profile: LoadProfileSummary): void {
  confirmDialog({
    title: `Delete ${profile.name}?`,
    body: `The file load-profiles/${profile.id}.yaml is deleted.`,
    confirm: "Delete",
    danger: true,
    onConfirm: async () => {
      try {
        await api.deleteLoadProfile(profile.id);
        await refreshProfiles();
      } catch (error) {
        notify(message(error), "error");
      }
    },
  });
}

export async function forgetLoad(tab: LoadTab, id: string): Promise<void> {
  try {
    await api.deleteLoad(id);
    tab.picked = tab.picked.filter((p) => p !== id);
    await refreshLoads();
  } catch (error) {
    notify(message(error), "error");
  }
}
