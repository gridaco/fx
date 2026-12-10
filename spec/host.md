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

The launcher sets `GRIDA_FX_HOST` in the child process environment. On Unix the
value is either an absolute socket path in a private same-user directory or
`fd:N` for an inherited, connected Unix stream descriptor numbered at least 3.
`@grida/fx/cli` forwards `fd:3` to the engine. One connected descriptor serves
one invocation. Use the pathname to attach multiple invocations from a shell
with one environment, or connect a fresh descriptor for each confined child.

The engine consumes the locator before any authored code runs. It marks an
inherited descriptor close-on-exec and removes the locator and ambient FX
provider keys from the process environment before starting children. Project
settings, `.env` and authored node inputs have no attachment authority. A
requested attachment that cannot be reached or initialized fails before planning
or dispatch. Without an attachment, the standalone command applies its usual
rules. The launcher and the application control this same-user boundary. As
with FX project execution generally, it does not sandbox arbitrary same-user
code that already has independent access to private application state.

The control connection uses [FX's framed JSON-RPC](protocol.md#1-transport).
The engine's first request is `host.attach` with `{version: 1}`. The peer returns
`{version, directory, authority, bindings, defaults?}`. A binding is an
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
mapping, transport and explicitly supplied credential.

## 2. Plan, authorize and execute

- `grida-fx nodes CAPABILITY` lists the attachment's admitted routes.
  `grida-fx call … --dry-run` and `grida-fx plan …` use the same catalog
  for offline planning. They do not request execution approval.
- An explicit selector or a project route default supplies the candidate.
  The host default applies when both leave the selection open. Standard
  provider preferences still resolve bare model selectors. FX refuses a
  project override of a matching host binding or a route outside the grant.
  A dynamic workflow branch is checked when its step becomes concrete.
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
match the admitted plan. Recovery collects a retained job or uses a recorded
answer under the original attempt and ceiling. FX verifies the admitted binding
and route contract before contacting a provider. A different authority, an
incompatible binding, or a missing attachment refuses provider recovery. The
engine does not submit a fresh paid job while recovering. An ambiguous submit
without a retained handle requires reconciliation with the provider.

The original attachment authority is required for ordinary local inspection
and control of a managed run. Completed delivery uses recorded output and the
same funding scope, even when the original binding or workflow sources are
unavailable. Managed runs are outside the background project catalog.

The host receives `host.deliver` with an operation ID and named output
references after FX verifies the saved bytes. Each output has `name`,
`reference`, `local_path` and, when requested, `requested_path`. The host
may apply a publication policy to ordinary `--out` or workflow `--deliver`
destinations. The reply `{paths}` maps names to caller-visible file paths.
Local paths are private to the application. Applications can make publication
idempotent using the operation ID and output name. A lost acknowledgement or
failed copy leaves the result in private FX state for another delivery.

The [Node session API](sdk.md#launcher-attached-cli-and-workflows) separates
status, recovery and delivery. CLI text and project output are not receipts.
