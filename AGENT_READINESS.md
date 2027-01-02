# Agent readiness

FX should let an agent translate a person's changing intent into understandable,
composable operations: discover, author, plan, execute, observe, revise and deliver.
The person should not need to know FX's internals to ask for a change. The agent
must be able to determine what is supported, what an operation changes, and what
to do next from the public interface and its results.

This is a living product and engineering harness. It records current behavior,
gaps and scenarios against which we design FX. It is not a claim that every
scenario below works today, nor approval to implement every proposed capability.

**Last source review dates.** Paid result recovery on 2026-11-20, selected image-model discovery on 2026-11-13, provider result downloads and native video previews on 2026-11-10, and other entries on 2026-10-15.
Current entries were checked against the CLI,
SDKs and specifications. The cancellation delivery includes provider-free execution evidence from
`tools/check_control.py` and runtime transport tests, including a nonblocking
connection whose request arrives after the server accepts the socket (the macOS race);
run listing and removal rest on the `runs` CLI tests, the
`runs-remove` and `cache-prune` conformance cases and the SDK tests; the TypeScript node host
rests on the `@grida/fx` host tests, the engine's host tests and the TypeScript conformance
cases; models and providers FX does not ship (AR-20) rest on the replay, adapter-host and SDK
tests and the conformance cases its row names; other capability status rests on the evidence
listed below. No live providers were used.
Recheck the installed version before applying them to a user's installation.

## Ownership and status

- [spec/](spec/) owns normative contracts. Ratify a contract there before changing
  execution, identity, lifecycle or public protocol semantics.
- This document owns agent-facing vocabulary, operation composition, capability
  gaps and acceptance scenarios. A scenario becomes supported only with an
  implemented public surface and evidence.
- [The installed skill](skills/grida-fx/SKILL.md) teaches agents how to use what
  ships. It must not teach a proposed command as if it exists.
- [The guide](docs/guide/) explains supported usage;
  [the overview](docs/wg/overview.md) records the decisions and the plan.

Use these statuses when extending this document: **current** means implemented
in the reviewed source; **partial** means only part of the intent is supported;
**ratified design** means an agreed contract whose implementation is pending;
**proposed** means a use case whose mechanics and scope still need a decision.
Existing tests are starting points for evidence, not proof of every scenario here.

## Vocabulary agents should be able to use precisely

| Term | Meaning and distinction |
|---|---|
| Agent / caller | The external assistant or application operating FX. This is separate from an `agent.turn` node inside a workflow. |
| Workflow definition | Authored steps, inputs, dependencies and output declarations, supplied as YAML or through supported SDK authoring. |
| Plan | FX's resolved view of that definition and its inputs: known instances, dependencies, problems, prices and unresolved work. Planning is not execution approval. |
| Run | The stable project-local ID and optional name for one independent execution request. Starting the same workflow and inputs again creates a separate run. |
| Run attempt | One numbered execution record within a run. It has an exact folder, spend ledger, outputs and workflow requests. A rerun adds a new attempt under the same run ID. [Run targeting](spec/store.md#run-references-attempts-and-invocations) |
| Run name | A case-sensitive create-only label within one project and recorded workflow ID/source. It is presentation metadata, not a cache key or workflow version. |
| Invocation | One execution of the runner against a run attempt. Resume appends a new invocation to that attempt's history. |
| Step / instance | A step is authored; an instance is a concrete occurrence after repeats, takes and nesting. Use recorded identifiers instead of reconstructing them from UI labels. |
| Artifact | A recorded output with a content identity. A path alone is not proof of success or valid content. |
| Run export | An immutable, portable inspection package made from a terminal, inactive record. It contains selected evidence and media, with deliberate disclosure; it is separate from a resumable run folder and from publication. |
| Cache reuse | Reuse under FX's identity and validation rules. The engine decides which work matches; the agent does not manufacture cache keys. |
| Retry | Another engine-owned attempt within execution. It is not a new run, resume, or request for an artistic alternative. |
| Provider call / attempt / job | A call is the requested capability work; an attempt is one engine-accounted try; a job is a provider operation that may remain pending beyond a local request. An unknown job outcome is not permission to submit it again. |
| Model selection / route / route table | A step or capability default selects a canonical model with a separate `provider_preferences` entry, or an exact `model@provider`. Resolution produces a concrete route for one capability, with a price or cap and a contract. A project's route table adds or restates routes, optionally identifying the canonical model with `model_id`. Another concrete route is another cache key; selection metadata and repricing are not. |
| Model discovery / pricing | Bounded read-only metadata lookup for a selected missing GG/OpenRouter image binding, before offline core planning. It is not generation, provider selection, an adapter install or spending approval. Forecasts may be maintained, authored, discovered or unknown. Authorization remains separate: unpriced calls reserve remaining applicable budget. Provider quotes and estimation APIs are not required; variable cost remains a normal limitation. |
| Cap | `price: {cap_usd: N}` on a route with no known price: each call holds N against the ceiling and is charged what the provider reports, else N. A reservation, not a limit the provider honours. |
| Provider options | `provider_options`, keyed by provider: a provider's own parameters, passed on a step or in a route's contract, for the adapter of the route's provider. Part of the call's identity; never a key. |
| Community provider | A provider a project declares in `fx.yaml`, not one FX ships. Distinct from a model FX does not list on a provider it ships, which needs only a route. |
| Provider declaration | The `providers:` entry naming a community provider's key variable, base URL, download hosts, and its `family` or `adapter`. A setting, not identity; the key itself never appears in it. |
| Adapter | The code that maps FX's request to a provider's wire and its answer back. FX's own are in the engine; a project adapter is a Python or TypeScript module (`adapter(...)`) run in an adapter host. The engine keeps the checks, the key, the ceiling, retries and records around both. |
| Resume | Execute the same recorded plan again in its run folder, preserving recorded work and reusing valid results. It does not authorize changing that plan in place. |
| Recover a result | Collect the original provider task through a live resume, without a new generation charge. `--recover` permits checking settled tasks whose generation success is unconfirmed and blocks new managed provider calls. |
| Cancel | Ask the active invocation to stop. Completed work remains; local accounting can conservatively charge a full reservation without knowing the provider's final outcome. Exact-target CLI/Python/JavaScript control is implemented in source under spec/control.md. |
| Terminate | Proposed explicit force operation with weaker cleanup guarantees; stopping local execution cannot prove remote termination. |
| Pause | Close admission to new steps, let active steps finish, and record a durable boundary. Resume starts a new invocation of the same attempt. |
| Revise | Change authored inputs or workflow choices and plan again. Today this generally needs a new run folder; valid unchanged work can still be reused from the same cache. |
| Take / reroll / pick | A take identifies an alternative. Reroll selects a later take for the next execution; pick selects a take. Neither command executes it immediately. |
| Waiting step | A workflow requests a schema-defined answer for one concrete occurrence. An exact run and request ID select it from any supported review surface. |
| Observe / inspect | Read execution evidence or inspect a saved run. `--register` saves a viewer catalog entry and returns its route. `--open` launches the default browser. |
| Service | A project-scoped process started by `start`, providing the dashboard, catalog and observation HTTP endpoints. Workflow execution has a separate owner and lifetime. |
| Standalone | Independent inspection with its own available port and foreground owner. It does not mean a fresh cache or different execution semantics. |
| Project / projection | `init` establishes the recommended `fx.yaml` project; standalone use remains supported. The unrelated `project <run>` command projects recorded events into state. |
| Remove a run | Delete a run's folder and its record. The cache keeps the results it used, so removing frees little disk and costs no reuse. Distinct from cancelling a run, and from pruning the cache. |
| Prune the cache | Delete from the cache what no remaining run of the project names, to get disk back. A later run that needs a removed result makes it again, and pays again for a removed paid answer. Refused while another project uses the cache or anything is still running or unreadable. |

The interfaces should preserve these distinctions. Avoid using one word such as
"restart" for resume, fresh generation and revision: they have different effects
on work, history and spending.

## Current operation map

Commands below use `grida fx`, from the npm `grida` command, which pins `@grida/fx`
([spec/distribution.md](spec/distribution.md); **current**, held by `tools/check_host.py`). The
standalone `grida-fx` (npm `@grida/fx`) and `python -m grida.fx` take the same verbs and run the
same engine. Usage, errors and next-step hints name the command FX was started as; documents and
records are identical under all three. Users install the packages rather
than cloning the repository. Confirm `--version` and the relevant `--help` first.
`<target>` means a workflow file, workflow id, or builder target (`file.py:function`, or
`file.ts:function` for a `.ts`, `.mts`, `.js` or `.mjs` file); individual commands can have
narrower target rules.

| Intent / tool | What an agent receives | Conditions and effects |
|---|---|---|
| Supply external input: `inspect RUN --requests --json`, `respond RUN REQUEST --json JSON` | Schema, optional message, frozen choices, deadline and receipt | Listing reads request state independently of viewer discovery. A valid answer commits without launching a runner or authorizing spending. Explicit `--viewer-url` or `--register` supports handoff. |
| Discover: `--version`, `--help`, `<verb> --help` | Installed version and human-readable command help | No common machine-readable capability manifest yet. |
| Establish project: `init [directory] [--template NAME] --json`; `init --list-templates --json` | Resolved project, the files it wrote and the template it started from; the templates on offer | A new or empty directory gets the starter project (`fx.yaml`, `README.md`, `AGENTS.md`, `.gitignore`, `.env.example`, `workflows/icon.yaml`, and every FX skill under `.agents/skills/`), with no route set, or a named template: an example read from the release's source archive, with the starter's agent files added. Never asks a question under `--json`, without a terminal or in CI. An existing `fx.yaml` is validated and nothing is written. Any other non-empty directory is refused (exit 2): to add FX to an existing folder, write `fx.yaml` (`fx: project/v1`). Never overwrites; no dependencies, service, credentials or execution. |
| Install a starter: `add NAME [DESTINATION] --json`; `add OWNER/REPO@REF [DESTINATION] [--workflow NAME] [--github-auth] --json` | Local project root, exact workflow entry, bundled preset when declared, missing inputs and declared prerequisites | A listed template with `workflow_entry` or a GitHub repository at an explicit tag or full commit gets its own fresh project folder. For a private template, `--github-auth` uses the user's configured GitHub CLI authentication. The destination must be absent and its parent must already be a directory. A GitHub repository must have a root `fx.yaml`. It can choose a starter in an optional root `fx-template.json` or supply a YAML workflow under `workflows/` or `fx/`. An agent can select a unique file stem with `--workflow`. Use the returned entry with the returned root. Setup validates copied source and requires network access for the archive. Diagnose runtime readiness separately with `doctor`. |
| Start service: `start --background [--project directory] [--port N] [--open] --json` | Ready service identity and actual URL | Native background process, port 8787 by default. Matching startup is idempotent; readiness checks project, instance and protocol. A failed start exits 2 with this attempt's cause in one line (an occupied port names `--port N`); `--json` also prints the `stopped` status with that `cause`. Does not execute workflows or install crash/login recovery. |
| Manage service: `status --json`, `logs --lines N`, `stop --json` | Service identity/status, bounded logs, shutdown outcome | Select the project explicitly when needed. Stop affects inspection only; runs and records remain. Plain `start` stays foreground. |
| Discover built-ins: `nodes [TYPE]` | Text descriptions, settings, ports and applicable routes | Lists built-in types, not a complete custom-node registry. Unknown types currently print nothing with exit 0. Listing a type does not prove every advertised capability can execute. |
| Choose model/provider: `fx.yaml` `routes` and `provider_preferences`; a step's `route` | A plan bound to concrete native model/provider routes, with selection provenance for unqualified models | Capability choices are defaults, so different steps can use different models. Qualified routes override preferences. Canonical IDs match metadata exactly; missing preferences and ambiguity refuse before execution. A missing GG/OpenRouter image binding may be discovered under AR-23; unsupported missing bindings refuse. Credentials never choose a provider. Workflow-home defaults are overlaid independently by the planning project's; there is no user-wide scope or per-call dynamic routing. CLI and both SDKs use the engine's resolver. |
| Discover workflow inputs: `schema <target>` | JSON Schema for authored inputs | May load author code to resolve a target. |
| Validate: `plan <target> ... --check --json` | Expanded graph including problems; nonzero validation status | No FX paid calls; may prepare a missing image binding through read-only provider metadata, import code, invoke builders, execute local `at: plan` nodes and write cache results. `--json` alone does not make plan problems a failing exit status. An image step's own request is checked against its route while planning (references need `image_input`, a `WxH` size `exact_size`, a transparent background `alpha`, and pictures within the route's `max_input_pictures`), so an agent learns at $0 that a route cannot take it. |
| Inspect planned work: `expand`, `identity`, `price <target> ...` | JSON graph, instance identities, or phased estimates | Planning conditions apply. Unresolved work and estimates are not proof of final work or actual billing. |
| Diagnose: `doctor [target]` | Text prerequisite, tool, route and key-presence diagnostics. The Python line says whether the node host's interpreter is ready, `too old` (FX needs Python 3.11+), has `no grida`, is `NOT FOUND`, or `cannot start`. The Node line after it says the same of the TypeScript node host's Node: ready (with its `@grida/fx` version), `too old` (FX needs Node 24+), `not Node.js 24+` (Bun, Deno), `no @grida/fx`, `NOT FOUND`, or `cannot start`. For that line, doctor starts the host only for a project with a `package.json` (the workflow's or the planning project), since its program may come from an `@grida/fx` above the project; without one, the line gives what Node answered, `(Node <version>)`, or the Node alone. An `adapter` line per declared project adapter gives its version and each capability's kind, as planning loads it, or `cannot load: <sentence>`, which makes the exit status fail. A `program` line per installed-program provider names the Codex or Grok Build a live run would start, where it was found and, for Codex, its version; a Codex older than 0.160.1 (or naming none) makes its routes `too old` (`no version`), as a live run refuses it. With a target, `uses` lines come first: each route its paid steps use (groups and used workflows included), whether it is servable, and how many steps use it | Let FX inspect credential configuration; agents must not read secret values. Missing keys alone do not make its exit status fail; a route the target uses that cannot be served does (exit 1), so `doctor <target>` answers "can this run live?" without matching routes by hand. Needs no inputs, and takes no `--routes`: a project that plans with extra route files lists their routes as `not in the catalog`. With a target, it may make bounded read-only model-metadata requests for a selected missing GG/OpenRouter image binding; without a target it stays local. It never generates an asset and is not a provider health check. CLI-only: an SDK caller sees a Python older than 3.11, or a Node older than 24, as the engine's refusal sentence. Neither line changes the exit status. |
| Execute: `run <target> ... [--name NAME \| --run <folder>]` | Foreground execution, an early run URL when inspection is available, and final summary | Local code needs no `--live`; paid calls need admission and a ceiling, except cached answers and runs whose every call is on the user's own Codex or Grok Build (`imagegen@codex`, `imagine@grok`, which need no ceiling but spend the user's plan, so still need their go). Choose a name or explicit folder when supervising asynchronously. `--name` refuses collisions; neither naming nor a fresh record forces fresh generation. Project run pages survive completion through the separately started service. `--open` requests browser launch; `--standalone` owns a temporary viewer instead; `--no-view` skips integration and conflicts with `--open`. |
| Generate one image: `call image.generate --prompt TEXT [--route SELECTOR] [--export-format webp] [--dry-run] [--out FILE] [--json]` | Resolved route, forecast and any local export in a dry run, or a saved run and the final image path after execution | Reuses FX's project discovery, route selection, budget, stand-ins, cancellation, and caches. Explicit `--live` admits provider dispatch, including subscription quota use. `--fresh` requires `--live` or `--stand-in` and isolates the new result from ordinary replay. `--out` delivers to an unused path under an existing directory. |
| Answer paid calls offline: `run <target> --stand-in FILE#FUNCTION`; SDK `run(…, stand_in=…)` / `run(…, { standIn })` | A run whose paid calls the cache cannot answer are answered by a test's function, at $0 | Never live and runs every phase: `--live` and `--yes-up-to` are usage errors. The file is `.py`, `.ts`, `.mts`, `.js` or `.mjs`, hosted by its language's stand-in host; the SDKs serve the function in the caller's process. Answers pass a provider's checks; what the run stores is kept apart from the project's store, and it resumes only as a stand-in run. It shows what a workflow does with an answer, not how a provider behaves. |
| Observe: `observe <run> --snapshot`, `observe <run> --after <cursor>`, `project <run>`, `inspect <run> --json` | Consistent snapshot, bounded event batches, state projection or summary | Read recorded data without executing workflow code. A step queued for its route's slot is `waiting` (with `waiting_for`), not `running`. Use an exact attempt folder or inspect by run ID or name. A run selector reads its latest attempt. `inspect <workflow-id>` chooses the newest independently created run, including failures, and refuses ambiguous recorded sources. Keep the emitted folder to follow a specific attempt. |
| Control: `inspect RUN --control --json`, `cancel RUN [--invocation ID] [--wait] [--timeout 30s] --json` | Selected invocation, verified availability, acceptance or local completion | Use an exact attempt folder, run ID or `WORKFLOW_ID/NAME`. Retain the folder when acting on a previously observed attempt. The command skips author code, service and provider access. Wait never forces; external completion stays unverified. Python inspect_control/cancel and JavaScript inspectControl/cancel preserve the same structured result. |
| Verify: `inspect <run> --verify --json` | Recorded summary with placed-file verification | Checks step files and final named output paths against recorded digests, including files nested in objects on runs with `output_files`. External copies and provider bills are outside this check. |
| Register for viewing: `plan TARGET --register [--json]`, `inspect RUN --register [--json]` | Relative route, with a stable catalog reference in JSON | Materializes a plan or reads the selected saved run. Registration works while the project service is stopped and leaves presentation to the caller. Repeat registration keeps the same entry for the same evidence. `inspect --register --verify` also checks recorded files, adds verification details to the JSON receipt, and exits 1 on verification problems. Use `status --project-root DIRECTORY --json` to verify the service at an exact project binding. |
| Open browser: `plan <target> --open`, `inspect <run> --open` | A selected plan/run page in the running project service | Explicit project startup required. Source targets plan once; saved runs read records. `--standalone` hosts independently until interrupted; projectless browser inspection does this by default. Run pages follow recorded events and resumes; plans stay static. `view` remains hidden compatibility syntax, including saved-plan files. |
| Resume: `run <target> ... --resume NAME`, or repeat `--run FOLDER` | Another invocation in the existing folder | A named resume selects the latest attempt of an existing name. Repeat current inputs, routes, takes and builder arguments explicitly. Requires the same plan digest and stand-in mode, and no other writer. A changed plan is refused rather than silently replacing history. Recorded spend and original creation time carry forward; resume does not reset the budget ledger or promote the record as newly created. |
| Start another attempt: `rerun RUN [--attempt N]`, `inspect RUN --history --json`, `inspect RUN --attempt N` | One more numbered attempt and exact selectors for earlier records | Use the verified saved source and normal cache rules. An earlier attempt keeps its outputs and review outcome. A retried start with the same request ID recovers the accepted attempt. New paid work needs current approval. |
| Recover a paid result with `run <target> --live --recover --resume NAME` or the existing `--run FOLDER` selector, or with SDK `recover` | The original task's validated result or its recorded recovery status and original booked amount, when known | Same-plan resume of an existing run, with local work and cache replay allowed. The prior recorded ceiling is preserved. An uncached call without a collectable job cannot dispatch. Ordinary live resume also retries a task known to have completed. |
| Choose alternatives: `reroll <run> <step-path>`, `pick <run> <step-path> <take>` | Takes-file mutation and a `next` line | Affect a later plan/run, not the active scheduler; both refuse stand-in runs. `next` is the command that repeats the run, rebuilt from its latest `run_started` `repeat` (target, inputs files, route tables, `--max-usd`, and `--live` only when the run was live); a run given input flags, `--arg`, a file outside the project, or started by an SDK gets advice to run it again instead. Running that command can spend: it needs the same approval as the original run. Reroll's `--live` is accepted and ignored. Picking may still require generation of the selected take or downstream work. CLI-only: SDK callers repeat a run by calling `run` again with the same request. |
| Maintain takes: `takes list <target>`, `takes mv <target> <old> <new>` | Text listing or takes-file edit | These targets are workflow files/ids, not builder targets. Moving refuses an existing destination entry. |
| Clean up runs: `runs list --json`; `runs remove RUN… [--yes] --json` or `runs remove --workflow ID --state STATE --before DATE [--yes] --json` | The project's runs with placement and recorded state; what a removal would do, or did | Listing reads only. Removal previews until `--yes`; filters take dated runs only, never named, `--run` or external ones. Refuses a selection that is not a run (exit 2, nothing removed), a run an invocation holds (`active`) and the last run holding a pick (`holds_pick`). Removed files are mostly links into the cache, which keeps them. Python list_runs/remove_runs and JavaScript listRuns/removeRuns take explicit runs. |
| Reclaim disk: `cache prune [--forget-user ID] [--yes] --json` | What would be (or was) removed per store, with the cost of the removed paid answers; or the refusals | Previews until `--yes`. Keeps everything a remaining run names; refuses (`shared_cache`, `job_outstanding`, `cache_in_use`, unreadable runs, interrupted older runs) rather than guess, and removes nothing then. `--forget-user` is the explicit statement that another project no longer uses the cache. CLI-only. |
| Diagnose jobs with `jobs` or reconcile with `jobs --forget <key>` | Text job records with recovery status and original booked amounts when known, or explicit deletion of a job record | Forgetting can permit a fresh paid submission. Reconcile the provider outcome and obtain authorization for new work first. |
| Maintain node and adapter locks: `lock [where] --check` / `lock [where]` | Lock verification / lockfile updates | Versioned node types and versioned project adapters (`fx.lock`'s `adapters`). `--same <path>#<attr>` asserts unchanged behavior; it is not a way to silence a real identity change. |
| Deliver: `run ... --deliver output=path` or SDK result delivery | Copies of available declared outputs | CLI delivery happens after execution and reports missing outputs. Preserve immutable store/placed files; copy out before editing bytes. The viewer's **Download all (.zip)** is a viewer-only convenience for a person (the same files under their `outputs/` names); agents use `--deliver` or `export`, so it has no command or SDK form. |

Python and JavaScript SDKs expose planning, named execution/resume, result files
and delivery. Each also hosts node bodies, builders, stand-ins and project
adapters in its language: `grida` the Python ones, and `@grida/fx` the TypeScript
ones, on Node 24 or later ([protocol.md](spec/protocol.md) §8). `load_run` / `loadRun` return a saved
`RunRecord` with a pinned folder and engine inspection; its snapshot/events/follow
methods observe through the public reader. Python provides sync/async reads and an
async iterator; JavaScript provides promises and an async iterator. JavaScript's
existing `project` and `inspect` exports remain. Check `RunResult.ok`,
incomplete/stopped state and failures: a failed step can return a result rather
than throw. See [the SDK guide](docs/guide/09-sdk-runs.md) and
[contract](spec/sdk.md).

Portable sharing uses `export RUN --out DIR --json`, or the saved record's
`export` method (Python also has `export_async`). The engine owns verification,
disclosure and identity. Refusals have structured codes; a busy or incomplete
record never triggers an automatic resume or new generation. The public
[export contract](spec/exports.md) is independent of website catalogs and CDN
publishing tools. Check installed command help: this capability describes current
source and may not be in an older published engine.

SDK coverage follows useful jobs, with language-native objects rather than a
wrapper for every CLI verb. `Plan` already exposes graph/problems/pricing;
results expose files/delivery. Project setup/service management/browser opening,
diagnostics, node locks and take/job maintenance intentionally remain CLI-only
(run listing and removal are SDK operations: `list_runs` / `listRuns` and
`remove_runs` / `removeRuns`, with explicit runs; pruning the cache stays CLI-only)
until a concrete programmatic use needs a native lifetime/error design. Both SDKs
answer a run's paid calls with an in-process stand-in (`stand_in=` / `standIn`;
[contract](spec/sdk.md)). Pause/active revision stay separate contracts. Async
completion alone supplies no readiness handle.

For CLI orchestration, status 0 describes the command's success, not every
possible user goal. `run` requires an ok run and successful requested delivery;
status 1 covers refusals, unsuccessful/incomplete runs and missing deliveries;
2 covers input/usage and fatal engine errors; 130 indicates interruption. Inspect partial records
when a run exists. Do not depend on an English error sentence as a stable error
code; machine-readable errors are not uniform across commands today.

## Composing operations from user intent

### "Make this, and let me inspect it"

Resolve the installed interface and inputs, author the workflow, validate and
price it, then execute within the user's authorized scope. An illustrative local
sequence, with paths replaced by the user's actual files, is:

```sh
grida fx init   # a new folder; in an existing one, write fx.yaml instead
grida fx start --background --json
grida fx status --json
grida fx schema workflows/example.yaml
grida fx plan workflows/example.yaml --inputs inputs.yaml --check --json
grida fx plan workflows/example.yaml --inputs inputs.yaml --register --json
grida fx run workflows/example.yaml --inputs inputs.yaml --run runs/example
grida fx inspect runs/example --verify --json
grida fx inspect runs/example --register --json
```

These are individual operations, not an unconditional script. Resolve validation
problems before running and inspect failures before claiming success. Project
initialization is safe to repeat, and background startup returns after verified
readiness. Preserve existing project settings rather than replacing them.

`run` is foreground and non-interactive. With a running project service, it reports
an actual usable run URL after initialization and before run-phase execution.
An agent can relay it immediately while supervising execution; planning-time code
precedes it. The shared run link resolves the latest attempt on each visit, while
the opened page stays on its exact attempt. The service keeps retained records
available after completion and across service restarts. Report the printed URL and use
`--open` when the user asks FX to launch the default browser. For plans and saved
runs, resolve the registered route against the verified address for the same
project ID.

Commands never start a background service implicitly. An absent project service
does not prevent execution; `--open` reports the startup prerequisite. For a probe,
`run --standalone` keeps the current independent viewer lifetime: the URL ends with
that invocation. Projectless runs use standalone behavior by default. This flag
does not clear caches or force fresh work. `inspect RUN --standalone --open`
independently serves the saved result until interrupted.

Use `stop` to end the project's inspection service. To stop execution, use
`cancel RUN`, optionally with `--wait` and an inspected invocation guard. Detached background operation is not automatic
crash restart or login/boot activation. `status --json` reports service liveness;
run events report execution evidence, and these are separate observations.

`observe RUN --snapshot` attaches to a consistent recorded prefix. Continue with
`observe RUN --after CURSOR`, applying the response before saving its returned
cursor. Catch up while `has_more` is true. A lost response can be replayed from
the prior cursor. `run_finished` terminates one invocation; keep following to see
a later resume. Unfinished evidence does not establish process liveness.

A started step whose paid call is queued for its route's slot reads as `waiting`,
with `waiting_for` naming the route, in `inspect --json`, `project` and the viewer
projection, from the `call_waiting` and `call_admitted` events, paired by their call
key; a waiting step is not drawing, unless its body makes several calls at once and
another of them is (the record names only calls that waited). On a `concurrency: 1`
route, report one running and the rest waiting rather than N concurrent calls. The
viewer projection's `waited_ms` lets a running step's work time leave out its waits. Records older than these events show
such steps as `running`. The SDKs return these documents as they are (the JavaScript
types list `waiting`); there is no SDK-side state derivation.

Python and JavaScript SDK runs suppress viewer hosting and return after execution.
Their `RunRecord` supports independent live observation of an initialized folder:
load once, apply its snapshot, then follow after that exact cursor. Iteration
continues across terminal events and resumes until its consumer stops; cancelling
that observer does not cancel the separately owned run. Missing records and invalid
cursors are explicit errors. Inspection and snapshot are independent samples.
The SDK has no early execution/viewer readiness handle; use the CLI to provide
an early browser URL. Do not promise these source APIs in an older installation.

### "Stop here; continue later"

**Current source:** select an exact run folder or `WORKFLOW_ID/NAME`, inspect with
`inspect RUN --control --json`, retain its invocation, then request
`cancel RUN --invocation ID --wait --json`. Bare workflow IDs never select a run.
[Run control](spec/control.md) defines outcomes and the
[user guide](docs/guide/08-run-control.md) shows CLI and both SDKs.

Acceptance closes admission and persists `cancel_requested`; completion additionally
verifies local bookkeeping, owned host cleanup and writer release. Wait timeout or
interrupted control clients never grant force authority or retract acceptance.
Repeated requests are idempotent and a bound waiter never retargets a newer resume.
The viewer's cancelling label is recorded intent, not proof of owner liveness.

First SIGINT/SIGTERM and SDK run cancellation use the same path. No automatic
whole-runner force timer remains; a second explicit SIGINT is emergency force.
SDK task/AbortSignal cancellation retains ownership until engine cleanup, even if
its caller remains pending. Control-wait cancellation ends only the waiter.
Choose a run folder to supervise a pending SDK call through the separate wrappers.

Retain target, inputs and name/folder. Repeat the same plan with `--resume NAME`
or the same `--run FOLDER`; old input options are not restored automatically.
Recorded spend carries forward. An unknown paid outcome can settle conservatively
at the full reservation; local completion does not prove remote completion or a
final invoice. A later resume can repeat an uncertain plain synchronous call;
recorded resumable jobs retain their job-reconciliation protection.
`--yes-up-to` gates later phases only; it does not pause on demand.

**Durable pause:** `pause RUN --invocation ID --wait --json` waits for the
selected invocation to finish its active steps and record `paused`. Without
`--wait`, acceptance means step admission has closed and active steps may
still run under existing spending authorization. Resume with `resume RUN`
when saved context can reproduce the plan and verify any files bound by defaults.
Supply the original options and working directory via `run` when saved context
is incomplete. Python and JavaScript expose the same operations. The provider-free
[run-control harness](tools/check_control.py) verifies reuse after process exit,
interruption during drain, and request targeting.

### "Change what has not started yet"

**Current:** wait for or cancel the invocation, change authored inputs/definition,
replan and inspect the impact, then use a new folder with the same project cache.
Matching valid results can be reused. A changed plan is refused in the old folder.

**Proposed active revision:** define dispatch races, accepted work, dependent
invalidations, identity and budget changes, and an attributable history. "Not yet
run" alone is insufficient when a scheduler can dispatch concurrently. No current
command mutates active parameters.

### "Keep this result; try another there"

**Current:** address the exact recorded step path, use `reroll` to choose its next
take or `pick` to select a take, replan, and run with the relevant spending approval.
Their `next` line is the command that repeats the run (its target, inputs files, route
tables, ceiling, and `--live` only when that run was live), or advice to run it again when
its record cannot say; running it can spend like the original run.
These commands affect future execution; they do not launch work or silently change
an active invocation. A selected take may still require generation, and downstream
work may change. Preserve the original run as evidence.

### "Recover from failure"

Use the `inspect` command printed after a failed run to read its recorded evidence.
Check the call key, attempt and send shown in text before retrying. `inspect --json` exposes these
records in `run.call_attempt_failures`, including a failure recovered by retry.
Distinguish node failures, planning refusals, provider jobs, cancellation and invalid artifacts.
If acceptance was uncertain, use `jobs` and the provider's records to reconcile the
original submission before another paid attempt.
Resume the same folder when the plan is unchanged; revise into a new folder when
it changed. FX owns paid-call retries and settlement. Do not multiply retries in
node code or a loop around a paid command; recorded failure is not proof that a
provider charged nothing.

### "Tidy up the layout"

**Ratified design, 2026-10-09; the automatic grid and decks released in 0.2.0; the layout
file not implemented.** [Canvas layout](spec/layout.md) specifies it. Also cover requests such as "Place the comparison below the variants
so it makes more sense." User-driven canvas editing is deferred; the first consumer
is an external agent authoring presentation data.

The design has two parts. The automatic layout gives every view a left-to-right grid
and stacks repeated instances into decks; it adds no file. The layout file is the optional
adjacent `<workflow id>.layout.json` (`fx-layout-v1`) in the folder of the workflow's
takes file: declared steps placed by column and row, and each repeat drawn as a deck
or a grid. Cells are computed by the engine; a missing file means automatic layout.
Builders, imports, precedence, diagnostics and the layout report are settled in the
spec. Per-run files, per-instance keys, a layout command and typed SDK access to the
report are deferred: the layout route (and, once the file is read, `inspect`) carries the report,
and Python and JavaScript callers will receive it untyped inside the existing
`inspection` summary. The scoped and standalone `api/layout` routes and a run's
`api/snapshot` serve the report with automatic cells only. The layout file and `inspect`
layout output are not implemented: do not advertise them.

The operation sequence is **inspect, edit, validate, refresh and verify**:

1. Read the saved graph/run and its layout report: supplying file, revision, state,
   cells by declaration path, decks and diagnostics. Resolve the intended workflow; v1
   has one shared file per workflow and no run-only override.
2. Edit the JSON through ordinary file tools. A key addresses a declared step and
   covers all its repeated instances; a key for one recorded instance is refused.
   Preserve unrelated entries and detect a conflicting file revision instead of
   overwriting another editor's changes.
3. Validate against the selected graph through the report's structured diagnostics
   (unknown, undrawn or imported steps, shared cells, backward edges, displaced
   slots, invalid files, refused locations). Validation must describe its scope:
   diagnostics alone do not establish that a person finds the result clear.
4. Refresh the view and report its actual URL and the report's `state` and `revision`:
   the edit is live only when `state` is `applied` and `revision` is the digest of the
   bytes written, since a refused file reports a revision too. Historical graphs may
   not match current source; expose unmatched entries and the fallback rather than
   silently claiming the request was satisfied.

The operation changes presentation only. It must work on saved evidence without
importing builders, replanning, executing steps or spending. Visual grouping must
not change execution groups or dependencies. Layout edits must preserve plan and
step identities, cache reuse, recorded history and same-plan resume. Run-status
updates should preserve the arrangement. Portable run exports carry the captured
engine layout so inspection does not depend on the author's checkout. A future
layout-file implementation must preserve that independence.

For AR-04 and AR-19, canvas cards offer available recorded `video/*` artifacts to the native
browser player, with bounded first-frame loading and explicit failure feedback. A short reason
and an optional tooltip preserve browser media error categories and diagnostics before reset;
capture failure, timeout and playback failure stay distinct, and the details are browser-local.
Hover playback requires a captured first frame. Unavailable videos have a stable noninteractive
icon; capture-only failures retain a distinct manual playback action.
Browser preview failure is distinct from file availability: available original video bytes
remain downloadable from step details, without promising another player's codec support.
Local serving preserves concrete video MIME types; export inclusion remains governed by its allowlist.
Preview errors never change execution results and the viewer does not transcode. Evidence:
the viewer crate's artifact HTTP tests, `web/fx-web/tests/previews.test.ts`, the first-frame
loader tests, and local browser verification of synthesized supported and unsupported videos.
Native video detection uses the same recorded outputs for Python and JavaScript workflows,
without new SDK operations.

Skipped canvas cards with reserved preview space and no preview candidate show `Skipped` and
their recorded explanation, or `Reason not recorded.` when causal evidence is absent. This
describes recorded state without inferring a reason, execution history or missing outputs. Actual previews,
card geometry and deck ordering are unchanged. Browser verification uses the saved provider-free
takes run; this is shared viewer presentation for CLI, Python and JavaScript records.

For AR-04, AR-17 and AR-19, the [representative-front decision](docs/wg/deck-front-selection.md)
is ratified and implemented in source (2026-11-11): a collapsed deck chooses a representative for inspection while
canonical member order, expanded access and execution choices stay unchanged. Explicit
inspection overrides defaults. The existing layout priorities remain the baseline. Confirmed
reads require positive execution evidence and matching recorded reads; planned or stale
bindings and a judge examining its own subject do not establish consumption. A read may
inspect one of several candidates, so the representative is not labelled chosen or accepted.
Complete explicit judge correspondences link node draw/review decks in the same frame;
inspection and hover raise matching partners. Frame/workflow pairing and changes to relative
priorities remain deferred. Badges say `1 skipped`, since `skipped` does not prove nonexecution.
Evidence: `web/fx-web/tests/consumption.test.ts`, `deck-selection.test.ts` and scope-projection
tests cover an accepted second take with an unused third, earlier consumed alternatives,
explicit skipped inspection, legacy evidence, canonical order and conservative pairing.
No new CLI or SDK operation is introduced; Python and JavaScript records share the viewer.

For AR-04, AR-11 and AR-19, [recorded skip reasons](spec/skip-reasons.md) preserve
engine control-flow causes as codes and related instance IDs, independently of presentation
wording. The viewer can explain why an extra take was unnecessary, a condition was false,
or an upstream result was unavailable without author-written reason text or a model call.
Missing legacy evidence stays explicitly unavailable; status and graph wiring are not used
to invent a cause. The cause changes no execution choice or identity. Python and JavaScript
`RunRecord` observation methods retain the same structured fields in raw wire documents;
their record tests cover preservation without a new SDK operation or duplicated engine logic.
Provider-free browser acceptance uses fresh local copies of the original pet and looping-parallax
workflows with synthetic stand-ins and a zero-dollar cap. Pet's unused takes identify the accepted
earlier take; parallax's unused repaint identifies an unmet condition. Related-step navigation
opens the recorded source instance in both. Default portable exports of these runs retain their
causes and pass the static browser reader. Published showcase recordings and CDN pins are unchanged.

Workflow node steps can explicitly select `preview: {video: video, poster: poster}` using own
scalar output port names; the poster is optional. The engine validates declared video/image
families and records selection on each instance, including dynamic repeats and cached takes.
The viewer preserves the poster independently of native playback or exported-video inclusion.
Python's workflow builder accepts the structured setting and JavaScript exposes `VideoPreview`;
both hand the document to the engine for validation. The setting creates no execution dependency
and changes no step/call identity, while authored edits change the plan digest and require a new
run. Node-type defaults and cross-step/URL/callback previews are intentionally deferred.
Evidence includes workflow expansion/validation tests, SDK serialization tests, viewer/export
projection tests and the provider-free movie-sprite fixture with a nonzero selected frame interval.

## Engineering acceptance scenarios

The identifiers below are stable references for future issues and tests. Add
evidence to a row when implementing it; do not turn a proposed scenario into a
promise through documentation alone.

| ID | Person's request | Current coverage | Evidence required for acceptance |
|---|---|---|---|
| AR-01 | "Tell me what you can do here." | Partial: version/help, built-in catalog, input schema and planning; no uniform capability discovery. | An installed agent distinguishes supported, planned and unknown operations/types without guessing flags or interpreting empty output as support. |
| AR-02 | "Check this before running." | Current: plan/check, graph and price JSON; `doctor <target>` for whether its routes are servable. | Agent uses `--check` or reads `problems` rather than treating `plan --json` exit 0 as validation; unresolved work and planning side effects stay explicit. |
| AR-03 | "Run it locally without AI." | Current: ordinary Python or TypeScript nodes, and offline stand-ins from a `.py` or `.ts` file or in-process from either SDK. | A normal code-only workflow completes and its artifacts verify at $0; stand-in data stays separate from paid data. |
| AR-04 | "Show me while it runs." | Current in source: project service, early run URL, polling viewer and shared observation reader; standalone mode also remains. The viewer tab signals verified execution. SDK runs return after completion. | Agent reports a verified URL; human and independent observer see the same record; project inspection survives run completion, while standalone lifetime stays explicit. The [browser check](tools/check_viewer_browser.mjs) covers the activity icon and reduced motion. |
| AR-05 | "Stop this run now." | Implemented in source: exact-target CLI/Python/JavaScript cancellation, invocation guard, optional verified wait and shared signal semantics. | Target and wait stay bound across resume; acceptance and finalization serialize; duplicate/lost requests are safe; waiter timeouts never force; verified local cleanup and unknown external outcomes remain separate. |
| AR-06 | "Continue that exact run." | Current in source: exact `resume RUN` using verifiable saved context and the explicit same-plan `run` resume forms. | Finished valid work is reused and history distinguishes invocations. [CLI tests](crates/grida-fx/tests/cli.rs) cover changed inputs, including files bound by defaults from the original working directory. A plan or mode mismatch or an existing writer prevents resume. |
| AR-07 | "Pause and wait for me." | Current in source under [#166](https://github.com/gridaco/fx/issues/166). Pause drains admitted steps and retains the same attempt across runner exit. | Explicit request/acknowledgment/boundary semantics; active work and reservations accounted for; resume survives the documented lifetime. |
| AR-08 | "Change what has not started yet." | Partial: revise/replan/new run with cache reuse. Active mutation proposed. | Unchanged work is retained where identities match; an edit racing dispatch cannot silently change already accepted work; history and cost remain attributable. |
| AR-09 | "Keep this result; try another there." | Current takes, reroll and pick; their `next` line repeats the run from its record (conformance `run-repeat`). | Selected recorded instance is addressed exactly; no command implies immediate execution; next-plan impact and possible cost are visible. |
| AR-10 | "Ask before the next expensive part." | Current later-phase `--yes-up-to`, within a separate ceiling. | Incomplete run can continue with an approved threshold; workflow-authored human decisions are covered separately in AR-31. |
| AR-11 | "You disconnected; catch up." | Current in source: opaque cursors, bounded replay and snapshot reattachment; process liveness remains unknown. | Retained events can be read from a valid cursor; duplicates, unknown liveness and later invocations are handled without launching another run. |
| AR-12 | "Put the result in my project." | Current output delivery and file verification. | Exact output destinations and missing/partial results are reported; immutable stored files remain intact. |
| AR-13 | "Do it from Python or JavaScript." | Current: planning, named execution/resume, result files, saved RunRecord inspection, snapshot/batch/async following, exact-target control, portable evidence export and in-process stand-ins; node bodies, builders and stand-in files in Python or TypeScript, the TypeScript ones hosted by `@grida/fx` on Node 24+ with the Python host's whole protocol, and both in one project when needed. Built-in local types still need Python; Bun cannot host nodes. Only the TypeScript host checks param values against their schemas before a body runs and ends a body's programs when the node is cancelled or its run ends; the Python host does neither yet. | Each claimed job preserves engine semantics with native ergonomics. Recorded folders stay pinned; cursor attachment, bounded catch-up, errors, later resumes and observer cancellation have provider-free tests. A TypeScript project does every job a Python one does (describe, run, cache, build, judge, time out and cancel, run agents with tools, answer with a stand-in), with the guarantees [protocol.md](spec/protocol.md) §1 and §5 state, and its declarations refuse mistyped bodies at compile time; the evidence below names the tests. Execution readiness/browser lifetime and CLI maintenance are intentionally excluded. |
| AR-14 | "Run exactly what I reviewed." | Partial: planning and execution are separate; SDK `run(plan)` retains options but the engine replans. No immutable approved-plan execution interface. | Changes between review and execution are detected or require renewed review; the agent does not mistake a saved plan or SDK object for a frozen execution snapshot. |
| AR-15 | "Keep my project available while I work." | Current in source: init, foreground/background service, status/logs/stop, persistent catalog and run URLs; OS supervision remains future work. | Repeat/parallel starts, readiness, port conflicts (with the failing attempt's own cause), project identity, independent execution, restart persistence, and standalone use all have provider-free lifecycle evidence. |
| AR-16 | "Name this deliverable; show my workflow history." | Current in source: create-only names, explicit same-plan resume, workflow-grouped index. | Concurrent name claims have one winner; collisions/missing names/plan mismatches/ambiguous sources refuse; latest includes failures, old active records remain visible, resume retains creation time/spend, and metadata changes no cache identity. |
| AR-17 | "Tidy up the layout; place X below Y." | Ratified design: [spec/layout.md](spec/layout.md). The automatic grid, decks and the layout report with automatic cells are released (0.2.0); the adjacent `fx-layout-v1` file the scenario edits is not implemented; visual editing deferred. | Agent discovers exact scope/references, edits and validates layout, verifies the renderer loaded the intended revision, and reports the actual URL or actionable diagnostics. No builder execution, provider calls, execution-history changes or identity/resume changes; repeats, nested scopes and stale references have provider-free evidence. |
| AR-18 | "Clean up last week's exploratory runs, but keep my named ones." | Implemented in source: `runs list` and `runs remove` (CLI, Python, JavaScript), and `cache prune` (CLI). | Agent lists, previews and then removes exactly the previewed runs; named, `--run` and external runs survive filters; an active run, the last pick holder and a non-run selection are refused with a code and nothing else changes; catalog and run index forget removed folders; pruning keeps every remaining run resumable and refuses a shared, busy or unreadable cache, removing nothing; provider-free CLI, conformance and SDK evidence. |
| AR-19 | "Share this result so somebody else can inspect it without my local service." | Implemented in source: terminal, inactive run export through CLI, Python and JavaScript; shared static browser reader and canvas. | Select the exact run, choose disclosure, export to a new directory, and review the receipt, omissions and concrete content. Verified selected bytes, non-overwriting placement, source stability and explicit reader failures preserve the evidence; publication remains a separate authorized consumer operation. |
| AR-20 | "Use this new model", or "use this provider FX does not ship." | Current in source: the [AI provider contract](docs/wg/provider-contract.md), taught end to end by the [Community providers](docs/guide/15-community-providers.md) guide, which `llms.txt` links to for complete examples. A project route may name another model on a provider FX ships, may `extends:` a route to state only what differs (its contract then names the serving adapter, filled in when left out; `crates/grida-fx-core/tests/routes_spec.rs`, [conformance](conformance/route-extends/), [route vectors](spec/vectors/identity/routes.json)), and may give a per-call cap where it has no price (`price: {cap_usd: N}`: forecast unknown, held at N, booked at what the provider reports, else N; [conformance](conformance/capped-route/), settlement in `crates/grida-fx-runtime/tests/calls.rs`); the built-in routes are held to a pinned Grida Models projection (`crates/grida-fx-providers/tests/models.rs`); the adapter its contract names serves it, else the provider's default for the capability: on OpenRouter and fal images a generic adapter that sends the prompt, the pictures and the provider options and nothing chosen for one model, turning any answer into a PNG ([providers.md §2](spec/providers.md); replay tests on a made-up model, `crates/grida-fx-providers/tests/openrouter_generic_image.rs`, `crates/grida-fx-providers/tests/fal_generic_image.rs`), while a contract naming an adapter FX does not have is `no_route` and doctor's `no adapter`. fal's video adapter takes its route's resolution tiers. The workflow planner refuses a known missing first frame before forecasting unless the fal route declares `text_to_video` (the CLI planning regression covers the built-in route). The built-in fal endpoint checks Models duration facts separately from pricing coverage; GG's image edits take at most the pictures their route declares (`max_input_pictures`). A step, a body's `ctx` call or a route's `contract` may pass parameters FX does not expose in `provider_options`, by provider: the serving adapter adds its provider's after its own members, and refuses at $0 one that would set a member it owns ([adapters.md §8](spec/adapters.md); replay tests per adapter in `crates/grida-fx-providers/tests/`). Deferred: an agent run (`agent.run`, both SDKs' `ctx.agent`) takes no `provider_options` of its own, since the engine builds each turn's request, so its turns take only their route's. A provider FX does not ship can be declared under `providers:` in `fx.yaml`: its key's variable and header, its base URL and the variable that moves it, its download hosts and its family; FX reads its variables from the environment or `.env` as its own, redacts its key, withholds both from Codex, Grok Build, the background service and the browser opener (node hosts inherit FX's environment, as before), and `doctor` lists it with its address and key state, while a name FX ships, a variable already read and FX's own, proxy, certificate, `PATH` and `HOME` variables are refused ([providers.md §1](spec/providers.md); [conformance](conformance/providers-declared/), `crates/grida-fx/tests/cli.rs`). A provider declared with `family: openai-compatible` is served for `structured.generate` and `agent.turn` by FX's own family adapters, which send only the Chat Completions members those need and the provider's `provider_options`, the key as declared (none for a keyless one), and by default read no cost, so each call is booked at its hold or cap; explicit wire and billing settings are covered below; a route on it whose contract leaves out `adapter`, or names the family's adapter and leaves out `adapter_behavior`, is filled in from the planning project's declaration ([providers.md §2](spec/providers.md), [identity.md §7](spec/identity.md); replay tests on a made-up `acme`, `crates/grida-fx-providers/tests/openai_compatible.rs`; a live run with the network off reaching the adapter, `crates/grida-fx/tests/cli.rs`; the filled fingerprint, [conformance](conformance/providers-declared/)). A provider declared with `adapter: <path>#<attribute>` is served by the project's own adapter, written with `adapter(...)` in Python (`grida.fx`) or TypeScript (`@grida/fx`): planning and a dry run load it on the planning host of its language and refuse the command when they cannot (exit 2, `fx.yaml: providers.<name>.adapter: …`), and `doctor` loads it too and reports one it cannot load (`adapter   <name> <path>#<attribute> cannot load: <sentence>`, exit 1); each route it serves gets `<path>#<attribute>` and its version, or `source:<digest>`, in its contract; `lock` pins a versioned one in `fx.lock` and planning reports its drift on the step; a live run, with the network off too, starts one adapter host per declaration on its first call, with its own declaration's variables and no other's, and shuts it down with the run. The engine checks the request and the key before the adapter sees a call, and the answer's shape and its capability after; it charges the cost the adapter reports, else the hold or cap; a lost host, an exception or an unreadable outcome is an unknown outcome (a send `Failed`, not retryable; a submit `Uncertain`; a collect `Unreachable`); and the adapter's `fetch` goes through the engine's transport, which attaches the key only to the base URL's origin, holds downloads to the declared hosts and honours the network switch, which an adapter's own HTTP client must check itself ([adapters.md §9](spec/adapters.md), [protocol.md §5.8, §6.8, §8](spec/protocol.md); synthetic adapters run live with the network off: an answer after a refused `fetch`, a long job submitted and collected, a refusal whose made-up key is redacted, drift, load refusals and a stand-in answering the adapters' routes, [conformance](conformance/adapter-py/) and [its TypeScript twin](conformance/adapter-ts/); the adapter host against a fake peer and a fake process, `crates/grida-fx-runtime/tests/adapter_host.rs`; both real hosts, `crates/grida-fx-runtime/tests/python_host.rs` and `typescript_host.rs`; the SDKs, `python/tests/test_adapter.py`, `python/tests/test_adapter_engine.py`, `js/fx/test/adapter.test.ts`, `js/fx/test/adapter-engine.test.ts`; planning and the lock, `crates/grida-fx-core/tests/planning.rs`; the filled contracts, [route vectors](spec/vectors/identity/routes.json); `crates/grida-fx/tests/cli.rs`). Deferred: an adapter in a package under `sources:` (a project module may import one), an `adapter.check` for stand-in answers, `fetch` methods beyond GET and POST, and offline replay through `fetch`. A declared provider with neither a family nor an adapter has no adapter: its routes plan and price, and a live call is `no_route`. A declaration is an `fx.yaml` setting, which neither SDK writes, so neither SDK has an API for it; adapters are authored with each SDK's `adapter(...)`. | A new model on GG, OpenRouter or fal runs from a project route alone (`extends`, a new model id, `provider_options`, a cap when it has no price); a provider that speaks the OpenAI chat wire runs from a declaration; any other provider runs from a declaration and a Python or TypeScript adapter. Plans retain unknown forecasts, refusals name the missing piece, keys stay redacted, and every path has provider-free evidence. |
| AR-21 | "Explain the step I selected, then show the relevant take here." | Implemented in source: [viewer page API](spec/viewer.md), same-realm JavaScript and browser-safe `@grida/fx/viewer/client`. | Capture a fresh recorded selection at message time; inspect evidence separately; reveal an exact instance through recorded nested membership. Empty/pending/boundary selections stay distinct; inspection never changes execution picks. Host owns tabs and process lifetime. Wrong peers receive no data; unknown targets refuse before navigation. |
| AR-22 | "Let me inspect the actual mesh and animation before choosing a take." | Implemented in FX 0.9.0: [GLB inspection contract](spec/model-previews.md), for issue [#128](https://github.com/gridaco/fx/issues/128). | Inspect the exact recorded artifact with camera controls, original materials and discovered clips, offline and without regeneration; preserve run/step/take context, execution picks and original-file access; explain unsupported formats and motion-only files. |
| AR-23 | "Use this new image model without waiting for an FX release." | Partial in FX 0.9.0 for #112: [selected-provider discovery](spec/model-selection.md#3-selected-provider-image-discovery) and prepared SDK plans. Automatic pricing covers supported flat per-image OpenRouter rates; other compatible models plan with unknown forecasts. Provider replay, local-HTTP CLI integration and SDK evidence are recorded below; automated checks use no real provider generation. | Resolve only a selected missing GG/OpenRouter image binding, never choose a provider from credentials, never generate during lookup, honor authored routes and explicit `--routes` isolation, and refuse unsupported execution facts. Missing forecasts remain informational unless strict coverage is requested. Estimates and explicit unknown-cost caps are valid; no exact quote or provider estimation API is required. Network-off sends nothing; stale metadata is usable offline or after a transient lookup failure, and an explicit missing-model response does not reuse it. Running an SDK plan retains its resolved models independently of the metadata cache. Existing BYO providers and routes remain independent. Deferred: public custom-resolver API and runtime Grida Models release consumption. |
| AR-24 | "Open this viewer file in my application's own tab." | Implemented in FX 0.9.0 for [#134](https://github.com/gridaco/fx/issues/134): [external file activation](spec/viewer.md) and [native file discovery/resolution](spec/files.md). | Capture the exact subject/file at activation, resolve its local copy privately, and let the host choose its presentation. Standalone asset links retain browser behavior. Source opening uses an explicit workspace binding and never imports user code; changed source remains editable. One handler owns each activation; wrong peers, stale subjects, missing files and unconfirmed outcomes cannot silently open a different file or trigger another opening. |
| AR-25 | "Explain this workflow on its canvas so another person can use the template." | Implemented in FX 0.9.0 for [#80](https://github.com/gridaco/fx/issues/80): [workflow notes](spec/notes.md), inline or local files, Markdown or literal text, root/group SDK authoring. | Capture static documentation without expression evaluation; show readable cards and full details in plans, runs and shared exports. Note-only edits retain plan identity, resume retains the original snapshot, and unavailable documentation does not fail executable work. Scope, source provenance, disclosure and opt-in viewer focus remain explicit. |
| AR-26 | "Understand the prompt, reference, shared settings and result at a glance." | Implemented in FX 0.9.0 for [#81](https://github.com/gridaco/fx/issues/81): [recorded values](spec/values.md), effective parameter summaries, scoped value cards and opt-in focus. | Planning exposes declared defaults from built-in/custom SDK nodes; lazy expressions retain contextual occurrences. Inspection uses recorded evidence and captured original input bytes, never regeneration or guessed file-shaped JSON. Pending/null/absent/unavailable/withheld remain distinct; exports and host actions preserve existing disclosure and authority. |
| AR-27 | "Use the provider key I already saved with Grida." | [Credential store fallback](spec/providers.md#1-keys-and-endpoints) for [#45](https://github.com/gridaco/fx/issues/45), shared by CLI and SDK engine invocations. Grida 0.5.7 added standalone GG key management. | In an isolated home, save and remove a synthetic GG key through the public Grida CLI, verify FX's redacted diagnosis, and exercise its GG adapter through a fake transport. Exercise precedence, cache replay, offline and stand-in paths, custom endpoint isolation, and v1 lock and malformed file handling on supported platforms. |
| AR-28 | "Start from this template and keep my edits for the next message." | CLI implemented in source for [#87](https://github.com/gridaco/fx/issues/87). [CLI listing and install](spec/service.md#21-templates) expose the authored workflow and preset for indexed examples and a starter from a pinned GitHub repository. Private sources can opt in to existing GitHub CLI authentication ([#151](https://github.com/gridaco/fx/issues/151)). Host reuse for delivery retries and follow-up messages is pending in [Grida #1160](https://github.com/gridaco/grida/issues/1160). | Discover an eligible template, install from a release-shaped or repository-shaped archive and plan the returned starter offline. Verify explicit workflow selection, ambiguous names, and refusal of an unpinned repository. Exercise opt-in authentication with a GitHub CLI stand-in, check failures leave the destination absent, and verify ordinary `add` never calls the stand-in. Repeats preserve edits and concurrent installs publish one complete folder. Report declared missing inputs and prerequisites without launching template code. |
| AR-29 | "Generate one image or video on this route and give me the file." | The [one-shot CLI](spec/call.md) generates text-initiated images and video. Node applications can use [Fx](spec/sdk.md#hosted-direct-calls) to start an approved request directly and recover retained jobs, or continue using [HostedCalls](spec/sdk.md#one-shot-image-calls) for the published PNG API. Python callers use a one-step workflow and the run, recovery and file APIs. The [launcher host context](spec/host.md) also funds authored workflows and ordinary CLI invocations. | Run both installed entry points with provider-free routes. Verify optional estimates, exact route selection, unsupported inputs and formats, ceiling checks, durable request identity, recovery under the original authority, and verified MP4 and animated GIF bytes. Exercise CLI cache and fresh calls and the published hosted PNG API. |
| AR-30 | "Retrieve the result I already paid for." | Implemented in source for [#116](https://github.com/gridaco/fx/issues/116). A live resume collects a known completed task. CLI, Python and JavaScript expose recovery-only resume and recorded recovery events. | A charged success followed by download or answer validation failure retains the task. A repeat collects and publishes the original result with one generation and one charge. Concurrent invocations sharing a long-job call key serialize submission and collection. A settled handle from an older engine or an ambiguous project adapter outcome requires explicit recovery. Original bookings require task-specific evidence. Terminal generation failure and unavailable retention produce distinct next steps. Pruning preserves recovery candidates. |
| AR-31 | "Let my build supply its revision and let me choose a generated image." | [Durable workflow requests](spec/waiting.md) in CLI, Python, JavaScript and the live local viewer. | An SDK lists and answers a promptless revision. A reviewer chooses a frozen image through the viewer or CLI in the same run. Verify both values downstream, the winner on conflict and the exact selected file on resume. Timeout fallback follows normal spending rules. |
| AR-32 | "Run that reel again. Show me the previous result." | CLI, Python and JavaScript full rerun and history in [#162](https://github.com/gridaco/fx/issues/162). The viewer opens the latest attempt from a shared run link, offers exact attempt links and can start a rerun from the selected attempt in [#168](https://github.com/gridaco/fx/issues/168). | Start a new attempt from a verified source. Read the latest result by run ID and the old result by attempt number or folder. Visit the original viewer link for the latest attempt and use its history to open an earlier result. Identical independent runs get distinct run IDs. A fresh review gets its own request and deadline, with late submissions confined to the original attempt. Verify retry safety and refusal when the saved source cannot be reconstructed. [Run targeting](spec/store.md#run-references-attempts-and-invocations) |
| AR-33 | "Pause this workflow while I review it, then continue from here." | [Project viewer controls](spec/service.md#run-actions) and existing CLI, Python and JavaScript operations. The viewer can also cancel an active invocation, and gives CLI continuation for starts that require live authorization or execution context. | Pause while a step is running and show the durable boundary after it finishes. Resume the same attempt, keep the exact link, and continue even if the browser disconnects. Refuse stale actions on a successor invocation, cross-origin writes, and implicit live approval. Cancellation records viewer intent under the selected invocation. |
| AR-34 | "Give me an editable SVG or an animated GIF. Split this existing scene into layers I can recompose." | Implemented in source for [#179](https://github.com/gridaco/fx/issues/179). `fx/image.generate@2` selects PNG, SVG or GIF on `outputs.image`. `fx/image.decompose@1` returns ordered PNGs on `outputs.layers`. [Image formats and layers](docs/guide/13-providers.md#image-formats-and-layers) | [Python and CLI workflow replays](python/tests/test_image_outputs_engine.py) cover SVG with and without a preview, a settled preview-only failure, GIF timing, ordered PNG stacks and omitted-format PNG call replay. [JavaScript workflow tests](js/fx/test/api.test.ts) check file kinds, bytes and order. [Managed-adapter tests](python/tests/test_image_outputs_adapter_engine.py) cover all formats, settlement and collection. [fal wire fixtures](python/tests/test_fal_image_outputs.py) exercise SVG and decomposition queue responses. |
| AR-35 | "Use my application’s routes and approval in this shell." | The [launcher host session](spec/host.md) binds ordinary CLI discovery, generation, planning, execution, recovery and scoped viewing to the same root context as the Node SDK. | Installed provider-free calls and workflows check shell and authored-child denial of private file access, sequential and concurrent commands through one descriptor, interruption during staging, durable acceptance, a shared ceiling, dynamic route and file consent, original-job collection under the approved routing, caller verification of named files and the exact-run viewer after restart. |
| AR-36 | "Draft plain text and save it from a workflow or the terminal." | `fx/text.generate@1` returns a named UTF-8 file. Use `grida fx call text.generate` for one request without a workflow file. Python and JavaScript callers use a one-step workflow through the standard run interface. Live calls use a project adapter. Offline calls can use a stand-in. | The [provider-free CLI fixture](conformance/text-generate/) verifies planning, literal CLI inputs, delivery of the exact bytes, and rejection of media flags. Capability checks cover blank prompts, invalid UTF-8 and unexpected answer members. |
| AR-37 | "Give me a transparent WebP. Try a second quality without paying for another image." | [Local PNG export](spec/image-encode.md) runs in the engine. Use `fx/image.encode@1` with the CLI or either SDK, `call image.generate --export-format webp` for a single prompt, or `export` alongside `inputs` in Node `Fx.calls`. Python callers can also pass the retained PNG to a local workflow. | [Conformance](conformance/image-encode/) pins the typed output and one provider request. [Python tests](python/tests/test_image_outputs_engine.py) check exact pixels, alpha, input refusals and timeout recovery. [CLI tests](crates/grida-fx/tests/cli.rs) replace a named output and verify detection. [JavaScript](js/fx/test/api.test.ts) and [installed hosts](tools/check_host.py) cover workflow, direct and attached calls. |

The [waiting fixture](fixtures/waiting/workflow.yaml) synthesizes three PNGs,
provides a deterministic fallback and writes the revision and delivered image
digest into a build manifest. The [public-interface check](tools/check_waiting.py)
checks those outputs, attached and detached execution, validation, retries and expiry.
It also checks that resume preserves the original request and deadline across
invocations, and that independent runs of an identical plan each have their own
requests and viewer routes. The optional `--baseline-command` seeds the original
record with a released engine before the checkout engine resumes it.
The [browser test](tools/check_waiting_browser.mjs) submits through both review surfaces
in both winning orders, reloads the viewer, and resumes a review with the agent disconnected.

AR-32 uses the [CLI integration tests](crates/grida-fx/tests/cli.rs) for exact
attempt selection, ordering across independent runs, retained expiry, input
drift, current live authorization and refusal when latest attempt records are
damaged or ambiguous. The [planning regression](crates/grida-fx/tests/rerun_planning.rs)
verifies that a rejected rerun leaves changed plan-time bodies unexecuted.
The [Python SDK tests](python/tests/test_api.py) and
[JavaScript SDK tests](js/fx/test/record.test.ts) exercise argument forwarding and
keep loaded records pinned to their resolved attempt folders. The
[project service integration test](crates/grida-fx/tests/service_run.rs) follows
the printed run link across a rerun and service restart and verifies that exact
links and their artifacts stay on the selected attempt.

AR-33 uses the [project service integration tests](crates/grida-fx/tests/service_run.rs)
to exercise all four actions against real provider-free runs, including service
restart during a resumed invocation, guarded cancellation, and repeat delivery of
a rerun request. The [viewer browser check](tools/check_viewer_browser.mjs) exercises
the action panel and submitted invocation guards. It verifies that a confirmed
viewer rerun opens its exact new attempt and browser Back returns to the source.

AR-25 uses the [notes fixture](fixtures/viewer/README.md#try-workflow-notes),
[engine acceptance](tools/check_notes.py), browser acceptance and builder/core/viewer tests.
It covers literal expressions, file snapshots, missing files, renamed associations,
repeated/imported scopes, native source resolution and disclosed/withheld exports.

AR-27's [fixtures for the pinned v1 protocol](crates/grida-fx-providers/tests/fixtures/grida-provider-v1/)
and [GG adapter tests](crates/grida-fx-providers/tests/gg.rs) use synthetic keys.
The [cross-repository check](tools/check_grida_store.py) passed on macOS with Grida's
fixture writer. FX reported `store_busy` while Grida held the shared lock, `GG_API_KEY present (grida)`
after release, and reported `GG_API_KEY missing` after removal. The
[public CLI acceptance check](CONTRIBUTING.md#verify-your-changes) passed on macOS
against npm `grida@0.5.7` ([gridaco/grida#1152](https://github.com/gridaco/grida/pull/1152)).
It exercised the installed configure, list, and remove commands using the same saved key
for the FX diagnosis and the fake GG exchange.

For AR-23, [provider replay tests](crates/grida-fx-providers/tests/discovery.rs) hold discovery
to published metadata shapes, supported image controls and supported flat-rate conversion. The
[CLI integration suite](crates/grida-fx/tests/model_discovery.rs) uses a local metadata server
and synthetic image responses: normal planning, authored-route and explicit-table isolation,
keyless local reuse, account refresh, stale
not-found refusal, prepared-plan and recorded-run recovery after cache removal, and one
mock model POST settled and replayed without a key. Snapshot validation tests in
[the preparation module](crates/grida-fx/src/models.rs) refuse private or executable members.
[Python API tests](python/tests/test_api.py) and [JavaScript API tests](js/fx/test/api.test.ts)
check one engine plan/price preparation and retained snapshots; the full offline Rust
workspace suite and both SDK suites passed. Tests use no real provider or paid generation.

The [text-to-3d example](examples/text-to-3d/README.md) also records a manually approved
2026-11-12 live verification: OpenRouter reference image → Tripo P2 triangular textured GLB,
$1.52244 recorded within a $3 ceiling, verified files, then both steps reused with the network
disabled at $0. CI continues to use only the example's procedural stand-in and paid-call refusal.

For AR-22, [recorded 3D artifact inspection](spec/model-previews.md) covers automatic
card thumbnails and explicit in-place inspection without a sidebar or authored poster, plus the
job of examining geometry, original materials and embedded animation before
choosing a take. The first scope is self-contained GLB 2 with visible geometry,
including rigged models and clips they actually contain. FBX, JSON glTF,
standalone motion, skeleton-only assets and external dependencies retain precise
limitations and original downloads. The renderer, including Meshopt, loads on
the first visible preview; Draco/KTX2 decoders load when needed. All resources are local, preview loading
has a 30-second timeout, and model bytes are bounded and checked against their
recorded size and digest. Inspection changes no execution pick, identity, cache
or history and never generates missing work. The inline frame offers gesture
camera controls, an icon play/pause button for animation, a native selector only
for multiple clips, and a quiet original-filename download link. Existing step
and run details own context; ready previews have no repeated caption,
persistent instructions, no-clips message or modal. Both SDKs produce the
existing file records; there is no new CLI or SDK operation. Source support does not imply an older
installed release contains it.

Provider-free evidence: [model boundary tests](web/fx-web/tests/model.test.ts)
cover original fixtures, invalid containers, external/active resources, required
extensions, motion-only scenes, recorded size/digest checks, bounded reads,
portable-export delivery and stale-selection URL cleanup. The
[browser checker](tools/check_model_browser.mjs) verifies rendered checker colors,
original PBR factors, visible weighted-skin deformation, discovered clips and
play/pause, model camera gestures without canvas movement, minimal inline
controls, actual card-thumbnail pixels, full-poster activation without selection or deck expansion,
overlay camera isolation and placement, Back/Escape focus restoration, native fullscreen
entry/exit and state retention, bounded lazy capture,
stable loading geometry at wide and narrow widths, exact takes,
polling without resetting or refetching the model,
fallback downloads and nested service URLs. It runs with outbound requests refused and checks that inspection
makes no HTTP writes or browser exceptions. The
[original model generator](tools/make_model_fixture.mjs) and
[local Draco helper](tools/make_draco_fixture.mjs) synthesize all test media; the
browser test decodes the compressed geometry through the bundled WASM worker
under the viewer's actual content security policy. KTX2 and Meshopt resources
are bundled, but the browser suite does not yet include dedicated models for
those compressed formats.

The combined [media-preview fixture](fixtures/viewer/README.md#try-all-media-previews-together)
also places images, native and unsupported videos, authored video posters and
static/animated GLBs in one real code-only run. Its focused launcher and browser
check exercise the actual saved-run host; generated media stays outside Git.

Focused image and model previews in details use one internal visual-preview shell
with fullscreen enabled by default; native video explicitly keeps its own controls.
The same mounted media survives fullscreen changes, and Escape returns to details
before closing the panel.

The canonical [text-to-3D example](examples/text-to-3d/) connects generation to
this inspection job: its Python `generate_3d_asset(text: str)` builder returns
two steps, a reference image and a direct Tripo P2 single-image mesh.
It keeps both as named outputs, requests a textured PBR triangle mesh, and uses
the existing CLI/SDK builder and run interfaces. Its image route is replaceable;
the supplied OpenRouter configuration is incidental to the pipeline. Routes remain explicit; no GG
credential or route is needed. The example checker plans the graph, refuses paid
work without `--live`, and uses a synthesized stand-in to prove image-to-mesh
wiring, model delivery and cache reuse at $0. These are provider-free checks,
not evidence of live generation quality or a promise that a ceiling completes
the run. Generated artwork and live recordings remain outside Git.

For AR-12 and AR-20, the [provider-boundary decision](docs/wg/provider-boundary.md)
is implemented in source (2026-11-11). Standard capability schemas are not a ceiling
on provider-native operations: a node calls an adapter-declared custom capability
with arbitrary canonical data and files. The [native harness](fixtures/native/README.md)
and `python/tests/test_native_engine.py` / `js/fx/test/native-engine.test.ts` prove
unknown fields, file transport, cancellation after acceptance, collection without
resubmission, independent call-cache replay and identities changing with fields,
files or operation names. They exercise both real SDK hosts with the network off.

Optional structured diagnostics retain source, phase, operation, HTTP status,
provider code/field/explanation and reconciliation IDs, with redaction and
truncation flags. SDK errors, node-failure events, inspection, projection and
observation preserve them separately from node facts. An uncertain job retains
its diagnostic for the next invocation. Tripo's upload refusals, paid submissions
and terminal task failures supply evidence. Built-in HTTP adapters use shared extraction for
safe fields and detail availability. Codex diagnostics preserve returned thread and turn IDs
and ephemeral mode. The engine records failed managed attempts even when a retry succeeds.
`run` points to the exact saved run and `inspect` presents the recorded attempts in text and JSON.
Both SDKs expose them through `RunRecord.inspection`. A synthetic HTTP rejection exercises
both commands in `crates/grida-fx/tests/model_discovery.rs`. Fake Codex turns cover ID
availability in `crates/grida-fx-providers/tests/codex.rs`.
Legacy hosts and some adapter paths may still return a reason alone. Synthetic tests cover
keys, input echoes, signed URLs, local paths, malformed bodies and uncertainty without repeat
submission (`crates/grida-fx-providers/tests/tripo_mesh.rs`,
`crates/grida-fx-providers/src/diagnostic.rs`, and the SDK tests above).

Single-image `mesh.generate` is implemented on the direct Tripo route alongside
existing multiview behavior. Both/neither sources are refused; a pending image on
a route without `image_input` is refused during planning, so the built-in GG mesh
route remains explicitly multiview-only. The real Tripo adapter is exercised
through managed calls in `crates/grida-fx-runtime/tests/calls.rs`, including
settlement, offline replay, provider diagnostics and uncertain-job retention.
Existing multiview wire requests, adapter identity and omitted-port serialization
remain compatible; no identity formula changes.

Meshy also serves single-image and multiview `mesh.generate` and GLB `mesh.rig`
through the same workflow capabilities in the CLI and both SDKs. Mocked exchanges in
`crates/grida-fx-providers/tests/meshy.rs` cover submission, polling, downloads,
missing credentials, and ambiguous submissions without a second create request.

For AR-12 and AR-20, built-in Tripo mesh/rig and fal image/background-removal adapters accept
provider-returned HTTPS result URLs with a DNS hostname, port 443, no userinfo and no fragment,
without a vendor CDN catalog. The provider owns the result host; FX owns credential isolation,
size and time bounds, redaction and output validation ([providers.md §1](spec/providers.md)).
Synthetic exchanges in `crates/grida-fx-providers/tests/tripo_mesh.rs`, `tripo_rig.rs`,
`fal_image.rs`, `fal_generic_image.rs` and `fal_background.rs` cover results on hosts outside the
old lists, credential-free requests, rejected URL shapes and output checks. Project adapters'
`fetch` still requires `download_hosts`, including empty-list denial; both SDKs and the CLI
reach these same engine boundaries without new client APIs.

For AR-12 and AR-30, a long job's handle survives a completed task's delivery failure,
including engine answer validation. `--recover` uses the existing run and prevents new managed
submissions, including when checking settled handles with unconfirmed success. The run history
reports whether the result can be recovered and the original booked amount when known. An older
task needs a matching task or request ID in a recorded failure to report a charge from history.
`jobs` shows the retained task state. Pruning keeps its record and the store digests it names. A confirmed unavailable
task requires an explicit decision to forget it before new work can be authorized.
See [the store contract](spec/store.md#5-long-jobs).
Synthetic exchanges in `crates/grida-fx-providers/tests/tripo_mesh.rs`, `fal_video.rs`
and `gg.rs` exercise completion followed by failed collection. Runtime retry tests in
`crates/grida-fx-runtime/tests/retry.rs` cover held costs and checks of collected answers.
`crates/grida-fx/tests/cache.rs` checks preservation of recovery records during pruning.
`python/tests/test_native_engine.py` and `js/fx/test/native-engine.test.ts` exercise
the CLI and SDKs through the engine, including older records, the delivered output, and
the original charge surviving resume.

[Synchronous fal result downloads](https://github.com/gridaco/fx/issues/117) are deferred.
A failed synchronous image or background-removal download can trigger another billed generation.

For AR-20, [model selection](spec/model-selection.md) separates canonical model choice from
provider preference while retaining exact qualified overrides and the existing concrete route
identity. The CLI and both SDKs consume one resolver; `model_id` metadata adds no cache rekey.
The Python `test_stand_in_engine.py` and JavaScript `api.test.ts` model-selection cases use
three image steps to prove capability defaults, another step's model, an exact provider override,
per-provider call-cache isolation, unchanged-selection reuse, missing-preference refusal and
changed-plan resume refusal. No provider keys or paid calls are used. SDK callers consume the
same project configuration and route tables without a second resolver.

For AR-20, the Python and JavaScript SDK README job examples continue polling through HTTP and
transport errors and return `Unreachable` on a failed result download, preserving the submitted
handle for resume ([adapters.md §6](spec/adapters.md#6-long-jobs)). The runtime's
`crates/grida-fx-runtime/tests/retry.rs` covers keeping unreachable jobs submitted, both after
submission and when collecting in a later run.

For AR-20, the OpenAI-compatible family treats a 408 as possibly billed: it settles the
reported cost, else its hold, before reserving another attempt. Its route contract may opt into
picture detail, original structured-context pictures and the token-limit field, and a bounded
billing policy for a documented final USD `usage.cost` and explicit unbilled refusal statuses.
A valid reported cost wins over a status rule; an invalid report remains unknown, and a 429
carrying a cost is a separate billed attempt. These settings enter the route fingerprint;
absent settings preserve the original request bytes and cached answers, with behaviour `1`.
The [family reference](crates/grida-fx-providers/src/openai_compatible/README.md) defines the
contract. Replay tests in `crates/grida-fx-providers/tests/openai_compatible_options.rs` and
`openai_compatible_billing.rs` exercise both capabilities, refusal before sending, exact picture
bytes, default wire compatibility, rounding, malformed answers, cost precedence and redaction.
The real call/ledger/event tests in `crates/grida-fx-runtime/tests/openai_compatible.rs` prove
separate timeout holds, budget refusal before another send, the six-send bound, default 429
reuse, reported settlement, unbilled refusals, charged 429s and setting-dependent fingerprints.
Both SDKs consume the same project route tables through the engine; no new SDK method is
needed, and neither client interprets costs or retries independently. Source support does not
imply that an installed 0.7.1 contains these changes.
The [declared-provider CLI conformance case](conformance/providers-declared/) also accepts the
combined settings through the public command and refuses malformed wire or billing settings
before reaching even an offline transport.

For AR-19, [the export contract](spec/exports.md),
[CLI conformance](conformance/portable-export/), exporter regression tests,
SDK record tests and [browser tests](web/fx-web/tests/export.test.ts) cover the
offline boundary. Both SDKs and the CLI produced identical manifest bytes from
the same existing recording. Consumers use the shared reader and existing canvas;
their catalogs and delivery tooling remain separate from the public export.
Source support does not imply availability in an installed release.

For AR-04 and AR-11, [the observation checker](tools/check_observation.py) and
[observation v1](spec/observation.md) provide the source acceptance evidence.
For AR-15 and persistent AR-04 inspection, [the service contract](spec/service.md)
defines lifecycle and browser acceptance. The [public CLI service tests](crates/grida-fx/tests/service.rs)
and [execution integration tests](crates/grida-fx/tests/service_run.rs) exercise
lifecycle and run independence without providers; [the service demo](tools/demo_service.py)
prepares a fresh code-only project and prints ordinary user commands. Named-run
CLI/runtime tests and catalog/frontend grouping tests provide AR-16 evidence. The `doctor` CLI
tests in [cli.rs](crates/grida-fx/tests/cli.rs) cover AR-02's route and interpreter diagnosis
with made-up keys, a stand-in Codex and Grok Build and fake interpreters; [grok.rs](crates/grida-fx-providers/tests/grok.rs) holds the Grok Build route to its contract with fake Grok Build programs. Source
evidence does not imply that an older installed release contains these features.
Use [the viewer fixtures](fixtures/viewer/README.md),
[image-recolor](examples/image-recolor/README.md), SDK tests and
[conformance cases](conformance/) as the initial provider-free harness. Test the
public interface through an independent consumer, not only internal methods.

For AR-29, [the installed host checker](tools/check_host.py) exercises direct
video and GIF through packed `grida fx` and `@grida/fx`, including direct start
on a fresh engine, offline forecasts, repricing, same-ID replay and conflicts,
retained-job collection across processes, and verified output resolution. It
decodes both GIF frames and verifies the MP4 bytes and the engine's video facts.
It also compares exact-resolution forecasts for installed GG and application
adapters, checks discovery and recovery with unrelated unavailable bindings,
recovers with the selected route's admitted facts, and distinguishes a
provider-confirmed failure from a lost reply. The Node SDK tests check scoped
list, estimate and start requests with a host catalog larger than the wire limit.

The [installed launcher fixture](fixtures/host/session/check.mjs) exercises the
same application-supplied Omni binding before and after duration preflight. A
one-second dry run or live call reports the Models limit before a forecast or
approval. A three-second call reaches the existing adapter. The direct Node
estimate and start check the same declared binding.

For AR-35, the [installed launcher fixture](tools/check_host_session.py) runs
ordinary commands with and without an attachment. It covers a shell with two
operation IDs, callbacks and delivery across disconnect, same-scope recovery,
wrong-scope and binding refusal, dynamic steps, parallel spending under one
ceiling, authored-child isolation, and connected-descriptor forwarding. The
packed check runs the platform-specific confinement cases on macOS and Linux.
It verifies the run-control cleanup receipt after Ctrl-C or SIGTERM ends an
uncooperative authored host and its child, and recovers a retained video without
resubmission after terminal hangup drops the CLI observer.

For AR-28, [the example checker](tools/check_examples.py) installs starters
through the public CLI from a release-shaped archive, verifies the receipt, and
plans the advertised entry and preset with offline fixtures. The
[CLI installer tests](crates/grida-fx/tests/init.rs) exercise repository selection
from synthetic GitHub archives, refusal, preservation of edits, and concurrent
publication. A stand-in GitHub CLI exercises authenticated archive acquisition
without credentials. Project setup remains a CLI job for Python and JavaScript
consumers.
SDK record tests in [Python](python/tests/test_record.py) and
[JavaScript](js/fx/test/record.test.ts), plus their run tests, cover AR-13 naming,
resume and record observation through the real engine. For AR-13's TypeScript hosting,
the `@grida/fx` host tests drive the built host under Node over the protocol (output
isolation and output kept whole at a slow stderr, a host that ends itself while its
input stays open, closures in any describe order, CommonJS and cached requires,
`createRequire` from a folder, literal specifiers in code that never runs and loaders
that memoize, per-run load checks scoped to each run that name a file it loaded,
param checks, I-JSON refusals, relative paths, cancellation and program ends,
stand-ins), its unit tests hold the literal-specifier scanner to its cases and to
linear time, and its type tests the declaration types to their compile-fail cases, an
SDK test answers a real engine's paid call with an in-process stand-in, the engine's
host tests cover Node lookup (home, planning project, SDK), the version check,
per-language planning hosts and pools, the doctor line with fake hosts, the stderr
copy's limits and real-Node runs whose output reaches a socket, pipe or file stderr
whole, a slow reader, a reader that starts late and a non-blocking stderr while a body
reports progress too, in whole lines from hosts printing at once, and interrupted
commands that end though nobody reads their stderr and whose forced exit's message
reaches a slow reader, and the TypeScript and mixed-language conformance cases run
whole projects through the command line. The TypeScript examples
([hello-ts](examples/hello-ts/README.md), [item-icons](examples/item-icons/README.md))
are type checked and run offline by `tools/check_examples.py`: TypeScript nodes and a
judge without Python, a builder that imports its application's own table, and a
stand-in file whose icons are delivered. A `RunRecord` pins its folder, not one
invocation: a later snapshot can include a resume. Existing `RunResult` construction
reads the folder after execution ends and is not atomic with a concurrent external
resume; do not promise an immutable invocation capture.
Add targeted evidence for each changed boundary instead of rerunning paid examples.

AR-21 has provider-free [page/presentation tests](web/fx-web/tests/viewer-page.test.ts),
[client tests](js/fx/test/viewer-client.test.ts), and a
[packed-package consumer check](js/fx/test/build_npm.test.ts) that bundles the public
browser export and compiles its declarations with DOM libraries and no Node ambient
types. The browser SDK also recognizes the engine page's initial HTML marker for
host branding. The [browser regression check](tools/check_viewer_browser.mjs), run in CI,
checks recognition before scripts execute and handles missing or unknown markers. It
exercises two independent pages of the same synthetic recorded run, exact nested
take reveal and foregrounding, new details in a narrow pane, expanded-deck reveal
after panning, camera preservation, user selection callbacks, reload with a fresh
client, service-entry context, and cross-origin refusal/grant/revocation.
The interface is browser-specific: Python and the CLI
continue to inspect execution evidence, without a new browser-control command.

AR-24 extends that interface with a single optional external-file handler, shared
with transport-independent TypeScript rendering. The browser client receives
portable artifact/source references, never local filesystem paths. Native CLI and
Python/JavaScript SDK access resolve those references privately through the engine.
The provider-free [file inventory tests](web/fx-web/tests/files.test.ts), activation
controller/page/client tests, native resolver/SDK tests and
[embedding harness](tools/check_external_files_browser.mjs) cover default browser
navigation, host-owned file tabs, source access, failure, cleanup and peer
authorization, including reentrant handler replacement, portable filename
fallbacks and metadata-only retry after a failed inventory read. Native
regressions cover symlink/FIFO replacement, same-handle validation and hashing,
package/resource label collisions,
complete-target matching and ambiguous digest omissions; a label alone cannot
establish a source file's owning root. Host menus, OS-specific opening,
historical source recovery and publishing a component SDK remain outside this
delivery.

Plan and saved-run registration, exact service status, and file resolution based
on only the project and captured service-entry reference are CLI jobs. The SDKs
resolve files when given an exact native run folder or saved graph. The
[service CLI tests](crates/grida-fx/tests/service_run.rs) cover stable registration
across a service address change. The [file CLI tests](crates/grida-fx/tests/files.rs)
cover resolution from exact recorded evidence while the service is stopped.

## Gaps that should guide design

- **Discovery and outcomes:** machine-readable capabilities, consistent structured
  refusals and early run identity are incomplete. When adding an operation,
  expose its inputs, preconditions, mutation/spend effects, acknowledgment versus
  completion, result and recoverable failure conditions.
- **Observation versus control:** public observation is implemented; local
  cancellation is implemented in source under [its contract](spec/control.md).
  Termination, active revision and remote execution control remain later
  contracts. Keep their ownership distinct even if one client presents them.
- **Long-lived interaction:** project run URLs now survive execution and service
  restart while records are retained. Agents still need to distinguish server
  liveness, recorded run state, and unsupported execution control. Machine-wide
  aggregation and automatic service recovery remain separate design work.
- **Plan freshness:** a reviewed plan is not an execution token. Current SDK
  `run(plan)` retains its target/options, but execution plans again. Define how
  review is bound to actual inputs and code before promising exact reviewed-plan
  execution; meanwhile, recheck material changes before running.
- **Intent and authority:** a configured budget is not user authorization. Preserve
  existing authorized scope; when an operation changes that scope, make its
  effects concrete before asking for a decision. Agents must not expose secrets
  or implement their own provider retry loop to work around a missing tool.
- **Provider credentials:** recommend Grida Gateway's standalone key (`GG_API_KEY`) for a new
  project and keep the routes a user already chose. Let `grida fx doctor` report the key's
  availability and its source. Ask the user to set an explicit key or manage the saved key
  using Grida where supported. The SDKs use the same engine resolution and expose no operation
  for credential management. GG account sessions and invocation grants are outside AR-27.
- **Known correctness limits:** [ISSUES.md](ISSUES.md) tracks missing provider usage
  and an unexplained image-cost discrepancy. Do not claim complete cost explanation
  while those remain open. Unversioned node identities name their export in source
  (`<path>#<attr>@source:<digest>`). Engines that print a bare `source:<digest>`,
  including the 0.1.0 release, can give two unversioned exports of one module one
  cache key; there, keep distinct bodies in separate files or declare versions.

## Keeping this useful

For changes to the CLI, SDKs, lifecycle or public contracts, identify the relevant
scenario here and update its status and evidence alongside the change. For a new
user intent, add a scenario before selecting a transport or adding commands.
Record the supported path and a precise unsupported boundary, rather than
teaching agents a workaround that corrupts identity or history.

An operation is agent-ready when another process can discover it, satisfy its
preconditions, apply it to the right run, understand its outcome, and choose the
next operation from public evidence. The person should receive a clear result
or an actionable limitation without needing to understand FX's implementation.


Provider-boundary review evidence: both SDK native-engine suites inject file echoes into
all five optional diagnostic metadata fields and verify their absence from errors, events,
uncertain-job records and diagnostic-enabled exports with values withheld. Tripo replay
cases forward face counts above 25,000 for both topologies without encoding a provider
range snapshot; the managed-call test uses 40,000 faces. Python's engine integration and
Tripo replay tests distinguish local adapter validation from provider rejection at $0.

Optional forecast coverage and conservative unknown-cost admission are implemented in source
for #112, pending release. Canonical evidence: [unknown-cost](conformance/unknown-cost/),
[routing cases](conformance/model-selection/README.md), CLI discovery tests, runtime budget
and retry tests, SDK forecast validation, and browser graph/price validation. `--require-estimates`
checks uncached paid work, including later expansion; estimates do not guarantee invoices.
Unknown charges stay distinct from conservatively booked reservations.

Review regressions for optional forecasts cover zero-dollar subscription holds alongside
unpriced paid work, free strict stand-in execution (including later expansion), incompatible
required-reference/PNG discovery facts, and SDK execution from read-only project sources
with writable external run/cache storage. Model-fact transport uses private temporary storage.

AR-26 uses the notes-and-values fixture, [public CLI acceptance](tools/check_values.py),
[value conformance](conformance/values/), core/runtime/viewer tests and browser inspection.
It covers effective defaults before execution, contextual expressions, original inputs whose
outputs differ, nested typed files, opaque JSON, disclosure, old records and opt-in value focus.
Regression coverage keeps same-named fact/output sockets distinct, displays full values in
published inspectors, and retains Python's explicit publishing context in sync/async exports
while relative destinations follow the export caller's directory.
Both SDKs declare the same node schemas and author ordinary workflow data; neither computes
value identity or evaluates expressions independently. No new CLI verb or runtime permission
is required. Source support does not imply availability in an older installed release.

AR-25 and AR-26 also cover simplifying that canvas through the project's `fx.yaml`:
`viewer.display.workflow_inputs`, `workflow_outputs` and `notes` independently default
to `true`. Opening/refreshing native viewers reads current project configuration without
rerunning saved work; portable exports freeze publishing defaults. Hiding removes canvas
space, not evidence or disclosure. Explicit focus may temporarily reveal one selected
hidden item. Project validation, scoped viewer configuration, display projection and
export tests provide the provider-free acceptance evidence; `init`, `doctor`, the guide
and `llms.txt` make the settings discoverable. Both SDKs use the same project file rather
than implementing a separate display resolver or authoring API.
