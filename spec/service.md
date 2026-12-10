# Local FX service

**Status: ratified and implemented, 2026-10-08; released in 0.2.0; verified offline.**

The local FX service gives one project a stable loopback address, an index of
recorded runs and saved plans, and the embedded browser client. Workflow execution
remains owned by its invoking process. Both the service and independent observers
read the existing [observation contract](observation.md). A local project viewer
can request [run actions](#run-actions), with new execution owned by a separate
engine process.

## 1. Command vocabulary

The installed command is `grida-fx` (or `python -m grida.fx`). `fx` in product
discussion is shorthand, not a newly installed executable alias.

| Command | Responsibility |
|---|---|
| `init [DIRECTORY] [--template NAME] [--json]` | Start a new project from the built-in starter or a named template, or validate an existing `fx.yaml`. |
| `init --list-templates [--json]` | List the templates `init` can start from and identify the starters accepted by `add`. |
| `add NAME [DESTINATION] [--json]` | Install an editable copy of an indexed starter in a new directory. |
| `add OWNER/REPO@REF [DESTINATION] [--workflow NAME] [--github-auth] [--json]` | Install a starter from a pinned GitHub repository. Opt in to GitHub CLI authentication with `--github-auth`. |
| `start [--project DIRECTORY] [--port N] [--background] [--open] [--json]` | Start the local FX service; foreground by default. |
| `status [--project DIRECTORY \| --project-root DIRECTORY] [--json]` | Inspect the selected project's service using an identity/compatibility handshake. |
| `stop [--project DIRECTORY] [--json]` | Stop only the selected service; preserve runs, plans, cache and configuration. |
| `logs [--project DIRECTORY] [--lines N]` | Print a bounded tail of the service's local log. |
| `run TARGET [--open] [--standalone]` | Execute; announce a usable run URL when inspection is available. |
| `plan TARGET [--register \| [--standalone] [--open]]` | Plan without run-phase execution; optionally inspect or register the materialized graph. |
| `inspect RUN [--register \| [--standalone] [--open]]` | Inspect an existing record; optionally register it or open its viewer. |

`view` remains a hidden compatibility command for independent foreground viewing
of source targets, saved plans and saved runs. New onboarding uses the commands
above. Service lifecycle commands start and stop inspection without executing
workflow source or loading provider credentials.
The `--open` flag requests a launch in the default browser. Browser failures
leave the workflow execution result intact. JSON inspection/planning output
conflicts with browser flags that would mix a URL into machine-readable stdout.

## 2. Projects and standalone operation

Existing project discovery is authoritative: the nearest `fx.yaml`, or the
resolved starting directory with documented defaults if there is no project
file. The planning project owns the run catalog, not an imported workflow's home.
`init` is recommended onboarding, not a prerequisite for execution or serving.
Service commands can select their discovery directory with `--project`.
`status --project-root DIRECTORY` instead uses the exact canonical local
folder without consulting its `fx.yaml`, searching ancestors or creating
service state. A valid folder with no service state reports `stopped` and
its own project identity. An unavailable service state reports `unavailable`.
An invalid directory remains a command error.

The owning project's optional `viewer.display` settings define canvas defaults for its
plans and runs ([viewer.md](viewer.md#project-display-settings)). They are read for viewing,
not captured into executable plans. An existing recording therefore adopts current display
settings when opened or refreshed, without a new run. Imported workflow homes do not
override the service project's display choices.

In a directory that is missing, or empty but for `.git` and `.DS_Store`, `init`
starts a project. Without `--template` it writes the **starter** embedded in the
engine, in this order: `fx.yaml`, `README.md`, `AGENTS.md`, `.gitignore`,
`.env.example` and `workflows/icon.yaml`, then every agent skill of the
repository's `skills/` (each folder there holding a `SKILL.md`) under
`.agents/skills/<skill>/`, as `npx skills add gridaco/fx` installs them. The
engine embeds the skills of the commit it was built from. `AGENTS.md` points
agents at the skills and the published `llms.txt`, and asks them to give the
user the live viewer's URL while the service runs. The starter sets no route: its one paid
step plans as refused until the user picks a provider, and its README says how
to install the CLI and connect one. A directory that already holds `fx.yaml` is
validated and left as it is: nothing is written, whatever starter files it lacks,
and `--template` is refused there (exit 2). Any other non-empty directory is
refused (exit 2) and left untouched; a user adds FX to an existing folder by
writing `fx.yaml` themselves. `init` never overwrites a file, installs
dependencies, loads credentials, starts a server or executes a workflow.
Repeating it on an existing valid project configuration is safe. Invalid
existing configuration is reported rather than repaired or overwritten.

`init` asks nothing unless it would start a project, neither `--template` nor
`--json` is given, standard input and output are both terminals, and `CI` is
unset. Then it lists the templates and reads a choice; an empty answer is the
starter. Agents and scripts never see the question.

### 2.1 Templates

A **template** is an editable FX project offered as a starting point. For first-party examples,
the engine embeds the index `examples/templates.json` of the commit it was built
from: each entry has a `name` (`[a-z0-9-]+`, unique, not `starter`), a one-line
`description`, the `provider` its AI steps use (`none`, `codex`, `gg`, or `any`
when the user picks) and its `path`, a folder under `examples/`.
`init --list-templates` lists `starter` first, then the index in order; with
`--json` it prints [an `fx-project-templates-v1` document](schemas/fx-project-templates-v1.schema.json).
Listing reads nothing but the engine. An unknown `--template` is refused before
anything is read or sent, naming the templates.

`--template starter` is the built-in starter. Other indexed templates' files come
from the FX release the engine belongs to:
`https://codeload.github.com/gridaco/fx/tar.gz/v<ENGINE_VERSION>`, the tag's
gzip-compressed tar archive, whose entries lie under one top-level folder. The
template downloads and the bounded read-only model lookups in
[model-selection.md](model-selection.md) §3 are the engine's network exchanges outside a
live run's provider calls. Anonymous template downloads go through the providers'
default transport on its download lane ([adapters.md](adapters.md) §2): no
credential, no cookie, the environment's
proxies, no redirect followed and no retry. Anything but HTTP 200 is refused,
naming the status, as is a body over 64 MiB. With `GRIDA_FX_NETWORK=off` it is
refused before anything is sent.

For development and tests, the hidden option `--template-source SOURCE` replaces
the release archive: a directory (a checkout of the repository, whose
`<path>` is read directly), a `.tar.gz` file, or an `http(s)` URL of one (plain
`http` only to a loopback host). A directory source skips `.git`, `.fx`, `runs`,
`.venv`, `node_modules`, `__pycache__`, `.showcase-inputs` and `.env` wherever
they occur, so that it yields what the archive would.

Only entries under `<top>/<path>/` are read; the rest of the archive is skipped
unread. Within the template, the installer refuses:

- a path that is absolute or holds `..`, or an entry that is a symbolic or hard
  link, a device or a FIFO;
- more than 1000 files, or more than 32 MiB unpacked;
- entries under more than one top-level folder;
- a template folder that is missing from the archive, or holds no `fx.yaml`.

The template is unpacked into a hidden temporary folder. FX checks the gzip
checksum before publication. The starter's
`AGENTS.md`, `.env.example` and `README.md`, and each skill file under
`.agents/skills/`, are added where the template has none. A template's own
`.gitignore` keeps its lines and gains each line of the starter's it lacks;
without one, it gets the starter's. `init` stages inside its target before
moving the files into place. Nothing from a template is executed.

**Installing with `add`.** An index entry with a `starter` declaration is
available to `add`. It names a YAML `workflow_entry`, optionally a bundled
`inputs_file`, any `required_inputs` paths checked for presence, and human-readable
`prerequisites` for using the starter. Paths are relative to the new project.
`init --list-templates --json` exposes `workflow_entry`, `inputs_file` when
declared, and `prerequisites` on eligible entries. The built-in starter remains
available through `init`.

`add` defaults to `./NAME` for an indexed example and `./REPO` for a GitHub source.
A supplied destination is the exact new project
directory, relative to the working directory or absolute. Its parent must already
be a directory. An existing directory, file, or link at the destination is an error (exit 2).
The parent may contain an FX project. The installed copy owns its own `fx.yaml`
and project settings. `add` never merges into the parent.

`add` shares the release source, network rules, extraction limits, agent files,
and hidden test source with `init`. It downloads the archive before staging the
source beside the destination. For a checkout source, the destination must be
outside the selected example folder. FX validates the staged `fx.yaml` against the
final project root, including workflow search links that will resolve once the
project exists there. It validates the declared YAML workflow entry and verifies
the bundled preset file when one is declared. Missing declared user-supplied inputs
are reported on success. Prerequisites are declarations. The installer does not
probe them, launch code, install dependencies, load provider credentials, or consult
providers. It publishes the finished directory with one exclusive rename. If
two installs target the same path, at most one publishes and the other fails.
If FX accepts an interrupt before publication, it stops staging, removes the
temporary directory, and exits 130. A second Ctrl-C while staging is being
cancelled can force exit with a warning that staging may remain. Publication
completes once it starts.
Template inputs in the source tree are copied as files. Canonical runs and
downloads of separately hosted input or output files are outside this operation.

**GitHub templates.** `add OWNER/REPO@REF` downloads the repository snapshot
anonymously from `codeload.github.com` by default. `REF` is required. A complete
40-hex-digit commit SHA selects that revision. Other supported refs select tags through
`refs/tags/` and never fall back to a branch. Tags can be moved by repository
owners. Use a full commit SHA to pin immutable source. The default download uses
the same credential-free download and staging rules as an FX release. The hidden
`--template-source` override can supply a fixture with the same archive layout.

`--github-auth` opts in to fetching the same snapshot with the GitHub CLI (`gh`)
and its existing authentication for `github.com`. The flag applies only to
`OWNER/REPO@REF` and conflicts with the hidden `--template-source` override.
The default download never invokes `gh`, even if an anonymous request fails.
An occupied destination or `GRIDA_FX_NETWORK=off` stops the install before FX
starts `gh`. The authenticated download runs without prompts and is limited to
64 MiB and 300 seconds. An accepted interrupt stops the download and exits 130.
FX passes the gzip-compressed tar archive through the same extractor, validation,
and publication as the default download. The fetch uses a snapshot without
cloning or downloading submodules.
FX leaves credential handling to `gh` and omits tokens and signed download URLs
from command output and the install receipt. On failure, FX exits 2 and gives
guidance for an unavailable GitHub CLI, missing authentication, or an inaccessible
repository or ref.

Owner names have 1–39 ASCII letters, digits, or hyphens, beginning and ending
with a letter or digit. Repository names have 1–100 ASCII letters, digits,
dots, underscores, or hyphens, excluding `.` and `..`. Tag names have 1–255
ASCII letters, digits, dots, underscores, hyphens, plus signs, or slashes.
Each slash-separated segment must be nonempty, must start with a character
other than a dot, and must not end with `.lock`. The tag cannot end in a dot
or contain `..`.

FX copies the repository tree as one project, with `fx.yaml` at the root.
It omits `.git`, `.fx`, `runs`, `.venv`, `node_modules`, `__pycache__`,
`.showcase-inputs`, and `.env` or `.env.*` other than `.env.example`, at any
depth, matching those names case-insensitively. It refuses links, special
entries, nonportable paths, and directory spellings that differ only in case.
The decoded archive scan is capped at 64 MiB,
including skipped files and tar metadata. The copied source tree has the same
1,000-file and 32 MiB limits as an indexed template. It may have at most 1,000 directories
including implied parents, with no path deeper than 64 components below the
archive root. Archive paths have a limit of 4,096 UTF-8 bytes and 255 bytes per
component.

The project can declare one starter in an optional root `fx-template.json`,
using the same object fields as an indexed `starter`. Specify `workflow_entry`
as a project-relative YAML path. Optional `inputs_file`, `required_inputs`, and
`prerequisites` describe the selected starter. FX refuses malformed declarations.

Without a declaration FX scans immediate `.yaml` and `.yml` files in `workflows/`
and `fx/` for `fx: workflow/v1`. It chooses a sole candidate automatically.
With several candidates, use `--workflow NAME` to select an exact, unique file
stem, without its extension. An explicit selector can choose a discovered entry
even when a declaration exists. The declared entry can also be selected by its
stem. Declared inputs and prerequisites apply only to that entry. Missing or
ambiguous selections are refused before publication.

With an explicit project, ordinary `run` registers the initialized record and
uses a compatible running service if present. It does not implicitly start a
background process. If the service is absent, execution still proceeds; `--open`
reports how to start the service. `plan --open` and `inspect --open` also require
the selected project's service and do not start it implicitly.

`plan TARGET --register` saves the fully materialized, immutable plan in the
resolved planning project's catalog. Registration needs no listener or readiness
probe and starts no service or browser. With `--json`, stdout is a single
[`fx-plan-registration-v1`](schemas/fx-plan-registration-v1.schema.json) receipt
with `reference`, `route`, and `plan_ok`. The reference is the viewer's portable
`service_entry` for this plan. The root-relative route remains usable after the
service restarts on a different port. A caller can join it to the verified URL
from `status --json` or `start --background --json` for the matching `project_id`.
`plan_ok` reports whether the saved plan has planning problems. A materialized
plan with problems still registers for inspection. The normal `--check`,
`--require-estimates`, and `--expect-cached` exit conditions still apply. A
fatal planning or registration error exits 2 without a receipt. `--register`
conflicts with `--open` and `--standalone`. Ordinary `plan --json` still
returns the graph and writes no catalog entry.

`inspect RUN --register` registers the record selected by the normal inspect
rules (folder, named run, or a workflow's newest run) in the current project's
catalog. It reads recorded data and starts no service, browser, or workflow.
Both registration commands print a `registered` line with the relative route
after their text summary. With `--json`, inspect instead prints one
[`fx-run-registration-v1`](schemas/fx-run-registration-v1.schema.json) receipt
with the selected run's `service_entry` reference and `route`. Re-registering
the same record preserves its reference and route. A missing, invalid, or
ambiguous record, or a run replaced during inspection, returns exit 2 without
a receipt. With `--verify`, the receipt
includes the usual `verification` object and exits 1 if any placed file differs.
`inspect --register` conflicts with `--open`, `--standalone`, and `--control`.
Ordinary `inspect --json` prints the run summary without registration.

`--standalone` explicitly selects the independent foreground inspection model,
including inside a project. It changes serving lifetime, not workflow resolution,
routes, budgets, cache identity or cache reuse. A projectless `run` retains this
independent model by default. A projectless `plan --open` or `inspect --open`
serves its selected data independently. Ordinary planning/inspection without
browser or standalone flags does not host a server.

For standalone execution, the server uses an available port and ends with the
invocation. Standalone saved-run/plan viewing remains foreground until interrupted.
The compatibility `--no-view` flag skips run viewer integration and conflicts
with `--open`; SDK run methods continue to use it. It does not suppress records.

## 3. Service lifetime and readiness

The foreground process owns the service. `start --background` launches the same
native executable independently, directs its output to a private log, and returns
only after a bounded readiness handshake. A matching already-running background
start is idempotent. Parallel starts are serialized by a lifetime-held OS file
lock; a PID file alone is not proof of ownership or liveness.

Readiness means the server is bound, its local identity and protocol are checked,
and the reported URL is usable. Output describes the actual project, service
instance and address. Failure to bind, incompatible existing service or readiness
timeout is an explicit startup failure. An explicit occupied port is never
silently replaced with a random one, and another project's service is never reused.

A failure to bind names the port and the next step: an occupied port reads
`port N is in use; choose another with --port N`, and a port the user may not
bind reads `port N is not permitted for this user; choose another with --port N`.
A background start whose service exits before readiness reports that service's
cause in one line, `FX service could not start: CAUSE`. Each attempt chooses a
tag, 16 random lowercase hex characters, and passes it in the service's
environment (`GRIDA_FX_SERVICE_ATTEMPT`); a service started with a tag writes its
error line as `<command>: attempt <tag>: CAUSE`. The cause is the last error line
carrying this attempt's tag that the service wrote to the private log after the
attempt began; lines an earlier attempt left, and a concurrent attempt's, are never
reported as this attempt's cause. The tag names nothing private. A service that
exits without such a line, or a readiness timeout, says so and points to `logs`.
With `--json`, a failed background start still prints a `stopped` status
document whose `cause` member carries the same cause, and the command exits 2. Whether another project's FX service holds the port is not
reported: no machine-wide registry names it.

The default port is 8787 on `127.0.0.1`. `--port` selects an exact nonzero port;
its successful selection is retained in private local service state across stops.
The OS does not reserve a stopped service's port. A second project may choose a
different port explicitly. Only one instance may own a given project's service.

`stop` uses authenticated local control, not an unchecked PID signal. It is
idempotent for a stopped service and waits at most ten seconds for shutdown.
The server allows two seconds for active HTTP responses to drain, then closes
remaining connections; local runtime cleanup is also bounded. Stopping
the service never cancels workflow processes. The service neither schedules nor
resumes a workflow after a crash. Clients may reconnect and replay recorded events.

The [run-control contract](control.md) defines the separate, runner-owned cancellation
interface. Its private discovery works without this
service; neither service shutdown nor a browser read is a cancellation request.

Background means detached from the invoking command and terminal. Automatic crash
restart, login/boot activation, system-level installation, cross-user access and
machine-wide project aggregation are not part of this first contract. Native OS
supervision can later wrap the same foreground server without changing run events.

## 4. Local catalog and URLs

Private service state lives under the selected project at `.fx/service/`, outside
portable run records. It includes service ownership/readiness information, saved
port preferences, a catalog, saved materialized plans and diagnostic logs. Log reads are bounded to
1 MiB; retained lifecycle logs over that size are reset on the next background start.
Directories and files use private user permissions on Unix. Symlink escapes from
this directory are refused. Absolute source paths and the control credential are
local implementation data; they never enter portable run/plan/event documents,
browser catalog responses, URLs or public logs.

Each catalog entry has an opaque local ID and one of these routes:

```text
/                                    project index
/p/PROJECT_ID/runs/ENTRY_ID/           exact recorded run attempt
/p/PROJECT_ID/plans/PLAN_ID/           materialized plan
```

Project identity distinguishes canonical local project roots. Moving a project
changes its local identity; this is not a portable project identity scheme.
A run entry binds a canonical run folder and its initial recorded identity, so
resuming the same record preserves its URL while replacing it is not mistaken for
the earlier run. An invocation ID alone or plan digest alone is not a run ID.
This URL addresses one exact [run attempt](store.md#run-references-attempts-and-invocations).
The same plan may have several runs. Saved plans are immutable materializations;
the service never imports workflow code to refresh them.

A run also has a shareable latest-attempt selector at `/p/PROJECT_ID/run/RUN_ID/`,
where `RUN_ID` is the recorded run ID shared by its numbered attempts. It
temporarily redirects to the exact URL of the latest retained attempt, including
if that attempt failed. The redirect is not cached. Opening the link again
resolves the latest attempt again. The opened page and its scoped APIs stay on
the resolved attempt. `run` and `rerun` announce the shared link when the local
service advertises `run_history: true` in its private status handshake. On older
services they announce the exact URL. `inspect --register` and `inspect --open`
continue to target the exact attempt selected for inspection.

The catalog supports default project runs and explicitly registered `--run`
locations. Discovery is bounded to the configured run storage, not a scan of a
project's source tree or the machine. Registration is through local CLI filesystem
operations; web requests cannot register arbitrary paths. Missing or changed
records are surfaced without silently pointing an old URL at different data.
[Launcher-hosted runs](host.md#3-recovery-and-delivery) remain outside project
discovery, entries and history. View them through their scoped standalone URL
with the original attachment.
New registrations retain the verified run ID and attempt number so a damaged
latest record can still block the stable selector. History keeps other verified
exact links when an attempt cannot be opened.
`grida-fx runs remove` ([store.md](store.md) §9) is the one local operation that
deletes run entries: once it has removed a run folder it deletes the entries binding
that folder and its recorded identity, and their URLs are then not found. A folder
removed any other way stays listed as unavailable. Other tools read the catalog's
run entries without opening it, so reading never creates or registers anything.

The catalog persists independently of server uptime. Registered runs remain
discoverable if they finish while the service is stopped. A restarted service
rebuilds presentation from retained records; it does not store another execution
state machine. Recorded `running` state is not evidence of process liveness.

## 5. HTTP boundary

The existing loopback host, Origin and fetch-site checks apply to all routes.
`GET /api/view` and `GET /api/catalog` at the service root return a
`fx-service-index-v1` document with `project_id`, `title`, and `entries`. Each entry
contains `id`, `kind` (`run` or `plan`), `title`, a relative `url`, and display state.
Neither filesystem locations nor the service's control credential are exposed.

New entries also expose `workflow: {id, source}`, `created_at` (UTC RFC3339), and
an optional run `name`. `source` is the exact portable `workflow.file` recorded in
the graph, including a builder selector when present; it is not a private absolute
path. Unsafe or missing source metadata is omitted, not guessed from a title.
Run creation time/name come from the first `run_started`; legacy run times use the
unchanged plan file's modification time. A saved plan's creation time is its first
catalog registration; registering it again or restarting preserves that time.
Unavailable records retain recorded presentation metadata where available.
These fields affect neither execution/cache identities nor scoped run URLs.
Readers accept older entries lacking this optional metadata.

The index groups by project identity plus recorded workflow ID and source. It does
not group by title or plan digest: changed inputs/definitions at one source stay in
one workflow, while different sources with the same ID remain distinguishable.
Verified run entries can also carry the pair `run_id` and `attempt_number`.
The dashboard shows the highest available attempt number for each run ID and
uses the original run creation time to order independent runs. Older entries
without the new fields remain readable. Entries without sufficient workflow
metadata remain separate. The main workflow row opens the newest-created run,
including failures, or a saved plan when no run exists. Expandable workflow history
includes names, creation times and states, with saved
plans in the same group. Older recorded running/unfinished runs remain visible
without opening history; recorded state still does not prove process liveness.
Resuming never promotes an old run as a new one.

A verified draining owner after `pause_requested` displays as `pausing`. A
recorded `run_paused` displays as `paused`, even with open external requests.
Both stay visible outside collapsed history. The run's review controls continue
to show pending requests and their original deadlines.

For unfinished runs, the catalog displays `awaiting` while a locally recorded
workflow request is pending. Once all recorded requests are answered or expired,
it displays `unfinished` until an invocation records a new outcome. This
read-only projection uses the same deadlines as request inspection.

Under a selected entry route, `/api/view`, `/api/snapshot`, `/api/events`, and
`/api/artifacts/DIGEST` retain their existing contracts and validation. Plans have
no run observation or artifact bytes. Artifact URLs are confined to the selected
entry. A wrong project or entry ID returns an error, never the current project's
unrelated run. Browser readers use explicit scoped API bases and reject URLs
outside that scope. The standalone root API remains supported.

`GET /api/history` under an exact project run entry returns
[`fx-viewer-run-history-v1`](schemas/fx-viewer-run-history-v1.schema.json)
with `run_id`, `latest_url`, `latest_available`, `selected_attempt`, and
`attempts` in descending attempt number order. The selector refuses to
redirect if the latest attempt is known but damaged. In that case the history
reports `latest_available: false` and readable exact links remain available.
Each row has
`attempt_number`, `url` (the exact attempt link), and recorded display `state`.
The service resolves these from the project's run records. Plans, standalone
viewers, and portable exports do not have this endpoint. No paths or private
coordination data appear in the document.

For a live run, `GET /api/requests` lists external requests and their recorded state.
The bundled viewer can submit a JSON answer to `POST /api/requests/ID/respond` under
the same run. A write requires the exact loopback Host and matching browser Origin,
a JSON content type and the explicit `X-FX-Action: respond` header. The engine verifies
the exact run, request, schema and deadline. Private service-control credentials stay
inside the service. The authority is local-machine access, with no reviewer sign-in.
Project roots, plan pages and portable exports have no answer endpoint.
See [waiting steps](waiting.md) for the resolution and resume contract.

### Run actions

An exact local project run entry serves
`GET /api/control`, an engine-backed
[`fx-viewer-run-control-v1`](schemas/fx-viewer-run-control-v1.schema.json)
document with the selected `attempt_number`, sampled `invocation_id` and
availability for `pause`, `resume`, `rerun` and `cancel`. This sample helps
the viewer present actions. The engine checks eligibility again at dispatch.
These endpoints belong to the local project service's exact run pages.

`POST /api/control/ACTION` takes a JSON object with the sampled `invocation_id`
and, for Resume and Rerun, a caller-generated `request_id`. The browser must
send the exact loopback Host and matching Origin, a JSON content type and
`X-FX-Action: ACTION`. No browser sign-in or credential setup is needed.

Pause and Cancel use the runner-owned [control protocol](control.md), binding
the request to the sampled invocation. The recorded state distinguishes
acceptance, drain or cancellation, and the resulting outcome. Resume continues
the selected paused attempt. Rerun starts a fresh attempt from the selected
record. The service launches a separate engine process and confirms acceptance
only after the invocation's durable start. The process continues if the
browser disconnects or the service stops. It waits for the selected attempt's
workflow requests so submitting an answer can continue the invocation.
Viewer starts use the offline engine mode and current project declarations to
withhold provider environment variables. Project dotenv loading is disabled.
Rerun uses the engine's request ID to recover a previously accepted start.
Resume guards the sampled invocation
so a retried request cannot start its successor.

Replies use
[`fx-viewer-run-action-v1`](schemas/fx-viewer-run-action-v1.schema.json).
An accepted start includes the exact attempt URL. After accepting Rerun, the
viewer tab that submitted it navigates to that URL. Other exact attempt pages
stay on their selected attempt. A refusal gives a safe
reason and can include a CLI continuation command. A lost acknowledgment
may produce `unknown`. Keep the original invocation and request ID for a
retry. A start requiring fresh live authorization or missing saved context
continues through the CLI with the usual engine checks. Browser replies omit
local execution paths, private coordination data and credentials.

The bundled viewer uses an optional `X-FX-Run-Active: 1` response header for
tab activity. An unfinished snapshot can carry it after a read-only owner
handshake for the recorded invocation. An empty event batch can carry it when
the caller supplies the observed `plan` digest and `invocation_id` and the same
check succeeds. The signal is sampled independently of the event cursor and
contains no private control data.
For a live run page, open requests from `GET /api/requests` take precedence over
this activity signal in the tab's icon and title. The request count reflects
answers and elapsed deadlines even while a run is parked.

`GET /api/viewer_config` under the selected entry returns the owning project's current
resolved display settings ([viewer.md](viewer.md#project-display-settings)), with
`Cache-Control: no-store`. It contains no paths, credentials or other project fields.
Standalone inspection serves the same response for its explicitly selected project context.

`GET /api/files` under the selected entry returns the portable recorded file
inventory defined by [files.md](files.md), with `Cache-Control: no-store`.
Standalone inspection serves the same inventory. It contains scoped artifact
URLs and safe source references, never source-code bytes or absolute local paths;
filesystem resolution is a separate native-caller operation.

A scoped `GET /api/layout` returns
the selected run's or plan's canvas layout report ([layout.md](layout.md) §6.11) with
`Cache-Control: no-store` and no `ETag`, since the report changes as a run records more
while the layout file stays the same. The standalone root serves the same report at
`/api/layout`, and a run's `/api/snapshot` carries the report of its prefix as `layout`.
The report carries automatic cells only. With the layout file ([layout.md](layout.md) §6, not
implemented), the service derives the file's location from the recorded `takes_file` alone; a request never names a path. A `takes_file` that is not a plain
relative path inside the project, or a location reached through a symbolic link that
leaves it, is not read: the report says so with a diagnostic and carries automatic
cells. Reading the report executes nothing and changes no record.

The service identity endpoint, `GET /api/service`, and shutdown endpoint,
`POST /api/service/stop`, require the private local Bearer control credential.
Successful identity responses name `fx-service-status-v1`, `protocol_version: 1`,
`state: running`, `project_id`, `instance_id`, `pid`, and the actual `url`.
CLI discovery verifies the expected instance, project and protocol before reuse.
Tokens are not passed on command lines or shown to browsers. This control boundary
does not authorize execution, credential access or arbitrary filesystem reads.

The wire and CLI result schemas are [catalog](schemas/fx-service-index-v1.schema.json),
[status](schemas/fx-service-status-v1.schema.json),
[initialization](schemas/fx-project-init-v1.schema.json),
[templates](schemas/fx-project-templates-v1.schema.json), and
[shutdown acknowledgment](schemas/fx-service-stop-v1.schema.json).
`status --json` always returns a status document for an accessible project:
`running` exits 0; `stopped`, `unavailable`, and `incompatible` exit 1. Invalid
configuration or unreadable local state remains a command error (exit 2).
A stopped status has null `instance_id`, `pid`, and `url`. Failed handshakes also
leave those fields null instead of presenting unverified service data.
Only a failed `start --background --json` adds `cause`, a one-line sentence (§3);
readers ignore members they do not know.
`init --json` lists every file it wrote in `files_created`, relative and `/`-separated, and
names the template it started from (`template`: its `name` and `source`, `built_in`,
`release` or `local`), or `null` when it started nothing. It includes the local absolute
`project_root`; this is local command output rather than a portable workflow
record. `add --json` uses the same result kind on success, with `created: true`,
the installed `template`, and the extra members `workflow_entry`, `inputs_file`
when declared, `missing_inputs` and `prerequisites`. File paths other than
`project_root` are project-relative and `/`-separated. `missing_inputs` and
`prerequisites` are arrays and may be empty. A GitHub install reports
`template.source: github` and the supplied `OWNER/REPO@REF` in `template.name`.
`stop --json` returns the final status document,
whereas its private HTTP endpoint acknowledges `stopping` before shutdown completes.

## 6. Verification and delivery

The acceptance harness uses only synthetic images and bounded local waits.
[`service.rs`](../crates/grida-fx/tests/service.rs),
[`service_run.rs`](../crates/grida-fx/tests/service_run.rs), and
[backend tests](../crates/grida-fx-viewer/src/service/tests.rs) exercise init preservation; foreground/background readiness; parallel/idempotent
startup; port conflicts; authenticated and project-scoped status/stop; multiple
runs and a plan; scoped artifact bytes; completion after CLI exit; service restart
with stable URLs; execution while the service is absent/stopped; standalone
execution; and SDK capture compatibility. No paid provider, Docker, remote worker
or real browser opener is required in automated tests.

An actual browser check must additionally demonstrate multiple run navigation,
live step changes and completed-run inspection after the producing command exits.
