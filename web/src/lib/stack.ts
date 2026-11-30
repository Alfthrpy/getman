// What the Stack view works out from the server's answer: limits as typed,
// what the services add up to, and what each one is doing.

import type { StackContainer, StackLimit, StackService } from "./types";

const UNITS: Record<string, number> = {
  "": 1,
  b: 1,
  k: 1024,
  kb: 1024,
  kib: 1024,
  m: 1024 ** 2,
  mb: 1024 ** 2,
  mib: 1024 ** 2,
  g: 1024 ** 3,
  gb: 1024 ** 3,
  gib: 1024 ** 3,
};

/** An amount of memory written as compose writes it, in bytes. */
export function memoryBytes(text: string): number | null {
  const match = /^\s*(\d+(?:\.\d+)?)\s*([a-z]*)\s*$/i.exec(text);
  const unit = match ? UNITS[match[2]!.toLowerCase()] : undefined;
  return match && unit !== undefined ? Math.round(Number(match[1]) * unit) : null;
}

/** A number of bytes for people: `256 MB`, `1.5 GB`. */
export function amount(bytes: number): string {
  return bytes < 1024 ** 3
    ? `${Math.round(bytes / 1024 ** 2)} MB`
    : `${(bytes / 1024 ** 3).toFixed(1)} GB`;
}

/** The limit two fields describe, or why they describe none. */
export function readLimit(cpus: string, memory: string): { limit: StackLimit } | { error: string } {
  const limit: StackLimit = {};
  if (cpus.trim() !== "") {
    const value = Number(cpus);
    if (!Number.isFinite(value) || value < 0.01) {
      return { error: "CPUs must be a number of at least 0.01." };
    }
    limit.cpus = value;
  }
  if (memory.trim() !== "") {
    const bytes = memoryBytes(memory);
    if (bytes === null || bytes < 16 * 1024 ** 2) {
      return { error: "Write memory with a unit, such as 512m or 2g, and at least 16m." };
    }
    limit.memory = memory.trim().toLowerCase();
  }
  return { limit };
}

/** The limit a service gets: Getman's, else the compose file's. */
export function effective(service: StackService): StackLimit {
  return {
    cpus: service.limit.cpus ?? service.cpus ?? undefined,
    memory: service.limit.memory ?? service.memory ?? undefined,
  };
}

/** What the limits of all services add up to, and how many have none. */
export function totals(services: StackService[]): {
  cpus: number;
  memory: number;
  unlimited: number;
} {
  let cpus = 0;
  let memory = 0;
  let unlimited = 0;
  for (const service of services) {
    const limit = effective(service);
    cpus += (limit.cpus ?? 0) * service.replicas;
    memory += (memoryBytes(limit.memory ?? "") ?? 0) * service.replicas;
    if (limit.cpus === undefined || limit.memory === undefined) unlimited++;
  }
  return { cpus: Math.round(cpus * 100) / 100, memory, unlimited };
}

/** Whether running containers hold other limits than the settings ask. */
export function outdated(service: StackService, containers: StackContainer[]): boolean {
  const limit = effective(service);
  const memory = memoryBytes(limit.memory ?? "");
  return containers
    .filter((c) => c.service === service.name)
    .some(
      (c) =>
        Math.abs((limit.cpus ?? 0) - (c.cpus ?? 0)) > 0.001 ||
        memory !== memoryBytes(c.memory ?? ""),
    );
}

export type Tone = "ok" | "warn" | "bad" | "idle";

/** What a service is doing, in a few words and a tone. */
export function serviceState(
  name: string,
  containers: StackContainer[],
): { text: string; tone: Tone } {
  const own = containers.filter((c) => c.service === name);
  const first = own[0];
  if (!first) return { text: "Not running", tone: "idle" };
  if (own.some((c) => c.oom_killed)) return { text: "Killed: out of memory", tone: "bad" };
  const running = own.filter((c) => c.state === "running").length;
  let text =
    running > 0
      ? "Running"
      : first.exit_code !== 0
        ? `Exited with ${first.exit_code}`
        : first.state.charAt(0).toUpperCase() + first.state.slice(1);
  if (first.health) text += `, ${first.health}`;
  if (own.length > 1) text += ` (${running} of ${own.length})`;
  const tone: Tone =
    running < own.length ? "bad" : first.health && first.health !== "healthy" ? "warn" : "ok";
  return { text, tone };
}

export function anyRunning(containers: StackContainer[]): boolean {
  return containers.some((c) => c.state === "running");
}
