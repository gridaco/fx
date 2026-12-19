---
name: cross-project-triage
description: Trace defects and review proposed changes across FX, the Models catalogue and application hosts such as Grida. Use when deciding which project owns a fix, checking for duplicated provider rules, or verifying a release and downstream repin.
---

# Cross-project triage

Start with the user's failing operation. Find the first place where actual behavior
diverges from the contract. Evaluate Grida reports by the same
evidence and impact as reports from any other host.

## Reproduce the report

- Preserve the original report and distinguish the observed failure from the requested
  solution. Record the expected outcome, actual result and affected users.
- Identify the entry point, installed FX engine and SDK versions, and relevant pins.
  A host can consume Models directly and also run FX with its own bundled snapshot.
  Check each dependency the failing operation actually uses.
- For provider calls, capture the capability, exact provider endpoint, adapter and
  inputs. Distinguish a built-in route, a project route and a host-admitted binding.
  Reproduce with a minimal fixture, no secrets and no paid calls. For hosted behavior,
  preserve the binding and host context in the fixture. A standalone route can select
  a different adapter.

## Locate the defect

| Evidence | Where to act |
|---|---|
| The published catalogue lacks a verified fact, records it incorrectly or cannot express it. | File or reuse a [Models issue](https://github.com/gridaco/models/issues) with provider evidence for the exact endpoint and the missing field or schema change. Leave unverified facts unknown. |
| A published fix exists but the affected consumer uses an older release. | Repin that consumer and verify the original operation. Check for independent pins before claiming other consumers are fixed. |
| The pinned asset has the fact but FX drops it, matches the wrong binding or fails to enforce it. | Trace the FX projection, selection and engine checks. Correct the first faulty step. |
| FX violates its contract or lacks a capability useful to any host. | Fix FX against [the spec](../../../spec/). For new behavior, define the contract first and distinguish the proposal from current guarantees. |
| The admitted input is correct but the provider request or response is wrong. | Check the [adapter contract](../../../spec/adapters.md). Fix the mapping in the project that supplies the adapter. |
| FX behaves correctly for the supplied binding but the host supplied the wrong input, applied a product preference or displayed the result incorrectly. | Address the integration in the host. Keep host-specific policy out of FX. |

Before filing a Models issue, compare the pinned release asset, the latest published
asset and FX's generated subset. A field absent from the subset may already exist
upstream. A sibling checkout can help diagnosis but cannot establish what shipped.

## Review the proposed fix

- Trace one value from its source to the decision. Match the endpoint and adapter
  actually used on the wire. Never borrow constraints from a sibling endpoint sharing
  a model name. Preserve the documented behavior for uncovered routes.
- Keep provider validity, route admission and pricing independent. For example, a
  video duration may be supported by the endpoint yet exceed the route's
  `price.max_units`. Test those failures separately. A duration check alone needs
  no new adapter or host workaround.
- Follow the [host contract](../../../spec/host.md). The application supplies bindings
  and approval. FX enforces admission, budgets and execution. Apply each check at the stage required by
  the spec, including when deferred inputs resolve. Preserve recovery of already
  admitted jobs where the contract requires it.
- Compare the same failing input before and after on the same binding. Include a
  valid control. For an early refusal, show which side effects never occurred,
  such as requesting approval or dispatching a provider call.

## Follow the fix downstream

Search the owning project's open and closed issues and PRs before filing. Follow
its templates and link related reports. Keep each fix in its owning project.
Use `Refs` for partial work and keep the original report open while its acceptance
criteria remain unmet. Stay within the requested repositories.

For a Models pin change in FX, update `RELEASE` in
[`tools/make_models.py`](../../../tools/make_models.py) and the release in
[providers §3](../../../spec/providers.md). Regenerate from the published tag
and review the generated diff. From the FX root, with `tag` set to the new pin, run

```sh
uv run --project python python tools/make_models.py --release "${tag:?Set tag to the published Models release}"
uv run --project python python tools/make_models.py --check
cargo test -p grida-fx-providers --test models
```

Generation verifies the release assets. The offline check only inspects local files.
Run the regression for the affected behavior as well.

Report **merged**, **published** and **adopted** separately. For an FX fix, identify
the [release](../../../RELEASING.md) containing it, verify the host's resolved
[FX version](../../../spec/distribution.md), then replay the original case through
the host's normal entry point. If a step is pending, name the missing release,
repin or verification.
