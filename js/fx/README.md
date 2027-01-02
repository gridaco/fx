# @grida/fx

Grida FX for JavaScript and TypeScript: an SDK to write workflow files, node types and builders,
and to plan, price and run them; the host that runs your TypeScript nodes and adapters; and the standalone
`grida-fx` command. Grida FX is a workflow engine for generative asset pipelines: write a workflow
file, and FX plans it, prices it before anything is spent, caches every paid call by its request,
and records the run. It works with one Grida Gateway key (`GG_API_KEY`), or your own provider
keys.

To run FX from a terminal, install the Grida CLI: `npm install -g grida`, then `grida fx --help`.
It pins this package. Install `@grida/fx` itself for the SDK, or for `grida-fx` on its own (in a
service you host, say):

```sh
npm install @grida/fx     # or: npm install -g @grida/fx
npx grida-fx --help
```

Stable releases use npm's default `latest` tag. Prereleases use `next`.

The engine is a native binary. npm installs it with this package, as an optional dependency for
your machine:

| Platform | Engine package |
|---|---|
| macOS on Apple silicon | `@grida/fx-darwin-arm64` |
| macOS on Intel | `@grida/fx-darwin-x64` |
| Linux on x64, glibc 2.28 or later | `@grida/fx-linux-x64-gnu` |
| Linux on arm64, glibc 2.28 or later | `@grida/fx-linux-arm64-gnu` |

**Native Windows is not supported yet**: the engine's runner uses Unix process groups and signals. Use
WSL 2, which runs the Linux packages. Linux with musl (Alpine) is not supported either. The SDK and
`grida-fx` need Node 18 or later; hosting TypeScript nodes, builders, stand-in files and
adapters needs Node 24 or later ([Writing node types](#writing-node-types)).

For the `grida` command, this package exports its launcher as `@grida/fx/cli` (`launch`,
`HOST_CONTRACT`); see [spec/distribution.md](https://github.com/gridaco/fx/blob/main/spec/distribution.md).

`grida-fx` reports what is missing when it finds no engine. If you install with
`--omit=optional`, or need a binary of your own, set `GRIDA_FX_BIN` to the path of a `grida-fx`
binary: the command and the SDK use it first.

Some steps run on Python: Python nodes, and the built-in local types such as `image.resize`, in
a TypeScript project too. Those projects also need `pip install grida`, or `GRIDA_FX_PYTHON`
pointing at a Python that has it. A project whose steps are all paid built-ins, `select`, `image.encode` and
TypeScript nodes needs only this package (and Node 24 or later for those nodes). See
[Getting started](https://github.com/gridaco/fx/blob/main/docs/guide/01-getting-started.md#when-fx-needs-python).

## Browser viewer client

The [viewer integration guide](https://github.com/gridaco/fx/blob/main/docs/guide/16-viewer-api.md)
covers browser automation, host integration, context capture, and authorization.

To recognize a document from a webview preload or a same-origin host, call
`isFxViewerDocument(document)` from `@grida/fx/viewer/client` after its head is
parsed. It checks the v1 HTML marker locally. Older viewers can return `false`
and still support `ViewerClient`. Use the marker for branding and `getContext()`
for the loaded plan, run or catalog.

Use the separate browser-safe entry to communicate with an **already loaded** FX
viewer window. It does not start an engine or open a tab:

```ts
import { ViewerClient } from "@grida/fx/viewer/client";

// Use the window and URL your application actually opened.
const client = new ViewerClient({
  targetWindow: viewerWindow,
  origin: new URL(viewerUrl).origin,
});
const unsubscribe = await client.subscribe((context) => console.log(context.selection));
const context = await client.getContext(); // capture afresh when the user sends a message
await client.present({ action: "reveal_instance", instance_id: "prepare#1" });
unsubscribe();
client.dispose();
```

Use one client per source/target window pair and share it between local listeners.
`getContext()` and `present()` return promises; `subscribe()` returns a promise
for a local unsubscribe function. Options also accept `sourceWindow` (defaults to
the current window) and `timeoutMs` (10 seconds by default). Public types and
`ViewerClientError` are exported from this same entry. Errors have a `code`:
for example `not_ready`, `not_found`, `unsupported_version`, or `timeout`. A timeout
does not prove an action was unapplied; presentation is never automatically retried.

Actions are `reveal_instance` with a recorded `instance_id`, `open_scope` with a
recorded `scope_id` or `null`, `clear_selection`, and `fit`. Context identifies the
current subject, scope and selection, without graph/value payloads or private file
paths. Inspection of a take never changes the workflow's execution pick.

`includeValues: true` opts into recorded value selections (`kind: "value"`, `value_id`,
`scope_id`) and `present({ action: "reveal_value", value_id })`. It is independent of
`includeNotes`. Values remain private to the rendered view: context carries references,
not content. Default clients receive null when a value is selected. Schema defaults on
custom nodes are available while planning, just as they are for built-in nodes; body-only
fallbacks are not inferred. No extra constant/preview nodes are needed to display data.

The viewer accepts same-origin peers. A cross-origin host must first be explicitly
authorized by trusted code in the viewer realm using
`window.fx_viewer.allowHost(hostWindow, hostOrigin)`. Parent/opener identity alone
does not authorize it. Existing HTTP/framing policies remain in force; the default
local server does not become cross-origin frameable. Browser automation can use
`window.fx_viewer.getContext()`, `.present(action)` and `.subscribe(listener)`
directly in the viewer realm.

After viewer navigation/reload, dispose the old client and create/subscribe a new
one. Disposal clears messaging resources; it does not close the viewer. The
[page API contract](https://github.com/gridaco/fx/blob/main/spec/viewer.md)
defines wire messages, trust, context and compatibility.

This subpath imports no Node SDK, engine launcher, UI or Node type declarations.
Normal npm installation can still install the matching optional engine package;
those files are not included in a browser bundle. The viewer application itself
ships with the engine; this entry is a client, not a rendering/component SDK.

## Hosted direct calls

Use `Fx` in a trusted Node.js application to generate one image or text-to-video
clip with FX. Keep a private state directory and a nonsecret funding identifier
for the application's approved scope. Supply admitted bindings with either an
explicit provider credential or a versioned application `adapter()`.

```ts
import { Fx } from "@grida/fx";

const fx = new Fx({
  host: {
    directory: fxStateDirectory,
    authority: fundingScopeId,
    bindings: [
      {
        capability: "video.generate",
        route: "alibaba/wan-3.0@gg",
        credentials: { provider: "gg", apiKey: ggApiKey },
      },
    ],
  },
});
const request = {
  capability: "video.generate",
  route: "alibaba/wan-3.0@gg",
  inputs: { prompt: "A copper lantern turning slowly", duration: 5, resolution: "720p" },
} as const;

// The application approves maxUsd and saves requestId before invoking FX.
const result = await fx.calls.start(request, { requestId, maxUsd });
if (result.status === "ok" && result.capability === "video.generate") {
  const file = await fx.calls.resolveFile(requestId, result.outputs.video);
  if (file.status === "ok" && file.localPath) await deliver(file.localPath);
}
```

Use `fx.calls.estimate(request)` for an optional advisory forecast, or
`fx.routes.list("video.generate")` to inspect admitted routes. An application
binding supplies `{ route: routeEntry, adapter: motionJobs }`. For an animated
GIF, choose an image route declaring `gif_output` and pass
`inputs: { prompt, output_format: "gif" }`.

For WebP, use a PNG-capable image route and add `export` alongside `inputs`.
Omit `quality` for lossless color, or pass an integer from 0 to 100 for lossy
color. The engine preserves alpha and performs the conversion locally.

```ts
const image = await fx.calls.start({
  capability: "image.generate",
  route: "image-b@acme",
  inputs: { prompt: "A folded kite" },
  export: { format: "webp", quality: 85 },
}, { requestId, maxUsd });
if (image.status === "ok" && image.capability === "image.generate") {
  const file = await fx.calls.resolveFile(requestId, image.outputs.image);
  if (file.status === "ok" && file.localPath) await deliver(file.localPath);
}
```

Substitute a route your application provides. A new approved request ID asks for
fresh work. If the local export fails after generation, `fx.calls.collect(requestId)`
can retry it using the retained PNG. To compare several qualities from one
generation, use a workflow with
[`fx/image.encode@1`](https://github.com/gridaco/fx/blob/main/docs/guide/03-nodes.md#export-a-still-png-as-webp).

After a restart, construct a client for the same state directory and authority
and call `fx.calls.status(requestId)`. To recover a retained job, reattach the
compatible binding and call `fx.calls.collect(requestId)`. Resolve the recorded
output again whenever the application needs to retry delivery. See the
[hosted SDK contract](../../spec/sdk.md#hosted-direct-calls).

## Launcher-attached CLI and workflows

Listen once to let ordinary commands use your application's host context.
Give each command the session environment with its normal working directory.

```ts
import { spawn } from "node:child_process";
import { once } from "node:events";
import { Fx } from "@grida/fx";

const fx = new Fx({ host });
const session = await fx.listen({
  async authorize(operation) {
    await journal.link(commandId, operation.id);
    return spendingPolicy.decide(operation); // { maxUsd } or null
  },
  authorizeFiles: (transfer) => filePolicy.allows(transfer),
  onAccepted: (receipt) => journal.recordAcceptance(receipt),
  deliver: ({ id, outputs }) => publishNamedFiles(id, outputs),
});

try {
  const child = spawn("grida", ["fx", "run", "poster.yaml", "--live"], {
    cwd: projectDirectory,
    env: { ...process.env, ...session.env },
    stdio: "inherit",
  });
  const [status] = await once(child, "exit");
  if (status !== 0) throw new Error("FX did not finish the workflow");
} finally {
  await session.close();
}
```

The launcher and the host callbacks are application code. For a confined shell,
call `session.connect()` and pass its `socket` as the fourth entry in `stdio` and
its `env` to the child. Close the launcher's socket copy after spawning. One shell
can run sequential and concurrent commands over that connection. The supervisor
keeps provider credentials and the receipt store outside the shell. With the same retained host scope,
`session.status(id)`, `session.collect(id)`, and `session.deliver(id)` reconcile
the operation from the ID saved during authorization. For direct SDK workflow
execution, call `fx.workflows.prepare(target)` and
`fx.workflows.run(plan, { live: true, name, maxUsd, onAuthorize })`. The optional
`onAuthorize` callback can save the operation ID before the SDK approves spend.
`authorizeFiles` approves exact reference bytes for a concrete provider call.
To reopen an accepted workflow viewer, run
`grida fx inspect OPERATION_ID --standalone` under the original attachment.
[Host protocol](../../spec/host.md) · [SDK contract](../../spec/sdk.md#launcher-attached-cli-and-workflows)

## One-shot image calls

Use `HostedCalls` in a Node.js application to prepare an image generation
request through an FX selector. Keep the application's private state directory
and funding scope available for later status lookups.

```ts
import { HostedCalls } from "@grida/fx";
import { mkdtemp } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

const directory = await mkdtemp(join(tmpdir(), "fx-images-"));
const apiKey = process.env.OPENROUTER_API_KEY;
const calls = new HostedCalls({
  directory,
  authority: "my-openrouter-account",
  ...(apiKey ? { credentials: { provider: "openrouter", apiKey } } : {}),
});
const preview = await calls.prepare({
  route: "openai/gpt-image-2.5-sunburst@openrouter",
  prompt: "A blue compass icon on a white square",
});
if (preview.status === "planned") {
  console.log(preview.route, preview.forecast);
} else {
  console.log(preview.error.code);
}
```

After approval, call `start(preview, { requestId, maxUsd, onAccepted })` with a
planned preview, the approved dollar ceiling and a caller-generated request ID
of 32 lowercase hexadecimal characters. Save that ID before starting. After
restart, create a client for the same directory and authority and call
`status(requestId)` to retrieve the original artifact or its recorded outcome.
Pass a typed `adapter` in place of `credentials` when the application owns the
provider connection. See the [one-shot SDK contract](../../spec/sdk.md#one-shot-image-calls).

## The Node SDK

Every function drives the engine and reads the JSON it prints. Planning never spends; a run
spends only with `live: true`, within a ceiling.

```ts
import { plan, run } from "@grida/fx";

const planned = await plan("workflows/icon.yaml", { inputs: { name: "copper lantern" } });
console.log(planned.ok, planned.estimate); // { lowUsd, highUsd, ceilingUsd }

const result = await run(planned, { live: true }); // the plan's own target, inputs and ceiling
console.log(result.ok, result.chargedUsd, result.failed);
const icon = result.outputs.icon; // a RunFile: digest, kind, path, read()
```

The engine checks the environment, then the project's `.env`. On macOS and Linux, builds with
saved-key support also check Grida's store for eligible keys. Run `npx grida-fx doctor` from your
project to see which source the SDK's engine found. See
[Provider keys](../../spec/providers.md#1-keys-and-endpoints).

Cost forecasts can be unknown. `planned.estimate.lowUsd` and `highUsd` are `null` when
unpriced calls prevent a complete total. `planned.forecast` also exposes `knownLowUsd`,
`knownHighUsd` and `unpricedCalls`; these describe the priced subtotal and its missing coverage.
`requireEstimates: true` asks the engine to refuse uncached paid work without an applicable
forecast. A route's `cap_usd` is a budget allowance and does not satisfy this option.

An unpriced live call reserves the remaining applicable run/step budget. A provider-reported
charge releases the unused reservation; an unreported charge consumes it for budget bookkeeping,
while the actual cost stays unknown. Competing calls wait for temporary reservations to settle.
An FX reservation controls admission and bookkeeping; the provider may charge more.

- `plan(target, options)`: the expanded graph (`plan.graph`, fx-graph-v1 or fx-graph-v2) and its price
  (`plan.price`), with `ok`, `problems`, `estimate` and `phases`, from one engine invocation.
  A new `run(plan)` reuses its resolved model facts; authored project configuration
  is still checked again.
- `expand`, `identity`, `price`: the documents of `grida-fx expand`, `identity` and `price`.
- `run(target | plan, options)`: plans new runs first (problems reject with `PlanRefused`),
  runs, and reads the run back: `ok`, `incomplete`, `chargedUsd`, `failed`, `outputs`, `steps`,
  `callRecoveries`.
  Named resumes and existing `runDir` folders are planned directly by the engine using their
  recorded model facts, including when passed a `Plan`; an engine refusal rejects with
  `FxError` and its explanation.
  A failed step does not reject.
- `project(runDir)` and `inspect(runOrWorkflowId, { attempt, verify })`: a run's record and summary.
- `loadRun(target, { attempt, verify })`: a `RunRecord` with a pinned absolute `runDir` and
  engine `inspection`. Its `snapshot()`, `events({ after, limit })` and async
  `follow({ after, pollIntervalMs, signal })` methods use the same public reader as
  the CLI. Following yields nonempty bounded batches until broken or aborted,
  including across resumes. It owns no execution process or exit code.
  Observation documents preserve `scopes_updated.skip_reasons` and
  `node_skipped.skip_reason`: engine cause codes and related instance IDs, without
  author-written reason text. See [recorded skip reasons](../../spec/skip-reasons.md);
  older records may have no cause.
- `rerun(runId, { attempt, requestId })` starts another attempt from verified saved
  context and returns a `RunResult` with `runId` and `attemptNumber`. Pass `attempt`
  to choose the source attempt. Reuse the same `requestId` when retrying a start
  request. `runHistory(runId)` lists the numbered attempts and their exact folders.
  Use `loadRun(runId, { attempt })` to open one for observation or control.
  A duplicate start can return `exitCode: 0` for the accepted request. Read
  `ok` and `incomplete` for the recorded attempt outcome.
- `listFiles(runDirOrSavedPlan, { project, instanceId })` and
  `record.listFiles({ project, instanceId })`: portable artifact/source targets,
  with their recorded role and optional `instanceId`/`scopeId` associations.
- `resolveFile(runDirOrSavedPlan, reference, { project, sourceRoot })` and
  `record.resolveFile(reference, { project, sourceRoot })`: the captured viewer
  `subject`/`target` resolved by the engine to `{ target, localPath, sourceMatch, reason }`.
  `localPath` is private native data, or `null` when no local copy is available.
  Artifacts verify recorded bytes; sources are current editable files, so
  `sourceMatch: "changed"` does not prevent opening. Bind source access explicitly
  with `project`, and `sourceRoot` when its owning root differs from the planning
  project. Closure-only helper labels always need explicit `sourceRoot`, which
  resolves their complete recorded label; FX does not infer package ownership
  from current configuration or discover installed packages.
  Neither job loads author code or opens files itself. Structured
  refusals raise `FileAccessError` with `code` and `document`. See the
  [file access contract](../../spec/files.md).
- `inspectControl(run)`, `pause(run, { invocation, wait, timeout })`, and
  `cancel(run, { invocation, wait, timeout })` control an exact run independently
  of the viewer. Pause drains active steps before recording the pause. Use
  `resume(run, options)` to continue from the saved attempt and receive a
  `RunResult`. Pass `requireEstimates: true` to require forecasts for uncached paid
  work on resume. Control results keep their `lower_snake_case` wire fields.
  Structured control failures raise `RunControlError` with `code` and `result`.
- `listRuns({ workflow })`: the project's runs, newest first, each with its `folder`, a `runDir`
  resolved against `cwd`, and `lower_snake_case` wire fields (`state`, `placement`,
  `charged_usd`, …). `removeRuns(runs, { preview })`: removes exactly the runs given (filter
  `listRuns` yourself); `preview: true` removes nothing. A refused or partial run is an entry's
  `outcome`, not a rejection; a RUN that is not a run raises `RunRemovalError` with `code` and
  `run`, before anything is removed.
- `binary()` and `engineVersion()`: the engine in use.

A target is a workflow file, a workflow id, or a builder: `file.ts:function`
([Builders](#builders)) or `file.py:function`. Options: `inputs` (values), `inputFiles`,
`routes`, `args` (a builder's arguments), `maxUsd`, `requireEstimates`, `cwd`, `env` (for example `GRIDA_FX_PYTHON`
or `GRIDA_FX_NODE`) and `signal` (an `AbortSignal`). The `run` operation also takes `live`, `recover`, `yesUpTo`,
`deliver`, `standIn` (a function that answers the run's paid calls, [Stand-ins](#stand-ins)), and
one of `name` (create-only), `resume` (require-existing), or `runDir` (explicit-folder
create/resume). Relative paths start at `cwd`. The engine's errors reject with `FxError`, which
carries its `exitCode` and `stderr`.

Use `live: true, recover: true` with `resume` or an existing `runDir` and the original planning
options to collect retained provider tasks without allowing new managed calls. Recovery needs
no new dollar ceiling. The recorded `callRecoveries` events include the `status` and
`original_charged_usd` when known. An older task's booking may be unknown even when `chargedUsd`
has the run's total spend. Recovered results appear in the usual outputs and add $0 to that total.

The engine reads model selections and `provider_preferences` from `fx.yaml`. They are defaults:
a structured-generation step's `route: "openai/gpt-6-astra"` selects another model with its
capability's provider preference; `route: "openai/gpt-6-astra@openrouter"` overrides the provider too.
The SDK's `routes` option names route-table files (`--routes`), not model selections. Normal
SDK `plan` and `run` consume this project configuration without a separate resolver. See
[model and provider selection](../../docs/guide/13-providers.md#choose-a-model-and-a-provider).

The SDK and `grida-fx` start the engine with your environment plus `GRIDA_FX_SDK_NODE`, the Node
running them (not set under Bun or Deno), and `GRIDA_FX_SDK_NODE_HOST`, this package's own node
host; an `env` you pass wins. The engine hosts TypeScript nodes on `GRIDA_FX_NODE` when it is set,
else on that Node, else on `node` on `PATH`, and with the `@grida/fx` of the workflow's project
when it has one, else with that of the project you run from, else with this one. When this one
hosts them, run records and messages name its folder `@grida/fx`, never its absolute path.

Aborting a `run` requests graceful cancellation once with SIGTERM and waits for engine cleanup
before rejecting. There is no automatic runner force timer; stuck cleanup can keep the promise
pending. Aborting only a control waiter ends that wait without retracting accepted cancellation.
See [Stopping and continuing a run](../../docs/guide/08-run-control.md) for guarded requests,
wait timeouts, local completion and unknown remote outcomes. These APIs describe current source;
check your installed version for availability.

Observation abort stops only its reader. Apply an entire batch before checkpointing
its opaque cursor; `RunObservationError` keeps a reader's `code` and `document`.
Inspection and a later snapshot are independent samples. See
[Working with runs from an SDK](../../docs/guide/09-sdk-runs.md) for saved/named
records and observing another process. SDK execution still suppresses viewer
hosting and returns after completion.

## Writing workflows

```ts
import { writeFile } from "node:fs/promises";
import { expr, toYaml, workflow } from "@grida/fx";

const icon = workflow({
  id: "icon",
  title: "One item icon",
  inputs: { name: { type: "string", description: "What the item is" } },
  steps: {
    draw: {
      uses: "fx/image.generate@1",
      with: { prompt: `A single ${expr("inputs.name")} game icon`, background: "transparent" },
    },
  },
  outputs: { icon: expr("steps.draw.outputs.image") },
});
await writeFile("workflows/icon.yaml", toYaml(icon));
```

`toYaml` writes the strict YAML subset the engine reads, as the engine writes it: every string
that would read back as something else (`on`, `017`, `2026-10-05`, a digest) is quoted.

To choose a node card's video and poster, set its workflow step's
`preview: { video: "native", poster: "cover" }`. The values are literal names of that node's
scalar video and image output ports, not expressions, paths or URLs. `poster` is optional;
without it the browser reads the video's first frame. An explicit preview overrides automatic
image selection, and the poster remains visible if the browser cannot play the video. The
node produces both files; viewing does not convert media or change execution results.

## Writing node types

A node type is an export declared with `node`. Node 24 or later runs the project's `.ts` files as
they are, stripping their types: there is no build step, and the engine runs each node in this
package's node host. [hello-ts](https://github.com/gridaco/fx/tree/main/examples/hello-ts) is a
whole project of them.

```ts
// nodes/greet.ts
import { node } from "@grida/fx";

export const greet = node(
  { name: "greet", params: { name: "string" }, outputs: { text: "text/plain" } },
  (ctx) => ({ text: ctx.out.text(`Hello, ${ctx.params.name}!\n`) }),
);
```

A workflow uses it as `uses: ./nodes/greet.ts#greet`. The
[node guide](https://github.com/gridaco/fx/blob/main/docs/guide/03-nodes.md#writing-a-node-type-in-typescript)
covers declarations, `ctx`, paid calls, judges, agents and versions.

- **Declarations type the body**, through `const` type parameters: an input of one file is an
  `InputFile`, a list (`image[]`) a readonly array, a keyed collection (`image{}`) a
  `ReadonlyMap` in the collection's order; params take their declared types (`"integer"` is a
  `number`, `["x", "y"]` is `"x" | "y"`, a JSON Schema its type, and `"array"`, `"object"` or a
  schema that says nothing narrower JSON values you can pass on to a request, a fact or
  `ctx.out.json`); optional ones are optional properties, with a default or without. The body
  returns exactly the declared outputs: an `Output` from `ctx.out`, an `InputFile`, or arrays
  and `Map`s of them. `tsc` refuses anything else, and a declaration field `node()` doesn't
  know. A member set to `undefined` is left out (`{ type: "integer", default: undefined }` has no
  default).
- **Params are checked when the node runs**, since a step may bind one to an expression: before
  the body starts, each value is checked against its declaration, and the first that doesn't fit
  fails the node (`param side: "up" is not one of ["left","right"]`). A `null` for an optional
  param (bound to an input nobody gave) leaves it out, as if the step hadn't set it.
- **`ctx`** has `inputs`, `params`, `instance`, `read` (`bytes`, `text`, `json`; no image
  decoding), `out` (`png` of encoded bytes, `bytes`, `text`, `json`, `path`, `file`), `workPath`,
  `state`, `fact`, `annotate`, `progress`, `prompt`, `capability` (and `imageGenerate`,
  `imageEdit`, `structuredGenerate`), `agent`, `tool`, `signal` (an `AbortSignal`) and `fail`.
  `ctx.read` takes an `InputFile`, or the name of an input of one file that isn't optional; one
  absent anyway fails the node with `input <name> is absent`.
- **Programs** run with `ctx.tool(name).run(argv, { cwd, timeoutS, env, check })` in a session of
  their own. At `timeoutS` seconds (`null` or left out: no limit; anything but a number above 0
  rejects with a `TypeError`), when `ctx.signal` aborts, and when the run ends, the program is
  killed with everything it started.
- **Agent tools** are `tool({ name, description, parameters }, handler)`, with `parameters` a
  JSON Schema written in place (or `as const`) that types the handler's arguments; a handler
  returns text, a JSON value or a `ToolReply`.
- **Errors:** `throw ctx.fail("…")` fails the node on purpose. What the engine refuses reaches the
  body as an `EngineError` (`CallRefused`, `CallFailed`, `OverBound`, `NotLive`, …), which it may
  catch.
- **Values sent to the engine are checked**: `NaN`, infinities, integers beyond 2^53,
  `undefined` in an array or as a whole value, and objects that aren't plain are refused with a
  sentence that says where, rather than coerced as `JSON.stringify` would. An object member that
  is `undefined` is left out, as `JSON.stringify` and `toYaml` leave it out. The types say the
  same: what the SDK takes is a `JsonInput` (readonly arrays and objects, members that may be
  `undefined`), and a capability request or a prompt's variables a `RequestObject`, whose
  `RequestValue`s may hold `InputFile`s and `Output`s; what it hands out is a `JsonValue`.

The project is ES modules, in Node's type-stripping dialect: `"type": "module"` in `package.json`;
erasable syntax only (no `enum`, `namespace` or parameter properties); imports name the `.ts` file;
`#` subpath imports (package.json `imports`) instead of tsconfig `paths`. Node modules are `.ts`,
`.mts`, `.js` or `.mjs`. For type checking (`npm install --save-dev typescript @types/node`):

```json
{
  "compilerOptions": {
    "module": "nodenext",
    "strict": true,
    "noEmit": true,
    "allowImportingTsExtensions": true,
    "erasableSyntaxOnly": true,
    "verbatimModuleSyntax": true
  }
}
```

Node strips no types under `node_modules`, so a package of node types you publish ships
JavaScript and `.d.ts`, as this one does. Bun runs the SDK, but cannot host nodes: it has no
`module.registerHooks`, which the host uses to learn which files each node imports.

## Builders

A builder is an exported function, sync or async, that returns `workflow(…)`'s document. The
engine calls it with one object of the `--arg` strings:

```ts
// workflows/badges.ts
import { expr, workflow } from "@grida/fx";

export function build(args: { count?: string }) {
  const count = Number(args.count ?? "2");
  const steps = Object.fromEntries(
    Array.from({ length: count }, (_, i) => [`badge_${i}`, { uses: "./nodes/badge.ts#badge" }]),
  );
  return workflow({
    id: "badges",
    title: `${count} badges`,
    steps,
    outputs: { first: expr("steps.badge_0.outputs.image") },
  });
}
```

```sh
npx grida-fx plan workflows/badges.ts:build --arg count=3
```

From the SDK, `plan("workflows/badges.ts:build", { args: { count: 3 } })`. Its takes file,
`badges.takes.yaml`, goes beside the builder's file.
[item-icons](https://github.com/gridaco/fx/tree/main/examples/item-icons) builds its workflow
from a web game's own item table, and answers its paid calls offline with a stand-in.

## Stand-ins

`run(target, { standIn })` answers the run's paid calls with your function, in your own process:
offline, for nothing, with the answers your test chooses. Everything else is a real run.

```ts
import { Answer, DECLINE, run, type StandInCall } from "@grida/fx";

function answer(call: StandInCall) {
  if (call.capability !== "structured.generate") return DECLINE;
  return Answer.json({ caption: "a copper lantern" });
}

const result = await run("workflows/caption.yaml", { standIn: answer });
console.log(result.ok, result.standIn, result.chargedUsd); // true true 0
```

- **The call** has `capability`, `route`, `key`, `take`, `takes`, `instance`, `request` (its
  files as `InputFile`s), `files` (a `ReadonlyMap` by digest), `params` and `signal`, aborted when
  the engine abandons the call. Calls come one at a time, in the order the engine asks.
- **An answer** is `{ files: { name: file }, data }`, each file a `Uint8Array`, `{ bytes, kind }`,
  an `InputFile` or a file `URL`; `Answer.json`, `Answer.turn` and `Answer.submit` build the
  common ones. `DECLINE` leaves the call to fail as not live; `isDecline(value)` tells it from an
  answer, for a stand-in that asks another first (`value === DECLINE` does not narrow the type).
- **Throw** `new CallRefused("…")` or `new CallFailed("…")` to refuse or fail the call. Anything
  else thrown, or `undefined` returned, stops the run, and `run` rejects with what was thrown.
- **A stand-in run is never live** and runs every phase: `live: true` and `yesUpTo` are refused.
  `result.standIn` says whether a run had a stand-in.
- **macOS and Linux:** the SDK gives the engine a Unix-domain socket on its standard input
  (`--stand-in -`). This needs no Node 24, and works under Bun too.

The command takes a stand-in from a file instead:
`grida-fx run … --stand-in tests/stand-in.ts#answer`, the function an export of that file, hosted
on Node 24 or later. The
[stand-in guide](https://github.com/gridaco/fx/blob/main/docs/guide/05-running.md#stand-ins-testing-without-a-provider)
has the whole contract.

## Project adapters: a provider of your own

A project serves a provider FX does not ship with its own adapter, which the engine runs in this
package's node host
([adapters.md §9](https://github.com/gridaco/fx/blob/main/spec/adapters.md#9-project-adapters);
the whole job, from the declaration to checking it offline, is the guide's
[Community providers](https://github.com/gridaco/fx/blob/main/docs/guide/15-community-providers.md)).
`fx.yaml` declares the provider and names the adapter, `<path>#<export>`:

```yaml
providers:
  acme:
    credential: { variable: ACME_API_KEY }
    base_url: { default: "https://api.acme.test/v1" }
    download_hosts: [files.acme.test]
    adapter: adapters/acme.ts#acme
```

```ts
// adapters/acme.ts
import { adapter, Answered, FetchError } from "@grida/fx";

const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));

export const acme = adapter({
  requests: ["structured.generate"],
  jobs: ["video.generate"],
  // One structured.generate request, sent once.
  send: async (call) => {
    let response;
    try {
      response = await call.fetch(`${call.baseUrl}/chat`, {
        method: "POST",
        json: { model: call.route.model, prompt: String(call.request.prompt) },
        credential: true,
        timeoutS: 60,
      });
    } catch (error) {
      if (!(error instanceof FetchError)) throw error;
      // refused, not_sent or after_send (adapters.md §3.2)
      if (error.phase === "refused") return { outcome: "refused", reason: error.reason };
      if (error.phase === "not_sent") return { outcome: "not_received", reason: error.reason };
      return { outcome: "failed", reason: error.reason, retryable: true };
    }
    if (response.status !== 200) {
      const reason = `acme returned HTTP ${response.status}`;
      return { outcome: "failed", reason, retryable: response.status >= 500 };
    }
    const body = response.json() as { answer: { name: string }; cost_usd?: number };
    return Answered.json(body.answer, { costUsd: body.cost_usd });
  },
  // A video.generate job, submitted once.
  submit: async (call) => {
    let response;
    try {
      response = await call.fetch(`${call.baseUrl}/videos`, {
        method: "POST",
        json: { prompt: String(call.request.prompt) },
        credential: true,
        timeoutS: 60,
      });
    } catch (error) {
      if (!(error instanceof FetchError)) throw error;
      if (error.phase === "refused") return { outcome: "refused", reason: error.reason };
      if (error.phase === "not_sent") return { outcome: "not_received", reason: error.reason };
      return { outcome: "uncertain", reason: error.reason }; // acme may have taken the job
    }
    if (response.status !== 202) {
      return { outcome: "uncertain", reason: `acme returned HTTP ${response.status}` };
    }
    return { outcome: "accepted", handle: { id: (response.json() as { id: string }).id } };
  },
  // Polls with its own clock, until its own deadline.
  collect: async (call) => {
    for (let poll = 0; poll < 120; poll += 1) {
      let job: { status: string; url: string; cost_usd?: number } | undefined;
      try {
        const url = `${call.baseUrl}/videos/${call.handle.id}`;
        const response = await call.fetch(url, { credential: true, timeoutS: 30 });
        if (response.status === 200) job = response.json() as typeof job;
      } catch (error) {
        if (!(error instanceof FetchError)) throw error; // a poll that saw nothing
      }
      if (job?.status === "failed") {
        return { outcome: "ended", reason: "acme could not make the video", costUsd: job.cost_usd };
      }
      if (job?.status === "done") {
        let clip;
        try {
          clip = await call.fetch(job.url, { lane: "download", timeoutS: 120 });
        } catch (error) {
          if (!(error instanceof FetchError)) throw error;
          return { outcome: "unreachable", reason: error.reason }; // a later run collects it again
        }
        if (clip.status !== 200) {
          const reason = `acme's video download returned HTTP ${clip.status}`;
          return { outcome: "unreachable", reason };
        }
        return { outcome: "answered", files: { video: clip.body }, costUsd: job.cost_usd };
      }
      await sleep(5000);
    }
    return { outcome: "unreachable", reason: "acme's video is still being made" };
  },
  version: 1,
});
```

- **The declaration.** `adapter({ requests, jobs, send, submit, collect, version })`, exported
  from a project module. `send` serves each capability of `requests`; `submit` and `collect`
  each of `jobs`. `version` is an integer of at least 0, which `grida-fx lock` locks as a node
  type's; without one, every edit to the module or a project module it imports changes the
  identity of its routes. Planning loads the module, so its top-level code runs then too. `tsc`
  refuses a declaration without a capability, `requests` without `send`, `jobs` without `submit`
  and `collect`, and a field `adapter()` doesn't know; the declaration is checked again when the
  module loads.
- **The call.** Each function takes an `AdapterCall`: `capability` (typed as the capabilities
  the function serves), `route.id`, `.model`, `.provider` and `.contract`, `baseUrl`, `key`,
  `attempt`, `takes` and `take`, `handle` (in `collect`), `request` (every file in it an
  `AdapterFile`: `digest`, `kind`, `size`, `path`, `bytes()`), `files` (the same files by
  digest) and `signal`, aborted when the engine drops the call. A function or an async function;
  calls are answered at once, in any order, on the host's one event loop.
- **The outcome** is a plain object named by `outcome`. `send` returns `answered`,
  `not_received` (provably not received: sent again), `refused` (nothing was sent) or `failed`
  (`retryable` says whether to try again); `submit` returns `accepted` with a handle,
  `uncertain`, or one of the last three; `collect` returns `answered`, `ended` or
  `unreachable`. `costUsd` is the provider's own figure: left out, the engine charges the whole
  hold or the route's cap. An answer's files are as a stand-in's (`Answered.json(value)` for
  `structured.generate`), and the engine checks them as it checks a provider's. `tsc` refuses an
  outcome its function's method does not take and a member it does not have (`cost_usd` for
  `costUsd`); a function written on its own says its type (`async function send(call:
  AdapterCall): Promise<SendOutcome>`; `collect` takes a `CollectCall`). Anything thrown, or
  another value, ends the call as if the host were lost.
- **The network.** `await call.fetch(url, { method, headers, json, body, contentType, lane,
  credential, timeoutS, maxResponseBytes })` makes one exchange through the engine: never
  retried, no redirect followed, at most 300 seconds and 64 MiB. With `credential: true` the
  engine attaches the declaration's key, only to the base URL's origin, so the code never handles
  it; downloads (`lane: "download"`) are held to `download_hosts`. It resolves to a
  `FetchResponse` (`status`, `headers` as `[name, value]` pairs, `body` bytes, `json()`,
  `text()`) or rejects with a `FetchError` (`phase`, `reason`). An adapter may use its own HTTP
  client (`fetch`, say) instead, keeping the same rules itself, and sending nothing while
  `GRIDA_FX_NETWORK` is `off`, which the engine cannot stop for it; its host's environment has
  its own declaration's key and no other's.
- **Testing.** `grida-fx run … --live --max-usd 1` with `GRIDA_FX_NETWORK=off` runs the adapter
  with every `fetch` refused before it leaves; `new AdapterCall(params, { fetch })` builds a call
  for a unit test, with a function standing in for the engine.

The [guide](https://github.com/gridaco/fx/tree/main/docs/guide) covers workflow files, nodes,
cost and cache, and running.

## Provider-native operations and diagnostics

Standard capability schemas do not limit the adapter extension path. A project
node may call an adapter-declared custom capability with arbitrary data and
files. The adapter implements its provider's wire and job semantics; FX still
owns routing, identity, caching, holds, settlement and resume. The complete
[native harness](../../fixtures/native/README.md) demonstrates unknown fields,
file transport, cancellation, collection without resubmission and independent
call-cache replay in both languages.

Failure outcomes accept `diagnostic: { source, phase, ... }` (the exported
`AdapterDiagnostic` type). Optional fields include `operation`, `httpStatus`,
`code`, `field`, `message`, `requestId`, `taskId`, `detail`, `redacted` and
`truncated`. A body sees sanitized evidence in `EngineError.data.diagnostic`;
`RunResult.steps[id].diagnostic` and saved inspection/observation expose its
recorded lower_snake_case fields. Legacy records may have no diagnostic. Evidence
never changes retry or billing.

## Workflow notes

`workflow({ id, title, notes: { help: { text: "## Reference", about: "draw" } }, steps })`
authors static documentation; group steps also accept `notes`. The exported `Note` type
requires exactly one of `text` or `file`, with optional `format: "markdown" | "text"`
(Markdown by default). The SDK preserves declarations; only the engine reads source files
and captures notes. See the [note contract](https://github.com/gridaco/fx/blob/main/spec/notes.md).

For note selection context, construct `ViewerClient` with `includeNotes: true`. The default
preserves protocol-v1 selection shapes; see the [viewer API](https://github.com/gridaco/fx/blob/main/spec/viewer.md).

## Answer a waiting step

Use `run(target, { name: "review", waitForAnswers: true })` to keep a named run attached while another client supplies input. In the [waiting example](https://github.com/gridaco/fx/blob/main/fixtures/waiting/workflow.yaml), a build system supplies a revision without a prompt and a reviewer picks one of the saved images.

```js
import { listRequests, respond } from "@grida/fx";

const run = "review-variants/review";
const pending = (await listRequests(run)).filter(r => r.state.status === "pending");
const revision = pending.find(r => r.step === "revision#1");
if (revision) await respond(run, revision.id, "rev-42");

const image = pending.find(r => r.step === "choose#1");
if (image) await respond(run, image.id, { variant: "b" });
```

`listRequests(run)` reads the durable requests directly. For a viewer link, call `inspectRequests(run)`, or pass `{ register: true }` to register the run too. The result includes `viewer_url` when the local service can serve the run. The engine checks every response against the saved schema and any frozen candidate keys. A conflicting submission raises `AnswerError` with the recorded winner.
