// What the Load test view works out: the settings typed in its form, how
// figures read, and the same test as a command.

import type { LoadArgs } from "./api";
import type {
  LoadFailure,
  LoadListing,
  LoadPoint,
  LoadProfile,
  LoadReport,
  LoadShape,
} from "./types";

/** The form's fields, as typed. */
export interface LoadForm {
  environment: string;
  vus: string;
  duration: string;
  rampUp: string;
  rate: string;
  cookies: boolean;
  /** p95 must stay below this many milliseconds. */
  p95: string;
  /** The error rate must stay below this percentage. */
  errors: string;
  /** Further thresholds, separated by commas. */
  more: string;
  watchStack: boolean;
  /** Stop the test when more than this percentage of a second's requests fail, for 5 seconds. */
  abortErrors: string;
  /** Stop when no request has succeeded in the first seconds. */
  failFast: boolean;
  /** How the users change over the test; empty for a steady number. */
  stages: StageRow[];
}

/** One stage as typed: over this many seconds, the users go to this number. */
export interface StageRow {
  duration: string;
  users: string;
}

export function newForm(environment: string): LoadForm {
  return {
    environment,
    vus: "10",
    duration: "30",
    rampUp: "0",
    rate: "",
    cookies: true,
    p95: "",
    errors: "1",
    more: "",
    watchStack: true,
    abortErrors: "",
    failFast: true,
    stages: [],
  };
}

export function thresholds(form: LoadForm): string[] {
  return [
    form.p95.trim() ? `p95<${form.p95.trim()}ms` : "",
    form.errors.trim() ? `error_rate<${form.errors.trim()}%` : "",
    ...form.more.split(",").map((t) => t.trim()),
  ].filter(Boolean);
}

/** The test the form describes, or why it describes none. */
export function loadArgs(
  form: LoadForm,
  targets: string[],
): { args: LoadArgs } | { error: string } {
  const number = (text: string) => (text.trim() === "" ? null : Number(text));
  const abort = number(form.abortErrors);
  if (abort !== null && !(abort > 0 && abort <= 100)) {
    return { error: "Stop above must be a percentage above 0, up to 100, or empty." };
  }
  const shared = {
    targets,
    environment: form.environment || null,
    cookies: form.cookies,
    thresholds: thresholds(form),
    abort_on: abort === null ? [] : [`error_rate>${abort}%`],
    fail_fast: form.failFast,
  };
  if (form.stages.length) {
    const read = readStages(form.stages);
    if ("error" in read) return read;
    return {
      args: {
        ...shared,
        vus: read.peak,
        duration_s: read.total,
        ramp_up_s: 0,
        rate: null,
        stages: read.stages,
      },
    };
  }
  const vus = number(form.vus);
  if (vus === null || !Number.isInteger(vus) || vus < 1 || vus > 2000) {
    return { error: "Users must be a whole number from 1 to 2000." };
  }
  const duration = number(form.duration);
  if (duration === null || !(duration > 0 && duration <= 3600)) {
    return { error: "Duration must be more than 0 and at most 3600 seconds." };
  }
  const rampUp = number(form.rampUp) ?? 0;
  if (!(rampUp >= 0 && rampUp <= duration)) {
    return { error: "Ramp-up must be between 0 and the duration." };
  }
  const rate = number(form.rate);
  if (rate !== null && !(rate > 0 && rate <= 100000)) {
    return { error: "Rate must be above 0, or empty for no limit." };
  }
  return {
    args: { ...shared, vus, duration_s: duration, ramp_up_s: rampUp, rate },
  };
}

/** An argument as a shell reads it back. */
function quoted(text: string): string {
  return /^[\w./:=@-]+$/.test(text) ? text : `'${text.replaceAll("'", "'\\''")}'`;
}

/** The same test from a terminal. */
export function loadCommand(form: LoadForm, targets: string[]): string {
  const flag = (name: string, value: string) =>
    value.trim() ? `${name} ${quoted(value.trim())}` : "";
  return [
    "getman load",
    ...targets.map(quoted),
    flag("-e", form.environment),
    ...(form.stages.length
      ? form.stages.map((s) => `--stage ${s.duration.trim()}s:${s.users.trim()}`)
      : [
          flag("--vus", form.vus),
          form.duration.trim() ? `--duration ${form.duration.trim()}s` : "",
          Number(form.rampUp) > 0 ? `--ramp-up ${form.rampUp.trim()}s` : "",
          flag("--rate", form.rate),
        ]),
    form.cookies ? "" : "--no-cookies",
    ...thresholds(form).map((t) => `-t ${quoted(t)}`),
    form.abortErrors.trim() ? `--abort-on ${quoted(`error_rate>${form.abortErrors.trim()}%`)}` : "",
    form.failFast ? "" : "--no-fail-fast",
  ]
    .filter(Boolean)
    .join(" ");
}

const KINDS: Record<string, string> = {
  connect: "Could not connect",
  timeout: "Timed out",
  send: "Broke off",
  status: "Error status",
  check: "Check failed",
  request: "Could not be built",
  blocked: "Not allowed",
};

export function kindLabel(kind: string | null): string {
  return (kind && KINDS[kind]) || "Failed";
}

/** A name for each sort of failure that stays as the list is reordered. */
export function failureKeys(failures: LoadFailure[]): string[] {
  const seen = new Map<string, number>();
  return failures.map((f) => {
    const key = JSON.stringify([f.request, f.kind, f.status, f.message, f.first_at]);
    const times = seen.get(key) ?? 0;
    seen.set(key, times + 1);
    return `${key}#${times}`;
  });
}

/** The form's less used settings that are set, in a few words. */
export function optionsSummary(form: LoadForm): string {
  return [
    form.stages.length ? `${form.stages.length} stages` : "",
    !form.stages.length && Number(form.rampUp) > 0 ? `ramp-up ${form.rampUp.trim()} s` : "",
    !form.stages.length && form.rate.trim() ? `${form.rate.trim()}/s` : "",
    ...thresholds(form),
    form.abortErrors.trim() ? `stops above ${form.abortErrors.trim()}% errors` : "",
    form.failFast ? "" : "goes on if all fail",
    form.cookies ? "" : "no cookies",
  ]
    .filter(Boolean)
    .join(" · ");
}

/** What one service used, second by second and over the whole test. */
export interface ServiceUse {
  name: string;
  cpus: (number | null)[];
  memory: (number | null)[];
  /** The share of each second its CPU limit held it back, in percent. */
  throttled: (number | null)[] | null;
  cpuLimit: number | null;
  memoryLimit: number | null;
  cpuAverage: number;
  cpuPeak: number;
  memoryPeak: number;
  /** The average of `throttled`. */
  held: number | null;
  killed: boolean;
}

/** The watched services of a test, by name. */
export function serviceUse(series: LoadPoint[]): ServiceUse[] {
  const names = [...new Set(series.flatMap((p) => p.containers.map((c) => c.service)))];
  return names.sort().map((name) => {
    const samples = series.map((p) => p.containers.find((c) => c.service === name));
    const seen = samples.filter((s) => s !== undefined);
    const latest = seen.at(-1);
    const held = seen.map((s) => s.throttled).filter((t) => t !== null);
    const sum = (values: number[]) => values.reduce((a, b) => a + b, 0);
    return {
      name,
      cpus: samples.map((s) => s?.cpus ?? null),
      memory: samples.map((s) => s?.memory ?? null),
      throttled: held.length ? samples.map((s) => s?.throttled ?? null) : null,
      cpuLimit: latest?.cpu_limit ?? null,
      memoryLimit: latest?.memory_limit ?? null,
      cpuAverage: sum(seen.map((s) => s.cpus)) / Math.max(seen.length, 1),
      cpuPeak: Math.max(0, ...seen.map((s) => s.cpus)),
      memoryPeak: Math.max(0, ...seen.map((s) => s.memory)),
      held: held.length ? sum(held) / held.length : null,
      killed: seen.some((s) => s.oom_killed),
    };
  });
}

/**
 * The services chosen after a click on one. None chosen means all of them:
 * the first click picks that one alone, further clicks add or take away,
 * and taking the last away shows all again.
 */
export function toggleService(chosen: string[], name: string, names: string[]): string[] {
  const kept = chosen.filter((c) => names.includes(c));
  const next = kept.includes(name) ? kept.filter((c) => c !== name) : [...kept, name];
  return next.length === names.length ? [] : next;
}

/** The services to show: the chosen ones that are there, else all. */
export function shownServices(services: ServiceUse[], chosen: string[]): ServiceUse[] {
  const picked = services.filter((s) => chosen.includes(s.name));
  return picked.length ? picked : services;
}

export function count(n: number): string {
  return n.toLocaleString("en-US");
}

/** A latency in milliseconds for people. */
export function latency(ms: number): string {
  if (ms < 10) return `${ms.toFixed(1)} ms`;
  if (ms < 1000) return `${Math.round(ms)} ms`;
  return `${(ms / 1000).toFixed(2)} s`;
}

/** A rate a second, with a decimal only while it is small. */
export function perSecond(value: number): string {
  return value < 100 ? String(Math.round(value * 10) / 10) : count(Math.round(value));
}

/** The metric a threshold looks at: `p95` of `p95<500ms`. */
export function thresholdMetric(threshold: string): string {
  return /^[a-z0-9_]+/i.exec(threshold.trim())?.[0] ?? "";
}

/** What a threshold's test reached, in the unit the threshold is written in. */
export function thresholdActual(threshold: string, actual: number | null): string {
  if (actual === null) return "nothing measured";
  const metric = thresholdMetric(threshold);
  if (metric === "error_rate") return `${Math.round(actual * 100) / 100}%`;
  if (metric === "rps") return `${perSecond(actual)}/s`;
  return latency(actual);
}

/** The phase of a running test, from how far along it is. */
export function phaseOf(
  elapsed: number,
  rampUp: number,
  planned: number | null,
  stages: string[] = [],
): string {
  if (stages.length) {
    const at = stageAt(elapsed, stages);
    return at ? `Stage ${at.index + 1} of ${stages.length}` : "Finishing";
  }
  if (rampUp > 0 && elapsed < rampUp) return "Ramping up";
  if (planned !== null && planned - elapsed <= 2) return "Wrapping up";
  return "Steady";
}

/** A kind of answer the service gave, with how often. */
export interface AnswerClass {
  id: "ok" | "redirect" | "client" | "server" | "none";
  label: string;
  count: number;
}

/**
 * The answers of a test by class: 2xx, 3xx, 4xx and 5xx, and the requests
 * that were never answered (could not connect, timed out, broke off, were
 * not allowed or could not be built). Classes nobody got are left out.
 */
export function answerClasses(
  statuses: Record<string, number>,
  failures: Partial<Record<string, number>>,
): AnswerClass[] {
  const sum = (from: number, to: number) =>
    Object.entries(statuses)
      .filter(([code]) => Number(code) >= from && Number(code) < to)
      .reduce((total, [, n]) => total + n, 0);
  const none = ["connect", "timeout", "send", "request", "blocked"].reduce(
    (total, kind) => total + (failures[kind] ?? 0),
    0,
  );
  const classes: AnswerClass[] = [
    { id: "ok", label: "2xx", count: sum(200, 300) },
    { id: "redirect", label: "3xx", count: sum(300, 400) },
    { id: "client", label: "4xx", count: sum(400, 500) },
    { id: "server", label: "5xx", count: sum(500, 600) },
    { id: "none", label: "No answer", count: none },
  ];
  return classes.filter((c) => c.count > 0);
}

/** The status codes seen, the most frequent first. */
export function topStatuses(statuses: Record<string, number>, limit = 8): [string, number][] {
  return Object.entries(statuses)
    .sort((a, b) => b[1] - a[1] || Number(a[0]) - Number(b[0]))
    .slice(0, limit);
}

/** An amount of data for people: `812 B`, `1.4 MB`. */
export function dataSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit++;
  }
  return `${value < 10 ? value.toFixed(1) : Math.round(value)} ${units[unit]}`;
}

/** Whether the number of users changed during the test, as with a ramp-up. */
export function usersVary(series: LoadPoint[]): boolean {
  const users = series.map((p) => p.vus);
  return users.length > 1 && Math.max(...users) !== Math.min(...users);
}

/** What a change in a figure means for the service. */
export type Verdict = "better" | "worse" | "same";

export interface Change {
  /** The change in words: `+12%`, `−3%`, `+4.1 pt`. */
  text: string;
  verdict: Verdict;
}

const MINUS = "−";

/**
 * How `to` differs from `from`, for a figure that is better `lower` or
 * `higher`, or (with `null`) neither. A shift under 5 % counts as none.
 * A share in percent is compared in points instead.
 */
export function changeOf(
  from: number,
  to: number,
  better: "lower" | "higher" | null,
  unit: "ratio" | "points" = "ratio",
): Change {
  const sign = (n: number) => (n > 0 ? "+" : MINUS);
  let text: string;
  let small: boolean;
  if (unit === "points") {
    const delta = to - from;
    small = Math.abs(delta) < 0.5;
    text =
      Math.abs(delta) < 0.05
        ? "no change"
        : `${sign(delta)}${Math.abs(Math.round(delta * 10) / 10)} pt`;
  } else if (from === 0) {
    small = to === 0;
    text = to === 0 ? "no change" : "new";
  } else {
    const ratio = (to - from) / from;
    small = Math.abs(ratio) < 0.05;
    text =
      Math.abs(ratio) < 0.005 ? "no change" : `${sign(ratio)}${Math.round(Math.abs(ratio) * 100)}%`;
  }
  if (small || better === null) return { text, verdict: "same" };
  const rose = to > from;
  return { text, verdict: rose === (better === "higher") ? "better" : "worse" };
}

export interface CompareRow {
  name: string;
  from: string;
  to: string;
  change: Change;
}

/** The figures of two tests side by side, with how the second differs. */
export function compareReports(from: LoadReport, to: LoadReport): CompareRow[] {
  const a = from.total;
  const b = to.total;
  const row = (
    name: string,
    x: number,
    y: number,
    show: (n: number) => string,
    better: "lower" | "higher" | null,
    unit: "ratio" | "points" = "ratio",
  ): CompareRow => ({ name, from: show(x), to: show(y), change: changeOf(x, y, better, unit) });
  return [
    row("Throughput", a.rps, b.rps, (n) => `${perSecond(n)}/s`, "higher"),
    row("p50", a.latency.p50, b.latency.p50, latency, "lower"),
    row("p95", a.latency.p95, b.latency.p95, latency, "lower"),
    row("p99", a.latency.p99, b.latency.p99, latency, "lower"),
    row("Slowest", a.latency.max, b.latency.max, latency, "lower"),
    row(
      "Failed",
      a.error_rate,
      b.error_rate,
      (n) => `${Math.round(n * 100) / 100}%`,
      "lower",
      "points",
    ),
    row("Requests", a.requests, b.requests, count, null),
  ];
}

/** What differs in how two tests were set up, one note for each setting. */
export function setupNotes(from: LoadShape, to: LoadShape): string[] {
  const notes: string[] = [];
  const note = (name: string, x: string, y: string) => {
    if (x !== y) notes.push(`${name} ${x} → ${y}`);
  };
  if (from.stages.join() !== to.stages.join()) {
    notes.push(`stages ${from.stages.length || "none"} → ${to.stages.length || "none"}`);
  }
  note("users", String(from.vus), String(to.vus));
  note("duration", `${from.duration_s ?? "–"} s`, `${to.duration_s ?? "–"} s`);
  note("ramp-up", `${from.ramp_up_s} s`, `${to.ramp_up_s} s`);
  note("rate", from.rate ? `${from.rate}/s` : "none", to.rate ? `${to.rate}/s` : "none");
  note("cookies", from.cookies ? "on" : "off", to.cookies ? "on" : "off");
  return notes;
}

/** A kept test's setup in a few words: `40 users · 20 s · ramp-up 6 s`. */
export function listingSetup(past: LoadListing): string {
  const time = past.duration_s ? `${Math.round(past.duration_s * 10) / 10} s` : "";
  if (past.stages > 0)
    return [`${past.stages} stages`, `up to ${past.vus} users`, time].join(" · ");
  return [
    `${past.vus} users`,
    time,
    past.ramp_up_s > 0 ? `ramp-up ${past.ramp_up_s} s` : "",
    past.rate ? `${past.rate}/s` : "",
  ]
    .filter(Boolean)
    .join(" · ");
}

/** Why a kept test did not pass, in a few words; null when it did. */
export function missReason(past: LoadListing): string | null {
  if (past.passed) return null;
  if (past.stopped) return `Stopped: ${past.stopped}`;
  const [first, ...rest] = past.misses;
  if (!first) return "A request failed";
  const more = rest.length ? ` and ${rest.length} more` : "";
  return `${first.threshold} was ${thresholdActual(first.threshold, first.actual)}${more}`;
}

/** The baseline a test is compared with: of the same requests and environment. */
export function baselineFor(
  list: LoadListing[],
  targets: string[],
  environment: string | null,
  exclude = "",
): LoadListing | null {
  const same = (a: string[], b: string[]) => a.length === b.length && a.every((t, i) => t === b[i]);
  return (
    list.find(
      (past) =>
        past.baseline &&
        past.id !== exclude &&
        same(past.about.targets, targets) &&
        (past.about.environment ?? null) === environment,
    ) ?? null
  );
}

const STAGE = /^(\d+(?:\.\d+)?)s:(\d+)$/;

/** The stages of a report, each as seconds and users. */
function parseStages(stages: string[]): { seconds: number; users: number }[] {
  return stages.map((text) => {
    const match = STAGE.exec(text);
    return { seconds: Number(match?.[1] ?? 0), users: Number(match?.[2] ?? 0) };
  });
}

/** Which stage `elapsed` seconds fall in, or null once they are all over. */
export function stageAt(elapsed: number, stages: string[]): { index: number } | null {
  let end = 0;
  const found = parseStages(stages).findIndex((stage) => {
    end += stage.seconds;
    return elapsed < end;
  });
  return found < 0 ? null : { index: found };
}

/** The stages as typed, read, or why they cannot make a test. */
export function readStages(
  rows: StageRow[],
): { stages: string[]; peak: number; total: number } | { error: string } {
  if (rows.length > 50) return { error: "Use at most 50 stages." };
  let total = 0;
  let peak = 0;
  const stages: string[] = [];
  for (const [i, row] of rows.entries()) {
    const seconds = Number(row.duration);
    const users = Number(row.users);
    if (row.duration.trim() === "" || !(seconds >= 1)) {
      return { error: `Stage ${i + 1} must last at least a second.` };
    }
    if (row.users.trim() === "" || !Number.isInteger(users) || users < 0 || users > 2000) {
      return { error: `Stage ${i + 1} must go to a whole number of users from 0 to 2000.` };
    }
    total += seconds;
    peak = Math.max(peak, users);
    stages.push(`${seconds}s:${users}`);
  }
  if (peak < 1) return { error: "At least one stage must have users." };
  if (total > 3600) return { error: "The stages take up to 3600 seconds in all." };
  return { stages, peak, total };
}

/** Where the users are in time, as points to draw: from nothing to each stage's end. */
export function stageLine(rows: StageRow[]): [number, number][] {
  const points: [number, number][] = [[0, 0]];
  let at = 0;
  for (const row of rows) {
    const seconds = Number(row.duration);
    const users = Number(row.users);
    if (!(seconds >= 1) || !Number.isFinite(users)) continue;
    at += seconds;
    points.push([at, Math.max(0, users)]);
  }
  return points;
}

/** The users the Users field names, shaped as a test that probes limits does. */
export function stagePreset(kind: "step" | "spike" | "ramp", peak: number): StageRow[] {
  const at = (share: number) => String(Math.max(1, Math.round(peak * share)));
  const row = (duration: number, share: number): StageRow => ({
    duration: String(duration),
    users: share === 0 ? "0" : at(share),
  });
  switch (kind) {
    case "step":
      return [
        row(5, 0.25),
        row(10, 0.25),
        row(5, 0.5),
        row(10, 0.5),
        row(5, 0.75),
        row(10, 0.75),
        row(5, 1),
        row(10, 1),
      ];
    case "spike":
      return [row(10, 0.1), row(20, 0.1), row(5, 1), row(20, 1), row(5, 0.1), row(20, 0.1)];
    case "ramp":
      return [row(30, 1), row(30, 1), row(10, 0)];
  }
}

/** The settings of the form as a profile to keep, or why they cannot be one. */
export function profileOf(
  form: LoadForm,
  targets: string[],
  name: string,
): { profile: LoadProfile } | { error: string } {
  const read = loadArgs(form, targets);
  if ("error" in read) return read;
  const a = read.args;
  const profile: LoadProfile = { name };
  if (targets.length) profile.targets = targets;
  if (a.environment) profile.environment = a.environment;
  if (a.stages?.length) {
    profile.stages = a.stages;
  } else {
    profile.vus = a.vus;
    profile.duration = `${a.duration_s}s`;
    if (a.ramp_up_s) profile.ramp_up = `${a.ramp_up_s}s`;
    if (a.rate) profile.rate = a.rate;
  }
  if (a.cookies === false) profile.cookies = false;
  if (a.thresholds?.length) profile.thresholds = a.thresholds;
  if (a.abort_on?.length) profile.abort_on = a.abort_on;
  if (a.fail_fast === false) profile.fail_fast = false;
  return { profile };
}

/** A time a profile writes (`2m`, `90s`) in seconds. */
function seconds(text: string | undefined): number | null {
  const match = /^(\d+(?:\.\d+)?)(ms|s|m|h)?$/.exec(text?.trim() ?? "");
  if (!match) return null;
  const unit = { ms: 0.001, s: 1, m: 60, h: 3600 }[match[2] ?? "s"] ?? 1;
  return Number(match[1]) * unit;
}

/**
 * The form a profile stands for, and what the form cannot say of it: an
 * abort condition other than a share of errors is used from the command
 * line only.
 */
export function formOf(profile: LoadProfile): { form: Partial<LoadForm>; notes: string[] } {
  const notes: string[] = [];
  const form: Partial<LoadForm> = {
    environment: profile.environment ?? "",
    cookies: profile.cookies ?? true,
    failFast: profile.fail_fast ?? true,
    p95: "",
    errors: "",
    more: "",
    abortErrors: "",
  };
  if (profile.stages?.length) {
    form.stages = profile.stages.map((text) => {
      const match = /^(\d+(?:\.\d+)?)s:(\d+)$/.exec(text);
      return { duration: match?.[1] ?? "10", users: match?.[2] ?? "1" };
    });
  } else {
    form.stages = [];
    form.vus = String(profile.vus ?? 10);
    form.duration = String(seconds(profile.duration) ?? 30);
    form.rampUp = String(seconds(profile.ramp_up) ?? 0);
    form.rate = profile.rate ? String(profile.rate) : "";
    if (profile.iterations) notes.push("Passes (iterations) are used from the command line only.");
  }
  const more: string[] = [];
  for (const text of profile.thresholds ?? []) {
    const p95 = /^p95<([\d.]+)ms$/.exec(text);
    const errors = /^error_rate<([\d.]+)%$/.exec(text);
    if (p95 && !form.p95) form.p95 = p95[1];
    else if (errors && !form.errors) form.errors = errors[1];
    else more.push(text);
  }
  form.more = more.join(", ");
  for (const text of profile.abort_on ?? []) {
    const errors = /^error_rate>([\d.]+)%$/.exec(text);
    if (errors && !form.abortErrors) form.abortErrors = errors[1];
    else notes.push(`The condition ${text} stops a test from the command line only.`);
  }
  const holdsFor = seconds(profile.abort_for);
  if (holdsFor !== null && holdsFor !== 5) {
    notes.push(
      "The view stops a test after 5 seconds of too many errors, whatever abort_for says.",
    );
  }
  return { form, notes };
}
