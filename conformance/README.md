# FX conformance

These cases hold an implementation of FX to the [spec](../spec/) through its command line only.
The runner never imports an engine: it runs a command, checks how it exits, and compares what it
prints or writes with what a person has reviewed. Any implementation (the Rust `grida-fx`, a
future one) can be held to the same cases.

## Running

```sh
uv run --project python python conformance/run.py --command target/debug/grida-fx --js-sdk js/fx
uv run --project python python conformance/run.py --command target/debug/grida-fx linear numbers
```

- **The command** comes from `--command`, else the environment variable
  `GRIDA_FX_CONFORMANCE_COMMAND`, else `grida-fx` on `PATH`. It is split like a shell would split
  it, so it can carry arguments. A program path is made absolute from where you run the script.
  Every step runs in a temporary copy of its case's project, so a Cargo command must name the
  workspace's manifest by absolute path. Build first, because a step's timeout includes any build:

  ```sh
  cargo build --bin grida-fx
  uv run --project python python conformance/run.py --js-sdk js/fx \
    --command "cargo run -q --manifest-path '$PWD/Cargo.toml' --bin grida-fx --"
  ```

- **Python node bodies.** Most cases use project node types written in Python. The engine loads
  them through its Python host even to plan (`describe` reads the node types), so set
  `GRIDA_FX_PYTHON` to a Python that has the `grida` package installed, for example
  `GRIDA_FX_PYTHON=python/.venv/bin/python` after `uv sync --project python`. A value that is a
  path is made absolute from where you run the script, without following symbolic links (a
  virtual environment's `python` is one); a bare name such as `python3` is passed on unchanged.
  A stand-in case whose stand-in is Python (`run --stand-in <file>.py#<function>`) needs it
  too, even without a `nodes/` folder: its stand-in is served by the same Python host, as are a
  project adapter's (`adapter-py`) while planning and in a live run. Only the
  cases with no Python node module or stand-in, and that run no Python-backed built-in
  ([protocol.md](../spec/protocol.md) §1), run without it.
- **TypeScript node bodies.** The cases named `*-ts`, and `mixed-hosts`, use node types,
  builders, stand-ins and project adapters written in TypeScript, which the engine runs in the TypeScript node
  host of `@grida/fx` on Node 24 or later. Their `in/package.json` depends on `@grida/fx`, and
  the runner installs a built `@grida/fx` into each such project's `node_modules/@grida/fx`
  (its `package.json` and `dist/`, copied as `npm install` would place them), from `--js-sdk`,
  else the environment variable `GRIDA_FX_CONFORMANCE_JS_SDK`. Build it first; a case that needs
  it fails without it:

  ```sh
  (cd js/fx && bun --no-env-file install --frozen-lockfile && bun --no-env-file run build)
  uv run --project python python conformance/run.py --command target/debug/grida-fx --js-sdk js/fx
  ```

  The engine finds Node as it always does: `GRIDA_FX_NODE`, which the runner passes through
  like `GRIDA_FX_PYTHON` (a path made absolute, a bare name unchanged), else `node` on `PATH`.
  Set it when `PATH` gives a Node older than 24, which the engine refuses. `--js-sdk` also takes
  the package as `tools/build_npm.mjs` lays it out, or as npm installed it
  (`<prefix>/node_modules/@grida/fx`).
- **Options:** `--timeout SECONDS` limits each step (default 60). `--strict` fails a case that has
  no `expected/` yet. `--write` records output (below). `--js-sdk FOLDER` is the built
  `@grida/fx` (above). `--invoker` names the launcher the command is (`grida-fx`, the default;
  `grida` for `grida fx`; `python` for `python -m grida.fx`): expected terminal text is recorded
  through `grida-fx`, and a command it names at a verb (`grida-fx run …`) is the invoker's.
- **Results:** each case prints `PASS`, `FAIL` or `PENDING`, and the runner exits non-zero if any
  case fails.

## A case

A case is a folder:

| Path | What it is |
|---|---|
| `case.yaml` | the steps to run, in order |
| `in/` | an FX project: `fx.yaml`, a `routes.yaml` route table, workflow files, node modules (Python or TypeScript), inputs; for TypeScript, a `package.json` |
| `expected/` | what the steps save, as reviewed by a person |
| `README.md` | optional: how a fixture was made, and anything a reviewer needs |

The runner copies `in/` to a fresh temporary folder (prefixed `fx-conformance-<case>-`) and runs
every step there, so a case may write anything into its project without touching the repository.
The copy keeps symbolic links as links, so a workspace package linked into `node_modules` stays
one (`local-identity-ts`); each link under `in/` must be relative and stay inside `in/`, or the
case fails. When `in/package.json` depends on `@grida/fx`, the runner then installs the built
package into the copy (Running, above).

### case.yaml

`case.yaml` is written in the strict YAML subset of [yaml.md](../spec/yaml.md), like every FX
document. It starts with a comment that says what the case pins, so a reviewer can judge its
recorded output, and holds a mapping with these keys and no others:

| Key | Meaning |
|---|---|
| `steps` | required: a non-empty list of steps, run in order |
| `invalid_inputs` | optional: a list of project documents that are deliberately outside their schema, relative to `in/` (or to the case folder). The runner checks the paths exist; nothing else reads the list, so it documents intent. |

```yaml
# No fx.lock yet: `lock --check` fails and names the unlocked type; `lock` writes fx.lock,
# compared by meaning; then the workflow plans with three items.
steps:
- argv: [lock, --check]
  status: 1
  mentions: ["nodes/n.py#pinned@2"]
- argv: [lock]
- read: fx.lock
  save: fx.lock.json
  yaml: true
- files:
    inputs.yaml: "count: 3\n"
  argv: [expand, case, --routes, routes.yaml, --inputs, inputs.yaml]
  save: expand.json
  json: true
```

### Steps

Each step is a mapping with these keys and no others:

| Key | Value | Meaning |
|---|---|---|
| `argv` | list of strings | the command's arguments, after the command itself, run in the project folder |
| `status` | integer, default 0 | the exit status `argv` must end with |
| `mentions` | list of strings | strings that must each appear in the command's stdout or stderr |
| `never_mentions` | list of strings | strings that must appear in neither; `{project}` stands for the project's absolute path, as the runner made it and with its symbolic links resolved, which no message may name |
| `stdin` | string | text fed to the command's standard input (default: none, and stdin is closed) |
| `files` | mapping of path to string | files written into the project as UTF-8, before `argv` runs |
| `read` | path | a project file to save instead of stdout: something the command wrote (`fx.lock`, a run's `outputs/…`) |
| `save` | file name | the file under `expected/` that this step's stdout (or its `read` file) is compared with; no `/`, and not starting with `.` |
| `json` | boolean | compare the saved text as JSON (below) |
| `jsonl` | boolean | compare the saved text as JSON Lines, such as a run's `events.jsonl` (below) |
| `yaml` | boolean | compare the saved text as YAML, by converting it to JSON (below) |
| `absent` | list of paths | project paths that must hold no file once the step is done: nothing is there, or only folders with no file anywhere below them (an empty folder is no record) |
| `env` | mapping of name to string | environment variables for this step's command alone, beside the runner's (Environment, below): a made-up key for a provider the case declares, so the case can show it is redacted (`adapter-py`) |

- A step needs `argv`, `read`, `files` or `absent`. In one step, `files` are written first, then
  `argv` runs, then `read` is read, then every `absent` path is checked.
- `status`, `mentions`, `never_mentions`, `stdin` and `env` need `argv`. `read`, `json`, `jsonl` and
  `yaml` need `save`, and `save` needs `argv` or `read`. `json`, `jsonl` and `yaml` exclude each
  other.
- Paths in `files`, `read`, `absent` and `invalid_inputs` are POSIX and relative. They may not
  leave the project: no `..`, no absolute path, no backslash, no symbolic link out of it.
- An unknown key, or a value of the wrong type, fails the case before any step runs.

Two steps may save the same name. They must then produce the same bytes: that is how a case
says two different inputs mean the same thing (see `numbers` and `local-identity`).

### The command line the cases use

Every step runs in the project folder, and `<target>` is a workflow id (`case`) or a workflow
file (`workflows/case.yaml`), or a builder `<file>:<function>` (`workflows/build.ts:build`), whose
document the host of its file's language makes (`builder-ts`).

| Command | What a case reads from it |
|---|---|
| `expand <target>`, `identity <target>`, `price <target>` | the expanded graph, each instance's identity, the price by phase, as JSON on stdout |
| `plan <target> [--json]` | whether the workflow plans (a workflow found by id, or not found), and its text (phases, estimate, `note` lines); with `--json`, the expanded graph as `expand` prints it |
| `run <target> --run <folder> [--deliver <output>=<path>]… [--max-usd <n>] [--live]` | a local run in `<folder>`, or the continuation of the run that folder holds; its exit status and summary lines (`result    ok   booked $0.00`, `failed    <id>: <error>`, `stopped   <message>`, `refused: …`); the files it writes under the folder; with `--deliver`, the output files copied to `<path>` (`{key}` once per element) after the run. Only `adapter-py` and `adapter-ts` run `--live`, where every paid call goes to a synthetic project adapter that makes no request and the network is off; another case passes it only beside `--stand-in`, a usage error |
| `plan <file>:<function> --arg <name>=<value>…`, `run <file>:<function> --arg <name>=<value>… --run <folder>` | a builder target: the builder is given each `--arg` as a string and returns the workflow, which plans and runs as a workflow file would; a function that does not return a workflow, one the file does not have, or a file no node host runs exits 2 |
| `run <target> … --stand-in <file>#<function>` (or `--stand-in=…`) for a `.py`, `.ts`, `.mts`, `.js` or `.mjs` file | a stand-in run: the paid calls the cache cannot answer go to `<function>` in the case's `<file>`, served in the project folder by the host of the file's language, offline and for nothing; its summary has the line `stand-in  <source as typed>`, and it keeps its records in the stand-in store, `<cache>/stand-in/`. Its usage errors (with `--live` or `--yes-up-to`; a source of another form, such as a `.tsx` file, `--stand-in takes <file>#<function> for a .py, .ts, .mts, .js or .mjs file, or -`; a missing file; `--stand-in -` when standard input is not a socket) and a stand-in that cannot be loaded exit 2 |
| `project <folder>` | the run's record projected to its state, as JSON on stdout |
| `inspect <folder> --verify`, `inspect <folder> --json` | the run's summary (state, counts, spend, failures) and the check of every file it placed, on stdout; or the same as JSON |
| `jobs` | the project store's long jobs, one line each; nothing when it holds none |
| `reroll <folder> <step>` | the next take of a step path, written to the workflow's takes file; one line saying so and a `next` line, on stdout: the command that repeats the folder's run, or advice when its record cannot repeat it |
| `pick <folder> <step> <take>` | a take chosen for a step path, with its result's digest, written to the takes file; one line saying so and a `next` line as `reroll` prints it, on stdout |
| `takes list <target>` | the takes file's entries, one line each (`<step>  take <n>[  <digest>]`), on stdout |
| `lock [--check] [--same <path>#<attr>]…` | `fx.lock`, written or checked; `--same` confirms a versioned node type or project adapter whose source changed |
| `doctor` | whether the project file reads (exit 0, or 2 for a refused `fx.yaml`), the line of each provider `fx.yaml` declares, `provider  <name> <host> <VARIABLE> missing` or `… needs no key`, and of each project adapter, `adapter   <name> <path>#<attr> version <v>: <capability> (request)`, checked with `mentions` only: its other lines describe the machine (its Python, Node, Codex and Grok Build) and the routes an engine ships |
| `cache prune [--forget-user <id>] [--yes] [--json]` | what pruning the store would remove, or removed with `--yes`, per store (`removed   <n> results, <n> calls (paid $<x>), <n> files: <bytes>; keeps …`), or the same as JSON (fx-cache-prune-v1); a refusal (`refused: <code>: …`) exits 1 and removes nothing |
| `runs list --json` | the project's runs, newest first, as JSON on stdout (fx-run-list-v1) |
| `runs remove <run>… [--yes] [--json]`, `runs remove --state <state>… [--yes] [--json]` | what a removal would do, or did with `--yes`: one line per run (`would remove  <folder>  (<state>)`, `removed       <folder>  (<state>)`) and what the filters passed over, or the same as JSON (fx-run-removal-v1); a selection that is not a run exits 2 and removes nothing |

Every case relies on these flags:

- **`--routes <file>`** adds a route table after the project's own. Giving any `--routes` leaves
  the built-in default table out ([identity.md](../spec/identity.md) §7). Every step that plans
  passes `--routes routes.yaml`, and no case's `fx.yaml` lists `route_tables`, so the catalog is
  exactly the case's `routes.yaml`: no case depends on the routes an engine ships.
- **`--inputs <file>`** reads the workflow's inputs from a file. Paths inside it are relative to
  it.
- **`--run <folder>`** names the run folder, relative to the current directory (the runner runs every step in the project), so that later steps can find
  it: `project runs/one`, `read: runs/one/outputs/said.txt`. A run writes each workflow output
  under the folder's `outputs/` as `<name><suffix>`, where the suffix is that of the output's
  kind, as [store.md](../spec/store.md), "Run folders", specifies: the text output `said` is
  `outputs/said.txt`. An output of several files, such as a list or a keyed collection, is a
  folder with one file per element: `outputs/parts/0.txt`, `outputs/entries/first.txt`.
- **`--deliver <output>=<path>`** copies an output after the run, to a path relative to the
  current directory; `{key}` in the path stands for each element's key (or position), made a
  safe path. An output the workflow does not declare is refused before anything runs.

A node body in a case may keep a counter in a file in the project folder, which is the working
directory of node hosts of either language, so that a later step can read how often the body ran
(`run-retry-engine`, `run-timeout`, `run-timeout-ts`). A case's stand-in does the same in its own
working directory, which is the engine's, the project folder: `count.txt` for how often it was
asked and `asked.json` for what (`stand-in-image/README.md`).

### Exit status

| Status | Meaning |
|---|---|
| 0 | success |
| 1 | the command read everything and refused or stopped: a planning problem the workflow author must fix (a problem in the plan, a stale `fx.lock`), a run refused before it started (a folder that holds another plan), or a run that is not ok (a failed or skipped step, such as a paid call without `--live`) |
| 2 | unreadable or invalid input: a document outside the strict YAML subset, an inputs file that does not fit the workflow's inputs, a command-line mistake (an output `--deliver` cannot name, a take out of bounds) |

A run a person interrupts exits 130; no case does.

### Comparing

- **Bytes.** Saved output is compared byte for byte, after the normalisation below. Standard
  error is never compared; a step pins what a message must say with `mentions`.
- **`json: true`.** The text is parsed as FX values ([identity.md](../spec/identity.md) §1): NaN,
  infinities and numbers that overflow are refused, and so is an integer literal that reading
  would round (one that is not the canonical form of the number it reads as:
  `9007199254740993`, but not `9007199254740992` or `10000000000000000`), a literal of more than
  21 digits by its length alone. Then:
  - `offset_ms`, `invocation_id`, `duration_ms`, `created_at` and `started_at` are dropped from run events (objects with an
    `event` member). The data a record carries is never touched, whatever its members are named:
    nothing under `with`, `inputs`, `outputs`, `request`, `data`, `facts`, `params`, `value` or
    `contract`.
    `created_at` is also omitted from the recorded run summary returned by `inspect`.
    Focused named-run tests check that creation time stays fixed across resumes.
  - An integral number below 1e21 is written as digits, as JCS writes it: `1`, `1.0` and `1e0`
    are one value, and `1e16` is `10000000000000000`.
  - The result is printed with sorted keys and an indent of 1.
- **`jsonl: true`.** The text is JSON Lines, such as a run's `events.jsonl`
  ([store.md](../spec/store.md) §8): each non-empty line is parsed and normalised as with
  `json: true`, and the lines are sorted (by their compact form with sorted keys) into one
  array, printed as JSON is. The events of instances that run at the same time may be written in
  any order, so a case compares which events a run wrote, not their order.
  For each invocation, `scopes_updated` retains its exact first and last `value_views` /
  `value_links` captures, selected in recorded order before sorting. Intermediate values can
  depend on which independent node finishes first, so those two presentation arrays are
  omitted from intervening snapshots. Every distinct structural snapshot remains; identical
  structure introduced only by value updates is coalesced. Changed final values, source links
  or scope/instance structure still fail comparison. User data and other events are unchanged.
- **`yaml: true`.** The text is parsed as YAML and normalised as JSON is, so a written YAML
  document (`fx.lock`) is held to its meaning, not its layout.
- **Stale files.** A file under `expected/` that no step saves fails the case.

### Environment

Each step runs with a minimal environment, never the caller's:

- `PATH`, from the caller;
- `HOME`, a fresh empty folder for the case;
- `NO_COLOR=1`, `LANG=C.UTF-8` and `PYTHONDONTWRITEBYTECODE=1`;
- `GRIDA_FX_NETWORK=off` and `GRIDA_FX_DISABLE_DOTENV=1`, so no provider is reached and no `.env`
  is read ([adapters.md](../spec/adapters.md) §2; [providers.md](../spec/providers.md) §1);
- `GRIDA_FX_PYTHON` and `GRIDA_FX_NODE`, each passed through when set (a path made absolute,
  above);
- `RUSTUP_HOME` and `CARGO_HOME`, from the caller, else `~/.rustup` and `~/.cargo` when those
  folders exist, so that a `cargo run` command still finds its toolchain once `HOME` is replaced.

A step's `env` adds variables for that step alone, never over these: a name the runner sets,
`NODE_OPTIONS`, and any `GRIDA_FX_*` in any letter case, fail the case before any step runs. It holds made-up
values only, such as a declared provider's key whose redaction the case pins.

No real provider key, `GRIDA_FX_TOOL_<NAME>` override, FX cache location, `NODE_OPTIONS` or SDK
variable (`GRIDA_FX_SDK_*`) can reach a case, and no case spends: a case that needs a paid call's
answer seeds the project's store with it (`cache-replay`), answers it with a stand-in
(`stand-in-image`), or declares a made-up provider whose synthetic project adapter answers it
and makes no request (`adapter-py`). Such a case commits its `in/fx.lock` with the adapter's
entry for its current version (run `lock` after changing it): `tools/check_spec.py` recomputes
each route fingerprint the case saves from that version (`tools/digest.py --current-lock`).

## Recording expected output

```sh
uv run --project python python conformance/run.py --command target/debug/grida-fx --write numbers
```

`--write` runs the cases and records whatever they save into `expected/`, removing stale files.
It never judges: the output is only as right as the implementation that printed it. A person
reviews every recorded file before it is committed, against the spec and the case's comments,
and checks what a case promises across files (for example, that `lock-drift` ends with the same
`fx.lock` that `lock-write` records). Never edit `expected/` by hand.

A case with no `expected/` folder yet is `PENDING`: its steps still run, and their exit statuses
and `mentions` are still checked, but nothing is compared and it does not fail the run unless
`--strict` is given. A case that saves nothing needs no `expected/` and passes on its statuses
alone.

## The cases

| Case | What it pins |
|---|---|
| `adapter-py` | project adapters in Python (`providers.<name>.adapter`): a request adapter for a keyed provider and a long-job adapter for a keyless one, both synthetic and versioned, loaded while planning and named by `doctor`; each route's contract completed with its adapter's name and version; a live run with the network off answers one call (after a `fetch` the engine refuses), submits and collects a job, and refuses one with a reason whose made-up key is redacted, charged what each adapter reports; without the key, a result-cache hit asks nothing and a call is refused before its adapter; a stand-in answers the adapters' routes, starting no adapter host, its answers held to the same every-route check; an edit to an imported module is drift until `lock --same`; an undeclared attribute, a missing module and a family beside an adapter refused (exit 2) |
| `adapter-ts` | `adapter-py` with the adapters and the stand-in in TypeScript: the same steps, and bytes that differ only through the adapters' names |
| `at-plan` | an `at: plan` step runs while planning, and a `for_each` over its output expands to keyed instances; its price |
| `at-plan-run` | an `at: plan` step in a run: its keyed `for_each` of local steps runs, collected into one output; the `at: plan` step is not run again |
| `builder-ts` | a TypeScript builder (`workflows/build.ts:build --arg count=3`) of TypeScript nodes: planned, run, and answered by the result cache in a second folder; `reroll` writes the takes file beside the builder; a function that returns no workflow, one the file lacks and a `.tsx` builder refused (exit 2) |
| `cache-prune` | `cache prune` over a hand-written store: refused until the store's earlier users (`legacy`) are forgotten; a preview removes nothing; what the run names stays (a result, and a paid answer only its reservation names) with their files, the rest goes and its cost is reported; a second prune removes nothing |
| `cache-replay` | a paid call answered offline from a seeded call record, without `--live`; a second run answered from the result cache |
| `cache-replay-miss` | the same project without a store: a paid call without `--live` is refused (exit 1), naming the capability, the route and `--live` |
| `capped-route` | routes with a cap and no price (`price: {cap_usd: N}`): each call priced at $0 to its cap, an instance with a capped call marked `capped: true` in its price, one plan `note` per capped capability and route, and a cap on an entry that `extends` a priced route; a price that states no amount, a cap beside another member and a cap with more than 6 decimal places refused while the table is read (exit 2) |
| `closure-errors-ts` | what the TypeScript node host refuses about a source closure: an import of a missing file and an import spelled unlike the file on disk, refused while planning with project-relative paths; a body that imports a project module by a path it computes when it runs fails the node (`node_failure`) |
| `coalesce-field` | `a.b ?? c` falls back when an object has no field `b` (table rows without an optional field, in `if:` and in `with:`), while a missing field elsewhere is still refused |
| `conditions-select` | `if:` on an input and on a judge's fact, `on_reject: continue`, and `fx/select@1` with `first_of` |
| `export-identity` | two unversioned exports of one module given the same value: one source digest, two type and step identities; a second run answers both from the cache, and each keeps its own output |
| `facts` | `facts()` of input files (an image's size, alpha and opacity; a text file's size and kind) in `if:` and in a prompt; a fact of a file not made yet leaves an identity null |
| `facts-media` | file facts of a WAV and an MP4 input (`duration`, `fps`, `frames`, `width`) in a free built-in step's `with:` and in `if:`, and the identities they give |
| `group-regenerate` | a group with `regenerate: {max, until}`: nested take ids (`build.draw#2.1`) and `maybe` states |
| `identity-once` | two steps with one step identity in one run: the second waits for the first, then the result cache answers it (one `miss`, one `hit`); two paid steps with one identity are priced as one call |
| `judge-regenerate` | a judge's `on_reject: {regenerate: {max: 3, then: fail}}`, priced as up to three calls |
| `image-encode` | a transparent PNG encoded locally as WebP and consumed by another step, verified placements, one-shot lossy export and default PNG with one generation |
| `linear` | a file input's digest in a local step's identity, a pending value that leaves an identity null, and workflow outputs |
| `local-identity` | an unversioned project type's `<path>#<attr>@source:<digest>` identity over its module, its project imports and its declared resources; a versioned type's `<path>#<attr>@<version>` never moves |
| `local-identity-ts` | `local-identity` for TypeScript: the closure its imports give, resolved as Node resolves them (a transitive import, a `#` subpath import, a declared source package linked into `node_modules` from the project's workspace, labelled by its name) moves the identity when edited; a type-only import and an installed dependency never do; a versioned type never moves |
| `lock-drift` | an `fx.lock` entry that no longer matches its source refuses the plan, `lock --check` and `lock`; `lock --same` confirms it |
| `lock-write` | `lock --check` without a lock fails; `lock` writes `fx.lock` for the versioned types only |
| `lock-write-ts` | `lock-write` for TypeScript: `lock` locks the versioned types of `.ts` and `.mjs` modules, passing over a declaration file and `node_modules` |
| `matrix` | a 2x2 `matrix` with dotted keys, collected into a `text{}` port |
| `mixed-hosts` | Python and TypeScript node types in one workflow, with a keyed collection, JSON and a list passed between them both ways; one `fx.lock` for both languages (needs `GRIDA_FX_PYTHON` and the built `@grida/fx`) |
| `numbers` | `1` and `1.0` give one identity; numbers render in text in their JCS form; a run's output at `outputs/<name><suffix>`; an integer literal that reading would round is refused (exit 2) |
| `output-isolation-ts` | what a TypeScript body writes to standard output (`console.log`, `process.stdout.write`, children with inherited stdio, a child's child) reaches the engine's standard error, never its standard output or the protocol, and the run succeeds |
| `phase` | a `for_each` over a step's output with `max:` makes a pending second phase, priced at its maximum |
| `picture-limits` | what a step's own request asks of its route, refused while planning (exit 1): references on a route without `image_input`, an exact size and a transparent background it lacks, and more input pictures than an edit route's `max_input_pictures`, counted before they are made |
| `providers-declared` | providers declared in `fx.yaml` (`providers:`): a workflow on a declared provider's image route plans, and expands to the same graph without the declarations; its `structured.generate` route, declared without a contract, is completed with the `openai-compatible` family's adapter, and keeps its bare contract's fingerprint once the provider is no longer declared; `doctor` lists each with its base URL's host and its key's state; a name FX ships, a variable a built-in reads, a variable FX or its programs read for themselves (in any letter case) and a plain-http default base URL off this machine refused while `fx.yaml` is read (exit 2) |
| `refusals` | six planning problems in one plan (an assertion, a feature under its old name, a missing feature, `independent_of`, an unknown route, an unbounded repeat), exit 1 |
| `refusals-ts` | `.tsx`, `.cts` and `.cjs` modules and a `.js` module Node loads as CommonJS refused while planning (exit 1); a NaN fact, a `Map` in a JSON output and a keyed output returned as a plain object fail their nodes |
| `repeat-keyed` | a keyed `for_each` over an input list, collected into one step |
| `resource-missing` | a declared resource that is not in the project is a planning problem (exit 1), never a crash |
| `route-extends` | a route that `extends` another takes its price, features and contract, and restates what differs (a contract member, a price); `extends` is not hashed; a base no table read so far holds, or one on another provider, is refused (exit 2) |
| `run-cache-hit` | the same plan run into a second folder: every step is a result-cache hit, with the same output bytes |
| `run-deliver` | `--deliver` of a one-file and a keyed output (keys made safe paths), left alone when unchanged; an undeclared output refused before the run (exit 2) |
| `run-failures` | `ctx.fail` keeps its node facts (in the run's events), an exception is a `node_error`, a reader of a failed step is skipped as blocked; the run goes on, lists its failures in the expansion's order and exits 1 |
| `run-local` | a local run of every output shape: text with node facts, JSON written by the engine, a list port, a keyed port, marks written as an `annotations` output, a judge's verdict; outputs and step files at their run-folder names, verified by `inspect --verify` |
| `run-local-ts` | `run-local` for TypeScript: every output shape, a judge, `inspect --verify`, and a keyed output whose keys (`sun`, `10`, `2`) keep their order, as an output and as a keyed input; the outputs both cases make are byte for byte `run-local`'s; a second run is all cache hits |
| `run-project` | a local run, then `project` of its record: cache misses, output digests, nothing charged |
| `run-repeat` | the `next` line of `reroll` repeats a run of a workflow file with its inputs file, route table and ceiling, each path relative to the project; `pick` on a run given a workflow input flag advises running it again instead of printing a command |
| `run-resume` | a second run into the same folder resumes it (`resumed: true`, nothing runs again); other inputs into that folder are refused (exit 1) |
| `run-retry-engine` | `retry="engine"`: a body that raises twice runs a third time and succeeds, and no more; a `node_retry` event for each failed attempt |
| `run-takes` | `reroll`, `pick` and `takes list` between runs: the takes file a run's plan names, the take each run draws, a picked result's digest checked by the next run |
| `run-timeout` | a step past its `timeout:` fails with `ran past 1 seconds` and is not run again, even under `retry="engine"` (exit 1) |
| `run-timeout-ts` | `run-timeout` for TypeScript: a body that ignores `ctx.signal` and one that waits on it both fail with `ran past 1 seconds` and are not run again; the signal's reason is `the engine cancelled run` |
| `runs-remove` | `runs list` and `runs remove` over hand-written runs: a preview removes nothing, `--state failed` takes a failed dated run and keeps an incomplete one and the named run, a named and a placed run go when named, and the project folder is refused |
| `stand-in-agent` | a stand-in's `agent.turn` answers drive the engine's agent loop: a tool call, then a `submit`, and the transcript in the output; a turn whose data is not `{text, tool_calls}` and a structured answer its schema refuses are `call_failed` |
| `stand-in-agent-ts` | `stand-in-agent` with a TypeScript node type, tool and stand-in: the same call keys, transcript and answers as `stand-in-agent`, byte for byte |
| `stand-in-calls-ts` | paid calls from TypeScript bodies (`ctx.imageGenerate`, `ctx.imageEdit` with an input file and a file the body made, `ctx.structuredGenerate`) answered by a TypeScript stand-in; the same call key as `stand-in-image` for the same request; a second run answered from the stand-in store |
| `stand-in-errors` | what a stand-in's answer can end in: refused, failed, declined (`not_live`), a picture of the wrong size, an answer of the wrong shape (a file's kind, an extra file, no file, data), and a body's call the request check refuses before the stand-in is asked; the `code` of each `node_failed`; nothing of them recorded, so a new run asks again |
| `stand-in-errors-ts` | `stand-in-errors` with a TypeScript stand-in and node type: the same failures, codes and asked calls, byte for byte |
| `stand-in-flags` | how `--stand-in` is given: with `--live` or `--yes-up-to`, a malformed source (a `.tsx` file among them), a missing file of either language, a missing function, a file that fails to import, and `-` without a socket are usage errors (exit 2) that ask nothing; a stand-in that raises stops the run (exit 1) |
| `stand-in-flags-ts` | a TypeScript stand-in file without the function, one that fails to import and one Node loads as CommonJS are usage errors (exit 2); a stand-in that throws stops the run (exit 1) |
| `stand-in-image` | a stand-in run: the call answered offline for $0.00 under a ceiling below its hold, marked `stand_in` in `plan.json`, `run_started` and the `call` event, kept in the stand-in store (resumed, rerun and call-cache hits ask nothing; the project's own store gets nothing and still misses); the plan digest unchanged; each folder refuses the other mode; `inspect` names it; `pick` and `reroll` refuse it |
| `stand-in-image-ts` | `stand-in-image` with a TypeScript stand-in (`--stand-in stand_in.ts#answer`): every recorded file is `stand-in-image`'s, byte for byte |
| `stand-in-job` | long jobs (`video.generate`, `mesh.generate`) answered at once with no job record: files sent without a kind take the capability's (the model's from its signature), and the engine writes `data` from the files, so the clip's file facts and the model's kind become node facts |
| `takes-pick` | `takes: 3` with `pick: first_accepted`, priced as three calls |
| `template-prompt` | a prompt file rendered with `vars` and inputs, `max:` from an input, and steps nested in a repeat |
| `tiered-price` | a route priced per second by a request setting: each take at its tier, and a take with no setting or a value no tier names at the route's whole range |
| `workflow-step` | a workflow used as a repeated step, with its own input defaults |
| `workflows-setting` | `workflows:` in `fx.yaml` replaces the folders searched for a workflow id (overlapping entries count a file once, a missing folder adds nothing, the root is always searched); a workflow in a nested project keeps its home's route defaults under the planning project's, and its run, store and takes file are the planning project's; an entry that is the project or holds it is refused (exit 2) |
| `yaml-strict` | the strict YAML subset in inputs, workflow, route, takes and project files: `on` as a key, quoted and plain strings (`y`, `0bad`) accepted; ambiguous scalars (a YAML 1.1 boolean in any letter case, a leading zero, a date, `1:30` and `16:9`, `.inf`), duplicate keys, anchors and tags refused (exit 2) |

## Writing a case

- Keep it small and offline: local node types, the shared `routes.yaml` prices, and made-up names
  (`acme`, `img-a`). Nothing in a case may hold a key, a private path or real media.
- Media is synthesized, never generated art; the case's `README.md` says how each file was made.
- Quote digests and other ambiguous scalars in YAML fixtures (`"0123…"`), as
  [yaml.md](../spec/yaml.md) requires.
- Digests are bare: 64 lowercase hexadecimal characters, never prefixed with `sha256:`. That
  holds for `fx.lock` entries and a takes file's `result` alike.
- Say what the case pins in a comment at the top of `case.yaml`, so a reviewer can judge its
  recorded output.
- Pin what a message must say with `mentions`, and only the part FX owns: a sentence that quotes
  Node's or Python's own error may pin its code and the paths FX made relative, never the rest,
  which another version or system words differently (`closure-errors-ts`). Where a path could
  leak, add `never_mentions: ["{project}"]`.

### Writing a TypeScript case

- Name it `<twin>-ts` when it holds a Python case to the same contract, and make its project the
  twin's in TypeScript, so that a reviewer can compare the two `expected/` folders: wherever the
  engine owns the bytes (outputs, call keys, records), they must be equal, and the case's
  comment says where they differ and why.
- `in/package.json` is `{"private": true, "type": "module", "dependencies": {"@grida/fx": "*"}}`,
  with `imports` for `#` subpath imports and other dependencies when the case needs them. Never
  commit `node_modules/@grida/fx`: the runner installs it, refuses a case that carries one, and
  `.gitignore` keeps it out. Other files under `in/node_modules/` are fixtures and are committed
  (`local-identity-ts`: an installed dependency, and a relative link to a workspace package).
- Node modules import from `"@grida/fx"` and name the files they import with their suffix
  (`./helper.ts`), in the syntax Node's type stripping runs: no `enum`, `namespace` or parameter
  properties. Export each node type under an ASCII identifier (`[A-Za-z_][A-Za-z0-9_]*`), the
  only names a type identity can hold.
- Nothing type-checks a case, but keep its modules correct under the tsconfig a project would use
  (`allowImportingTsExtensions`, `erasableSyntaxOnly`, `verbatimModuleSyntax`, `noEmit`,
  `module: nodenext`, `strict`), since a reader takes them as examples; only the mistake a case
  is about may break it (`closure-errors-ts`' missing and misspelled imports).
