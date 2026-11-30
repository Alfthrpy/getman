// The Stack view's state. It lives here, not in the tab, so a start keeps
// streaming while another tab is shown and the top bar can show it runs.

import { api } from "./api";
import { confirmDialog, message, notify } from "./store.svelte";
import type { StackAnswer, StackContainer, StackEvent, StackLimit, StackSettings } from "./types";

/** The most lines of compose's output kept. */
const LOG_LIMIT = 500;

export const stack = $state({
  answer: null as StackAnswer | null,
  containers: [] as StackContainer[],
  loading: false,
  job: "" as "" | "up" | "down",
  /** What compose printed during the last start or stop. */
  output: [] as string[],
  error: "",
  logs: { service: "", text: "", shown: false, loading: false },
});

function take(answer: StackAnswer): void {
  stack.answer = answer;
  stack.containers = answer.inspection?.containers ?? [];
}

export async function refreshStack(): Promise<void> {
  stack.loading = true;
  try {
    take(await api.stackInspect());
  } catch (error) {
    stack.error = message(error);
  } finally {
    stack.loading = false;
  }
}

/** Looks only at the containers, which is cheap enough to repeat. */
export async function refreshContainers(): Promise<void> {
  try {
    stack.containers = (await api.stackStatus()).containers;
  } catch {
    // The next full look says what is wrong.
  }
}

let saving: Promise<boolean> = Promise.resolve(true);

/** Saves a change to the settings, after any change still being saved. */
function save(change: (settings: StackSettings) => void): void {
  const config = stack.answer?.config;
  if (!config) return;
  // Kept at once, so the next change builds on this one.
  change(config);
  const settings = $state.snapshot(config);
  saving = saving.then(async () => {
    try {
      take(await api.stackSave(settings));
      stack.error = "";
      return true;
    } catch (error) {
      stack.error = message(error);
      return false;
    }
  });
}

export function setLimit(service: string, limit: StackLimit): void {
  save((settings) => {
    settings.services = { ...settings.services, [service]: limit };
    const found = stack.answer?.inspection?.services.find((s) => s.name === service);
    if (found) found.limit = limit;
  });
}

export function setReady(url: string): void {
  save((settings) => (settings.ready = url));
}

async function follow(
  job: "up" | "down",
  start: (onEvent: (event: StackEvent) => void) => Promise<void>,
): Promise<void> {
  stack.job = job;
  stack.output = [];
  stack.error = "";
  let finished = false;
  const polling = setInterval(() => void refreshContainers(), 2000);
  try {
    await start((event) => {
      if (event.event === "line") {
        stack.output.push(event.line);
        if (stack.output.length > LOG_LIMIT) stack.output.shift();
      } else if (event.event === "error") {
        stack.error = event.error;
        finished = true;
      } else {
        finished = true;
        notify(job === "up" ? "The stack is up" : "The stack is stopped");
      }
    });
    if (!finished) stack.error = "The connection ended before the stack was done.";
  } catch (error) {
    stack.error = message(error);
  } finally {
    clearInterval(polling);
    const failure = stack.error;
    stack.job = "";
    await refreshStack();
    stack.error = failure;
  }
}

/** Starts the stack, asking first if this version of it is new here. */
export async function startStack(): Promise<void> {
  if (stack.job) return;
  // A limit just typed is saved before the stack reads the settings.
  if (!(await saving)) return;
  const answer = stack.answer;
  const inspection = answer?.inspection;
  if (!inspection) return;
  const start = (approve: boolean) =>
    void follow("up", (onEvent) => api.stackUp(inspection.fingerprint, approve, onEvent));
  if (answer.approved) {
    start(false);
    return;
  }
  const warnings = inspection.warnings
    .map((w) => `${w.service ? `${w.service} ` : ""}${w.message}`)
    .join("; ");
  confirmDialog({
    title: "Start this stack?",
    body:
      `Getman will run what ${inspection.files.join(", ")} describes on this machine: ` +
      `${inspection.services.map((s) => s.name).join(", ")}.` +
      (warnings ? ` Check these first: ${warnings}.` : "") +
      " You are asked again when the files change.",
    confirm: "Start",
    onConfirm: () => start(true),
  });
}

export function stopStack(): void {
  if (!stack.job) void follow("down", (onEvent) => api.stackDown(false, onEvent));
}

export function removeStackData(): void {
  confirmDialog({
    title: "Remove the stack and its data?",
    body: "The containers and the stack's volumes are removed. What is in the volumes cannot be brought back.",
    confirm: "Remove",
    danger: true,
    onConfirm: () => void follow("down", (onEvent) => api.stackDown(true, onEvent)),
  });
}

export async function showLogs(service: string): Promise<void> {
  stack.logs.service = service;
  stack.logs.shown = true;
  stack.logs.loading = true;
  try {
    stack.logs.text = (await api.stackLogs(service)).text;
  } catch (error) {
    stack.logs.text = message(error);
  } finally {
    stack.logs.loading = false;
  }
}
