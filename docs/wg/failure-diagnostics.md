# Failure diagnostics in workflow and model tools

Status: working-group research and draft direction, 2026-11-19.

When a managed call fails, the operator needs to know which run and step failed, what can
be fixed, and what evidence is available for troubleshooting. The reported OpenRouter
failure exposed a gap in FX. Its adapter can reduce a provider explanation to HTTP 400,
while the common diagnostic contract already supports status, code, field, message, and
correlation IDs. The question applies to synchronous calls, asynchronous jobs, and local
adapter failures. [Provider boundary](provider-boundary.md#provider-errors-remain-provider-errors) ·
[Adapter contract](../../spec/adapters.md#7-downloads-and-reasons)

## What comparable tools do

- **Nextflow** runs resumable file-producing workflows. A normal failed run names the process,
  exit status, relevant stderr, and task work directory. It points to `.nextflow.log`, and
  the work directory retains task output in `.command.err` and `.command.out`. Its evidence
  comes from child processes, which have a different disclosure boundary from provider HTTP
  traffic. [Failed run example](https://training.nextflow.io/latest/side_quests/debugging/#32-missing-software) ·
  [Task files](https://training.nextflow.io/latest/side_quests/debugging/#check-the-work-directory)
- **Prompt flow** executes model and tool nodes in a DAG. A local flow test shows the result
  and log in the terminal and writes a flow log and per-node results under `.promptflow/`.
  Its separate tracing feature was switched off by default in 1.17.1. This is a precedent
  for ordinary run evidence with independently controlled tracing.
  [Local flow testing](https://microsoft.github.io/promptflow/how-to-guides/develop-a-dag-flow/init-and-test-a-flow.html#test-flow) ·
  [Tracing default](https://microsoft.github.io/promptflow/reference/changelog/promptflow.html#v1-17-1-2025-1-13)
- **Promptfoo** runs model evaluations across providers. Its common response type carries
  an optional error string and HTTP status metadata. It writes per-run error and debug files
  to a documented, configurable local directory and provides commands to find or export
  them. The OpenAI response formatter can include the error envelope, which illustrates a
  broader disclosure policy than FX currently uses.
  [Provider response](https://www.promptfoo.dev/docs/configuration/reference/#providerresponse) ·
  [Log retrieval](https://www.promptfoo.dev/docs/usage/troubleshooting/#finding-log-files) ·
  [Example formatter](https://github.com/promptfoo/promptfoo/blob/main/src/providers/openai/util.ts#L1515)
- **ComfyUI** associates execution failures with a prompt ID and node ID in its workflow
  events. The payload includes the exception type, message, traceback, and current inputs.
  This gives a graph client a precise failure location. The input snapshot also shows why
  copying that payload into FX's shareable run view would change its disclosure boundary.
  [Execution event implementation](https://github.com/Comfy-Org/ComfyUI/blob/master/execution.py)
- **LiteLLM Gateway** documents an HTTP error envelope with a readable message and optional
  structured fields. Its call ID links failures to logs and traces when the request reached
  that part of the gateway. Detailed debugging can expose the upstream request, and message
  logging has separate controls. Its envelope is evidence for a useful public error, while
  its debug mode illustrates how much more a trace can disclose.
  [Error payload](https://docs.litellm.ai/docs/proxy/error_reference#the-error-payload) ·
  [Reporting a problem](https://docs.litellm.ai/docs/proxy/error_reference#reporting-a-problem) ·
  [Logging controls](https://docs.litellm.ai/docs/proxy/logging#redact-messages-response-content)
- **Replicate** manages synchronous and asynchronous model runs. A prediction retrievable by
  ID has separate `status`, `error`, and `logs` fields. Logs for predictions created through
  its API are removed after an hour by default. That is a managed-service example of error
  and runtime logs with distinct roles and an explicit retention policy.
  [Get a prediction](https://replicate.com/docs/reference/http#get-a-prediction)

## Terraform as a cross-domain reference

### Terraform's mental model

For a Terraform resource, configuration declares the desired state, and saved state binds
the declaration to a remote object. A normal plan refreshes what it knows about that
object and proposes changes. Interactive apply ordinarily asks for approval before making
them. When apply fails partway through, Terraform reports the error and records known
changes. The practitioner fixes the cause and applies again against the resulting state.
[State](https://developer.hashicorp.com/terraform/language/state) ·
[Plan](https://developer.hashicorp.com/terraform/cli/commands/plan) ·
[Apply failure](https://developer.hashicorp.com/terraform/cli/commands/apply#errors-during-an-apply-operation)

Terraform gives the practitioner a diagnostic as part of ordinary execution. A provider
supplies a severity, short summary, explanatory detail, and a configuration attribute
when it can identify one. Terraform renders that information in its CLI and in a JSON
diagnostic event. Resource progress and state have their own records. Engine and provider
debug logs are opt-in, can go to a chosen path, and have their own format and redaction
controls. [Provider diagnostics](https://developer.hashicorp.com/terraform/plugin/framework/diagnostics) ·
[Apply error event](https://developer.hashicorp.com/terraform/internals/machine-readable-ui#apply-errored) ·
[Debug logging](https://developer.hashicorp.com/terraform/plugin/log/managing)

### Where FX diverges

An FX generation is an authorized operation that can spend money and produce an artifact.
A completed call can replay its saved answer, a known job can be collected by handle,
and an ambiguous submission may require reconciliation. These are facts about a particular
execution. Terraform's provider-defined actions are a closer analogy than resources for
the operation itself. Actions can trigger remote work and return diagnostics. FX also
uses provider results as downstream inputs and tracks spending per attempt.
[Terraform actions](https://developer.hashicorp.com/terraform/plugin/framework/actions) ·
[Action implementation](https://developer.hashicorp.com/terraform/plugin/framework/actions/implementation) ·
[FX run and job records](../../spec/store.md) · [FX billing and jobs](../../spec/adapters.md#6-long-jobs)

For example, if a paid submit times out and FX has no handle, the provider may have accepted
it. FX records the submission as uncertain and settles the hold in full for accounting.
The actual provider charge can still be unknown. Recovery starts with reconciling the
original submission. With a known handle, a later run can instead collect the same job.
[FX submission and collection rules](../../spec/adapters.md#6-long-jobs)

### What the failure report should answer

The operating question for FX is **what happened on this attempt, and what can I safely do
next?** Borrow Terraform's practitioner-facing diagnostic for the immediate explanation.
Use the run record for what FX knows about receipt, artifacts, outstanding jobs, settlement,
and the engine's decision. A provider's HTTP status or prose belongs in the diagnostic
when useful and safe. The engine's recorded facts tell the operator whether to correct an
input, collect an existing job, reconcile an uncertain submission, or consider a new paid
attempt. Use opt-in debug capture for deeper investigation. Keep disclosure decisions
specific to FX's saved and shareable runs. [FX diagnostics](../../spec/adapters.md#7-downloads-and-reasons) ·
[FX export disclosure](../../spec/exports.md)

## What the tools save today

| Surface | Format and destination |
|---|---|
| FX run record | An append-only `events.jsonl` in each started run folder. It holds versioned JSON Lines for execution, budget activity, and recorded failures. `run` prints the folder. `inspect` and the viewer read this record. |
| FX terminal | Run output and host stderr go to terminal streams. The run record carries structured outcomes and selected diagnostics. Terminal capture and raw provider traffic are outside that record. |
| FX background viewer service | `.fx/service/service.log` captures the service's stdout and stderr as local text. `grida fx logs` prints its tail. This is a project service log for startup and lifecycle diagnostics. |
| Terraform CLI output | Ordinary `plan` and `apply` print human-readable progress and diagnostics. `-json` emits a versioned stream of JSON UI messages, one per line. A caller can save the output by redirecting that stream. |
| Terraform CLI debug log | Logging is off by default. `TF_LOG=DEBUG` or `TRACE` enables timestamped text on stderr. `TF_LOG_PATH` appends to a chosen file. `TF_LOG=JSON` selects the debug JSON encoding at trace verbosity, with a format that can change between releases. `TF_LOG_CORE` and `TF_LOG_PROVIDER` can scope capture. |

[FX run record](../../spec/store.md#8-run-folders) · [FX host streams](../../spec/protocol.md#1-transport) ·
[FX service log](../../spec/service.md) ·
[Terraform JSON UI](https://developer.hashicorp.com/terraform/internals/machine-readable-ui) ·
[Terraform debug logging](https://developer.hashicorp.com/terraform/plugin/log/managing)

For example, in a local Terraform run the caller can choose a file with
`TF_LOG=DEBUG TF_LOG_PATH=./terraform.log terraform plan`. The file holds what the core and
providers emitted at that level. HCP Terraform also retains plan and apply output in hosted
run history. [Terraform CLI environment](https://developer.hashicorp.com/terraform/cli/config/environment-variables#tf_log_path) ·
[HCP run history](https://developer.hashicorp.com/terraform/cloud-docs/workspaces/run/manage#navigating-runs)

The proposed FX CLI points the user to `inspect` for the exact run. The run folder already
gives callers the path to `events.jsonl` when they need the underlying record.

## Expectations for FX

The examples support three expectations. Ordinary failures identify the failed work and
explain what happened when evidence is available. The tool makes evidence from the original
run findable afterward. Deeper capture has a disclosure policy of its own. The examples vary
on when deeper logs are written, what they contain, and how long they are kept.

HTTP Problem Details defines a machine-readable problem type, a short title, and an optional
explanation that helps callers correct the failure. It treats debugging of implementation
internals as a separate concern. That distinction is relevant to FX even when a provider uses
a different error envelope. [RFC 9457](https://www.rfc-editor.org/rfc/rfc9457.html#section-4)

OpenTelemetry gives a more specific precedent for the content boundary. Its GenAI conventions
treat model instructions, inputs, and outputs as sensitive and make their capture opt-in. Its
HTTP conventions record response status when received and recommend explicit selection of
captured headers. These conventions describe telemetry and help define a sensible default for
FX troubleshooting. [GenAI content capture](https://github.com/open-telemetry/semantic-conventions-genai/blob/main/docs/gen-ai/gen-ai-spans.md#capturing-instructions-inputs-and-outputs) ·
[HTTP instrumentation](https://opentelemetry.io/docs/specs/semconv/http/http-spans/#http-client-span)

## Proposal

**Make the first failed attempt inspectable by default.** The terminal summary and SDK error
should come from evidence FX records as part of the run. The point is to let an operator
investigate the original call after the process exits, including a failure that a later
retry recovered from. FX currently carries the final call diagnostic to the node failure.
An earlier reason can disappear when another send follows it. [Retry owner](../../crates/grida-fx-runtime/src/calls/retry.rs) ·
[Run inspection](../../crates/grida-fx/src/verbs/inspect.rs)

### One record of each failed attempt

The managed runtime records the failure before deciding what to do next. It joins the
diagnostic to the exact run, invocation, step instance, call key, and attempt. When a request
provably never arrived and FX resends it under the same hold, the send ordinal distinguishes
the two exchanges. Inspection presents the failure alongside the retry and settlement
decisions so the operator can see whether FX resent it, stopped, or left a job unresolved.

Keep the existing outcome code as the public contract. Use structured evidence for the source,
phase, observed HTTP status, and any usable explanation, error code, parameter, or provider
request or task ID. A timeout before any response has an absent HTTP status. A poll can
return HTTP 200 and report a failed job. The terminal shows the actionable part and an exact
run reference. `grida fx inspect` exposes the record after the run ends, with structured
output for programs. The operator can inspect it without making another provider call.

### Provider-neutral evidence

Use the managed transport for facts it can observe, such as a response status, recognized
request IDs, or the stage of a connection failure. Use one extractor for selected fields
in common error envelopes. Adapters can supply facts they already read to execute or settle
an operation. Provider codes stay opaque. The engine owns the interpretation of receipt,
retry, and cost. A custom adapter using its own client can return the same diagnostics for
the evidence it sees.

An unfamiliar response shape still gets a record with status and correlation IDs when
available. The existing detail states distinguish an unavailable explanation from an
unreadable or withheld one. A generic redactor can miss a fragment of a private prompt or a
credential it has never seen, so the saved run gets selected fields and established metadata.
Provider text supplies an explanation when safe to retain.

### When a separate trace would help

Start with the run record and `inspect`. An unexpected failure should leave enough safe
evidence for the operator to act on the original run. A debug flag that has to be enabled
in advance would miss that first failure. A second file carrying the same status, request
ID, and explanation would add another place to look.

A separate trace earns its place when a concrete investigation needs evidence beyond the
managed attempt, such as the sequence of uploads, sends, and polls needed to diagnose an
intermittent adapter bug. Evaluate what evidence would resolve that case, who needs access,
and whether capturing it on the original invocation is practical. Arbitrary provider text
would need its own disclosure policy. FX would own capture and correlation if it adds this
surface.

### CLI interaction

`plan --check` reports problems FX can establish during planning. `run` also checks the plan
before live execution. The example below passes planning and fails on the provider send.
`inspect` reads the saved run. `jobs` shows outstanding provider jobs across the project.
The example uses the same command in two independent runs, with invented provider data and
ordinary progress lines omitted.

**A. Current `run` and `inspect`**

```text
$ grida fx run poster --live --max-usd 1 --run runs/poster/draft
run       runs/poster/draft
result    failed   booked $0.00
failed    draw#1: image.generate on openai/gpt-image-2.5-sunburst@openrouter failed: OpenRouter image generation returned HTTP 400: code=400 (request req-7)

$ grida fx inspect runs/poster/draft
poster  ·  runs/poster/draft
state     failed   1 steps: 1 failed
booked    $0.00
failed    draw#1: image.generate on openai/gpt-image-2.5-sunburst@openrouter failed: OpenRouter image generation returned HTTP 400: code=400 (request req-7)
```

**B. Proposed `run` and `inspect`**

```text
$ grida fx run poster --live --max-usd 1 --run runs/poster/draft
run       runs/poster/draft
result    failed   booked $0.00
failed    draw#1: OpenRouter rejected the image request (HTTP 400).
          This image size is unavailable for this model.
inspect   grida fx inspect runs/poster/draft

$ grida fx inspect runs/poster/draft
poster  ·  runs/poster/draft
state     failed   1 steps: 1 failed
booked    $0.00
failed    draw#1 · attempt 1 · send 1
          provider/send · HTTP 400 · request req-7
          This image size is unavailable for this model.
          Rejected · no retry · $0.00 booked for this attempt
```

`inspect --json` would expose the same attempt evidence in structured form. Correcting the
image size changes the plan, so the corrected request starts a new run. In a different case,
a paid submit times out without a handle. The proposed `run` summary would say
that provider acceptance is unknown, distinguish the booked hold from the actual charge,
and point to `inspect` and `jobs`. The latter shows the `submitting` record. A later `run`
can collect a known job by its saved handle. An uncertain submission stops for reconciliation.

### First cases to prove

- A provider refusal with an invalid field appears in the terminal and in inspection of
  the exact original run. An unfamiliar response still supplies observed status and any
  safe request ID.
- A failed send followed by a successful retry remains inspectable, with the right send and
  attempt numbers.
- A transport timeout and a provider job failure carried by an HTTP 200 are distinguishable
  through the SDK and run record.
- A response containing private input, a credential, or a signed URL exercises the
  recording boundary, including inspection and portable export.
