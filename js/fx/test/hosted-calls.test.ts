// The hosted-call SDK against an offline engine and against a process that breaks the reply contract.
import { describe, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout } from "node:timers/promises";
import { adapter, Fx, FxError, HostedCalls, type HostedRouteBinding } from "../src/index.js";
import { SLOW, temporaryFolder, testEngine } from "./support.js";

const unix = process.platform !== "win32";
const engine = testEngine();
const node = spawnSync("node", ["--version"]).status === 0;
const authority = "test-account";
const requestId = "a".repeat(32);
const route = "img-a@acme";
const builtInRoute = "openai/gpt-image-2.5-sunburst@openrouter";
const prompt = "Draw a lantern\n${{ inputs.literal }}";
// Synthetic 2×2 RGB PNG, with a single opaque colour in both rows.
const image = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAEElEQVR4nGPQiFoARAwQCgAd5gSJoVLBMgAAAABJRU5ErkJggg==",
  "base64",
);

function fixture(prefix: string, binary: string) {
  const folder = temporaryFolder(prefix);
  chmodSync(folder.path, 0o700);
  const directory = realpathSync(folder.path);
  const options = {
    authority,
    directory,
    env: { GRIDA_FX_BIN: binary, GRIDA_FX_NETWORK: "off" as const },
  };
  return { ...folder, options };
}

async function waitFor<T>(check: () => T | undefined): Promise<T> {
  const deadline = Date.now() + 10_000;
  for (;;) {
    const found = check();
    if (found !== undefined) return found;
    if (Date.now() >= deadline) throw new Error("hosted call did not reach its expected boundary");
    await setTimeout(10);
  }
}

describe.skipIf(!unix || engine === null)("hosted image calls from the SDK", () => {
  test("previews without dispatch and recovers the one accepted image from a new client", async () => {
    const { options, cleanup } = fixture("hosted-call", engine!);
    const dispatched: {
      route: string;
      prompt: string;
      size: string | undefined;
      attempt: number;
      networkAllowed: boolean;
    }[] = [];
    const setupSignals: AbortSignal[] = [];
    let lowReads = 0;
    let highReads = 0;
    class Forecast {
      get lowUsd(): number { lowReads += 1; return 0.01; }
      get highUsd(): number { highReads += 1; return 0.02; }
    }
    let release = () => {};
    const block = new Promise<void>((resolve) => { release = resolve; });
    const accepted: string[] = [];
    const client = new HostedCalls({
      ...options,
      adapter: {
        version: 1,
        forecast: new Forecast(),
        features: ["exact_size"],
        check: (signal) => { setupSignals.push(signal); return true; },
        send: async ({ route, request, attempt, networkAllowed }) => {
          dispatched.push({ route: route.id, prompt: request.prompt, size: request.size, attempt, networkAllowed });
          await block;
          return { outcome: "answered", files: { image: { bytes: image, kind: "image/png" } }, costUsd: 0.01 };
        },
      },
    });
    let pending: Promise<unknown> | undefined;
    try {
      writeFileSync(join(options.directory, "fx.yaml"), "not an FX project");
      const preview = await client.prepare({ route, prompt, size: "2x2" });
      expect(preview).toMatchObject({ status: "planned", route, forecast: { lowUsd: 0.01, highUsd: 0.02 } });
      expect(dispatched).toEqual([]);
      expect([lowReads, highReads]).toEqual([1, 1]);
      expect(setupSignals.map((signal) => signal.aborted)).toEqual([true]);
      expect(existsSync(join(options.directory, ".fx"))).toBe(false);
      if (preview.status !== "planned") throw new Error("expected a prepared image call");

      const approval = {
        requestId,
        maxUsd: 0.02,
        onAccepted: ({ invocationId }: { invocationId: string }) => {
          accepted.push(invocationId);
          approval.requestId = "b".repeat(32);
        },
      };
      const started = client.start(preview, approval);
      pending = started;
      await Promise.race([
        waitFor(() => accepted.length === 1 && dispatched.length === 1 ? true : undefined),
        started.then((result) => { throw new Error(`call ended before the adapter replied (${result.status})`); }),
      ]);
      expect(dispatched).toEqual([{ route, prompt, size: "2x2", attempt: 1, networkAllowed: false }]);
      expect(setupSignals.map((signal) => signal.aborted)).toEqual([true, false]);
      const reloaded = new HostedCalls(options);
      const whilePending = await reloaded.status(requestId);
      expect(whilePending).toMatchObject({ status: "uncertain", requestId, invocationId: accepted[0] });
      const duplicate = await client.start(preview, { requestId, maxUsd: 0.02 });
      expect(duplicate).toMatchObject({ status: "uncertain", invocationId: accepted[0] });
      expect(dispatched).toHaveLength(1);

      release();
      expect(await started).toMatchObject({ status: "ok", requestId });
      expect(setupSignals.map((signal) => signal.aborted)).toEqual([true, true]);
      const recovered = await reloaded.status(requestId);
      expect(recovered).toMatchObject({ status: "ok", requestId, invocationId: accepted[0], chargedUsd: 0.01 });
      const artifact = recovered.artifact;
      if (artifact === null) throw new Error("expected the original saved image");
      expect(readFileSync(artifact)).toEqual(image);
      expect(dispatched).toHaveLength(1);

      const foreign = new HostedCalls({ ...options, authority: "another-account" });
      expect(await foreign.status(requestId)).toMatchObject({
        status: "refused", error: { code: "request_unknown" }, artifact: null,
      });
    } finally {
      release();
      await pending?.catch(() => undefined);
      cleanup();
    }
  }, SLOW);

  test("matches FX's Unicode whitespace and ASCII case for the ambient offline switch", async () => {
    const { options, cleanup } = fixture("hosted-network", engine!);
    const before = process.env.GRIDA_FX_NETWORK;
    const dispatched: boolean[] = [];
    try {
      for (const [index, value] of ["\u0085oFf\u0085", "\ufeffoff"].entries()) {
        process.env.GRIDA_FX_NETWORK = value;
        const client = new HostedCalls({
          ...options, env: { GRIDA_FX_BIN: options.env.GRIDA_FX_BIN },
          adapter: {
            version: 1,
            forecast: { lowUsd: 0.01, highUsd: 0.02 },
            send: ({ networkAllowed }) => {
              dispatched.push(networkAllowed);
              return { outcome: "answered", files: { image }, costUsd: 0.01 };
            },
          },
        });
        if (before === undefined) delete process.env.GRIDA_FX_NETWORK;
        else process.env.GRIDA_FX_NETWORK = before;
        const preview = await client.prepare({ route, prompt });
        if (preview.status !== "planned") throw new Error("expected a prepared image call");
        expect(await client.start(preview, { requestId: String(index).repeat(32), maxUsd: 0.02 }))
          .toMatchObject({ status: "ok" });
      }
      expect(dispatched).toEqual([false, true]);
    } finally {
      if (before === undefined) delete process.env.GRIDA_FX_NETWORK;
      else process.env.GRIDA_FX_NETWORK = before;
      cleanup();
    }
  }, SLOW);

  test("resolves a built-in selector and uses only its explicitly selected credential", async () => {
    const { options, cleanup } = fixture("hosted-selector", engine!);
    try {
      const ambient = { ...options, env: { ...options.env, OPENROUTER_API_KEY: "synthetic-ambient-key" } };
      const missing = await new HostedCalls(ambient).prepare({ route: builtInRoute, prompt });
      expect(missing).toMatchObject({
        status: "refused", setup: "required", route: builtInRoute, error: { code: "setup_required" },
      });
      if (missing.forecast === null) throw new Error("expected a forecast before provider setup");
      const client = new HostedCalls({
        ...ambient, credentials: { provider: "openrouter", apiKey: "synthetic-approved-key" },
      });
      const preview = await client.prepare({ route: builtInRoute, prompt });
      expect(preview).toMatchObject({ status: "planned", setup: "configured", route: builtInRoute });
      if (preview.status !== "planned") throw new Error("expected the built-in FX route to plan");
      expect(preview.forecast.highUsd).toBeGreaterThan(0);
      expect(preview.forecast).toEqual(missing.forecast);
      const offline = await client.start(preview, { requestId, maxUsd: preview.forecast.highUsd });
      expect(offline).toMatchObject({ status: "refused", error: { code: "execution_unavailable" }, artifact: null });
      expect(existsSync(join(options.directory, ".fx"))).toBe(false);
    } finally {
      cleanup();
    }
  }, SLOW);

  test("aborts the app's in-flight callback and retains its accepted operation", async () => {
    const { options, cleanup } = fixture("hosted-cancel", engine!);
    const cancel = new AbortController();
    const reason = new Error("stop this image call");
    let providerSignal: AbortSignal | undefined;
    let accepted: string | undefined;
    let pending: Promise<unknown> | undefined;
    const client = new HostedCalls({
      ...options,
      adapter: {
        version: 1,
        forecast: { lowUsd: 0.01, highUsd: 0.02 },
        send: ({ signal }) => {
          providerSignal = signal;
          return new Promise((resolve) => {
            const stop = () => resolve({ outcome: "failed", reason: "host stopped the exchange", retryable: false });
            if (signal.aborted) stop();
            else signal.addEventListener("abort", stop, { once: true });
          });
        },
      },
    });
    try {
      const preview = await client.prepare({ route, prompt });
      if (preview.status !== "planned") throw new Error("expected a prepared image call");
      const started = client.start(preview, {
        requestId, maxUsd: 0.02, signal: cancel.signal,
        onAccepted: (receipt) => { accepted = receipt.invocationId; },
      });
      pending = started;
      await Promise.race([
        waitFor(() => providerSignal === undefined || accepted === undefined ? undefined : providerSignal),
        started.then((result) => { throw new Error(`call ended before cancellation (${result.status})`); }),
      ]);
      cancel.abort(reason);
      await expect(started).rejects.toBe(reason);
      expect(providerSignal?.aborted).toBe(true);
      expect(await new HostedCalls(options).status(requestId)).toMatchObject({
        status: "uncertain", requestId, invocationId: accepted, artifact: null,
      });
    } finally {
      cancel.abort(reason);
      await pending?.catch(() => undefined);
      cleanup();
    }
  }, SLOW);
});

const SCRIPT = `#!/usr/bin/env node
const fs = require("node:fs");
const path = require("node:path");
let input = "";
process.stdin.setEncoding("utf8");
process.stdin.on("data", chunk => { input += chunk; });
process.stdin.on("end", () => {
  const credentials = {
    openai: Boolean(process.env.OPENAI_API_KEY),
    openrouter: Boolean(process.env.OPENROUTER_API_KEY),
    fal: Boolean(process.env.FAL_KEY),
  };
  fs.appendFileSync(path.join(__dirname, "calls.jsonl"), JSON.stringify({ args: process.argv.slice(2), input: JSON.parse(input), credentials }) + "\\n");
  const reply = JSON.parse(fs.readFileSync(path.join(__dirname, "reply.json"), "utf8"));
  process.stdout.write(reply.stdout);
  process.exitCode = reply.status ?? 0;
});
`;

function fake() {
  const folder = temporaryFolder("hosted-fake");
  chmodSync(folder.path, 0o700);
  const directory = realpathSync(folder.path);
  const binary = join(directory, "engine");
  const reply = join(directory, "reply.json");
  const dump = join(directory, "calls.jsonl");
  writeFileSync(binary, SCRIPT, { mode: 0o700 });
  return {
    ...folder,
    options: { directory, authority, env: { GRIDA_FX_BIN: binary, GRIDA_FX_NETWORK: "off" as const } },
    reply: (stdout: string, status = 0) => writeFileSync(reply, JSON.stringify({ stdout, status })),
    requests: (): {
      args: string[];
      input: { kind: string; adapter_socket?: string; bindings?: Record<string, unknown>[] };
      credentials: { openai: boolean; openrouter: boolean; fal: boolean };
    }[] => existsSync(dump) ? readFileSync(dump, "utf8").trim().split("\n").map((line) => JSON.parse(line)) : [],
  };
}

const response = {
  kind: "fx-host-call-result-v1", status: "planned", capability: "image.generate", route, cache: null,
  run: null, invocation_id: null, artifact: null, output: null, charged_usd: null, ceiling_usd: null,
  forecast: { low_usd: 0.01, high_usd: 0.02, unpriced_calls: 0 }, stand_in: false, error: null,
  request_id: null, plan_id: "b".repeat(64), attempt: null, setup: "verified",
};

describe.skipIf(!unix || !node)("hosted capability binding scope", () => {
  test("sends only the relevant bindings before applying the 32 KiB request cap", async () => {
    const engine = fake();
    const dispatch = () => { throw new Error("the test engine must never dispatch"); };
    const video = adapter({ version: 1, jobs: ["video.generate"], submit: dispatch, collect: dispatch });
    const pictures = adapter({ version: 1, requests: ["image.generate"], send: dispatch });
    const selected = {
      route: { capability: "video.generate", route: "motion-a@acme", features: ["text_to_video"] },
      adapter: video,
    } as const;
    const alternate = { capability: "video.generate", route: "alibaba/wan-3.0@gg" } as const;
    const unrelated: HostedRouteBinding[] = Array.from({ length: 40 }, (_, index) => ({
      route: {
        capability: "image.generate", route: `image-${index}@acme`,
        contract: { provider_options: { acme: { label: "x".repeat(1024) } } },
      },
      adapter: pictures,
    }));
    const selectedWire = { route: selected.route, adapter_version: 1, adapter_kind: "job" };
    const request = { capability: selected.route.capability, route: selected.route.route, inputs: { prompt } };
    const client = new Fx({ host: {
      ...engine.options, bindings: [
        ...unrelated,
        { capability: "image.generate", route: builtInRoute, credentials: {
          provider: "openrouter", apiKey: "synthetic-unrelated-key",
        } },
        selected, alternate,
      ],
    } });
    const reply = {
      kind: "fx-host-call-result-v2", capability: "video.generate", route: request.route, request_id: null,
      forecast: response.forecast, run: null, invocation_id: null, attempt: null, ceiling_usd: null,
      charged_usd: null, outputs: null, data: null, dispatch: null, error: null,
    };
    try {
      engine.reply(`${JSON.stringify({ ...reply, status: "ok", routes: [] })}\n`);
      expect(await client.routes.list("video.generate")).toEqual([]);
      engine.reply(`${JSON.stringify({ ...reply, status: "estimated" })}\n`);
      await expect(client.calls.estimate(request)).resolves.toMatchObject({ status: "estimated" });
      engine.reply(`${JSON.stringify({
        ...reply, status: "refused", request_id: requestId,
        error: { code: "budget_required", message: "synthetic budget refusal" },
      })}\n`, 1);
      await expect(client.calls.start(request, { requestId, maxUsd: 0 })).resolves.toMatchObject({ status: "refused" });
      await expect(client.routes.list("image.generate")).rejects.toThrow("exceeds 32 KiB");

      const requests = engine.requests();
      expect(requests.map(({ args, input }) => ({ args, kind: input.kind }))).toEqual([
        { args: ["call-host"], kind: "list" },
        { args: ["call-host"], kind: "estimate" },
        { args: ["call-host"], kind: "start" },
      ]);
      expect(requests.map(({ input }) => input.bindings)).toEqual([
        [selectedWire, alternate],
        [selectedWire],
        [{ ...selectedWire, adapter_socket: expect.any(String) }],
      ]);
    } finally {
      engine.cleanup();
    }
  }, SLOW);
});

describe.skipIf(!unix || !node)("hosted call reply validation", () => {
  test("reports unknown versions, malformed fields, and extra protocol replies without retrying", async () => {
    const engine = fake();
    const client = new HostedCalls(engine.options);
    const invalid = [
      "truncated reply\n",
      `${JSON.stringify({ ...response, kind: "fx-host-call-result-v9" })}\n`,
      `${JSON.stringify({ ...response, plan_id: "missing" })}\n`,
      `${JSON.stringify({ ...response, forecast: { low_usd: 0.01, high_usd: "0.02", unpriced_calls: 0 } })}\n`,
      `${JSON.stringify(response)}\n${JSON.stringify(response)}\n`,
      `${JSON.stringify({ ...response, padding: "x".repeat(40 * 1024) })}\n`,
    ];
    try {
      for (const reply of invalid) {
        engine.reply(reply);
        await expect(client.prepare({ route, prompt })).rejects.toBeInstanceOf(FxError);
      }
      expect(engine.requests().map(({ input }) => input.kind)).toEqual(invalid.map(() => "prepare"));
    } finally {
      engine.cleanup();
    }
  }, SLOW);

  test("removes its adapter socket after both a result and a protocol error", async () => {
    const engine = fake();
    const client = new HostedCalls({
      ...engine.options,
      adapter: {
        version: 1,
        forecast: { lowUsd: 0.01, highUsd: 0.02 },
        send: () => { throw new Error("the fake must never call this adapter"); },
      },
    });
    try {
      engine.reply(`${JSON.stringify(response)}\n`);
      expect(await client.prepare({ route, prompt })).toMatchObject({ status: "planned", route });
      engine.reply("truncated reply\n");
      await expect(client.prepare({ route, prompt })).rejects.toBeInstanceOf(FxError);
      const sockets = engine.requests().map(({ input }) => input.adapter_socket);
      expect(sockets).toHaveLength(2);
      for (const socket of sockets) {
        if (socket === undefined) throw new Error("the engine did not receive a callback socket");
        expect(existsSync(socket)).toBe(false);
      }
    } finally {
      engine.cleanup();
    }
  }, SLOW);

  test("requires the route and ceiling on a completed reply", async () => {
    const engine = fake();
    const client = new HostedCalls(engine.options);
    const run = `.fx/host-calls/${requestId}/run`;
    const completed = {
      ...response, status: "ok", setup: null, request_id: requestId, invocation_id: "c".repeat(16),
      attempt: 1, run, artifact: `${run}/outputs/image.png`, charged_usd: 0.01, ceiling_usd: 0.02,
    };
    try {
      for (const field of ["route", "ceiling_usd"]) {
        engine.reply(`${JSON.stringify({ ...completed, [field]: null })}\n`);
        await expect(client.status(requestId)).rejects.toBeInstanceOf(FxError);
      }
      engine.reply(`${JSON.stringify(completed)}\n`);
      expect(await client.status(requestId)).toMatchObject({ status: "ok", route, ceilingUsd: 0.02 });
    } finally {
      engine.cleanup();
    }
  }, SLOW);

  test("cleans up the adapter socket before waiting for an acceptance observer", async () => {
    const engine = fake();
    const client = new HostedCalls({
      ...engine.options,
      adapter: {
        version: 1,
        forecast: { lowUsd: 0.01, highUsd: 0.02 },
        send: () => { throw new Error("the fake must never call this adapter"); },
      },
    });
    const blocked = Promise.withResolvers<void>();
    const observed = Promise.withResolvers<void>();
    const failure = new Error("could not deliver receipt");
    let settled: Promise<unknown> | undefined;
    try {
      engine.reply(`${JSON.stringify(response)}\n`);
      const preview = await client.prepare({ route, prompt });
      if (preview.status !== "planned") throw new Error("expected a prepared image call");
      const identity = { request_id: requestId, invocation_id: "c".repeat(16), attempt: 1, run: `.fx/host-calls/${requestId}/run` };
      engine.reply([
        JSON.stringify({ kind: "fx-host-call-accepted-v1", ...identity }),
        JSON.stringify({
          ...response, ...identity, status: "ok", setup: null,
          artifact: `${identity.run}/outputs/image.png`, charged_usd: 0.01, ceiling_usd: 0.02,
        }),
        "",
      ].join("\n"));
      settled = client.start(preview, {
        requestId, maxUsd: 0.02,
        onAccepted: async () => {
          observed.resolve();
          await blocked.promise;
          throw failure;
        },
      }).catch((error: unknown) => error);
      await observed.promise;
      await waitFor(() => {
        const socket = engine.requests().find(({ input }) => input.kind === "start")?.input.adapter_socket;
        return socket !== undefined && !existsSync(socket) ? true : undefined;
      });
      blocked.resolve();
      expect(await settled).toBe(failure);
      expect(engine.requests().map(({ input }) => input.kind)).toEqual(["prepare", "start"]);
    } finally {
      blocked.resolve();
      await settled;
      engine.cleanup();
    }
  }, SLOW);

  test("refuses a credential for the wrong provider before starting the engine", async () => {
    const engine = fake();
    const before = process.env.FAL_KEY;
    try {
      process.env.FAL_KEY = "synthetic-unselected-key";
      const options = { ...engine.options, env: { ...engine.options.env, OPENAI_API_KEY: "synthetic-legacy-key" } };
      const wrong = new HostedCalls({ ...options, credentials: { provider: "openai", apiKey: "synthetic-wrong-key" } });
      await expect(wrong.prepare({ route: builtInRoute, prompt })).rejects.toBeInstanceOf(TypeError);
      expect(engine.requests()).toEqual([]);

      let providerReads = 0;
      const approved = new HostedCalls({
        ...options,
        credentials: {
          get provider() { return ++providerReads === 1 ? "openrouter" : "openai"; },
          apiKey: "synthetic-approved-key",
        },
      });
      engine.reply(`${JSON.stringify({ ...response, route: builtInRoute, setup: "configured" })}\n`);
      expect(await approved.prepare({ route: builtInRoute, prompt })).toMatchObject({ status: "planned" });
      const calls = engine.requests();
      expect(calls).toHaveLength(1);
      expect(providerReads).toBe(1);
      expect(calls[0]?.credentials).toEqual({ openai: false, openrouter: true, fal: false });
      expect(JSON.stringify(calls[0]?.input)).not.toContain("synthetic-approved-key");
    } finally {
      if (before === undefined) delete process.env.FAL_KEY;
      else process.env.FAL_KEY = before;
      engine.cleanup();
    }
  }, SLOW);
});
