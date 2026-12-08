/** Serve one hosted FX invocation on a short, private Unix socket. */
import { mkdtemp, realpath, rm } from "node:fs/promises";
import { createServer, type Socket } from "node:net";
import { join } from "node:path";
import { AdapterCall, AdapterServer } from "./adapter.js";
import type { HostedImageAdapter, HostedImageRequest } from "./hosted-calls.js";
import {
  CANCELLED, frame, FrameReader, type Id, INTERNAL, INVALID_PARAMS,
  isPlainObject, LOAD_FAILED, METHOD_NOT_FOUND, parseMessage, validId,
} from "./protocol.js";
import { socketRoot } from "./socket.js";

const CAPABILITY = "image.generate";
const ADAPTER = "host#adapter";
/** One setup, up to six transmissions of one small text request, and shutdown. */
const MAX_INBOUND_BYTES = 256 * 1024;

interface HostedAdapterSocket {
  readonly path: string;
  close(): Promise<void>;
}

/** The dedicated listener makes concurrent approvals and recovery independent. */
export async function openHostedAdapter(
  adapter: HostedImageAdapter,
  route: string,
  live: boolean,
  networkAllowed: boolean,
): Promise<HostedAdapterSocket> {
  let root = await realpath(socketRoot());
  // Resolving the temporary directory can add a prefix on macOS.
  if (Buffer.byteLength(join(root, "fx-call-XXXXXX", "s")) > 103) root = await realpath("/tmp");
  const temporary = await mkdtemp(join(root, "fx-call-"));
  const path = join(temporary, "s");
  const sockets = new Set<Socket>();
  const server = createServer((socket) => {
    sockets.add(socket);
    socket.once("close", () => sockets.delete(socket));
    serve(socket, adapter, route, live, networkAllowed);
  });
  server.maxConnections = 1;
  const close = async () => {
    for (const socket of sockets) socket.destroy();
    if (server.listening) await new Promise<void>((done) => server.close(() => done()));
    await rm(temporary, { recursive: true, force: true });
  };
  try {
    await new Promise<void>((resolve, reject) => {
      server.once("error", reject);
      server.listen(path, () => {
        server.removeListener("error", reject);
        resolve();
      });
    });
    // A broken listener ends the connection. FX retains the operation's own evidence.
    server.on("error", () => { void close().catch(() => undefined); });
    return { path, close };
  } catch (error) {
    await close();
    throw error;
  }
}

function serve(
  socket: Socket,
  adapter: HostedImageAdapter,
  route: string,
  live: boolean,
  networkAllowed: boolean,
): void {
  const reader = new FrameReader();
  const server = new AdapterServer({ errorText: () => "the application adapter could not answer" });
  let loading: { id: Id; controller: AbortController } | undefined;
  let loaded = false;
  let ending = false;
  let received = 0;

  const reply = (id: Id, body: object) => {
    if (!socket.destroyed) socket.write(frame({ jsonrpc: "2.0", id, ...body }));
  };
  const refuse = (id: Id, code: number, message: string) => reply(id, { error: { code, message } });
  const finish = () => {
    loading?.controller.abort();
    loading = undefined;
    server.close();
  };

  async function load(id: Id): Promise<void> {
    const check = { id, controller: new AbortController() };
    loading = check;
    try {
      const ready = adapter.check === undefined || await adapter.check(check.controller.signal) === true;
      if (loading !== check) return;
      if (ready) {
        loaded = true;
        reply(id, {
          result: { adapter: { version: adapter.version, capabilities: { [CAPABILITY]: "request" } }, closure: [] },
        });
      } else {
        refuse(id, LOAD_FAILED, "the application adapter needs setup");
      }
    } catch {
      if (loading === check) refuse(id, LOAD_FAILED, "the application adapter could not verify setup");
    } finally {
      if (loading === check) loading = undefined;
    }
  }

  function receive(message: unknown): void {
    if (!isPlainObject(message) || message.jsonrpc !== "2.0") {
      socket.destroy();
      return;
    }
    if (message.method === "$/cancel" && isPlainObject(message.params) && validId(message.params.id)) {
      if (loading?.id === message.params.id) {
        const check = loading;
        loading = undefined;
        check.controller.abort();
        refuse(check.id, CANCELLED, "the engine ended the adapter setup check");
      } else {
        server.cancel(message.params.id);
      }
      return;
    }
    if (message.method === "exit" && ending) {
      socket.end();
      return;
    }
    if (!validId(message.id)) {
      socket.destroy();
      return;
    }
    const id = message.id;
    switch (message.method) {
      case "adapter.load":
        if (loaded || loading !== undefined || ending || !isTarget(message.params)) {
          refuse(id, INVALID_PARAMS, "the application adapter could not be loaded");
        } else {
          void load(id);
        }
        return;
      case "adapter.send": {
        if (!live || !loaded || ending || server.pending !== 0 ||
            !isPlainObject(message.params) || !isTarget(message.params.adapter)) {
          refuse(id, INVALID_PARAMS, "the application adapter cannot send this call");
          return;
        }
        const controller = new AbortController();
        try {
          const call = new AdapterCall(message.params, { signal: controller.signal });
          const request = imageRequest(call, route, networkAllowed);
          server.start(
            id,
            { method: "adapter.send", fn: () => adapter.send(request), call, controller, name: ADAPTER },
            (replyBody) => reply(id, replyBody),
          );
        } catch {
          refuse(id, INVALID_PARAMS, "the application adapter received an invalid image request");
        }
        return;
      }
      case "shutdown":
        ending = true;
        finish();
        reply(id, { result: null });
        return;
      default:
        refuse(id, METHOD_NOT_FOUND, "the application adapter does not serve this operation");
    }
  }

  socket.on("data", (bytes: Buffer) => {
    received += bytes.length;
    if (received > MAX_INBOUND_BYTES) {
      socket.destroy();
      return;
    }
    try {
      for (const body of reader.push(bytes)) receive(parseMessage(body));
      if (reader.broken !== null) socket.destroy();
    } catch {
      socket.destroy();
    }
  });
  socket.on("error", () => socket.destroy());
  socket.once("close", finish);
}

function isTarget(value: unknown): boolean {
  return isPlainObject(value) && value.path === "host" && value.attribute === "adapter";
}

function imageRequest(call: AdapterCall, route: string, networkAllowed: boolean): HostedImageRequest {
  const { prompt, size, background } = call.request;
  if (call.capability !== CAPABILITY || call.route.id !== route ||
      typeof prompt !== "string" || (size !== undefined && typeof size !== "string") ||
      (background !== undefined && background !== "auto" && background !== "opaque" && background !== "transparent")) {
    throw new TypeError("expected a hosted text-to-image request");
  }
  return {
    capability: CAPABILITY, route: call.route, key: call.key, attempt: call.attempt,
    request: {
      prompt,
      ...(size === undefined ? {} : { size }),
      ...(background === undefined ? {} : { background }),
    },
    networkAllowed, signal: call.signal,
  };
}
