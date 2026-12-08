/** One-shot calls for applications. The engine owns plans, decisions about spending and run records. */
import { lstat, mkdir, realpath } from "node:fs/promises";
import { isAbsolute, relative, resolve, sep } from "node:path";
import type { AdapterRoute, SendOutcome } from "./adapter.js";
import type { Environment } from "./binary.js";
import { call, type Exit } from "./engine.js";
import { FxError } from "./errors.js";
import { openHostedAdapter } from "./hosted-adapter.js";
import { encodeMessage, isPlainObject, parseMessage } from "./protocol.js";
import { amountText } from "./request.js";

const MAX_MESSAGE = 32 * 1024;
const REQUEST_ID = /^[0-9a-f]{32}$/;
const AUTHORITY = /^[A-Za-z0-9_-]{1,128}$/;
const SHA256 = /^[0-9a-f]{64}$/;
const INVOCATION_ID = /^[0-9a-f]{16}$/;
// Rust trims Unicode White_Space and uses an ASCII case-insensitive comparison.
const NETWORK_OFF = /^\p{White_Space}*[Oo][Ff][Ff]\p{White_Space}*$/u;
const CALL_RESULT = "fx-host-call-result-v1";
const CALL_ACCEPTED = "fx-host-call-accepted-v1";
const PROVIDER_KEYS: Readonly<Record<HostedCallCredentials["provider"], string>> = Object.freeze({
  openai: "OPENAI_API_KEY",
  openrouter: "OPENROUTER_API_KEY",
  gg: "GG_API_KEY",
  fal: "FAL_KEY",
});

/** One text-to-image request. A route is a qualified FX selector. */
export interface HostedImageCall {
  readonly route: `${string}@${string}`;
  readonly prompt: string;
  readonly background?: "auto" | "opaque" | "transparent";
  readonly size?: string;
}

/** The canonical request given to an application-owned adapter. */
export interface HostedImageRequest {
  readonly capability: "image.generate";
  readonly route: AdapterRoute;
  readonly request: Readonly<Omit<HostedImageCall, "route">>;
  /** Stable FX identity of this provider call. */
  readonly key: string;
  readonly attempt: number;
  /** The application must use offline answers when the engine's network is off. */
  readonly networkAllowed: boolean;
  readonly signal: AbortSignal;
}

/** A price interval in US dollars. */
export interface HostedCallForecast {
  readonly lowUsd: number;
  readonly highUsd: number;
}

/** Capabilities an application-owned image route may declare. */
export type HostedImageFeature = "exact_size" | "alpha" | "opaque_background";

/** A provider connection owned by the embedding application. */
export interface HostedImageAdapter {
  readonly version: number;
  readonly forecast: HostedCallForecast;
  readonly features?: readonly HostedImageFeature[];
  /** Verifies setup without generating an image. The signal ends with the adapter session. */
  readonly check?: (signal: AbortSignal) => boolean | Promise<boolean>;
  /** Performs one provider exchange. Return only credential-free evidence. */
  readonly send: (call: HostedImageRequest) => SendOutcome | Promise<SendOutcome>;
}

/** A credential for exactly one built-in provider. */
export interface HostedCallCredentials {
  readonly provider: "openai" | "openrouter" | "gg" | "fal";
  readonly apiKey: string;
}

/** One private directory and a stable, nonsecret funding authority. */
export type HostedCallsOptions = {
  readonly directory: string;
  readonly authority: string;
  readonly env?: {
    readonly GRIDA_FX_BIN?: string | undefined;
    readonly GRIDA_FX_NETWORK?: "on" | "off" | undefined;
  };
} & (
  | { readonly credentials?: HostedCallCredentials; readonly adapter?: never }
  | { readonly adapter: HostedImageAdapter; readonly credentials?: never }
);

/** A plan returned by prepare. Pass this value back to the client that prepared it. */
export interface HostedCallPlan {
  readonly status: "planned";
  readonly route: string;
  readonly planId: string;
  readonly forecast: HostedCallForecast;
  readonly setup: "configured" | "verified";
}

/** The stable FX refusal or failure code and a credential-free explanation. */
export interface HostedCallFailure {
  readonly code: string;
  readonly message: string;
}

/** Preparation could not admit the call. A price can still be available. */
export interface HostedCallRefusal {
  readonly status: "refused";
  readonly route: string | null;
  readonly planId: string | null;
  readonly forecast: HostedCallForecast | null;
  readonly setup: "required" | null;
  readonly error: HostedCallFailure;
}

/** The invocation the engine durably accepted before dispatch. */
export interface HostedCallAcceptance {
  readonly requestId: string;
  readonly invocationId: string;
  readonly attempt: number;
  /** Absolute local path of the original run. */
  readonly run: string;
}

/** Approval recorded by the application before starting a call. */
export interface HostedCallStartOptions {
  /** The application's stable ID for this approval, as 32 lowercase hexadecimal characters. */
  readonly requestId: string;
  readonly maxUsd: number | string;
  /** A failed observer rejects `start` after process cleanup. FX still completes the accepted call. */
  readonly onAccepted?: (receipt: HostedCallAcceptance) => void | Promise<void>;
  readonly signal?: AbortSignal;
}

interface CallObservation {
  readonly requestId: string;
  readonly invocationId: string | null;
  readonly attempt: number | null;
  readonly run: string | null;
  readonly route: string | null;
  readonly chargedUsd: number | null;
  readonly ceilingUsd: number | null;
}

/** The outcome of starting or looking up an approved one-shot operation. */
export type HostedCallResult = CallObservation & (
  | {
    readonly status: "ok";
    readonly run: string;
    readonly invocationId: string;
    readonly attempt: number;
    readonly route: string;
    readonly ceilingUsd: number;
    /** Absolute local path of the artifact verified by FX. */
    readonly artifact: string;
    readonly error: null;
  }
  | { readonly status: "cancelled"; readonly artifact: null; readonly error: null }
  | {
    readonly status: "refused" | "failed" | "uncertain";
    readonly artifact: null;
    readonly error: HostedCallFailure;
  }
);

interface PreparedRequest {
  readonly route: string;
  readonly call: Readonly<Record<string, unknown>>;
}

type Operation = "prepare" | "start" | "status";

/** Drive a pinned FX engine from a Node application, within one funding authority. */
export class HostedCalls {
  readonly #directory: string;
  readonly #authority: string;
  readonly #env: Environment;
  readonly #credentials: HostedCallCredentials | undefined;
  readonly #adapter: HostedImageAdapter | undefined;
  readonly #prepared = new WeakMap<HostedCallPlan, PreparedRequest>();

  constructor(options: HostedCallsOptions) {
    const { directory, authority, credentials, adapter, env } = options;
    if (typeof directory !== "string" || directory === "") {
      throw new TypeError("directory is a private directory for the call records");
    }
    if (typeof authority !== "string" || !AUTHORITY.test(authority)) {
      throw new TypeError("authority is a nonsecret funding identifier of 1 to 128 letters, digits, hyphens or underscores");
    }
    if (credentials !== undefined) {
      const { provider, apiKey } = credentials;
      const key = typeof apiKey === "string" ? apiKey.trim() : "";
      if (adapter !== undefined || !Object.hasOwn(PROVIDER_KEYS, provider) ||
          !/^[\x21-\x7e]{1,4096}$/.test(key)) {
        throw new TypeError("credentials supply an API key for one built-in FX provider");
      }
      this.#credentials = { provider, apiKey: key };
    }
    if (adapter !== undefined) {
      const { version, forecast, check, send, features } = adapter;
      const { lowUsd, highUsd } = forecast ?? {};
      const declaredFeatures = Array.isArray(features) ? Array.from(features) : undefined;
      if (!Number.isSafeInteger(version) || version < 0 || typeof send !== "function" ||
          (check !== undefined && typeof check !== "function") ||
          (features !== undefined && (declaredFeatures === undefined || !declaredFeatures.every(
            (feature) => feature === "exact_size" || feature === "alpha" || feature === "opaque_background",
          ))) ||
          !isMoney(lowUsd) || !isMoney(highUsd) || lowUsd > highUsd) {
        throw new TypeError("adapter supplies a version, a price interval, a send function and any supported image features");
      }
      this.#adapter = {
        version,
        forecast: { lowUsd, highUsd },
        send: send.bind(adapter),
        ...(declaredFeatures === undefined ? {} : { features: declaredFeatures }),
        ...(check === undefined ? {} : { check: check.bind(adapter) }),
      };
    }
    this.#directory = resolve(directory);
    this.#authority = authority;
    this.#env = {
      PATH: process.env.PATH,
      TMPDIR: process.env.TMPDIR,
      GRIDA_FX_BIN: env && Object.hasOwn(env, "GRIDA_FX_BIN")
        ? env.GRIDA_FX_BIN : process.env.GRIDA_FX_BIN,
      GRIDA_FX_NETWORK: env && Object.hasOwn(env, "GRIDA_FX_NETWORK")
        ? env.GRIDA_FX_NETWORK : process.env.GRIDA_FX_NETWORK,
    };
  }

  async prepare(
    image: HostedImageCall,
    { signal }: { readonly signal?: AbortSignal } = {},
  ): Promise<HostedCallPlan | HostedCallRefusal> {
    const prepared = this.#image(image);
    const { reply, done } = await this.#execute("prepare", signal, prepared);
    const route = nullableText(reply.route);
    const planId = nullableText(reply.plan_id, SHA256);
    const forecast = callForecast(reply.forecast);
    if (reply.status === "planned" && route !== null && planId !== null && forecast !== null &&
        (reply.setup === "verified" || reply.setup === "configured") && reply.error === null) {
      const plan = Object.freeze({ status: reply.status, route, planId, forecast, setup: reply.setup });
      this.#prepared.set(plan, prepared);
      return plan;
    }
    if (reply.status === "refused" && (reply.setup === "required" || reply.setup === null)) {
      return { status: "refused", route, planId, forecast, setup: reply.setup, error: callFailure(reply.error) };
    }
    throw invalidReply(done);
  }

  async start(plan: HostedCallPlan, options: HostedCallStartOptions): Promise<HostedCallResult> {
    const prepared = this.#prepared.get(plan);
    if (prepared === undefined) throw new TypeError("start needs a plan from this client's prepare call");
    const { requestId: id, maxUsd, onAccepted, signal } = options;
    requestId(id);
    if (onAccepted !== undefined && typeof onAccepted !== "function") {
      throw new TypeError("onAccepted is a function");
    }
    const { reply, done, directory } = await this.#execute(
      "start", signal, prepared,
      {
        request_id: id,
        plan_id: plan.planId,
        max_usd: amountText("maxUsd", maxUsd),
      },
      onAccepted,
    );
    return callResult(reply, done, directory, id);
  }

  async status(
    id: string,
    { signal }: { readonly signal?: AbortSignal } = {},
  ): Promise<HostedCallResult> {
    requestId(id);
    const { reply, done, directory } = await this.#execute("status", signal, undefined, { request_id: id });
    return callResult(reply, done, directory, id);
  }

  #image(image: HostedImageCall): PreparedRequest {
    const { route, prompt, background, size } = image;
    if (typeof route !== "string" || !/^[A-Za-z0-9._/:-]+@[A-Za-z0-9._-]+$/.test(route)) {
      throw new TypeError("route is a qualified FX selector (model@provider)");
    }
    if (this.#credentials !== undefined && route.slice(route.lastIndexOf("@") + 1) !== this.#credentials.provider) {
      throw new TypeError("the route must name the provider of the supplied credentials");
    }
    if (typeof prompt !== "string" || prompt.trim() === "" || Buffer.byteLength(prompt) > 8192) {
      throw new TypeError("prompt is nonblank text of at most 8 KiB");
    }
    const adapter = this.#adapter;
    const call = {
      prompt,
      ...(background === undefined ? {} : { background }),
      ...(size === undefined ? {} : { size }),
      ...(adapter === undefined ? { route } : {
        route: {
          capability: "image.generate",
          route,
          price: { low_usd: adapter.forecast.lowUsd, high_usd: adapter.forecast.highUsd },
          ...(adapter.features === undefined ? {} : { features: adapter.features }),
        },
        adapter_version: adapter.version,
      }),
    };
    return { route, call };
  }

  async #execute(
    kind: Operation,
    signal: AbortSignal | undefined,
    prepared?: PreparedRequest,
    approval: Readonly<Record<string, string>> = {},
    onAccepted?: (receipt: HostedCallAcceptance) => void | Promise<void>,
  ): Promise<{ reply: Record<string, unknown>; done: Exit; directory: string }> {
    signal?.throwIfAborted();
    const directory = await privateDirectory(this.#directory);
    const route = prepared?.route;
    const env: Record<string, string | undefined> = { ...this.#env };
    if (route !== undefined && this.#credentials !== undefined) {
      env[PROVIDER_KEYS[this.#credentials.provider]] = this.#credentials.apiKey;
    }
    const networkAllowed = !NETWORK_OFF.test(env.GRIDA_FX_NETWORK ?? "");
    const hosted = this.#adapter !== undefined && route !== undefined
      ? await openHostedAdapter(this.#adapter, route, kind === "start", networkAllowed)
      : undefined;
    const output = new HostedOutput(kind, directory, approval.request_id, route, onAccepted);
    let done: Exit;
    try {
      const input = encodeMessage({
        kind, authority: this.#authority, ...approval,
        ...(prepared === undefined ? {} : { call: prepared.call }),
        ...(hosted === undefined ? {} : { adapter_socket: hosted.path }),
      });
      if (input.length > MAX_MESSAGE) throw new TypeError("the hosted call request exceeds 32 KiB");
      done = await call(
        ["call-host"], { cwd: directory, env, ...(signal === undefined ? {} : { signal }) },
        input.toString("utf8"),
        {
          maxBytes: MAX_MESSAGE, ownsRun: kind === "start", isolatedEnvironment: true,
          onStdout: (chunk) => output.push(chunk),
        },
      );
    } finally {
      await hosted?.close();
    }
    return { reply: await output.finish(done), done, directory };
  }
}

async function privateDirectory(given: string): Promise<string> {
  await mkdir(given, { recursive: true, mode: 0o700 });
  const info = await lstat(given);
  if (!info.isDirectory() || (info.mode & 0o077) !== 0 ||
      (process.getuid !== undefined && info.uid !== process.getuid())) {
    throw new FxError("FX hosted calls need a private directory owned by the application");
  }
  return realpath(given);
}

function requestId(id: string): void {
  if (typeof id !== "string" || !REQUEST_ID.test(id)) {
    throw new TypeError("requestId is 32 lowercase hexadecimal characters");
  }
}

const EXIT_CODES: Readonly<Record<string, number>> = {
  ok: 0, planned: 0, refused: 1, failed: 1, uncertain: 1, error: 2, cancelled: 130,
};

/** Read acceptance while FX is alive and require a complete final document when it exits. */
class HostedOutput {
  #pending: Buffer = Buffer.alloc(0);
  #bytes = 0;
  #invalid = false;
  #accepted: HostedCallAcceptance | undefined;
  #reply: Record<string, unknown> | undefined;
  #observerFailed = false;
  #observerError: unknown;
  #observer: Promise<void> | undefined;

  constructor(
    readonly operation: Operation,
    readonly directory: string,
    readonly expectedId: string | undefined,
    readonly expectedRoute: string | undefined,
    readonly onAccepted: ((receipt: HostedCallAcceptance) => void | Promise<void>) | undefined,
  ) {}

  push(chunk: Buffer): void {
    this.#bytes += chunk.length;
    if (this.#invalid || this.#bytes > MAX_MESSAGE) {
      this.#invalid = true;
      return;
    }
    this.#pending = Buffer.concat([this.#pending, chunk]);
    try {
      let index: number;
      while ((index = this.#pending.indexOf(0x0a)) >= 0) {
        const line = this.#pending.subarray(0, index);
        this.#pending = this.#pending.subarray(index + 1);
        this.#receive(parseMessage(line));
      }
    } catch {
      this.#invalid = true;
    }
  }

  #receive(value: unknown): void {
    if (!isPlainObject(value) || this.#reply !== undefined) throw invalidReply();
    if (value.kind === CALL_ACCEPTED) {
      if (this.operation !== "start" || this.#accepted !== undefined || value.request_id !== this.expectedId ||
          typeof value.request_id !== "string" || typeof value.invocation_id !== "string" ||
          !INVOCATION_ID.test(value.invocation_id) || !positiveInt(value.attempt)) {
        throw invalidReply();
      }
      const run = runPath(this.directory, value.request_id, value.run);
      const accepted = Object.freeze({
        requestId: value.request_id, invocationId: value.invocation_id, attempt: value.attempt, run,
      });
      this.#accepted = accepted;
      this.#observer = Promise.resolve().then(() => this.onAccepted?.(accepted)).catch((error) => {
        // A UI observer cannot end work after the engine has accepted it.
        this.#observerFailed = true;
        this.#observerError = error;
      });
      return;
    }
    if (value.kind !== CALL_RESULT || value.capability !== "image.generate" ||
        typeof value.status !== "string" || !Object.hasOwn(EXIT_CODES, value.status)) {
      throw invalidReply();
    }
    this.#reply = value;
  }

  async finish(done: Exit): Promise<Record<string, unknown>> {
    const reply = this.#reply;
    if (this.#invalid || this.#pending.length !== 0 || reply === undefined ||
        done.status !== EXIT_CODES[reply.status as string]) {
      throw invalidReply(done);
    }
    if (reply.status === "error") {
      throw new FxError(callFailure(reply.error).message, { exitCode: done.status, args: done.args });
    }
    if (reply.request_id !== (this.expectedId ?? null)) throw invalidReply(done);
    if (this.expectedRoute !== undefined && reply.route !== null && reply.route !== this.expectedRoute) {
      throw invalidReply(done);
    }
    const accepted = this.#accepted;
    if (accepted !== undefined &&
        (reply.invocation_id !== accepted.invocationId || reply.attempt !== accepted.attempt ||
          runPath(this.directory, accepted.requestId, reply.run) !== accepted.run)) throw invalidReply(done);
    await this.#observer;
    if (this.#observerFailed) throw this.#observerError;
    return reply;
  }
}

function callResult(reply: Record<string, unknown>, done: Exit, directory: string, id: string): HostedCallResult {
  const invocationId = nullableText(reply.invocation_id, INVOCATION_ID);
  const attempt = reply.attempt;
  const run = reply.run === null ? null : runPath(directory, id, reply.run);
  if (attempt !== null && !positiveInt(attempt)) throw invalidReply(done);
  if ((run === null || invocationId === null || attempt === null) &&
      (run !== null || invocationId !== null || attempt !== null)) throw invalidReply(done);
  const route = nullableText(reply.route);
  const ceilingUsd = nullableMoney(reply.ceiling_usd);
  const observation = {
    requestId: id, run, invocationId, attempt,
    route,
    chargedUsd: nullableMoney(reply.charged_usd),
    ceilingUsd,
  };
  const status = reply.status;
  if (status === "ok" && run !== null && invocationId !== null && attempt !== null &&
      route !== null && ceilingUsd !== null && reply.error === null) {
    const artifact = localPath(directory, reply.artifact);
    if (!artifact.startsWith(resolve(run, "outputs") + sep)) throw invalidReply(done);
    return { ...observation, status, artifact, run, invocationId, attempt, route, ceilingUsd, error: null };
  }
  if (reply.artifact !== null) throw invalidReply(done);
  if (status === "cancelled" && reply.error === null) {
    return { ...observation, status, artifact: null, error: null };
  }
  if (status === "refused" || status === "failed" || status === "uncertain") {
    return { ...observation, status, artifact: null, error: callFailure(reply.error) };
  }
  throw invalidReply(done);
}

function callForecast(value: unknown): HostedCallForecast | null {
  if (value === null) return null;
  if (isPlainObject(value) && positiveInt(value.unpriced_calls) &&
      value.low_usd === null && value.high_usd === null &&
      isMoney(value.known_low_usd) && isMoney(value.known_high_usd) &&
      value.known_low_usd <= value.known_high_usd) {
    return null;
  }
  if (!isPlainObject(value) || value.unpriced_calls !== 0 ||
      !isMoney(value.low_usd) || !isMoney(value.high_usd) || value.low_usd > value.high_usd) {
    throw invalidReply();
  }
  return Object.freeze({ lowUsd: value.low_usd, highUsd: value.high_usd });
}

function callFailure(value: unknown): HostedCallFailure {
  if (!isPlainObject(value) || typeof value.code !== "string" || value.code === "" ||
      typeof value.message !== "string" || value.message === "") throw invalidReply();
  return { code: value.code, message: value.message };
}

function nullableText(value: unknown, pattern?: RegExp): string | null {
  if (value === null) return null;
  if (typeof value !== "string" || value === "" || (pattern !== undefined && !pattern.test(value))) throw invalidReply();
  return value;
}

function isMoney(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value) && value >= 0;
}

function nullableMoney(value: unknown): number | null {
  if (value === null || isMoney(value)) return value;
  throw invalidReply();
}

function positiveInt(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value > 0;
}

function localPath(directory: string, value: unknown): string {
  if (typeof value !== "string" || isAbsolute(value) || value.includes("\0")) throw invalidReply();
  const path = resolve(directory, value);
  const rel = relative(directory, path);
  if (rel === "" || rel === ".." || rel.startsWith(".." + sep) || isAbsolute(rel)) throw invalidReply();
  return path;
}

function runPath(directory: string, id: string, value: unknown): string {
  const path = localPath(directory, value);
  if (path !== resolve(directory, ".fx", "host-calls", id, "run")) throw invalidReply();
  return path;
}

function invalidReply(done?: Exit): FxError {
  return new FxError("this FX engine did not return a valid hosted-call response", {
    ...(done === undefined ? {} : { exitCode: done.status, signal: done.signal, args: done.args }),
  });
}
