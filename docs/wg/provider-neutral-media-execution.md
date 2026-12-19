# Provider-neutral media execution for application hosts

**Ratified direction, 2026-12-19.** Implementation proceeds in separate pull
requests under [FX #190](https://github.com/gridaco/fx/issues/190). The existing
[host](../../spec/host.md) and [adapter](../../spec/adapters.md) contracts govern
released behavior.

## Problem

FX 0.15 lets applications fund media calls through application adapters. In the
reported Desktop case, FX forecast a one-second clip before the application
adapter checked the selected model's duration limit. The call stopped locally
with a generic funding error. [Original report](https://github.com/gridaco/fx/issues/190)

## Decisions

1. **Share one native adapter per provider protocol.** FX owns route resolution,
   request construction, response interpretation, billing, retries, collection
   and receipts. Standalone and attached execution use the same adapter and
   long-job interface. Hosts supply preferences and grants, approve spending and
   file transfers, and publish verified results. [Long jobs](../../spec/adapters.md#6-long-jobs)
2. **Validate the selected binding before forecasting and approval.** A shared
   validator checks known duration, resolution and other binding-specific options
   for CLI calls, SDK calls and workflow plans. Deferred workflow inputs are
   checked once resolved and before dispatch. Ordinary FX results identify the
   invalid field and allowed values. Source binding IDs, supported options and
   published rates from pinned Grida Models facts. Keep unverified rates unknown.
   Use bundled verified facts while the host catalogue contract is in development.
   [Shared video limits](https://github.com/gridaco/fx/issues/94) ·
   [Versioned host catalogues](https://github.com/gridaco/fx/issues/177)
3. **Keep credentials with the host.** The trusted worker requests one bounded
   exchange through the private attachment. The host checks the current grant
   and credential and starts the exchange within that custody operation. Preserve
   redirect refusal, bounded reads, send certainty and credential-free download
   lanes where applicable. Bodies beyond the frame limit use a verified private
   file or stream. The shell and authored steps receive results and published
   paths. [Supervised attachment](../../spec/host.md#1-attach-at-startup)
4. **Recover under the recorded binding and authority.** An unfinished receipt
   uses its original compatible binding only to collect that exact operation.
   An incompatible binding for the same selector refuses recovery before provider
   traffic. An ambiguous submission remains uncertain. A completed receipt can
   republish its verified saved bytes offline. [Recovery and delivery](../../spec/host.md#3-recovery-and-delivery)

## Delivery

1. **Validate existing video routes.** [PR #191](https://github.com/gridaco/fx/pull/191)
   is the validation-only slice. Exercise the current application binding and
   confirm that known invalid options produce the same actionable refusal in
   forecasts and live calls before approval or dispatch. Bundle structured
   duration facts from the pinned Models release. [Models #99](https://github.com/gridaco/models/issues/99)
2. **Add native video parity.** Start with the OpenRouter video routes Desktop
   serves through its application adapter. Use replay fixtures to verify binding
   IDs, options, prices, submit, poll and verified delivery.
3. **Add host-mediated execution.** Prove exchange and file scope, revocation
   between approval and dispatch, cancellation and bounded transfer with a
   synthetic provider.
4. **Prove the upgrade and cut over Desktop.** Recover a receipt produced by the
   old adapter using its original provider job and one lifetime submit. Exercise
   mismatched authority, a lost submit acknowledgement, and offline redelivery
   after publication fails. [Desktop cutover](https://github.com/gridaco/grida/issues/1281)

Video is the first parity slice. Subscription image access and billing are
tracked separately. [FX #188](https://github.com/gridaco/fx/issues/188)
