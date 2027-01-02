# One-shot capability calls

`grida-fx call` invokes one standard capability from the command line. It
validates and routes the request, admits it against a budget, manages caching,
retries and cancellation, and records the run through the execution path of a
workflow with one generation step and an optional local export. The command
takes its request from arguments and starts no viewer. It supports
`text.generate` and text-initiated `image.generate` and
`video.generate`.

## 1. Arguments and planning

```text
grida-fx call image.generate --prompt TEXT [--route SELECTOR]
  [--background auto|opaque|transparent] [--size auto|WIDTHxHEIGHT]
  [--output-format png|svg|gif]
  [--export-format webp [--export-quality 0..100]]
  [--live | --stand-in FILE#FUNCTION] [--max-usd USD]
  [--out FILE] [--dry-run] [--fresh] [--json]

grida-fx call video.generate --prompt TEXT [--route SELECTOR]
  [--duration SECONDS] [--resolution TEXT] [--aspect-ratio RATIO]
  [--live | --stand-in FILE#FUNCTION] [--max-usd USD]
  [--out FILE] [--dry-run] [--fresh] [--json]

grida-fx call text.generate --prompt TEXT [--system TEXT] [--route SELECTOR]
  [--live | --stand-in FILE#FUNCTION] [--max-usd USD]
  [--out FILE] [--dry-run] [--fresh] [--json]
```

`--prompt` supplies literal text, including expression markers and path-like
strings. Text generation accepts optional literal system instructions via
`--system` and produces one UTF-8 `text/plain` file named `text`, using
[`text.generate`](capabilities.md#16-textgenerate). Select a route served by
a project adapter. Background and size use the defaults and validation of
[`image.generate`](capabilities.md#2-imagegenerate). Pixel dimensions are
positive decimal integers of at most six digits, with no leading zeroes.
Image generation produces one `image`, defaulting to PNG. For SVG and GIF,
select a route that declares the corresponding output feature. Video generation
selects a route with `text_to_video` and produces one MP4 called `video`. It
uses the standard [video settings](capabilities.md#6-videogenerate).

`--export-format webp` on `image.generate` appends a local
[`fx/image.encode@1`](image-encode.md) step named `encode` after `generate`
and binds the workflow's `image` to its output. Omit `--export-quality` for
lossless WebP. A quality requires the export format and selects lossy WebP.
The provider output must be PNG (implicit or explicit). FX rejects incompatible
options before dispatch. A dry run identifies the local conversion. The
provider receives only generation inputs. With export omitted the inline
workflow stays unchanged. A filename extension never selects a format.

FX finds the nearest `fx.yaml` at or above the working directory, as for other
project commands. It reads that project's route defaults, provider preferences,
route tables, provider declarations, budget and storage settings. Omit
`--route` to use the capability's default. An explicit `--route` must be
nonempty and follows the normal [model selection rules](model-selection.md).
When neither supplies a selector, the command refuses and names the ways to
select a route. A qualified selector
can select a built-in route outside a project. There FX uses its ordinary
projectless storage defaults in the working directory.

`--dry-run` validates the request, resolves the route and reports its forecast
and applicable budget. It creates no run, produces no artifact and dispatches
no generation. Provider-side validation and readiness apply at execution.
Existing model metadata preparation rules apply, including the
bounded read-only lookup for a selected missing image binding on a supported
provider and the network switch. `--dry-run` conflicts with `--live`,
`--stand-in`, `--fresh` and `--out`.

## 2. Admission, cache and records

`--live` admits provider dispatch. A live dollar-billed route requires a
ceiling from `--max-usd` or the project's `budget.max_usd`, in that order.
A route billed to the user's plan, including Codex and Grok
Build, is eligible for the existing zero-dollar admission path. The same
invocation uses the selected route for every attempt.

`--stand-in FILE#FUNCTION` answers the call offline in the existing stand-in
store and conflicts with `--live`. Ordinary invocations may use a compatible
result or call cache entry, including entries shared with an equivalent
one-step workflow. A cache hit can succeed without `--live`. Each invocation
that runs creates a new run record. Its workflow ID is `fx-call-image-generate`
and its `workflow.file` is the virtual source `fx:call/image.generate`. Video
uses `fx-call-video-generate` and `fx:call/video.generate`. Text uses
`fx-call-text-generate` and `fx:call/text.generate`. These sources have
no editable file, takes file, or workflow repeat command. If an
authored run shares the ID, workflow-ID and named lookups use the authored
runs. The command reports its exact run folder for inspecting the inline call.

`--fresh` requires `--live` or `--stand-in`. It gives that invocation a fresh
cache identity so it can reach the selected adapter or stand-in even after a
previous success. It preserves the ordinary cache entry and previous run
records, and uses the same admission, attempt and cancellation rules.
For a long-job adapter, a matching ordinary call can collect a job recorded
under its call key. Each `--fresh` invocation requests new work under a
different key. Pending or uncertain jobs remain visible in `jobs`.

Changing export settings alone permits ordinary generation cache reuse. A
failed encode leaves the completed PNG in `files/generate/image.png`. The
caller can pass that file to an encode-only workflow, including after
`--fresh`. Repeating `--fresh` requests a new generation.

## 3. Delivery and results

The engine saves the generated file in the run folder as
`outputs/image.png`, `outputs/image.webp`, `outputs/image.svg`, `outputs/image.gif`,
`outputs/video.mp4` or `outputs/text.txt`. With no `--out`, the command reports the path to this saved
artifact. `--out` additionally delivers a copy to the named UTF-8 file path,
resolving relative paths from the working directory. Its parent directory
must already exist and allow a new file. FX refuses directory-form paths and
occupied destinations before running. After staging the copy, FX checks that
the parent still resolves to the same path, then publishes without replacing
an entry created concurrently. It verifies that the requested path names the
copy before reporting delivery. If delivery fails, the run and its saved
artifact remain available. An interrupt during delivery ends the command
with exit 130. FX attempts to remove the unpublished staging file, with a
bounded wait for cleanup. The saved run and any published copy remain available.

For a [relayed host call](host.md#3-recovery-and-delivery), a registered
publisher owns delivery and returns the readable output path, including when
the caller leaves `--out` unset.

## 4. Command result

With `--json`, a syntactically accepted invocation that reaches its command
result prints a single
[`fx-call-result-v1`](schemas/fx-call-result-v1.schema.json) document on
stdout. Progress and control messages go to stderr. Command-line syntax
errors use stderr and exit 2. The document always includes:

| Member | Meaning |
|---|---|
| `kind` | `fx-call-result-v1` |
| `status` | `planned`, `ok`, `refused`, `failed`, `cancelled` or `error` |
| `capability`, `route` | The capability and its resolved concrete route, or `null` for an unresolved route |
| `cache` | `step` for a result cache hit, `call` for a call cache hit, `miss` for uncached execution, or `null` when no completed cache evidence is available |
| `run`, `invocation_id` | The run folder and invocation ID, each `null` when unavailable |
| `artifact`, `output` | The saved run artifact's path or label and the readable delivered path, each `null` when unavailable. In standalone calls without `--out`, `output` is the same path as `artifact`. If delivery fails, FX still reports the saved artifact. |
| `charged_usd`, `ceiling_usd` | The booked amount and applicable ceiling in USD, each `null` when unavailable |
| `forecast` | `{low_usd, high_usd, unpriced_calls}` when planning produced a forecast, otherwise `null`. With unpriced calls, the overall bounds are `null` and `known_low_usd` and `known_high_usd` give the known subtotal. |
| `media_kind`, `data` | If present, the saved media kind and, for video, `data.facts` with its probed width, height, duration in seconds and frame rate. |
| `export` | Only for requested local conversion, including a dry run. The object is `{format: "webp", quality?}`. The top-level `cache` describes generation independently of the encoder's cache. |
| `stand_in` | Whether the invocation uses a stand-in |
| `error` | `null` or `{code, message, diagnostic}`. `code` and the structured adapter `diagnostic` are `null` when unavailable. |

Run and artifact paths are relative to the invocation's working directory when
possible. A delivered output keeps the path the caller supplied. These paths
are local command results, outside portable record fields. A dry run has plan
facts and no run, invocation ID, artifact or output.

In a relayed call, `artifact` is a receipt-relative label such as
`OPERATION_ID/outputs/image.png`. The bytes remain in private FX state. Open
`output` to read a successful delivery. When `output` is null following a
delivery failure, the host can use the original operation ID to
[deliver the saved artifact again](host.md#3-recovery-and-delivery).

| Exit | Status | Meaning |
|---|---|---|
| `0` | `planned`, `ok` | Dry-run validation or execution and any requested delivery succeeded |
| `1` | `refused`, `failed` | Planning or admission refused the request, or execution or delivery failed |
| `2` | `error` | Argument, setup or fatal error |
| `130` | `cancelled` | Cancellation in the normal run lifecycle |

An interrupt before the runner takes ownership, an interrupt during output
delivery, or a forced exit can end the command before it prints a result.
The run-control contract governs the recorded invocation when a run already
exists.

## 5. Hosted one-shot calls

This section specifies the published PNG protocol used by the Node
`HostedCalls` class. For direct capability calls see [§6](#6-hosted-direct-calls).

A trusted application can run `grida-fx call-host` on Unix from a private
directory it owns. The directory has no group or other permissions and stays in
place for recovery. FX uses its ordinary inline image workflow and runner.
This binding ignores project configuration, stored keys, and `.env`.

Send one UTF-8 JSON object of at most 32 KiB on stdin, then close stdin. Each
request has a `kind` and an `authority` of 1 to 128 ASCII letters, digits,
underscores or hyphens. The authority is an opaque, non-credential identifier
for the approved funding scope. Reusing it means the same authority.

- `prepare` also takes a `call` with a nonblank literal `prompt` of up to
  8 KiB, `route`, and optional `background` and `size` as in §1. FX returns
  the exact route, forecast and `plan_id` without dispatching work or creating a
  run. Ready setup returns `status: "planned"`. When setup is missing, the
  forecast and plan also accompany `setup: "required"` and `setup_required`.
- `start` takes the same `call`, its `plan_id`, the approved `max_usd` as a
  decimal string and a `request_id` of 32 lowercase hexadecimal characters.
  FX checks the plan and requires a ceiling at least as high as the forecast.
  The ceiling governs FX admission and accounting. A provider-side spending
  cap comes from the selected funding account or its adapter.
  It reserves the request ID against the authority, plan, request and ceiling.
  An identical retry observes that reservation. A change to any of those
  approved values refuses with `request_conflict`. Each new request ID is a
  distinct generation with a fresh cache identity.
- `status` takes the `request_id` and reads the corresponding reservation for
  the supplied authority without connecting to the adapter. An unknown ID or
  different authority reports `request_unknown`.

The `route` has two forms:

- A qualified `model@provider` string selects an exact entry in FX's built-in
  `image.generate` route table. FX uses that entry's price and synchronous
  API-key adapter at its built-in endpoint. The application supplies the
  selected provider's [API-key environment variable](providers.md#1-keys-and-endpoints)
  to the FX subprocess. Its `authority` must refer to the funding account
  associated with that credential throughout preparation and execution. FX
  reads only the selected provider's key and uses the built-in route and
  endpoint without fetching provider model metadata. The hosted HTTP transport
  uses a direct connection and bundled TLS roots. `setup: "configured"`
  reports a locally configured key. Account validity, balance, and entitlement
  are checked by the provider at execution. `GRIDA_FX_NETWORK=off` prevents
  dispatch. Built-in routes relying on a signed-in local runtime require a
  separate host authority contract.
- A [routes/v1](schemas/fx-routes-v1.schema.json) entry and `call.adapter_version`
  select an application-owned request adapter. The entry serves
  `image.generate` with a qualified `model@provider` and a forecast. The model
  has up to 256 ASCII letters, digits, dots, underscores, hyphens, slashes or
  colons. The entry has no `extends`. FX reports `invalid_forecast` when it
  rejects the route's `price`. FX supplies `host#adapter` and the declared
  version for its adapter identity. A successful declaration check reports
  `setup: "verified"`.

The peer listens on `adapter.sock` relative to the private working directory
by default. `prepare` and `start` can instead take `adapter_socket`, an
absolute path in a canonical directory with the same owner and private
permissions. The application can use a short-lived socket directory while
keeping durable state in place. The application keeps each peer connection
bound to the approved authority, owns provider access, and keeps the peer
offline when it sets `GRIDA_FX_NETWORK=off`. FX checks that the connected peer
has the scope directory's owner.

The peer uses the existing framed JSON-RPC
[adapter protocol](protocol.md#58-adapters).
The first request is `adapter.load` for
`{ "path": "host", "attribute": "adapter" }`. The peer verifies its own setup
and answers with the specified version, `{ "image.generate": "request" }` as
its capabilities, and an empty source closure. FX allows up to five seconds
for the connection and declaration check. The peer implements
`adapter.send`, `shutdown` and `exit`. FX provides no `fetch` grant.
An image returned by the adapter may be at most 64 MiB.
No request, route, adapter response or diagnostic carries credentials.
An adapter that can definitively decline before sending uses the existing `refused` outcome. `not_received` means no work
reached the provider and permits resends within the same attempt. FX does not
start a new paid attempt after a failed or rejected response.

Stdout is one compact JSON object per line. Once the run identity is durable
and before any paid dispatch, FX emits `fx-host-call-accepted-v1` with
`request_id`, `run`, `invocation_id` and the one-based `attempt`. Acceptance
survives a closed stdout pipe. The final `fx-host-call-result-v1` has the
ordinary call result members plus `request_id`, `plan_id`, `attempt` and
`setup` (null when unavailable). The run and artifact paths are relative to
the scope directory. A successful artifact is the verified image under
`.fx/host-calls/<request_id>/run/outputs/`.

If the final response is lost, a lookup can return the same run and original
artifact. A reservation without a confirmed result reports `uncertain`.
Cancellation after possible dispatch also reports `uncertain` when no
provider result is known. `charged_usd` is the FX ledger's settled amount
when available. An unconfirmed failure, including a failed reply
without proof of non-delivery, is never a reason to dispatch the reservation
again. Hosted job submission and collection are outside this version.

## 6. Hosted direct calls

A trusted host binds a private same-user state directory, a nonsecret funding
authority and the exact routes it admits. The directory is the subprocess
working directory and stays in place across restarts. The authority has the
syntax from §5. Hosts control who can access the directory and funding scope.
FX uses only the supplied bindings. Project configuration, ambient credentials
and model metadata discovery are outside this operation.

### Requests and bindings

Run `grida-fx call-host` on Unix and send one UTF-8 JSON object of at most 32 KiB
on stdin, then close stdin. Requests use `version: 2`, `kind` and `authority`.
A `call` is `{capability, route, inputs, export?}`. An image call may include
`export` as in §4, separate from provider inputs. It participates in request
ID matching and is retained for collection. The selector is an exact
`model@provider`, and `inputs` contains a nonblank literal prompt of at most
8 KiB and optional standard settings. The first supported request shapes are
text-initiated [image](capabilities.md#2-imagegenerate) and
[video](capabilities.md#6-videogenerate) generation. File inputs use authored
workflows. Provider-specific inputs use the standard `provider_options` object.
The adapter defines supported video resolutions. A resolution outside the
named price tiers uses the route's overall price range.

For an admitted OpenRouter application video binding with bundled
[duration facts](providers.md#3-the-built-in-route-table), estimation and start
check a supplied duration before forecasting. An out-of-bounds duration returns
`invalid_input` with the allowed values. The same check applies to attached
one-shot calls, including `--dry-run`.

The `bindings` array admits one entry per capability and selector. Listing
resolves the bindings for the requested capability. Estimation, start and
collection resolve the exact binding for the call. Duplicate matching bindings
are refused before selecting a route. An installed binding is
`{capability, route, credential?}`. For live work it needs an explicit
key for the API-key adapter that serves the route in FX's installed table. The
engine uses that adapter's installed endpoint and mapping. An application binding
is `{route, adapter_version, adapter_kind, adapter_socket?}`. Its `route` is a
[routes/v1 entry](schemas/fx-routes-v1.schema.json). It can extend an installed
entry in the same capability and provider. The adapter declares one capability,
with `request` or `job` for images and `job` for video, using the existing
[adapter protocol](protocol.md#58-adapters) as `host#adapter` with an empty
source closure. FX verifies the declaration and socket owner before dispatch.
The application supplies a socket for live work in a private directory as in
§5. It owns provider access through the socket and enforces any network policy
for that access. Installed dispatch respects `GRIDA_FX_NETWORK=off`. Credentials,
private endpoints and provider handles belong to the host or adapter.

| `kind` | Additional request members | Result |
|---|---|---|
| `list` | `capability`, `bindings` | `ok` with `routes`, including exact selectors, canonical model IDs when available, declared features, limits and route contracts. Listing describes admitted facts. |
| `estimate` | `call`, `bindings` | `estimated` with resolved route and advisory forecast, or a refusal. Estimation reads local facts without reserving an ID, creating a run, or connecting to a provider adapter. |
| `start` | `call`, `bindings`, `request_id`, `max_usd` | Validate and admit the call, reserve the ID durably, then execute. The ID is 32 lowercase hexadecimal characters and the ceiling is a decimal string. No earlier operation is required. |
| `status` | `request_id` | Observe retained state offline. A missing ID or a different authority yields `request_unknown`. |
| `collect` | `request_id`, `bindings` | Recover the retained job or cached outcome using the admitted route facts and the original run, attempt and ceiling. FX checks the current binding against the original route fingerprint and adapter contract, and serializes collection with the current writer. |
| `resolve_file` | `request_id`, `reference` | Resolve an exact recorded output for this request through [native file resolution](files.md#native-resolution). An unavailable copy has `local_path: null` and a reason. |

Start checks the current allowance. A priced or capped route needs a ceiling
at least as high as the allowed amount. An unpriced route requires a positive
ceiling and reserves the remaining authorization under the normal
[accounting rules](adapters.md#5-costs). A known zero-dollar
route may use a zero-dollar ceiling. The same authority, call and ceiling
replay the existing result even if bindings or prices have changed. A conflicting
reuse refuses. New IDs use fresh cache identities. Admission refusals that return
`dispatch: "not_dispatched"` close the request ID durably, including during a
racing start. A changed approval or replacement uses a new ID.

### Receipts and files

Stdout emits JSON lines. Before dispatch, start emits
`fx-host-call-accepted-v2` with `request_id`, `run`, `invocation_id` and
`attempt`, after writing the acceptance to disk. The final
`fx-host-call-result-v2` reports status, request and run identity, route,
forecast, ceiling and recorded charge when available. `pending` indicates
an active writer. `recoverable` indicates retained work that can be collected.
If FX cannot resume the run, collection reports a refusal and preserves the
retained work for later recovery. A recorded terminal failure with a
provider-reported cost yields `failed` with `dispatch: "dispatched"`.
`uncertain` means FX lacks sufficient evidence of the provider outcome,
including after loss of a submission reply with no retained handle or a
request reply where FX booked the allowance without a provider-reported cost.
Neither uncertainty nor a lookup miss confirms that replacement is safe.
`dispatch` is `dispatched`, `not_dispatched`, `unknown` or null. Only
`not_dispatched` affirms that the old ID is closed to dispatch.

A completed generation followed by a failed encode reports `failed` with
`export_failed`, `dispatch: "dispatched"` and the actual charge. The caller
may retry the local step with `collect` under the same ID. Recovery uses the
retained generation and cannot start another one.

A successful call returns `outputs.image` or `outputs.video` as
`{request_id, target}`, where `target` is the standard artifact target
with recorded name, kind, size and digest. Video returns probed
`data.facts` with `width`, `height`, `duration_seconds` and `fps`.
The local file path is only returned by authorized native resolution.
The host owns delivery and can resolve the same output again after a delivery
failure, including after removing the provider connection.
