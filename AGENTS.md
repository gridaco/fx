# AGENTS.md

Guardrails for working in this repository. [README.md](README.md) says what FX is; [docs/wg/overview.md](docs/wg/overview.md) holds the direction, the decisions and the plan.

## Layout

| Path | What it is |
|---|---|
| `crates/grida-fx-core` | The offline core: strict YAML, canonical JSON, expressions, documents, expansion, identity, planning, pricing. No I/O beyond reading a project. |
| `crates/grida-fx-protocol` | The node protocol: JSON-RPC 2.0 over stdio, framed as in LSP. |
| `crates/grida-fx-runtime` | Running: the store, the call cache, budgets, the retry owner, facts, the agent loop, node hosts. |
| `crates/grida-fx-providers` | Provider adapters behind an injected transport. |
| `crates/grida-fx` | The `grida-fx` command. |
| `crates/grida-fx-viewer` | Read-only run projection, standalone hosting and the project service for the embedded viewer. |
| `llms.txt` | The single-file introduction and index for using FX. Served at grida.co/fx/llms.txt and checked against the engine. See [Maintaining llms.txt](#maintaining-llmstxt). |
| `spec/` | The language-neutral contracts: schemas, identity, protocol, test vectors. Code follows `spec/`; a change to identity is a change to `spec/` first. |
| `conformance/` | Cases that hold any implementation to the spec through the command line only. |
| `python/` | The `grida` distribution; FX is `grida.fx`. |
| `js/fx/` | `@grida/fx`, the Node SDK, the TypeScript node host (`dist/host-entry.js`, on Node 24+) and command launcher (`@grida/fx/cli` for host commands); per-platform engines are packaged separately. |
| `web/fx-web/`, `web/fx-react/` | Private browser-only contracts, TypeScript controllers/canvas, and thin React adapters. |
| `web/viewer/` | Vite/React/Tailwind client, built and embedded in the engine. |
| `www/` | Standalone Next.js/Tailwind static website mounted at `/fx`; large showcase run packages stay outside Git. |
| `examples/` | User projects and complete website showcase sources. CI plans their graphs and exercises free paths or paid-call refusal with synthesized inputs (rigged-character only plans). Optional processing libraries belong to each example; generated artwork stays outside Git. |
| `skills/` | Self-contained user-installable agent skills, distributed through `npx skills add gridaco/fx`; the README owns layout and authoring conventions. |
| `fixtures/viewer/` | Canonical provider-free development harness for viewer topology, media, cache, takes, failures and recorded in-progress states; generated data stays outside the source fixture. |
| `fixtures/host/grida/` | A stand-in for the npm `grida` command reduced to its `fx` verb; `tools/check_host.py` installs it beside packed `@grida/fx` and runs conformance through `grida fx`. |
| `fixtures/control/` | Provider-free checkpoint and delayed-cleanup harness for cancellation acceptance, waiting, verified cleanup and resume. Copy it into a fresh project for each test. |
| `tools/` | What runs outside the engine: the spec gate, the independent digest checker, packaging, `build_engine.py` (the engine into a checkout's SDK), `check_examples.py` and `make_models.py` (the pinned Grida Models facts the built-in routes are checked against). |

## Project boundaries

- **[Models](https://github.com/gridaco/models) owns the catalogue schema and provider facts.**
  Use the verified pin for bundled facts. Report gaps upstream and repin the published fix.
  Never hardcode missing provider limits in FX.
- **FX owns its contracts and execution.** Implement [`spec/`](spec/) and update it first when
  changing a contract. Keep engine logic in Rust, including expressions, identity, prompt
  rendering, the agent loop and runtime facts. SDKs build documents, author nodes and host
  node bodies. They never compute an identity.
- **Hosts own integration and product policy.** Treat Grida like any other [host](spec/host.md).
  Judge reports by evidence and impact. Fix shared FX defects in FX.

Use [cross-project-triage](.agents/skills/cross-project-triage/SKILL.md) when deciding
ownership, reviewing changes across these boundaries or verifying a downstream repin.

## Rules

- **Issues and PRs use paired templates.** Read [CONTRIBUTING.md](CONTRIBUTING.md#issues) and the matching template under [`.github/`](.github/) before writing an issue or PR body, including with `--body-file`. For CLI changes, show the complete before and after interaction. For visual changes, attach screenshots or recordings. Use `gh pr create` / `gh pr edit` with `--attach` (GitHub CLI v2.99+, repository write access); repeat the flag for multiple files. Prefer the CLI over browser uploads when available. Keep generated evidence outside Git.
- **Record user-facing changes.** Add a short entry under `Unreleased` in [CHANGELOG.md](CHANGELOG.md) in the same PR. Follow [RELEASING.md](RELEASING.md#releasing) when preparing a version.
- **The repository is public.** Everything committed must be original and brand-neutral. Test fixtures and conformance cases use made-up names (`acme`, `img-a`, …); examples use the built-in table's route names, with original settings and characters. Test media is synthesized by a committed script or snippet (named next to the media), never generated art.
- **The planning core is offline, and nothing spends without approval.** Engine preparation may make bounded read-only provider metadata lookups for a selected missing GG/OpenRouter image binding ([spec/model-selection.md](spec/model-selection.md)); `GRIDA_FX_NETWORK=off` forbids them. Authored routes remain independent, and explicit `--routes` disables discovery. Tests and CI use local fixtures, never call a real provider and hold no keys. A live generation call needs the owner's explicit go and a cap.
- **One retry owner: the engine.** Transports and adapters never retry. A request is resent only when it provably was not received; every other repeat is a new, recorded and settled attempt, at most 6 in all.
- **Never persist secrets.** No provider keys, authorization headers, signed URLs or private absolute paths in portable records, logs, caches or test fixtures. Provider keys come from the allowlisted environment, optional project `.env` or eligible entries in Grida's store, as specified in [spec/providers.md](spec/providers.md). The private, excluded `.fx/service/` coordination state may hold canonical local paths and its local control token, as specified in [spec/service.md](spec/service.md); never expose these in browser documents or portable artifacts.
- **Examples run, and stand alone.** Each example folder works when copied out on its own (it is what `init` will offer as a template): links and paths inside it stay relative, and a link to anything outside it, the guide included, is an absolute `https://github.com/gridaco/fx/blob/main/…` URL. `tools/check_examples.py` checks the links. Their node bodies are real code and their routes are the built-in table's, and the plan output in a README is pasted from the engine. An example that needs something FX does not have yet (a capability without an adapter, a planned API) only plans: it may keep an illustrative route of its own and placeholder bodies, and its README says so. A change that alters what an example prints updates its README.
- **Contracts use `lower_snake_case`.** Keep mandatory external vocabulary exactly (`$ref`, `$defs`, `additionalProperties`).
- **Agent readiness is a design harness.** For CLI, SDK, lifecycle or public-contract changes, consult [AGENT_READINESS.md](AGENT_READINESS.md) and update affected scenarios, capability status and evidence. Keep proposed capabilities separate from implemented behavior; `spec/` remains normative.
- **Align CLI and SDK user jobs.** When adding or changing a public operation, review how Python and JavaScript callers accomplish its useful job, including options, results, errors, and lifecycle behavior. Use native SDK objects and language ergonomics; matching every CLI verb is not required. Update applicable APIs, tests, and documentation together. Record intentional deferrals or CLI-only jobs in [AGENT_READINESS.md](AGENT_READINESS.md); [spec/sdk.md](spec/sdk.md) defines current run access.
- **Run-control coordination stays private.** [spec/control.md](spec/control.md) specifies the same-user temporary control directory allowed to hold local paths and a control token. It is outside portable run records, caches, browser documents and logs; preserve its ownership, permissions and confinement requirements when implementing it.
- **Docs show `grida fx`.** The README, the guide, examples, the skill and the website demonstrate `grida fx` (installed with `npm install -g grida`). `grida-fx`, `@grida/fx`'s engine packages, `GRIDA_FX_BIN` and platform internals belong in CONTRIBUTING.md ("Ways to run FX"), RELEASING.md, `spec/` and the SDK READMEs. `python -m grida.fx` stays wherever Python users are addressed.
- **FX ships inside `grida`.** The main command is `grida fx`, from the npm `grida` package, which pins `@grida/fx` exactly; `grida-fx` and `python -m grida.fx` remain. [spec/distribution.md](spec/distribution.md) owns the topology, the invoker and the host contract: a change to how FX is started or named changes it first. Terminal text names the command through the invoker; documents and records always name `grida-fx`. Never add an FX command that writes provider credentials: `grida` owns those ([gridaco/fx#45](https://github.com/gridaco/fx/issues/45)).
- **The guide and the working group are published on grida.co/docs.** `docs/guide/` and
  `docs/wg/` are a docs source of gridaco/grida (CONTRIBUTING.md, "Docs"): their pages and
  assets live only here. Images go beside the page and use markdown syntax, at most 500 KiB,
  never video; relative links must resolve. CI's `docs` job enforces it.
- **Identifiers, comments, logs and messages are in English.**
- **Nontrivial browser UI uses vanilla TypeScript classes.** Own canvas, viewport,
  interaction and viewer state in independently testable classes. React is a thin
  presentation/mount layer; use a React-specific framework only when it is the
  practical choice for a capability that cannot reasonably fit that boundary.
- **Use Lucide package icons for browser UI chrome.** Bundle the imported icons
  with the client so installed viewers work offline. Keep workflow geometry
  (connections, sockets and frames) owned by the canvas rather than the icon library.

## Maintaining llms.txt

[`llms.txt`](llms.txt) takes precedence over the guide, README and skills for the behavior it
describes. The engine and `spec/` remain authoritative. Keep it as one hand-maintained
introduction and index for an agent starting with no FX context.

- **Orient a first-time reader.** The file alone should explain what FX is for, how projects,
  workflows, plans and runs fit together, and how to take a useful first step without spending.
  Organize links around what the reader wants to do. Point readers with FX installed to
  `grida fx --help`, `grida fx <verb> --help`, `grida fx nodes` and `grida fx schema` for details
  about their installed version and workflow.
- **Keep the essentials inline.** Cover common tasks, workflow syntax, spending and credential
  rules, and a few self-contained recipes. Link directly to guide sections for specialized
  tasks, to `spec/` for contract details, and to `CHANGELOG.md` for release history. For example,
  standalone release downloads need a short pointer to their guide, which covers archive
  selection, checksums and host setup.
- **Review it with every user-facing change.** Update any affected summary, recipe or link in the
  same change. If the summary still applies, update the linked guide or spec where the detail
  belongs. Keep recipes complete and verify edits with [`tools/check_llms.py`](tools/check_llms.py).
- **Aim for about 10,000 tokens or roughly 48 KiB.** Treat this as editorial guidance and give the
  first-time reader the context they need. Use `wc -c llms.txt` for a quick size check. The CI
  regression check allows up to 96 KiB. Releases also refresh the version and SDK pins
  ([RELEASING.md](RELEASING.md#the-version)).

## Verification

Run the checks for what you touched:

```sh
bun --no-env-file install --frozen-lockfile
bun --no-env-file run check:viewer && bun --no-env-file run test:viewer && bun --no-env-file run build:viewer
bun --no-env-file run check:www && bun --no-env-file run test:www && bun --no-env-file run build:www
# js/fx/dist: the TypeScript node host that the engine's tests and conformance start on Node 24+.
(cd js/fx && bun --no-env-file install --frozen-lockfile && bun --no-env-file run build)
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features
(cd python && uv run ruff check --config pyproject.toml . ../tools ../conformance ../examples ../fixtures && uv run ruff format --check --config pyproject.toml . ../tools ../conformance/run.py ../examples ../fixtures && uv run pytest)
(cd js/fx && bun --no-env-file run typecheck && bun --no-env-file test)
uv run --project python python tools/check_spec.py
uv run --project python python tools/make_models.py --check
uv run --project python python conformance/run.py --command target/debug/grida-fx --js-sdk js/fx
python3 tools/build_engine.py && uv run --project python python tools/check_examples.py
uv run --project python python tools/check_llms.py
# Showcase examples: install FFmpeg on PATH; these libraries are not SDK dependencies.
uv pip install --python python/.venv/bin/python -r examples/requirements-ci.txt
python/.venv/bin/python tools/check_showcase_examples.py
python3 tools/check_viewer.py --command "$PWD/python/src/grida/fx/_bin/grida-fx"
GRIDA_FX_PYTHON=python/.venv/bin/python uv run --project python python tools/check_host.py --engine target/debug/grida-fx
uv run --project python python tools/check_observation.py --command target/debug/grida-fx
uv run --project python python tools/check_control.py --command target/debug/grida-fx
uv run --project python python tools/check_viewer_fixtures.py
```

Source builds embed `web/viewer/dist` and refuse a missing bundle. Bun is a build-time dependency;
installed npm and Python packages serve the bundled viewer without a frontend runtime. The engine's
and the SDK's tests that start the TypeScript node host need Node 24 or later on `PATH` (and, for
the engine's, a built `js/fx/dist`), and skip, saying why, without them; conformance needs both.
