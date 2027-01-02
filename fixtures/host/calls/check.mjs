// Run by tools/check_host_calls.py alongside the installed npm packages.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import { copyFileSync, existsSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";
import { setTimeout } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { adapter, binary, Fx, HostedCalls } from "@grida/fx";
import { fixtureAdapters } from "./adapters.mjs";
import { checkLosingCollector } from "./check-contention.mjs";
import { checkRequestFailures } from "./check-failure.mjs";

const self = fileURLToPath(import.meta.url);
const { routes } = JSON.parse(readFileSync(new URL("./routes.json", import.meta.url)));
const authority = "acme-fixture";
const video = {
  capability: "video.generate", route: "motion-b@acme-jobs",
  inputs: { prompt: "A turning lantern", duration: 1.001 },
};
const gif = {
  capability: "image.generate", route: "image-a@acme",
  inputs: { prompt: "A blinking lantern", output_format: "gif" },
};
const requestId = (number) => number.toString(16).padStart(32, "0");
const approve = (number, maxUsd = 1) => ({ requestId: requestId(number), maxUsd });
const directory = (name) => mkdtempSync(join(process.cwd(), `sdk-${name}-`));
const jsonLines = (path) => readFileSync(path, "utf8").split("\n").filter(Boolean).map((line) => JSON.parse(line));
const trace = (state) => {
  const log = join(state, "provider.jsonl");
  return existsSync(log) ? jsonLines(log) : [];
};
const methodNames = (state) => trace(state).map(({ method }) => method);

function client(state, options = {}) {
  const adapters = fixtureAdapters(state, options.version, options);
  const bindings = (options.routes ?? routes).map((route) => ({
    route,
    adapter: route.capability === "video.generate" ? adapters.motionJobs : adapters.pictures,
  }));
  return new Fx({ host: {
    directory: state, authority: options.authority ?? authority,
    bindings: options.offline ? [] : [...bindings, ...(options.additionalBindings ?? [])],
    env: { GRIDA_FX_BIN: options.bin, GRIDA_FX_NETWORK: "off" },
  } });
}

function observeWire(state) {
  const bin = join(state, "watch-engine.mjs");
  const log = join(state, "wire.jsonl");
  // Forward the original bytes to a fresh, real installed engine. The proxy can
  // see any extra prepare or estimate that the SDK might send before start.
  writeFileSync(bin, `#!/usr/bin/env node
import { appendFileSync, readFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
const args = process.argv.slice(2);
const input = readFileSync(0);
const { version, kind, call, request_id, max_usd, plan_id } = JSON.parse(input);
appendFileSync(${JSON.stringify(log)}, JSON.stringify({
  args, version, kind, call, request_id, max_usd, has_plan: plan_id !== undefined,
}) + "\\n");
const done = spawnSync(${JSON.stringify(binary())}, args, { input });
if (done.error) throw done.error;
process.stdout.write(done.stdout);
process.stderr.write(done.stderr);
process.exitCode = done.status ?? 1;
`, { mode: 0o755 });
  return { bin, hit: () => jsonLines(log) };
}

async function verifyFile(fx, result, port, extension, python) {
  assert.equal(result.status, "ok", JSON.stringify(result));
  const reference = result.outputs[port];
  const bytes = readFileSync(new URL(`./source.${extension}`, import.meta.url));
  const digest = createHash("sha256").update(bytes).digest("hex");
  assert.equal(reference.request_id, result.requestId);
  const { name, kind, digest: recordedDigest, size } = reference.target.artifact;
  assert.equal(name, `${port}.${extension}`);
  assert.equal(kind, port === "image" ? `image/${extension}` : "video/mp4");
  assert.equal(recordedDigest, digest);
  assert.equal(size, bytes.length);
  const resolved = await fx.calls.resolveFile(result.requestId, reference);
  assert.equal(resolved.status, "ok", JSON.stringify(resolved));
  assert.deepEqual(readFileSync(resolved.localPath), bytes);
  if (extension === "mp4") {
    assert.deepEqual(result.data.facts, { width: 64, height: 48, duration_seconds: 1.001, fps: 29.97003 });
  } else if (extension === "gif") {
    const check = spawnSync(python, [fileURLToPath(new URL("./media.py", import.meta.url)), "check", resolved.localPath]);
    assert.equal(check.status, 0, check.stderr?.toString() ?? String(check.error));
  }
  return resolved.localPath;
}

async function direct(python) {
  for (const [request, port, extension, lowUsd, highUsd] of [
    [video, "video", "mp4", 0.2, 0.4], [gif, "image", "gif", 0.02, 0.04],
  ]) {
    const state = directory(extension);
    const wire = observeWire(state);
    const approval = approve(1);
    let receipt;
    const started = await client(state, { bin: wire.bin }).calls.start(request, {
      ...approval, onAccepted: (accepted) => { receipt = accepted; },
    });
    assert.deepEqual(wire.hit(), [{
      args: ["call-host"], version: 2, kind: "start", call: request,
      request_id: approval.requestId, max_usd: "1", has_plan: false,
    }]);
    const offline = client(state, { offline: true });
    const file = await verifyFile(offline, started, port, extension, python);
    assert.equal(receipt.requestId, started.requestId);
    assert.equal(receipt.invocationId, started.invocationId);
    assert.equal(receipt.run, started.run);
    const observed = await offline.calls.status(approval.requestId);
    assert.deepEqual(observed.outputs, started.outputs);
    const methods = port === "video" ? ["submit", "collect"] : ["send"];
    const repricedRoutes = routes.map((route) => ({ ...route, price: { usd: 2 } }));
    const replay = await client(state, { routes: repricedRoutes }).calls.start(request, approval);
    assert.equal(replay.invocationId, started.invocationId);
    assert.deepEqual(replay.outputs, started.outputs);
    const conflict = await client(state).calls.start(request, { ...approval, maxUsd: 0.9 });
    assert.equal(conflict.status, "refused", JSON.stringify(conflict));
    assert.deepEqual(methodNames(state), methods);
    assert.ok(trace(state).every(({ route, attempt }) => route === request.route && attempt === 1));
    console.log(`SDK start → ${started.status} · ${started.route} · ${basename(file)} · USD ${started.chargedUsd}`);

    const estimateState = directory(`estimate-${extension}`);
    const preview = await client(estimateState).calls.estimate(request);
    assert.equal(preview.status, "estimated", JSON.stringify(preview));
    assert.equal(preview.route, request.route);
    assert.deepEqual([preview.forecast.lowUsd, preview.forecast.highUsd], [lowUsd, highUsd]);
    assert.equal(existsSync(join(estimateState, ".fx")), false);
    assert.deepEqual(trace(estimateState), []);
    const tooLow = await client(estimateState, { routes: repricedRoutes }).calls.start(request, approve(2, highUsd));
    assert.equal(tooLow.status, "refused", JSON.stringify(tooLow));
    assert.equal(tooLow.dispatch, "not_dispatched", JSON.stringify(tooLow));
    assert.equal(tooLow.run, null);
    assert.deepEqual(trace(estimateState), []);
    console.log(`SDK estimate → ${preview.status} · ${preview.route} · USD ${lowUsd}–${highUsd}`);
  }
}

async function webpExport() {
  const state = directory("webp");
  const fx = client(state);
  const request = {
    capability: "image.generate", route: "image-b@acme",
    inputs: { prompt: "A folded kite" }, export: { format: "webp", quality: 85 },
  };
  const estimate = await fx.calls.estimate(request);
  assert.equal(estimate.status, "estimated", JSON.stringify(estimate));
  assert.equal(estimate.forecast.highUsd, 0.01);
  const started = await fx.calls.start(request, approve(1));
  assert.equal(started.status, "ok", JSON.stringify(started));
  const offline = client(state, { offline: true });
  const observed = await offline.calls.status(requestId(1));
  assert.deepEqual(observed.outputs, started.outputs);
  const ref = observed.outputs.image;
  const artifact = ref.target.artifact;
  assert.deepEqual([artifact.kind, artifact.name], ["image/webp", "image.webp"]);
  const resolved = await offline.calls.resolveFile(requestId(1), ref);
  assert.equal(resolved.status, "ok", JSON.stringify(resolved));
  const bytes = readFileSync(resolved.localPath);
  assert.equal(bytes.toString("ascii", 8, 12), "WEBP");
  assert.equal(artifact.size, bytes.length);
  assert.equal(artifact.digest, createHash("sha256").update(bytes).digest("hex"));
  const changed = { ...request, export: { format: "webp" } };
  const conflict = await fx.calls.start(changed, approve(1));
  assert.equal(conflict.status, "refused", JSON.stringify(conflict));
  assert.deepEqual(methodNames(state), ["send"]);
  assert.ok(!("export" in trace(state)[0].request) && !("quality" in trace(state)[0].request));
  const invalid = directory("animated-png");
  const apng = client(invalid, { animated: true });
  const failed = await apng.calls.start(request, approve(1));
  for (const outcome of [failed, await apng.calls.status(requestId(1)), await apng.calls.collect(requestId(1))]) {
    assert.equal(outcome.status, "failed", JSON.stringify(outcome));
    assert.equal(outcome.error.code, "export_failed");
    assert.equal(outcome.dispatch, "dispatched");
    assert.equal(outcome.chargedUsd, 0.01);
  }
  assert.deepEqual(methodNames(invalid), ["send"]);
  console.log("SDK local WebP → one PNG request · verified offline output · settings bound to request ID");
}

async function applicationResolution(python, grida) {
  const request = { ...video, inputs: { ...video.inputs, resolution: "64x48" } };
  const route = {
    ...routes.find((entry) => entry.route === video.route),
    price: {
      unit: "second", max_units: 10, low_usd: 0.03, high_usd: 0.2, by: "resolution",
      tiers: { "720p": { low_usd: 0.04, high_usd: 0.11 } },
    },
  };
  const project = directory("cli-exact-resolution");
  for (const name of ["fx.yaml", "adapters.mjs", "source.mp4"]) {
    copyFileSync(new URL(`./${name}`, import.meta.url), join(project, name));
  }
  writeFileSync(join(project, "routes.json"), JSON.stringify({ fx: "routes/v1", routes: [route] }));
  const call = (...flags) => {
    const done = spawnSync(grida, [
      "fx", "call", request.capability, "--route", request.route,
      "--prompt", request.inputs.prompt, "--duration", String(request.inputs.duration),
      "--resolution", request.inputs.resolution, "--json", ...flags,
    ], { cwd: project, encoding: "utf8", timeout: 60_000 });
    assert.equal(done.status, 0, done.stderr ?? String(done.error));
    return JSON.parse(done.stdout);
  };
  const cliEstimate = call("--dry-run");
  assert.equal(cliEstimate.status, "planned", JSON.stringify(cliEstimate));
  assert.deepEqual(cliEstimate.forecast, { low_usd: 0.03003, high_usd: 0.2002, unpriced_calls: 0 });
  assert.equal(existsSync(join(project, ".fx")), false);
  assert.deepEqual(trace(project), []);

  const cliStarted = call("--live", "--max-usd", "1", "--out", "lantern.mp4");
  assert.equal(cliStarted.status, "ok", JSON.stringify(cliStarted));
  assert.deepEqual(methodNames(project), ["submit", "collect"]);
  assert.equal(trace(project)[0].request.resolution, "64x48");
  assert.deepEqual(readFileSync(join(project, "lantern.mp4")), readFileSync(join(project, "source.mp4")));

  const estimateState = directory("estimate-exact-resolution");
  const estimate = await client(estimateState, { routes: [route] }).calls.estimate(request);
  assert.equal(estimate.status, "estimated", JSON.stringify(estimate));
  assert.equal(estimate.route, request.route);
  assert.deepEqual(estimate.forecast, {
    lowUsd: cliEstimate.forecast.low_usd,
    highUsd: cliEstimate.forecast.high_usd,
    unpricedCalls: cliEstimate.forecast.unpriced_calls,
  });
  assert.equal(existsSync(join(estimateState, ".fx")), false);
  assert.deepEqual(trace(estimateState), []);

  const state = directory("start-exact-resolution");
  const wire = observeWire(state);
  const approval = approve(1);
  const result = await client(state, { bin: wire.bin, routes: [route] }).calls.start(request, approval);
  assert.deepEqual(wire.hit(), [{
    args: ["call-host"], version: 2, kind: "start", call: request,
    request_id: approval.requestId, max_usd: "1", has_plan: false,
  }]);
  assert.deepEqual(methodNames(state), ["submit", "collect"]);
  assert.equal(trace(state)[0].request.resolution, "64x48");
  await verifyFile(client(state, { offline: true }), result, "video", "mp4", python);
  console.log(`Application 64x48 forecast → CLI planned · SDK estimated · USD ${estimate.forecast.lowUsd}–${estimate.forecast.highUsd}`);
  console.log("Application 64x48 output → CLI ok · SDK ok · one hosted start · verified MP4");
}

async function invalidRequests() {
  const state = directory("unsupported");
  const fx = client(state);
  const choices = await fx.routes.list("video.generate");
  assert.deepEqual(choices.map(({ route, modelId, features }) => ({ route, modelId, features })), [
    { route: video.route, modelId: "acme/motion-b", features: ["text_to_video"] },
  ]);
  const unsupported = await fx.calls.start({ ...gif, route: "image-b@acme" }, approve(1));
  assert.equal(unsupported.status, "refused", JSON.stringify(unsupported));
  assert.match(unsupported.error.message, /gif_output/);
  const wrongInput = { ...video, inputs: { ...video.inputs, background: "transparent" } };
  const wire = observeWire(state);
  const invalid = await client(state, { bin: wire.bin }).calls.start(wrongInput, approve(2));
  assert.equal(invalid.status, "refused", JSON.stringify(invalid));
  assert.deepEqual(wire.hit().map(({ call }) => call), [wrongInput]);
  const duplicate = await client(state, { routes: [routes[0], ...routes] }).calls.start(video, approve(3));
  assert.equal(duplicate.status, "refused", JSON.stringify(duplicate));
  const webp = { format: "webp" };
  for (const [index, request] of [
    { ...video, export: webp },
    { ...gif, export: webp },
    ...[null, { ...webp, quality: 101 }, { ...webp, quality: null }, { format: "jpeg" }].map(
      (settings) => ({ ...gif, inputs: { prompt: "A kite" }, export: settings }),
    ),
  ].entries()) {
    const denied = await fx.calls.start(request, approve(4 + index));
    assert.equal(denied.status, "refused", JSON.stringify(denied));
    assert.equal(denied.dispatch, "not_dispatched");
  }
  assert.deepEqual(trace(state), []);

  const racing = directory("admission-race");
  const racers = client(racing);
  const [low, sufficient] = await Promise.all([
    racers.calls.start(video, approve(7, 0)), racers.calls.start(video, approve(7, 1)),
  ]);
  assert.equal(low.status, "refused", JSON.stringify(low));
  if (low.dispatch === "not_dispatched") {
    assert.equal(sufficient.status, "refused", JSON.stringify(sufficient));
    assert.deepEqual(trace(racing), []);
  } else {
    assert.equal(sufficient.status, "ok", JSON.stringify(sufficient));
    assert.deepEqual(methodNames(racing), ["submit", "collect"]);
  }

  const declined = directory("before-submission");
  const refused = await client(declined, { refuse: true }).calls.start(video, approve(1));
  assert.equal(refused.status, "refused", JSON.stringify(refused));
  assert.equal(refused.dispatch, "not_dispatched");
  const repeat = await client(declined).calls.start(video, approve(1));
  assert.equal(repeat.dispatch, "not_dispatched");
  assert.deepEqual(trace(declined), []);

  const unpriced = directory("unpriced");
  const withoutPrice = routes.map(({ price, ...route }) => route);
  const unknown = client(unpriced, { routes: withoutPrice });
  const estimate = await unknown.calls.estimate(video);
  assert.equal(estimate.status, "estimated", JSON.stringify(estimate));
  assert.equal(estimate.forecast.unpricedCalls, 1);
  const noFunds = await unknown.calls.start(video, approve(1, 0));
  assert.equal(noFunds.status, "refused", JSON.stringify(noFunds));
  assert.equal(noFunds.dispatch, "not_dispatched");
  assert.deepEqual(trace(unpriced), []);
  const authorized = await unknown.calls.start(video, approve(2, 0.2));
  assert.equal(authorized.status, "ok", JSON.stringify(authorized));
  assert.deepEqual(methodNames(unpriced), ["submit", "collect"]);
}

async function interruptVideo(state) {
  // A killed SDK cannot clean up its listener. Confine its sockets to a unique,
  // short directory so the parent can remove them after the simulated crash.
  const sockets = mkdtempSync("/tmp/fx-call-check-");
  const child = spawn(process.execPath, [self, "interrupt", state], {
    env: { ...process.env, TMPDIR: sockets }, stdio: ["ignore", "ignore", "inherit"],
  });
  const exited = once(child, "exit");
  try {
    // The fixture reports the first collect only after it receives the retained handle.
    const deadline = Date.now() + 20_000;
    while (!methodNames(state).includes("collect") && Date.now() < deadline && child.exitCode === null) {
      await setTimeout(25);
    }
    assert.deepEqual(methodNames(state), ["submit", "collect"]);
  } finally {
    child.kill("SIGKILL");
    await exited;
    rmSync(sockets, { recursive: true, force: true });
  }
  const offline = client(state, { offline: true });
  const recoveredId = requestId(1);
  let status = await offline.calls.status(recoveredId);
  const deadline = Date.now() + 20_000;
  while (status.status === "pending" && Date.now() < deadline) {
    await setTimeout(25);
    status = await offline.calls.status(recoveredId);
  }
  assert.equal(status.status, "recoverable", JSON.stringify(status));
  return { offline, status };
}

async function verifyRecovery(state, offline, status, final, python) {
  assert.equal(final.status, "ok", JSON.stringify(final));
  assert.equal(final.requestId, status.requestId);
  assert.equal(final.run, status.run);
  assert.equal(final.attempt, status.attempt);
  assert.equal(status.ceilingUsd, 1);
  assert.equal(final.ceilingUsd, status.ceilingUsd);
  assert.deepEqual(methodNames(state), ["submit", "collect", "collect"]);
  const events = jsonLines(join(final.run, "events.jsonl"));
  assert.equal(events.filter(({ event }) => event === "budget_settled").length, 1);
  return verifyFile(offline, final, "video", "mp4", python);
}

async function scopedBindings(python) {
  const state = directory("unrelated-binding");
  const { offline, status } = await interruptVideo(state);
  const additionalBindings = [{ capability: "image.generate", route: "unavailable@openrouter" }];
  // The unrelated contracts exceed the request cap when sent together.
  const unrelated = Array.from({ length: 40 }, (_, index) => ({
    capability: "image.generate", route: `unused-${index}@acme`,
    contract: { provider_options: { acme: { label: "x".repeat(1024) } } },
  }));
  const scoped = client(state, { routes: [...routes, ...unrelated], additionalBindings });
  const listed = await scoped.routes.list("video.generate");
  assert.deepEqual(listed.map(({ route }) => route), [video.route]);
  const motion = routes.find(({ route }) => route === video.route);
  const duplicate = client(state, { routes: [motion, motion], additionalBindings });
  await assert.rejects(duplicate.routes.list("video.generate"), { code: "ambiguous_binding" });
  const conflicting = await duplicate.calls.collect(status.requestId);
  assert.equal(conflicting.status, "refused", JSON.stringify(conflicting));
  assert.equal(conflicting.error.code, "ambiguous_binding");
  assert.deepEqual(methodNames(state), ["submit", "collect"]);

  const final = await scoped.calls.collect(status.requestId);
  await verifyRecovery(state, offline, status, final, python);
  console.log("SDK scope → listed and recovered the video beside 41 unrelated image bindings");
}

async function largeRouteList() {
  const state = directory("large-route-list");
  const declarations = Array.from({ length: 150 }, (_, index) => ({
    capability: "image.generate", route: `image-${index}@acme`,
  }));
  const listed = await client(state, { routes: declarations }).routes.list("image.generate");
  assert.deepEqual(new Set(listed.map(({ route }) => route)), new Set(declarations.map(({ route }) => route)));
  assert.deepEqual(trace(state), []);
  console.log(`SDK route list → ${listed.length} admitted image routes · zero dispatches`);
}

async function admittedRouteFacts(python) {
  const state = directory("admitted-route-facts");
  const { offline, status } = await interruptVideo(state);
  const plan = join(status.run, "plan.json");
  const saved = join(state, "retained-plan.json");
  renameSync(plan, saved);
  try {
    const refused = await client(state).calls.collect(status.requestId);
    assert.equal(refused.status, "refused", JSON.stringify(refused));
    assert.equal(refused.error.code, "recovery_unavailable");
    assert.equal((await offline.calls.status(status.requestId)).status, "recoverable");
    assert.deepEqual(methodNames(state), ["submit", "collect"]);
    console.log("SDK collect with missing plan → refused · retained job is still recoverable");
  } finally {
    renameSync(saved, plan);
  }

  // Feature facts do not enter the route fingerprint or adapter contract. The
  // compatible binding can still collect work admitted with the original facts.
  const updated = routes.map((entry) => entry.route === video.route
    ? { ...entry, features: entry.features.filter((feature) => feature !== "text_to_video") }
    : entry);
  const reopened = client(state, { routes: updated });
  const current = await reopened.routes.list("video.generate");
  assert.deepEqual(current[0].features, []);
  const final = await reopened.calls.collect(status.requestId);
  await verifyRecovery(state, offline, status, final, python);
  console.log("SDK admitted route → recovered after removing current text_to_video · one submission, one settlement");
}

async function competingCollector(python) {
  const state = directory("competing-collector");
  const { offline, status } = await interruptVideo(state);
  const route = routes.find((entry) => entry.route === video.route);
  let collections = 0;
  const jobs = adapter({
    version: 1, jobs: ["video.generate"],
    submit: () => { throw new Error("recovery must not submit"); },
    collect: () => {
      collections++;
      return { outcome: "unreachable", reason: "fixture collection unavailable" };
    },
  });
  await checkLosingCollector(state, authority, status.requestId, route, async () => {
    const winner = client(state, { routes: [], additionalBindings: [{ route, adapter: jobs }] });
    assert.equal((await winner.calls.collect(status.requestId)).status, "recoverable");
    assert.equal(collections, 1);
  });
  const final = await client(state).calls.collect(status.requestId);
  await verifyRecovery(state, offline, status, final, python);
  console.log("SDK stale collector → refused after a second invocation · original job recovered on retry");
}

async function recovery(python) {
  const state = directory("recover");
  const { offline, status } = await interruptVideo(state);
  const recoveredId = status.requestId;
  const wrongScope = client(state, { authority: "different" });
  for (const result of [await wrongScope.calls.status(recoveredId), await wrongScope.calls.collect(recoveredId)]) {
    assert.equal(result.status, "refused", JSON.stringify(result));
    assert.equal(result.run, null);
    assert.equal(result.outputs, null);
  }
  const changed = await client(state, { version: 2 }).calls.collect(recoveredId);
  assert.equal(changed.status, "refused", JSON.stringify(changed));
  assert.deepEqual(methodNames(state), ["submit", "collect"]);
  const reordered = [...routes].reverse();
  reordered[0] = { ...reordered[0], price: { usd: 2 } };
  const reopened = client(state, { routes: reordered });
  const results = await Promise.all([reopened.calls.collect(recoveredId), client(state).calls.collect(recoveredId)]);
  const final = await offline.calls.status(recoveredId);
  assert.equal(final.status, "ok", JSON.stringify({ final, results }));
  assert.ok(results.some(({ status }) => status === "ok"), JSON.stringify(results));
  assert.ok(results.every(({ status }) => status === "ok" || status === "pending"), JSON.stringify(results));
  const path = await verifyRecovery(state, offline, status, final, python);
  assert.throws(() => copyFileSync(path, join(state, "missing", "lantern.mp4")), { code: "ENOENT" });
  await verifyFile(offline, final, "video", "mp4", python);
  const another = await reopened.calls.start(video, approve(2));
  assert.equal(another.status, "ok", JSON.stringify(another));
  const otherFile = await offline.calls.resolveFile(recoveredId, another.outputs.video);
  assert.equal(otherFile.status, "refused", "a file reference cannot be used by a different request");
  console.log(`SDK collect → ok · original request ${recoveredId} · one submission, one settlement`);

  const uncertain = directory("lost-reply");
  const lost = await client(uncertain, { loseReply: true }).calls.start(video, approve(1));
  assert.equal(lost.status, "uncertain", JSON.stringify(lost));
  assert.equal(lost.dispatch, "unknown");
  const retry = client(uncertain);
  for (const result of [await retry.calls.start(video, approve(1)), await retry.calls.collect(requestId(1))]) {
    assert.equal(result.status, "uncertain", JSON.stringify(result));
  }
  assert.deepEqual(methodNames(uncertain), ["submit"]);
}

async function legacyPng() {
  const state = directory("legacy-png");
  const png = readFileSync(new URL("./source.png", import.meta.url));
  let sent = 0;
  const legacy = new HostedCalls({
    directory: state, authority, env: { GRIDA_FX_NETWORK: "off" },
    adapter: {
      version: 1, forecast: { lowUsd: 0.01, highUsd: 0.02 },
      send: () => { sent++; return { outcome: "answered", files: { image: png }, costUsd: 0.01 }; },
    },
  });
  const plan = await legacy.prepare({ route: "image-b@acme", prompt: "A lantern" });
  assert.equal(plan.status, "planned", JSON.stringify(plan));
  assert.equal(sent, 0);
  const approval = approve(1);
  const started = await legacy.start(plan, approval);
  assert.equal(started.status, "ok", JSON.stringify(started));
  assert.deepEqual(readFileSync(started.artifact), png);
  const reopened = new HostedCalls({ directory: state, authority, env: { GRIDA_FX_NETWORK: "off" } });
  assert.equal((await reopened.status(approval.requestId)).artifact, started.artifact);
  assert.equal(sent, 1);
}

if (process.argv[2] === "interrupt") {
  const [, , , state] = process.argv;
  await client(state, { waitForInterruption: true }).calls.start(video, approve(1));
} else {
  const [, , python, grida] = process.argv;
  await direct(python);
  await webpExport();
  await applicationResolution(python, grida);
  await invalidRequests();
  await scopedBindings(python);
  await largeRouteList();
  await admittedRouteFacts(python);
  await competingCollector(python);
  await recovery(python);
  await checkRequestFailures();
  await legacyPng();
  console.log("check_host_calls: installed Node SDK direct wire starts, offline files, recovery and legacy PNG");
}
