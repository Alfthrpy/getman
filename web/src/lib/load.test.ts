import { describe, expect, it } from "vitest";
import {
  answerClasses,
  dataSize,
  failureKeys,
  kindLabel,
  latency,
  loadArgs,
  loadCommand,
  newForm,
  optionsSummary,
  perSecond,
  phaseOf,
  serviceUse,
  shownServices,
  toggleService,
  thresholdActual,
  thresholds,
  topStatuses,
  usersVary,
} from "./load";
import type { LoadPoint } from "./types";

const form = () => ({ ...newForm("local"), vus: "50", duration: "60", rampUp: "10", p95: "300" });

describe("load test form", () => {
  it("describes a test", () => {
    expect(loadArgs(form(), ["checkout"])).toEqual({
      args: {
        targets: ["checkout"],
        environment: "local",
        vus: 50,
        duration_s: 60,
        ramp_up_s: 10,
        rate: null,
        cookies: true,
        thresholds: ["p95<300ms", "error_rate<1%"],
        abort_on: [],
        fail_fast: true,
      },
    });
    expect(thresholds({ ...form(), p95: "", errors: "", more: " rps>200 , max<2s," })).toEqual([
      "rps>200",
      "max<2s",
    ]);
  });

  it("says what is wrong", () => {
    for (const bad of [
      { vus: "0" },
      { vus: "2.5" },
      { vus: "" },
      { duration: "0" },
      { duration: "4000" },
      { rampUp: "61" },
      { rate: "-1" },
      { abortErrors: "0" },
      { abortErrors: "101" },
      { abortErrors: "lots" },
    ]) {
      expect(loadArgs({ ...form(), ...bad }, []), JSON.stringify(bad)).toHaveProperty("error");
    }
  });

  it("writes the same test as a command", () => {
    expect(loadCommand({ ...form(), rate: "200", cookies: false }, ["my folder"])).toBe(
      "getman load 'my folder' -e local --vus 50 --duration 60s --ramp-up 10s --rate 200 " +
        "--no-cookies -t 'p95<300ms' -t 'error_rate<1%'",
    );
  });

  it("can stop by itself", () => {
    const stops = { ...form(), abortErrors: "20", failFast: false };
    expect(loadArgs(stops, [])).toMatchObject({
      args: { abort_on: ["error_rate>20%"], fail_fast: false },
    });
    expect(loadCommand(stops, [])).toContain("--abort-on 'error_rate>20%' --no-fail-fast");
    expect(loadCommand(form(), [])).not.toContain("--abort-on");
    expect(loadCommand(form(), [])).not.toContain("--no-fail-fast");
    expect(optionsSummary(stops)).toContain("stops above 20% errors · goes on if all fail");
  });

  it("sums up the settings tucked away", () => {
    expect(optionsSummary(form())).toBe("ramp-up 10 s · p95<300ms · error_rate<1%");
    expect(
      optionsSummary({ ...form(), rampUp: "0", p95: "", errors: "", rate: "5", cookies: false }),
    ).toBe("5/s · no cookies");
  });

  it("sums up what each service used", () => {
    const point = (cpus: number, memory: number, throttled: number | null) => ({
      at: 1,
      vus: 1,
      requests: 1,
      failed: 0,
      rps: 1,
      latency: { p50: 0, p90: 0, p95: 0, p99: 0, max: 0, mean: 0 },
      connections: 0,
      bytes: 0,
      lag_ms: 0,
      containers: [
        {
          service: "api",
          cpus,
          cpu_limit: 0.5,
          memory,
          memory_limit: null,
          throttled,
          oom_killed: false,
        },
      ],
    });
    const [api] = serviceUse([
      point(0.2, 300, 20),
      point(0.4, 100, 60),
      { ...point(0, 0, null), containers: [] },
    ]);
    expect(api).toMatchObject({
      name: "api",
      cpus: [0.2, 0.4, null],
      cpuPeak: 0.4,
      cpuLimit: 0.5,
      memoryPeak: 300,
      memoryLimit: null,
      held: 40,
      killed: false,
    });
    expect(api!.cpuAverage).toBeCloseTo(0.3);
    expect(serviceUse([])).toEqual([]);
  });

  it("filters services as chips do", () => {
    const names = ["api", "db", "redis"];
    expect(toggleService([], "db", names)).toEqual(["db"]);
    expect(toggleService(["db"], "api", names)).toEqual(["db", "api"]);
    expect(toggleService(["db", "api"], "db", names)).toEqual(["api"]);
    expect(toggleService(["api"], "api", names)).toEqual([]);
    // Choosing every one is the same as choosing none.
    expect(toggleService(["db", "api"], "redis", names)).toEqual([]);
    expect(toggleService(["gone"], "db", names)).toEqual(["db"]);
    const services = serviceUse([]);
    expect(shownServices(services, ["api"])).toEqual([]);
  });

  it("names failures apart", () => {
    const one = {
      request: "A",
      method: "GET",
      kind: "status",
      status: 500,
      message: "500",
      url: "",
      body: null,
      count: 1,
      first_at: 1,
    };
    const keys = failureKeys([one, { ...one }, { ...one, status: 503 }]);
    expect(new Set(keys).size).toBe(3);
    // Counting up does not rename a sort.
    expect(failureKeys([{ ...one, count: 99 }])[0]).toBe(keys[0]);
    expect(kindLabel("check")).toBe("Check failed");
    expect(kindLabel(null)).toBe("Failed");
  });

  it("writes figures for people", () => {
    expect(latency(1.25)).toBe("1.3 ms");
    expect(latency(214.4)).toBe("214 ms");
    expect(latency(1500)).toBe("1.50 s");
    expect(perSecond(12.34)).toBe("12.3");
    expect(perSecond(12480.4)).toBe("12,480");
  });
});

describe("thresholdActual", () => {
  it("writes each metric in its own unit", () => {
    expect(thresholdActual("error_rate<1%", 5.5934)).toBe("5.59%");
    expect(thresholdActual("p95<300ms", 437)).toBe("437 ms");
    expect(thresholdActual("rps>500", 400)).toBe("400/s");
    expect(thresholdActual("p99<1s", null)).toBe("nothing measured");
  });
});

describe("phaseOf", () => {
  it("names the ramp, the steady part and the end", () => {
    expect(phaseOf(3, 10, 30)).toBe("Ramping up");
    expect(phaseOf(12, 10, 30)).toBe("Steady");
    expect(phaseOf(29, 10, 30)).toBe("Wrapping up");
    expect(phaseOf(29, 0, null)).toBe("Steady");
  });
});

describe("what a test got back", () => {
  it("sorts the answers into classes and leaves out the empty ones", () => {
    expect(
      answerClasses({ "200": 7000, "503": 337, "429": 87, "301": 2 }, { connect: 3, timeout: 1 }),
    ).toEqual([
      { id: "ok", label: "2xx", count: 7000 },
      { id: "redirect", label: "3xx", count: 2 },
      { id: "client", label: "4xx", count: 87 },
      { id: "server", label: "5xx", count: 337 },
      { id: "none", label: "No answer", count: 4 },
    ]);
    expect(answerClasses({ "200": 5 }, {})).toEqual([{ id: "ok", label: "2xx", count: 5 }]);
    expect(answerClasses({}, {})).toEqual([]);
  });

  it("lists the most frequent status codes", () => {
    expect(topStatuses({ "200": 10, "503": 30, "404": 10 }, 2)).toEqual([
      ["503", 30],
      ["200", 10],
    ]);
  });

  it("writes sizes for people", () => {
    expect(dataSize(812)).toBe("812 B");
    expect(dataSize(1536)).toBe("1.5 KB");
    expect(dataSize(1024 * 1024 * 40)).toBe("40 MB");
  });

  it("tells whether the users changed", () => {
    const at = (vus: number) => ({ vus }) as LoadPoint;
    expect(usersVary([at(5), at(10)])).toBe(true);
    expect(usersVary([at(10), at(10)])).toBe(false);
    expect(usersVary([])).toBe(false);
  });
});
