/** One provider exchange on the authenticated FX worker callback. */
import { createHash } from "node:crypto";
import { constants } from "node:fs";
import { open, realpath, unlink, type FileHandle } from "node:fs/promises";
import { join } from "node:path";
import { isPlainObject, parseMessage } from "./protocol.js";

const DIGEST = /^[a-f0-9]{64}$/;
const ID = /^[a-f0-9]{32}$/;
const MAX_REQUEST_BYTES = 256 * 1024;
const MAX_RESPONSE_BYTES = 512 * 1024 * 1024;
const OPENROUTER = "https://openrouter.ai";
const OPENROUTER_ROUTES = new Set([
  "alibaba/wan-3.0@openrouter",
  "google/veo-3.1@openrouter",
  "google/gemini-omni-1.2-flash@openrouter",
]);

/** The FX-built request approved for one operation. Start the exchange inside the host's
 * current credential check. Apply the given signal and use a transport with redirects disabled. */
export interface FxHostProviderExchange {
  readonly operationId: string;
  readonly capability: string;
  readonly route: string;
  readonly callKey: string;
  readonly attempt: number;
  readonly stage: "submit" | "collect";
  readonly method: "GET" | "POST";
  readonly url: string;
  readonly headers: Readonly<Record<string, string>>;
  readonly body: Uint8Array | null;
  readonly maxResponseBytes: number;
  readonly signal: AbortSignal;
}

/** Return `not_sent` only when the provider could not have received the request. A thrown
 * error leaves the send uncertain. The host owns authentication and performs one exchange.
 * Return response evidence free of credential values, including any echoed by the provider. */
export type FxHostTransport = (exchange: FxHostProviderExchange) =>
  Response | { readonly phase: "not_sent"; readonly kind: "refused" | "connect" | "timeout" } |
  Promise<Response | { readonly phase: "not_sent"; readonly kind: "refused" | "connect" | "timeout" }>;

export function supportsHostTransport(capability: string, route: string): boolean {
  return capability === "video.generate" && OPENROUTER_ROUTES.has(route);
}

interface SpoolFile { name: string; size: number; digest: string }

interface Exchange {
  operationId: string;
  operationKind: "call" | "workflow" | "direct";
  recovery: boolean;
  capability: string;
  route: string;
  binding: string;
  callKey: string;
  attempt: number;
  stage: "submit" | "collect";
  method: "GET" | "POST";
  url: string;
  headers: Readonly<Record<string, string>>;
  timeout: number;
  maxResponseBytes: number;
  id: string;
  body: SpoolFile | null;
}

function boundedInteger(value: unknown, min: number, max: number): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= min && value <= max;
}

export function readExchange(value: unknown): Exchange {
  if (!isPlainObject(value) || typeof value.operation_id !== "string" || !ID.test(value.operation_id) ||
      (value.operation_kind !== "call" && value.operation_kind !== "workflow" && value.operation_kind !== "direct") ||
      typeof value.recovery !== "boolean" || typeof value.capability !== "string" || typeof value.route !== "string" ||
      !supportsHostTransport(value.capability, value.route) || typeof value.binding !== "string" || !DIGEST.test(value.binding) ||
      typeof value.call_key !== "string" || !DIGEST.test(value.call_key) || !boundedInteger(value.attempt, 1, 6) ||
      typeof value.exchange_id !== "string" || !ID.test(value.exchange_id) || typeof value.url !== "string" ||
      value.lane !== "provider" || value.authenticate !== true || !boundedInteger(value.timeout_ms, 1, 15 * 60 * 1000) ||
      !boundedInteger(value.max_response_bytes, 1, MAX_RESPONSE_BYTES)) throw new TypeError();

  const url = new URL(value.url);
  if (url.origin !== OPENROUTER || url.href !== value.url || url.username || url.password || url.hash) throw new TypeError();
  const { stage, method } = value;
  if (stage === "submit" && method === "POST") {
    if (value.recovery || url.pathname !== "/api/v1/videos" || url.search) throw new TypeError();
  } else if (stage === "collect" && method === "GET") {
    const match = /^\/api\/v1\/videos\/(?!models(?:\/|$))[A-Za-z0-9_-]{1,128}(\/content)?$/.exec(url.pathname);
    if (match === null || url.search !== (match[1] === undefined ? "" : "?index=0")) throw new TypeError();
  } else {
    throw new TypeError();
  }

  const headers: Record<string, string> = {};
  if (!Array.isArray(value.headers) || value.headers.length > 3) throw new TypeError();
  for (const pair of value.headers) {
    if (!Array.isArray(pair) || pair.length !== 2) throw new TypeError();
    const [name, text] = pair as unknown[];
    if (typeof name !== "string" || !["accept", "accept-encoding", "content-type"].includes(name) ||
        Object.hasOwn(headers, name) || typeof text !== "string" || !/^[\x20-\x7e]{1,160}$/.test(text)) throw new TypeError();
    headers[name] = text;
  }
  headers["accept-encoding"] = "identity";

  let body: SpoolFile | null = null;
  if (method === "POST") {
    const descriptor = value.body;
    if (!isPlainObject(descriptor) || descriptor.name !== `${value.exchange_id}.request` ||
        !boundedInteger(descriptor.size, 1, MAX_REQUEST_BYTES) || typeof descriptor.digest !== "string" ||
        !DIGEST.test(descriptor.digest) || (descriptor.content_type !== undefined &&
        descriptor.content_type !== "application/json")) throw new TypeError();
    body = { name: descriptor.name, size: descriptor.size, digest: descriptor.digest };
    headers["content-type"] = "application/json";
  } else if (value.body !== null) throw new TypeError();
  return {
    operationId: value.operation_id, operationKind: value.operation_kind, recovery: value.recovery,
    capability: value.capability, route: value.route, binding: value.binding, callKey: value.call_key,
    attempt: value.attempt, stage, method, url: value.url, headers: Object.freeze(headers),
    timeout: value.timeout_ms, maxResponseBytes: value.max_response_bytes, id: value.exchange_id, body,
  };
}

async function readPrivateFile(path: string, maximum: number, kind: "body" | "record" = "body"): Promise<Buffer> {
  if (await realpath(path) !== path) throw new TypeError();
  const file = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
  try {
    const stat = await file.stat();
    const forbiddenModes = kind === "body" ? 0o077 : 0o022;
    if (!stat.isFile() || (stat.mode & forbiddenModes) !== 0 || stat.nlink !== 1 || stat.size > maximum ||
        (process.getuid !== undefined && stat.uid !== process.getuid())) throw new TypeError();
    const bytes = Buffer.alloc(stat.size + 1);
    let offset = 0;
    while (offset < bytes.length) {
      const part = await file.read(bytes, offset, bytes.length - offset, offset);
      if (part.bytesRead === 0) break;
      offset += part.bytesRead;
    }
    if (offset !== stat.size) throw new TypeError();
    return bytes.subarray(0, offset);
  } finally {
    await file.close();
  }
}

interface DirectOperation {
  readonly id: string;
  readonly recovery: boolean;
  readonly capability: string;
  readonly route: string;
  readonly ceiling: string | null;
}

export type { DirectOperation };

export async function verifyAttachedExchange(scope: string, exchange: Exchange): Promise<void> {
  const path = join(scope, "operations", `${exchange.operationId}.json`);
  const receipt = parseMessage(await readPrivateFile(path, 16 * 1024 * 1024, "record"));
  if (!isPlainObject(receipt) || receipt.id !== exchange.operationId || receipt.kind !== exchange.operationKind ||
      !isPlainObject(receipt.recovery)) throw new TypeError();
  const recovery = receipt.recovery;
  if (receipt.kind === "call") {
    if (recovery.capability !== exchange.capability || recovery.route !== exchange.route ||
        recovery.binding !== exchange.binding) throw new TypeError();
  } else {
    const routes = isPlainObject(recovery.bindings) ? recovery.bindings[exchange.capability] : undefined;
    if (!isPlainObject(routes) || routes[exchange.route] !== exchange.binding) throw new TypeError();
  }
}

export async function verifyDirectExchange(directory: string, authority: string, direct: DirectOperation, exchange: Exchange): Promise<void> {
  if (exchange.operationId !== direct.id || exchange.operationKind !== "direct" || exchange.recovery !== direct.recovery ||
      exchange.capability !== direct.capability || exchange.route !== direct.route) throw new TypeError();
  const folder = join(directory, ".fx", "host-calls", direct.id);
  const [accepted, reservation] = await Promise.all(["accepted.json", "reservation.json"].map(async (name) =>
    parseMessage(await readPrivateFile(join(folder, name), 128 * 1024, "record"))));
  const expectedAuthority = createHash("sha256").update(JSON.stringify(["fx-host-call-authority-v1", authority])).digest("hex");
  if (!isPlainObject(accepted) || accepted.kind !== "fx-host-call-accepted-v2" || accepted.request_id !== direct.id ||
      !isPlainObject(reservation) || reservation.authority !== expectedAuthority ||
      reservation.capability !== direct.capability || reservation.route !== direct.route ||
      (direct.ceiling !== null && reservation.ceiling !== Math.round(Number(direct.ceiling) * 1e6)) ||
      !isPlainObject(reservation.disposition) || reservation.disposition.kind !== "admitted" ||
      reservation.disposition.binding !== exchange.binding) throw new TypeError();
}

const exchangeError = (phase: "not_sent" | "after_send", kind: string) =>
  ({ error: { phase, kind, reason: "the host could not complete the provider exchange" } });

async function requestBody(exchange: Exchange, directory: string): Promise<Buffer | null> {
  if (exchange.body === null) return null;
  const { name, size, digest } = exchange.body;
  const bytes = await readPrivateFile(join(directory, name), size);
  if (bytes.length !== size || createHash("sha256").update(bytes).digest("hex") !== digest) throw new TypeError();
  if (exchange.stage === "submit") {
    const value = parseMessage(bytes);
    const names = ["model", "prompt", "duration", "resolution", "aspect_ratio"];
    if (!isPlainObject(value) || value.model !== exchange.route.slice(0, -"@openrouter".length) ||
        typeof value.prompt !== "string" || Object.keys(value).some((name) => !names.includes(name))) throw new TypeError();
  }
  return bytes;
}

export async function providerExchange(exchange: Exchange, directory: string, transport: FxHostTransport, signal: AbortSignal): Promise<object> {
  const controller = new AbortController();
  const abort = () => controller.abort();
  if (signal.aborted) abort();
  else signal.addEventListener("abort", abort, { once: true });
  const timeout = setTimeout(abort, exchange.timeout);
  try {
    return await performExchange(exchange, directory, transport, controller.signal);
  } finally {
    clearTimeout(timeout);
    signal.removeEventListener("abort", abort);
  }
}

async function performExchange(exchange: Exchange, directory: string, transport: FxHostTransport, deadline: AbortSignal): Promise<object> {
  let body: Buffer | null;
  try {
    body = await requestBody(exchange, directory);
    deadline.throwIfAborted();
  } catch {
    return exchangeError("not_sent", "refused");
  }
  try {
    const result = await transport({
      operationId: exchange.operationId, capability: exchange.capability, route: exchange.route,
      callKey: exchange.callKey, attempt: exchange.attempt, stage: exchange.stage,
      method: exchange.method, url: exchange.url, headers: exchange.headers, body,
      maxResponseBytes: exchange.maxResponseBytes, signal: deadline,
    });
    if (!(result instanceof Response)) {
      if (result.phase === "not_sent" && ["refused", "connect", "timeout"].includes(result.kind)) {
        return exchangeError("not_sent", result.kind);
      }
      return exchangeError("after_send", "other");
    }
    if (result.redirected || result.url !== "" && result.url !== exchange.url || result.status < 200 || result.status > 599) {
      await result.body?.cancel();
      return exchangeError("after_send", "other");
    }
    const headers = ["content-type", "retry-after", "x-request-id"].flatMap((name) => {
      const value = result.headers.get(name);
      return value !== null && /^[\x20-\x7e]{1,256}$/.test(value) ? [[name, value]] : [];
    });
    const file = await spoolResponse(exchange, directory, result, deadline);
    if (file === undefined) return exchangeError("after_send", "too_large");
    return { status: result.status, headers, body: file };
  } catch {
    return exchangeError("after_send", deadline.aborted ? "timeout" : "other");
  }
}

async function spoolResponse(exchange: Exchange, directory: string, response: Response, signal: AbortSignal): Promise<SpoolFile | null | undefined> {
  if (response.body === null) return null;
  const announced = response.headers.get("content-length");
  if (announced !== null && Number(announced) > exchange.maxResponseBytes) {
    await response.body.cancel();
    return undefined;
  }
  const name = `${exchange.id}.response`;
  const path = join(directory, name);
  const reader = response.body.getReader();
  const abort = () => { void reader.cancel().catch(() => undefined); };
  signal.addEventListener("abort", abort, { once: true });
  let file: FileHandle | undefined;
  let complete = false;
  try {
    signal.throwIfAborted();
    file = await open(path, "wx", 0o600);
    let size = 0;
    const hash = createHash("sha256");
    for (;;) {
      const { value, done } = await reader.read();
      signal.throwIfAborted();
      if (done) break;
      size += value.byteLength;
      if (size > exchange.maxResponseBytes) return undefined;
      hash.update(value);
      await file.writeFile(value);
    }
    complete = true;
    return { name, size, digest: hash.digest("hex") };
  } finally {
    signal.removeEventListener("abort", abort);
    await reader.cancel().catch(() => undefined);
    reader.releaseLock();
    await file?.close();
    if (!complete && file !== undefined) await unlink(path).catch(() => undefined);
  }
}
