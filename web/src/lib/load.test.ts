import { describe, expect, it } from "vitest";
import {
  answerClasses,
  baselineFor,
  changeOf,
  compareReports,
  dataSize,
  failureKeys,
  formOf,
  kindLabel,
  latency,
  listingSetup,
  loadArgs,
  loadCommand,
  missReason,
  newForm,
  optionsSummary,
  perSecond,
  phaseOf,
  profileOf,
  readStages,
  serviceUse,
  setupNotes,
  stageAt,
  stageLine,
  stagePreset,
  shownServices,
  toggleService,
  thresholdActual,
  thresholds,
  topStatuses,
  usersVary,
} from "./load";
import type { LoadListing, LoadPoint, LoadReport, LoadShape } from "./types";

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

describe("comparing tests", () => {
  const MINUS = "\u2212";

  it("says what a change means, and ignores a small one", () => {
    expect(changeOf(100, 112, "lower")).toEqual({ text: "+12%", verdict: "worse" });
    expect(changeOf(100, 80, "lower")).toEqual({ text: `${MINUS}20%`, verdict: "better" });
    expect(changeOf(100, 120, "higher")).toEqual({ text: "+20%", verdict: "better" });
    expect(changeOf(100, 103, "lower")).toEqual({ text: "+3%", verdict: "same" });
    expect(changeOf(100, 100, "lower")).toEqual({ text: "no change", verdict: "same" });
    expect(changeOf(10, 30, null)).toEqual({ text: "+200%", verdict: "same" });
    expect(changeOf(0, 5, "lower")).toEqual({ text: "new", verdict: "worse" });
    // A share is compared in points.
    expect(changeOf(1, 5.5, "lower", "points")).toEqual({ text: "+4.5 pt", verdict: "worse" });
    expect(changeOf(2, 2.2, "lower", "points").verdict).toBe("same");
  });

  const report = (rps: number, p95: number, error_rate: number, vus = 10) =>
    ({
      shape: { vus, duration_s: 30, ramp_up_s: 0, rate: null, stages: [], cookies: true },
      total: {
        rps,
        error_rate,
        requests: 100,
        latency: { p50: 10, p90: 20, p95, p99: 90, max: 200, mean: 15 },
      },
    }) as unknown as LoadReport;

  it("lays two reports side by side", () => {
    const rows = compareReports(report(100, 200, 1), report(120, 300, 1));
    const by = Object.fromEntries(rows.map((r) => [r.name, r]));
    expect(by.Throughput).toMatchObject({ from: "100/s", to: "120/s" });
    expect(by.Throughput!.change.verdict).toBe("better");
    expect(by.p95).toMatchObject({ from: "200 ms", to: "300 ms" });
    expect(by.p95!.change).toEqual({ text: "+50%", verdict: "worse" });
    expect(by.Failed!.change.verdict).toBe("same");
  });

  it("names what was set up differently", () => {
    const a = report(1, 1, 0).shape as LoadShape;
    const b = { ...a, vus: 50, rate: 200 } as LoadShape;
    expect(setupNotes(a, a)).toEqual([]);
    expect(setupNotes(a, b)).toEqual(["users 10 → 50", "rate none → 200/s"]);
  });

  const past = (extra: Partial<LoadListing>): LoadListing =>
    ({
      id: "x",
      about: { workspace: "w", targets: ["shop"], environment: null, started: 1 },
      vus: 40,
      duration_s: 20,
      ramp_up_s: 6,
      rate: null,
      stages: 0,
      passed: true,
      stopped: null,
      misses: [],
      baseline: false,
      label: "",
      ...extra,
    }) as LoadListing;

  it("sums up a kept test and why it failed", () => {
    expect(listingSetup(past({}))).toBe("40 users · 20 s · ramp-up 6 s");
    expect(missReason(past({}))).toBeNull();
    expect(missReason(past({ passed: false, stopped: "cancelled" }))).toBe("Stopped: cancelled");
    expect(
      missReason(
        past({
          passed: false,
          misses: [
            { threshold: "error_rate<1%", actual: 5.6, passed: false },
            { threshold: "p95<300ms", actual: 400, passed: false },
          ],
        }),
      ),
    ).toBe("error_rate<1% was 5.6% and 1 more");
    expect(missReason(past({ passed: false }))).toBe("A request failed");
  });

  it("finds the baseline of the same requests and environment", () => {
    const list = [
      past({ id: "a", baseline: true }),
      past({ id: "b", baseline: true, about: { ...past({}).about, targets: ["cart"] } }),
      past({ id: "c", baseline: true, about: { ...past({}).about, environment: "staging" } }),
    ];
    expect(baselineFor(list, ["shop"], null)?.id).toBe("a");
    expect(baselineFor(list, ["cart"], null)?.id).toBe("b");
    expect(baselineFor(list, ["shop"], "staging")?.id).toBe("c");
    expect(baselineFor(list, ["shop"], null, "a")).toBeNull();
    expect(baselineFor(list, ["nope"], null)).toBeNull();
  });
});

describe("stages", () => {
  const rows = (...pairs: [string, string][]) =>
    pairs.map(([duration, users]) => ({ duration, users }));

  it("reads the stages as typed", () => {
    expect(readStages(rows(["10", "20"], ["30", "100"], ["5", "0"]))).toEqual({
      stages: ["10s:20", "30s:100", "5s:0"],
      peak: 100,
      total: 45,
    });
    for (const bad of [
      rows(["0", "5"]),
      rows(["", "5"]),
      rows(["10", "2.5"]),
      rows(["10", "-1"]),
      rows(["10", "3000"]),
      rows(["10", "0"]),
      rows(["4000", "5"]),
    ]) {
      expect(readStages(bad), JSON.stringify(bad)).toHaveProperty("error");
    }
  });

  it("describes a test with stages instead of users and duration", () => {
    const staged = { ...form(), stages: rows(["10", "20"], ["30", "100"]), rate: "5" };
    expect(loadArgs(staged, ["shop"])).toMatchObject({
      args: { vus: 100, duration_s: 40, ramp_up_s: 0, rate: null, stages: ["10s:20", "30s:100"] },
    });
    expect(loadArgs({ ...staged, stages: rows(["0", "1"]) }, [])).toHaveProperty("error");
    const command = loadCommand(staged, ["shop"]);
    expect(command).toContain("--stage 10s:20 --stage 30s:100");
    expect(command).not.toContain("--vus");
    expect(command).not.toContain("--rate");
    expect(optionsSummary(staged)).toContain("2 stages");
  });

  it("finds the stage a second falls in", () => {
    const stages = ["10s:20", "30s:100", "5s:0"];
    expect(stageAt(0, stages)).toEqual({ index: 0 });
    expect(stageAt(10, stages)).toEqual({ index: 1 });
    expect(stageAt(44, stages)).toEqual({ index: 2 });
    expect(stageAt(45, stages)).toBeNull();
    expect(phaseOf(15, 0, 45, stages)).toBe("Stage 2 of 3");
    expect(phaseOf(50, 0, 45, stages)).toBe("Finishing");
  });

  it("draws where the users go", () => {
    expect(stageLine(rows(["10", "20"], ["30", "100"], ["x", "1"]))).toEqual([
      [0, 0],
      [10, 20],
      [40, 100],
    ]);
  });

  it("offers ways to probe a limit, scaled to the users asked for", () => {
    const step = stagePreset("step", 100);
    expect(step.map((r) => r.users)).toEqual(["25", "25", "50", "50", "75", "75", "100", "100"]);
    expect(readStages(step)).toMatchObject({ peak: 100 });
    expect(stagePreset("spike", 50).at(2)).toEqual({ duration: "5", users: "50" });
    expect(stagePreset("ramp", 10).at(-1)).toEqual({ duration: "10", users: "0" });
    expect(stagePreset("step", 2)[0]?.users).toBe("1");
  });
});

describe("load profiles", () => {
  it("keeps what the form says, and only that", () => {
    const steady = profileOf({ ...form(), rampUp: "0", p95: "" }, ["checkout"], "Checkout");
    expect(steady).toEqual({
      profile: {
        name: "Checkout",
        targets: ["checkout"],
        environment: "local",
        vus: 50,
        duration: "60s",
        thresholds: ["error_rate<1%"],
      },
    });
    const staged = profileOf(
      {
        ...form(),
        failFast: false,
        cookies: false,
        abortErrors: "20",
        stages: [
          { duration: "10", users: "5" },
          { duration: "20", users: "50" },
        ],
      },
      [],
      "Climb",
    );
    expect(staged).toMatchObject({
      profile: {
        stages: ["10s:5", "20s:50"],
        cookies: false,
        fail_fast: false,
        abort_on: ["error_rate>20%"],
      },
    });
    expect("profile" in staged && staged.profile.vus).toBeUndefined();
    expect(profileOf({ ...form(), vus: "0" }, [], "x")).toHaveProperty("error");
  });

  it("reads a profile back into the form", () => {
    const back = formOf({
      environment: "staging",
      vus: 40,
      duration: "2m",
      ramp_up: "10s",
      rate: 200,
      thresholds: ["p95<300ms", "error_rate<2%", "rps>100"],
      abort_on: ["error_rate>20%"],
      fail_fast: false,
    });
    expect(back.notes).toEqual([]);
    expect(back.form).toMatchObject({
      environment: "staging",
      vus: "40",
      duration: "120",
      rampUp: "10",
      rate: "200",
      p95: "300",
      errors: "2",
      more: "rps>100",
      abortErrors: "20",
      failFast: false,
      cookies: true,
      stages: [],
    });
  });

  it("round trips, with no thresholds meaning none", () => {
    const original = { ...form(), errors: "", p95: "", stages: [] };
    const made = profileOf(original, [], "Round");
    expect("profile" in made).toBe(true);
    if (!("profile" in made)) return;
    const back = formOf(made.profile).form;
    expect(back).toMatchObject({ vus: "50", duration: "60", errors: "", p95: "", more: "" });
    expect(loadArgs({ ...newForm("local"), ...back } as ReturnType<typeof form>, [])).toMatchObject(
      {
        args: { thresholds: [], vus: 50, duration_s: 60 },
      },
    );
  });

  it("says what the view cannot do with a profile", () => {
    const { notes } = formOf({
      stages: ["10s:5"],
      abort_on: ["p95>2000ms"],
      abort_for: "10s",
    });
    expect(notes).toHaveLength(2);
    expect(notes[0]).toContain("p95>2000ms");
    expect(formOf({ iterations: 100 }).notes[0]).toContain("command line");
  });
});
