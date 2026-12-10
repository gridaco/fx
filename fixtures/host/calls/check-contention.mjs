// Pause a collector at the adapter load handshake so its observed invocation
// becomes stale before it can acquire the run lock.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, realpathSync, rmSync } from "node:fs";
import { createServer } from "node:net";
import { join } from "node:path";
import { binary } from "@grida/fx";

export async function checkLosingCollector(state, authority, requestId, route, runWinner) {
  const { FrameReader, frame, parseMessage } = await import(
    new URL("./protocol.js", import.meta.resolve("@grida/fx"))
  );
  const directory = realpathSync(mkdtempSync("/tmp/fx-collect-race-"));
  const socket = join(directory, "s");
  const server = createServer();
  let engine;
  let exited;
  let peer;
  try {
    server.listen(socket);
    await once(server, "listening");
    const connected = once(server, "connection", { signal: AbortSignal.timeout(10_000) });
    engine = spawn(binary(), ["call-host"], { cwd: state });
    exited = once(engine, "close");
    let output = "";
    engine.stdout.setEncoding("utf8").on("data", (chunk) => { output += chunk; });
    engine.stderr.resume();
    engine.stdin.end(JSON.stringify({
      version: 2, kind: "collect", authority, request_id: requestId,
      bindings: [{ route, adapter_version: 1, adapter_kind: "job", adapter_socket: socket }],
    }));
    [peer] = await connected;
    const reader = new FrameReader();
    const received = (await once(peer, "data", { signal: AbortSignal.timeout(10_000) }))[0];
    const first = reader.push(received).map(parseMessage);
    while (first.length === 0) {
      const [chunk] = await once(peer, "data", { signal: AbortSignal.timeout(10_000) });
      first.push(...reader.push(chunk).map(parseMessage));
    }
    const [load] = first;
    assert.equal(load.method, "adapter.load");
    await runWinner();
    peer.on("data", (chunk) => {
      for (const body of reader.push(chunk)) {
        const request = parseMessage(body);
        if (request.id !== undefined) peer.write(frame({ jsonrpc: "2.0", id: request.id, result: null }));
      }
    });
    peer.write(frame({ jsonrpc: "2.0", id: load.id, result: {
      adapter: { version: 1, capabilities: { "video.generate": "job" } },
      closure: [],
    } }));
    const [code] = await exited;
    assert.equal(code, 1);
    const refusal = JSON.parse(output);
    assert.equal(refusal.status, "refused", output);
    assert.equal(refusal.error.code, "recovery_unavailable");
    assert.equal(refusal.dispatch, "dispatched");
  } finally {
    peer?.destroy();
    engine?.kill();
    await exited?.catch(() => undefined);
    server.close();
    rmSync(directory, { recursive: true, force: true });
  }
}
