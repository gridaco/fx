# Viewer page API

Protocol v1 exposes inspection context and presentation in an existing viewer
page. It does not execute workflows, mutate records or picks, launch processes,
activate windows, or navigate to arbitrary sources.

## Answering a waiting step in the local viewer

For a run, `GET <api_base>/requests` returns `{"requests":[...]}` with the
pending, answered and expired [waiting requests](waiting.md). The browser polls this
resource independently of the invocation's event cursor. A second client can record
an answer after an invocation exits. Each request binds the optional message, answer schema,
reviewed inputs, any candidate keys and deadline to a concrete run and step.
The selected run's artifact inventory supplies names, previews and verified byte URLs.
The live canvas marks an awaiting step and opens its request from that card's
**Review** action. One request occupies the panel at a time. Dismissal preserves
the draft in the open page. A resolved request remains available from its card.
For a promptless request, use the step title or identifier as the review heading.
The viewer may render a scalar schema enum as a picker. It submits the literal
JSON value, preserving its type. Only a workflow-authored candidate mapping
binds a submitted key to an additional `selected` output.

A completed `fx/await@1` instance can carry `review_outcome` alongside its
execution state in live and exported run views. Its terminal node event supplies
`facts.outcome`: `answered` for an answer, or `expired` for a deadline under
either timeout policy. A pending request, a receipt written while the runner is
stopped, or an older record without the terminal fact leaves this field absent.
A new start or retry of that instance clears the previous outcome. Cards may
describe a disclosed choice as selected or a disclosed boolean as yes or no.
When an export withholds answers, cards retain only the recorded outcome.

The local viewer sends `POST <api_base>/requests/<request_id>/respond` with
`Content-Type: application/json`, `X-FX-Action: respond` and a JSON object whose
only field is `answer`. JSON null and false are valid when the schema permits them.
The run-scoped server passes the answer to the same runtime operation as the CLI
and SDKs. HTTP 200 returns the durable request including its resolution. Invalid
answers return 422. A conflicting or late submission returns 409 with `code`,
`error` and the winning `request`. Retrying the same recorded answer returns 200.
An answer can be recorded while execution is stopped. Work resumes according to
the invocation lifecycle in [waiting.md](waiting.md).

The server requires a loopback Host, the exact local Origin and the explicit
action header for submission. Browser fetch metadata, when present, must identify
a same-origin request. The server grants no cross-origin browser preflights.
The viewer's page protocol, portable exports and plan pages have no response
operation. Service and runner control tokens stay in private local coordination
state. This local HTTP interface trusts native programs with access to the
loopback listener. The browser protections guard against foreign web pages, and
the submission channel identifies the interface used. See [the service
boundary](service.md#5-http-boundary).

An [attached run](host.md#3-recovery-and-delivery) uses a fresh loopback URL
with an unguessable per-viewer path prefix. The prefix scopes the page, data
and artifacts to the exact authorized run until the viewer or attachment closes.
Bare or different prefixes return no run data. Private responses use
`Cache-Control: no-store` and the same origin and referrer protections.

## Recognizing a viewer document

The engine-shipped viewer includes this marker in the initial HTML head for its
catalog, plan and run pages, including standalone viewers.

```html
<meta name="application-name" content="FX Viewer" data-grida-fx-viewer="1">
```

The value `1` identifies this document marker format independently of the engine
release and the message protocol. The application name is display text. The
browser SDK's synchronous `isFxViewerDocument(document)` matches
`head > meta[name="application-name"][data-grida-fx-viewer="1"]` in the supplied
document. A missing or unsupported marker returns `false`. Earlier viewers can
support the page API while omitting the marker.

Hosts may use this declaration for branded presentation as soon as the head is
parsed. Read the current subject and its recorded identifiers through
`getContext()` after evidence loads. Native actions require their own trusted
binding and cross-origin messaging requires the grant described below.

## Project display settings

The optional `viewer.display` object in `fx.yaml` defines the project's canvas defaults:

```yaml
fx: project/v1
viewer:
  display:
    workflow_inputs: false
    workflow_outputs: true
    notes: false
```

Each member is a boolean and independently defaults to `true` when omitted. Unknown
members and non-boolean values are configuration errors. `workflow_inputs` and
`workflow_outputs` control the displayed workflow's grouped boundary cards, including
when an imported workflow is opened; they do not hide individual step sockets.
`notes` controls authored note cards in every displayed owner, including groups.
Hidden content contributes no canvas geometry or camera-fit space. Step summaries,
media previews and socket-hover inspection retain their normal behavior.

These are presentation defaults, not execution or disclosure settings. They change no
workflow data, recorded evidence, scheduling, executable identity, cache lookup or
resume semantics. An explicit `reveal_value` or `reveal_note` may temporarily materialize
the selected recorded item even when its category is normally hidden; changing selection
removes that temporary presentation. Existing inspection opt-ins remain independent.

Native hosts serve `GET <api_base>/viewer_config` with the resolved configuration:

```json
{"display":{"workflow_inputs":true,"workflow_outputs":true,"notes":true}}
```

The response contains only display settings, never the configuration file's path or
other project fields. The host reads current project configuration for this request;
opening or refreshing the viewer picks up edits without executing or rewriting a run.
A source-plan viewer uses the planning project, and the project service uses its owning
project. Standalone saved-plan/run inspection uses the current command's project
context, never an original project inferred from recorded paths. With no `fx.yaml`,
all three defaults apply. Invalid current configuration yields a safe HTTP 422 response;
it must not silently become another display policy. A reader of an older host with no
endpoint (HTTP 404) uses the three `true` defaults.

The response uses `Cache-Control: no-store` and the host's existing same-origin loopback
request policy. It is configuration for presentation, not part of the observation cursor
or recorded graph document.

Portable exports may freeze the publishing project's resolved configuration in their
optional `viewer` field ([exports.md](exports.md#2-manifest)); older exports without it
use the defaults. Display choices never remove included note or value evidence from an
export. The CLI and both SDKs consume the same `fx.yaml`; no workflow authoring API,
viewer-message action, visibility toggle or user-preference store is added by this
contract. `init` shows these defaults in its starter configuration and `doctor` reports
their effective values and configuration source.

## Transport and peers

Window messages use `channel: "fx_viewer"`, `version: 1`, and `type` equal to
`request`, `response`, `context_changed`, or the optional `external_file` event. Requests carry a nonempty string
`request_id`, `method`, and object `params`. Responses echo the ID and carry
either `ok: true, result` or `ok: false, error: {code, message}`.

The page accepts same-origin window peers. A cross-origin peer requires an
explicit grant from code already authorized to execute in the viewer's realm;
that grant binds an exact window and HTTP(S) origin. Parent/opener identity alone
does not grant access. Check source and origin before parsing or replying. Use
an exact target origin for every reply/update. HTTP/CORS/framing policies do not
change. No origin grant is accepted through the message protocol itself.

The SDK accepts only responses/updates from its supplied target window and exact
HTTP(S) origin. It never discovers, installs, or starts an engine.

## Context

A context is a JSON object with `subject`, `scope_id`, `selection`, and
`sampled_at` (UTC epoch milliseconds). An optional `retained: true` means a
previous projection remains visible after a failed read.

`subject` has `kind: plan`, `run`, or `catalog`. Optional `workflow` contains a
recorded `id` and portable `source` when available. Optional `reference` is either:

- `kind: service_entry`, `project_id`, `entry_kind: plan|run`, `entry_id`;
- `kind: export`, `manifest_sha256`.

Unknown/withheld references remain absent. No absolute local path, authorization
material, graph, input/output values, diagnostic body, or media bytes is exposed.

`scope_id` is a recorded navigable workflow scope or `null` for root.
`selection` is `null` or one of:

- `kind: instance`, `instance_id`, optional recorded `path`, `step`, `take`;
- `kind: scope`, `scope_id`;
- `kind: pending_repeat`, `path`;
- `kind: scope_boundary`, `scope_id`, `side: input|output`.

Selections use existing evidence references, not renderer card IDs. A take in
context identifies inspection, not the workflow's execution pick.

## Requests

| Method | Params | Result |
| --- | --- | --- |
| `get_context` | `{}` | Current context. |
| `subscribe` | `{}` | Current context; register one subscription for the exact source window/origin. |
| `unsubscribe` | `{}` | `null`; remove that peer's subscription. |
| `present` | An action below. | Context after the presentation was applied. |
| `register_external_file_handler` | `{handler_id}` | `null`; delegate external file activations to this exact peer. |
| `unregister_external_file_handler` | `{handler_id}` | `null`; release only this peer's matching registration. |
| `external_file_result` | `{handler_id, activation_id, ok}` | `null`; acknowledge one delegated activation. |

Actions:

- `action: reveal_instance`, `instance_id`: enter its recorded containing workflow,
  select and reveal its card, including foregrounding a take inside a deck.
- `action: open_scope`, `scope_id: string|null`: enter a recorded navigable workflow
  scope or root and clear selection.
- `action: clear_selection`: clear selection, preserving scope/camera.
- `action: fit`: fit the current graph, preserving selection.

Resolve ancestry through recorded membership. Refuse unknown targets before
changing navigation. Successful presentation does not assert paint completion,
media decoding, or host activation. Requests apply to the currently displayed
subject; there are no viewer IDs, epochs, optimistic locks, or cross-navigation
delivery guarantees.

No loaded evidence returns `not_ready`. Catalog context is readable but graph
presentation returns `unavailable`. Other expected errors are `invalid_request`,
`unsupported_version`, `unsupported_method`, `not_found`, and `unavailable`.
Return safe messages without private state. Ignore unrelated message channels.

Updates carry `type: context_changed, context`. Send latest-state changes, not
execution history or raw pointer events; coalescing is permitted. Repeating
subscribe reuses the peer subscription; unsubscribe is idempotent. Navigation
and closure use normal browser behavior. Hosts dispose the old client and create
and subscribe a new one after page navigation/reload. No automatic reconnect is
promised. Updates do not label a change as user- or caller-initiated; hosts should
compare relevant context fields rather than echo every update into presentation.

## Same-realm JavaScript

The engine-shipped page exposes `window.fx_viewer` for browser automation and
trusted host code executing in that page's realm:

- `getContext()` returns current context synchronously.
- `present(action)` applies the same validated presentation and returns context.
- `subscribe(listener)` delivers initial context, then changes, and returns a
  local unsubscribe function. A listener's exception does not interrupt others.
- `allowHost(window, origin)` grants an exact cross-origin window peer and returns
  a revocation function. Call once per peer/origin and retain that function.
- `handleExternalFile(handler)` installs one external-file handler and returns a
  local detach function, using the shared behavior described below. It does not
  require window messaging.

Unavailable evidence/presentation throws an error with `code` and a safe message.
The facade has no process lifecycle role. Grants and subscriptions belong to the
current page and do not survive navigation. The cross-origin grant does not
enable HTTP/CORS access or framing; a desktop host can install it through trusted
preload or ordinary browser automation. An ordinary cross-origin opener cannot
authorize itself. The page API does not expose arbitrary JavaScript evaluation.

## Browser client

`@grida/fx/viewer/client` exports a browser-safe `ViewerClient`, useful public
types, and typed errors. It has no runtime or declaration dependency on the Node
SDK root, launcher, engine lookup, UI implementation, or Node ambient types.

The client supplies `getContext()`, `present(action)`, `subscribe(listener)`,
`handleExternalFile(handler)`, and `dispose()`. Use one client per source/target window pair. Multiple local listeners
share one wire subscription. Removing one
listener does not unsubscribe the others. Disposal releases local listeners and
timers, settles pending calls, and attempts unsubscribe; it does not close the
viewer or affect execution.

Request waits are bounded. Timeout means no confirmed reply, not proof that a
presentation was never applied. Never automatically retry presentation. Validate
received messages. Incompatible responses and unavailable viewers produce clear
client errors. Package versions do not replace wire-version compatibility.

The types and validators are shared internally with the viewer build and included
in the published package. Installing `@grida/fx` can still install its optional
platform engine dependency; importing this subpath must not include it in a
browser bundle.

## External file activation

External file activation means handling a particular file outside the viewer's
own presentation, including a document tab inside an embedding application.
It carries no Open/Reveal/OS command enum. The host owns that behavior. Existing
inline media previews, workflow navigation, execution and context subscriptions
remain independent.

The shared TypeScript rendering layer owns a transport-independent injected
handler. With no handler, served asset links retain their actual `href` and
ordinary browser behavior. A registered handler owns ordinary primary-button
and keyboard activation: cancel default navigation synchronously, capture the
file and current subject, then invoke the handler. Modifier-clicks and
middle-button activations retain native link behavior. A source label without a
served URL stays non-interactive unless a handler is available. This feature
does not introduce a source-serving endpoint.

The browser-safe portable reference is exactly `{subject, target}`. `subject`
uses the existing subject contract and cannot be `catalog`. `target` is one of:

- `kind: artifact`, `artifact: {digest, url, name, kind, size}`. `digest` is 64
  lowercase hexadecimal characters; `size` is a nonnegative safe integer. `url`
  is null, a root-relative served URL, or an encoded HTTP(S) URL without credentials,
  query or fragment. A URL addresses bytes, never a filesystem location. `name`
  is a display label, not an absolute filesystem path.
- `kind: source`, `source`, optional `symbol` and `recorded_digest`. `source` is
  a normalized relative POSIX label, with no empty, `.` or `..` segments,
  backslash, colon or absolute root. A declared-package label is interpreted
  through its explicit source binding, not by assuming the planning project
  root. `symbol`, when known, is a module/builder identifier. A recorded digest
  is 64 lowercase hexadecimal characters and is optional.

Neither target carries absolute paths or media bytes. Native discovery and
resolution are specified in [files.md](files.md). They require the host's
explicit local record/project binding. An artifact resolves an available copy
of the recorded bytes; source resolves the current editable file, which can
differ from the source used by the run. File activation does not promise a
particular alias, historical source recovery or a declaration line.

### Delegation across a window boundary

`ViewerClient.handleExternalFile(handler)` returns a promise for a detach
function. It sends `register_external_file_handler` with a nonempty unique
`handler_id`. A page supports one explicit owner across same-realm and remote
handlers. A different peer's registration returns `unavailable`; context access
or a context subscription never grants file ownership. Repeating the same peer,
origin and handler ID is idempotent. The same authorized peer may replace its
registration with a new ID, allowing reconnection. Old cleanup or replies cannot
release or complete the new registration. A same-realm handler must be detached
before a remote peer can register, and vice versa.

An activation is sent only to its owner:

```json
{
  "channel": "fx_viewer",
  "version": 1,
  "type": "external_file",
  "handler_id": "host-registration-1",
  "activation_id": 1,
  "reference": {
    "subject": {"kind": "run", "workflow": {"id": "acme"}},
    "target": {
      "kind": "source",
      "source": "nodes/render.py",
      "symbol": "render"
    }
  }
}
```

`activation_id` is a positive safe integer increasing within the registration.
The client validates the exact source window, origin, version, handler ID and
portable reference, and ignores repeated or older activation IDs. Events are
not coalesced or broadcast to context subscribers. Capture subject and target
together at activation; do not replace them with later context after an async
lookup or selection change.

The client invokes its handler once and sends `external_file_result` with the
matching IDs and `ok: true` when it resolves, or `ok: false` when it throws or
rejects. No host exception text or native result path is sent back to the page.
Results from another peer or an old registration cannot settle the activation.

The supplied viewer bounds activation waits at ten seconds and admits at most
64 pending activations. Failure, timeout, revocation or detachment is an
unconfirmed outcome; it must not automatically repeat the handler or replay
browser navigation. Show only safe failure text. When a served artifact URL is
available, an explicit browser link can remain a separate user choice. A late
completion cannot turn an expired activation into a confirmed one. Returning
from a handler does not prove host paint, OS activation or file lifetime.

Detachment and client disposal attempt token-bound unregistration. Page disposal
and explicit cross-origin grant revocation release its remote owner and pending
waits. Unregistration is idempotent. A lost registration acknowledgement means
ownership may have been installed; clean it up best-effort and report the error,
without automatically retrying registration. Navigation/reload has the existing
page-lifecycle rules; this is not an automatic reconnect service.

These additive methods remain protocol version 1. Older viewers explicitly
return `unsupported_method`; new pages without file behavior return
`unavailable`. Package versions alone do not imply support. A future composable
viewer can accept the same injected handler directly, without this message
adapter or a second file behavior implementation.

## Note inspection opt-in

Protocol-v1 clients retain the existing closed selection shapes by default. An opt-in
`include_notes: true` on `get_context`, `subscribe` or `present` allows
`selection: {kind: "note", note_id, scope_id}`. It contains a recorded portable note
reference and owning scope, never note text. Without opt-in a selected note projects to
null; subscription updates are projected independently for each peer. Unsubscribe removes
that peer's options. `present` additionally supports `action: reveal_note, note_id` for an
opted-in caller and refuses unknown notes before changing navigation.

The browser SDK's constructor option `includeNotes: true` opts into these contexts/actions.
Same-realm `getContext`, `subscribe` and `present` accept optional `{includeNotes: true}`
options. Older viewers may refuse the opt-in; no presentation is automatically retried.

## Value inspection opt-in

An independent `include_values: true` on `get_context`, `subscribe` or `present` allows
`selection: {kind: "value", value_id, scope_id}` and `action: reveal_value, value_id`.
The ID references recorded [value evidence](values.md); `scope_id` is null for root or the
recorded owner. Reveal enters the containing workflow and foregrounds its contextual
frame/deck where applicable. Unknown targets are refused before changing presentation.
Tables and named expressions have no standalone cards by default. Revealing one temporarily
adds only that recorded occurrence while selected; changing selection removes its card.
No value contents enter context messages. Without opt-in a selected value projects to null,
independently of note opt-in and independently for every subscriber. Unsubscribe removes
both options. This does not widen the existing `scope_boundary` selection shape.

The browser SDK constructor uses `includeValues: true`. Same-realm methods accept
`{includeValues: true}` options; it may be combined with `includeNotes`. Older pages may
refuse the capability; presentation is never automatically retried.
