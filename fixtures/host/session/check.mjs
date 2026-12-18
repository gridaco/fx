// Drives ordinary installed grida commands through the public Node application host.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import {
  appendFileSync, copyFileSync, cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, renameSync, rmSync,
  symlinkSync, truncateSync, writeFileSync,
} from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { basename, dirname, isAbsolute, join, relative, resolve } from "node:path";
import { setTimeout } from "node:timers/promises";
import { fileURLToPath, pathToFileURL } from "node:url";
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
    price: { usd: 0.1 }, features: ["text_to_image", "png_output", "image_input"],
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
const tree = (path) => existsSync(path) ? readdirSync(path, { recursive: true }).sort() : [];
const fundingRefusal = /the hosted operation is unavailable in this funding scope/;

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
      await options.beforePaid?.(call);
      mark("send", call);
      return { outcome: "answered", files: { image: png }, costUsd: 0.1 };
    },
  });
  const movies = adapter({
    version,
    jobs: ["video.generate"],
    submit: async (call) => {
      await options.beforePaid?.(call);
      mark("submit", call);
      return { outcome: "accepted", handle: { key: call.key } };
    },
    collect: async (call) => {
      assert.equal(call.handle.key, call.key);
      mark("collect", call);
      if (options.collectOutcome) return options.collectOutcome(call);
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
  if (options.installedKey !== undefined) {
    bindings.push({
      capability: "image.generate", route: "openai/gpt-image-2.5-sunburst@openrouter",
      key: readFileSync(options.installedKey, "utf8").trim(),
    });
  }
  if (options.alternateImage) {
    bindings.push({ route: { ...routeDeclarations[0], route: "paper@acme" }, adapter: pictures });
  }
  if (options.alternateProvider) {
    bindings.push({ route: { ...routeDeclarations[0], route: "ink@fable" }, adapter: pictures });
  }
  return new Fx({ host: {
    directory: state,
    authority: options.authority ?? authority,
    bindings: options.reverse ? [...bindings].reverse() : bindings,
    defaults: { "image.generate": imageRoute, "video.generate": videoRoute },
    env: { GRIDA_FX_BIN: process.env.GRIDA_FX_BIN, GRIDA_FX_NETWORK: "off" },
  } });
}

function confinedLauncher(grida, cwd, state, key) {
  if (process.platform === "darwin") {
    const statePath = JSON.stringify(realpathSync(state));
    const keyPath = JSON.stringify(realpathSync(key));
    return ["/usr/bin/sandbox-exec", "-p",
      `(version 1) (allow default) (deny network-outbound) (deny file-read* file-write* (subpath ${statePath}) (literal ${keyPath}))`];
  }
  assert.equal(process.platform, "linux", "the attached CLI fixture targets macOS and Linux");
  const program = join(fixture, "confined-launcher");
  if (!existsSync(program)) {
    const cc = spawnSync("cc", ["-std=c11", "-Wall", "-Wextra", "-Werror", join(fixture, "deny-connect.c"), "-o", program], {
      encoding: "utf8", timeout: 30_000,
    });
    assert.equal(cc.status, 0, cc.stderr || String(cc.error));
  }
  const readOnly = ["/usr", "/bin", "/lib", "/lib64", "/etc", "/dev", "/proc", "/opt",
    resolve(dirname(grida), ".."), realpathSync(process.execPath), process.env.GRIDA_FX_BIN];
  const allowed = new Set(readOnly.filter((path) => path && existsSync(path)).map((path) => realpathSync(path)));
  return [program, realpathSync(cwd), ...allowed, "--"];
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
        throw new Error(`the synthetic CLI launcher did not finish\n${Buffer.concat(stdout)}${Buffer.concat(stderr)}`);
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

async function startInConfinedCaller(grida, cwd, state, key, session, args, extraEnv = {}) {
  const wrapper = confinedLauncher(grida, cwd, state, key);
  const connection = await session.connect();
  try {
    return start([...wrapper, grida, "fx", ...args], {
      cwd, extraEnv: { ...extraEnv, ...connection.env }, stdio: ["ignore", "pipe", "pipe", connection.socket],
    });
  } finally {
    connection.close();
  }
}

async function launchInConfinedCaller(grida, cwd, state, key, session, args) {
  return (await startInConfinedCaller(grida, cwd, state, key, session, args)).result;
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
  return { authorize, authorizeFiles: options.authorizeFiles, onAccepted: options.missAcceptance ? undefined : onAccepted, deliver };
}

async function unavailable(receipt) {
  await assert.rejects(receipt, fundingRefusal);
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
    const snapshot = () => [
      tree(join(state, ".fx", "launcher")).filter((name) => /(^|\/)(runs|operations)(\/|$)/.test(name)),
      tree(join(cwd, ".fx", "runs")),
      tree(join(cwd, "runs")),
    ];
    const beforeEstimate = snapshot();
    const estimate = succeeded(await launch(grida, cwd, [
      "call", "video.generate", "--route", videoRoute, "--prompt", "An estimated lantern",
      "--duration", "1.001", "--dry-run", "--json",
    ], session.env));
    assert.equal(JSON.parse(estimate.stdout).status, "planned");
    assert.deepEqual(snapshot(), beforeEstimate, "an attached estimate creates no operation or run records");
    assert.deepEqual(journal(state), []);
    assert.deepEqual(trace(state), []);
    writeFileSync(join(cwd, "existing.png"), png);
    const existing = refused(await launch(grida, cwd, [
      "call", "image.generate", "--prompt", "An image with an occupied path", "--live", "--out", "existing.png", "--json",
    ], session.env));
    assert.match(JSON.parse(existing.stdout).error.message, /output already exists/);
    assert.deepEqual(readFileSync(join(cwd, "existing.png")), png);
    const missing = refused(await launch(grida, cwd, [
      "call", "image.generate", "--prompt", "An image with a missing destination", "--live", "--out", "missing/final.png", "--json",
    ], session.env));
    assert.match(JSON.parse(missing.stdout).error.message, /missing\/final\.png/);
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

async function scopedDiscovery(grida) {
  const cwd = directory("discovery-project");
  const state = directory("discovery-state");
  const session = await makeClient(state, { alternateImage: true }).listen({
    authorize: () => assert.fail("discovery cannot request spending approval"),
  });
  const args = ["call", "image.generate", "--prompt", "A copper compass", "--dry-run", "--json"];
  const preview = async (arguments_, folder = cwd) => JSON.parse(
    succeeded(await launch(grida, folder, arguments_, session.env)).stdout,
  );
  try {
    const before = await preview(args);
    assert.equal(before.status, "planned");
    assert.equal(before.route, imageRoute);
    const unused = join(cwd, "assets", "drafts");
    mkdirSync(unused, { recursive: true });
    const media = join(unused, "compass-source.bin");
    writeFileSync(media, Buffer.alloc(0));
    truncateSync(media, 33 * 1024 * 1024);
    for (let index = 0; index < 48; index += 1) {
      writeFileSync(join(unused, `take-${index}.txt`), `Synthetic draft ${index}\n`);
    }
    assert.deepEqual(await preview(args), before, "the identical request must ignore unused files");

    const child = join(cwd, "app", "clips");
    mkdirSync(child, { recursive: true });
    mkdirSync(join(cwd, "tables"));
    writeFileSync(join(cwd, "fx.yaml"), "fx: project/v1\nroutes:\n  image.generate: paper@acme\nroute_tables: [tables/../app/routes.yaml]\n");
    const table = join(cwd, "app", "routes.yaml");
    writeFileSync(table, "fx: routes/v1\nroutes: []\n");
    assert.equal((await preview(args, child)).route, "paper@acme", "nearest project default survives staging");
    assert.equal((await preview([...args, "--route", imageRoute], child)).route, imageRoute);
    const projectFile = join(cwd, "fx.yaml");
    const absolute = `${realpathSync(cwd)}/tables/../app/routes.yaml`;
    const configWithTable = (path) => "fx: project/v1\nroutes:\n  image.generate: paper@acme\nroute_tables: [" + JSON.stringify(path) + "]\n";
    writeFileSync(projectFile, configWithTable(absolute));
    assert.equal((await preview(args, child)).route, "paper@acme", "an in-project absolute route table survives staging");
    writeFileSync(table, "fx: routes/v1\nroutes:\n  - capability: image.generate\n    route: ink@acme\n    price: { usd: 1 }\n");
    const override = refused(await launch(grida, child, [...args, "--route", imageRoute], session.env));
    assert.match(JSON.parse(override.stdout).error.message, /cannot override attached host route ink@acme/);
    const externalTable = join(state, "routes.yaml");
    writeFileSync(externalTable, "fx: routes/v1\nroutes: []\n");
    writeFileSync(projectFile, configWithTable(externalTable));
    const outside = refused(await launch(grida, child, args, session.env));
    assert.match(outside.stderr, /hosted route tables must use regular paths inside the project without links/);
    writeFileSync(projectFile, configWithTable(absolute));

    const linked = directory("linked-project");
    symlinkSync(join(cwd, "fx.yaml"), join(linked, "fx.yaml"));
    const linkedProject = refused(await launch(grida, linked, args, session.env));
    assert.match(linkedProject.stderr, /fx\.yaml must be a regular file without links/);

    copyFileSync(join(fixture, "project", "poster.yaml"), join(cwd, "poster.yaml"));
    for (const help of [["--help"], ["call", "--help"], ["run", "-h"], ["help", "schema"]]) {
      assert.match(succeeded(await launch(grida, cwd, help, session.env)).stdout, /Usage: grida fx/);
    }
    const version = succeeded(await launch(grida, cwd, ["--version"])).stdout;
    assert.equal(succeeded(await launch(grida, cwd, ["--version"], session.env)).stdout, version);
    assert.equal(succeeded(await launch(grida, cwd, ["-V"], session.env)).stdout, version);
    assert.deepEqual(await preview(["init", "--list-templates", "--json"]), JSON.parse(
      succeeded(await launch(grida, cwd, ["init", "--list-templates", "--json"])).stdout,
    ));
    assert.equal((await preview(["schema", "poster.yaml"])).properties.prompt.type, "string");
    assert.deepEqual(tree(join(state, ".fx")), [], "discovery creates no funded records");
    assert.deepEqual(trace(state), []);
  } finally {
    await session.close();
  }
  const disconnected = refused(await launch(grida, cwd, ["call", "image.generate", "--prompt", "A copper compass", "--live"], session.env));
  assert.match(disconnected.stderr, /host attachment is unavailable or disconnected/);
  assert.match(succeeded(await launch(grida, cwd, ["--version"], session.env)).stdout, /grida-fx /);
  console.log("Attached discovery → unchanged with unused 33 MiB asset · in-project relative and absolute route-table aliases work · external and linked paths refused · local discovery · zero approvals");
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
    const providerOverride = refused(await launch(grida, redirected, ["run", "poster.yaml", "--live", "--no-view"], session.env));
    assert.match(providerOverride.stderr, /the project cannot override attached host provider acme/);
    assert.equal(existsSync(join(redirected, "override-ran")), false);
    const routeOverride = refused(await launch(grida, cwd, ["run", "poster.yaml", "--live", "--no-view", "--routes", "override-routes.json"], session.env));
    assert.match(routeOverride.stderr, /the project cannot override attached host route ink@acme for image\.generate/);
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

async function workflowRouteApproval() {
  const cwd = project("workflow-route-approval");
  const state = directory("workflow-route-approval-state");
  const client = makeClient(state, { alternateImage: true });
  const target = "route-assignment.yaml";
  const original = await client.workflows.prepare(target, { cwd });
  assert.equal(original.ok, true);
  const config = join(cwd, "fx.yaml");
  const projectConfig = readFileSync(config, "utf8");
  writeFileSync(config, projectConfig.trimEnd() + "\nprovider_preferences:\n  image.generate: fable\n");
  const same = await client.workflows.prepare(target, { cwd });
  assert.equal(same.hostPlanId, original.hostPlanId);
  writeFileSync(config, projectConfig.replace(imageRoute, "paper@acme"));
  const changed = await client.workflows.prepare(target, { cwd });
  assert.equal(changed.ok, true);
  assert.deepEqual(changed.price, original.price);
  assert.notEqual(changed.hostPlanId, original.hostPlanId);
  await assert.rejects(client.workflows.run(original, { live: true, maxUsd: 1 }), /plan changed/);
  assert.deepEqual(trace(state), []);
  console.log("Attached workflow approval → changing one step's route with the same admitted route set and forecast requires approval");
}

async function workflowDeferredRoutingApproval() {
  const projectRouting = (route, provider) =>
    `fx: project/v1\nroutes:\n  image.generate: ${route}\n${
      provider === undefined ? "" : `provider_preferences:\n  image.generate: ${provider}\n`
    }`;
  const cases = [
    {
      before: projectRouting(imageRoute),
      after: projectRouting("paper@acme"),
      route: "paper@acme",
    },
    {
      before: projectRouting("ink", "acme"),
      after: projectRouting("ink", "fable"),
      route: "ink@fable",
    },
  ];
  for (const { before, after, route } of cases) {
    const cwd = project("workflow-deferred-route");
    const state = directory("workflow-deferred-route-state");
    const client = makeClient(state, { alternateImage: true, alternateProvider: true });
    const target = "deferred-route-assignment.yaml";
    const config = join(cwd, "fx.yaml");
    writeFileSync(config, before);
    const original = await client.workflows.prepare(target, { cwd });
    assert.equal(original.ok, true);
    assert.ok(original.graph.pending.some(({ step }) => step === "draw"));
    writeFileSync(config, after);
    const changed = await client.workflows.prepare(target, { cwd });
    assert.equal(changed.ok, true);
    assert.deepEqual(changed.price, original.price);
    assert.notEqual(changed.hostPlanId, original.hostPlanId);
    await assert.rejects(client.workflows.run(original, { live: true, maxUsd: 1 }), /plan changed/);
    assert.deepEqual(trace(state), []);
    assert.equal((await client.workflows.run(changed, { live: true, maxUsd: 1 })).ok, true);
    assert.deepEqual(trace(state).map(({ route }) => route), [route]);
  }
  console.log("Attached deferred workflow approval → same forecast and catalog · changed project selector or provider preference required new approval");
}

async function workflowFileConsent(grida) {
  const reference = png;
  for (const decision of ["deny", "change", "approve"]) {
    const cwd = project("workflow-file");
    writeFileSync(join(cwd, "reference-source.png"), reference);
    const state = directory("workflow-file-state");
    const published = join(cwd, "published");
    let transfers = 0;
    const session = await makeClient(state).listen(makeCallbacks(state, published, {
      authorizeFiles: ({ id, capability, route, callKey, files }) => {
        assert.equal(id, journal(state).findLast(({ event }) => event === "accepted").id);
        assert.equal(capability, "image.generate");
        assert.equal(route, imageRoute);
        assert.match(callKey, /^[a-f0-9]{64}$/);
        assert.equal(files.length, 1);
        const [file] = files;
        assert.deepEqual(readFileSync(file.localPath), reference);
        assert.equal(file.digest, digest(reference));
        assert.equal(file.size, reference.length);
        assert.equal(file.kind, "image/png");
        assert.equal(trace(state).length, 0);
        transfers++;
        if (decision === "change") {
          rmSync(file.localPath);
          writeFileSync(file.localPath, Buffer.alloc(reference.length, 0x61));
        }
        return decision !== "deny";
      },
    }));
    try {
      succeeded(await launch(grida, cwd, ["plan", "transfer.yaml", "--check"], session.env));
      assert.equal(transfers, 0);
      const done = await launch(grida, cwd, ["run", "transfer.yaml", "--live", "--no-view"], session.env);
      assert.equal(transfers, 1);
      if (decision === "approve") {
        succeeded(done);
        assert.deepEqual(trace(state).map(({ method }) => method), ["send"]);
      } else {
        refused(done);
        assert.match(done.stdout + done.stderr, decision === "change" ? /changed before transfer/ : /host declined files/);
        assert.deepEqual(trace(state), []);
      }
    } finally {
      await session.close();
    }
  }
  console.log("Attached workflow transfer → dynamic file reference verified for consent · denial and changed bytes blocked before dispatch");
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
  const deferred = kind.endsWith("deferred");
  const client = makeClient(state, {
    waitForDisconnect: true, alternateImage: deferred, alternateProvider: deferred,
  });
  const session = await client.listen(makeCallbacks(state, join(cwd, "published"), { missAcceptance: true }));
  try {
    const command = kind === "call"
      ? ["call", "video.generate", "--route", videoRoute, "--prompt", "A turning lantern", "--duration", "1.001",
        "--out", "recovered-video.mp4", "--live", "--json"]
      : ["run", deferred ? "recover-deferred.yaml" : "recover.yaml", "--live", "--name", "long-job", "--no-view"];
    await launchInConfinedCaller(grida, cwd, state, join(state, "synthetic-key"), session, command);
  } finally {
    await session.close();
  }
}

async function recovery(grida, kind) {
  const cwd = project("recovery");
  const state = directory("recovery-state");
  const isWorkflow = kind !== "call";
  const isDeferred = kind.endsWith("deferred");
  const workflowBindings = isDeferred ? { alternateImage: true, alternateProvider: true } : {};
  const config = join(cwd, "fx.yaml");
  const approvedRouting = "fx: project/v1\nroutes:\n  image.generate: ink\nprovider_preferences:\n  image.generate: acme\n";
  if (isDeferred) writeFileSync(config, approvedRouting);
  const key = join(state, "synthetic-key");
  writeFileSync(key, "synthetic-inaccessible-key\n", { mode: 0o600 });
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
  if (kind === "legacy-deferred") {
    // Emulate a receipt from before the separate routing digest was added. Keep the
    // original approval ID, plan, and other reconstruction evidence intact.
    const receiptName = join("operations", `${pendingLink.id}.json`);
    const receipts = tree(state).filter((path) => path.endsWith(receiptName));
    assert.equal(receipts.length, 1);
    const file = join(state, receipts[0]);
    const saved = JSON.parse(readFileSync(file, "utf8"));
    assert.equal(saved.plan_id, pendingLink.plan);
    assert.match(saved.recovery.deferred_routing_digest, /^[0-9a-f]{64}$/);
    delete saved.recovery.deferred_routing_digest;
    const legacy = `${file}.legacy`;
    writeFileSync(legacy, JSON.stringify(saved), { mode: 0o400, flush: true });
    renameSync(legacy, file);
  }

  const outputs = join(cwd, "published");
  const command = ["resume", pendingLink.id, "--live", "--recover", "--no-view"];
  const changed = await makeClient(state, { ...workflowBindings, version: 2 }).listen(makeCallbacks(state, outputs));
  try {
    const status = await until(async () => {
      const observed = await changed.status(pendingLink.id);
      const events = records(observed.receipt.run, "events.jsonl");
      return observed.status === "recoverable" &&
        events.some(({ event }) => event === "run_finished" || event === "run_cancelled") ? observed : null;
    }, "the original engine did not disconnect");
    assert.equal(status.receipt.id, pendingLink.id);
    const attempt = await launchInConfinedCaller(grida, cwd, state, key, changed, command);
    assert.match(refused(attempt).stderr, isWorkflow
      ? /collection needs the original host binding/
      : /the original hosted call needs a compatible route binding/);
    assert.deepEqual(trace(state).map(({ method }) => method), ["submit", "collect"]);
  } finally {
    await changed.close();
  }

  const compatible = makeClient(state, { ...workflowBindings, reverse: true, alternateProvider: false });
  const resumed = await compatible.listen(makeCallbacks(state, outputs, { project: cwd }));
  try {
    const original = await resumed.status(pendingLink.id);
    assert.equal(original.status, "recoverable", JSON.stringify(original));
    assert.equal(original.receipt.kind, isWorkflow ? "workflow" : "call");
    const inspect = ["inspect", original.receipt.run, "--json"];
    const wrong = await makeClient(state, { authority: "other-funding" }).listen(makeCallbacks(state, outputs));
    try {
      await unavailable(wrong.status(pendingLink.id));
      await unavailable(wrong.collect(pendingLink.id));
      assert.match(refused(await launch(grida, cwd, inspect, wrong.env)).stderr, fundingRefusal);
    } finally {
      await wrong.close();
    }
    assert.match(refused(await launch(grida, cwd, inspect)).stderr, fundingRefusal);

    refused(await launch(grida, cwd, ["resume", original.receipt.run, "--live", "--recover", "--no-view"]));
    assert.deepEqual(trace(state).map(({ method }) => method), ["submit", "collect"]);
    if (isWorkflow) {
      await assert.rejects(resumed.collect(pendingLink.id), /recovery needs the original confined workflow workspace/);
      if (isDeferred) {
        for (const routing of [
          approvedRouting.replace("image.generate: ink", "image.generate: paper@acme"),
          approvedRouting.replace("image.generate: acme", "image.generate: fable"),
        ]) {
          writeFileSync(config, routing);
          const drifted = refused(await launchInConfinedCaller(grida, cwd, state, key, resumed, command));
          assert.match(drifted.stderr, /restore its original routing settings/);
          assert.deepEqual(trace(state).map(({ method }) => method), ["submit", "collect"]);
          assert.equal((await resumed.status(pendingLink.id)).status, "recoverable");
        }
        writeFileSync(config, approvedRouting);
      }
      succeeded(await launchInConfinedCaller(grida, cwd, state, key, resumed, command));
      if (isDeferred) {
        console.log(`Attached ${kind} recovery → changed selector and provider preference refused before collection · original settings recovered the job`);
      }
    } else {
      const collector = await compatible.listen({ authorize: () => null });
      try {
        assert.equal((await collector.collect(pendingLink.id)).status, "ok");
        assert.equal(existsSync(join(cwd, "recovered-video.mp4")), false);
        assert.ok(!journal(state).some(({ event }) => event === "delivery"));
      } finally {
        await collector.close();
      }
    }
    const stored = await resumed.status(pendingLink.id);
    assert.equal(stored.status, "ok", JSON.stringify(stored));
    assert.equal(stored.receipt.run, original.receipt.run);
    assert.equal(stored.receipt.attempt, original.receipt.attempt);
    assert.equal(stored.receipt.ceilingUsd, original.receipt.ceilingUsd);
    succeeded(await launch(grida, cwd, inspect, resumed.env));
    const delivered = await resumed.deliver(pendingLink.id);
    assert.equal(delivered.status, "ok", JSON.stringify(delivered));
    assert.deepEqual(readFileSync(delivered.paths[isWorkflow ? "lantern" : "video"]), video);
    if (kind === "call") {
      assert.equal(delivered.paths.video, join(cwd, "recovered-video.mp4"));
      console.log("Attached SDK recovery → settled with no delivery callback · saved --out published separately");
    }
    const repeated = await resumed.deliver(pendingLink.id);
    assert.deepEqual(repeated.paths, delivered.paths);
    if (isWorkflow) {
      rmSync(join(cwd, isDeferred ? "recover-deferred.yaml" : "recover.yaml"));
      if (isDeferred) writeFileSync(config, approvedRouting.replace("image.generate: acme", "image.generate: fable"));
      const republished = join(cwd, "republished");
      const publisher = await new Fx({ host: { directory: state, authority, bindings: [] } })
        .listen(makeCallbacks(state, republished, { authorize: () => assert.fail("completed recovery must not ask for approval") }));
      try {
        const finished = succeeded(await launchInConfinedCaller(grida, cwd, state, key, publisher, command));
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

async function checkInterruption(run, cleanups, report = console.error) {
  let failure;
  try {
    await run();
  } catch (error) {
    failure = { error };
  }
  const cleanupErrors = [];
  for (const cleanup of cleanups) {
    try {
      await cleanup();
    } catch (error) {
      if (!failure || error !== failure.error) cleanupErrors.push(error);
    }
  }
  if (failure) {
    for (const error of cleanupErrors) report("Interruption fixture cleanup failed", error);
    throw failure.error;
  }
  if (cleanupErrors.length) throw new AggregateError(cleanupErrors, "Interruption fixture cleanup failed");
}

async function stopInterruptionLauncher(launched, signal) {
  if (!launched) return;
  if (launched.child.exitCode === null && launched.child.signalCode === null) launched.child.kill(signal);
  await launched.result;
}

async function interruptDuringSnapshot(grida, signal) {
  const cwd = project("staging-interrupt");
  const socketDirectory = mkdtempSync(join(realpathSync("/tmp"), "fx-stage-"));
  const locator = join(socketDirectory, "supervisor.sock");
  const server = createServer();
  let launched;
  let socket;
  await checkInterruption(async () => {
    const payloadSize = 16 * 1024 * 1024;
    const input = join(cwd, "staged.bin");
    writeFileSync(input, Buffer.alloc(0));
    truncateSync(input, payloadSize);
    server.listen(locator);
    await once(server, "listening");
    const connected = once(server, "connection");
    launched = start([grida, "fx", "plan", "poster.yaml"], {
      cwd, extraEnv: { GRIDA_FX_HOST: "relay:" + locator },
    });
    const exitedEarly = launched.result.then(({ status, signal, stderr }) => {
      throw new Error(`CLI ended before the staging write was blocked (${signal ?? status})\n${stderr}`);
    });
    [socket] = await Promise.race([connected, exitedEarly]);
    const staged = Promise.withResolvers();
    const ended = once(socket, "end");
    let prefix = Buffer.alloc(0);
    let bytes = 0;
    // The first byte accompanies the discarded ancillary descriptor.
    let offset = 1;
    let payloadOffset;
    socket.on("data", (chunk) => {
      bytes += chunk.length;
      if (payloadOffset !== undefined) return;
      prefix = Buffer.concat([prefix, chunk]);
      while (prefix.length >= offset + 5) {
        const tag = prefix[offset];
        const size = prefix.readUInt32BE(offset + 1);
        offset += 5;
        if (tag === 5 && size === payloadSize) {
          payloadOffset = offset;
          socket.pause();
          staged.resolve();
          return;
        }
        offset += size;
      }
    });
    await Promise.race([staged.promise, exitedEarly]);
    assert.ok(launched.child.kill(signal));
    const interrupted = await launched.result;
    assert.equal(interrupted.status, 130, interrupted.stderr);
    assert.match(interrupted.stderr, /interrupted before the hosted worker started/);
    socket.resume();
    await ended;
    assert.ok(bytes - payloadOffset < payloadSize, "the rest of the snapshot and start frame cannot be sent");
  }, [
    () => stopInterruptionLauncher(launched, "SIGKILL"),
    () => socket?.destroy(),
    () => server.listening && new Promise((resolve) => server.close(resolve)),
    () => rmSync(socketDirectory, { recursive: true, force: true }),
  ]);
  console.log(`Attached staging ${signal} → exit 130 while the supervisor paused the snapshot · no start frame`);
}

function stopAuthoredProcesses(pids, alive) {
  const errors = [];
  for (const pid of pids) {
    if (!Number.isInteger(pid) || pid <= 1) continue;
    try {
      if (alive(pid)) process.kill(pid, "SIGKILL");
    } catch (error) {
      if (error.code !== "ESRCH") errors.push(error);
    }
  }
  if (errors.length) throw new AggregateError(errors, "Could not stop authored fixture processes");
}

async function interruptionFixtureCleanup() {
  const launchFailure = new Error("synthetic connection failure");
  const assertionFailure = new Error("synthetic interruption assertion");
  const probeFailure = new Error("synthetic process probe failure");
  const reports = [];
  let closed = 0;
  const close = () => { closed++; };
  const report = (_message, error) => { reports.push(error); };
  await assert.rejects(checkInterruption(async () => { throw launchFailure; }, [
    () => stopInterruptionLauncher(undefined, "SIGTERM"), close,
  ], report), (error) => error === launchFailure);
  assert.equal(closed, 1);
  assert.deepEqual(reports, []);

  await assert.rejects(checkInterruption(async () => { throw assertionFailure; }, [
    () => stopAuthoredProcesses([42, 43], () => { throw probeFailure; }), close,
  ], report), (error) => error === assertionFailure);
  assert.equal(closed, 2);
  assert.equal(reports.length, 1);
  assert.deepEqual(reports[0].errors, [probeFailure, probeFailure]);
  console.log("Interruption fixture cleanup → failed launch still closed the session · assertion preserved and cleanup error reported");
}

async function operatorInterrupt(grida, signal) {
  const cwd = project("interrupt");
  const state = directory("interrupt-state");
  const key = join(state, "synthetic-key");
  writeFileSync(key, "synthetic-inaccessible-key\n", { mode: 0o600 });
  const pidsFile = join(cwd, "interrupt-pids.json");
  const childReady = join(cwd, "interrupt-child.ready");
  const alive = (pid) => {
    const status = spawnSync("ps", ["-o", "stat=", "-p", String(pid)], { encoding: "utf8" });
    if (status.error) throw status.error;
    return status.status === 0 && !status.stdout.trim().startsWith("Z");
  };
  let pids = [];
  let launched;
  const host = await makeClient(state).listen(makeCallbacks(state, join(cwd, "published")));
  await checkInterruption(async () => {
    launched = await startInConfinedCaller(grida, cwd, state, key, host, [
      "run", "interrupt.yaml", "--live", "--name", "interrupt", "--no-view",
    ]);
    pids = await Promise.race([
      until(() => {
        if (!existsSync(pidsFile) || !existsSync(childReady)) return;
        const bytes = readFileSync(pidsFile, "utf8");
        if (bytes.endsWith("]")) return JSON.parse(bytes);
      }, "the authored host did not start its child"),
      launched.result.then(({ stdout, stderr }) => { throw new Error(stdout + stderr); }),
    ]);
    assert.equal(pids.length, 2);
    assert.ok(pids.every((pid) => Number.isInteger(pid) && pid > 1 && alive(pid)),
      `authored host and child must be running before ${signal}: ${JSON.stringify(pids)}`);
    assert.ok(launched.child.kill(signal));
    const interrupted = await launched.result;
    assert.equal(interrupted.status, 130, `${interrupted.stdout}${interrupted.stderr}\nCLI ended as ${interrupted.signal ?? interrupted.status}`);
    const receipt = journal(state).find(({ event }) => event === "accepted");
    assert.ok(receipt, "the trusted worker never recorded its workflow");
    const events = records(receipt.run, "events.jsonl");
    const cancelled = events.find(({ event }) => event === "run_cancelled");
    assert.ok(cancelled, JSON.stringify(events));
    assert.equal(events.filter(({ event }) => event === "cancel_requested").length, 1);
    assert.ok(pids.every((pid) => !alive(pid)), "interruption returned with an authored process still running");
    const observed = succeeded(await launch(grida, cwd, ["inspect", receipt.run, "--control", "--json"], host.env));
    const control = JSON.parse(observed.stdout);
    assert.equal(control.recorded_state, "cancelled", observed.stdout + observed.stderr);
    assert.equal(control.cleanup, "complete", observed.stdout + observed.stderr);
    assert.deepEqual(trace(state), []);
    console.log(`Attached ${signal === "SIGINT" ? "Ctrl-C" : signal} → exit 130 · one cancellation · authored host and child gone · control: cancelled, cleanup complete`);
  }, [() => stopInterruptionLauncher(launched, "SIGTERM"), () => stopAuthoredProcesses(pids, alive), () => host.close()]);
}

async function interruptedCall(grida, signal) {
  const cwd = project("interrupted-call");
  const state = directory("interrupted-call-state");
  const key = join(state, "synthetic-key");
  writeFileSync(key, "synthetic-inaccessible-key\n", { mode: 0o600 });
  const pending = Promise.withResolvers();
  const published = join(cwd, "published");
  let receipt;
  let launched;
  const host = await makeClient(state, { collectOutcome: () => pending.promise })
    .listen(makeCallbacks(state, published, { project: cwd }));
  await checkInterruption(async () => {
    launched = await startInConfinedCaller(grida, cwd, state, key, host, [
      "call", "video.generate", "--route", videoRoute, "--prompt", "A brass compass", "--duration", "1.001",
      "--out", "observer.mp4", "--live", "--json",
    ]);
    await until(() => trace(state).some(({ method }) => method === "collect"), "no retained job before disconnect");
    receipt = journal(state).find(({ event }) => event === "accepted");
    assert.ok(receipt, "the trusted worker never recorded its call");
    assert.ok(launched.child.kill(signal));
    const disconnected = await launched.result;
    if (signal === "SIGINT") {
      assert.equal(disconnected.status, 130, disconnected.stdout + disconnected.stderr);
      assert.equal(JSON.parse(disconnected.stdout).status, "cancelled");
    } else {
      assert.equal(disconnected.signal, "SIGHUP", disconnected.stdout + disconnected.stderr);
    }
    pending.resolve({ outcome: "unreachable", reason: "synthetic provider temporarily unavailable" });
    const terminal = signal === "SIGINT" ? "run_cancelled" : "run_finished";
    await until(async () => {
      const current = await host.status(receipt.id);
      return current.status === "recoverable" && records(receipt.run, "events.jsonl").some(({ event }) => event === terminal);
    }, "the accepted worker did not finish bookkeeping and retain its video");
    const cancellations = records(receipt.run, "events.jsonl").filter(({ event }) => event === "cancel_requested");
    assert.equal(cancellations.length, signal === "SIGINT" ? 1 : 0);
    assert.equal(existsSync(join(cwd, "observer.mp4")), false);
  }, [
    () => pending.resolve({ outcome: "unreachable", reason: "synthetic provider temporarily unavailable" }),
    () => stopInterruptionLauncher(launched, "SIGHUP"),
    () => host.close(),
  ]);

  const collector = await makeClient(state).listen(makeCallbacks(state, published, { project: cwd }));
  try {
    const recovered = await collector.collect(receipt.id);
    assert.equal(recovered.status, "ok", JSON.stringify(recovered));
    assert.equal(recovered.receipt.run, receipt.run);
    assert.deepEqual(trace(state).map(({ method }) => method), ["submit", "collect", "collect"]);
    assert.equal(records(receipt.run, "events.jsonl").filter(({ event }) => event === "budget_settled").length, 1);
    const delivered = await collector.deliver(receipt.id);
    assert.deepEqual(readFileSync(delivered.paths.video), video);
    console.log(signal === "SIGINT"
      ? "Attached video Ctrl-C → exit 130 and cancelled JSON · original accepted job recovered with one submission and settlement"
      : "Attached observer loss → original accepted video collected and settled once · no implicit cancellation");
  } finally {
    await collector.close();
  }
}

async function nodeNeverStarted(grida) {
  const cwd = project("node-never-started");
  const state = directory("node-never-started-state");
  const key = join(state, "synthetic-key");
  const interpreter = join(cwd, "fixture-node");
  const planningTrace = join(cwd, "fixture-node-launches");
  writeFileSync(key, "synthetic-inaccessible-key\n", { mode: 0o600 });
  writeFileSync(interpreter, `#!/bin/sh
printf 'started\n' >> "$FX_FIXTURE_NODE_TRACE"
exec "$FX_FIXTURE_NODE_RUNTIME" "$@"
`, { mode: 0o700 });
  const host = await makeClient(state).listen(makeCallbacks(state, join(cwd, "published"), {
    authorize: () => {
      assert.equal(readFileSync(planningTrace, "utf8"), "started\n");
      rmSync(interpreter);
      return { maxUsd: 0 };
    },
  }));
  try {
    const launched = await startInConfinedCaller(grida, cwd, state, key, host, [
      "run", "interrupt.yaml", "--live", "--name", "missing-node", "--no-view",
    ], { GRIDA_FX_NODE: interpreter, FX_FIXTURE_NODE_RUNTIME: process.execPath, FX_FIXTURE_NODE_TRACE: planningTrace });
    const failed = refused(await launched.result);
    assert.equal(failed.status, 1, failed.stdout + failed.stderr);
    const receipt = journal(state).find(({ event }) => event === "accepted");
    assert.ok(receipt, "the trusted worker never recorded its workflow");
    const events = records(receipt.run, "events.jsonl");
    assert.match(events.find(({ event }) => event === "node_failed")?.error ?? "", /before it answered initialize/);
    assert.equal(readFileSync(planningTrace, "utf8"), "started\n");
    assert.equal(existsSync(join(cwd, "interrupt-pids.json")), false);
    const observed = succeeded(await launch(grida, cwd, ["inspect", receipt.run, "--control", "--json"], host.env));
    const control = JSON.parse(observed.stdout);
    assert.equal(control.recorded_state, "failed", observed.stdout + observed.stderr);
    assert.equal(control.cleanup, "complete", observed.stdout + observed.stderr);
    assert.deepEqual(trace(state), []);
    console.log("Confined node start failure → startup error preserved · control: failed, cleanup complete · no dispatch");
  } finally {
    await host.close();
  }
}

async function confinement(grida) {
  const cwd = project("confined");
  const state = directory("confined-state");
  const stateFile = join(state, "protected-record");
  const key = join(directory("confined-key"), "provider-key");
  const marker = "synthetic-private-value\n";
  writeFileSync(stateFile, marker, { mode: 0o600 });
  writeFileSync(key, marker, { mode: 0o600 });
  const protectedFiles = [stateFile, key].map((path) => realpathSync(path));
  writeFileSync(join(cwd, "protected-paths.json"), JSON.stringify(protectedFiles));
  const parallel = new Set();
  const beforePaid = async ({ request }) => {
    if (!request.prompt.startsWith("Parallel compass")) return;
    parallel.add(request.prompt);
    await until(() => parallel.size === 2, "the two inherited-socket commands did not dispatch concurrently");
  };
  const session = await makeClient(state, { beforePaid, installedKey: key }).listen(makeCallbacks(state, join(cwd, "published")));
  try {
    const wrapper = confinedLauncher(grida, cwd, state, key);
    succeeded(await launch(grida, cwd, ["nodes", "image.generate"], session.env));
    const relay = session.env.GRIDA_FX_HOST.slice("relay:".length);
    const unauthenticated = refused(await launch(grida, cwd, ["nodes", "image.generate"], {
      GRIDA_FX_HOST: join(dirname(relay), "s"),
    }));
    assert.match(unauthenticated.stderr, /FX host attachment is unavailable/);
    assert.doesNotMatch(unauthenticated.stdout + unauthenticated.stderr, /synthetic-private-value/);
    const command = [
      grida, "fx", "call", "image.generate", "--route", imageRoute, "--prompt", "A confined compass", "--live", "--json",
    ];
    const blocked = refused(await start([...wrapper, ...command], { cwd, extraEnv: session.env }).result);
    assert.match(blocked.stderr, /FX host attachment is unavailable/);
    assert.deepEqual(trace(state), []);
    const connection = await session.connect();
    assert.equal(connection.env.GRIDA_FX_HOST, "broker:3");
    const shell = `
for target in "$FX_FIXTURE_STATE_FILE" "$FX_FIXTURE_KEY"; do
  if (IFS= read -r denied < "$target") 2>/dev/null; then exit 90; fi
  if (printf 'the sandbox allowed a write\\n' >> "$target") 2>/dev/null; then exit 91; fi
done
"$FX_FIXTURE_NODE" ./probe.mjs "$FX_FIXTURE_STATE_FILE" "$FX_FIXTURE_KEY"
"$FX_FIXTURE_GRIDA" fx --version > version.txt
"$FX_FIXTURE_GRIDA" fx --help > help.txt
"$FX_FIXTURE_GRIDA" fx call --help > call-help.txt
"$FX_FIXTURE_GRIDA" fx init --list-templates --json > templates.json
"$FX_FIXTURE_GRIDA" fx schema poster.yaml > schema.json
one() {
  "$FX_FIXTURE_GRIDA" fx call image.generate --prompt "$1" --live --json
}
one 'First compass' > first.json
one 'Second compass' > second.json
one 'Parallel compass A' > third.json &
third=$!
one 'Parallel compass B' > fourth.json &
fourth=$!
wait "$third"
wait "$fourth"
"$FX_FIXTURE_GRIDA" fx run poster.yaml --live --no-view
`;
    const launched = start([...wrapper, "/bin/sh", "-eu", "-c", shell], {
      cwd, extraEnv: { ...connection.env, FX_FIXTURE_GRIDA: grida, FX_FIXTURE_NODE: process.execPath,
        FX_FIXTURE_STATE_FILE: protectedFiles[0], FX_FIXTURE_KEY: protectedFiles[1] },
      stdio: ["ignore", "pipe", "pipe", connection.socket],
    });
    try {
      connection.close();
      const completed = succeeded(await launched.result);
      assert.match(completed.stderr, /authored file-protection probe ran/);
    } finally {
      connection.close();
    }
    const results = ["first", "second", "third", "fourth"].map((label) => (
      JSON.parse(readFileSync(join(cwd, label + ".json"), "utf8"))
    ));
    const ids = new Set(results.map(({ operation_id }) => operation_id));
    assert.equal(ids.size, 4);
    assert.match(readFileSync(join(cwd, "version.txt"), "utf8"), /^grida-fx /);
    for (const help of ["help.txt", "call-help.txt"]) {
      assert.match(readFileSync(join(cwd, help), "utf8"), /Usage: grida fx/);
    }
    assert.doesNotThrow(() => JSON.parse(readFileSync(join(cwd, "templates.json"), "utf8")));
    assert.equal(JSON.parse(readFileSync(join(cwd, "schema.json"), "utf8")).type, "object");
    for (const result of results) {
      assert.match(result.operation_id, /^[0-9a-f]{32}$/);
      assert.equal(result.status, "ok", JSON.stringify(result));
      assert.equal(result.route, imageRoute);
      assert.deepEqual(readFileSync(resolve(cwd, result.output)), png);
      assert.equal(journal(state).filter(({ event, id }) => event === "accepted" && id === result.operation_id).length, 1);
    }
    assert.deepEqual(trace(state).map(({ method }) => method), ["send", "send", "send", "send", "send"]);
    assert.deepEqual(trace(state).map(({ prompt }) => prompt).sort(), [
      "A copper compass", "First compass", "Parallel compass A", "Parallel compass B", "Second compass",
    ]);
    for (const file of protectedFiles) assert.equal(readFileSync(file, "utf8"), marker);
    const receipt = journal(state).findLast(({ event }) => event === "accepted");
    const delivered = await session.deliver(receipt.id);
    assert.deepEqual(JSON.parse(readFileSync(delivered.paths.audit, "utf8")), {
      ...childAudit, protected_files: [{ read: true, write: true }, { read: true, write: true }],
    });
    console.log(`Confined CLI (${process.platform}) → four distinct one-send calls over one shell descriptor · sequential and concurrent · state and key I/O blocked in shell and children`);
  } finally {
    await session.close();
  }
}

async function scopedViewer(grida) {
  const cwd = project("scoped-viewer");
  const state = directory("scoped-viewer-state");
  const callbacks = makeCallbacks(state, join(cwd, "published"), { project: cwd });
  const client = makeClient(state);
  let receipt;
  let firstUrl;
  let running;
  async function open(session) {
    running = start([grida, "fx", "inspect", receipt.id, "--standalone"], { cwd, extraEnv: session.env });
    let output = "";
    running.child.stdout.on("data", (chunk) => { output += chunk.toString(); });
    return Promise.race([
      until(() => /^http:\/\/127\.0\.0\.1:\d+\/r\/[0-9a-f]{64}\/$/m.exec(output)?.[0], "no scoped viewer URL"),
      running.result.then(({ stdout, stderr }) => { throw new Error(stdout + stderr); }),
    ]);
  }
  const first = await client.listen(callbacks);
  try {
    succeeded(await launch(grida, cwd, [
      "run", "poster.yaml", "--live", "--no-view", "--deliver", "poster=viewer-poster.png",
    ], first.env));
    receipt = journal(state).findLast(({ event }) => event === "accepted");
    succeeded(await launch(grida, cwd, [
      "call", "video.generate", "--prompt", "A compass glides", "--live", "--out", "viewer-clip.mp4",
    ], first.env));
    assert.deepEqual(readFileSync(join(cwd, "viewer-poster.png")), png);
    assert.deepEqual(readFileSync(join(cwd, "viewer-clip.mp4")), video);
    firstUrl = await open(first);
    assert.equal((await fetch(new URL("api/run", firstUrl))).status, 200);
  } finally {
    await first.close();
    if (running) succeeded(await running.result);
  }
  await assert.rejects(fetch(firstUrl));
  for (const attempt of ["1", "999"]) {
    const done = refused(await launch(grida, cwd, ["inspect", receipt.run, "--attempt", attempt, "--json"]));
    assert.match(done.stderr, fundingRefusal);
  }
  const exported = refused(await launch(grida, cwd, [
    "export", receipt.run, "--out", "forbidden-export", "--json",
  ]));
  assert.equal(JSON.parse(exported.stdout).code, "unavailable");
  assert.match(JSON.parse(exported.stdout).message, /original FX host funding scope/);
  assert.equal(existsSync(join(cwd, "forbidden-export")), false);
  const wrong = await makeClient(state, { authority: "another-viewer-scope" }).listen(callbacks);
  try {
    const denied = refused(await launch(grida, cwd, ["inspect", receipt.id, "--standalone"], wrong.env));
    assert.match(denied.stderr, fundingRefusal);
  } finally {
    await wrong.close();
  }
  const reopened = await client.listen(callbacks);
  try {
    const url = await open(reopened);
    assert.notEqual(new URL(url).pathname, new URL(firstUrl).pathname);
    const page = await fetch(url);
    assert.equal(page.status, 200);
    assert.equal(page.headers.get("cache-control"), "no-store");
    assert.equal(page.headers.get("referrer-policy"), "no-referrer");
    const html = await page.text();
    assert.match(html, /data-grida-fx-viewer/);
    const script = html.match(/<script[^>]*src="([^"]+)"/)[1];
    assert.equal((await fetch(new URL(script, url))).status, 200);
    const run = await fetch(new URL("api/run", url)).then((response) => response.json());
    assert.equal(run.kind, "fx-viewer-run-v1");
    assert.equal(run.workflow.id, "poster");
    const artifact = run.artifacts.find(({ kind }) => kind === "image/png");
    assert.ok(artifact.url.startsWith(new URL(url).pathname));
    assert.deepEqual(Buffer.from(await fetch(new URL(artifact.url, url)).then((response) => response.arrayBuffer())), png);
    for (const path of ["/api/run", "/r/" + "1".repeat(64) + "/api/run", "api/artifacts/" + digest(video)]) {
      assert.equal((await fetch(new URL(path, url))).status, 404);
    }
    assert.deepEqual(trace(state).map(({ method }) => method), ["send", "submit", "collect"]);
    console.log("Attached viewer → project PNG and one-shot MP4 verified · exact run opened after restart · other scopes and artifacts refused");
  } finally {
    await reopened.close();
    if (running) succeeded(await running.result);
  }
}

async function confinedPublication(grida) {
  const cwd = project("confined-publication");
  const state = directory("confined-publication-state");
  const key = join(state, "synthetic-key");
  writeFileSync(key, "synthetic-inaccessible-key\n", { mode: 0o600 });
  const cwdWorkflow = join(cwd, "poster.yaml");
  const scalar = readFileSync(cwdWorkflow, "utf8").replace(
    /\noutputs:[\s\S]*$/,
    "\noutputs:\n  summary: A compass poster\n",
  );
  writeFileSync(join(cwd, "scalar.yaml"), scalar);
  const template = scalar.replace("A copper compass", "An iron compass for the summary").replace(
    "  summary: A compass poster",
    '  summary: "Image digest: ${{ steps.draw.outputs.image }}"',
  );
  writeFileSync(join(cwd, "text-template.yaml"), template);
  const client = makeClient(state);
  const call = [
    "call", "image.generate", "--route", imageRoute, "--prompt", "A compass for a confined caller", "--json",
  ];
  let approvals = 0;
  const authorize = () => { approvals++; return { maxUsd: 0.20 }; };
  const session = await client.listen({ authorize });
  try {
    const forecast = succeeded(await launchInConfinedCaller(grida, cwd, state, key, session, [...call, "--dry-run"]));
    assert.equal(JSON.parse(forecast.stdout).status, "planned");
    const generation = refused(await launchInConfinedCaller(grida, cwd, state, key, session, [...call, "--live"]));
    const denied = JSON.parse(generation.stdout);
    assert.equal(denied.status, "refused");
    assert.equal(denied.error.code, "delivery_required");
    assert.equal(denied.operation_id ?? null, null);
    assert.equal(denied.output, null);
    const workflow = refused(await launchInConfinedCaller(grida, cwd, state, key, session, [
      "run", "poster.yaml", "--live", "--no-view",
    ]));
    assert.match(workflow.stderr, /needs a host delivery callback/);
    assert.equal(approvals, 0);
    assert.deepEqual(trace(state), []);

    succeeded(await launchInConfinedCaller(grida, cwd, state, key, session, [
      "run", "scalar.yaml", "--live", "--no-view",
    ]));
    assert.equal(approvals, 1);
    assert.deepEqual(trace(state).map(({ method }) => method), ["send"]);
    const textRun = succeeded(await launchInConfinedCaller(grida, cwd, state, key, session, [
      "run", "text-template.yaml", "--live", "--no-view",
    ]));
    const operationId = /^operation\s+(\w+)$/m.exec(textRun.stdout)?.[1];
    const observed = await session.status(operationId);
    const events = records(observed.receipt.run, "events.jsonl");
    assert.equal(events.findLast(({ event }) => event === "run_finished").outputs.summary.value, "Image digest: sha256:" + digest(png));
    assert.equal(approvals, 2);
    assert.deepEqual(trace(state).map(({ method }) => method), ["send", "send"]);
  } finally {
    await session.close();
  }

  const privatePublisher = await client.listen({
    authorize,
    deliver: ({ outputs }) => Object.fromEntries(outputs.map(({ name, localPath }) => [name, localPath])),
  });
  let retained;
  try {
    const done = refused(await launchInConfinedCaller(grida, cwd, state, key, privatePublisher, [...call, "--live"]));
    const failed = JSON.parse(done.stdout);
    assert.equal(failed.error.code, "delivery_failed");
    assert.match(failed.error.message, /private delivery path/);
    assert.equal(failed.output, null);
    assert.equal(failed.artifact, failed.operation_id + "/outputs/image.png");
    assert.ok(!done.stdout.includes(state) && !done.stderr.includes(state));
    retained = failed.operation_id;
  } finally {
    await privatePublisher.close();
  }

  const native = await client.listen({ authorize });
  try {
    const delivered = await native.deliver(retained);
    assert.equal(delivered.status, "ok");
    assert.ok(delivered.paths.image.startsWith(realpathSync(state) + "/"));
    assert.deepEqual(readFileSync(delivered.paths.image), png);
  } finally {
    await native.close();
  }
  console.log("Confined publication → missing publisher refused before file approval · literal and runtime template workflows allowed · native private fallback preserved");
}

async function nativeOutPreflight(grida) {
  const cwd = project("native-explicit-output");
  const state = directory("native-explicit-output-state");
  const entry = import.meta.resolve("@grida/fx");
  // Exercise the trusted engine connection used by the SDK. Application-facing
  // session.env intentionally goes through the caller relay.
  const { openHostSession } = await import(new URL("./host-session.js", entry));
  const { adapterRecordOf } = await import(new URL("./adapter.js", entry));
  let approvals = 0;
  let sends = 0;
  let accepted;
  const pictures = adapter({
    version: 1, requests: ["image.generate"], send: async () => {
      sends++;
      return { outcome: "answered", files: { image: png }, costUsd: 0.10 };
    },
  });
  const session = await openHostSession({
    directory: state, authority, defaults: { "image.generate": imageRoute },
    bindings: [{ route: routeDeclarations[0], adapter: adapterRecordOf(pictures), kind: "request" }],
    environment: { GRIDA_FX_BIN: process.env.GRIDA_FX_BIN, GRIDA_FX_NETWORK: "off" },
  }, {
    authorize: () => { approvals++; return { maxUsd: 0.20 }; },
    onAccepted: (receipt) => { accepted = receipt; },
  });
  const args = ["call", "image.generate", "--prompt", "A native compass", "--live", "--json"];
  const workflow = ["run", "poster.yaml", "--live", "--no-view"];
  try {
    const refusedRun = refused(await launch(grida, cwd, [...args, "--out", "native.png"], session.engineEnv));
    const response = JSON.parse(refusedRun.stdout);
    assert.equal(response.error.code, "delivery_required");
    assert.match(response.error.message, /explicit output destination/);
    assert.equal(response.operation_id ?? null, null);
    const refusedWorkflow = refused(await launch(grida, cwd, [
      ...workflow, "--deliver", "poster=workflow.png",
    ], session.engineEnv));
    assert.equal(approvals, 0);
    assert.equal(sends, 0);
    assert.equal(accepted, undefined);
    assert.match(refusedWorkflow.stderr, /explicit output destination/);
    assert.equal(existsSync(join(cwd, "native.png")), false);
    assert.equal(existsSync(join(cwd, "workflow.png")), false);
    const trusted = JSON.parse(succeeded(await launch(grida, cwd, args, session.engineEnv)).stdout);
    assert.deepEqual(readFileSync(trusted.output), png);
    assert.equal(approvals, 1);
    assert.equal(sends, 1);
    succeeded(await launch(grida, cwd, workflow, session.engineEnv));
    assert.equal(accepted.kind, "workflow");
    const delivered = await session.deliver(accepted.id);
    assert.equal(delivered.status, "ok");
    assert.ok(delivered.paths.poster.startsWith(realpathSync(state) + "/"));
    assert.deepEqual(readFileSync(delivered.paths.poster), png);
    assert.equal(approvals, 2);
    assert.equal(sends, 2);
    console.log("Native attached publication → explicit --out and --deliver refused before approval without a publisher · private call and workflow outputs verified");
  } finally {
    await session.close();
  }
}

async function callerPublication(grida) {
  const cwd = project("caller-publication");
  const state = directory("caller-publication-state");
  const unreadable = join(directory("unreadable-publication"), "unreadable.png");
  writeFileSync(unreadable, png);
  writeFileSync(join(cwd, "wrong.png"), Buffer.alloc(png.length));
  writeFileSync(join(cwd, "correct.png"), png);
  let publication;
  const session = await makeClient(state).listen({
    authorize: () => ({ maxUsd: 0.20 }),
    deliver: () => ({ image: publication }),
  });
  try {
    const args = ["call", "image.generate", "--prompt", "A compass for verified delivery", "--live", "--json"];
    for (const [path, reason] of [
      [relative(cwd, state) + "/missing.png", /unavailable delivery path/],
      ["wrong.png", /caller could not verify/],
      [unreadable, /caller could not verify/],
    ]) {
      publication = path;
      const response = JSON.parse(refused(await launchInConfinedCaller(grida, cwd, state, unreadable, session, args)).stdout);
      assert.equal(response.error.code, "delivery_failed");
      assert.match(response.error.message, reason);
      assert.equal(response.artifact, response.operation_id + "/outputs/image.png");
      assert.equal(response.output, null);
    }
    publication = "correct.png";
    const delivered = JSON.parse(succeeded(await launchInConfinedCaller(grida, cwd, state, unreadable, session, args)).stdout);
    assert.equal(delivered.output, publication);
    assert.deepEqual(readFileSync(join(cwd, delivered.output)), png);
    assert.deepEqual(trace(state).map(({ method }) => method), ["send"]);
    console.log("Caller publication → missing, unreadable and different bytes refused · verified relative output delivered");
  } finally {
    await session.close();
  }
}

async function mediatedVideo(grida) {
  const state = directory("mediated-video-state");
  const cwd = project("mediated-video");
  const model = "google/gemini-omni-1.2-flash";
  const route = `${model}@openrouter`;
  const path = join(cwd, "mediated.mp4");
  const exchanges = [];
  const padding = Buffer.alloc(17 * 1024 * 1024);
  padding.writeUInt32BE(padding.length);
  padding.write("free", 4);
  const clip = Buffer.concat([readFileSync(join(fixture, "synthetic-720p.mp4")), padding]);
  let credentialVersion = 1;
  let rotate = false;
  let publish = false;
  const fx = new Fx({ host: {
    directory: state, authority, defaults: { "video.generate": route },
    bindings: [{
      capability: "video.generate", route,
      transport: async ({ headers, url, method, body, stage, operationId, signal }) => {
        if (credentialVersion !== 1) return { phase: "not_sent", kind: "refused" };
        assert.equal(Object.hasOwn(headers, "authorization"), false);
        assert.equal(signal.aborted, false);
        exchanges.push({ stage, method, operationId, url });
        if (method === "POST") {
          assert.equal(url, "https://openrouter.ai/api/v1/videos");
          assert.deepEqual(JSON.parse(Buffer.from(body)), {
            model, prompt: "A brass ball rolls once", duration: 3, resolution: "720p", aspect_ratio: "16:9",
          });
          return Response.json({ id: "clip-acme", status: "pending" }, { status: 202 });
        }
        assert.equal(body, null);
        if (url.endsWith("/content?index=0")) return new Response(clip, { headers: { "content-type": "video/mp4" } });
        assert.equal(url, "https://openrouter.ai/api/v1/videos/clip-acme");
        return Response.json({ id: "clip-acme", status: "completed", usage: { cost: 0.21 } });
      },
    }],
    env: { GRIDA_FX_BIN: process.env.GRIDA_FX_BIN, GRIDA_FX_NETWORK: "on" },
  } });
  let approvals = 0;
  const session = await fx.listen({
    authorize: () => {
      approvals++;
      if (rotate) credentialVersion++;
      return { maxUsd: 0.50 };
    },
    deliver: ({ outputs: [output] }) => {
      if (!publish) throw new Error("synthetic placement failed");
      copyFileSync(output.localPath, path);
      return { video: path };
    },
  });
  const run = (options, network = "on", prompt = "A brass ball rolls once") => launch(grida, cwd, [
    "call", "video.generate", "--prompt", prompt, "--json", ...options,
  ], { ...session.env, GRIDA_FX_NETWORK: network });
  const request = { capability: "video.generate", route, inputs: { prompt: "A brass ball rolls once", duration: 3 } };
  try {
    const [listed] = await fx.routes.list("video.generate");
    assert.equal(listed.videoLimits.min_duration, 3);
    assert.equal(listed.videoLimits.max_duration, 15);
    const invalid = await fx.calls.estimate({ ...request, inputs: { ...request.inputs, duration: 1 } });
    assert.equal(invalid.status, "refused");
    assert.equal(invalid.forecast, null);
    assert.equal(invalid.error.diagnostic.field, "duration");
    for (const mode of ["--dry-run", "--live"]) {
      const result = JSON.parse(refused(await run(["--duration", "1", mode])).stdout);
      assert.equal(result.status, "refused");
      assert.equal(result.error.code, "invalid_input");
      assert.match(result.error.message, /supports durations from 3 to 15 seconds/);
      assert.equal(result.error.diagnostic.field, "duration");
      assert.equal(result.forecast, null);
    }
    const oversized = "é".repeat(4097);
    const invalidPrompt = await fx.calls.estimate({ ...request, inputs: { ...request.inputs, prompt: oversized } });
    assert.equal(invalidPrompt.status, "refused");
    assert.equal(invalidPrompt.forecast, null);
    assert.equal(invalidPrompt.error.diagnostic.field, "prompt");
    const attachedPrompt = JSON.parse(refused(await run(["--live"], "on", oversized)).stdout);
    assert.equal(attachedPrompt.status, "refused");
    assert.equal(attachedPrompt.forecast, null);
    assert.equal(attachedPrompt.error.diagnostic.field, "prompt");
    assert.equal(approvals, 0);
    assert.deepEqual(exchanges, []);

    const id = "f".repeat(32);
    const direct = await fx.calls.start(request, { requestId: id, maxUsd: 0.50 });
    assert.equal(direct.status, "ok", JSON.stringify(direct));
    assert.equal(direct.data.facts.duration_seconds, 3);
    assert.equal(direct.chargedUsd, 0.21);
    const resolved = await fx.calls.resolveFile(id, direct.outputs.video);
    assert.equal(digest(readFileSync(resolved.localPath)), digest(clip));
    assert.deepEqual(exchanges.map(({ method }) => method), ["POST", "GET", "GET"]);
    assert.ok(exchanges.every(({ operationId }) => operationId === id));

    const placed = JSON.parse(refused(await run(["--duration", "3", "--live", "--fresh"])).stdout);
    assert.equal(placed.error.code, "delivery_failed", JSON.stringify(placed));
    assert.deepEqual(exchanges.map(({ method }) => method), ["POST", "GET", "GET", "POST", "GET", "GET"]);
    assert.ok(exchanges.slice(3).every(({ operationId }) => operationId === placed.operation_id));

    const workflow = join(cwd, "mediated.yaml");
    const workflowSource = [
      "fx: workflow/v1",
      "id: mediated",
      "title: A mediated video",
      "steps:",
      "  gen:",
      "    uses: fx/video.generate@1",
      "    with: {prompt: A brass ball rolls once, duration: 3}",
      "outputs:",
      "  video: ${{ steps.gen.outputs.video }}",
      "",
    ].join("\n");
    writeFileSync(workflow, workflowSource.replace("duration: 3", "duration: 1"));
    const refusedPlan = await fx.workflows.prepare("mediated.yaml", { cwd });
    assert.equal(refusedPlan.ok, false);
    assert.equal(refusedPlan.problems[0].diagnostic.field, "duration");
    assert.equal(exchanges.length, 6);
    writeFileSync(workflow, workflowSource);
    const prepared = await fx.workflows.prepare("mediated.yaml", { cwd });
    const result = await fx.workflows.run(prepared, { name: "mediated", live: true, maxUsd: 0.50 });
    assert.equal(result.ok, true, result.stdout);
    assert.equal(digest(await result.outputs.video.read()), digest(clip));
    assert.deepEqual(exchanges.slice(6).map(({ method }) => method), ["POST", "GET", "GET"]);

    rotate = true;
    const revoked = JSON.parse(refused(await run(["--duration", "3", "--live", "--fresh"])).stdout);
    assert.equal(revoked.status, "failed", JSON.stringify(revoked));
    assert.equal(exchanges.length, 9);
    const offline = JSON.parse(refused(await run(["--duration", "3", "--live", "--fresh"], "off")).stdout);
    assert.equal(offline.status, "failed", JSON.stringify(offline));
    assert.equal(exchanges.length, 9);

    publish = true;
    const redelivery = await session.deliver(placed.operation_id);
    assert.equal(redelivery.status, "ok");
    assert.equal(digest(readFileSync(redelivery.paths.video)), digest(clip));
    assert.equal(exchanges.length, 9);
    console.log("Mediated video → early typed refusal · exact installed adapter exchanges · bounded large MP4 · rotation and offline refusal · saved redelivery");
  } finally {
    await session.close();
  }
}

async function legacyVideoCutover(grida) {
  const state = directory("legacy-video-state");
  const cwd = project("legacy-video");
  const route = "google/gemini-omni-1.2-flash@openrouter";
  const declaration = { capability: "video.generate", route, price: { usd: 0.25 }, features: ["text_to_video"] };
  const clip = readFileSync(join(fixture, "synthetic-720p.mp4"));
  const output = join(cwd, "recovered.mp4");
  const oldEngine = process.env.FX_TEST_LEGACY_ENGINE ?? process.env.GRIDA_FX_BIN;
  const oldSdk = process.env.FX_TEST_LEGACY_SDK;
  const old = oldSdk === undefined ? { Fx, adapter } : await import(pathToFileURL(oldSdk).href);
  let ready = false;
  let submissions = 0;
  let collections = 0;
  let currentExchanges = 0;
  let publishAttempts = 0;
  const host = (bindings, engine = process.env.GRIDA_FX_BIN, scope = authority) => ({
    directory: state, authority: scope, bindings,
    ...(bindings.length === 0 ? {} : { defaults: { "video.generate": route } }),
    env: { GRIDA_FX_BIN: engine, GRIDA_FX_NETWORK: "off" },
  });
  const legacyBinding = (define) => ({ route: declaration, adapter: define({
    version: 1, jobs: ["video.generate"],
    submit: () => ({ outcome: "accepted", handle: { job: `legacy-${++submissions}` } }),
    collect: ({ handle }) => {
      assert.match(handle.job, /^legacy-[12]$/);
      collections++;
      return ready ? { outcome: "answered", files: { video: clip }, costUsd: 0.25 }
        : { outcome: "unreachable", reason: "synthetic job remains available for collection" };
    },
  }) });
  const previous = new old.Fx({ host: host([legacyBinding(old.adapter)], oldEngine) });
  const request = { capability: "video.generate", route, inputs: { prompt: "A retained clip", duration: 3 } };
  const directId = "a".repeat(32);
  const direct = await previous.calls.start(request, { requestId: directId, maxUsd: 0.50 });
  assert.equal(direct.status, "recoverable", JSON.stringify(direct));
  const prior = await previous.listen({ authorize: () => ({ maxUsd: 0.50 }), deliver: () => ({ video: output }) });
  let attachedId;
  const args = ["call", "video.generate", "--prompt", "A retained clip", "--duration", "3", "--live", "--json"];
  try {
    const result = JSON.parse(refused(await launch(grida, cwd, args, { ...prior.env, GRIDA_FX_BIN: oldEngine })).stdout);
    attachedId = result.operation_id;
    assert.match(attachedId, /^[a-f0-9]{32}$/);
    assert.equal((await prior.status(attachedId)).status, "recoverable");
  } finally {
    await prior.close();
  }
  assert.equal(submissions, 2);
  assert.equal(collections, 2);
  const current = new Fx({ host: host([{
    capability: "video.generate", route, transport: () => {
      currentExchanges++;
      return { phase: "not_sent", kind: "refused" };
    },
  }]) });
  const changed = await current.calls.collect(directId);
  assert.equal(changed.error.code, "binding_changed", JSON.stringify(changed));
  const changedSession = await current.listen({ authorize: () => null });
  try {
    await assert.rejects(changedSession.collect(attachedId), /compatible route binding/);
  } finally {
    await changedSession.close();
  }
  assert.equal(currentExchanges, 0);
  assert.equal(collections, 2);

  ready = true;
  const compatible = new Fx({ host: host([legacyBinding(adapter)]) });
  const exact = await compatible.listen({
    recoveryOperation: attachedId,
    authorize: () => assert.fail("a recovery-only attachment cannot authorize new work"),
    deliver: () => {
      publishAttempts++;
      throw new Error("synthetic publication failure");
    },
  });
  try {
    assert.equal((await exact.collect(attachedId)).status, "ok");
    await assert.rejects(exact.deliver(attachedId), (error) => error.args?.[1] === "deliver");
    assert.equal(publishAttempts, 1);
    await assert.rejects(exact.status("b".repeat(32)), fundingRefusal);
    refused(await launch(grida, cwd, [...args, "--fresh"], exact.env));
  } finally {
    await exact.close();
  }
  const recovered = await compatible.calls.collect(directId);
  assert.equal(recovered.status, "ok", JSON.stringify(recovered));
  const resolved = await current.calls.resolveFile(directId, recovered.outputs.video);
  assert.equal(digest(readFileSync(resolved.localPath)), digest(clip));
  const publisher = await new Fx({ host: host([]) }).listen({ authorize: () => null, deliver: ({ outputs: [file] }) => {
    copyFileSync(file.localPath, output);
    return { video: output };
  } });
  try {
    assert.equal((await publisher.deliver(attachedId)).paths.video, output);
    assert.equal(digest(readFileSync(output)), digest(clip));
  } finally {
    await publisher.close();
  }
  assert.equal(submissions, 2, "each original operation submitted once in its lifetime");
  assert.equal(collections, 4);
  assert.equal(currentExchanges, 0);
  console.log("Legacy video cutover → incompatible installed binding refused · one lifetime submit per original receipt · saved bytes redelivered without a binding");
}

const [, , grida, mode, state, cwd, kind] = process.argv;
if (mode === "--detached") {
  await detachedLauncher(grida, state, cwd, kind);
} else if (mode === "--mediated") {
  await mediatedVideo(grida);
  await legacyVideoCutover(grida);
} else {
  await mediatedVideo(grida);
  await legacyVideoCutover(grida);
  await scopedDiscovery(grida);
  await direct(grida);
  await workflows(grida);
  await sdkWorkflow();
  await workflowRouteApproval();
  await workflowDeferredRoutingApproval();
  await workflowFileConsent(grida);
  await failedDelivery(grida);
  await recovery(grida, "workflow");
  await recovery(grida, "deferred");
  await recovery(grida, "legacy-deferred");
  await recovery(grida, "call");
  await interruptionFixtureCleanup();
  await interruptDuringSnapshot(grida, "SIGINT");
  await interruptDuringSnapshot(grida, "SIGTERM");
  await operatorInterrupt(grida, "SIGINT");
  await operatorInterrupt(grida, "SIGTERM");
  await interruptedCall(grida, "SIGINT");
  await interruptedCall(grida, "SIGHUP");
  await nodeNeverStarted(grida);
  await scopedViewer(grida);
  await confinedPublication(grida);
  await nativeOutPreflight(grida);
  await callerPublication(grida);
  await confinement(grida);
}
