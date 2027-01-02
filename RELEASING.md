# Releasing

Stable releases start at `0.1.0`: Python users install with `pip install grida`, and npm uses
`latest` for stable versions and `next` for pre-releases.
[`.github/workflows/release.yml`](.github/workflows/release.yml) builds, checks and publishes
both package formats and standalone downloads from the same version. An authorized
release maintainer approves publishing by pushing the protected release tag.
CI uses OIDC for both registries and holds no publishing token.
Local uploads have no CI build provenance.

The one-time setup below is done: all five npm packages and the PyPI project publish through
trusted publishing, and each has completed a tokenless upload. A release starts with a version
bump.

## What a release publishes

One engine binary per target, packaged twice. Each binary embeds the same production viewer
bundle built once for that release; installed users need no Bun, Node server, Docker or frontend
build to open it. Python users still need no Node at all.

| Target | Built on | npm package | PyPI wheel tag |
|---|---|---|---|
| `aarch64-apple-darwin` | `macos-15` | `@grida/fx-darwin-arm64` | `macosx_11_0_arm64` |
| `x86_64-apple-darwin` | `macos-15-intel` | `@grida/fx-darwin-x64` | `macosx_10_12_x86_64` |
| `x86_64-unknown-linux-gnu` | `ubuntu-24.04`, cargo-zigbuild, glibc 2.28 | `@grida/fx-linux-x64-gnu` | `manylinux_2_28_x86_64` |
| `aarch64-unknown-linux-gnu` | `ubuntu-24.04-arm`, cargo-zigbuild, glibc 2.28 | `@grida/fx-linux-arm64-gnu` | `manylinux_2_28_aarch64` |

- **npm:** the four engine packages above, then `@grida/fx` (the SDK and the `grida-fx` command,
  which runs the engine package npm installed for the machine). All five under `latest` for stable versions or `next` for pre-releases, with
  provenance when published by the release workflow.
- **PyPI:** the distribution `grida`, one wheel per target, each carrying the engine at
  `grida/fx/_bin/grida-fx`. There is no sdist, since it could not run, and no console command:
  Python users run `python -m grida.fx <verb>`.
- **GitHub Releases:** four versioned `grida-fx-<version>-<target>.tar.gz` archives, each
  holding the tested executable and license, plus `SHA256SUMS`.
  See [Standalone downloads](docs/guide/17-standalone-downloads.md).
- **Windows is not supported yet.** The engine's runner uses Unix process groups and signals.
  Windows users can run the Linux packages under WSL 2. Linux with musl (Alpine) isn't supported
  either.

## The version

The workspace version in `Cargo.toml` (`[workspace.package] version`) is the only source of
truth. Every other manifest repeats it in its own form:

- the crates inherit it, and `Cargo.lock` records it;
- `python/pyproject.toml` and `python/uv.lock` use the PEP 440 form (`0.1.0-alpha.1` is `0.1.0a1`);
- `js/fx/package.json` uses it unchanged. The manifest and its Bun lockfile pin each engine
  package to it exactly, and
  `js/fx/src/index.ts` exports it as `version`;
- `web/fx-web/package.json`, `web/fx-react/package.json` and the root Bun lockfile record
  the version of the private viewer packages;
- `fixtures/host/grida/package.json`, the stand-in for the npm `grida` command, pins
  `@grida/fx` to it exactly, as `grida` does ([spec/distribution.md](spec/distribution.md));
- [`llms.txt`](llms.txt) names it on its `Version:` line and pins `@grida/fx` to it in its
  recipes. Refresh the summaries and links for the release using the
  [maintainer guidelines for `llms.txt`](AGENTS.md#maintaining-llmstxt).

Update the showcase projects' `grida` minor-version ranges and any guide examples that
pin the current SDK. Keep historical version references as written.

To change it, edit `Cargo.toml` and each of those files. Then run `cargo update --workspace`
and `(cd python && uv lock)`, and check the result:

```sh
uv run --project python python tools/check_versions.py   # every place agrees (CI runs it too)
```

The release tag is `v` followed by the workspace version, for example `v0.1.0` or `v0.2.0-alpha.1`. The
workflow refuses a tag that names any other version. It accepts stable versions and
pre-releases (`-alpha.N`, `-beta.N` or `-rc.N`).

## One-time setup

1. **Push `main`** and wait for CI to pass.
2. **Protect release tags and configure the GitHub environment `release`** (Settings → Environments):
   - Use the separate [creation ruleset](https://github.com/gridaco/fx/rules/27809036) that restricts
     creation of `refs/tags/v*`. Its bypass list contains the release maintainers.
     The separate [immutability ruleset](https://github.com/gridaco/fx/rules/24890738)
     blocks tag updates and deletion for everyone.
   - **Deployment branches and tags:** choose "Selected branches and tags" and add a tag rule
     `v*`, so only a release tag can reach the publish job.
   - Remove required reviewers from the environment after verifying the creation
     ruleset is active and restricts creation to the intended maintainers.
3. **npm:**
   - Make sure the npm organization `grida` exists and your account can publish under `@grida`
     (as an owner, or as a member of a team with write access to the scope).
   - **Bootstrap locally with `npm login` and account 2FA.** npm configures a trusted publisher
     on an existing package's settings page. The Apple Silicon local preview creates
     `@grida/fx-darwin-arm64` and `@grida/fx`; the dry run below supplies the remaining three
     engine tarballs for a manual first upload. Do not add an npm token to GitHub.
   - **Then configure each package's trusted publisher.** Open each of
     the five packages' Settings → Trusted Publisher → GitHub Actions and enter: organization
     `gridaco`, repository `fx`, workflow `release.yml`, environment `release`.
     Under allowed actions, enable direct publishing with **`npm publish`**; the default
     staged-only permission does not authorize this workflow. Register the publishers shortly
     before the next release: a new configuration expires if it has not published within two
     days. You can also set each package's publishing access to
     "Require two-factor authentication and disallow tokens".
4. **PyPI:** `grida` already exists; use an account that owns it. Open
   [Manage project → Publishing](https://pypi.org/manage/project/grida/settings/publishing/)
   → Add a new
   publisher → GitHub, and enter: owner `gridaco`, repository `fx`, workflow `release.yml`,
   environment `release`. This needs no token: `pypa/gh-action-pypi-publish` uses trusted
   publishing, and it attaches attestations.
   - **Optional, recommended:** yank `grida` 0.0.1, the placeholder that reserved the name. Until
     you do, on a machine with no wheel (Windows, glibc older than 2.28, musl),
     `pip install grida` can fall back to 0.0.1 instead of failing. A yanked release is
     installed only when pinned exactly.

Both registries trust the same identity:

| Field | Value |
|---|---|
| GitHub owner | `gridaco` |
| Repository | `fx` |
| Workflow filename | `release.yml` (filename only) |
| Environment | `release` |

The publisher uses GitHub-hosted runners and `id-token: write`. No `NPM_TOKEN`,
`NODE_AUTH_TOKEN` or PyPI API token is configured in CI. See the current
[npm trusted publishing instructions](https://docs.npmjs.com/trusted-publishers/)
and [PyPI existing-project setup](https://docs.pypi.org/trusted-publishers/adding-a-publisher/).

## A dry run

Go to Actions → release → Run workflow and select the branch or tag to check.
The run builds and checks all four targets and skips both package publication and the GitHub
Release. Its artifacts (`wheel-<target>`, `npm-<target>` and `npm-sdk`) are the exact files a
release would publish, so you can download and inspect them. The `release-downloads`
artifact contains the standalone archives and checksums. Do this before the first tag
and whenever the release toolchain changes.

The release workflow pins Rust, cargo-zigbuild and Zig. Review them together when
updating the compiler. For example, Rust 1.101 passes `-mfix-cortex-a53-843419`
when linking on Linux arm64. The pinned cargo-zigbuild handles that option before it
reaches Zig. Ordinary CI tracks stable Rust and does not exercise this linker.

A new engine package needs a manual first upload, since npm configures a trusted publisher only
on a package that exists. Take its tarball from a **successful** dry run of the same source and
version. The first bootstrap, after the Apple Silicon local preview, uploaded the other three:
download the `npm-x86_64-apple-darwin`, `npm-x86_64-unknown-linux-gnu` and
`npm-aarch64-unknown-linux-gnu` artifacts into separate folders
(Actions → run → Artifacts, or `gh run download <run-id> --repo gridaco/fx --dir target/bootstrap`).
Each contains exactly one tested engine tarball. Inspect them and publish from your
npm-authenticated machine:

```sh
npm publish target/bootstrap/npm-x86_64-apple-darwin/*.tgz --tag next --access public --ignore-scripts --registry https://registry.npmjs.org
npm publish target/bootstrap/npm-x86_64-unknown-linux-gnu/*.tgz --tag next --access public --ignore-scripts --registry https://registry.npmjs.org
npm publish target/bootstrap/npm-aarch64-unknown-linux-gnu/*.tgz --tag next --access public --ignore-scripts --registry https://registry.npmjs.org
```

Then register the package's trusted publisher (One-time setup, step 3); the next tag publishes
it through OIDC with the rest.

## Local packaging and setup preview

`tools/package_release.py` is the shared packaging entry point for a compiled target.
It calls the existing wheel and npm packagers, checks version agreement, records
the Git-visible source snapshot (including uncommitted source), and writes a manifest
with SHA-256 hashes. It never publishes. CI uses it with each runner's release binary
and then performs its installed-package checks on the oldest supported runtimes.
Locally, `--verify` performs clean Python/npm installs, strict conformance and
embedded-viewer checks, with provider keys removed and dotenv disabled.

For a native macOS setup preview, use Bun **1.4.0**, Node 18 or later, Rust 1.89 or
later, and a current uv (`uv self update` for a standalone uv installation). The
publisher requires uv's `--no-attestations` option; uv 0.6 does not support it. The
conformance cases with TypeScript node bodies need Node 24 or later: `node` on `PATH`, or
`GRIDA_FX_NODE` naming one when `PATH` gives an older Node.
Prepare the entire verified bundle with one command:

```sh
uv run --locked --project python python tools/prepare_local.py
# Optional: choose a different, new output directory.
uv run --locked --project python python tools/prepare_local.py --out target/packages/review-2
```

`prepare_local.py` installs frozen Bun dependencies, checks/tests/builds the viewer,
typechecks the SDK, builds a release engine with the deployment baseline and remapped
paths, and calls the shared packager with installed verification enabled. It never
uploads. On Apple Silicon, the default output is
`target/packages/<workspace-version>-aarch64-apple-darwin/`
(for example `target/packages/0.1.0-aarch64-apple-darwin/`).

The output directory must be new; an output inside the checkout must be gitignored.
The three artifacts are one `grida` wheel, the native npm engine tarball, and the
`@grida/fx` SDK tarball. Source or artifact changes during packaging refuse the manifest;
the recorded hashes belong to the exact bytes checked by the clean installations.
Inspect them before publication. Do not use a debug binary or plain `uv build` for
a release. Other platforms need their own correctly targeted release builds and
installed checks; an Apple Silicon-only setup preview must be described as such.

`tools/publish_local.py --manifest <output>/release-manifest.json` validates the
verified artifact identities and hashes and prints the publication plan, offline.
Only an explicit `--publish` uploads. It uses the production registries, publishing
the native npm engine before the SDK under `latest` (or `next` for pre-releases), then the PyPI wheel.
Use `--only pypi` or `--only npm` to publish them independently, including from
different machines. Copy the manifest and all three artifacts together: the full
bundle is still validated, but only the selected registry is contacted and only
its uploader is required. A prior PyPI publication does not block npm-only publishing.
The account owner performs npm login/2FA. For local PyPI publishing, open
[PyPI account settings → API tokens](https://pypi.org/manage/account/token/), create a token
scoped to **Project: grida**, and paste it into uv's hidden password prompt
(username is `__token__`). A local machine cannot use GitHub Actions OIDC. Revoke this
bootstrap token after the local upload; CI uses the trusted publisher instead. Never put a
token in source, command arguments, logs or `.env`. Local publishing does not request
CI provenance or trusted-publisher attestations. Already-published versions are
refused so a partial publication must be inspected before resuming.

```sh
uv run --locked --project python python tools/publish_local.py --manifest <output>/release-manifest.json
# After artifact review and explicit authorization:
npm login --registry https://registry.npmjs.org
uv run --locked --project python python tools/publish_local.py --manifest <output>/release-manifest.json --publish

# Publish Python first; npm authentication and publication can wait:
uv run --locked --project python python tools/publish_local.py --manifest <output>/release-manifest.json --only pypi --publish
# Later, on the npm-authenticated machine with the same verified bundle:
uv run --locked --project python python tools/publish_local.py --manifest <output>/release-manifest.json --only npm --publish
```

## Releasing

First bump every manifest and lockfile to a new version as described above.
In [CHANGELOG.md](CHANGELOG.md), move the entries shipping in this release from
`Unreleased` into a `## [X.Y.Z] - YYYY-MM-DD` section. Link the new version to its
comparison with the previous tag. Keep `Unreleased` at the top and update its
comparison to start from the new tag. Include the changelog update in the release
commit.

For each major or minor release, review the README's opening and first examples.
Make room for the most useful new capability by shortening or replacing older
material. Keep the install section and link to the detailed guide.

Then tag that version; never reuse an already published version or tag.

```sh
git switch main && git pull
version=$(uv run --project python python tools/check_versions.py --print semver)
uv run --project python python tools/check_versions.py --tag "v$version"
git tag -a "v$version" -m "Grida FX $version"
git push origin "v$version"
```

Pushing the tag starts the jobs in `release.yml`.

1. **versions:** `tools/check_versions.py --tag <tag>`. Every manifest names the
   workspace version, and the tag names it too. The `release-notes` artifact contains
   the GitHub Release body rendered by `python3 tools/release_notes.py`.
2. **viewer:** installs the frozen root Bun workspace, checks, tests and builds the viewer, and uploads
   `web/viewer/dist` as one build artifact. Generated assets stay out of Git. Missing assets fail
   the native build rather than producing a package without its UI.
3. **build**, once per target, on the runner in the table above:
   - downloads that viewer bundle before compiling, so all platforms embed identical assets;
   - builds `grida-fx` with `--locked --release` (cargo-zigbuild for glibc 2.28 on Linux;
     `MACOSX_DEPLOYMENT_TARGET` 11.0 or 10.12 on macOS), and checks that it prints
     `grida-fx <version>`;
   - packages both distributions through `tools/package_release.py`. Its wheel packager,
     `tools/build_wheel.py`, reads the platform tag back from the binary and refuses a
     dishonest one, and checks that the tag is the one in the table;
   - installs that wheel into a fresh Python 3.11 environment, and runs the whole conformance
     suite (`--strict`, `--invoker python`) through `python -m grida.fx`, with that environment
     hosting the Python node bodies, and Node 24 (`GRIDA_FX_NODE`) with the `@grida/fx` the npm
     packager built (`--js-sdk`) hosting the TypeScript ones;
   - its npm packager, `tools/build_npm.mjs`, runs under Node 18 (the oldest Node the
     packages support). It installs the tarballs into a fresh prefix, and runs the suite
     again through the installed `grida-fx` command, with the installed `@grida/fx` as the
     TypeScript cases' `--js-sdk` and their bodies still on Node 24;
   - runs `tools/check_viewer.py` through both installed commands from an isolated temporary
     directory. A synthetic graph needs no provider; loopback requests must retrieve every
     embedded frontend file byte-for-byte, without a browser or frontend runtime;
   - runs `tools/check_host.py --tarballs` on the same two npm tarballs: installed beside the
     stand-in for the npm `grida` command, they must pass the launcher checks, the whole suite
     (`--invoker grida`) and the viewer check through `grida fx`
     ([spec/distribution.md](spec/distribution.md));
   - makes a standalone archive from the npm engine and compares the executable with its
     wheel counterpart. It unpacks and runs that archive's executable on the native runner;
   - uploads the wheel, the engine package, and the standalone archive. Every job packs `@grida/fx` the
     same way, and the `x86_64-unknown-linux-gnu` job uploads it.
4. **downloads** requires all four standalone archives and prepares `SHA256SUMS`.
5. **publish** runs in the tag-only `release` environment after the checks pass. A protected
   `v*` tag push authorizes this job. It publishes the four engine packages and then
   `@grida/fx` to npm, under `latest` for stable versions or `next` for pre-releases, with `--access public --provenance`, and then the four wheels
   to PyPI. It checks out no code. A package version that is already published is skipped,
   so you can re-run a publish that failed partway.
6. **github_release** publishes a [GitHub Release](https://github.com/gridaco/fx/releases)
   for the same tag after `publish` succeeds. Starting with `v0.11.0`, its notes come from
   the matching version section of the tagged `CHANGELOG.md`, with links to that version of
   `@grida/fx` on npm and `grida` on PyPI. The job marks alpha, beta and rc tags as pre-releases.
   The job uses the built-in `GITHUB_TOKEN` with `contents: write`. It uploads the standalone
   archives and checksum file to a draft for the existing tag, verifies the complete set,
   then publishes the draft. Rerun a failed job to resume the draft upload.

The tag also serves indexed examples for `init --template` and `add`. An engine of this version
downloads its templates from the tag's source archive on GitHub. CI's `tools/check_examples.py`
uses Git's archive membership for the fixture it installs. Its `templates` check requires the
project file, declared workflow and bundled preset to survive `export-ignore`.
See [the template contract](spec/service.md#21-templates).

A published version can never be replaced. If something is wrong after publishing, fix it,
bump to a new version (for example `0.1.1`) and tag again.

### Then `grida`

`grida fx` reaches users only through a `grida` release ([spec/distribution.md](spec/distribution.md)
§4). Once `@grida/fx` is on npm, in [gridaco/grida](https://github.com/gridaco/grida): pin
`@grida/fx` in `packages/grida-cli/package.json` to exactly the new version, bump `grida`'s own
version with it, and merge; `grida`'s release workflow publishes it. A pin that names an
unpublished version cannot install, so this step always follows the FX publish. Before a host
contract change (`HOST_CONTRACT`), change `grida`'s launcher in the same pull request.

## Checking the published release

On a supported machine, after the run is green:

```sh
npm view @grida/fx dist-tags                # latest: 0.1.0
npm install -g @grida/fx
grida-fx --version                          # grida-fx 0.1.0
npx --yes @grida/fx --version               # the same, without installing

python3.12 -m venv fx-check                 # any Python 3.11 or later
fx-check/bin/pip install grida
fx-check/bin/python -m grida.fx --version   # grida-fx 0.1.0
```

Then start a project from a template, which downloads the tag's archive:

```sh
cd "$(mktemp -d)" && grida-fx init demo --template hello --json   # template.source is "release"
grida-fx add pet --json   # template.source is "release", workflow_entry is "workflows/pet.yaml"
```

- **Provenance:** each package's npm page shows its provenance, linked to the workflow run.
  PyPI shows each wheel's attestations on its file page.
- **Conformance:** to run the whole suite against the installed release, from a checkout:

  ```sh
  GRIDA_FX_PYTHON=fx-check/bin/python uv run --project python python conformance/run.py \
    --strict --invoker python --command "fx-check/bin/python -m grida.fx" \
    --js-sdk "$(npm root -g)/@grida/fx"
  ```

  The TypeScript cases install the `@grida/fx` that `--js-sdk` names (here the one
  `npm install -g` put in place) into their projects, and host their bodies on Node 24 or
  later: `node` on `PATH`, or the Node that `GRIDA_FX_NODE` names.
