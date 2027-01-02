# The store

The store is FX's cache. It keeps file bytes by content, step results by step identity, paid calls by call key, and the long provider jobs a run has submitted but not yet collected. It lives at the project's `cache` (default `.fx/cache`, set in `fx.yaml`), and every run of the project reads and writes it. The keys are defined in [identity.md](identity.md); the records' schemas are in [schemas/](schemas/). Each run also writes a run folder, which holds its record and links to the store's bytes (§8).

The project that owns the store and the run folders is the **planning project**: the folder of the nearest `fx.yaml` at or above the workflow file when the command names the workflow by the path of its `.yaml` file, and at or above the current directory otherwise (a workflow id, a builder). A workflow's own project (its home, where its `./` paths and node modules are found) may be another one, for example a workflow found by id in a nested project; its runs still use the planning project's `cache` and `runs`.

**Finding a workflow by id.** An id names the one workflow file whose `id` it is among the planning project's search files:
1. the `*.yaml` and `*.yml` files directly in the planning project's root, sorted by name;
2. then, for each folder of the project's `workflows` setting in its listed order (default `[workflows]`; fx-project-v1), the same files in that folder and in every folder below it, folders in the sorted order of their paths and each folder's files sorted by name. Symbolic links to folders are not followed, and a listed folder that does not exist adds nothing.

`fx.yaml` and a name containing `.takes.` are never search files, and a file found twice, through folders that overlap, counts once. A setting lists folders relative to the project root, or absolute ones, which may lie outside the project; an entry that is the project root or a folder above it is refused while the project file is read, since it would search the project's own runs and store. The setting replaces the default: a project that keeps workflows both in `workflows/` and elsewhere lists both. A workflow found this way has its home at the nearest `fx.yaml` at or above its file, as any other: its node modules, `./` paths, `fx.lock` and `sources` are its home's, and its home's route defaults (`routes`) apply under the planning project's. The planning project's `cache`, `runs`, `budget`, `route_tables` and `providers` are used whatever the home says, and so is the planning project's root as the folder of the takes file when the home is another project.

The words MUST, MUST NOT and SHOULD are used as in RFC 2119.

Optional `provider_preferences` merge independently in the same workflow-home then planning-
project order as route defaults ([model-selection.md](model-selection.md)). They do not add
a user-wide configuration scope or change ownership of the catalog, providers or store.

Optional `viewer.display` booleans (`workflow_inputs`, `workflow_outputs`, `notes`) define
project-wide canvas defaults, each `true` when omitted ([viewer.md](viewer.md#project-display-settings)).
They are read for presentation, including when opening existing recordings, and do not
enter plans, execution identities or cache keys. They do not merge from imported workflows'
home projects or create a user-wide preference scope.

The planning project alone owns the optional `.fx/models/` metadata cache
([model-selection.md](model-selection.md) §4). This metadata cache is separate from the result/call store below and contains no
paid answers or credentials.

## 1. Layout

```
.fx/cache/
  files/<d[:2]>/<d>            a file's bytes               d = file_digest
  results/<i[:2]>/<i>.json     fx-result-record-v1          i = step_identity
  calls/<k[:2]>/<k>.json       fx-call-record-v1            k = call_key
  jobs/<k>.json                fx-job-record-v1             k = the call_key it answers
  jobs/<k>.lock                empty long-job lock         k = call_key
  stand-in/                    the stand-in store: files/, results/ and calls/ as above, never jobs/ (§8)
  lock                         the store's lock (§6)
  projects/<p>                 the planning projects that wrote the store (§6)
```

- Every name of a file or record is a digest: 64 lowercase hexadecimal characters ([identity.md](identity.md) §2). An engine MUST refuse to build a store path from anything else.
- Anything else under the store root, such as an engine's scratch space, is not part of this contract and MUST NOT be read as a record.
- `stand-in/` is a store of its own, used only by stand-in runs (§8, *Stand-in runs*). Its records are never read as this store's, nor this store's as its, and each keeps its own scratch space and leftovers.
- Records name files by digest only, so a store can be copied, moved or shared between projects and machines as it is. A store shared by several projects is never pruned from one of them while another still uses it (§9).

## 2. Files

- A file is stored once, under its digest, and never changed. Its bytes SHOULD be written read-only, because a run folder may link to them.
- A file's name, kind and key are not stored with its bytes. The records that name it carry them.
- A file is **present** when `files/<d[:2]>/<d>` exists and has the size its record states. Trusting a record (§4) checks presence only; a full check rehashes the bytes.

## 3. Records

Every record is a JSON object whose `kind` names its schema. It is written as `canon(record)` ([identity.md](identity.md) §2), so two engines write the same bytes for the same record. Money follows [identity.md](identity.md) §12.

| Record | What it holds |
|---|---|
| result | What one step identity produced: its `outputs` by port, the `facts` the node reported, its `read` set, and `cost_usd`: the budget amount booked for the step's calls (including full reservations when no charge was reported), null when it booked none (calls answered from the cache cost nothing). |
| call | One paid call's answer: the `files` and `data` the provider returned and `cost_usd` (null when the provider reported none), with the `capability`, `route` (id and fingerprint), canonical `request` and `take` it is keyed by. An optional `usage` says what else the call consumed, as its adapter reported it ([adapters.md](adapters.md) §5): `billing` (`dollars`, or `plan` for a call on the user's own plan, whose dollar cost is unknown), and, when known, the `runtime` that served it with its version, the `agent_model` it ran, and `input_tokens`, `cached_input_tokens` and `output_tokens`. `usage` is not part of the key. |
| job | A long provider job of one call that is not answered yet: its `state` and `handle`, with the same key fields as the call record. An optional `charged_usd` records the amount FX originally booked for the job. |

**Outputs** in a result record are encoded as:
- a file: `{"file": {"digest", "kind", "name", "size", "key"?}}`, with `key` only for a keyed collection's item;
- a keyed collection: `{"collection": [[key, output], …]}`, in collection order;
- a list: `{"list": [output, …]}`;
- nothing: `{"none": true}`.

Facts that the engine computes from bytes ([identity.md](identity.md) §4) are not stored; they are computed again from the file.

The **read set** of an instance maps `<name>/<index>` to a file digest: for each `with:` name, every file its value holds, in order, numbered from 0.

A call record is enough to recompute its own key. Its `capability`,
`route.fingerprint`, `request`, `take`, and `fresh_id` when present determine
`call_key` ([identity.md](identity.md) §9), which MUST equal its `key`. A job
record with `fresh_id` also MUST match this key. An engine MUST NOT add
anything to `request` that it did not hash, or remove anything from it.

## 4. When a record is trusted

A record that fails a check below is **absent**. The engine does the work again, as if there were no record. An absent record is never an error, and never partly used.

A **result record** is trusted only when:
1. it parses, its `kind` is `fx-result-record-v1`, and its `identity` is the identity it was looked up under;
2. its `read` equals the read set of the instance asking, exactly;
3. every file in its `outputs` is present.

A **call record** is trusted only when:
1. it parses, its `kind` is `fx-call-record-v1`, and its `key` is the key it was looked up under;
2. every file in its `files` is present.

A trusted call record answers the call before anything that could send it, and bills nothing. Recorded calls therefore replay offline.

A **job record** that cannot be read is an error, not an absence, because it may stand for a paid submission. The run stops and names the record.

## 5. Long jobs

A capability whose provider job outlives one request (a video, a rig) keeps a job record under the call's key.

| `state` | Written | What the next run does |
|---|---|---|
| `submitting` | before the submit request may leave; `handle` is null | Stops for a person: nobody can say whether the provider took the job, or billed it. `grida-fx jobs` lists such jobs and forgets one once a person has checked the provider. |
| `submitted` | once the provider acknowledged the job, with the `handle` that collecting needs | Collects the job by its handle. Collecting makes no new reservation or charge. |
| `recoverable` | the provider finished the job, but FX could not collect, validate, or publish the result. FX retains the `handle` | On a live invocation, collects the original job without a new reservation or charge. |
| `unavailable` | recovery established that the retained job cannot deliver a result. FX retains the `handle` | Reports that recovery is unavailable. A person may explicitly forget the record and separately authorize another live generation. |
| `settled` | a genuine provider terminal failure or a submission that ended without an accepted job has no `handle`. A project adapter's ambiguous `ended` outcome retains the handle, as older engines did. | With no handle, ordinary live execution can submit anew. A retained handle requires explicit `--recover` before FX will try collecting it. |

A `submitting` record MAY carry `note`: when the submit's outcome is unknown, the redacted reason, which names the provider's job id when one was returned, so a person can find the job. `grida-fx jobs` shows it, and a later run's `job_unsettled` carries it as `reason` in `data`. A `recoverable` or `unavailable` record MAY also carry a redacted `note` for the collection failure or unavailability.

A record with a handle MAY carry `charged_usd` once the original hold was booked. This is the amount settled in FX's ledger, which can be the entire hold if the provider did not report a charge. For a legacy record without this field, FX may use a booked charge from a recorded failure of the same call when a safe task or request identifier in its diagnostic matches the retained handle. A call key or the run's accumulated spend alone cannot identify the submission. Without matching evidence, the original booked amount stays unknown. Recovery does not rewrite past budget events or add another hold or charge.

A `settled` record with a handle leaves generation success unconfirmed. It can come from an older engine or a project adapter whose `ended` outcome could mean either failed generation or an unusable result. `--recover` may collect it through its original adapter. Successful collection must pass the normal answer checks. An inconclusive read preserves the record for another recovery attempt. A confirmed finished job whose delivery still fails becomes `recoverable`. A conclusive failure or a provider result that is permanently unavailable becomes `unavailable`. An `ended` from a project adapter moves a previously confirmed completed task to `unavailable`. A recovery invocation never uses a failed probe as permission to submit. A `settled` record without a handle MAY be removed at any time.

Once the call is answered, its call record is published, the run's log names the call (its `call` event), and then its job record is removed. If the event cannot be written, the job record stays and continues to name the paid answer (§9, *Pruning a store*). A trusted call record also removes a leftover job record with its key, once its `call` event is written.

`grida-fx jobs --forget KEY` explicitly removes a job under the store's exclusive lock. It
refuses while the store is in use. A later regular live invocation may submit and pay for new
work for that call key.

## 6. Writing

- **Atomic publish.** Every file and record MUST be written to a temporary name in its destination folder (a name that is never a digest), flushed to disk, and then renamed over its final name. A reader sees the whole content or nothing.
- **Bytes first.** A record is published only after every file it names: a call record after its files, a result record after its output files. A job record is removed only after the call record is published. A crash therefore never leaves a record whose bytes are missing.
- **No rewrites.** A file that is present is not written again.
- **Concurrent writers.** Two writers of one name each publish a whole record. The last rename wins. Long-job transitions also use the per-call lock below, because atomic replacement alone cannot prevent two submissions.
- **Per-call lock for a long job.** Under the store's shared lease, acquire an exclusive operating-system lock on `jobs/<key>.lock` before reading a retained job or starting a submission. Check the call cache again after acquiring it. Hold the lock through the job transition, collection and publication of any answer. Another invocation with the same key waits or is cancelled. If the lock cannot be opened or the file system does not support it, the call fails before contacting the provider. The lock file holds no data and keeps its name after release, so separate invocations lock the same file. Listing and pruning jobs skip these empty lock files.
- **The lock.** `lock` holds an operating-system file lock (`flock` on POSIX). An engine process holds it shared from its first write to the store (a file, a record, a job record removed, a work claim, the leftover sweep below) until the process ends, and a run takes it before it locks its folder; reading takes no lock. Pruning (§9) holds it exclusively. A writer that finds it held exclusively waits up to a minute, saying so once on stderr, and then fails ("the cache is being pruned"); a run is then refused before anything of it is written. Where the file system cannot lock, a writer goes on without the lock and says so once; pruning such a store is refused. The lock binds only engines that take it: a process of an engine older than the lock is seen by pruning only through the run folders and work claims it holds (§9), so every engine that writes a store is upgraded before the store is pruned. A stand-in store has a `lock` of its own.
- **Users.** A process that takes the lock of its planning project's store, or of the stand-in store in it, records the project in `projects/<p>`, where `<p>` is the SHA-256 of the project root's canonical path: an empty file, made or touched, whose modification time is the project's last use. It holds no path. The engine that first makes `projects/` in a store already holding a file, record or job also writes `projects/legacy`: whoever wrote the store before is unknown.
- **Leftovers.** A writer that stopped (a killed run) may leave a temporary file behind. A temporary name is never read as a record, and a run removes the temporary files it finds in the store once they are an hour old, since one that is still being written is changed far more often. An engine that keeps scratch space under the store root (work dirs) removes what an invocation that no longer runs left there.

## 7. What a record never holds

- **No secrets:** no keys, authorization headers, cookies, tokens or signed URLs. Requests never carry them, because credentials travel in the transport ([identity.md](identity.md) §9). A job's `handle` holds only what collecting needs, such as the provider's job id. A file a provider returns at a URL is downloaded and stored, and its URL is not kept in `data`.
- **No paths:** no absolute paths, temporary paths or host names. Files are named by digest only.

A record does hold what was asked: a call record keeps its request exactly, prompts included, and a job record its provider's job id. The store and run folders are therefore private working data, shared through an export ([exports.md](exports.md)).

## 8. Run folders

A run keeps one execution record per attempt, each in its own run folder with results linked from the store. The folder is an exact selector for commands that read a run (`inspect`, `project`, `reroll`, `pick`). The store stays the cache. Deleting an attempt folder leaves the cached copies, and a copied attempt folder can be inspected on another machine. `grida-fx runs list` and `grida-fx runs remove` list and remove a project's run folders (§9).

**Where.** `grida-fx run --run <folder>` creates or resumes an attempt in `<folder>`, relative to the current directory. Without `--run`, `--name` or `--resume`, each `run` creates a new run at attempt 1, even when all results come from the cache:

```
<runs>/<workflow id>/<YYYY-MM-DD>-<n>/
```

- `<runs>` is the planning project's `runs` folder from `fx.yaml` (default `runs`), relative to its root.
- `<YYYY-MM-DD>` is the local date when the command starts.
- `<n>` is the smallest integer from 1 for which nothing of that name exists yet. The engine claims the name by making the folder, an operation that fails when the name exists: an invocation that finds it taken meanwhile tries the next `n`, so invocations starting at once never share a new folder. A run refused before it wrote anything removes the folder again.

**Named runs.** `run TARGET --name NAME` creates a new named run. Names match
`^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$`, are case-sensitive, and are unique within
the planning project plus the recorded workflow ID and source (`workflow.file`).
The command atomically claims the folder; a collision is an error, including when
the existing run has identical inputs or is unfinished. There is no overwrite.
Named storage is `<runs>/<workflow id>/named-<source digest>/<NAME>-<name digest>/`,
where each digest is SHA-256 of that source/name string's UTF-8 bytes. The name
digest keeps case-distinct labels distinct on case-insensitive filesystems. This namespace
does not enter any execution or cache identity. A refusal before writing a record
releases a newly claimed empty folder. Naming needs no running service.

`run TARGET --resume NAME` requires an existing named run of that same workflow ID
and source and selects its latest attempt. It plans the current target with the
supplied inputs, routes, takes and builder arguments. The same-plan and same-mode
checks below apply. A missing name
is an error, never a request to create one, and a resume takes the lock of the folder it
found without making it: a folder removed in the meantime is refused, never started afresh.
A name whose folder was claimed but holds no run (an empty claim, §9) is refused with the
advice to remove the claim. `--name`, `--resume` and `--run` are
mutually exclusive. Workflow input flags that overlap CLI options follow `--`, for
example `run greeting --name baseline -- --name Ada`; inputs files remain another
way to supply them. Planning's `--name Ada` still names a workflow input.

`inspect WORKFLOW_ID` selects the newest independently created run, including failures.
`inspect WORKFLOW_ID/NAME` selects a named run. Selectors for a run read its latest
attempt unless an attempt number is specified. Both workflow selectors refuse an
ambiguous ID belonging to several recorded sources. Use an opaque run ID or an
actual run folder to disambiguate. Workflow ordering uses attempt 1's first
`run_started` creation time, falling back to `plan.json` modification time for
legacy records. Rerun and resume preserve that ordering. Creation-time ties use
a deterministic folder order.

**Presentation metadata.** New `run_started` events record `created_at`, a UTC
RFC3339 timestamp with milliseconds, and optionally `name`. Resuming repeats the
attempt's first event's values. Old records use their original plan-file time. Consumers accept
older events without these optional fields. Every new `run_started` also records
`started_at`, the invocation's own start in the same format: the time its `offset_ms`
counts from, so a reader can date any event of that invocation. None of these fields belongs in `plan.json`,
the plan digest, step or call identities, prices, or cache keys. A changed definition
or input creates a different plan within the same logical workflow (recorded ID
and source); FX introduces no workflow revision or version registry.

**Repeating a run.** A `run_started` that `grida-fx run`, `grida-fx resume` or
`grida-fx rerun` writes may record `repeat`. These are the arguments for running
the same workflow again with the same inputs, from which `reroll` and `pick`
print their `next` command. It holds the target, as `workflow` (a workflow id, as given) or
`file` (the workflow file, or a builder's module with its `function`), the `--inputs` and
`--routes` files in the order given (`inputs`, `routes`, left out when none), `max_usd` (the
`--max-usd` amount, when given) and `live` (whether the invocation admitted paid calls). Every
path is POSIX and relative to the planning project's root, each part exactly as the file system
names it once symbolic links are resolved. `cwd` records a working directory below the planning
root when present. Records with defaulted file inputs also carry `defaulted_inputs_digest`, the
SHA-256 of the canonical plain projection of effective root inputs. `--run`,
`--name` and `--resume` choose the folder, and a run of another take is another plan, so it
needs a new one; `--yes-up-to`, `--deliver` and the viewer options belong to the invocation.
A `run_started` records no `repeat` when its record could not repeat the invocation: workflow
input flags, `--arg` or `--recover` were given, a stand-in answered its paid calls, the working
directory, target, inputs file or route table lies outside the planning project or has a path that
is not UTF-8, the target is a builder and the working directory is not the planning project's
root (a builder is called with the working directory), or the SDK's invocation uses a temporary
input mapping.
An older SDK without input lifetime metadata is treated as supplying temporary inputs.
See [SDK run access](sdk.md).

`reroll` and `pick` resolve the recorded paths, `repeat`'s and `plan.json`'s `takes_file`,
against the planning project, the project whose run index (§9) records the run folder: the
nearest folder at or above the run folder whose index records it, else the project found from
the working directory when its index records the folder. A folder no index records (a copied
one) takes its takes file from the project found from the working directory and repeats with
the sentence below. They read the latest `run_started`: with a `repeat`, they print `<command>
run <target> [--inputs <file>]… [--routes <file>]… [--max-usd <amount>] [--live]`, each path
relative to the working directory and written `./<path>` when it would start with `-`, each
word outside `[A-Za-z0-9_./:@%+,-]` (or starting with `=`) in single quotes. `--live` is that
`run_started`'s `live`: a run whose latest invocation was not live, such as one resumed without
`--live`, repeats without it. They print the sentence `run <workflow id> again with the same
inputs and options` instead, never a command that would run something else, when there is no
`repeat` or one they cannot read, when no planning project is known, when the target is a
workflow id, a workflow file other than YAML or a builder and the working directory is in
another project (planning would find the target there), when the target is a builder and the
working directory is not the planning project's root, when a saved `cwd` differs from the working
directory, or when a path is not UTF-8. Like the presentation metadata, `repeat` is not
part of `plan.json`, the plan digest, step or call identities, prices or cache keys.

**Resuming.** Running in a folder that already holds a run continues it. Finished steps come back from the record and the store, and answered calls replay without being billed. A folder whose `plan.json` records a different plan digest ([identity.md](identity.md) §10), or whose `events.jsonl` holds an event with another `plan`, is refused before anything runs, with the advice to choose a new folder; so is a folder of the other mode, a stand-in run resumed without a stand-in or the reverse (*Stand-in runs* below). The engine reads both only once it holds `run.lock`, so no other invocation writes the folder between the check and the run.

`resume RUN` selects an existing attempt by exact folder, run ID or `WORKFLOW_ID/NAME` using the
[run-control selectors](control.md). It uses the latest `run_started.repeat` to
recover the target, original working directory and project-relative input and
route files. It uses the project whose run index records the folder. When defaults
bind files, FX checks the saved digest of the effective input values. A legacy
record without that digest requires explicit reconstruction for defaulted file
inputs. The normal plan and execution-mode checks still apply. Before writing
a new start event, the runner takes
`run.lock` on the existing folder and verifies the latest invocation ID against
the one selected before planning. Missing context, unavailable recorded files,
and stand-in runs require the caller to supply the original execution options
with `run TARGET --resume NAME` or `run TARGET --run FOLDER`. A successful
`resume RUN` writes reusable repeat metadata for its new invocation.

A recorded live execution requires a fresh `--live` for `resume RUN`. Use a
current `--max-usd` or the normal configured ceiling when one is required.
Use `--require-estimates` on resume to require forecast coverage for uncached
paid work, including later expansion. Any later-phase `--yes-up-to` comes from the current command. The resume verb
uses the saved target and files for reconstruction and checks spend through the
same path as `run`.

**Recovery only.** `run TARGET --live --recover` requires `--resume NAME` or `--run FOLDER` for an existing run, with the usual plan and mode checks. It reuses cached work, can execute local steps, and may read existing provider jobs. It cannot send a new managed provider call or submit a new provider job. It keeps the prior invocation's recorded ceiling and needs no new dollar ceiling or forecast. Later phases do not require a budget approval threshold. An uncached call with no job to collect fails. Its invocation has no automatic repeat command.

**Failed call attempts.** A `call_attempt_failed` event associates a sanitized failure reason
and optional `diagnostic` with the step `id`, `capability`, `route`, and `call` key. `attempt`
is the engine's attempt number, and `send` counts adapter send or submit invocations. A
provably unreceived request can reuse its attempt with a new send ordinal. The `outcome` is
`refused`, `not_received`, `failed`, `unsettled` or `unreachable`. `retryable` describes
eligibility for another send. A later retry also needs admission and applicable budget.
`charged_usd`, when present, is the amount FX booked at this failure. For an uncertain
submission, actual provider charge remains unknown. A standalone collect omits `send`.
Events survive successful retries and later invocations. `inspect --json` exposes them in
event order in `run.call_attempt_failures` when any were recorded. The text view also shows
them with their call keys, even when a step succeeded on retry.

A failed SVG generation attempt may include a typed `attempt_preview` file reference.
The engine places the validated PNG in the locked run folder before emitting the event.
The preview is inspectable as a local run artifact. Its attempt settles once, with the
provider's reported charge when available. A completed queued result with only a preview
keeps its terminal task record. Successful outputs and portable exports use their
ordinary result files.

**Call recovery.** A `call_recovery` event identifies the instance `id`, `capability`, `route` and `call` key. Its `status` is `available` for a completed job whose result can be tried again, `legacy` for a retained task whose outcome requires an explicit recovery check, `unavailable` when the retained task cannot deliver a result, or `recovered` after the validated answer is published. The optional `original_charged_usd` identifies the original amount booked in FX. A recovered call's ordinary `call` event reports `cost_usd: 0` for the current invocation. `inspect --json` exposes the historical events in `run.call_recoveries` when recorded.

**Layout.**

```
<run folder>/
  plan.json                       fx-graph-v1        the plan the run started from
  resolved-models.json             fx: routes/v1     discovered routes, when present
  events.jsonl                    fx-run-events-v1   everything that happened, in order
  run.lock                                           locked by the invocation running the folder
  files/<step>/<port><suffix>                        each step's output files
  outputs/<name><suffix>                             the workflow's declared outputs
  values/<digest>                                   captured original input bytes, when available
  attempts/<digest>.png                             validated previews from failed SVG attempts
```

- **`values/<digest>`** contains optional original typed input bytes for recorded
  [value views](values.md), independent of transformed outputs. The first recorded input
  occurrence copies from already-bound local inputs using a regular no-follow handle, verifies size/digest
  and atomically places a read-only copy. It never hardlinks editable source. Missing,
  changed or unreadable input bytes leave unavailable presentation without failing work;
  resume never repairs historical snapshots from current inputs. Newly known input occurrences
  from normal late expansion may capture their bytes, including during resume. Viewers/exporters use
  confined same-handle verification, never a cache or current-source lookup. This placement
  changes no input identity. Legacy records may lack it.
- **`resolved-models.json`**, when present, is an `fx: routes/v1` document of sanitized
  discovered route entries used to prepare the run. It is separate from the graph, carries
  no credential or private connection configuration, and adds no new identity rule. Legacy
  runs need not have it. Recorded model, provider and contract remain authoritative; current
  configuration and the usual plan-digest comparison still govern resume.
- **`plan.json`** is the fx-graph-v1 document that `grida-fx expand` prints, `types` included, with `plan` (the plan digest), `steps` (each declared step by its declaration path, with its declaration `order`), `inputs` and `view_origins` added, and `takes_file`: the POSIX path of the workflow's takes file relative to the planning project's root, which `reroll` and `pick` write to (found as *Repeating a run* says). A stand-in run's also has `"stand_in": true`; no other run's has the member. The first invocation writes it before any step runs, under a temporary name and then renamed (§6). Later invocations compare its `plan` and never rewrite it.
  An inline call records its `inline_workflow` and omits `takes_file`.
  A fresh call also records `fresh_id` ([identity.md](identity.md) §10).
- **`events.jsonl`** is the invocation record. It is authoritative for transitions recorded by the engine during execution. Each line is one fx-run-events-v1 event, written as `canon(event)` and then one line feed (U+000A), oldest first. Each line is written whole and flushed before the run goes on, in one write. A line that cannot be written whole (a full disk can take part of one) MUST NOT stay: the engine cuts the file back to its length before the line, writes nothing more if it cannot, and stops the run, so no line ever follows part of a line. A last line without its line feed is a line an invocation began and never finished (it was killed): readers leave it out, and the next invocation cuts it off, says so, and appends after it. A resumed run appends lines under a new `invocation_id`. Lines are never rewritten or removed otherwise. Every line reads back as JSON ([identity.md](identity.md) §2, nested at most 512 deep): a node fact or mark nested deeper than 509 fails its node ([protocol.md](protocol.md) §5.3), and an encoded list (fx-run-events-v1 `encoded`) nested so deep that its `{"list": …}` levels would pass that is written once as `{"value": <its plain JSON>}`, which reads back as the same list.
- **`awaiting/` and `awaiting.lock`.** [Waiting steps](waiting.md) defines the authoritative request records and their separate response lock. Request state survives invocation exit. A detached response changes the request record when it is accepted. A later invocation records its observation in `events.jsonl`.
- **Waiting for a route.** A paid call takes its route's slot before each send: the route's `concurrency` and `requests_per_minute` ([providers.md](providers.md) §3). A call that cannot take one at once writes `call_waiting` (`id`, `capability`, `route`, and `call`, its key) before it waits, and `call_admitted` with the same members once it has the slot; a call admitted at once writes neither, so a run on unpaced routes records nothing more. A wait that the run's cancellation ends writes no `call_admitted`. A wait is open from its `call_waiting` until the `call_admitted` of the same call, or until the step starts again, makes a new attempt (`node_retry`) or its run a new invocation (`run_started`): a wait those leave behind is no longer the step's. Readers show a started step that has not ended and has an open wait as `waiting` rather than `running` (`inspect`, `project`, the viewer), and time the work a step did from its start less the time it waited. A step whose body makes several calls at once is shown `waiting` while any of them waits, though another may be drawing: the record names only calls that waited.
- **`run.lock`** holds an exclusive operating-system file lock (`flock` on POSIX), taken without waiting, for as long as an invocation runs the folder. A second invocation that cannot take the lock is refused at once ("another invocation is running <folder>"). The lock ends with the process, so a crashed run leaves no stale lock. Rerun attempts use the file's contents to bind a journal reservation to its folder. It stays in place while the folder holds a run; a removal (§9) unlinks it last. An invocation that took the lock then checks that the file it locked is still the folder's `run.lock` (the same device and inode), and is refused otherwise ("<folder> was removed while this invocation started"), since that lock was taken on a folder that is gone.
- **`files/`** gets an instance's output files when it succeeds, whether it ran or came from the cache, before its `node_finished` event is written. Each take of a step has a folder of its own (`<step>` below), so `files/` holds every take's files and `inspect --verify` checks each against its record.
- **`outputs/`** gets the workflow's declared outputs before `run_finished` or `run_paused`. The runner places every output available at that boundary. The terminal event records the output values, including plain values with no corresponding file. When there are files, `output_files` records each placement in write order with its declared output name, run-relative path and digest. This includes files nested inside objects whose plain JSON representation loses the file type.
- `views/` is reserved for views, which are planned and not part of this version.

`inspect --verify` checks each final named file in addition to the step files. When several placements use the same path, the last placement wins and the path counts once. Where the operating system reports the spelling of the opened directory entry, this includes aliases on a case-insensitive volume. Distinct hard links still count individually. For older events without `output_files`, inspection derives the paths from the typed file, list and collection values it can read. It never infers files from plain JSON. Copies delivered outside the run are independent.

**Display scopes and workflow interfaces.** New expanded graphs optionally record
`scopes`, and each instance records `interface_bindings`, separate from flattened
`bindings`. These fields describe authored boundaries; they change no value, read set,
identity, price, cache lookup or execution decision. A scope is one expanded inline
`group` or imported `workflow` occurrence. Its stable display `id` is `scope:` followed
by its instance `path`, `#`, and its enclosing group take numbers joined by `.`; `take`
contains those numbers (possibly empty). Repeat keys remain in `path`. `parent` is its
containing scope's id, or null at the root; `step` is the declaration path. `title` prefers
the authored step title, then an imported workflow's title, then the step name. `source`
is the imported workflow's portable loaded source, or null for a group. Scope ids are
unique; parents form an acyclic forest. `nodes` lists direct leaf instance ids and
`pending` lists direct pending repeat paths. Nested members belong to their direct
scope only. Unexpanded repeats do not acquire hypothetical scopes from shadow pricing.

`ports.inputs` preserves the workflow's input declarations; `ports.outputs` lists its
output alias names. Workflow outputs have no declared node-port type: readers MUST NOT
invent one. Inline groups have empty boundary ports. `input_bindings` records the
observed source of each supplied workflow input; `output_bindings` records observed
sources of its output aliases. Each uses `{source, source_port, source_kind, target_port}`.
For `output` or `fact`, the source is a leaf instance. For `scope_input` or `scope_output`,
it is an explicit scope boundary and its named declared port. `target_port` is the input
or output alias in that scope; in an instance's `interface_bindings` it is its input or
parameter. Node references preserve their actual take; boundary references preserve the
actual selected public alias, including two aliases that wrap the same inner output.
A scope input referenced inside its workflow remains that boundary input even when its
caller supplied a literal. Bindings are display references, not claims of value equality
or passthrough: an expression can compute from several sources. Unread output aliases,
unresolved selection and ambiguous per-item attribution have no fabricated mapping.
All observations are made during existing expression evaluation, never by evaluating
more code or opening source from a viewer.

A run records `scopes_updated {scopes, node_interface_bindings, instances, pending}` when
this display snapshot changes, before events for affected dynamically created nodes, and
after the final expansion. The per-node object maps instance ids to authoritative binding
arrays; empty arrays clear earlier bindings. `instances` lists every instance of the
expansion except absent ones, in expansion order, as `{id, step, take, key}`, so a reader
knows each member and its step before it starts; `pending` lists the expansion's pending
repeats as fx-graph-v1 does. Records written before these two members existed lack them.
The snapshot is complete for the current expansion, not a patch. A reader keeps node execution history independently, applies the latest
snapshot, and can display historical nodes no longer belonging to a current scope at
root. Replays ignore this display-only event. Old records without these fields remain
flat; readers MUST NOT infer imported workflow boundaries or aliases from path strings,
artifact digests or the filesystem. A saved-plan host refuses invalid, cyclic or dangling scope metadata. A run viewer omits
such metadata with a warning, without hiding the underlying execution record.

**Skip explanations.** The display snapshot may also carry a complete
`skip_reasons` map keyed by known instance ID. Each value is a structural
`{code, sources}` descriptor of an engine decision; `node_skipped` may carry the
same descriptor as `skip_reason`. These fields are display evidence, not result
values or scheduling inputs. They change neither membership nor identity, and
replay ignores them. [Recorded skip reasons](skip-reasons.md) defines the codes,
snapshot replacement, invocation/start clearing, reference closure and portable
disclosure. Earlier records remain valid without them.

**Named connection metadata.** New expanded graphs include `types.<uses>.ports`, with
`inputs` and `outputs` mapped to their declared port notation and `params` mapped to
their JSON Schemas ([protocol.md](protocol.md) §4). Each instance also includes
`bindings`: deduplicated evaluated references of
`{source, source_port, target_port, source_kind}`. `source` is the exact upstream
instance id, `source_kind` is `output` or `fact`, and `target_port` names the
destination's `with` entry, either a file input or a parameter. A compound expression
or collection can have several bindings to one entry. File facts keep the original
file output as their source; node facts use `source_kind: fact`.

Bindings describe references evaluated while resolving that entry, rather than a
claim that the entry equals the upstream value. They do not include short-circuited
operands, ordering dependencies, or reads leaked from another step's expansion.
An unresolved choice of repeat key or take has no invented port binding; its ordinary
dependency remains visible. Runtime re-expansion supplies exact bindings when it can.
`node_started` records `ports`, `bindings`, `needs`, and `judges` for the instance,
including instances absent from the initial plan. A reader uses these later fields
in preference to the initial graph, including an explicitly empty binding list.
Failures and blocked skips before dispatch also record the known instance's
declarations and bindings on their terminal event; they do not invent a start event.
For a repeat item derived from one resolved output, the engine can forward that
source into the item's parameters. When several origins make that attribution
ambiguous, it retains ordinary dependencies rather than claiming an exact port wire.

All these fields are display metadata, outside node identities, call keys, and the
plan digest. They do not affect scheduling or values. They are optional when reading
older graphs and events: absence means that named wiring was not recorded, and a
viewer may show ordinary dependency lines without inferring port names from digests
or resolved values.

**Placing a file.** A file in `files/` or `outputs/` is a hard link to the store's copy (§2), or a copy of it where linking fails, for example across file systems. It is placed like a store write (§6): written under a temporary name in its destination folder, then renamed over its final name. The temporary name is `.<16 lowercase hex>.part`, 22 bytes, so it fits wherever the final name fits. A name that already holds the same bytes is left alone, so a resumed run does not place it again. Any other file there is replaced. Placed files share bytes with the store, so nothing may edit them in place. An invocation that holds `run.lock` removes the temporary names an earlier, killed invocation left in the folder.

**Names.**
- `<step>` is the instance's step path, repeat keys included, as one folder name:
  - every character that is not a letter or a digit (Unicode general category L or N), `.`, `_` or `-` becomes `_`;
  - leading and trailing `_` are then removed;
  - an empty result becomes `step`.

  So `entity['ada'].draw` becomes `entity__ada__.draw`. When the instance's take list is not `[1]` (a regenerated step, or one with several takes), `#` and its takes joined by `.` follow: `draw#2`, `entity__ada__.draw#1.3`.
- `<port>` is the output port's name, and `<name>` the declared output's name.
- `<suffix>` is the first suffix that [identity.md](identity.md) §4 lists for the file's kind: `.jpg` for `image/jpeg`, `.json` for `json`. The kind `annotations` takes `.json`. Every other kind, `file` included, takes no suffix. The suffix is not added again when the name already ends with it, compared case-sensitively: a key `hero.png` gives `hero.png`, not `hero.png.png`.

**One file or several.** A value's files are taken in order: a list's items, a keyed collection's items in collection order, and an object's members in order.
- **Step files.** A port that holds exactly one file gives `files/<step>/<port><suffix>`. A port that holds several gives `files/<step>/<port>/<label><suffix>` for each.
- **Outputs.** An output whose value is one file, and not a list or a keyed collection, gives `outputs/<name><suffix>`. Any other output gives `outputs/<name>/<label><suffix>` for each of its files, even when there is only one.
- **Labels.** A file's `<label>` is its key when it has a non-empty one: the key of its item in a keyed collection, whether a node's keyed output or a repeat's instances (the key text, [identity.md](identity.md) §11). Otherwise it is the file's position among the value's files, counted from 0.
- **Keys as paths.** A key is split at `/`. Each segment that is empty, `.` or `..` becomes `_`. Every other segment is converted as `<step>` is. The segments are joined again with `/`. A key with `/` therefore makes folders, and no key leaves `<port>/` or `<name>/`.

- **Length.** Each segment of a placed path (`<step>`, `<port>`, `<name>`, each key segment, the file name with its suffix) holds at most 255 bytes of UTF-8, what file systems take for one name. A longer segment keeps its first bytes (whole characters), followed by `~`, the first 16 lowercase hex characters of the SHA-256 of the whole segment, and, for the file name, the suffix it ended with, 255 bytes in all. `~` never appears in a converted segment, so a cut name is never another segment's whole name.

These names are for reading, and they are not identities. Two step paths or keys can map to one name: `a b` and `a_b`, or two names that differ only in letter case on a case-insensitive file system. Only one of the files then sits at that name. `events.jsonl` names every file by digest.

**JSON in a run folder.** A node's JSON output is a file that the engine writes in the format of [identity.md](identity.md) §5, "Writing JSON". It is stored under its digest, and the run folder links to those bytes. `plan.json` uses the same format. Records use `canon(record)`: the store's records (§3) and each line of `events.jsonl`.

**Nothing private.** `plan.json` and `events.jsonl` follow §7, the same as a record: no secrets, and no absolute or temporary paths. Files are named by digest, and file paths are relative to the project.

**Stand-in runs.** A stand-in run ([protocol.md](protocol.md) §5.7) stores everything in the **stand-in store**, `stand-in/` under the planning project's store root, with the layout of §1 and no `jobs/`. Its run folder is placed and named as any other's.
- **Nothing reaches the store.** The run's input files, call records, step results and output files go to the stand-in store and only there. A stand-in's answer, or a result made from one, never becomes a record of the store, since a step's identity does not depend on how its calls were answered.
- **Nothing comes from the store.** A stand-in run trusts no record of the store, call or result: every lookup of §4 is the stand-in store's. What a stand-in is asked therefore never depends on what earlier paid runs left in the cache, and no paid answer hides a stand-in's checks.
- **Answers are kept.** A stand-in's answers and the results made from them are records of the stand-in store like any other, so a resumed or later stand-in run of the project replays them, whatever its stand-in. Removing `stand-in/` forgets them.
- **Marked.** The run's `plan.json` holds `"stand_in": true`, and each `run_started` event `stand_in: true`. The mode is not part of the plan digest ([identity.md](identity.md) §10): a stand-in run and a run without one have the same digest for the same plan.
- **One mode per folder.** Resuming a folder in the other mode is refused before anything runs: `<folder> holds a stand-in run; resume it with --stand-in, or choose a new folder`, and `<folder> holds a run without a stand-in; resume it without --stand-in, or choose a new folder`. A folder holds a stand-in run when its `plan.json` says `"stand_in": true`.
- **The takes file is not touched.** `reroll` and `pick` refuse a stand-in run: `<folder> holds a stand-in run, and stand-in runs never change the workflow's takes file`. A stand-in run, and every command that reads one, writes nothing outside its run folder and the stand-in store, apart from what `--deliver` copies out, the run's entry in the project's run index (§9) and the record that its project used the store (§6).
- **Read like any run.** `inspect` and `project` read a stand-in run's folder as any other's, and say that it is one. An SDK that reads a run's files by digest reads a stand-in run's from the stand-in store.

### Run references, attempts and invocations

A **run** has a stable, opaque project-local ID, an optional name, a creation time
and a history of attempts. Each independent `run` creates a run at attempt 1,
including when it uses the same workflow and inputs as another run. An existing
record can serve as attempt 1 in its original folder.

A **run attempt** is the execution record in one folder. Its plan, step
occurrences, requests, receipts, outputs and event history belong to that
attempt. The pair `run_id` and `attempt_number` addresses an exact attempt.
An **invocation** is one execution of the runner against an attempt, identified
by its `invocation_id`. A resume starts a new invocation of the same attempt.
Run and attempt identity do not enter plan, step or call digests. Each
attempt can reuse eligible cached computation under [identity.md](identity.md).
New `run_started` records carry `run_id` as 64 lowercase hexadecimal characters
and `attempt_number` as a positive integer. A resume preserves both fields.
For a legacy attempt 1 the engine derives a stable ID from the original
recorded identity. Both fields live in the [run event schema](schemas/fx-run-events-v1.schema.json).
`inspect RUN --json` reports them in `run` for the attempt it resolved.

| Operation | Execution target |
|---|---|
| `inspect RUN` | The latest attempt by number when selected by run ID or name. A bare workflow ID selects the newest independently created run. An exact folder selects one attempt. |
| `inspect RUN --attempt N` | Attempt N of the selected run. |
| `inspect RUN --history --json` | The [run history](schemas/fx-run-history-v1.schema.json). Entries report the attempt number and a folder selector that can be used to target that record exactly. |
| `rerun RUN [--attempt N]` | Starts a new attempt from the selected source. The run ID stays the same. |
| `resume RUN`, `pause RUN`, `cancel RUN`, `respond RUN REQUEST` | Resolve an attempt once and act on it. A folder pins the attempt. A run ID or name selects its latest attempt. A response additionally selects one request, and an invocation guard can pin the observed invocation where supported. |
| `run TARGET --resume NAME` or `--run FOLDER` with an existing record | Resume the latest attempt of the named run or the exact folder. A previously unused explicit folder can start an independent run. |
| Exact local viewer run URL | The exact attempt bound by catalog registration. Browser responses target that record and request. |
| Shared local viewer run URL | Opens the latest attempt of that run. The viewer then stays on the exact attempt until explicitly navigated. |

Mutations that take a run selector refuse a bare workflow ID. Once a mutation
resolves its target, it stays bound to that attempt even if another client
starts a newer attempt or invocation. When automation requires a previously
observed attempt, it retains the exact folder or pins its attempt number on
commands that support `--attempt`. The viewer's history can open an exact
attempt or copy the shared run link.
See [SDK run access](sdk.md), [waiting steps](waiting.md),
[run control](control.md) and [local catalog and URLs](service.md#4-local-catalog-and-urls).

**Full rerun.** Reconstruct the selected source attempt's definition, effective
inputs, bound routes, takes and execution mode from saved context. Verify its
recorded plan and mode before dispatch. Ready `at: plan` instances are
reconstructed from trusted cached results. Missing results refuse the rerun
before executing the instance. FX refuses an active source, missing
context or failed verification and reports the reason. Plan equality checks
the recorded identities, including declared versions for versioned code.
New paid work requires current spending authorization and limits.

A successful rerun allocates the next attempt number in that run's history and
starts execution in a new folder. Earlier attempt records remain independently
addressable. Each waiting step reached by the new attempt opens its own request
and deadline. Retrying a start with the same `--request-id` recovers the
previously accepted attempt in that run's history. The key is 1–128 ASCII letters,
digits, underscores or hyphens. An exact source supplied on retry must match
the source originally selected. Starting a distinct rerun allocates a new number.
The private allocation journal at `.fx/runs/history` serializes allocation under
the project run-index lock and retains allocated numbers and request key digests
across process restarts and attempt removal. FX persists an opaque reservation
marker in the attempt's `run.lock` before publishing the journal entry. A retry
must find the same marker at the allocated folder. FX confirms the start in
the journal after persisting its initial event and before dispatch. An interrupted
confirmation can be recovered from the matching initial event. A repeated start
reports the saved attempt folder and identity without launching it again. A
removed, replaced or damaged accepted record refuses another start with that
key. An unreadable newer attempt makes latest selection fail rather than
selecting an older attempt. The journal is local coordination state.

## 9. Listing and removing runs, and pruning the store

`grida-fx runs list` lists a planning project's runs and `grida-fx runs remove` removes the ones it no longer needs ([guide](../docs/guide/10-cleanup.md)). Both read the project without writing to it until a removal is confirmed.

**Which runs a project holds.** The runs come from three places:
- **The runs tree.** Every folder below the planning project's `runs` folder, at any depth and never through a symbolic link (a symbolic link at the `runs` folder itself is followed). A folder holding a regular `plan.json` that is an fx-graph-v1 document is a run folder, whatever its name. The folders below a run folder are searched too, since a run may sit inside a `--run runs/<id>` folder, except its `files/`, `outputs/` and `views/`.
- **The run index.** Every run folder a run of the project used, inside the runs tree or not (`--run` elsewhere, an SDK's run folder), is recorded in the planning project's run index, `.fx/runs/<sha256 of the recorded path>.json`, which holds `{"folder": <path>}`: the folder's canonical path relative to the project root when it lies inside the project, so that the index survives a moved project, and absolute otherwise. The engine writes the entry once it holds the folder's `run.lock`, before it writes `plan.json` or an event, whether or not the run is viewed; a run whose entry cannot be written is refused. The index is private local state, like `.fx/service` ([service.md](service.md)): it names local paths, has a `.gitignore` of `*`, and is never part of a record. `.fx` may be a symbolic link; `.fx/runs` may not.
- **The catalog.** The run folders the project's service catalog registered ([service.md](service.md) §4), read without opening the catalog, through a linked `.fx` too.

Inside the runs tree the walk is authoritative: a run index or catalog entry of a folder there that is gone names no run, also when the whole tree was deleted. Outside it, such a folder is **missing**. The index thus keeps the runs of a project whose `runs` setting changed.

A run's **placement** is `allocated` at `<runs>/<workflow id>/<YYYY-MM-DD>-<n>` and `named` at `<runs>/<workflow id>/named-<source digest>/<NAME>-<name digest>` (§8), each only when what the run recorded (its workflow, and its name and source) agrees with the place; `explicit` anywhere else in the tree; and `external` outside it.

Besides runs, the project can hold two leftovers. An **empty claim** is a folder at an allocated or named place that holds nothing but `run.lock` and temporary names (§8): a claimed folder, or a run refused or killed before it wrote its plan. A **tombstone**, `.removing-<16 lowercase hex>`, is what a removal that could not finish left (below); one outside the runs tree is recorded in the run index so that it is found.

A `plan.json` of another kind, a folder at a run's place that holds files but no `plan.json` (`no_plan`: it is searched for runs and never removed), a folder of the tree that cannot be read, a symbolic link or special file among the tree's folders, and a run index or catalog entry that cannot be read are reported as skipped, with the reason.

**States.** The list ([schemas/fx-run-list-v1.schema.json](schemas/fx-run-list-v1.schema.json)) gives each run its creation time (the first `run_started`'s, else, for a record older than that field or a run that never started, `plan.json`'s modification time; none for a leftover) and the state `inspect` reads from its log (`planned`, `unfinished`, `paused`, `succeeded`, `cancelled`), with unsuccessful finishes distinguished as `awaiting` for a `run_finished` with blocking `awaiting` request IDs, `incomplete` for other finishes with `ok: false` and `incomplete: true`, and `failed` for other failures. `pausing` requires a recorded `pause_requested` and a verified current invocation owner. Detached responses leave the recorded invocation outcome intact. The leftovers are `empty`, `removing` and `missing`. Check `run.lock` or verify the owner to learn whether a process is running.

**Selecting runs to remove.** `runs remove` takes runs or filters, never both.
- A run is a run folder, an empty claim or a tombstone that the list shows. A run ID or `WORKFLOW_ID/NAME` selects its newest available attempt. An empty named claim can also be selected by name (a name of several sources is ambiguous); or a missing folder that the run index or the catalog still names, which is then only forgotten. Every run named is checked before anything is removed. One that is not a run, a folder that is or holds the project root, its `runs` folder, its store or `.fx`, and a folder that holds other runs fail the command, and nothing is removed.
- Filters (`--workflow ID`, `--state STATE`, `--before DATE`, a local date) select allocated runs only, and say how many named, explicit and external runs they passed over. A name thus exempts a run from filters and from nothing else: nothing is removed unless it is selected and the removal is confirmed. An empty claim less than a minute old is passed over, since a run may be starting in it.
- Without `--yes` nothing is removed: the command says what would be. A removal selects again when it is confirmed, so a filter can match differently then; naming the run folders the preview showed removes exactly those.
- A confirmed removal holds `.fx/runs/lock` exclusively from the moment it reads the project's runs until it is done, waiting for another removal to finish, so no two removals decide against each other's selection.

**Picks.** A run **holds a pick** when the takes file its `plan.json` names records a `result` for a step, and the run's log has a `node_finished` of that step's picked take whose result is that digest (the digest `pick` records: its first output port holding exactly one file). Stand-in runs hold none. The last run holding a pick is not removed: naming it is refused (`holds_pick`) and filters pass it over. Pick again, or keep the run. A run whose takes file exists but cannot be read may hold any pick, and is kept the same way.

**Removing a run.**
1. The remover takes the folder's `run.lock` without waiting, making the file when the folder has none. A lock an invocation holds refuses the run (`active`). It then takes `awaiting.lock` if it exists, to serialize removal with detached responses. The locked file must still be the folder's `run.lock`, and the folder must still hold what was selected (the same workflow, source and creation time, or still only a claim); otherwise the run is refused (`changed`). A run folder or claim that holds anything FX did not write at its top (anything but `plan.json`, `events.jsonl`, `run.lock`, `files/`, `outputs/`, `views/`, `values/`, temporary names, `.DS_Store`, folders holding no file and engine-managed waiting request files with their lock) is refused (`not_removable`): a run pointed at a folder of the user's keeps the user's files.
2. It removes the folder's run index entry, so a run that starts at the folder's place from now on records itself anew.
3. It renames the folder to a tombstone beside it, so the folder's place is free at once. A rename that fails refuses the run and changes nothing (`not_removable`; the index entry is written again). A tombstone that holds a run below its top, or a `run.lock` someone holds there (a run that started inside the folder since it was selected), is renamed back and the run refused (`changed`); when the folder's place was taken meanwhile, the tombstone stays as it is, and nothing in it is removed. A tombstone that is removed is checked the same way first.
4. It removes everything in the tombstone but `run.lock`: `plan.json` and `events.jsonl` first. A waiting response requires the original run path and matching lock. It refuses a tombstone even when those records still exist. Placed files share their bytes with the store, so their permissions are never changed; only folders are made writable where needed.
5. It lets the lock go, removes `run.lock`, then the tombstone.
6. It removes the catalog entries that bind the folder and its recorded identity ([service.md](service.md) §4).

A tombstone that cannot be removed leaves the run `partial`: it is no longer a run, the list shows the tombstone as `removing`, and removing the tombstone finishes the job. An invocation that opened `run.lock` before the rename and locks it after the remover let go finds that the file it locked is no longer its folder's `run.lock`, and is refused (§8); one that starts at the old place after the rename gets a new, empty folder; and `--resume NAME` never makes a removed folder again. The result is [schemas/fx-run-removal-v1.schema.json](schemas/fx-run-removal-v1.schema.json).

**What removing frees.** A run's placed files are links to the store's bytes (§8), so removing a run frees only what no other link holds: its `plan.json` and `events.jsonl`, and files placed as copies. The bytes the store holds stay there until the store is pruned; the result reports both. Removing an allocated folder lets the next run that day take its name. Catalog URLs never retarget, since an entry binds the run's recorded identity.

**Pruning a store.** `grida-fx cache prune` removes from the planning project's store, and from its stand-in store, what no run of the project names. A run that later needs a removed result makes it again, and a removed paid answer is paid for again; the result says what the removed call records cost ([schemas/fx-cache-prune-v1.schema.json](schemas/fx-cache-prune-v1.schema.json)). Without `--yes` nothing is removed.

It is refused, before anything is removed and in the preview too, when:
- `overlap`: the store is, holds or lies inside the runs folder or `.fx/service`, or holds the project root;
- `shared_cache`: `projects/` names a user other than the planning project, `legacy` included, or the store holds anything and has no `projects/`. `--forget-user <p>` drops a user once it no longer uses the store; the refusal names each;
- `job_outstanding`: a job record is `submitting` or `submitted` (§5): collect it by running the workflow again, or forget it once the provider is checked;
- `unreadable_store`: a folder or record of the store, or a job record, cannot be read: what it names would be taken to name nothing;
- the project's runs cannot all be read: a folder of the runs tree that cannot be read, or a symbolic link or special file among its folders (`incomplete_walk`), a `plan.json` of another kind (`foreign_run`), a run's `plan.json`, `events.jsonl` or waiting request records (`unreadable_run`), a run index or catalog entry (`unreadable_entry`), an external run folder that cannot be reached (`unreachable_run`) or that is gone (`missing_run`; `runs remove <folder>` forgets it);
- `legacy_interrupted_run`: an invocation of a run that is not a stand-in run ended with no `run_finished`, `run_cancelled` or `run_paused` after a `budget_reserved` without `call`, so a paid answer it received may be named by no event, and no later invocation of the run succeeded; run it again to finish it, or remove it;
- with `--yes`: `cache_in_use`, when the lock of either store, the `run.lock` of a run folder the project holds, or a work claim is held, and `lock_unsupported`, when the file system cannot lock.

A folder at a run's place that holds files but no `plan.json` refuses nothing: what its `events.jsonl` names stays, in both stores. The `legacy` user also stands for this project's run folders outside its runs folder from before the run index, which pruning cannot see. A confirmed prune holds `.fx/runs/lock` while it reads the runs, so no removal runs meanwhile, and records its project among the store's users.

**What stays.** Every retained run's `plan.json`, `events.jsonl` and frozen reviewed values and choices in its waiting request records name what it needs: file digests, step identities and call keys, each 64 lowercase hexadecimal characters. Removal tombstones are not retained runs. Every such token names what stays: the result record, call record or file of that name, in the run's store (the stand-in store for a stand-in run). So do the tokens of every record that stays and of every job record, until nothing new is named. This includes `recoverable`, `unavailable` and `settled` job records. A file the store holds that is linked from anywhere else (a link count above one, such as a run folder outside the project's knowledge) stays, with every record that names it. Every `budget_reserved` names the key of the call it holds money for (fx-run-events-v1), written before anything is sent, so a paid answer is named even when its `call` event never got written.

**What goes.** Every other result record, call record and file under `results/`, `calls/` and `files/`, records before files, and the leftovers of §6. Nothing else under the store root is touched: not `jobs/`, `projects/`, `lock` or a name that is not a digest. With `--yes` the stores are locked exclusively first, and everything above is checked and counted again under the lock.

Structured adapter failure evidence ([adapters.md](adapters.md) §7) is optional:
`node_failed.diagnostic` is distinct from node facts. An uncertain job may retain
`diagnostic` alongside its `note` only while `submitting`; subsequent
`job_unsettled` errors preserve it. The engine sanitizes evidence before writing
it. Older records omit it. This additive metadata changes no identity formula,
call key, existing job handle or settlement rule.
