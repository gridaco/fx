/** Launcher attachment for ordinary CLI commands. */
import { spawn } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { constants } from "node:fs";
import { mkdtemp, open, realpath, rm } from "node:fs/promises";
import { createServer, type Socket } from "node:net";
import { isAbsolute, join, relative, sep } from "node:path";
import {
  AdapterCall, AdapterServer, functionFor,
} from "./adapter.js";
import { binary, mergeEnvironment, type Environment } from "./binary.js";
import { call, failure, hostVariables } from "./engine.js";
import { FxError } from "./errors.js";
import type { BoundRoute, HostedCapabilityForecast, HostedRouteSelector } from "./fx.js";
import { providerExchange, readExchange, type DirectOperation, verifyAttachedExchange, verifyDirectExchange } from "./host-exchange.js";
import { INVOCATION_ID, isMoney, positiveInt, privateDirectory, requestId } from "./hosted-command.js";
import {
  frame, FrameReader, type Id, INTERNAL, INVALID_PARAMS, isPlainObject, METHOD_NOT_FOUND,
  parseMessage, validId,
} from "./protocol.js";
import { amountText } from "./request.js";
import { socketRoot } from "./socket.js";
import { ViewerProtocol } from "./viewer-protocol.js";

const HOST = "GRIDA_FX_HOST";
const HOST_TOKEN = "GRIDA_FX_HOST_TOKEN";
const DIGEST = /^[0-9a-f]{64}$/;
const REQUEST_ID = /^[0-9a-f]{32}$/;
const MAX_FRAME_BYTES = 16 * 1024 * 1024;
const OPERATION_STATUSES = ["pending", "recoverable", "uncertain", "ok", "failed", "cancelled", "waiting", "paused"] as const;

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

export interface FxHostTransferFile {
  readonly digest: string;
  readonly kind: string;
  readonly name: string;
  readonly size: number;
  /** Verified private snapshot of the exact bytes proposed for transfer. */
  readonly localPath: string;
}

export interface FxHostFileTransfer {
  /** The accepted operation containing this concrete call. */
  readonly id: string;
  readonly capability: string;
  readonly route: string;
  readonly callKey: string;
  readonly files: readonly FxHostTransferFile[];
}

export interface FxHostSessionOptions {
  /** Journal the operation ID before returning an authorization. Return null to decline. */
  readonly authorize: (operation: FxHostOperation) => FxHostApproval | null | Promise<FxHostApproval | null>;
  /** Restrict an isolated attachment to an existing operation's inspection, collection and delivery. */
  readonly recoveryOperation?: string;
  /** Authorize the exact files for one managed provider call. Missing consent declines transfer. */
  readonly authorizeFiles?: ((transfer: FxHostFileTransfer) => boolean | Promise<boolean>) | undefined;
  /** The engine has recorded the receipt before calling this observer. */
  readonly onAccepted?: ((receipt: FxHostReceipt) => void | Promise<void>) | undefined;
  /** Publish verified outputs and return caller-visible paths by name. Required for relayed file outputs. */
  readonly deliver?: ((delivery: FxHostDelivery) => Readonly<Record<string, string>> | Promise<Readonly<Record<string, string>>>) | undefined;
}

export type FxHostOperationStatus = (typeof OPERATION_STATUSES)[number];

export interface FxHostOperationResult {
  readonly status: FxHostOperationStatus;
  readonly receipt: FxHostReceipt;
  /** Caller-visible paths returned when delivery succeeds. */
  readonly paths?: Readonly<Record<string, string>>;
}

/** A shell attachment that forwards separate FX invocations over an inherited descriptor. */
export interface FxHostConnection {
  readonly env: { readonly GRIDA_FX_HOST: "broker:3" };
  /** Pass as descriptor 3 in the launched process's stdio array. */
  readonly socket: Socket;
  /** Close the launcher's copy once the launched shell has inherited it. */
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
  readonly direct?: DirectOperation;
}

export interface InternalHostSession extends FxHostSession {
  readonly engineEnv: Environment;
}

export async function openHostSession(context: Context, options: FxHostSessionOptions): Promise<InternalHostSession> {
  if (typeof options?.authorize !== "function" ||
      options.authorizeFiles !== undefined && typeof options.authorizeFiles !== "function" ||
      options.onAccepted !== undefined && typeof options.onAccepted !== "function" ||
      options.deliver !== undefined && typeof options.deliver !== "function") {
    throw new TypeError("a host session needs an authorize callback and accepts authorizeFiles, onAccepted and deliver callbacks");
  }
  if (options.recoveryOperation !== undefined) requestId(options.recoveryOperation);
  const directory = await privateDirectory(context.directory);
  const supervisorBinary = binary({ cwd: directory, env: context.environment });
  const scope = authorityScope(directory, context.authority);
  let root = await realpath(socketRoot());
  if (Buffer.byteLength(join(root, "fx-host-XXXXXX", "s")) > 103) root = await realpath("/tmp");
  const temporary = await mkdtemp(join(root, "fx-host-"));
  const path = join(temporary, "s");
  const relayPath = join(temporary, "r");
  const token = randomBytes(32).toString("hex");
  const env = Object.freeze({ [HOST]: `relay:${relayPath}` });
  const engineEnv = Object.freeze({ [HOST]: path, [HOST_TOKEN]: token });
  const supervisorEnv = mergeEnvironment({
    ...hostVariables(), ...context.environment, ...engineEnv, GRIDA_FX_HOST_STATE: directory,
  });
  const launchSupervisor = (verb: "host-broker" | "host-supervise", socket: Socket) => {
    const child = spawn(supervisorBinary, [verb], {
      cwd: directory, env: supervisorEnv, stdio: ["ignore", "ignore", "ignore", socket],
    });
    child.on("error", () => socket.destroy());
    child.unref();
    socket.destroy();
  };
  const connections = new Set<Socket>();
  let closing: Promise<void> | undefined;
  const track = (socket: Socket) => {
    connections.add(socket);
    socket.once("close", () => connections.delete(socket));
  };
  const serve = (socket: Socket) => {
    track(socket);
    servePeer(socket, { ...context, directory }, scope, token, options);
  };
  const server = createServer((socket) => closing === undefined ? serve(socket) : socket.destroy());
  const relayServer = createServer({ pauseOnConnect: true }, (socket) => {
    if (closing !== undefined) socket.destroy();
    else launchSupervisor("host-supervise", socket);
  });
  const close = () => closing ??= (async () => {
    for (const socket of connections) socket.destroy();
    for (const listener of [relayServer, server]) {
      if (listener.listening) await new Promise<void>((done) => listener.close(() => done()));
    }
    await rm(temporary, { recursive: true, force: true });
  })();
  try {
    for (const [listener, address] of [[server, path], [relayServer, relayPath]] as const) {
      await new Promise<void>((resolve, reject) => {
        listener.once("error", reject);
        listener.listen(address, () => {
          listener.removeListener("error", reject);
          resolve();
        });
      });
      listener.on("error", () => { void close().catch(() => undefined); });
    }
  } catch (error) {
    await close();
    throw error;
  }

  const engine = { cwd: directory, env: { ...context.environment, ...engineEnv } };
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
    engineEnv,
    async connect() {
      if (closing !== undefined) throw new FxError("the host session is closed");
      const broker = spawn(supervisorBinary, ["host-broker"], {
        cwd: directory, env: supervisorEnv, stdio: ["ignore", "ignore", "ignore", "pipe"],
      });
      const socket = broker.stdio[3] as Socket;
      broker.unref();
      broker.on("error", () => socket.destroy());
      track(socket);
      socket.on("error", () => socket.destroy());
      return { env: { [HOST]: "broker:3" }, socket, close: () => socket.destroy() };
    },
    status: (id) => operation("status", id),
    deliver: (id) => operation("deliver", id),
    async collect(id) {
      const current = await operation("status", id);
      if (current.status === "ok") return current;
      const done = await call(["resume", current.receipt.run, "--live", "--recover", "--no-view", "--collect-only"], engine);
      if (done.status !== 0) throw failure("resume", done);
      return operation("status", id);
    },
    close,
  };
}

function servePeer(socket: Socket, context: Context, scope: string, token: string, options: FxHostSessionOptions): void {
  const frames = new FrameReader(MAX_FRAME_BYTES);
  const adapters = new AdapterServer({ errorText: () => "the application adapter could not answer" });
  const exchanges = new Map<Id, AbortController>();
  let exchangeDirectory: string | undefined;
  let attached = false;
  let requiresPublication = false;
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
        if (attached || !isPlainObject(params) || params.version !== 1 || params.token !== token ||
            (params.requires_publication !== undefined && typeof params.requires_publication !== "boolean")) throw new TypeError();
        attached = true;
        requiresPublication = params.requires_publication === true;
        if (context.bindings.some((binding) => "key" in binding && binding.transport !== undefined)) {
          const directory = await mkdtemp(join(context.directory, ".fx-exchanges-"));
          if (socket.destroyed) {
            await rm(directory, { recursive: true, force: true });
            return;
          }
          exchangeDirectory = directory;
        }
        reply(id, { result: {
          version: 1, directory: context.directory, authority: context.authority,
          delivery_available: options.deliver !== undefined,
          bindings: context.bindings.map((binding) => "key" in binding
            ? { capability: binding.capability, route: binding.route, credential: binding.key,
                transport: binding.transport === undefined ? undefined : "host" }
            : { route: binding.route, adapter_version: binding.adapter.version, adapter_kind: binding.kind }),
          defaults: context.defaults,
          exchange_directory: exchangeDirectory,
          recovery_operation: options.recoveryOperation,
        } });
        return;
      case "host.exchange": {
        const exchange = readExchange(params);
        const bindings = context.bindings.filter((binding) => "key" in binding &&
          binding.capability === exchange.capability && binding.route === exchange.route);
        const binding = bindings[0];
        const refused = { error: { phase: "not_sent", kind: "refused", reason: "the host did not admit this exchange" } };
        if (bindings.length !== 1 || binding === undefined || !("key" in binding) || binding.transport === undefined ||
            exchangeDirectory === undefined || exchanges.has(id) || context.environment.GRIDA_FX_NETWORK === "off") {
          reply(id, { result: refused });
          return;
        }
        const controller = new AbortController();
        exchanges.set(id, controller);
        try {
          try {
            if (context.direct !== undefined) {
              await verifyDirectExchange(context.directory, context.authority, context.direct, exchange);
            } else {
              if (receipt === undefined || receipt.id !== exchange.operationId || receipt.kind !== exchange.operationKind ||
                  exchange.recovery !== (approval === undefined)) throw new TypeError();
              await verifyAttachedExchange(scope, exchange);
            }
          } catch {
            reply(id, { result: refused });
            return;
          }
          reply(id, { result: await providerExchange(exchange, exchangeDirectory, binding.transport, controller.signal) });
        } finally {
          exchanges.delete(id);
        }
        return;
      }
      case "host.authorize": {
        if (requested || receipt !== undefined) throw new TypeError();
        const operation = readOperation(params);
        requested = true;
        if (options.recoveryOperation !== undefined) {
          reply(id, { result: null });
          return;
        }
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
        if (receipt !== undefined || (options.recoveryOperation !== undefined && given.id !== options.recoveryOperation) ||
            (requested && approval === undefined) || (approval !== undefined &&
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
            (options.recoveryOperation !== undefined && params.id !== options.recoveryOperation) ||
            (receipt !== undefined && params.id !== receipt.id)) throw new TypeError();
        const durable = await durableReceipt(scope, params.id);
        const outputs = await readOutputs(params.outputs, durable.run);
        if (options.deliver === undefined) {
          if (requiresPublication) throw new FxError("a confined caller needs a host delivery callback");
          if (outputs.some(({ requestedPath }) => requestedPath !== undefined)) {
            throw new FxError("an explicit output destination needs a host delivery callback");
          }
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
      case "host.authorize_files": {
        if (receipt === undefined) throw new TypeError();
        const allowed = options.authorizeFiles === undefined
          ? false
          : await options.authorizeFiles(await readTransfer(params, scope, receipt.id));
        if (typeof allowed !== "boolean") throw new TypeError();
        reply(id, { result: allowed });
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
          exchanges.get(message.params.id)?.abort();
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
  socket.once("close", () => {
    adapters.close();
    for (const controller of exchanges.values()) controller.abort();
    if (exchangeDirectory !== undefined) void rm(exchangeDirectory, { recursive: true, force: true }).catch(() => undefined);
  });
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

async function readTransfer(value: unknown, scope: string, id: string): Promise<FxHostFileTransfer> {
  if (!isPlainObject(value) || typeof value.capability !== "string" || typeof value.route !== "string" ||
      typeof value.call !== "string" || !DIGEST.test(value.call) ||
      !Array.isArray(value.files) || value.files.length === 0) throw new TypeError();
  const files: FxHostTransferFile[] = [];
  for (const item of value.files) {
    if (!isPlainObject(item) || typeof item.digest !== "string" || !DIGEST.test(item.digest) ||
        typeof item.kind !== "string" || typeof item.name !== "string" || typeof item.size !== "number" ||
        !Number.isSafeInteger(item.size) || item.size < 0) throw new TypeError();
    const localPath = join(scope, "cache", "files", item.digest.slice(0, 2), item.digest);
    if (item.local_path !== localPath) throw new TypeError();
    if (!await matchesFile(localPath, item.digest, item.size)) throw new FxError("the recorded input changed");
    files.push(Object.freeze({ digest: item.digest, kind: item.kind, name: item.name, size: item.size, localPath }));
  }
  return Object.freeze({
    id, capability: value.capability, route: value.route, callKey: value.call, files: Object.freeze(files),
  });
}

async function matchesFile(path: string, digest: string, size: number): Promise<boolean> {
  if (await realpath(path) !== path) return false;
  const file = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW);
  try {
    const metadata = await file.stat();
    if (!metadata.isFile() || metadata.size !== size) return false;
    const hash = createHash("sha256");
    for await (const chunk of file.createReadStream({ autoClose: false })) hash.update(chunk as Buffer);
    return hash.digest("hex") === digest;
  } finally {
    await file.close();
  }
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
    if (!await matchesFile(localPath, item.reference.artifact.digest, item.reference.artifact.size)) {
      throw new FxError("the recorded output changed");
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
