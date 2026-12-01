// The client for getman's local API. Every call carries the token the
// terminal printed; the server refuses calls without it.

import type {
  Auth,
  Cookie,
  DynamicVar,
  EnvironmentFiles,
  EnvironmentSummary,
  Example,
  Execution,
  Folder,
  GraphqlSchemaAnswer,
  HeaderPreset,
  HistoryDetail,
  GrpcEvent,
  GrpcService,
  HistoryEntry,
  Exported,
  FilesImport,
  ImportReport,
  Language,
  LoadEvent,
  LoadListing,
  LoadPlan,
  LoadProfile,
  LoadProfileSummary,
  LoadReport,
  RunAbout,
  LocalState,
  MockServer,
  Node,
  Outgoing,
  Payload,
  ReportFormat,
  Request,
  ResolvedVar,
  RunEvent,
  RunListing,
  StackAnswer,
  StackContainer,
  StackEvent,
  StackSettings,
  StoredLoad,
  StoredRun,
  Token,
  TrashItem,
  Authorization,
  WorkspaceInfo,
} from "./types";
import type { ImportFile } from "./importing";
import type { Outbound } from "./realtime";

const TOKEN_KEY = "getman.token";

/** Takes the token from `#token=...` in the address, once, and keeps it. */
export function adoptToken(): void {
  const hash = new URLSearchParams(location.hash.slice(1));
  const token = hash.get("token");
  if (token) {
    try {
      localStorage.setItem(TOKEN_KEY, token);
    } catch {
      memoryToken = token;
    }
    history.replaceState(null, "", location.pathname + location.search);
  }
}

let memoryToken = "";

function token(): string {
  try {
    return localStorage.getItem(TOKEN_KEY) ?? memoryToken;
  } catch {
    return memoryToken;
  }
}

export class ApiError extends Error {
  constructor(
    message: string,
    readonly status: number,
    readonly code?: string,
  ) {
    super(message);
    this.name = "ApiError";
  }
}

/** Called when the server says this page is not signed in. */
let onSignedOut: () => void = () => {};
export function whenSignedOut(handler: () => void): void {
  onSignedOut = handler;
}

async function call<T>(
  method: "GET" | "POST" | "PUT",
  path: string,
  body?: unknown,
  signal?: AbortSignal,
): Promise<T> {
  let response: globalThis.Response;
  try {
    response = await fetch(`/api${path}`, {
      method,
      headers: {
        "x-getman-token": token(),
        ...(body === undefined ? {} : { "content-type": "application/json" }),
      },
      body: body === undefined ? undefined : JSON.stringify(body),
      signal,
    });
  } catch (error) {
    if (signal?.aborted) throw error;
    throw new ApiError(
      "Getman is not answering. Is `getman` still running in your terminal?",
      0,
      "offline",
    );
  }
  const text = await response.text();
  let data: unknown = null;
  try {
    data = text ? JSON.parse(text) : null;
  } catch {
    data = { error: text };
  }
  if (!response.ok) {
    const error = data as { error?: string; code?: string } | null;
    if (response.status === 401 && error?.code === "token") onSignedOut();
    throw new ApiError(error?.error ?? response.statusText, response.status, error?.code);
  }
  return data as T;
}

const post = <T>(path: string, body: unknown = {}) => call<T>("POST", path, body);

export interface SendArgs {
  path?: string | null;
  request: Request;
  environment?: string | null;
  persist?: boolean;
  /** Names the send, so `cancelSend` can stop it. */
  id?: string;
}

/** OAuth 2.0 settings, and where they are, for resolving variables. */
export interface OAuthArgs {
  path?: string | null;
  auth: Auth;
  environment?: string | null;
}

export interface LoadArgs {
  targets: string[];
  environment?: string | null;
  vus: number;
  duration_s?: number | null;
  iterations?: number | null;
  ramp_up_s?: number;
  rate?: number | null;
  cookies?: boolean;
  thresholds?: string[];
  /** How the users change over the test, each as `30s:20`; they replace `duration_s` and `ramp_up_s`. */
  stages?: string[];
  /** Conditions on a second of the test that end it, such as `error_rate>20%`. */
  abort_on?: string[];
  abort_for_s?: number;
  /** Whether to stop when no request has succeeded in the first seconds. */
  fail_fast?: boolean;
  /** Servers beyond this machine the person agreed to test. */
  allow_hosts?: string[];
  /** Samples the stack's containers while the test runs. */
  watch_stack?: boolean;
}

export interface RunArgs {
  target: string;
  /** Folders and requests to run in this order, instead of `target`. */
  targets?: string[];
  environment?: string | null;
  iterations?: number | null;
  data?: string | null;
  delay_ms?: number;
  bail?: boolean;
  persist?: boolean;
}

export const api = {
  workspace: () => call<WorkspaceInfo>("GET", "/workspace"),
  tree: () => call<Node[]>("GET", "/tree"),

  readRequest: (path: string) => post<Request>("/request/read", { path }),
  writeRequest: (path: string, request: Request) => post("/request/write", { path, request }),
  createRequest: (folder: string, name: string, request?: Request) =>
    post<{ path: string }>("/request/create", { folder, name, request }),

  readFolder: (path: string) => post<Folder>("/folder/read", { path }),
  writeFolder: (path: string, folder: Folder) => post("/folder/write", { path, folder }),
  createFolder: (parent: string, name: string) =>
    post<{ path: string }>("/folder/create", { parent, name }),

  rename: (path: string, name: string) => post<{ path: string }>("/item/rename", { path, name }),
  move: (path: string, to: string) => post<{ path: string }>("/item/move", { path, to }),
  duplicate: (path: string) => post<{ path: string }>("/item/duplicate", { path }),
  /** Moves the item to the trash. */
  remove: (path: string) => post<TrashItem>("/item/delete", { path }),
  order: (folder: string, order: string[]) => post("/item/order", { folder, order }),

  trash: () => call<TrashItem[]>("GET", "/trash"),
  restore: (id: string) => post<{ path: string }>("/trash/restore", { id }),
  emptyTrash: () => post("/trash/empty"),

  environments: () => call<EnvironmentSummary[]>("GET", "/environments"),
  createEnvironment: (name: string) => post<{ id: string }>("/environment/create", { name }),
  readEnvironment: (id: string) => post<EnvironmentFiles>("/environment/read", { id }),
  writeEnvironment: (id: string, environment: EnvironmentFiles) =>
    post("/environment/write", { id, environment }),
  renameEnvironment: (id: string, name: string) =>
    post<{ id: string }>("/environment/rename", { id, name }),
  deleteEnvironment: (id: string) => post("/environment/delete", { id }),
  duplicateEnvironment: (id: string) => post<{ id: string }>("/environment/duplicate", { id }),
  globals: () => call<LocalState>("GET", "/globals"),
  writeGlobals: (state: LocalState) => call("PUT", "/globals", state),

  send: (args: SendArgs, signal?: AbortSignal) => call<Execution>("POST", "/send", args, signal),
  cancelSend: (id: string) => post("/send/cancel", { id }),
  prepare: (args: SendArgs) => post<{ request: Outgoing; missing: string[] }>("/prepare", args),
  codegen: (
    args: SendArgs & {
      language: string;
      keep_vars?: boolean;
      indent?: "2" | "4" | "tab" | null;
      no_boilerplate?: boolean;
    },
  ) => post<{ code: string; missing: string[] }>("/codegen", args),
  exportItem: (args: {
    kind: "folder" | "environment" | "globals";
    path?: string;
    format?: "postman" | "openapi" | "openapi-yaml";
    secrets?: boolean;
  }) => post<Exported>("/export", args),
  languages: () => call<Language[]>("GET", "/languages"),
  variables: (args: SendArgs) => post<ResolvedVar[]>("/variables", args),
  /** Saves a variable where the matching script call would. */
  setVariable: (args: {
    scope: "environment" | "workspace" | "global";
    name: string;
    value: string;
    environment?: string | null;
  }) => post("/variables/set", args),
  /** Forgets the variables scripts stored for the session. */
  clearSession: () => post("/session/clear", {}),
  dynamic: () => call<DynamicVar[]>("GET", "/dynamic"),
  oauthToken: (args: OAuthArgs) => post<Token>("/oauth2/token", args),
  oauthAuthorize: (args: OAuthArgs) => post<Authorization>("/oauth2/authorize", args),
  oauthWait: (id: string) => post<Token>("/oauth2/wait", { id }),
  oauthCancel: (id: string) => post("/oauth2/cancel", { id }),
  oauthStatus: (args: OAuthArgs) => post<{ token: Token | null }>("/oauth2/status", args),
  oauthClear: (args: OAuthArgs) => post<{ cleared: boolean }>("/oauth2/clear", args),

  importText: (text: string, folder = "", root = false, name = "") =>
    post<ImportReport>("/import", { text, folder, root, name }),
  importFiles: (files: ImportFile[], folder = "", root = false) =>
    post<FilesImport>("/import/files", { files, folder, root }),
  parseCurl: (text: string) => post<Request>("/parse-curl", { text }),

  cookies: () => call<Cookie[]>("GET", "/cookies"),
  /** Adds a cookie, or edits `previous` into it. */
  setCookie: (cookie: Cookie, previous?: Pick<Cookie, "domain" | "path" | "name">) =>
    post("/cookies/set", { cookie, previous }),
  deleteCookie: (cookie: Pick<Cookie, "domain" | "path" | "name">) =>
    post("/cookies/delete", cookie),
  clearCookies: () => post("/cookies/clear"),

  history: () => call<HistoryEntry[]>("GET", "/history"),
  historyEntry: (id: string) => post<HistoryDetail>("/history/read", { id }),
  clearHistory: () => post("/history/clear"),

  headerPresets: () => call<HeaderPreset[]>("GET", "/header-presets"),
  writeHeaderPresets: (presets: HeaderPreset[]) => call("PUT", "/header-presets", presets),

  cancelRun: (id: string) => post("/run/cancel", { id }),

  loadPlan: (args: LoadArgs) => post<LoadPlan>("/load/plan", args),
  /** Runs a load test; its figures arrive each second. Resolves when it ends. */
  loadStart: (args: LoadArgs, onEvent: (event: LoadEvent) => void, onStart: (id: string) => void) =>
    streamed("/load", args, onEvent, (headers) => onStart(headers.get("x-load-id") ?? "")),
  /** The test running on the server, which a page can follow. */
  loadRunning: () => call<{ id: string; about: RunAbout } | null>("GET", "/load/running"),
  /** Follows a running test from its start; resolves when it ends. */
  loadAttach: (id: string, onEvent: (event: LoadEvent) => void, onStart: (id: string) => void) =>
    streamed("/load/attach", { id }, onEvent, (headers) => onStart(headers.get("x-load-id") ?? id)),
  /** Sends every request once, as one user, and answers with what came back. */
  loadTry: (args: LoadArgs) => post<LoadReport>("/load/try", args),
  loadCancel: (id: string) => post("/load/cancel", { id }),
  loads: () => call<LoadListing[]>("GET", "/loads"),
  readLoad: (id: string) => post<StoredLoad>("/loads/read", { id }),
  deleteLoad: (id: string) => post("/loads/delete", { id }),
  loadProfiles: () => call<LoadProfileSummary[]>("GET", "/load/profiles"),
  readLoadProfile: (id: string) => post<LoadProfile>("/load/profiles/read", { id }),
  /** Writes a profile to `load-profiles/`; the file is named from `id`, or the profile's name. */
  saveLoadProfile: (profile: LoadProfile, id?: string) =>
    post<{ id: string }>("/load/profiles/save", { id, replace: id !== undefined, profile }),
  deleteLoadProfile: (id: string) => post("/load/profiles/delete", { id }),
  labelLoad: (id: string, label: string) => post("/loads/label", { id, label }),
  baselineLoad: (id: string, baseline: boolean) => post("/loads/baseline", { id, baseline }),

  stackInspect: () => post<StackAnswer>("/stack/inspect"),
  stackSave: (settings: StackSettings) => post<StackAnswer>("/stack/config", settings),
  stackStatus: () => call<{ busy: boolean; containers: StackContainer[] }>("GET", "/stack/status"),
  stackLogs: (service: string) => post<{ text: string }>("/stack/logs", { service }),
  /** Starts the stack; what compose prints arrives as it is printed. */
  stackUp: (fingerprint: string, approve: boolean, onEvent: (event: StackEvent) => void) =>
    streamed("/stack/up", { fingerprint, approve }, onEvent),
  stackDown: (volumes: boolean, onEvent: (event: StackEvent) => void) =>
    streamed("/stack/down", { volumes }, onEvent),

  runs: () => call<RunListing[]>("GET", "/runs"),
  readRun: (id: string) => post<StoredRun>("/runs/read", { id }),
  deleteRun: (id: string) => post("/runs/delete", { id }),

  /** A past run's report as a file, with the name the server suggests. */
  async runReport(id: string, format: ReportFormat): Promise<{ blob: Blob; name: string }> {
    let response: globalThis.Response;
    try {
      response = await fetch("/api/runs/report", {
        method: "POST",
        headers: { "x-getman-token": token(), "content-type": "application/json" },
        body: JSON.stringify({ id, format }),
      });
    } catch {
      throw new ApiError("Getman is not answering.", 0, "offline");
    }
    if (!response.ok) {
      const data = (await response.json().catch(() => ({}))) as { error?: string; code?: string };
      if (response.status === 401 && data.code === "token") onSignedOut();
      throw new ApiError(data.error ?? response.statusText, response.status);
    }
    const disposition = response.headers.get("content-disposition") ?? "";
    const name = /filename="([^"]+)"/.exec(disposition)?.[1] ?? `getman-run.${format}`;
    return { blob: await response.blob(), name };
  },

  examples: (path: string) => post<Example[]>("/examples", { path }),
  saveExample: (path: string, example: Example, body: Payload) =>
    post<Example[]>("/example/save", { path, example, body }),
  exampleBody: (path: string, name: string) =>
    post<{ body: Payload }>("/example/body", { path, name }),
  renameExample: (path: string, from: string, to: string) =>
    post<Example[]>("/example/rename", { path, from, to }),
  deleteExample: (path: string, name: string) => post<Example[]>("/example/delete", { path, name }),

  mocks: () => call<MockServer[]>("GET", "/mocks"),
  startMock: (folder: string, port: number | null = null, delayMs = 0) =>
    post<MockServer>("/mock/start", { folder, port, delay_ms: delayMs }),
  stopMock: (folder: string) => post("/mock/stop", { folder }),

  grpcProtos: () => post<{ files: string[] }>("/grpc/protos"),
  grpcSchema: (args: SendArgs & { refresh?: boolean }) =>
    post<{ services: GrpcService[] }>("/grpc/schema", args),
  grpcCode: (args: SendArgs) => post<{ code: string; missing: string[] }>("/grpc/code", args),
  /** `cached` sends nothing; `fetch` reads the schema if none is kept; `refresh` always reads. */
  graphqlSchema: (args: SendArgs & { mode: "cached" | "fetch" | "refresh" }) =>
    post<GraphqlSchemaAnswer>("/graphql/schema", args),
  grpcSend: (id: string, text: string) => post<{ sent: number }>("/grpc/send", { id, text }),
  grpcEnd: (id: string) => post("/grpc/end", { id }),
  grpcCancel: (id: string) => post("/grpc/cancel", { id }),
  grpcGenerate: (args: SendArgs & { service: string; folder: string }) =>
    post<{ folder: string; requests: number }>("/grpc/generate", args),

  /** Starts a gRPC call; events arrive as they happen. Resolves when it ends. */
  async grpcInvoke(
    args: SendArgs,
    onEvent: (event: GrpcEvent) => void,
    onStart: (id: string) => void,
  ): Promise<void> {
    let response: globalThis.Response;
    try {
      response = await fetch("/api/grpc/invoke", {
        method: "POST",
        headers: { "x-getman-token": token(), "content-type": "application/json" },
        body: JSON.stringify(args),
      });
    } catch {
      throw new ApiError("Getman is not answering.", 0, "offline");
    }
    if (!response.ok || !response.body) {
      const data = (await response.json().catch(() => ({}))) as { error?: string; code?: string };
      if (response.status === 401 && data.code === "token") onSignedOut();
      throw new ApiError(data.error ?? response.statusText, response.status);
    }
    onStart(response.headers.get("x-call-id") ?? "");
    await readLines(response.body, (line) => onEvent(JSON.parse(line) as GrpcEvent));
  },

  /** Starts a run; events arrive as they happen. Resolves when it ends. */
  async run(
    args: RunArgs,
    onEvent: (event: RunEvent) => void,
    onStart: (id: string) => void,
  ): Promise<void> {
    let response: globalThis.Response;
    try {
      response = await fetch("/api/run", {
        method: "POST",
        headers: { "x-getman-token": token(), "content-type": "application/json" },
        body: JSON.stringify(args),
      });
    } catch {
      throw new ApiError("Getman is not answering.", 0, "offline");
    }
    if (!response.ok || !response.body) {
      const data = (await response.json().catch(() => ({}))) as { error?: string; code?: string };
      if (response.status === 401 && data.code === "token") onSignedOut();
      throw new ApiError(data.error ?? response.statusText, response.status);
    }
    onStart(response.headers.get("x-run-id") ?? "");
    const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
    let buffer = "";
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      buffer += value;
      let newline: number;
      while ((newline = buffer.indexOf("\n")) >= 0) {
        const line = buffer.slice(0, newline).trim();
        buffer = buffer.slice(newline + 1);
        if (line) onEvent(JSON.parse(line) as RunEvent);
      }
    }
  },

  realtimeConnect: (args: SendArgs & { page: string }) =>
    post<{ id: string }>("/realtime/connect", args),
  realtimeSend: (id: string, message: Outbound) => post("/realtime/send", { id, message }),
  realtimeClose: (id: string) => post("/realtime/close", { id }),

  /**
   * Opens this page's stream of live connection events. Lines arrive as
   * they happen; the promise settles when the stream ends.
   */
  async realtimeEvents(onLine: (line: Record<string, unknown>) => void): Promise<void> {
    let response: globalThis.Response;
    try {
      response = await fetch("/api/realtime/events", {
        method: "POST",
        headers: { "x-getman-token": token(), "content-type": "application/json" },
        body: "{}",
      });
    } catch {
      throw new ApiError("Getman is not answering.", 0, "offline");
    }
    if (!response.ok || !response.body) {
      const data = (await response.json().catch(() => ({}))) as { error?: string; code?: string };
      if (response.status === 401 && data.code === "token") onSignedOut();
      throw new ApiError(data.error ?? response.statusText, response.status);
    }
    const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
    let buffer = "";
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      buffer += value;
      let newline: number;
      while ((newline = buffer.indexOf("\n")) >= 0) {
        const line = buffer.slice(0, newline).trim();
        buffer = buffer.slice(newline + 1);
        if (line) onLine(JSON.parse(line) as Record<string, unknown>);
      }
    }
  },
};

/** Posts `body` and hands over each JSON line of the answer as it arrives. */
async function streamed<T>(
  path: string,
  body: unknown,
  onEvent: (event: T) => void,
  onHeaders?: (headers: Headers) => void,
): Promise<void> {
  let response: globalThis.Response;
  try {
    response = await fetch(`/api${path}`, {
      method: "POST",
      headers: { "x-getman-token": token(), "content-type": "application/json" },
      body: JSON.stringify(body),
    });
  } catch {
    throw new ApiError("Getman is not answering.", 0, "offline");
  }
  if (!response.ok || !response.body) {
    const data = (await response.json().catch(() => ({}))) as { error?: string; code?: string };
    if (response.status === 401 && data.code === "token") onSignedOut();
    throw new ApiError(data.error ?? response.statusText, response.status);
  }
  onHeaders?.(response.headers);
  await readLines(response.body, (line) => onEvent(JSON.parse(line) as T));
}

/** Reads a stream of JSON lines until it ends. */
async function readLines(
  body: NonNullable<globalThis.Response["body"]>,
  onLine: (line: string) => void,
): Promise<void> {
  const reader = body.pipeThrough(new TextDecoderStream()).getReader();
  let buffer = "";
  for (;;) {
    const { value, done } = await reader.read();
    if (done) break;
    buffer += value;
    let newline: number;
    while ((newline = buffer.indexOf("\n")) >= 0) {
      const line = buffer.slice(0, newline).trim();
      buffer = buffer.slice(newline + 1);
      if (line) onLine(line);
    }
  }
}
