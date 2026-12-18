/** A trusted application's FX state, funding scope, and provider bindings. */
import { isAbsolute, relative, resolve } from "node:path";
import { type Adapter, type AdapterRecord, adapterRecordOf, type CallKind } from "./adapter.js";
import { Plan, PlanRefused, plan, type RunResult, runAttachedPlan } from "./api.js";
import type { Environment } from "./binary.js";
import type { Exit } from "./engine.js";
import { FxError } from "./errors.js";
import { supportsHostTransport, type FxHostTransport } from "./host-exchange.js";
import {
  type FxHostOperation, type FxHostOperationResult, type FxHostReceipt, type FxHostSession,
  type FxHostSessionOptions, type InternalHostSession, openHostSession,
} from "./host-session.js";
import { openCapabilityAdapter } from "./hosted-adapter.js";
import type { HostedCallCredentials, HostedCallStartOptions } from "./hosted-calls.js";
import {
  callFailure, type HostedCallFailure, hostedCommand, hostedEnvironment, type HostedEnvironmentOptions,
  INVOCATION_ID, invalidReply, isMoney, localPath, nullableMoney, nullableText, positiveInt,
  privateDirectory, requestId, runPath, validateHostScope,
} from "./hosted-command.js";
import { encodeMessage, isPlainObject, parseMessage } from "./protocol.js";
import { amountText, type PlanOptions, type RunOptions } from "./request.js";
import { ViewerProtocol } from "./viewer-protocol.js";
import type { JsonInput, JsonValue } from "./workflow.js";

const INSTALLED_PROVIDERS = ["openai", "openrouter", "gg", "fal", "tripo", "elevenlabs"];

export type HostedCapability = "image.generate" | "video.generate";
export type HostedRouteSelector = `${string}@${string}`;

interface TextInputs {
  readonly prompt: string;
  readonly provider_options?: Readonly<Record<string, Readonly<Record<string, JsonInput>>>>;
}

export interface HostedImageInputs extends TextInputs {
  readonly background?: "auto" | "opaque" | "transparent";
  readonly size?: string;
  readonly output_format?: "png" | "svg" | "gif";
}

export interface HostedVideoInputs extends TextInputs {
  /** Clip length in seconds. */
  readonly duration?: number;
  readonly resolution?: string;
  readonly aspect_ratio?: string;
}

/** Standard inputs for a direct, text-initiated request. FX validates them against the route. */
export type HostedCapabilityRequest = { readonly route: HostedRouteSelector } & (
  | { readonly capability: "image.generate"; readonly inputs: HostedImageInputs & OtherInputs<HostedVideoInputs, HostedImageInputs> }
  | { readonly capability: "video.generate"; readonly inputs: HostedVideoInputs & OtherInputs<HostedImageInputs, HostedVideoInputs> }
);

type OtherInputs<Other, Own> = { readonly [Key in Exclude<keyof Other, keyof Own>]?: never };

/** A declared routes/v1 price. Amounts are US dollars. */
export type HostedRoutePrice =
  | { readonly cap_usd: number }
  | {
      readonly usd?: number;
      readonly low_usd?: number;
      readonly high_usd?: number;
      readonly unit?: "call" | "second" | "1k_chars";
      readonly max_units?: number;
      readonly by?: string;
      readonly tiers?: Readonly<Record<string, { readonly low_usd: number; readonly high_usd: number }>>;
    };

/** A routes/v1 entry. `extends` can use applicable facts from an installed route. */
export interface HostedRouteEntry<Capability extends string = HostedCapability> {
  readonly capability: Capability;
  readonly route: HostedRouteSelector;
  readonly extends?: HostedRouteSelector;
  readonly price?: HostedRoutePrice | null;
  readonly features?: readonly string[];
  readonly max_input_pictures?: number;
  readonly video_limits?: HostedVideoLimits;
  readonly concurrency?: number;
  readonly requests_per_minute?: number;
  readonly contract?: Readonly<Record<string, JsonInput>>;
  readonly model_id?: string;
}

export interface HostedVideoLimits {
  readonly model_label?: string;
  readonly min_duration?: number;
  readonly max_duration?: number;
  readonly durations?: readonly number[];
  readonly resolutions?: readonly string[];
  readonly aspect_ratios?: readonly string[];
}

export type FxHostCredentials = {
  readonly provider: HostedCallCredentials["provider"] | "tripo" | "elevenlabs";
  readonly apiKey: string;
};

export type HostedRouteBinding<Capability extends string = HostedCapability> =
  | ({
      readonly capability: Capability;
      readonly route: HostedRouteSelector;
    } & (
      | { readonly credentials?: FxHostCredentials; readonly transport?: never }
      | { readonly transport: FxHostTransport; readonly credentials?: never }
    ))
  | {
      readonly route: HostedRouteEntry<Capability>;
      /** An application adapter declared with `adapter()` and an explicit version. */
      readonly adapter: Adapter;
    };

export interface FxHost {
  /** A same-user private directory kept in place between calls and across restarts. */
  readonly directory: string;
  /** The host's stable nonsecret funding identifier. The host authorizes access to it. */
  readonly authority: string;
  readonly bindings?: readonly HostedRouteBinding<string>[];
  /** Defaults for attached operations without an explicit or project selector. */
  readonly defaults?: Readonly<Record<string, HostedRouteSelector>>;
  readonly env?: HostedEnvironmentOptions;
}

export interface FxOptions { readonly host: FxHost }

export interface HostedRoute {
  readonly capability: HostedCapability;
  readonly route: HostedRouteSelector;
  readonly modelId: string | null;
  readonly features: readonly string[];
  readonly maxInputPictures: number | null;
  readonly concurrency: number | null;
  readonly requestsPerMinute: number | null;
  readonly maxDurationSeconds: number | null;
  /** Resolution names with explicit price tiers. */
  readonly resolutions: readonly string[] | null;
  readonly videoLimits?: HostedVideoLimits;
  readonly contract: Readonly<Record<string, JsonValue>>;
}

export type HostedCapabilityForecast =
  | { readonly lowUsd: number; readonly highUsd: number; readonly unpricedCalls: 0 }
  | {
      readonly lowUsd: null; readonly highUsd: null; readonly unpricedCalls: number;
      readonly knownLowUsd: number; readonly knownHighUsd: number;
    };

export type HostedCapabilityEstimate =
  | {
      readonly status: "estimated"; readonly route: HostedRouteSelector;
      readonly capability: HostedCapability; readonly forecast: HostedCapabilityForecast; readonly error: null;
    }
  | {
      readonly status: "refused"; readonly route: HostedRouteSelector | null;
      readonly capability: HostedCapability | null; readonly forecast: HostedCapabilityForecast | null;
      readonly error: HostedCallFailure;
    };

type ArtifactTarget = Extract<ViewerProtocol.FileTarget, { kind: "artifact" }>;
type ImageMediaKind = "image/png" | "image/svg+xml" | "image/gif";

/** Portable output reference bound to its original hosted request ID. */
export interface HostedArtifactReference<Kind extends string = string> {
  readonly request_id: string;
  readonly target: ArtifactTarget & { readonly artifact: { readonly kind: Kind; readonly url: null } };
}

export interface HostedVideoFacts {
  readonly width: number;
  readonly height: number;
  readonly duration_seconds: number;
  readonly fps: number;
}

interface Observation {
  readonly requestId: string;
  readonly run: string | null;
  readonly invocationId: string | null;
  readonly attempt: number | null;
  readonly route: HostedRouteSelector | null;
  readonly chargedUsd: number | null;
  readonly ceilingUsd: number | null;
  readonly forecast: HostedCapabilityForecast | null;
  /** `not_dispatched` confirms the request ID is closed to later dispatch. */
  readonly dispatch: "not_dispatched" | "dispatched" | "unknown" | null;
}

export type HostedCapabilityResult = Observation & (
  | ({
      readonly status: "ok"; readonly run: string; readonly invocationId: string; readonly attempt: number;
      readonly route: HostedRouteSelector; readonly ceilingUsd: number; readonly error: null;
    } & (
      | { readonly capability: "image.generate"; readonly outputs: { readonly image: HostedArtifactReference<ImageMediaKind> }; readonly data: null }
      | {
          readonly capability: "video.generate"; readonly outputs: { readonly video: HostedArtifactReference<"video/mp4"> };
          readonly data: { readonly facts: HostedVideoFacts };
        }
    ))
  | {
      readonly capability: HostedCapability | null; readonly outputs: null; readonly data: null;
    } & (
      | { readonly status: "pending" | "recoverable" | "cancelled"; readonly error: null }
      | { readonly status: "refused" | "failed" | "uncertain"; readonly error: HostedCallFailure }
    )
);

export type HostedFileResolution =
  | { readonly status: "ok"; readonly localPath: string | null; readonly target: ArtifactTarget; readonly reason: string | null; readonly error: null }
  | { readonly status: "refused"; readonly localPath: null; readonly target: null; readonly reason: null; readonly error: HostedCallFailure };

/** A refusal from a hosted operation that returns a list. */
export class HostedRouteError extends FxError {
  readonly code: string;

  constructor(error: HostedCallFailure, done: Exit) {
    super(error.message, { exitCode: done.status, args: done.args });
    this.name = "HostedRouteError";
    this.code = error.code;
  }
}

interface OperationOptions { readonly signal?: AbortSignal }

/** Route facts already admitted by the application. */
export interface HostedRoutes {
  list(capability: HostedCapability, options?: OperationOptions): Promise<HostedRoute[]>;
}

/** Start, recover, and resolve one generated asset in this host scope. */
export interface HostedCapabilityCalls {
  estimate(request: HostedCapabilityRequest, options?: OperationOptions): Promise<HostedCapabilityEstimate>;
  start(request: HostedCapabilityRequest, approval: HostedCallStartOptions): Promise<HostedCapabilityResult>;
  status(requestId: string, options?: OperationOptions): Promise<HostedCapabilityResult>;
  collect(requestId: string, options?: OperationOptions): Promise<HostedCapabilityResult>;
  resolveFile(requestId: string, reference: HostedArtifactReference, options?: OperationOptions): Promise<HostedFileResolution>;
}

export type FxWorkflowPlanOptions = Omit<PlanOptions, "routes">;

export interface FxWorkflowRunOptions extends Pick<RunOptions, "signal" | "name" | "waitForAnswers" | "deliver"> {
  readonly live: true;
  readonly maxUsd: number | string;
  /** Persist the operation ID before the matching plan's allowance is sent to the engine. */
  readonly onAuthorize?: ((operation: FxHostOperation) => void | Promise<void>) | undefined;
  readonly authorizeFiles?: FxHostSessionOptions["authorizeFiles"];
  readonly onAccepted?: FxHostSessionOptions["onAccepted"];
  readonly onDelivery?: FxHostSessionOptions["deliver"];
}

export interface FxWorkflowCollectOptions {
  readonly onAccepted?: FxHostSessionOptions["onAccepted"];
  readonly authorizeFiles?: FxHostSessionOptions["authorizeFiles"];
}

export interface FxHostWorkflows {
  prepare(target: string, options?: FxWorkflowPlanOptions): Promise<Plan>;
  run(prepared: Plan, options: FxWorkflowRunOptions): Promise<RunResult>;
  collect(operationId: string, options?: FxWorkflowCollectOptions): Promise<FxHostOperationResult>;
}

export type BoundRoute =
  | { readonly capability: string; readonly route: HostedRouteSelector; readonly key: string | undefined;
      readonly transport: FxHostTransport | undefined }
  | { readonly route: HostedRouteEntry<string>; readonly adapter: AdapterRecord & { readonly version: number }; readonly kind: CallKind };

type Command =
  | { readonly kind: "list"; readonly capability: HostedCapability }
  | { readonly kind: "estimate"; readonly call: HostedCapabilityRequest }
  | { readonly kind: "start"; readonly call: HostedCapabilityRequest; readonly request_id: string; readonly max_usd: string }
  | { readonly kind: "status"; readonly request_id: string }
  | {
      readonly kind: "collect"; readonly request_id: string;
      readonly retained: { readonly capability: HostedCapability; readonly route: HostedRouteSelector };
    }
  | { readonly kind: "resolve_file"; readonly request_id: string; readonly reference: HostedArtifactReference };

/** Bind FX to a private directory and funding authority in a trusted Node application. */
export class Fx {
  readonly #directory: string;
  readonly #authority: string;
  readonly #bindings: readonly BoundRoute[];
  readonly #defaults: FxHost["defaults"];
  readonly #env: Environment;
  readonly #workflowPlans = new WeakSet<Plan>();

  readonly routes: HostedRoutes = Object.freeze({
    list: async (capability: HostedCapability, { signal }: OperationOptions = {}) => {
      const { reply, done } = await this.#execute({ kind: "list", capability }, signal);
      if (reply.status === "refused") throw new HostedRouteError(callFailure(reply.error), done);
      if (reply.status !== "ok" || !Array.isArray(reply.routes)) throw invalidReply(done);
      return reply.routes.map((value) => readRoute(value, capability, done));
    },
  });

  readonly calls: HostedCapabilityCalls = Object.freeze({
    estimate: async (request: HostedCapabilityRequest, { signal }: OperationOptions = {}) => {
      const { reply, done } = await this.#execute({ kind: "estimate", call: request }, signal);
      return readEstimate(reply, done);
    },
    start: async (request: HostedCapabilityRequest, approval: HostedCallStartOptions) => {
      const { requestId: id, maxUsd, onAccepted, signal } = approval;
      requestId(id);
      if (onAccepted !== undefined && typeof onAccepted !== "function") throw new TypeError("onAccepted is a function");
      const { reply, done, directory } = await this.#execute({
        kind: "start", call: request, request_id: id, max_usd: amountText("maxUsd", maxUsd),
      }, signal, onAccepted);
      return readResult(reply, done, directory, id);
    },
    status: (id: string, { signal }: OperationOptions = {}) => this.#observe("status", id, signal),
    collect: (id: string, { signal }: OperationOptions = {}) => this.#observe("collect", id, signal),
    resolveFile: async (id: string, reference: HostedArtifactReference, { signal }: OperationOptions = {}) => {
      requestId(id);
      if (!isReference(reference)) throw new TypeError("reference is a hosted artifact reference");
      const { reply, done, directory } = await this.#execute({ kind: "resolve_file", request_id: id, reference }, signal);
      return readResolution(reply, done, directory);
    },
  });

  /** Prepare, approve, and collect authored workflows under this host context. */
  readonly workflows: FxHostWorkflows = Object.freeze({
    prepare: async (target: string, options: FxWorkflowPlanOptions = {}) => {
      const session = await this.#listen({ authorize: () => null });
      try {
        const prepared = await plan(target, { ...options, env: { ...this.#env, ...options.env, ...session.engineEnv } });
        const reusable = new Plan(prepared.graph, prepared.price, { ...prepared.request, env: options.env }, prepared.hostPlanId);
        this.#workflowPlans.add(reusable);
        return reusable;
      } finally {
        await session.close();
      }
    },
    run: (prepared: Plan, options: FxWorkflowRunOptions) => this.#runWorkflow(prepared, options),
    collect: async (operationId: string, options: FxWorkflowCollectOptions = {}) => {
      const session = await this.#listen({ authorize: () => null, ...options });
      try { return await session.collect(operationId); }
      finally { await session.close(); }
    },
  });

  constructor({ host }: FxOptions) {
    validateHostScope(host.directory, host.authority);
    this.#directory = resolve(host.directory);
    this.#authority = host.authority;
    this.#bindings = (host.bindings ?? []).map(bindRoute);
    this.#defaults = host.defaults === undefined ? undefined : Object.freeze({ ...host.defaults });
    this.#env = hostedEnvironment(host.env);
  }

  /** Register an application host for ordinary CLI commands launched with its environment. */
  async listen(options: FxHostSessionOptions): Promise<FxHostSession> {
    const { engineEnv: _private, ...session } = await this.#listen(options);
    return session;
  }

  #listen(options: FxHostSessionOptions) {
    return openHostSession({
      directory: this.#directory, authority: this.#authority, bindings: this.#bindings,
      defaults: this.#defaults, environment: this.#env,
    }, options);
  }

  async #runWorkflow(prepared: Plan, options: FxWorkflowRunOptions): Promise<RunResult> {
    if (!this.#workflowPlans.has(prepared)) throw new TypeError("prepare this workflow with the same Fx host first");
    if (!prepared.ok) throw new PlanRefused(prepared);
    if (prepared.hostPlanId === null) throw new FxError("the engine did not supply a hosted plan identity");
    const { onAuthorize, onAccepted, onDelivery, authorizeFiles, maxUsd, ...execution } = options;
    if (execution.live !== true) throw new TypeError("a hosted workflow run needs live: true");
    if (execution.deliver !== undefined && onDelivery === undefined) {
      throw new TypeError("requested destinations need an onDelivery callback");
    }
    const ceiling = amountText("maxUsd", maxUsd);
    let receipt: FxHostReceipt | undefined;
    let changed = false;
    const session = await this.#listen({
      authorize: async (operation) => {
        changed = operation.kind !== "workflow" || operation.planId !== prepared.hostPlanId;
        if (changed) return null;
        await onAuthorize?.(operation);
        return { maxUsd: ceiling };
      },
      onAccepted: async (accepted) => {
        receipt = accepted;
        await onAccepted?.(accepted);
      },
      authorizeFiles,
      deliver: onDelivery,
    });
    try {
      const attached = new Plan(prepared.graph, prepared.price, {
        ...prepared.request, maxUsd: ceiling, env: { ...this.#env, ...prepared.request.env, ...session.engineEnv },
      }, prepared.hostPlanId);
      return await runAttachedPlan(attached, execution, () => receipt?.run);
    } catch (error) {
      if (changed) throw new FxError("the hosted workflow plan changed; prepare and approve it again", { cause: error });
      throw error;
    } finally {
      await session.close();
    }
  }

  async #observe(kind: "status" | "collect", id: string, signal: AbortSignal | undefined): Promise<HostedCapabilityResult> {
    requestId(id);
    const observed = await this.#execute({ kind: "status", request_id: id }, signal);
    const status = readResult(observed.reply, observed.done, observed.directory, id);
    if (kind === "status" || status.status !== "recoverable") return status;
    // The receipt identifies the funding-authority-scoped binding before any live sockets open.
    const { capability, route } = status;
    if (capability === null || route === null) throw invalidReply(observed.done);
    const collected = await this.#execute({ kind, request_id: id, retained: { capability, route } }, signal);
    return readResult(collected.reply, collected.done, collected.directory, id);
  }

  async #execute(
    command: Command, signal: AbortSignal | undefined, onAccepted?: HostedCallStartOptions["onAccepted"],
  ): Promise<{ reply: Record<string, unknown>; done: Exit; directory: string }> {
    signal?.throwIfAborted();
    const directory = await privateDirectory(this.#directory);
    const sockets: Awaited<ReturnType<typeof openCapabilityAdapter>>[] = [];
    const live = command.kind === "start" || command.kind === "collect";
    const readBindings = command.kind !== "status" && command.kind !== "resolve_file";
    const requested = command.kind === "collect" ? command.retained
      : "call" in command ? command.call : undefined;
    const operation = command.kind === "collect" ? { kind: command.kind, request_id: command.request_id } : command;
    let exchangeSession: InternalHostSession | undefined;
    let invocation: Awaited<ReturnType<typeof hostedCommand>>;
    try {
      const bindings: Record<string, unknown>[] = [];
      for (const binding of readBindings ? this.#bindings : []) {
        const installed = "key" in binding;
        const capability = installed ? binding.capability : binding.route.capability;
        const selector = installed ? binding.route : binding.route.route;
        // Apply the engine's binding scope before allocating sockets or encoding the request.
        if ((command.kind === "list" && capability !== command.capability) ||
            (requested !== undefined && (capability !== requested.capability || selector !== requested.route))) {
          continue;
        }
        if (installed) {
          if (binding.transport !== undefined && (command.kind === "start" || command.kind === "collect")) {
            exchangeSession ??= await openHostSession({
              directory, authority: this.#authority, bindings: [binding], defaults: undefined, environment: this.#env,
              direct: {
                id: command.request_id, capability, route: selector, recovery: command.kind === "collect",
                ceiling: command.kind === "start" ? command.max_usd : null,
              },
            }, { authorize: () => null });
          }
          bindings.push({ capability, route: selector, credential: live ? binding.key : undefined,
            transport: binding.transport === undefined ? undefined : "host" });
          continue;
        }
        let socket: string | undefined;
        if (live) {
          const listener = await openCapabilityAdapter(binding.adapter, capability, binding.kind, selector, command.kind === "collect");
          sockets.push(listener);
          socket = listener.path;
        }
        bindings.push({ route: binding.route, adapter_version: binding.adapter.version, adapter_kind: binding.kind, adapter_socket: socket });
      }
      invocation = await hostedCommand({ ...operation, version: 2, authority: this.#authority, ...(readBindings ? { bindings } : {}) }, directory, { ...this.#env, ...exchangeSession?.engineEnv }, {
        version: 2, kind: command.kind, id: "request_id" in command ? command.request_id : undefined,
        route: requested?.route, capability: requested?.capability, signal, onAccepted,
      });
    } finally {
      await Promise.all(sockets.map((socket) => socket.close()));
      await exchangeSession?.close();
    }
    return { reply: await invocation.finish(), done: invocation.done, directory };
  }
}

function bindRoute(binding: HostedRouteBinding<string>): BoundRoute {
  if ("capability" in binding) {
    if (typeof binding.route !== "string" || "adapter" in binding) throw new TypeError("an installed binding needs a capability and route");
    const { capability, route, credentials, transport } = binding;
    if (transport !== undefined && (credentials !== undefined || typeof transport !== "function" ||
        !supportsHostTransport(capability, route))) {
      throw new TypeError("host transport needs a supported installed OpenRouter video route and keeps its credential in the host");
    }
    const key = typeof credentials?.apiKey === "string" ? credentials.apiKey.trim() : undefined;
    if (credentials !== undefined && (!INSTALLED_PROVIDERS.includes(credentials.provider) ||
        route.slice(route.lastIndexOf("@") + 1) !== credentials.provider || !/^[\x21-\x7e]{1,4096}$/.test(key ?? ""))) {
      throw new TypeError("the credential must belong to the installed route's provider");
    }
    return { capability, route, key, transport };
  }
  if (!isPlainObject(binding.route) || "credentials" in binding) throw new TypeError("an application binding needs a route entry");
  const record = adapterRecordOf(binding.adapter);
  const route = parseMessage(encodeMessage(binding.route)) as unknown as HostedRouteEntry<string>;
  const kind = record?.capabilities[route.capability];
  if (record === undefined || record.version === null || (kind !== "request" && kind !== "job")) {
    throw new TypeError("an application binding needs a versioned adapter serving the route's capability");
  }
  return { route, adapter: { ...record, version: record.version }, kind };
}

function capability(value: unknown): HostedCapability | null {
  if (value !== null && typeof value !== "string") throw invalidReply();
  return value === "image.generate" || value === "video.generate" ? value : null;
}

function routeSelector(value: unknown): HostedRouteSelector | null {
  if (value !== null && typeof value !== "string") throw invalidReply();
  return typeof value === "string" && /^[^\s]+@[A-Za-z0-9._-]+$/.test(value) ? value as HostedRouteSelector : null;
}

function nullableCount(value: unknown): number | null {
  if (value === null || positiveInt(value)) return value;
  throw invalidReply();
}

function readRoute(value: unknown, selected: HostedCapability, done: Exit): HostedRoute {
  if (!isPlainObject(value) || value.capability !== selected || !Array.isArray(value.features) ||
      !value.features.every((feature: unknown) => typeof feature === "string") || !isPlainObject(value.contract)) {
    throw invalidReply(done);
  }
  const route = routeSelector(value.route);
  if (route === null) throw invalidReply(done);
  const resolutions = value.resolutions ?? null;
  if (resolutions !== null &&
      (!Array.isArray(resolutions) || !resolutions.every((resolution: unknown) => typeof resolution === "string"))) {
    throw invalidReply(done);
  }
  const videoLimits = readVideoLimits(value.video_limits, done);
  return {
    capability: selected, route, modelId: nullableText(value.model_id ?? null), features: value.features,
    maxInputPictures: nullableCount(value.max_input_pictures ?? null), concurrency: nullableCount(value.concurrency ?? null),
    requestsPerMinute: nullableCount(value.requests_per_minute ?? null), maxDurationSeconds: nullableMoney(value.max_duration_seconds ?? null),
    resolutions, contract: value.contract as Record<string, JsonValue>,
    ...(videoLimits === undefined ? {} : { videoLimits }),
  };
}

function readVideoLimits(value: unknown, done: Exit): HostedVideoLimits | undefined {
  if (value === null || value === undefined) return undefined;
  if (!isPlainObject(value)) throw invalidReply(done);
  const { model_label, min_duration, max_duration, durations, resolutions, aspect_ratios } = value;
  const strings = (items: unknown): items is string[] =>
    Array.isArray(items) && items.every((item: unknown) => typeof item === "string" && item !== "");
  if (model_label !== undefined && (typeof model_label !== "string" || model_label === "") ||
      min_duration !== undefined && !positiveInt(min_duration) || max_duration !== undefined && !positiveInt(max_duration) ||
      durations !== undefined && (!Array.isArray(durations) || !durations.every(positiveInt)) ||
      resolutions !== undefined && !strings(resolutions) || aspect_ratios !== undefined && !strings(aspect_ratios)) {
    throw invalidReply(done);
  }
  return {
    ...(model_label === undefined ? {} : { model_label }),
    ...(min_duration === undefined ? {} : { min_duration }),
    ...(max_duration === undefined ? {} : { max_duration }),
    ...(durations === undefined ? {} : { durations }),
    ...(resolutions === undefined ? {} : { resolutions }),
    ...(aspect_ratios === undefined ? {} : { aspect_ratios }),
  };
}

function forecast(value: unknown): HostedCapabilityForecast | null {
  if (value === null) return null;
  if (isPlainObject(value)) {
    if (value.unpriced_calls === 0 && isMoney(value.low_usd) && isMoney(value.high_usd) && value.low_usd <= value.high_usd) {
      return { lowUsd: value.low_usd, highUsd: value.high_usd, unpricedCalls: 0 };
    }
    if (positiveInt(value.unpriced_calls) && value.low_usd === null && value.high_usd === null &&
        isMoney(value.known_low_usd) && isMoney(value.known_high_usd) && value.known_low_usd <= value.known_high_usd) {
      return { lowUsd: null, highUsd: null, unpricedCalls: value.unpriced_calls,
        knownLowUsd: value.known_low_usd, knownHighUsd: value.known_high_usd };
    }
  }
  throw invalidReply();
}

function readEstimate(reply: Record<string, unknown>, done: Exit): HostedCapabilityEstimate {
  const selected = capability(reply.capability);
  const route = routeSelector(reply.route);
  const range = forecast(reply.forecast);
  if (reply.status === "estimated" && selected !== null && route !== null && range !== null && reply.error === null) {
    return { status: "estimated", capability: selected, route, forecast: range, error: null };
  }
  if (reply.status === "refused") {
    return { status: "refused", capability: selected, route, forecast: range, error: callFailure(reply.error) };
  }
  throw invalidReply(done);
}

function isArtifactTarget(value: unknown): value is ArtifactTarget {
  return ViewerProtocol.isFileTarget(value) && value.kind === "artifact" && value.artifact.url === null;
}

function isReference(value: unknown): value is HostedArtifactReference {
  return isPlainObject(value) && Object.keys(value).length === 2 && typeof value.request_id === "string" &&
    /^[0-9a-f]{32}$/.test(value.request_id) && isArtifactTarget(value.target);
}

function outputReference<Kind extends string>(value: unknown, id: string, kinds: readonly Kind[]): value is HostedArtifactReference<Kind> {
  return isReference(value) && value.request_id === id && kinds.some((kind) => value.target.artifact.kind === kind);
}

function readResult(reply: Record<string, unknown>, done: Exit, directory: string, id: string): HostedCapabilityResult {
  const selected = capability(reply.capability);
  const route = routeSelector(reply.route);
  const { status, dispatch } = reply;
  if (dispatch !== null && dispatch !== "not_dispatched" && dispatch !== "dispatched" && dispatch !== "unknown") throw invalidReply(done);
  const run = reply.run === null ? null : runPath(directory, id, reply.run);
  const invocationId = nullableText(reply.invocation_id, INVOCATION_ID);
  const attempt = nullableCount(reply.attempt);
  if ((run === null) !== (invocationId === null) || (run === null) !== (attempt === null)) throw invalidReply(done);
  const ceilingUsd = nullableMoney(reply.ceiling_usd);
  const observation: Observation = {
    requestId: id, run, invocationId, attempt, route, dispatch, ceilingUsd,
    chargedUsd: nullableMoney(reply.charged_usd), forecast: forecast(reply.forecast),
  };
  if (status === "ok" && run !== null && invocationId !== null && attempt !== null && route !== null && ceilingUsd !== null &&
      isPlainObject(reply.outputs) && reply.error === null) {
    const success = { ...observation, status, run, invocationId, attempt, route, ceilingUsd, error: null } as const;
    if (selected === "image.generate" && reply.data === null &&
        outputReference(reply.outputs.image, id, ["image/png", "image/svg+xml", "image/gif"] as const)) {
      return { ...success, capability: selected, outputs: { image: reply.outputs.image }, data: null };
    }
    if (selected === "video.generate" && isPlainObject(reply.data) && outputReference(reply.outputs.video, id, ["video/mp4"] as const)) {
      const facts = readVideoFacts(reply.data.facts, done);
      return { ...success, capability: selected, outputs: { video: reply.outputs.video }, data: { facts } };
    }
  }
  if (reply.outputs === null && reply.data === null) {
    const unavailable = { ...observation, capability: selected, outputs: null, data: null };
    if ((status === "pending" || status === "recoverable" || status === "cancelled") && reply.error === null) {
      return { ...unavailable, status, error: null };
    }
    if (status === "refused" || status === "failed" || status === "uncertain") {
      return { ...unavailable, status, error: callFailure(reply.error) };
    }
  }
  throw invalidReply(done);
}

function readVideoFacts(value: unknown, done: Exit): HostedVideoFacts {
  if (!isPlainObject(value) || !positiveInt(value.width) || !positiveInt(value.height) ||
      !isMoney(value.duration_seconds) || !isMoney(value.fps)) throw invalidReply(done);
  return { width: value.width, height: value.height, duration_seconds: value.duration_seconds, fps: value.fps };
}

function readResolution(reply: Record<string, unknown>, done: Exit, directory: string): HostedFileResolution {
  if (reply.status === "refused") {
    return { status: "refused", localPath: null, target: null, reason: null, error: callFailure(reply.error) };
  }
  if (reply.status !== "ok" || !isArtifactTarget(reply.target) || reply.error !== null) throw invalidReply(done);
  const path = nullableText(reply.local_path);
  if (path !== null && (!isAbsolute(path) || localPath(directory, relative(directory, path)) !== path)) throw invalidReply(done);
  return { status: "ok", localPath: path, target: reply.target, reason: nullableText(reply.reason), error: null };
}
