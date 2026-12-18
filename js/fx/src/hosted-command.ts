/** Shared subprocess and reply framing for the hosted engine bindings. */
import { lstat, mkdir, realpath } from "node:fs/promises";
import { isAbsolute, relative, resolve, sep } from "node:path";
import type { Environment } from "./binary.js";
import { call, type Exit } from "./engine.js";
import { FxError } from "./errors.js";
import { encodeMessage, isPlainObject, parseMessage } from "./protocol.js";

const MAX_MESSAGE = 32 * 1024;
const MAX_ROUTE_LIST_REPLY = 1024 * 1024;
const REQUEST_ID = /^[0-9a-f]{32}$/;
const AUTHORITY = /^[A-Za-z0-9_-]{1,128}$/;
export const INVOCATION_ID = /^[0-9a-f]{16}$/;

export interface HostedEnvironmentOptions {
  readonly GRIDA_FX_BIN?: string | undefined;
  readonly GRIDA_FX_NETWORK?: "on" | "off" | undefined;
}

/** The invocation the engine durably accepted before dispatch. */
export interface HostedCallAcceptance {
  readonly requestId: string;
  readonly invocationId: string;
  readonly attempt: number;
  /** Absolute local path of the original run. */
  readonly run: string;
}

/** The stable FX refusal or failure code and a credential-free explanation. */
export interface HostedCallFailure {
  readonly code: string;
  readonly message: string;
  readonly diagnostic?: {
    readonly source: "engine";
    readonly phase: "validate";
    readonly code: string;
    readonly field: string;
  };
}

export function hostedEnvironment(env: HostedEnvironmentOptions | undefined): Environment {
  return {
    PATH: process.env.PATH,
    TMPDIR: process.env.TMPDIR,
    GRIDA_FX_BIN: env && Object.hasOwn(env, "GRIDA_FX_BIN")
      ? env.GRIDA_FX_BIN : process.env.GRIDA_FX_BIN,
    GRIDA_FX_NETWORK: env && Object.hasOwn(env, "GRIDA_FX_NETWORK")
      ? env.GRIDA_FX_NETWORK : process.env.GRIDA_FX_NETWORK,
  };
}

export function validateHostScope(directory: string, authority: string): void {
  if (typeof directory !== "string" || directory === "") {
    throw new TypeError("directory is a private directory for the call records");
  }
  if (typeof authority !== "string" || !AUTHORITY.test(authority)) {
    throw new TypeError("authority is a nonsecret funding identifier of 1 to 128 letters, digits, hyphens or underscores");
  }
}

interface ReplyOptions {
  readonly version: 1 | 2;
  readonly kind: string;
  readonly id?: string | undefined;
  readonly capability?: string | undefined;
  readonly route?: string | undefined;
  readonly signal?: AbortSignal | undefined;
  readonly onAccepted?: ((receipt: HostedCallAcceptance) => void | Promise<void>) | undefined;
}

export async function hostedCommand(
  input: Readonly<Record<string, unknown>>, directory: string, env: Environment, options: ReplyOptions,
): Promise<{ readonly done: Exit; finish(): Promise<Record<string, unknown>> }> {
  const message = encodeMessage(input);
  if (message.length > MAX_MESSAGE) throw new TypeError("the hosted call request exceeds 32 KiB");
  // Route descriptors add declared and inherited facts to each binding in the bounded request.
  const maxReplyBytes = options.kind === "list" ? MAX_ROUTE_LIST_REPLY : MAX_MESSAGE;
  const output = new HostedOutput(directory, options, maxReplyBytes);
  const done = await call(
    ["call-host"], { cwd: directory, env, ...(options.signal === undefined ? {} : { signal: options.signal }) },
    message.toString("utf8"),
    {
      maxBytes: maxReplyBytes, ownsRun: options.kind === "start" || options.kind === "collect",
      isolatedEnvironment: true, onStdout: (chunk) => output.push(chunk),
    },
  );
  // A caller closes its adapter sockets before waiting for acceptance observers.
  return { done, finish: () => output.finish(done) };
}

export async function privateDirectory(given: string): Promise<string> {
  await mkdir(given, { recursive: true, mode: 0o700 });
  const info = await lstat(given);
  if (!info.isDirectory() || (info.mode & 0o077) !== 0 ||
      (process.getuid !== undefined && info.uid !== process.getuid())) {
    throw new FxError("FX hosted calls need a private directory owned by the application");
  }
  return realpath(given);
}

export function requestId(id: string): void {
  if (typeof id !== "string" || !REQUEST_ID.test(id)) {
    throw new TypeError("requestId is 32 lowercase hexadecimal characters");
  }
}

const EXIT_CODES: Readonly<Record<string, number>> = {
  ok: 0, refused: 1, failed: 1, uncertain: 1, error: 2, cancelled: 130,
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
    readonly directory: string,
    readonly options: ReplyOptions,
    readonly maxReplyBytes: number,
  ) {}

  push(chunk: Buffer): void {
    this.#bytes += chunk.length;
    if (this.#invalid || this.#bytes > this.maxReplyBytes) {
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
    if (value.kind === `fx-host-call-accepted-v${this.options.version}`) {
      if (this.options.kind !== "start" || this.#accepted !== undefined || value.request_id !== this.options.id ||
          typeof value.request_id !== "string" || typeof value.invocation_id !== "string" ||
          !INVOCATION_ID.test(value.invocation_id) || !positiveInt(value.attempt)) {
        throw invalidReply();
      }
      const run = runPath(this.directory, value.request_id, value.run);
      const accepted = Object.freeze({
        requestId: value.request_id, invocationId: value.invocation_id, attempt: value.attempt, run,
      });
      this.#accepted = accepted;
      this.#observer = Promise.resolve().then(() => this.options.onAccepted?.(accepted)).catch((error) => {
        // A UI observer cannot end work after the engine has accepted it.
        this.#observerFailed = true;
        this.#observerError = error;
      });
      return;
    }
    if (value.kind !== `fx-host-call-result-v${this.options.version}` || typeof value.status !== "string" ||
        (this.options.version === 1 && value.capability !== this.options.capability)) {
      throw invalidReply();
    }
    this.#reply = value;
  }

  async finish(done: Exit): Promise<Record<string, unknown>> {
    const reply = this.#reply;
    if (this.#invalid || this.#pending.length !== 0 || reply === undefined ||
        done.status !== exitCode(reply.status as string, this.options.version)) {
      throw invalidReply(done);
    }
    if (reply.status === "error") {
      throw new FxError(callFailure(reply.error).message, { exitCode: done.status, args: done.args });
    }
    if (reply.request_id !== (this.options.id ?? null)) throw invalidReply(done);
    if ((this.options.route !== undefined && reply.route !== null && reply.route !== this.options.route) ||
        (this.options.capability !== undefined && reply.capability !== null &&
          reply.capability !== this.options.capability)) throw invalidReply(done);
    const accepted = this.#accepted;
    if (accepted !== undefined &&
        (reply.invocation_id !== accepted.invocationId || reply.attempt !== accepted.attempt ||
          runPath(this.directory, accepted.requestId, reply.run) !== accepted.run)) throw invalidReply(done);
    await this.#observer;
    if (this.#observerFailed) throw this.#observerError;
    return reply;
  }
}

function exitCode(status: string, version: 1 | 2): number | undefined {
  if (Object.hasOwn(EXIT_CODES, status)) return EXIT_CODES[status];
  if ((version === 1 && status === "planned") || (version === 2 && status === "estimated")) return 0;
  if (version === 2 && (status === "pending" || status === "recoverable")) return 1;
  return undefined;
}

export function callFailure(value: unknown): HostedCallFailure {
  if (!isPlainObject(value) || typeof value.code !== "string" || value.code === "" ||
      typeof value.message !== "string" || value.message === "") throw invalidReply();
  const diagnostic = value.diagnostic;
  if (isPlainObject(diagnostic) && diagnostic.source === "engine" && diagnostic.phase === "validate" &&
      typeof diagnostic.code === "string" && typeof diagnostic.field === "string") {
    return {
      code: value.code, message: value.message,
      diagnostic: { source: "engine", phase: "validate", code: diagnostic.code, field: diagnostic.field },
    };
  }
  return { code: value.code, message: value.message };
}

export function nullableText(value: unknown, pattern?: RegExp): string | null {
  if (value === null) return null;
  if (typeof value !== "string" || value === "" || (pattern !== undefined && !pattern.test(value))) throw invalidReply();
  return value;
}

export function isMoney(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value) && value >= 0;
}

export function nullableMoney(value: unknown): number | null {
  if (value === null || isMoney(value)) return value;
  throw invalidReply();
}

export function positiveInt(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value > 0;
}

export function localPath(directory: string, value: unknown): string {
  if (typeof value !== "string" || isAbsolute(value) || value.includes("\0")) throw invalidReply();
  const path = resolve(directory, value);
  const rel = relative(directory, path);
  if (rel === "" || rel === ".." || rel.startsWith(".." + sep) || isAbsolute(rel)) throw invalidReply();
  return path;
}

export function runPath(directory: string, id: string, value: unknown): string {
  const path = localPath(directory, value);
  if (path !== resolve(directory, ".fx", "host-calls", id, "run")) throw invalidReply();
  return path;
}

export function invalidReply(done?: Exit): FxError {
  return new FxError("this FX engine did not return a valid hosted-call response", {
    ...(done === undefined ? {} : { exitCode: done.status, signal: done.signal, args: done.args }),
  });
}
