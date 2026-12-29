# Viewing workflows and runs

The local FX service keeps a project's plans and recorded runs available at one
loopback address. The canvas shows the graph defined in the workflow file.
On a live run, **Review** opens a pending input for submission.
The service needs FX 0.2 or later; `grida fx --version` names yours.

## Start the project service

From your project directory:

```sh
grida fx init
grida fx start --background --open
grida fx status --json
```

`init` checks an existing `fx.yaml`, or starts a new project in an empty folder
([Getting started](01-getting-started.md#a-project)). The dashboard is
at `http://127.0.0.1:8787/` by default, with one row per recorded workflow.
Use `start --port N` to choose another exact port; an occupied port is an error,
not a reason to silently pick a random port. FX remembers a successful selection.
`status --json` reports the actual address and project/service identity.

When the service cannot start, `start` says why in one line. Another project's
service often holds the default port, and `start --background` then prints:

```text
grida fx: FX service could not start: port 8787 is in use; choose another with --port N
```

With `--json`, a failed background start also prints the `stopped` status with
that sentence as `cause`. `grida fx logs` keeps the earlier attempts' lines.

Omit `--background` to keep the service in your terminal. Background startup
returns only after readiness and reuses a compatible service for the same project.
It survives the launching command and terminal, but does not install automatic
crash restart or login/boot activation. No Docker or frontend server is needed.

```sh
grida fx logs --lines 50
grida fx stop
```

`stop` closes the selected project's service without deleting records or stopping
workflow processes. Restarting it restores access to retained run URLs. Closing a
browser tab has no effect on service or execution. Service commands accept
`--project DIRECTORY` when you are outside the project.

## Answer a waiting step

An exact run page lets you **answer a waiting step**. An amber outline and tinted
header mark the step awaiting an answer. Pending requests with a deadline show a
countdown on the card and in the review panel. Open-ended requests show
**Awaiting answer**. Click **Review** to see the optional question and artifacts in the
right-hand panel. A promptless request uses the step title or ID. A scalar enum
offers a picker, and an image candidate can include a preview. Fill in the answer, then click
**Submit answer**.

The run header and project home also show **Awaiting answer** while the
unfinished run has a pending request. The home status updates automatically.

If someone has already answered through the CLI, an SDK, or another tab, the
panel shows the recorded selection or answer fields and the submission channel. Invalid input keeps the request
open. A run started with `--wait-for-answers` can continue as soon as FX records
the answer. If the invocation has exited, resume the same run to continue.
After the runner resolves the step, the canvas card shows the review outcome
alongside its execution status, such as **Selected** or **Expired**. Use
**View answer** on an answered step to revisit its receipt.
Portable exports are read-only. See the [waiting-step contract](../../spec/waiting.md).
The [dogfood workflow](../../fixtures/waiting/README.md) shows concurrent reviews,
repeated instances, follow-up questions and both timeout policies in one local run.

## Register a plan or saved run

When installed help lists `--register`, use it to get the exact project viewer
route without starting a service or opening a browser:

```sh
grida fx plan workflows/gallery.yaml --inputs inputs.yaml --register
grida fx inspect runs/example --register
```

Add `--json` for a receipt with the catalog reference and relative route. Check
the exact project with `grida fx status --project-root DIRECTORY --json`. Resolve
the route against the verified URL for the matching project ID. The route stays
valid across service restarts while the saved plan or run is retained, even if
the service address changes. Add `--verify` to saved-run registration to check
the recorded files. The JSON receipt includes the verification result, and the
command exits with status 1 if verification reports a problem.

## Configure canvas display

Set project-wide display defaults in `fx.yaml`:

```yaml
fx: project/v1
viewer:
  display:
    workflow_inputs: false
    workflow_outputs: true
    notes: false
```

`workflow_inputs` controls the grouped **Inputs** boundary, `workflow_outputs` the
grouped **Outputs** boundary, and `notes` the authored note cards, including notes inside
groups. Each setting is optional and defaults to `true`. Hidden content takes no canvas
space. Individual step sockets, effective settings, media previews and hover inspection
keep their behavior.

Open or refresh the viewer after editing `fx.yaml`; an already running project service
uses the current settings too. Existing plans and runs adopt these display defaults
without a rerun. Imported workflows use the viewing project's defaults when you navigate
into them. `grida fx doctor` reports the effective settings and their source. Unknown
names and non-boolean values are configuration errors.

These settings control ordinary canvas visibility. Recorded content is preserved, and
explicit note/value reveal can temporarily show one selected item. Export disclosure
remains separate: hiding a note does not remove its included text from a shared recording.
An export freezes the publishing project's display defaults for its portable viewer;
older exports without display settings show all three categories.

## Read workflow notes

A workflow can carry Markdown or literal-text notes beside its steps. Cards grow to show
ordinary notes in full, and short notes stay compact. Unusually long documents use an explicit
collapsed card so one file does not overwhelm the canvas. Selecting any note opens its full
text in the existing details panel. Notes have no sockets, execution status or price. Notes
follow their owning workflow or group scope, including imported workflows.

Notes are captured documentation. Viewing a saved run does not reread the current Markdown
file, and resume keeps the original snapshot. A fresh plan captures edits. In an embedding
application that handles external files, a file-backed note offers its current source
through the existing source-file action. The editable source can differ from captured
text. Shared recordings with values withheld identify the note content as withheld.

See [note authoring](02-workflow-file.md#notes-for-people-reading-the-canvas).

## Read workflow values

Current source shows effective workflow inputs and outputs on the canvas, with compact
unconnected settings inside step cards. Values use flat data sheets with a lavender
label header and a monospaced binding name. Authors keep
ordinary `inputs`, `tables`, `let`, `with` and `outputs`; no extra preview step is needed.
The displayed workflow's input cards are grouped in an **Inputs** frame and its declared
result cards in an **Outputs** frame. The same grouping applies inside an opened imported
workflow. Boundary connections appear when you hover, keyboard-focus or select an
individual value or connected step. Selection keeps those connections visible. Processing
connections remain visible. Tables and named expressions do not add standalone cards to
the overview; their effective values are available at consuming ports.
Defaults declared in custom Python/TypeScript node schemas are available during planning,
just like built-in defaults. A fallback hidden in the node body remains unknown.

At 75% zoom or above, hover a socket dot or its label to read its recorded value in an
anchored popover. Below 75%, hover adds neither a popover nor a port-row tint. Click/tap
or keyboard focus works at any zoom, with active preview feedback. Click or tap to pin
it; Escape or a press outside closes it. Only that port's
connections are highlighted. Connected fields use this preview rather than repeating
their values inside the card; unconnected settings keep compact summaries. The preview
does not move or resize the graph and closes when you pan, zoom or navigate. Recorded
images show a thumbnail or compact image collection when their verified files are
available; pin the image preview to use fullscreen. Other media show metadata here;
use their existing cards or details for media inspection. A plan's outputs
may still be pending. A parameter description appears when its recorded schema includes
one; it is shown as plain text. Missing descriptions are not reconstructed from current
source. Images load through existing recorded artifact URLs. Opening a preview never
evaluates expressions, generates content or discovers provider data.

Prompts and structured values use bounded summaries; select a value for full details.
Typed files reuse image/video/3D previews, fullscreen and file actions when recorded bytes
are available. File-shaped JSON stays JSON. Pending, absent, unavailable and withheld are
different conditions; known null is an actual value. Older recordings may lack provenance
or effective-input defaults and are not reconstructed from current source.

Named expressions are lazy and may differ by repeated item or take. Their recorded
occurrences remain distinct and available for explicit source inspection. Source connections
show engine-recorded relationships, not extra execution dependencies. Nothing runs or spends merely to display
a value. Actual input/constant edits keep their normal identity effects.

## Use the canvas

The canvas fills the window. A bar in its corner names the workflow and shows the
run's state and spend, or a plan's estimate, and the path back from an imported
workflow. Scroll with two fingers or drag the background to pan. Pinch to zoom
around the pointer, or fit the graph to the window. Ctrl+wheel also zooms; ordinary
wheel scrolling pans. Nodes and connections cannot be edited. Cards take keyboard
focus, so Tab and Enter select without a pointer. The list button in the bottom-left
corner opens the steps as a list; choosing one selects its card and moves the camera
to it. A press anywhere outside the list closes it.

Press **→** for the next step or **←** for the previous one. Hold the key to keep
going. With no step selected, **→** starts at the first step and **←** at the last.
Each stops at the end of the list. The details panel follows the selection, and
the camera stays put while the whole card is visible.

The order follows **Steps** in the current workflow, independent of where cards
sit on the canvas. Each take has its own entry, even in a closed deck. Open an
imported workflow to browse its steps. Tab keeps moving keyboard focus, and
fields, media and 3D controls keep their own keys. Browsing leaves the execution
pick unchanged and makes no generation requests.

Select a card to see its details over the canvas: its outputs, inputs and settings
as values and previews, whether it was cached, how long it took, and any error.
Structured values read as name/value rows, and deeper JSON stays folded until you
open it. Under the title is the step's id (`state['waving'].draw#1`), the same one
`inspect --json` and the run's events use; its copy button puts it on the clipboard,
to ask an agent about that exact step. Select the workflow's name in the bar for the
workflow's own inputs, outputs and notices, and the run's name. Esc, the background
or × closes them; a second Esc closes the step list.

In a run's details, **Download all (.zip)** saves its output files in one zip named after
the run, each under its name in the run folder's `outputs/` (`hero.png`, `looks/ada.png`).
Files the viewer cannot serve are left out, and the details say how many. A zip too large
for the browser tab fails and says so; each output's own link still saves it. To put
outputs in your project, use `run --deliver`.
Identities, digests and raw records stay on the command line
(`grida fx inspect runs/example --json`).

Running steps have a blue card outline and tint, an activity indicator, and a
highlighted row in the step list. The highlight follows recorded state updates
without changing your selection or camera. Reduced-motion settings disable the
indicator pulse.
Connections stay muted until you hover a wire or a node; hovering a node highlights
all its incoming and outgoing connections.

Steps sit on a grid that reads left to right: each step goes in the column after
the steps it depends on, a column with more than three steps wraps into columns of
three, and unconnected chains sit side by side. The engine computes the grid from
the recorded plan, so the picture is the same for a plan and its run, and a preview
arriving never moves a card. Group iterations are cards with their steps inside.

Repeated instances of one step (for-each items, matrix combinations, takes) and the
iterations of a repeated group are drawn as a deck: one stack of cards with a count
badge such as `5 items`, `3 takes` or `2 items · 3 takes each`, and how many failed,
wait for their route or are recorded skipped. Hovering a card brings it to the
front; moving
away puts the deck back. The card in front at rest is the selected one, else the last
that failed, else a running one, else a waiting one, else the last take with a
confirmed downstream read, else the latest that finished. This is a representative
for the collapsed view; the members retain their recorded order. Planned wiring
and a judge examining its own candidate do not establish consumption. A consumer
may read several candidates, so this preference does not label one as accepted or
chosen. Plan-only views use their deterministic fallback. Node draw/review decks
with complete explicit judge correspondences share their representative;
inspection and hover raise the corresponding partners. A skipped card without a
preview says `Skipped` and `Reason not recorded.` when it has no causal evidence.
When the engine recorded a cause, the card explains it instead: for example,
`This take wasn’t needed because take 2 was accepted.` The step details have a
neutral **Why skipped** section with links to the related steps or takes. These
explanations come from recorded control-flow decisions; authors do not have to
write reason text, and no model generates it. A condition explanation describes
the engine's decision, without inventing the author's business intent.
Older recordings without a cause say `Reason not recorded.` in details. They are
not rewritten to add explanations; a new run records the supported causes.
See [recorded skip reasons](../../spec/skip-reasons.md) for the contract.
Click a deck (a card, its edge or its badge) to spread it into a grid in place; click a card inside to
select it, and press Esc, click outside or use × to put the deck back. Dragging pans
from anywhere, cards included. Spreading and closing are short slides, and none under
the system's reduced-motion setting.

A running step counts up how long it has run (`running · 1m 04s`), and a running
workflow card how long since its first step started. A count far past what the step
usually takes points to a stalled or stopped run: the record cannot tell whether the
process is still alive. Runs recorded before FX kept start times show `running` alone.

A step whose paid call is queued for its route's slot is `waiting`, not running. A route
with `concurrency: 1` makes one call at a time, so of eight ready image steps on one such
route one runs and seven wait; the Codex routes draw three at a time, so three run and five
wait. A waiting card has a still clock
instead of the activity indicator and no image shimmer, and counts how long it has
waited for which route (`waiting for imagegen@codex · 2m 10s`). A running step's count
leaves out the time it waited, so it shows how long its call has been working; its
details say how long it waited in all. A workflow card is running while any of its
steps runs, and waiting when none runs and one waits. Runs recorded before FX
recorded waits show such steps as running.

Cards show the node's named, typed input and output ports. A list or keyed collection
uses one port. Solid wires join the particular output and input referenced by the
workflow; several wires can connect the same two steps through different ports.
Parameters that read another node have a distinct parameter socket, and referenced
node facts have fact sockets. Literal parameters remain settings. Ordering, judging,
and other dependencies use dashed lines between whole cards.

The engine records this connection metadata. Expressions can combine several sources;
their wires show those references, not an assertion that a parameter equals one
upstream value. Unresolved choices retain dependency lines until a run resolves them.
Older saved plans and runs remain viewable with dependency lines when they contain
no port metadata; the viewer never guesses connections from matching artifacts.

## Enter an imported workflow

A step that imports another workflow appears as one card with its named inputs
and outputs. Choose **Open workflow**, or double-click the card, to inspect its
internal steps. Use a name in the bar, or Escape while the canvas is focused, to
return to an enclosing workflow. Repeated imports have separate cards and
navigation paths, even when they use the same workflow file.
Returning restores that workflow occurrence's canvas position, zoom and selection.
Refresh preserves your location in the workflow hierarchy.

Boundary ports keep the imported workflow's public names. Renamed outputs and two
aliases of the same internal result remain distinct connections. Inline `steps:`
groups stay on the current canvas inside labeled frames.

Enclosing cards show internal step and failure counts. A failed child remains
visible through its enclosing workflow cards; selecting one exposes the recorded
errors before you enter it. Older saved records without scope metadata keep their
flat canvas instead of guessing workflow boundaries from step names.
Recorded pending repeats remain unresolved inside their enclosing workflow. A
declared alias without an observed source has no invented named wire; known step
dependencies remain dashed connections.

## Open a workflow plan

With the project service running, name the same target you would execute:

```sh
grida fx plan workflows/gallery.yaml --inputs inputs.yaml --open
grida fx plan gallery --caption "A copper lantern" --open
grida fx plan assets.py:build --arg theme=dusk --open
```

FX plans once, saves the resulting `fx-graph-v1`, and opens its project page in
the default browser.
It shows dependencies, parameters, routes, identities, estimates and planning
problems. Conditional and absent steps remain visible; values that depend on
execution remain unresolved. Planning state `done` may describe an existing or
planning-time result and does not claim a new run succeeded.

Planning admits no FX paid calls or run-phase steps. It may import builders and
node modules, Python or TypeScript, execute declared local `at: plan` steps, and
cache their results. Builders are named as `file.py:function` or `file.ts:function`;
arbitrary execution scripts are not loaded to infer workflows. YAML files written
from JavaScript work like other files.

Plan pages are static materializations. They do not poll execution events or
replan when source changes. Browser-serving flags cannot be mixed with `--json`.

## Open a recorded run

```sh
grida fx inspect runs/example --open
grida fx inspect example --open
grida fx inspect example/baseline --open
```

This registers the selected record and opens its page in the default browser.
It reads recorded states, inputs, outputs, failures, costs and available artifacts;
it never imports author code or calls a provider. The Python distribution uses
exactly the same interface: `python -m grida.fx inspect runs/example --open`.
For machine-readable inspection, use `inspect runs/example --verify --json`
without browser flags.

## Watch execution

```sh
grida fx start --background
grida fx run workflows/example.yaml --run runs/example --open
```

After planning and run initialization, `run` reports its usable project run URL
before run-phase steps execute. Report that actual URL to a person instead of
constructing it from a folder name. `--open` requests one browser launch; omit it
to visit the printed URL yourself. Planning-time code can execute before the URL
exists. Browser or service failures do not change the workflow's result.

The browser tab shows a steady amber `f(x)` icon and **Awaiting answer** while a
review is open. If several reviews are open, the title gives their count. The
amber icon follows the requests, including when the runner stops or another
branch is still executing. Once all requests resolve, the icon pulses green
while the viewer can verify an active runner and uses the standard icon
otherwise. Reduced motion keeps the green icon steady.

`run` stays foreground and exits normally after execution. The separate FX service
keeps its page available afterward, including for failed and cancelled runs.
The shared run link opens the latest attempt, even after a service restart.
Once open, the viewer stays on that attempt. Use the attempt history in the
workflow bar to open a specific result or copy the shared run link.
The dashboard opens each workflow's newest-created run, including a failed run.
Expand its history for earlier names, creation times and states, or a saved plan.
Older unfinished runs stay visible even when a newer run exists. The arrow in the
bar returns from a canvas to that index. Resume retains the original creation time
and the exact attempt URL.
Grouping uses the recorded workflow ID and source, so changed inputs or definitions
at that path stay together; distinct sources sharing an ID remain separate.
Old records without sufficient source metadata remain separate rather than guessed.

With an explicit project, `run` registers its record even when the service is
stopped. Execution proceeds, and `--open` reports how to start the service.
`plan --open` and `inspect --open` require that project's running service as well.
None of these commands starts a background process implicitly.

Run views follow the public [observation contract](../../spec/observation.md):

```sh
grida fx observe runs/example --snapshot
grida fx observe runs/example --after CURSOR --limit 256
```

Apply a batch before saving its returned opaque cursor. A terminal event ends
one invocation; a resumed invocation can append more events to the same folder.
Unfinished recorded state does not prove the execution process is alive.
Python/JavaScript SDK runs suppress viewer integration and return results after
execution; they do not provide a live browser or observation handle.

## Standalone inspection

For tests, probes and one-off work, retain an independent viewer:

```sh
grida fx run workflows/example.yaml --standalone --open
grida fx plan workflows/example.yaml --standalone --open
grida fx inspect runs/example --standalone --open
```

No `init` or `start` is needed. This explicit mode works inside an existing
project too. It changes viewer ownership and lifetime, not workflow resolution,
budgets, record formats or cache reuse. Without an `fx.yaml`, `run` uses standalone
viewing by default; projectless `plan --open` and `inspect --open` do likewise.

The independent server uses an available loopback port. A standalone run's server
ends when execution returns, fails or is cancelled. Standalone plan and saved-run
inspection stays foreground until Ctrl-C. Omit `--open` to print the URL without
launching a browser. `run --no-view` skips viewer integration and conflicts with
`--open`; SDK run methods use it.

The old `view` command remains hidden compatibility syntax for independent source,
saved-plan and run viewing. It still supports `--open`, an exact `--port N`, and
`--no-open` for older scripts. To inspect an already materialized graph without
loading author code:

```sh
grida fx expand workflows/gallery.yaml --inputs inputs.yaml > graph.json
grida fx view --plan graph.json --open
```

## Run records and artifacts

The selected directory supplies `plan.json`, `events.jsonl`, and placed output
files. Runs of YAML files and of builders, in Python or TypeScript, use these same
recorded contracts; the viewer does not need to import their workflow modules. A
stand-in run is visibly marked.

Select a step to see its recorded values and artifacts. The viewer follows the record
automatically, polling about once a second. Reloading the page also reattaches to the
latest consistent snapshot. Images, text/JSON, audio, video and supported 3D models
use generic previews; other file types can be opened in a new tab.

Images and 3D objects in the details sidebar have a bottom-right fullscreen toggle.
Use it, or press F while the preview is focused, to inspect the same media at full
screen; Escape returns to the sidebar without closing it. Video keeps its native
player's fullscreen control. The model camera and animation continue across size changes.

Run canvas cards also show the first available recorded image output. A step without
one offers its first available video output to the browser's native player. Whether it
can be shown depends on the browser's support for its container and codec. Resting the pointer on it
plays it muted and looping; click it to keep it playing with sound, or use its play
button. The video plays over the card, follows it as you pan and zoom, and stops when it
ends, on Escape, or when another card covers it; played again, it continues where it
stopped. Its controls keep their size at any
zoom (play, seek, time, mute and full screen, fewer on a small card); with the player
focused, Space or K plays and pauses, the arrow keys seek, M mutes and F goes full screen. A count indicates multiple distinct available images
(or videos); select the card to inspect all outputs. The canvas uses the verified
artifact inventory and never evaluates author code to produce thumbnails; a video's
first frame is read in the browser once its card comes into view. If the frame cannot be
read or loading times out, the card shows a short reason and an unavailable-video icon.
The heading is **Browser preview unavailable**; this describes this browser's preview, not
whether the original file is valid. When the file is available, its details always offer
**Download original video**, so you can try it in another video player.
Hover playback starts only after a first frame has been captured successfully; unavailable
previews do not attempt playback or change their message when hovered. When native decoding
worked but capturing the image failed, a separate **Try playback** action remains available.
Hover the message for the browser's error code and diagnostic when available.
Browsers do not always provide a detailed explanation or distinguish an unsupported format
from an unavailable source. These diagnostics stay in the browser and are not recorded as
workflow failures. If browser playback also fails, its reason and the unavailable-video icon are shown.
FX does not convert unsupported videos. A node can return a separate image output to represent its result.
To associate that image with a video, select their output port names on the workflow step:

```yaml
trim:
  uses: ./nodes/trim.py#trim
  preview:
    video: video
    poster: poster
```

Here the node declares scalar `video` and `poster` outputs of video and image kinds. The
poster can be a first frame, a contact sheet or another image the author chooses. `poster` is
optional. The names are literal outputs of this step, not expressions, paths or URLs; this
setting overrides automatic image selection. It applies independently to each repeated item
and take. A valid poster stays visible even if the browser cannot play the original, but does
not itself enable hover playback. Missing or unreadable posters fall back to the video's first
frame when possible. Step details also use the poster and retain the original download.
When a poster is visible but native playback fails, the status says **Browser playback unavailable**.
Shared exports only include the media types allowed by the export contract; broader native
playback support does not restore omitted files. An included poster still shows when the
original video is omitted; that original remains explicitly unavailable. Plan cards have no
artifact previews, including steps marked `done` by the planner. Updates preserve the
canvas camera, selection and workflow navigation.

These thumbnails use structured run data. The authoring `view` declarations remain booleans
or HTML template paths; custom HTML templates and preview callbacks are not rendered by this viewer.
The separate `preview` declaration selects recorded video and image outputs. Changing it
changes the authored workflow's plan digest, so use a new run; it does not change step identities
or paid-call cache keys. Adding an output to a node still follows normal node versioning rules.

Files are matched to recorded content digests. A missing, changed, or store-only file
is unavailable; this bootstrap does not discover the originating project's cache.
Consequently, a copied run may show its placed outputs while some inputs are absent.
HTML and other active documents are not executed as viewer pages.

Recorded spend is what the engine booked. It is distinct from a plan estimate and
does not imply that detailed provider usage was retained. Absent cost evidence is
shown as unknown. The viewer does not change the source run or recover missing files
by rerunning anything.

## Inspect 3D results

Completed GLB outputs receive an automatic thumbnail on their producing card,
after image and video previews in the existing priority order. No poster file
or extra workflow step is needed: the viewer renders the actual recorded model
when its card is visible. Click anywhere on the 3D thumbnail, or choose **Inspect 3D**,
to rotate and zoom in place without opening the sidebar or expanding a deck;
the top-left Back arrow returns to the still. Use the bottom-right fullscreen toggle
or press F while the preview is focused to inspect it at full screen, where supported.
Your model camera and animation state stay intact when changing size. Escape leaves
fullscreen first; from inline inspection, it returns to the still.
Only one video or model is interactive per canvas, and model gestures preserve
the workflow camera. Thumbnail generation and reuse never contact a provider.

You can also select the producing step to inspect its recorded model output in
details. Drag to orbit, scroll to zoom and Shift-drag to pan; the frame's tooltip
reminds you of the gestures. Textures and material settings come from the
original model, shown under neutral lighting. The surrounding step and take
identify the result you are examining. Moving the model camera preserves the
workflow canvas and execution take.

Animation starts paused. Use the play/pause icon to inspect motion; a compact
clip selector appears when the model includes more than one clip. A model
without animation shows its frame and original-filename download link. Rigging
does not necessarily supply clips, and the viewer does not attach a separate
motion file to a character or retarget it. Inspection stays inline on the card or in details.

The first supported format is `model/gltf-binary` (GLB 2) with embedded resources,
up to 128 MiB. FBX, JSON glTF, skeleton-only or standalone motion files, models
that reference external buffers or textures, unsupported required extensions,
and browser graphics failures receive an explanation. The original file link
remains available whenever the recorded file bytes are available, even when the
browser cannot preview them. A preview failure does not mean the producing step
failed. Missing or changed bytes remain explicitly unavailable.
A succeeded card without a supported preview shows **Preview unavailable** in
its reserved preview area.

The renderer and its Meshopt decoder load on the first visible model preview;
Draco and KTX2 decoders load when a model needs them. All are bundled with the
installed viewer. Pages without visible model previews do not load the 3D renderer, and 3D
inspection needs no CDN or new generation. A preview that has not loaded within
30 seconds stops with a timeout and retains the original download. Cached
results and included GLBs in portable exports use the same inspector. The
preview does not change the recording, file bytes, workflow pick or cache
identity. The
[3D inspection contract](../../spec/model-previews.md) defines these boundaries.

## Distribution and later work

The viewer's production JavaScript and CSS are embedded in the native engine.
Installed users need no frontend dev server, frontend build, Docker, or internet
connection to view a local run. The npm and Python launchers retain their normal
runtime requirements. Contributor builds are described in [CONTRIBUTING.md](../../CONTRIBUTING.md#build-from-source).

Contributors can use the [canonical viewer fixtures](../../fixtures/viewer/README.md)
to generate and check real provider-free plans/runs covering branches, matrices,
repeats, conditions, media, cache, failure, and takes. Generated data stays ignored;
the fixture's expectations are the regression baseline.

To share a recorded run as a portable package, see
[Share a recorded run](11-exports.md). Custom node views, machine-wide project
aggregation and OS-managed startup/recovery remain later work. The [service contract](../../spec/service.md)
owns current lifecycle guarantees; [TODO](../../TODO.md) records open ideas.

## Cancellation intent

The bar shows `cancelling` after a recorded `cancel_requested` event and
returns to the terminal state when that invocation ends. A resume resets the intent.
This label does not prove the runner is still alive or that cleanup finished. Use
[`inspect --control` or `cancel --wait`](08-run-control.md) for verified local control.
To cancel from the viewer, use **Run actions**. See [Control a run in the viewer](08-run-control.md#control-a-run-in-the-viewer).

To connect a chat, editor, or browser automation to the current selection and
presentation, see [Connect to the FX viewer](16-viewer-api.md).
