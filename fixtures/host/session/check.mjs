// Drives ordinary installed grida commands through the public Node application host.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import {
  appendFileSync, copyFileSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, isAbsolute, join, relative, resolve } from "node:path";
import { setTimeout } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { adapter, Fx } from "@grida/fx";

const self = fileURLToPath(import.meta.url);
const fixture = dirname(self);
const authority = "acme-launcher";
const imageRoute = "ink@acme";
const videoRoute = "motion@acme";
const png = readFileSync(join(fixture, "source.png"));
const video = readFileSync(join(fixture, "source.mp4"));
const childAudit = { leaked: [], input_keys: [], inherited_control_socket: false };
const routeDeclarations = [
  {
    capability: "image.generate", route: imageRoute,
    price: { usd: 0.1 }, features: ["text_to_image", "png_output"],
  },
  {
    capability: "video.generate", route: videoRoute,
    price: { usd: 0.1 }, features: ["text_to_video"],
  },
];

const digest = (bytes) => createHash("sha256").update(bytes).digest("hex");
const record = (state, name, event) => appendFileSync(
  join(state, name), JSON.stringify(event) + "\n", { flush: true },
);
const records = (state, name) => {
  const path = join(state, name);
  return existsSync(path) ? jsonLines(readFileSync(path, "utf8")) : [];
};
const jsonLines = (contents) => contents.trim().split("\n").filter(Boolean).map((line) => JSON.parse(line));
const trace = (state) => records(state, "provider.jsonl");
const journal = (state) => records(state, "launcher.jsonl");
const submissions = (state) => trace(state).filter(({ method }) => method === "submit");
const directory = (name) => mkdtempSync(join(fixture, name + "-"));

function project(name) {
  const folder = directory(name);
  cpSync(join(fixture, "project"), folder, { recursive: true });
  return folder;
}

const env = { ...process.env, GRIDA_FX_NETWORK: "off" };
delete env.GRIDA_FX_HOST;

async function until(check, message) {
  const end = Date.now() + 10_000;
  while (Date.now() < end) {
    const result = await check();
    if (result) return result;
    await setTimeout(20);
  }
  throw new Error(message);
}

function makeClient(state, options = {}) {
  const version = options.version ?? 1;
  const mark = (method, call) => record(state, "provider.jsonl", {
    method, route: call.route.id, attempt: call.attempt, prompt: call.request.prompt,
  });
  const pictures = adapter({
    version,
    requests: ["image.generate"],
    send: async (call) => {
      await options.beforePaid?.();
      mark("send", call);
      return { outcome: "answered", files: { image: png }, costUsd: 0.1 };
    },
  });
  const movies = adapter({
    version,
    jobs: ["video.generate"],
    submit: async (call) => {
      await options.beforePaid?.();
      mark("submit", call);
      return { outcome: "accepted", handle: { key: call.key } };
    },
    collect: async (call) => {
      assert.equal(call.handle.key, call.key);
      mark("collect", call);
      if (options.waitForDisconnect) {
        if (!call.signal.aborted) await once(call.signal, "abort");
        return { outcome: "unreachable", reason: "synthetic launcher ended" };
      }
      if (options.parallel) {
        await until(() => submissions(state).length >= 2, "workflow calls failed to share the ceiling concurrently");
      }
      return { outcome: "answered", files: { video }, costUsd: 0.1 };
    },
  });
  const bindings = routeDeclarations.map((route, index) => ({
    route: index === 0 && options.imageUsd !== undefined ? { ...route, price: { usd: options.imageUsd } } : route,
    adapter: index === 0 ? pictures : movies,
  }));
  return new Fx({ host: {
    directory: state,
    authority: options.authority ?? authority,
    bindings: options.reverse ? [...bindings].reverse() : bindings,
    defaults: { "image.generate": imageRoute, "video.generate": videoRoute },
    env: { GRIDA_FX_BIN: process.env.GRIDA_FX_BIN, GRIDA_FX_NETWORK: "off" },
  } });
}

function confinedLauncher() {
  if (process.platform === "darwin") {
    return ["/usr/bin/sandbox-exec", "-p", "(version 1) (allow default) (deny network-outbound)"];
  }
  assert.equal(process.platform, "linux", "the attached CLI fixture targets macOS and Linux");
  const program = join(fixture, "deny-connect");
  const cc = spawnSync("cc", ["-std=c11", "-Wall", "-Wextra", "-Werror", join(fixture, "deny-connect.c"), "-o", program], {
    encoding: "utf8", timeout: 30_000,
  });
  assert.equal(cc.status, 0, cc.stderr || String(cc.error));
  return [program];
}

function start(args, { cwd, extraEnv = {}, stdio = ["ignore", "pipe", "pipe"] }) {
  const child = spawn(args[0], args.slice(1), { cwd, env: { ...env, ...extraEnv }, stdio });
  const stdout = [];
  const stderr = [];
  child.stdout?.on("data", (chunk) => stdout.push(chunk));
  child.stderr?.on("data", (chunk) => stderr.push(chunk));
  const deadline = new AbortController();
  const result = Promise.race([
    once(child, "close", { signal: deadline.signal }),
    setTimeout(30_000, undefined, { signal: deadline.signal, ref: false }).then(() => {
      if (!deadline.signal.aborted) {
        child.kill("SIGKILL");
        throw new Error("the synthetic CLI launcher did not finish");
      }
    }),
  ]).then(([status, signal]) => ({
    status, signal, stdout: Buffer.concat(stdout).toString(), stderr: Buffer.concat(stderr).toString(),
  })).finally(() => deadline.abort());
  return { child, result };
}

function succeeded(done) {
  assert.equal(done.status, 0, done.stdout + done.stderr);
  return done;
}
function refused(done) {
  assert.ok(done.status > 0, done.stdout + done.stderr);
  return done;
}

function launch(grida, cwd, args, extraEnv = {}) {
  return start([grida, "fx", ...args], { cwd, extraEnv }).result;
}

function makeCallbacks(state, outputDirectory, options = {}) {
  const authorize = async (operation) => {
    record(state, "launcher.jsonl", { event: "linked", id: operation.id, kind: operation.kind, plan: operation.planId });
    const decision = options.authorize ? await options.authorize(operation) : { maxUsd: operation.ceilingUsd ?? 1 };
    record(state, "launcher.jsonl", { event: "decided", id: operation.id, approved: decision !== null });
    return decision;
  };
  const onAccepted = (receipt) => {
    record(state, "launcher.jsonl", { event: "accepted", ...receipt });
  };
  const deliver = ({ id, outputs }) => {
    record(state, "launcher.jsonl", { event: "delivery", id, names: outputs.map(({ name }) => name) });
    mkdirSync(outputDirectory, { recursive: true });
    return Object.fromEntries(outputs.map((output) => {
      const { name, localPath, requestedPath } = output;
      assert.ok(isAbsolute(localPath), "delivery needs an engine-verified local file");
      const bytes = readFileSync(localPath);
      const metadata = output.reference.artifact;
      assert.equal(metadata?.digest, digest(bytes));
      assert.equal(metadata?.size, bytes.length);
      const destination = requestedPath
        ? resolve(options.project ?? outputDirectory, requestedPath)
        : join(outputDirectory, id + "-" + name + "-" + basename(localPath));
      const projectRelative = relative(options.project ?? outputDirectory, destination);
      const outputRelative = relative(outputDirectory, destination);
      const inside = (label) => label !== "" && label !== ".." && !label.startsWith("../") && !isAbsolute(label);
      assert.ok(inside(projectRelative) || inside(outputRelative), "fixture delivery is confined");
      if (!existsSync(destination)) copyFileSync(localPath, destination);
      assert.deepEqual(readFileSync(destination), bytes);
      return [name, destination];
    }));
  };
  return { authorize, onAccepted: options.missAcceptance ? undefined : onAccepted, deliver };
}

async function unavailable(receipt) {
  // A host that cannot open an ID receives no trusted receipt, output, or path.
  let result;
  try {
    result = await receipt;
  } catch {
    return;
  }
  assert.ok(!result?.receipt && !result?.outputs?.length && !Object.keys(result?.paths ?? {}).length, JSON.stringify(result));
}

async function standalone(grida, cwd) {
  const installed = "openai/gpt-image-2.5-sunburst@openrouter";
  const nodes = succeeded(await launch(grida, cwd, ["nodes", "image.generate"]));
  assert.ok(nodes.stdout.includes(installed));
  assert.ok(!nodes.stdout.includes(imageRoute));
  const args = ["call", "image.generate", "--route", installed, "--prompt", "An offline compass", "--dry-run", "--json"];
  succeeded(await launch(grida, cwd, args));
  const unavailable = refused(await launch(grida, cwd, args, { GRIDA_FX_HOST: join(cwd, "absent.sock") }));
  assert.match(unavailable.stderr, /FX host attachment is unavailable/);
  refused(await launch(grida, cwd, ["plan", "poster.yaml", "--check"]));
  console.log("Standalone CLI → built-in estimate works · missing host attachment refuses · application route unavailable");
}

async function direct(grida) {
  const cwd = project("direct");
  const state = directory("direct-state");
  const outputDirectory = join(cwd, "published");
  let session;
  const beforePaid = async () => {
    const lastLink = journal(state).findLast(({ event }) => event === "linked");
    const receipt = (await session.status(lastLink.id)).receipt;
    assert.equal(receipt.id, lastLink.id, "acceptance is readable while the provider is about to dispatch");
    assert.equal(receipt.planId, lastLink.plan);
    assert.equal(receipt.attempt, 1);
  };
  session = await makeClient(state, { beforePaid }).listen(makeCallbacks(state, outputDirectory, { project: cwd }));
  try {
    const nodes = succeeded(await launch(grida, cwd, ["nodes", "image.generate"], session.env));
    assert.ok(nodes.stdout.includes(imageRoute), nodes.stdout);
    const estimate = succeeded(await launch(grida, cwd, [
      "call", "video.generate", "--route", videoRoute, "--prompt", "An estimated lantern",
      "--duration", "1.001", "--dry-run", "--json",
    ], session.env));
    assert.equal(JSON.parse(estimate.stdout).status, "planned");
    assert.deepEqual(journal(state), []);
    assert.deepEqual(trace(state), []);

    // A shell can print any JSON it likes. Its text never becomes an engine receipt.
    const forged = "0".repeat(32);
    const shell = [
      'printf \'%s\\n\' "$FX_FIXTURE_FORGED"',
      '"$FX_FIXTURE_GRIDA" fx call image.generate --prompt "A copper compass" --live --out compass.png --json > first.json',
      '"$FX_FIXTURE_GRIDA" fx call video.generate --prompt "A turning lantern" --duration 1.001 --live --json > second.json',
    ].join("\n");
    const done = succeeded(await start(["/bin/sh", "-eu", "-c", shell], {
      cwd, extraEnv: { ...session.env, FX_FIXTURE_GRIDA: grida,
        FX_FIXTURE_FORGED: JSON.stringify({ kind: "fx-host-call-accepted-v2", request_id: forged }) },
    }).result);
    const forgedRow = JSON.parse(done.stdout);
    const first = JSON.parse(readFileSync(join(cwd, "first.json"), "utf8"));
    const second = JSON.parse(readFileSync(join(cwd, "second.json"), "utf8"));
    assert.equal(forgedRow.request_id, forged);
    assert.deepEqual([first.status, first.route, second.status, second.route], ["ok", imageRoute, "ok", videoRoute]);
    assert.deepEqual(readFileSync(resolve(cwd, first.output)), png);
    assert.deepEqual(readFileSync(resolve(cwd, second.output)), video);
    assert.deepEqual(readFileSync(join(cwd, "compass.png")), png);
    const links = journal(state).filter(({ event }) => event === "linked");
    assert.equal(links.length, 2);
    assert.notEqual(links[0].id, links[1].id);
    assert.deepEqual(journal(state).filter(({ event }) => event === "accepted").map(({ id }) => id), links.map(({ id }) => id));
    assert.deepEqual(trace(state).map(({ method }) => method), ["send", "submit", "collect"]);
    await unavailable(session.status(forged));
    console.log("Attached shell → two ordinary calls · two operation IDs · durable acceptance before send · forged receipt rejected");

    const rerunDelivery = await session.deliver(links[1].id);
    assert.equal(rerunDelivery.status, "ok", JSON.stringify(rerunDelivery));
    assert.deepEqual(trace(state).map(({ method }) => method), ["send", "submit", "collect"]);
    console.log("Attached delivery → explicit --out and verified default path · redelivery caused no provider call");

    const same = [
      "call", "video.generate", "--prompt", "A turning lantern", "--duration", "1.001", "--live", "--json",
    ];
    const reused = JSON.parse(succeeded(await launch(grida, cwd, [...same, "--max-usd", "0"], session.env)).stdout);
    assert.ok(["call", "step"].includes(reused.cache), JSON.stringify(reused));
    assert.equal(reused.charged_usd, 0);
    assert.notEqual(reused.operation_id, second.operation_id);
    assert.deepEqual(readFileSync(resolve(cwd, reused.output)), video);
    assert.deepEqual(trace(state).map(({ method }) => method), ["send", "submit", "collect"]);

    const short = JSON.parse(refused(await launch(grida, cwd, [...same, "--fresh", "--max-usd", "0"], session.env)).stdout);
    assert.equal(short.error.code, "budget_required");
    assert.equal(submissions(state).length, 1);
    const fresh = JSON.parse(succeeded(await launch(grida, cwd, [...same, "--fresh", "--max-usd", "0.10"], session.env)).stdout);
    assert.equal(fresh.cache, "miss");
    assert.equal(fresh.charged_usd, 0.1);
    assert.deepEqual(readFileSync(resolve(cwd, fresh.output)), video);
    assert.deepEqual(trace(state).map(({ method }) => method), ["send", "submit", "collect", "submit", "collect"]);
    console.log("Attached cache → unchanged call reused verified output at zero spend · --fresh required a new ceiling and submitted anew");
  } finally {
    await session.close();
  }
  await standalone(grida, cwd);
}

async function workflows(grida) {
  const cwd = project("workflows");
  const state = directory("workflow-state");
  const outputs = join(cwd, "published");
  let firstPlan;
  let changedPlan;
  let decisions = 0;
  const authorize = (operation) => {
    assert.equal(operation.kind, "workflow");
    assert.ok(operation.planId.length > 0);
    if (++decisions === 1) {
      firstPlan = operation.planId;
      return null;
    }
    if (decisions === 2) {
      changedPlan = operation.planId;
      assert.notEqual(changedPlan, firstPlan);
      return null;
    }
    if (decisions === 3) assert.equal(operation.planId, changedPlan);
    return { maxUsd: operation.ceilingUsd ?? 1 };
  };
  const callbacks = makeCallbacks(state, outputs, { project: cwd, authorize });
  const session = await makeClient(state, { parallel: true }).listen(callbacks);
  try {
    const plan = succeeded(await launch(grida, cwd, ["plan", "poster.yaml", "--check", "--json"], session.env));
    assert.ok(plan.stdout.includes(imageRoute), plan.stdout);
    assert.deepEqual(trace(state), []);
    assert.deepEqual(journal(state), []);

    const command = ["run", "poster.yaml", "--live", "--name", "poster-run", "--no-view", "--deliver", "poster=compass-workflow.png"];
    refused(await launch(grida, cwd, command, session.env));
    assert.deepEqual(trace(state), []);
    const source = join(cwd, "poster.yaml");
    writeFileSync(source, readFileSync(source, "utf8").replace("A copper compass", "A silver compass"));
    refused(await launch(grida, cwd, command, session.env));
    assert.deepEqual(trace(state), []);
    const completed = succeeded(await launch(grida, cwd, command, { ...session.env, GG_API_KEY: "synthetic-withheld-key" }));
    assert.match(completed.stdout, /compass-workflow\.png/);
    assert.deepEqual(readFileSync(join(cwd, "compass-workflow.png")), png);
    const receipt = journal(state).findLast(({ event }) => event === "accepted");
    const replay = await session.deliver(receipt.id);
    assert.equal(replay.status, "ok", JSON.stringify(replay));
    assert.deepEqual(JSON.parse(readFileSync(replay.paths.audit, "utf8")), childAudit);
    assert.deepEqual(readFileSync(replay.paths.poster), png);
    assert.equal(trace(state).length, 1);
    console.log("Attached workflow → offline plan · changed plan required renewed approval · verified named outputs · child received no authority");

    const dynamic = succeeded(await launch(grida, cwd, ["plan", "dynamic.yaml", "--check", "--json"], session.env));
    assert.ok(JSON.parse(dynamic.stdout).pending.some(({ step }) => step === "draw"), dynamic.stdout);
    const dynamicFailed = refused(await launch(grida, cwd, ["run", "dynamic.yaml", "--live", "--no-view"], session.env));
    assert.match(dynamicFailed.stdout + dynamicFailed.stderr, /ungranted@acme/);
    assert.equal(trace(state).length, 1);
    console.log("Attached workflow → dynamic expansion refused an ungranted route before dispatch");

    const parallel = refused(await launch(grida, cwd, [
      "run", "parallel.yaml", "--live", "--name", "bounded", "--max-usd", "0.20", "--no-view",
    ], session.env));
    assert.match(parallel.stdout + parallel.stderr, /budget|ceiling/);
    assert.equal(submissions(state).length, 2);
    assert.equal(trace(state).filter(({ method }) => method === "collect").length, 2);
    const bounded = journal(state).findLast(({ event }) => event === "accepted");
    assert.equal(bounded.ceilingUsd, 0.2);
    const status = await session.status(bounded.id);
    const runFolder = resolve(state, status.receipt.run);
    const events = jsonLines(readFileSync(join(runFolder, "events.jsonl"), "utf8"));
    assert.equal(events.filter(({ event }) => event === "budget_settled").length, 2);
    assert.ok(events.some(({ event }) => event === "budget_refused"));
    assert.equal(events.findLast(({ event }) => event === "run_finished").charged_usd, 0.2);
    console.log("Attached workflow → two concurrent submits and settlements under one USD 0.20 ceiling · third step refused");

    const redirected = project("override");
    copyFileSync(join(redirected, "override.yaml"), join(redirected, "fx.yaml"));
    const before = trace(state).length;
    refused(await launch(grida, redirected, ["run", "poster.yaml", "--live", "--no-view"], session.env));
    assert.equal(existsSync(join(redirected, "override-ran")), false);
    refused(await launch(grida, cwd, ["run", "poster.yaml", "--live", "--no-view", "--routes", "override-routes.json"], session.env));
    assert.equal(trace(state).length, before);
    console.log("Attached workflow → project provider and explicit route-table overrides refused without loading the adapter");
  } finally {
    await session.close();
  }
}

async function sdkWorkflow() {
  const cwd = project("sdk-workflow");
  const state = directory("sdk-workflow-state");
  const client = makeClient(state, { beforePaid: async () => {
    const linked = journal(state).find(({ event }) => event === "linked");
    assert.ok(linked, "the SDK host can save its operation ID before approving");
    const observer = await client.listen({ authorize: () => null });
    try {
      const { receipt } = await observer.status(linked.id);
      assert.equal(receipt.id, linked.id);
      assert.equal(receipt.planId, linked.plan);
    } finally {
      await observer.close();
    }
  } });
  const previous = await client.workflows.prepare("poster.yaml", { cwd });
  assert.equal(previous.ok, true);
  assert.match(previous.hostPlanId, /^[0-9a-f]{64}$/);
  assert.deepEqual(trace(state), []);
  const repriced = await makeClient(state, { imageUsd: 0.12 }).workflows.prepare("poster.yaml", { cwd });
  assert.equal(repriced.ok, true);
  assert.notEqual(repriced.hostPlanId, previous.hostPlanId, "an approved plan also pins its allowance facts");
  const source = join(cwd, "poster.yaml");
  writeFileSync(source, readFileSync(source, "utf8").replace("A copper compass", "A bronze compass"));
  await assert.rejects(client.workflows.run(previous, { name: "sdk-poster", live: true, maxUsd: 0.2 }), /plan changed/);
  assert.deepEqual(trace(state), []);
  const approved = await client.workflows.prepare("poster.yaml", { cwd });
  assert.notEqual(approved.hostPlanId, previous.hostPlanId);
  let receipt;
  let operationId;
  const result = await client.workflows.run(approved, {
    name: "sdk-poster", live: true, maxUsd: 0.2,
    onAuthorize(operation) {
      assert.deepEqual(trace(state), []);
      assert.equal(operation.planId, approved.hostPlanId);
      operationId = operation.id;
      record(state, "launcher.jsonl", { event: "linked", id: operation.id, plan: operation.planId });
    },
    onAccepted(ready) { receipt = ready; },
  });
  assert.equal(result.ok, true, result.stdout);
  assert.equal(receipt.id, operationId);
  assert.equal(receipt.planId, approved.hostPlanId);
  assert.equal(receipt.ceilingUsd, 0.2);
  assert.deepEqual(await result.outputs.poster.read(), png);
  assert.deepEqual(JSON.parse(await result.outputs.audit.read()), childAudit);
  const collected = await client.workflows.collect(operationId);
  assert.deepEqual(collected.receipt, receipt);
  const publisher = await client.listen(makeCallbacks(state, join(cwd, "published")));
  try {
    const delivered = await publisher.deliver(operationId);
    assert.deepEqual(readFileSync(delivered.paths.poster), png);
    assert.deepEqual(JSON.parse(readFileSync(delivered.paths.audit, "utf8")), childAudit);
  } finally {
    await publisher.close();
  }
  assert.deepEqual(trace(state).map(({ method }) => method), ["send"]);
  console.log("Public SDK workflow → repricing and source changes required approval · linked and recorded before dispatch · original ID and output reconciled");
}

async function failedDelivery(grida) {
  const cwd = project("delivery-retry");
  const state = directory("delivery-retry-state");
  const callbacks = makeCallbacks(state, join(cwd, "published"), { project: cwd });
  const client = makeClient(state);
  const session = await client.listen({ ...callbacks, deliver: (details) => {
    callbacks.deliver(details);
    throw new Error("the synthetic launcher lost its delivery acknowledgment");
  } });
  const destination = join(cwd, "compass.png");
  let receipt;
  try {
    const done = refused(await launch(grida, cwd, [
      "call", "image.generate", "--prompt", "A retrievable compass", "--out", "compass.png", "--live", "--json",
    ], session.env));
    assert.match(done.stdout + done.stderr, /deliver|host/);
    assert.deepEqual(readFileSync(destination), png);
    receipt = journal(state).find(({ event }) => event === "accepted");
    assert.ok(receipt);
  } finally {
    await session.close();
  }
  const reopened = await client.listen(callbacks);
  try {
    const retried = await reopened.deliver(receipt.id);
    assert.equal(retried.status, "ok", JSON.stringify(retried));
    assert.equal(retried.paths.image, destination);
    assert.deepEqual(readFileSync(destination), png);
    assert.deepEqual(trace(state).map(({ method }) => method), ["send"]);
    console.log("Attached delivery → lost acknowledgment kept the verified output available across sessions");
  } finally {
    await reopened.close();
  }
}

async function detachedLauncher(grida, state, cwd, kind) {
  const client = makeClient(state, { waitForDisconnect: true });
  const session = await client.listen(makeCallbacks(state, join(cwd, "published"), { missAcceptance: true }));
  try {
    const command = kind === "call"
      ? ["call", "video.generate", "--route", videoRoute, "--prompt", "A turning lantern", "--duration", "1.001", "--live", "--json"]
      : ["run", "recover.yaml", "--live", "--name", "long-job", "--no-view"];
    await launch(grida, cwd, command, session.env);
  } finally {
    await session.close();
  }
}

async function recovery(grida, kind) {
  const cwd = project("recovery");
  const state = directory("recovery-state");
  const socketDirectory = mkdtempSync(join(tmpdir(), "fx-disconnect-"));
  const launched = start([process.execPath, self, grida, "--detached", state, cwd, kind], {
    cwd, extraEnv: { TMPDIR: socketDirectory },
  });
  try {
    await until(() => trace(state).some(({ method }) => method === "collect"), "the first host did not retain its job");
  } finally {
    launched.child.kill("SIGKILL");
    await launched.result;
    rmSync(socketDirectory, { recursive: true, force: true });
  }
  assert.deepEqual(trace(state).map(({ method }) => method), ["submit", "collect"]);
  const pendingLink = journal(state).find(({ event }) => event === "linked");
  assert.ok(pendingLink, "authorization journal missed the operation");
  assert.ok(!journal(state).some(({ event }) => event === "accepted"), "the fixture deliberately missed the notification");

  const outputs = join(cwd, "published");
  const changed = await makeClient(state, { version: 2 }).listen(makeCallbacks(state, outputs));
  try {
    const status = await until(async () => {
      const observed = await changed.status(pendingLink.id);
      const events = records(observed.receipt.run, "events.jsonl");
      return events.some(({ event }) => event === "run_finished" || event === "run_cancelled") ? observed : null;
    }, "the original engine did not disconnect");
    assert.equal(status.receipt.id, pendingLink.id);
    const attempt = await launch(grida, cwd, ["resume", status.receipt.run, "--live", "--recover", "--no-view"], changed.env);
    refused(attempt);
    assert.deepEqual(trace(state).map(({ method }) => method), ["submit", "collect"]);
  } finally {
    await changed.close();
  }

  const resumed = await makeClient(state, { reverse: true }).listen(makeCallbacks(state, outputs));
  try {
    const original = await resumed.status(pendingLink.id);
    assert.equal(original.status, "recoverable", JSON.stringify(original));
    assert.equal(original.receipt.kind, kind);
    const inspect = ["inspect", original.receipt.run, "--json"];
    const wrong = await makeClient(state, { authority: "other-funding" }).listen(makeCallbacks(state, outputs));
    try {
      await unavailable(wrong.status(pendingLink.id));
      await unavailable(wrong.collect(pendingLink.id));
      refused(await launch(grida, cwd, inspect, wrong.env));
    } finally {
      await wrong.close();
    }
    refused(await launch(grida, cwd, inspect));

    const command = ["resume", original.receipt.run, "--live", "--recover", "--no-view"];
    refused(await launch(grida, cwd, command));
    assert.deepEqual(trace(state).map(({ method }) => method), ["submit", "collect"]);
    if (kind === "workflow") {
      succeeded(await launch(grida, cwd, command, resumed.env));
    } else {
      assert.equal((await resumed.collect(pendingLink.id)).status, "ok");
    }
    const stored = await resumed.status(pendingLink.id);
    assert.equal(stored.status, "ok", JSON.stringify(stored));
    assert.equal(stored.receipt.run, original.receipt.run);
    assert.equal(stored.receipt.attempt, original.receipt.attempt);
    assert.equal(stored.receipt.ceilingUsd, original.receipt.ceilingUsd);
    succeeded(await launch(grida, cwd, inspect, resumed.env));
    const delivered = await resumed.deliver(pendingLink.id);
    assert.equal(delivered.status, "ok", JSON.stringify(delivered));
    assert.deepEqual(readFileSync(delivered.paths[kind === "workflow" ? "lantern" : "video"]), video);
    const repeated = await resumed.deliver(pendingLink.id);
    assert.deepEqual(repeated.paths, delivered.paths);
    if (kind === "workflow") {
      rmSync(join(cwd, "recover.yaml"));
      const republished = join(cwd, "republished");
      const publisher = await new Fx({ host: { directory: state, authority, bindings: [] } })
        .listen(makeCallbacks(state, republished, { authorize: () => assert.fail("completed recovery must not ask for approval") }));
      try {
        const finished = succeeded(await launch(grida, cwd, command, publisher.env));
        assert.match(finished.stdout, /lantern/);
        assert.deepEqual(readFileSync(join(republished, basename(delivered.paths.lantern))), video);
      } finally {
        await publisher.close();
      }
      console.log("Completed workflow → ordinary resume redelivered the verified named output without the source or provider binding");
    }
    assert.deepEqual(trace(state).map(({ method }) => method), ["submit", "collect", "collect"]);
    const events = records(stored.receipt.run, "events.jsonl");
    assert.equal(events.filter(({ event }) => event === "budget_settled").length, 1);
    assert.equal(events.findLast(({ event }) => event === "run_finished").charged_usd, 0.1);
    assert.equal(journal(state).filter(({ event }) => event === "linked").length, 1,
      "recovery should use the original approval without asking for a new paid start");
    console.log(`Attached ${kind} recovery → recovered original job after lost notification and launcher death · wrong funding blocked collection and inspect · changed binding refused · no resubmission`);
  } finally {
    await resumed.close();
  }
}

async function confinement(grida) {
  const cwd = project("confined");
  const state = directory("confined-state");
  const session = await makeClient(state).listen(makeCallbacks(state, join(cwd, "published")));
  try {
    const wrapper = confinedLauncher();
    succeeded(await launch(grida, cwd, ["nodes", "image.generate"], session.env));
    const command = [
      grida, "fx", "call", "image.generate", "--route", imageRoute, "--prompt", "A confined compass", "--live", "--json",
    ];
    const blocked = refused(await start([...wrapper, ...command], { cwd, extraEnv: session.env }).result);
    assert.match(blocked.stderr, /FX host attachment is unavailable/);
    assert.deepEqual(trace(state), []);
    const connection = await session.connect();
    const launched = start([...wrapper, ...command], { cwd, extraEnv: connection.env, stdio: ["ignore", "pipe", "pipe", connection.socket] });
    try {
      await connection.close();
      const completed = succeeded(await launched.result);
      assert.equal(JSON.parse(completed.stdout).status, "ok", completed.stdout);
    } finally {
      await connection.close();
    }
    assert.deepEqual(trace(state).map(({ method }) => method), ["send"]);
    const workflowConnection = await session.connect();
    const workflow = start([...wrapper, grida, "fx", "run", "poster.yaml", "--live", "--no-view"], {
      cwd, extraEnv: workflowConnection.env, stdio: ["ignore", "pipe", "pipe", workflowConnection.socket],
    });
    try {
      workflowConnection.close();
      succeeded(await workflow.result);
    } finally {
      workflowConnection.close();
    }
    const receipt = journal(state).findLast(({ event }) => event === "accepted");
    const delivered = await session.deliver(receipt.id);
    assert.deepEqual(JSON.parse(readFileSync(delivered.paths.audit, "utf8")), childAudit);
    console.log(`Confined CLI (${process.platform}) → path attachment blocked · inherited connected socket worked · authored child received no descriptor`);
  } finally {
    await session.close();
  }
}

const [, , grida, mode, state, cwd, kind] = process.argv;
if (mode === "--detached") {
  await detachedLauncher(grida, state, cwd, kind);
} else {
  await direct(grida);
  await workflows(grida);
  await sdkWorkflow();
  await failedDelivery(grida);
  await recovery(grida, "workflow");
  await recovery(grida, "call");
  await confinement(grida);
}
