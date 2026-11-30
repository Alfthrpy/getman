import { describe, expect, it } from "vitest";
import { amount, memoryBytes, outdated, readLimit, serviceState, totals } from "./stack";
import type { StackContainer, StackService } from "./types";

const service = (over: Partial<StackService> = {}): StackService => ({
  name: "api",
  image: null,
  build: false,
  replicas: 1,
  cpus: null,
  memory: null,
  limit: {},
  ports: [],
  ...over,
});

const container = (over: Partial<StackContainer> = {}): StackContainer => ({
  id: "1",
  name: "p-api-1",
  service: "api",
  state: "running",
  health: null,
  exit_code: 0,
  oom_killed: false,
  cpus: null,
  memory: null,
  ...over,
});

describe("limits", () => {
  it("reads memory as compose writes it", () => {
    expect(memoryBytes("512m")).toBe(536870912);
    expect(memoryBytes("1.5 GiB")).toBe(1610612736);
    expect(memoryBytes("12t")).toBeNull();
    expect(memoryBytes("")).toBeNull();
  });

  it("writes sizes for people", () => {
    expect(amount(256 * 1024 ** 2)).toBe("256 MB");
    expect(amount(1.5 * 1024 ** 3)).toBe("1.5 GB");
    expect(amount(0)).toBe("0 MB");
  });

  it("refuses values no container could run with", () => {
    expect(readLimit("1.5", " 512M ")).toEqual({ limit: { cpus: 1.5, memory: "512m" } });
    expect(readLimit("", "")).toEqual({ limit: {} });
    expect(readLimit("0", "")).toHaveProperty("error");
    expect(readLimit("two", "")).toHaveProperty("error");
    // A number without a unit is bytes, which is surely a mistake.
    expect(readLimit("", "512")).toHaveProperty("error");
  });

  it("adds up Getman's limits over the file's, per replica", () => {
    const services = [
      service({ cpus: 4, memory: "2g", limit: { cpus: 0.5 } }),
      service({ name: "db", replicas: 2, limit: { cpus: 1, memory: "1g" } }),
      service({ name: "cache" }),
    ];
    expect(totals(services)).toEqual({ cpus: 2.5, memory: 4 * 1024 ** 3, unlimited: 1 });
  });

  it("sees containers that still hold old limits", () => {
    const limited = service({ limit: { cpus: 0.5, memory: "1g" } });
    expect(outdated(limited, [])).toBe(false);
    expect(outdated(limited, [container({ cpus: 0.5, memory: "1g" })])).toBe(false);
    expect(outdated(limited, [container({ cpus: 2, memory: "1g" })])).toBe(true);
    expect(outdated(service(), [container({ memory: "1g" })])).toBe(true);
  });
});

describe("service state", () => {
  it("says what the containers are doing", () => {
    expect(serviceState("api", [])).toEqual({ text: "Not running", tone: "idle" });
    expect(serviceState("api", [container({ health: "healthy" })])).toEqual({
      text: "Running, healthy",
      tone: "ok",
    });
    expect(serviceState("api", [container({ health: "starting" })]).tone).toBe("warn");
    expect(serviceState("api", [container({ state: "exited", exit_code: 1 })])).toEqual({
      text: "Exited with 1",
      tone: "bad",
    });
    expect(serviceState("api", [container({ oom_killed: true })]).text).toContain("memory");
  });
});
