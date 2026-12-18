# Launcher-attached host sessions

An application can fund ordinary FX commands and authored workflows using the
root [host context](sdk.md#hosted-direct-calls). The application supplies a
private persistent directory, a stable nonsecret funding authority and its
admitted bindings. The selected engine owns planning, admission, accounting,
execution, recovery, and verification of saved files. The application owns
approval and publication of files. [FX #184](https://github.com/gridaco/fx/issues/184)
covers the launcher. [FX #175](https://github.com/gridaco/fx/issues/175) covers
authored work under the same authority.

## 1. Attach at startup

The launcher sets `GRIDA_FX_HOST` from the Node session. On Unix, the session
offers `relay:PATH` for an ordinary local connection and `broker:3` for an
inherited anonymous Unix stream. `@grida/fx/cli` forwards descriptor 3. A shell
can reuse one broker descriptor for sequential and concurrent invocations.
Each invocation passes a new connected command channel to the supervisor.
The launcher sets the shell's filesystem and network policy before executing it.

The supervisor starts a trusted engine worker for the command. It holds the
private state, binding credentials and authenticated callback connection. The
shell receives command results and a delivery path. It receives no credentials
or private-store access through the broker. A requested attachment that cannot
be reached or initialized fails before planning or dispatch. Without an
attachment, the standalone command applies its usual rules.

Ctrl-C and SIGTERM during caller-side staging abandon the staged request
before a trusted worker starts. After the caller commits the staged request,
the relay forwards those signals to that command's worker and stays connected
through run-control cleanup. A command-channel disconnect alone does not
request cancellation.
For an authored node launched in the caller, local completion requires a
per-launch acknowledgement. The caller confirms either that the node never
started or that it ended the owned process group and reaped the node host.
A missing acknowledgement leaves cleanup unverified.

Help, version, workflow schema, and template listing run locally in the caller.
They do not open the attachment. `GRIDA_FX_NETWORK=off` on a relayed command also
disables the trusted worker's installed provider transport. The caller cannot
enable that transport against the supervisor's policy.

The worker's private callback connection uses [FX's framed JSON-RPC](protocol.md#1-transport).
The worker authenticates `host.attach` with its connection token and sets
`requires_publication` for a caller using the relay or broker. The application
returns `{version, directory, authority, bindings, defaults?, delivery_available?, exchange_directory?, recovery_operation?}`.
It sets `delivery_available` when it can publish files to the caller. A binding is an
installed `{capability, route, credential?}` or an application
`{route, adapter_version, adapter_kind}` with a routes/v1 entry and an
existing request or job adapter. Multiple exact bindings for one selector are
refused. Defaults map capability names to admitted exact selectors.

Application adapters use the same control connection. The adapter load
target has `path: "host"` and attribute `adapter:<version>:<kind>:<capability>`.
The peer returns the matching version and one capability over the existing
[adapter protocol](adapters.md#9-project-adapters). FX dispatches each adapter
operation by capability, exact selector and the binding contract. The peer
does not receive a project fetch grant. Installed adapters use their own
request and result mapping. With an explicit `credential`, the worker uses
its direct transport. An installed `{capability, route, transport: "host"}`
binding keeps the credential with the application and uses the exchange below.

The trusted worker reads project files from a private snapshot supplied by the
caller. A one-shot `call` stages only `fx.yaml`, `fx.lock`, and regular route tables
declared in `fx.yaml` beneath the project root. FX resolves project-relative
paths against the staged project and rebases in-project absolute declarations
to the same snapshot. A path such as `tables/../routes.yaml` works when every
traversed folder exists inside the project and the path follows no links.
A linked `fx.yaml` is refused. One-shot generation inputs are scalar CLI
arguments. Workflow snapshots accept up to
4,096 regular files, 32 MiB per file and 128 MiB total. Linked files and
directories, environment files,
dependency trees and FX coordination state are excluded from the snapshot.
FX starts authored node hosts in the caller during planning, execution and
recovery. The caller's sandbox governs what those hosts can read from the
original workspace, including any readable `.env` files. They receive no broker
descriptor, callback token or provider keys from the trusted worker. The worker
verifies artifacts from the caller's scratch area before adopting them.

### Installed provider exchanges

The first mediated bindings are the installed OpenRouter text-to-video routes.
The host supplies a private, canonical `exchange_directory` beneath its state
directory. The worker calls `host.exchange` on the authenticated callback after
durable acceptance. It sends the operation ID and kind, recovery flag,
capability, exact route and binding identity, call key and attempt, operation
stage, HTTP method, URL, lane, headers, authentication intent, timeout, response
cap and exchange ID. The host checks the accepted operation or retained receipt,
its route grant and the permitted destination. It checks the current credential
and starts the exchange in the same custody operation. The worker does not
receive that credential or any credential echoed by the provider.

The worker and host transfer bodies as private files known to that exchange.
The control frame carries a basename, byte length and SHA-256 digest. A receiver
checks ownership, permissions, regular-file type, length and digest before
using the bytes. The exchange owns cleanup. The host enforces the transport
rules in [adapters.md](adapters.md#2-the-transport), including bounded transfer,
deadlines, no redirects, credential-free download lanes and the network switch.
The authenticated OpenRouter status and content requests use the provider lane.
Claim `not_sent` only with evidence of a pre-send refusal or failure. A lost
reply after forwarding leaves a paid submit uncertain. The engine owns retries.

## 2. Plan, authorize and execute

- `grida-fx nodes CAPABILITY` lists the attachment's admitted routes.
  `grida-fx call … --dry-run` and `grida-fx plan …` use the same catalog
  for offline planning. They do not request execution approval.
- An explicit selector or a project route default supplies the candidate.
  The host default applies when both leave the selection open. Standard
  provider preferences still resolve bare model selectors. FX refuses a
  project override of a matching host binding or a route outside the grant.
  A dynamic workflow branch is checked when its step becomes concrete.
  Approval for a plan with deferred steps also binds the effective route defaults
  and provider preferences the engine uses to resolve those steps.
- Validate known options against the exact binding before forecasting or
  requesting approval. Check deferred options when the call becomes concrete,
  before file approval, a call hold or dispatch.
- When a concrete paid workflow call references files, `host.authorize_files`
  presents the route, call identity and verified named file digests. The host
  can examine those exact cached bytes. The engine verifies the files again
  before transfer. Declined or changed files prevent the provider operation.
- A direct `call … --live` can request approval on its first invocation. An
  authored `run … --live` requests approval for the resolved workflow plan.
  The engine sends `host.authorize` with a fresh `id`, `kind` (`call` or
  `workflow`), `plan_id`, `forecast`, `ceiling_usd` and the operation
  subject. The caller saves the ID before authorizing. Return null to decline
  or `{max_usd}` as a decimal string. FX takes the tighter of that allowance
  and the caller's or project's ceiling. For a workflow, the result is one
  shared run ceiling across concurrent and dynamically expanded steps.
- Direct commands retain scoped cache replay. A cached request can run without
  `--live` or a spending allowance. `--fresh` requests a new generation and a
  live call needs approval for its cost.
- Changes to an approved plan require a new approval. The Node SDK's prepared
  plan identity can be used to decline a changed plan before the first call.
  Use a new `run` to request approval for fresh attached work.

FX writes the operation receipt and durably associates it with the exact run
and attempt before starting run-phase steps. `host.accepted` reports the
receipt with `id`, `kind`, `run`, `invocation_id`, `attempt`, `plan_id` and
`ceiling_usd`. The app can look up that receipt by its original ID after losing
the callback. The operation and funding directories are private native state.
Portable workflow records contain ordinary run and output identities.

## 3. Recovery and delivery

`grida-fx resume RUN --live --recover` uses the attached funding scope.
Use the exact folder or operation ID, or an attached named workflow run.
For unfinished work, the original workflow sources and input files must still
match the admitted plan. An unfinished run admitted with deferred repeats needs
recorded approval of its effective route defaults and provider preferences.
Recovery checks those settings before collecting a retained job. For an older
receipt, FX can verify them against the original approval ID and saved plan
facts. If approval cannot be verified, the unfinished run needs a new approval.
For a run started through a caller relay, resume from a newly attached caller
with the original workspace and confinement. Recovery
collects a retained job or uses a recorded
answer under the original attempt and ceiling. FX verifies the admitted binding
and route contract before contacting a provider. A different authority, an
incompatible binding, or a missing attachment refuses provider recovery. The
engine does not submit a fresh paid job while recovering. An ambiguous submit
without a retained handle requires reconciliation with the provider.

An isolated host may declare `recovery_operation` with the exact retained
operation ID in the attachment reply. The worker refuses new approval and
restricts receipt access and recovery to that operation under the same authority.

The original attachment authority is required for ordinary local inspection
and control of a managed run. Completed delivery uses recorded output and the
same funding scope, even when the original binding or workflow sources are
unavailable. Managed runs are outside the background project catalog.

Use `grida-fx inspect OPERATION_ID --standalone` to view an exact accepted run
with its original attachment. Reopen it with the same operation ID and funding
authority after restarting the launcher. `--open` also opens the authorized
viewer in the default browser. Each launch prints a fresh loopback URL whose
private path grants access only to that run until the viewer or attachment closes.
The URL belongs to the authorized viewer and should be kept private.

The host receives `host.deliver` with an operation ID and named output
references after FX verifies the saved bytes. Each output has `name`,
`reference`, `local_path` and, when requested, `requested_path`. The host
may apply a publication policy to ordinary `--out` or workflow `--deliver`
destinations. The reply `{paths}` maps names to caller-visible file paths.
Caller-relayed file generation requires a publisher before approval.
An explicit call `--out` or workflow `--deliver` also requires a publisher before
approval in a native attachment.
Forecasts and workflows with known file-free outputs can proceed without one,
including mixed text templates that render after a step runs.
For relayed commands, the publisher must return paths outside private FX state.
The caller must be able to read and verify the published bytes before FX
reports a delivered path.
Trusted native calls and workflows without a requested destination may use
verified private paths. Applications can make publication idempotent using the
operation ID and output name. A lost acknowledgement or failed copy leaves the
result in private FX state for another delivery.

The [Node session API](sdk.md#launcher-attached-cli-and-workflows) separates
status, recovery and delivery. CLI text and project output are not receipts.
