/** Launcher attachment for ordinary CLI commands. */
import { createHash } from "node:crypto";
import { constants } from "node:fs";
import { mkdtemp, open, realpath, rm } from "node:fs/promises";
import { createServer, type Socket } from "node:net";
import { isAbsolute, join, relative, sep } from "node:path";
import {
  AdapterCall, AdapterServer, functionFor,
} from "./adapter.js";
import type { Environment } from "./binary.js";
import { call, failure } from "./engine.js";
import { FxError } from "./errors.js";
import type { BoundRoute, HostedCapabilityForecast, HostedRouteSelector } from "./fx.js";
import { INVOCATION_ID, isMoney, positiveInt, privateDirectory, requestId } from "./hosted-command.js";
import {
  frame, FrameReader, type Id, INTERNAL, INVALID_PARAMS, isPlainObject, METHOD_NOT_FOUND,
  parseMessage, validId,
} from "./protocol.js";
import { amountText } from "./request.js";
import { socketPair, socketRoot } from "./socket.js";
import { ViewerProtocol } from "./viewer-protocol.js";

const HOST = "GRIDA_FX_HOST";
const DIGEST = /^[0-9a-f]{64}$/;
const REQUEST_ID = /^[0-9a-f]{32}$/;
const MAX_FRAME_BYTES = 16 * 1024 * 1024;
const OPERATION_STATUSES = ["pending", "recoverable", "uncertain", "ok", "failed", "cancelled"] as const;

export interface FxHostOperation {
  /** Persist this invocation's operation ID before approving spend. */
  readonly id: string;
  readonly kind: "call" | "workflow";
  readonly planId: string;
  readonly forecast: HostedCapabilityForecast;
  /** The user's or project's ceiling, when present. The host may lower it. */
  readonly ceilingUsd: number | null;
  readonly route?: string;
  readonly capability?: string;
  readonly workflow?: string;
}

export interface FxHostApproval {
  readonly maxUsd: number | string;
}

/** The engine's durable receipt, independent of terminal output. */
export interface FxHostReceipt {
  readonly id: string;
  readonly kind: FxHostOperation["kind"];
  readonly run: string;
  readonly invocationId: string;
  readonly attempt: number;
  readonly planId: string;
  readonly ceilingUsd: number;
}

export interface FxHostOutput {
  /** Named output port, or the name assigned to a member of a collection. */
  readonly name: string;
  readonly reference: Extract<ViewerProtocol.FileTarget, { kind: "artifact" }>;
  /** Verified read-only source in private FX state. */
  readonly localPath: string;
  /** A destination requested with the ordinary CLI arguments, when present. */
  readonly requestedPath?: string;
}

export interface FxHostDelivery {
  readonly id: string;
  readonly outputs: readonly FxHostOutput[];
}

export interface FxHostSessionOptions {
  /** Journal the operation ID before returning an authorization. Return null to decline. */
  readonly authorize: (operation: FxHostOperation) => FxHostApproval | null | Promise<FxHostApproval | null>;
  /** The engine has recorded the receipt before calling this observer. */
  readonly onAccepted?: ((receipt: FxHostReceipt) => void | Promise<void>) | undefined;
  /** Publish verified outputs and return caller-visible paths by output name. */
  readonly deliver?: ((delivery: FxHostDelivery) => Readonly<Record<string, string>> | Promise<Readonly<Record<string, string>>>) | undefined;
}

export type FxHostOperationStatus = (typeof OPERATION_STATUSES)[number];

export interface FxHostOperationResult {
  readonly status: FxHostOperationStatus;
  readonly receipt: FxHostReceipt;
  /** Caller-visible paths returned when delivery succeeds. */
  readonly paths?: Readonly<Record<string, string>>;
}

/** A one-use attachment for a launcher that cannot connect to a filesystem socket. */
export interface FxHostConnection {
  readonly env: { readonly GRIDA_FX_HOST: "fd:3" };
  /** Pass as descriptor 3 in the launched process's stdio array. */
  readonly socket: Socket;
  /** Close the launcher's copy once the launched process has inherited it. */
  close(): void;
}

export interface FxHostSession {
  /** Overlay this on the environment of ordinary launched commands. */
  readonly env: { readonly GRIDA_FX_HOST: string };
  connect(): Promise<FxHostConnection>;
  /** Inspect durable acceptance and outcome by the operation ID saved during authorization. */
  status(id: string): Promise<FxHostOperationResult>;
  /** Continue the original run in recovery-only mode. */
  collect(id: string): Promise<FxHostOperationResult>;
  /** Repeat delivery of the original verified outputs. */
  deliver(id: string): Promise<FxHostOperationResult>;
  close(): Promise<void>;
}

interface Context {
  readonly directory: string;
  readonly authority: string;
  readonly bindings: readonly BoundRoute[];
  readonly defaults: Readonly<Record<string, HostedRouteSelector>> | undefined;
  readonly environment: Environment;
}

export async function openHostSession(context: Context, options: FxHostSessionOptions): Promise<FxHostSession> {
  if (typeof options?.authorize !== "function" ||
      options.onAccepted !== undefined && typeof options.onAccepted !== "function" ||
      options.deliver !== undefined && typeof options.deliver !== "function") {
    throw new TypeError("a host session needs an authorize callback and optional onAccepted and deliver callbacks");
  }
  const directory = await privateDirectory(context.directory);
  const scope = authorityScope(directory, context.authority);
  let root = await realpath(socketRoot());
  if (Buffer.byteLength(join(root, "fx-host-XXXXXX", "s")) > 103) root = await realpath("/tmp");
  const temporary = await mkdtemp(join(root, "fx-host-"));
  const path = join(temporary, "s");
  const env = Object.freeze({ [HOST]: path });
  const connections = new Set<Socket>();
  let closing: Promise<void> | undefined;
  const track = (socket: Socket) => {
    connections.add(socket);
    socket.once("close", () => connections.delete(socket));
  };
  const serve = (socket: Socket) => {
    track(socket);
    servePeer(socket, { ...context, directory }, scope, options);
  };
  const server = createServer((socket) => closing === undefined ? serve(socket) : socket.destroy());
  const close = () => closing ??= (async () => {
    for (const socket of connections) socket.destroy();
    if (server.listening) await new Promise<void>((done) => server.close(() => done()));
    await rm(temporary, { recursive: true, force: true });
  })();
  try {
    await new Promise<void>((resolve, reject) => {
      server.once("error", reject);
      server.listen(path, () => {
        server.removeListener("error", reject);
        resolve();
      });
    });
    server.on("error", () => { void close().catch(() => undefined); });
  } catch (error) {
    await close();
    throw error;
  }

  const engine = { cwd: directory, env: { ...context.environment, ...env } };
  const operation = async (verb: "status" | "deliver", id: string): Promise<FxHostOperationResult> => {
    requestId(id);
    const done = await call(["host-operation", verb, id], engine);
    if (done.status !== 0) throw failure(`host-operation ${verb}`, done);
    const result = parseMessage(Buffer.from(done.stdout));
    if (!isPlainObject(result) || result.kind !== "fx-host-operation-v1") {
      throw new FxError("the engine returned an invalid host operation");
    }
    const status = OPERATION_STATUSES.find((entry) => entry === result.status);
    if (status === undefined) throw new FxError("the engine returned an invalid host operation status");
    const receipt = readReceipt(result.receipt, scope);
    if (receipt.id !== id) throw new FxError("the engine returned a different host operation");
    const paths = result.paths == null ? undefined : readPaths(result.paths);
    return { status, receipt, ...(paths === undefined ? {} : { paths }) };
  };
  return {
    env,
    async connect() {
      if (closing !== undefined) throw new FxError("the host session is closed");
      const { ours, theirs } = await socketPair();
      if (closing !== undefined) {
        ours.destroy();
        theirs.destroy();
        throw new FxError("the host session is closed");
      }
      serve(ours);
      track(theirs);
      theirs.on("error", () => theirs.destroy());
      return { env: { [HOST]: "fd:3" }, socket: theirs, close: () => theirs.destroy() };
    },
    status: (id) => operation("status", id),
    deliver: (id) => operation("deliver", id),
    async collect(id) {
      const current = await operation("status", id);
      if (current.status === "ok") return current;
      const done = await call(["resume", current.receipt.run, "--live", "--recover", "--no-view"], engine);
      if (done.status !== 0) throw failure("resume", done);
      return operation("status", id);
    },
    close,
  };
}

function servePeer(socket: Socket, context: Context, scope: string, options: FxHostSessionOptions): void {
  const frames = new FrameReader(MAX_FRAME_BYTES);
  const adapters = new AdapterServer({ errorText: () => "the application adapter could not answer" });
  let attached = false;
  let requested = false;
  let approval: { operation: FxHostOperation; maxUsd: number } | undefined;
  let receipt: FxHostReceipt | undefined;

  const reply = (id: Id, body: object) => {
    if (!socket.destroyed) socket.write(frame({ jsonrpc: "2.0", id, ...body }));
  };
  const refuse = (id: Id, code: number, message: string) => reply(id, { error: { code, message } });
  const handle = async (id: Id, method: string, params: unknown) => {
    switch (method) {
      case "host.attach":
        if (attached || !isPlainObject(params) || params.version !== 1) throw new TypeError();
        attached = true;
        reply(id, { result: {
          version: 1, directory: context.directory, authority: context.authority,
          bindings: context.bindings.map((binding) => "key" in binding
            ? { capability: binding.capability, route: binding.route, credential: binding.key }
            : { route: binding.route, adapter_version: binding.adapter.version, adapter_kind: binding.kind }),
          defaults: context.defaults,
        } });
        return;
      case "host.authorize": {
        if (requested || receipt !== undefined) throw new TypeError();
        const operation = readOperation(params);
        requested = true;
        const decision = await options.authorize(operation);
        if (decision === null) {
          reply(id, { result: null });
          return;
        }
        const maximum = amountText("maxUsd", decision.maxUsd);
        if (!/^\d+(?:\.\d{1,6})?$/.test(maximum) || !isMoney(Number(maximum))) throw new TypeError();
        approval = { operation, maxUsd: Number(maximum) };
        reply(id, { result: { max_usd: maximum } });
        return;
      }
      case "host.accepted": {
        const given = readReceipt(params, scope);
        if (receipt !== undefined || (requested && approval === undefined) || (approval !== undefined &&
            (given.id !== approval.operation.id || given.kind !== approval.operation.kind ||
             given.planId !== approval.operation.planId || given.ceilingUsd > approval.maxUsd))) {
          throw new TypeError();
        }
        const durable = await durableReceipt(scope, given.id);
        if (JSON.stringify(durable) !== JSON.stringify(given)) throw new TypeError();
        receipt = given;
        // Observer failures cannot undo the engine's durable acceptance.
        await Promise.resolve().then(() => options.onAccepted?.(given)).catch(() => undefined);
        reply(id, { result: null });
        return;
      }
      case "host.deliver": {
        if (!isPlainObject(params) || typeof params.id !== "string" || !REQUEST_ID.test(params.id) ||
            (receipt !== undefined && params.id !== receipt.id)) throw new TypeError();
        const durable = await durableReceipt(scope, params.id);
        const outputs = await readOutputs(params.outputs, durable.run);
        if (options.deliver === undefined && outputs.some(({ requestedPath }) => requestedPath !== undefined)) {
          throw new FxError("an explicit output destination needs a host delivery callback");
        }
        const delivered = options.deliver === undefined
          ? Object.fromEntries(outputs.map((output) => [output.name, output.localPath]))
          : await options.deliver({ id: params.id, outputs });
        const paths = readPaths(delivered);
        if (Object.keys(paths).length !== outputs.length || outputs.some(({ name }) => !Object.hasOwn(paths, name))) {
          throw new FxError("delivery needs one caller-visible path for each named output");
        }
        reply(id, { result: { paths } });
        return;
      }
      case "adapter.load": {
        if (!isPlainObject(params) || params.path !== "host" || typeof params.attribute !== "string") throw new TypeError();
        const selected = context.bindings.find((binding) =>
          !("key" in binding) && adapterAttribute(binding) === params.attribute);
        if (selected === undefined || "key" in selected) throw new TypeError();
        reply(id, { result: {
          adapter: { version: selected.adapter.version, capabilities: { [selected.route.capability]: selected.kind } }, closure: [],
        } });
        return;
      }
      case "adapter.send":
      case "adapter.submit":
      case "adapter.collect": {
        if (receipt === undefined || (method !== "adapter.collect" && approval === undefined) ||
            !isPlainObject(params) || !isPlainObject(params.adapter)) throw new TypeError();
        const controller = new AbortController();
        const adapterCall = new AdapterCall(params, { method, signal: controller.signal });
        const selected = context.bindings.filter((binding) => !("key" in binding) &&
          binding.route.capability === adapterCall.capability && binding.route.route === adapterCall.route.id);
        const binding = selected[0];
        if (selected.length !== 1 || binding === undefined || "key" in binding || params.adapter.path !== "host" ||
            params.adapter.attribute !== adapterAttribute(binding)) throw new TypeError();
        const fn = functionFor(binding.adapter, method, adapterCall.capability);
        if (fn === undefined) throw new TypeError();
        adapters.start(id, { method, fn, call: adapterCall, controller, name: "host#adapter" }, (body) => reply(id, body));
        return;
      }
      case "shutdown":
        adapters.close();
        reply(id, { result: null });
        return;
      default:
        refuse(id, METHOD_NOT_FOUND, "the FX host session does not serve this operation");
    }
  };

  socket.on("data", (bytes: Buffer) => {
    try {
      for (const body of frames.push(bytes)) {
        const message = parseMessage(body);
        if (!isPlainObject(message) || message.jsonrpc !== "2.0" || typeof message.method !== "string" ||
            (!attached && message.method !== "host.attach")) throw new TypeError();
        if (message.method === "$/cancel" && isPlainObject(message.params) && validId(message.params.id)) {
          adapters.cancel(message.params.id);
        } else if (message.method === "exit") {
          socket.end();
        } else if (validId(message.id)) {
          const id = message.id;
          void handle(id, message.method, message.params).catch((error: unknown) => {
            const invalid = error instanceof TypeError;
            refuse(id, invalid ? INVALID_PARAMS : INTERNAL, invalid
              ? "the engine sent an invalid FX host request" : "the application could not complete the FX host request");
          });
        } else {
          throw new TypeError();
        }
      }
      if (frames.broken !== null) socket.destroy();
    } catch {
      socket.destroy();
    }
  });
  socket.on("error", () => socket.destroy());
  socket.once("close", () => adapters.close());
}

function adapterAttribute(binding: Extract<BoundRoute, { adapter: unknown }>): string {
  return `adapter:${binding.adapter.version}:${binding.kind}:${binding.route.capability}`;
}

function readOperation(value: unknown): FxHostOperation {
  if (!isPlainObject(value) || typeof value.id !== "string" || !REQUEST_ID.test(value.id) ||
      (value.kind !== "call" && value.kind !== "workflow") ||
      typeof value.plan_id !== "string" || !DIGEST.test(value.plan_id) ||
      (value.ceiling_usd !== null && !isMoney(value.ceiling_usd))) throw new TypeError();
  const forecast = readForecast(value.forecast);
  return Object.freeze({
    id: value.id, kind: value.kind, planId: value.plan_id, forecast, ceilingUsd: value.ceiling_usd,
    ...(typeof value.route === "string" ? { route: value.route } : {}),
    ...(typeof value.capability === "string" ? { capability: value.capability } : {}),
    ...(typeof value.workflow === "string" ? { workflow: value.workflow } : {}),
  });
}

function readForecast(value: unknown): HostedCapabilityForecast {
  if (!isPlainObject(value)) throw new TypeError();
  if ((value.unpriced_calls ?? 0) === 0 && isMoney(value.low_usd) && isMoney(value.high_usd) &&
      value.low_usd <= value.high_usd) {
    return { lowUsd: value.low_usd, highUsd: value.high_usd, unpricedCalls: 0 };
  }
  if (positiveInt(value.unpriced_calls) && value.low_usd === null && value.high_usd === null &&
      isMoney(value.known_low_usd) && isMoney(value.known_high_usd) && value.known_low_usd <= value.known_high_usd) {
    return {
      lowUsd: null, highUsd: null, unpricedCalls: value.unpriced_calls,
      knownLowUsd: value.known_low_usd, knownHighUsd: value.known_high_usd,
    };
  }
  throw new TypeError();
}

function authorityScope(directory: string, authority: string): string {
  const digest = createHash("sha256").update(JSON.stringify(["fx-launcher-authority-v1", authority])).digest("hex");
  return join(directory, ".fx", "launcher", digest);
}

function readReceipt(value: unknown, scope: string): FxHostReceipt {
  if (!isPlainObject(value) || typeof value.id !== "string" || !REQUEST_ID.test(value.id) ||
      !inside(join(scope, "runs"), value.run) || (value.kind !== "call" && value.kind !== "workflow") ||
      typeof value.invocation_id !== "string" || !INVOCATION_ID.test(value.invocation_id) ||
      typeof value.plan_id !== "string" || !DIGEST.test(value.plan_id) ||
      !positiveInt(value.attempt) || !isMoney(value.ceiling_usd)) throw new TypeError();
  return Object.freeze({
    id: value.id, kind: value.kind, run: value.run, invocationId: value.invocation_id,
    attempt: value.attempt, planId: value.plan_id, ceilingUsd: value.ceiling_usd,
  });
}

async function durableReceipt(scope: string, id: string): Promise<FxHostReceipt> {
  const path = join(scope, "operations", `${id}.json`);
  if (await realpath(path) !== path) throw new TypeError();
  const file = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW);
  try {
    const metadata = await file.stat();
    if (!metadata.isFile() || metadata.size > MAX_FRAME_BYTES) throw new TypeError();
    const receipt = readReceipt(parseMessage(await file.readFile()), scope);
    if (receipt.id !== id || await realpath(receipt.run) !== receipt.run) throw new TypeError();
    return receipt;
  } finally {
    await file.close();
  }
}

function inside(directory: string, candidate: unknown): candidate is string {
  if (typeof candidate !== "string" || candidate.includes("\0") || !isAbsolute(candidate)) return false;
  const label = relative(directory, candidate);
  return label !== "" && label !== ".." && !label.startsWith(`..${sep}`) && !isAbsolute(label);
}

async function readOutputs(value: unknown, directory: string): Promise<FxHostOutput[]> {
  if (!Array.isArray(value)) throw new TypeError();
  const names = new Set<string>();
  const outputs: FxHostOutput[] = [];
  for (const item of value) {
    if (!isPlainObject(item) || typeof item.name !== "string" || !item.name || names.has(item.name) ||
        !ViewerProtocol.isFileTarget(item.reference) || item.reference.kind !== "artifact" ||
        item.reference.artifact.url !== null || !inside(directory, item.local_path) ||
        (item.requested_path !== undefined && item.requested_path !== null && typeof item.requested_path !== "string")) {
      throw new TypeError();
    }
    const localPath = item.local_path;
    if (await realpath(localPath) !== localPath) throw new FxError("the recorded output path changed");
    const file = await open(localPath, constants.O_RDONLY | constants.O_NOFOLLOW);
    try {
      const metadata = await file.stat();
      if (!metadata.isFile() || metadata.size !== item.reference.artifact.size) throw new FxError("the recorded output changed");
      const hash = createHash("sha256");
      for await (const chunk of file.createReadStream({ autoClose: false })) hash.update(chunk as Buffer);
      if (hash.digest("hex") !== item.reference.artifact.digest) throw new FxError("the recorded output changed");
    } finally {
      await file.close();
    }
    names.add(item.name);
    outputs.push({
      name: item.name, reference: item.reference, localPath,
      ...(typeof item.requested_path === "string" ? { requestedPath: item.requested_path } : {}),
    });
  }
  return outputs;
}

function readPaths(value: unknown): Readonly<Record<string, string>> {
  if (!isPlainObject(value)) throw new TypeError();
  const entries = Object.entries(value);
  if (!entries.every((entry): entry is [string, string] => {
    const path = entry[1];
    return typeof path === "string" && path !== "" && !path.includes("\0");
  })) throw new TypeError();
  return Object.fromEntries(entries);
}
