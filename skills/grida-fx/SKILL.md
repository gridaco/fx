---
name: grida-fx
description: Author, plan, run, debug, and inspect Grida FX workflows using its installed CLI and SDKs. Use for FX workflow YAML, Python and TypeScript nodes and builders, JavaScript workflow authoring, stand-ins, routes, models and providers FX does not list (community providers and their adapters), budgets, caching, run artifacts, and the local viewer.
---

# Grida FX

Use FX to describe work as a dependency graph with declared inputs and outputs.
The engine owns planning, scheduling, identities, caches, paid-call admission,
retries, and run records. AI generation is one application; ordinary local code
also runs as workflow steps.

Work in the user's project using installed packages. A repository clone, Rust,
Bun, Docker, and a frontend build are not prerequisites. Preserve existing project
structure and package-manager choices.

The concise [FX reference](https://grida.co/fx/llms.txt) covers workflow syntax,
common commands, runnable recipes and links to detailed guides. It takes
precedence over this skill. Compare its version with `grida fx --version` and use
the installed `--help` for that installation.

## Establish the installed interface

Prefer the user's existing installation. Check its version and command help
before relying on a feature:

```sh
grida fx --version
grida fx --help
```

### `grida fx` and `grida-fx` are the same FX

FX can be started three ways. All three are the same FX: the same verbs and
options, the same project files, cache and run records.

- `grida fx <verb>`: FX inside the Grida CLI (`npm install -g grida`). This is the
  usual way; updating `grida` updates FX.
- `grida-fx <verb>`: FX on its own, installed with the `@grida/fx` package (the
  JavaScript SDK). Found where a project depends on `@grida/fx`, or on a server or
  CI image that needs only FX.
- `python -m grida.fx <verb>`: FX from the Python package (`grida` on PyPI).

Use whichever the project already has. Help, errors and hints name the command
you ran; follow them as written. Two installations can hold different FX versions:
`--version` prints the FX version for any of them (`grida-fx 0.2.0`), including
under `grida fx`.

Choose the installation appropriate to the project:

```sh
# Node 24+: the grida command, which carries FX as `grida fx`.
npm install -g grida
grida fx --version

# Or run it without a global installation.
npx --yes grida fx --version

# JavaScript/TypeScript SDK in a project (Node 18+; TypeScript nodes and builders
# need Node 24+); it also provides `grida-fx`.
npm install @grida/fx

# Python 3.11+: install into the project's virtual environment.
python -m pip install 'grida>=0.2.0'
python -m grida.fx --version
```

These examples target FX 0.2; TypeScript nodes, builders and stand-in files need
FX 0.6 or later. The Python version floor matters: the older `grida 0.0.1`
distribution is not FX. If a compatible release is unavailable for
the user's platform, report that rather than silently accepting an older package
or switching to a source build. Follow the project's lockfile when it pins FX.

The commands below use `grida fx`; substitute `npx grida fx`, `npx grida-fx`, or
`python -m grida.fx` as the project calls for. The Python package installs no
console command. Installing `@grida/fx` without optional dependencies leaves out
FX itself, so do not omit them.

FX supports macOS and Linux with glibc on x64/arm64; confirm a package is
available for the particular platform. Native Windows and Alpine/musl are not
supported. Windows users can use WSL 2. Python nodes, Python builders, and local
built-ins such as `image.resize`, `files.copy`, and `package` need Python with the
`grida` package even when invoked through npm. `GRIDA_FX_PYTHON` can select that
interpreter. TypeScript nodes, builders and stand-in files need Node 24 or later
(not Bun or Deno); `GRIDA_FX_NODE` can select that Node. Install `@grida/fx` in
the project for `tsc` and to pin the host; without one, `grida fx` hosts them
with its own, but `python -m grida.fx` needs the project's. Installed viewers
carry their own web client.

## Export a PNG still as WebP

On FX 0.17 or later, use `fx/image.encode@1` with `image` set to the PNG file and
`format: webp`. For one-shot image generation, add `--export-format webp`.
The engine encodes locally with no Python dependency. Omit quality for lossless
color or use `quality: 85` (`--export-quality 85`) for lossy color. Both keep alpha.
Keep the generation settings fixed and omit `--fresh` to reuse a cached PNG.
Check the named file with `grida fx inspect RUN --verify`.

## Set up a project

For a first setup, or when a live run fails for a missing key, read
[onboarding.md](references/onboarding.md). Connecting an AI provider needs the
user: they create the account and key, and you verify with `grida fx doctor`.

Use `grida fx add NAME [destination] --json` for an editable FX example or
`grida fx add OWNER/REPO@REF [destination] --json` for a GitHub template at a
tag or full commit SHA. For a private template, add `--github-auth` when the user has
configured GitHub CLI access. Use the returned project root and workflow entry as described in
[onboarding.md](references/onboarding.md#1-install-and-initialize).

## Author and plan

For new workflows or node bodies, read [authoring.md](references/authoring.md).
It includes runnable local examples and the supported Python/TypeScript paths.

1. Inspect the existing workflow and project settings. An `fx.yaml` is optional.
   For a new project, `grida fx init <folder>` when the installed help lists it;
   to add FX to an existing folder, write `fx.yaml` (`fx: project/v1`), since
   recent releases refuse to init a non-empty folder without one
   ([onboarding.md](references/onboarding.md)). Keep generated `runs/` and `.fx/`
   data out of source control.
2. Discover the installed interface instead of guessing node fields or routes:
   `grida fx nodes`, `grida fx nodes image.generate`, and
   `grida fx schema workflows/example.yaml`.
3. Connect steps through `${{ steps.NAME.outputs.OUTPUT }}`. These references
   establish dependencies. Use `needs:` only for ordering without data flow.
4. Plan with the intended inputs and inspect refusals before execution:

```sh
grida fx plan workflows/example.yaml --inputs inputs/example.yaml --json
grida fx plan workflows/example.yaml --inputs inputs/example.yaml --check
```

Planning admits no FX paid calls, but it may import Python or TypeScript modules,
invoke a builder, run declared local `at: plan` nodes, and cache results. Review
unfamiliar author code before loading it. Planning is not a sandbox or a promise
of no writes. Declared built-ins may be marked planned and lack an executable body
or route; do not present every listed type as runnable.

## Run within the user's intent

For local workflows, run without `--live`. This executes real local steps; it is
not a dry run. Existing paid results can replay from cache, while an uncached paid
call fails without live admission. For a workflow with paid steps, a supplied
stand-in can answer those calls offline:

```sh
grida fx run workflows/example.yaml --inputs inputs/example.yaml --run runs/example
grida fx run workflows/example.yaml --inputs inputs/example.yaml --stand-in tests/stand_in.py#answer
```

A stand-in file is Python (`file.py#function`) or TypeScript (`file.ts#function`);
SDK callers pass a function instead (`stand_in=` in Python, `standIn` in JavaScript).
Stand-ins must implement FX's answer contract; they use a separate cache and
cannot combine with `--live` or `--yes-up-to`. See the
[stand-in guide](https://github.com/gridaco/fx/blob/main/docs/guide/05-running.md#stand-ins-testing-without-a-provider)
when authoring one.

A paid run requires the user's intent to make those calls and an agreed dollar
cap. Existing authorization remains valid within its scope. Inspect the plan's
routes and estimate, then pass the cap explicitly as `--live --max-usd N`, where
`N` is that agreed cap. A budget in a file or an estimate is not user authorization.
A run whose image steps use `imagegen@codex` needs no `--max-usd`, but it spends
the user's own Codex plan: get the user's go for it as for any live run, and do
not switch a step to Codex, or away from it, without asking.
Use `grida fx doctor workflows/example.yaml` to diagnose prerequisites: its
first `uses` lines say whether each route the workflow's paid steps use is
servable, and it exits 1 when one is not. Let FX load credentials. Use its key
diagnostics instead of opening `.env` or the Grida credential store. Keep
secrets out of workflow files. Never add provider retries outside FX or bypass
the ceiling with direct provider calls.

Routes are `model@provider` choices for capabilities. Use the installed node
catalog and current provider documentation when choosing them. Prefer the
Grida Gateway routes (`@gg`) when setting up a project: one key, `GG_API_KEY`,
serves text, images, video and 3D, so a user needs no account per provider.
Sound, speech and music have no GG route; they need the provider's own key.
[onboarding.md](references/onboarding.md) covers what to ask the user for each
provider, including GG's key setup and its API reference.
Keep a route the user chose on another provider, and do not switch an existing
project's routes without asking: a new route is a new cache key. Project
`route_tables:` overlays the built-in table; explicit `--routes` files replace
the built-in table. Do not invent prices to make a refused plan pass.

### A model or provider FX does not list

FX 0.7 and later run models and providers its built-in table lacks; check
`grida fx --version` first.

- **A new image model on GG or OpenRouter**: change the model ID and plan. The engine
  discovers a missing binding from the already selected provider's metadata, without
  generating or spending. Admission needs a planning allowance, not an exact quote.
  Automatic discovery can use supported flat per-image OpenRouter rates; otherwise supply
  an authored route with an estimated price or explicitly agreed `price.cap_usd` below.
  Variable cost does not require a provider estimation API. Existing route tables win;
  explicit `--routes` disables discovery. Network-off uses available cached metadata or
  authored routes, and refuses a missing binding rather than searching another provider.
- **Other models FX does not list, on GG, OpenRouter or fal**, need only a route of
  the project's own table (`route_tables:`): the model id as the provider names
  it, and `price: { cap_usd: N }` when its price is unknown. Each call holds the
  cap against the ceiling and is charged what the provider reports, else the cap:
  agree N with the user as you agree a ceiling. `extends:` copies another route
  of the same capability and provider and restates only what differs; the model's
  own parameters go in `provider_options`, keyed by provider. No adapter is
  needed.
- **A provider FX does not ship** is a *community provider*: declare it under
  `providers:` in `fx.yaml` with the variable its key comes from, its base URL and
  its download hosts. A server that speaks the OpenAI Chat Completions API needs
  only `family: openai-compatible` (structured output and agent turns); any other
  provider needs `adapter: <path>#<name>`, an adapter written with `adapter(...)`
  from `grida.fx` or `@grida/fx`. Read the
  [Community providers](https://github.com/gridaco/fx/blob/main/docs/guide/15-community-providers.md)
  guide before writing one.
- Ask the user for the provider's key variable and address; they set the key, and
  you never write it in `fx.yaml`, a route table, `provider_options` or an
  adapter. Check with `grida fx plan`, `grida fx doctor` (its `provider`, `adapter`
  and `route` lines), and `GRIDA_FX_NETWORK=off grida fx run TARGET --live
  --max-usd N`, which runs the adapter and refuses every request FX sends before
  it leaves, before any paid run.
- Never reach a provider from a node body to get around this: a direct call
  escapes FX's pricing, ceiling, retries and cache. An adapter's version is part
  of its routes' identity: run `grida fx lock` after creating or bumping a
  versioned one, and commit `fx.lock`.

## Inspect, resume, and deliver

```sh
grida fx inspect runs/example --verify --json
grida fx project runs/example
```

Check exit status and recorded failures. SDK calls can return a failed run without
throwing: check `result.ok` and `result.incomplete`, then failures/stopped state.
FX 0.2 and later support `run TARGET --name NAME` (create-only) and
`run TARGET --resume NAME` (requires existing run); confirm installed help on
older installations. Without a name or folder every command creates a fresh run record,
even when cached. Names are scoped to recorded workflow ID/source within a project;
do not overwrite or infer a new run from the last resumed time.
Use `grida fx resume RUN` if the installed version supports it and the record has
enough execution context. For explicit reconstruction, supply the original target,
inputs, routes and mode with `--resume NAME` or the same `--run` folder. FX checks the
saved plan. Put overlapping workflow inputs after `--`, for
example `run greeting --name baseline -- --name Ada`, or use an inputs file.
Inspect `WORKFLOW_ID/NAME` for a precise named run, or an actual folder; a workflow
ID selects newest-created evidence and refuses ambiguous recorded sources.
For a retained provider task, use `--live --recover` with the same named run or an existing
`--run` folder. It permits collection, cached results and local work without authorizing
new managed calls. Read `run.call_recoveries` from `inspect --json` for the recorded status
and original amount booked, when known. Preserve job records while diagnosing failures.
If a provider result is unavailable, get the user's authorization for a new generation
before forgetting the job or starting new paid work.

To place results in the user's destination, use `--deliver output=path` during
`run`, or the SDK's file-copy/delivery APIs after a successful result. Store files
are immutable: copy them out rather than editing cache paths. A new run folder
does not force fresh generation. For intentional alternatives, inspect the
installed `reroll`, `pick`, and `takes` help; a reroll can spend and needs the same
authorization discipline as a run. Their `next` line repeats the run, `--live` included
when it was live: confirm before running it, as for the original run.

Report the actual run folder, completed/failed/incomplete state, delivered files,
and FX's recorded cost. Distinguish an estimate, engine-booked cost, and provider
billing. Detailed provider usage is not currently retained, and the open image
billing discrepancy has no confirmed cause. See the
[current issues](https://github.com/gridaco/fx/blob/main/ISSUES.md) when diagnosing
cost behavior; do not claim those gaps are fixed.

## Share a recorded result

When installed help exposes `export`, prepare portable inspection without running
the workflow again:

```sh
grida fx export ./runs/example --out ./review --json
```

Use the exact saved folder. The engine requires a terminal, inactive invocation
and a new destination. Values and diagnostics are withheld by default; include
them only when the user intends that disclosure. Inspect the export receipt and
omissions, and review its actual labels/media before sharing. Withheld values
still show their shape (a file's digest, size and original filename), and media
keep their embedded metadata (EXIF, a photo's location among it, and provider
content credentials); tell the user before they publish. A refusal is not
permission to resume, regenerate, replace a directory or publish.

Python `RunRecord.export` / `export_async` and JavaScript `RunRecord.export`
provide the same job. This source capability may be absent in older releases;
discover the installed interface first. Website authoring and CDN uploads belong
to the user's publishing application, with its own authorization.

## Project service and browser inspection

Check `grida fx --help` first. The service below needs FX 0.2 or later; an
older installed release lacks `init` and `start`.

When installed help lists these options, use the following to get viewer URLs for
an existing host or to share as links:

```sh
grida fx init
grida fx start --background --json
grida fx status --json
grida fx plan workflows/example.yaml --inputs inputs/example.yaml --register --json
grida fx run workflows/example.yaml --inputs inputs/example.yaml --run runs/example
grida fx inspect runs/example --register --json
```

For a plan or saved run, resolve the receipt's relative `route` against the
verified service URL for the same `project_id`. Registration works while the
service is stopped and prints the route as text when you omit `--json`. For a
live run, share the printed URL as soon as it is available.

Treat this as a sequence of tools to select from, not permission to execute a
workflow. `init` never overwrites a file; in an existing project it only checks
`fx.yaml`. `start --background` returns after readiness and reuses a compatible service
for that project. Plain `start` stays foreground. The default address is
`http://127.0.0.1:8787/`; use the actual URL from `status --json` or command output.
An explicit `--port N` must be available and is remembered for that project.

For an FX-managed default browser launch, use `--open` when the user wants it.
With an explicit project, `plan --open` and `inspect --open` use the project's
running viewer, and `run` can execute while the service is stopped. For older
installations, use `--standalone` to serve a plan or saved run and get its URL
without a browser launch. The service loads recorded data. Planning a source
target can load author code.

A run reports its actual usable URL after initialization and before run-phase
steps. Relay it promptly while continuing to supervise the run. Planning-time
code precedes that URL. The page remains available after execution finishes,
including after a service restart while the record is retained. Run pages follow
recorded events about once a second; saved plan pages remain static.

`grida fx logs --lines 50` reads service logs. `grida fx stop` stops inspection,
not workflow execution, and preserves data. Service commands accept
`--project DIRECTORY`. Background mode is detached from the terminal; it does
not install automatic crash restart or login/boot activation.

For probes and independent inspection, use `--standalone` even inside a project.
Add `--open` when the user wants FX to launch the default browser.

```sh
grida fx run workflows/example.yaml --standalone
grida fx plan workflows/example.yaml --standalone
grida fx inspect runs/example --standalone
```

No `init` or `start` is required. A standalone run's server uses an available
port and ends with execution; standalone plan/saved-run inspection stays foreground
until interrupted. Projectless runs use this mode by default, as do projectless
`plan --open` and `inspect --open`. It does not clear caches or force fresh work.
`--no-view` skips run viewer integration and conflicts with `--open`; SDK runs
use it and return results after execution without a live viewer handle.

The hidden `view` command remains for compatibility, including saved graph files:
`grida fx view --plan graph.json --open`. In older installations, use the supported
`view TARGET` or `view --run RUN` interface. Check that command's help: earlier
versions open by default, whereas versions listing `--open` opt in; `--no-open`
is accepted for compatibility and conflicts with `--open`.

The canvas supports pan/zoom, named ports, imported-workflow navigation, and
recorded artifact previews. Custom HTML and preview callbacks are not rendered.
Missing artifacts remain unavailable; inspection never reruns steps to recover
them. Use the printed run URL rather than reconstructing opaque project/run IDs.

When `observe` is available, `observe RUN --snapshot` attaches to a consistent
recorded prefix. Continue with `observe RUN --after CURSOR --limit 256`; apply a
batch before saving its returned cursor and drain while `has_more`. A terminal
event ends one invocation; a later resume can append more. Unfinished state does
not prove process liveness, and a stopped viewer does not prove a stopped workflow.

## Stop execution and verify cleanup

Use `grida fx pause RUN --invocation INVOCATION_ID --wait --json` to let
active steps finish and verify a durable pause. `pausing` means admission has
closed and active steps may continue spending under existing approval. `paused`
with `cleanup: complete` means the runner finished draining and released the run.
Use `grida fx resume RUN` to continue the same attempt. For live runs, supply
`--live` and the applicable spending approval. Check installed help for support.

Check installed help before using `inspect --control` and `cancel`; older releases
may lack these commands. Select an explicit run folder or exact `WORKFLOW_ID/NAME`.
Never cancel a bare workflow ID or assume its newest run is the intended target.

```sh
grida fx inspect runs/example --control --json
grida fx cancel runs/example --invocation INVOCATION_ID --wait --timeout 30s --json
```

Retain the inspected invocation for the guard. A newer invocation refuses it even
if already terminal. A request binds once and never retargets a later resume.
Acceptance means closed admission and persisted intent; `completed` with
`cleanup: complete` additionally verifies local bookkeeping, owned host cleanup
and released writer ownership. `external_completion` remains `not_verified`.
Never promise remote cancellation, a refund or that an unknown charge became $0.

No-wait `cancel` returns after acknowledgment or a definite no-op. Wait defaults
to 30s; a timeout or interrupted waiter leaves an accepted request effective.
Repeated requests are idempotent. Retry with the same invocation guard to verify.
A missing cleanup receipt is `completion_unverified`, not permission to force.
Check the result and exit status: control exit 0 does not mean workflow success.

First Ctrl-C/SIGTERM is graceful; repeated SIGTERM is idempotent. There is no
automatic runner force timer. A second explicit Ctrl-C is emergency force and
can interrupt bookkeeping. Python `inspect_control`/`cancel` and their `_async`
variants, and JavaScript `inspectControl`/`cancel`, use this same contract.
SDK run cancellation retains ownership until engine cleanup; aborting only a
control wait ends that wait. Choose a run folder to supervise a pending SDK run.

Continue by repeating the original target/inputs/options with `--resume NAME` or
the same `--run FOLDER`. Existing plan/mode checks and recorded spend remain.
An explicit resume can repeat an uncertain plain synchronous paid call; resumable
jobs retain their separate reconciliation protection.

## Read workflow values

Current source records effective inputs, referenced tables, contextual `let` results and
outputs for the read-only canvas. Step cards show bounded effective parameters, including
schema defaults from custom Python/TypeScript nodes before execution. Use ordinary data
declarations; do not add executable constant/preview nodes merely to make data visible.
Select a value for full details. Existing media/fullscreen/file actions require typed
recorded files and available bytes, never path inference or regeneration. Old recordings
may lack evidence; known null differs from pending, absent, unavailable and withheld.
Display does not evaluate unused expressions or change execution/cache identities. Real
data edits keep their ordinary identity effect. Export disclosure also governs value cards.
Browser hosts use `includeValues: true` and `reveal_value` with a recorded value ID;
focus carries references only. Older installed releases may not support this feature.

Current source also reads project-wide canvas defaults from `fx.yaml`:

```yaml
viewer:
  display:
    workflow_inputs: false
    workflow_outputs: true
    notes: false
```

Each boolean defaults to `true`. These control grouped workflow boundary cards and authored
notes, including group notes; step sockets, summaries, media previews and hover inspection
keep their behavior. After editing the project file, open or refresh the viewer. Existing
recordings need no rerun. `doctor` reports the effective values. Portable exports freeze
the publishing project's defaults, separately from value disclosure; hiding content does
not remove its included evidence. Use normal disclosure options when sharing.

## Explain a workflow with notes

Use workflow/group `notes:` for static canvas documentation. Each named note has exactly
one `text` or local `file`, optional `about` naming a direct step, and optional
`format: markdown | text`. The engine captures file contents; expressions remain literal.
Keep prompts, constants and inputs as workflow data rather than duplicating them into notes.
Note-only edits preserve plan identity; old runs retain their captured notes. Include note
files when copying templates, and choose value disclosure deliberately when exporting.
