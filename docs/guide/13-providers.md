# AI providers

FX runs a workflow's own code with no provider at all. A step that calls an AI model (an image, a
clip, a 3D model, structured text) runs on a **route**, `model@provider`, and a live run needs
that provider's key, or its program for Codex and Grok Build. This page lists the ways to set one up and what each
one serves.

| Path | What you set up | What it serves | Who bills |
|---|---|---|---|
| No provider | nothing | your own code and the built-in local steps | nobody |
| [Your own Codex](#your-own-codex) | Codex, signed in to ChatGPT | images | your ChatGPT plan; $0 to FX |
| [Your own Grok Build](#your-own-grok-build) | Grok Build, signed in to a Grok subscription | images | your Grok subscription; $0 to FX |
| [Grida Gateway](#grida-gateway) | `GG_API_KEY` | text, agent turns, images, video, 3D models and rigs | your organization's Grida AI credits |
| [Your own keys](#your-own-provider-keys) | each provider's key | that provider's routes | each provider's account |
| [A provider FX does not ship](#a-provider-fx-does-not-ship) | a declaration in `fx.yaml`, and an adapter of your own unless it speaks OpenAI's chat API: a [community provider](15-community-providers.md) | its routes | the provider's account |

You can mix them: `fx.yaml` supplies defaults, and each step can choose its own model.
`grida fx doctor` says which keys FX found, where, and which routes a live run could
serve ([Running](05-running.md#keys-and-live-runs)).

## Choose a model and a provider

Keep the model for a capability under `routes`, and the provider you want to use under
`provider_preferences`:

```yaml
# fx.yaml
fx: project/v1
routes:
  image.generate: openai/gpt-image-2.5-sunburst
  structured.generate: openai/gpt-5.6-sol
provider_preferences:
  image.generate: openrouter
  structured.generate: gg
```

Changing the image preference to `openai` keeps the model and workflow unchanged. The catalog
maps its canonical model ID to that provider's native route. It must contain an unambiguous
binding for the model, provider and capability; FX does not guess from similar names or choose
a provider because a key happens to be available. A missing preference is a planning error.

Defaults do not force every node to use one model. A step can name another model, using that
capability's provider preference, or an exact `native-model@provider` route that overrides it:

```yaml
steps:
  reference:
    uses: fx/image.generate@1
    with: { prompt: A moss-green ceramic lantern. }
  alternative:
    uses: fx/image.generate@1
    route: imagegen@codex
    with: { prompt: A blue ceramic birdhouse. }
```

The reference uses the configured image model; the alternative uses Codex. Codex and Grok Build
remain distinct runtimes with their own supported settings, not aliases for a specific API
model. Existing qualified defaults and step routes work without `provider_preferences`.

A custom node calling one distinct capability uses the same step override, even if it calls
that capability several times. A node calling several capabilities uses each capability's
project default. Individual body calls do not choose a different route: use separate workflow
steps when two image calls need different models.

The workflow source project's defaults are overlaid by the project you plan from, independently
for model choices and provider preferences. This is project configuration, not an operating-system
home setting. Planning and `doctor <target>` share selection and prepare missing supported image
bindings; doctor without a target stays local. Metadata is not a provider health check.
Plan with the actual inputs to check required features and prices.
Resolving to the same concrete route preserves its call cache. A different model or provider
changes the plan and cannot silently replace the routing of an existing resumed run.

## No provider

FX is a workflow engine first. Your own nodes, in Python or TypeScript, the built-in local steps
(`image.resize`, `json.merge`, `package`, …) and file facts run with no key and without `--live`,
and a run of them is cached and recorded like any other. Without `--live`, a step that would call
a provider is refused for nothing, so you can build and test the rest of a workflow first, or
answer paid calls with [stand-ins](05-running.md#stand-ins-testing-without-a-provider).

## Your own Codex

With [Codex](https://developers.openai.com/codex) installed and signed in to your ChatGPT account,
the route `imagegen@codex` draws and edits images with no API key. Codex counts each image against
your plan; FX books it at $0, and a run whose calls are all on Codex needs no `--max-usd`.

It serves images only (`image.generate` and `image.edit`), and Codex picks the model and the
quality. Setup and caveats, sizes above all: [Images from your own Codex](12-codex.md).

## Your own Grok Build

With [Grok Build](https://x.ai/cli) installed and signed in to a Grok account whose subscription
includes image generation, the route `imagine@grok` draws and edits images with no API key. Grok
Build counts each image against your subscription; FX books it at $0, and a run whose calls are all
on Grok Build (or on it and Codex) needs no `--max-usd`.

It serves images only (`image.generate` and `image.edit`), opaque ones, and Grok Build picks the
model and the size. Setup and caveats: [Images from your own Grok Build](14-grok.md).

## Grida Gateway

One key serves every route on Grida Gateway (`@gg`). Create it at
[console.grida.co](https://console.grida.co/_/ai-gateway), where you also add credits and see
what each call was charged, then set it:

```sh
GG_API_KEY=…
```

in the environment or your project's `.env` (keep it out of version control). With saved-key
support in FX, you can also save it with `grida ai providers configure gg` on macOS and Linux.
See [Keys and live runs](05-running.md#keys-and-live-runs).

FX books a GG call at what GG charged for it. See the
[GG adapter reference](../../crates/grida-fx-providers/src/gg/README.md).

The key needs both scopes, `text` for text and agent steps and `media` for everything else.
GG's own API reference, written for people and agents alike, is
[gateway.grida.ai/llms.txt](https://gateway.grida.ai/llms.txt): key scopes, credits, spending
caps and limits.

GG serves text and agent turns, images, video, and 3D models and rigs. It does not serve sound,
speech or music: those routes need their provider's own key (below).

## Your own provider keys

Every other route takes its provider's key under its usual name. Set only the ones your routes use;
a missing key refuses only the calls that need it, before anything is sent.
On macOS and Linux, FX builds with saved-key support also read eligible OpenRouter, fal, Tripo,
and ElevenLabs keys saved by `grida ai providers configure <provider>`.

| Provider | Variable | Built-in routes for | Get a key |
|---|---|---|---|
| OpenAI | `OPENAI_API_KEY` | images | [platform.openai.com](https://platform.openai.com/api-keys) |
| OpenRouter | `OPENROUTER_API_KEY` | text, agent turns, images, music | [openrouter.ai](https://openrouter.ai/settings/keys) |
| fal | `FAL_KEY` | images, video | [fal.ai](https://fal.ai/dashboard/keys) |
| Tripo | `TRIPO_API_KEY` | 3D models and rigs | [platform.tripo3d.ai](https://platform.tripo3d.ai/api-keys) |
| Meshy | `MESHY_API_KEY` | 3D models and rigs | [Meshy API keys](https://www.meshy.ai/settings/api-keys) |
| ElevenLabs | `ELEVENLABS_API_KEY` | sound effects, speech | [elevenlabs.io](https://elevenlabs.io/app/settings/api-keys) |

`OPENAI_BASE_URL`, `OPENROUTER_BASE_URL`, `FAL_BASE_URL`, `ELEVENLABS_BASE_URL` and `GG_BASE_URL`
point a provider at another address, such as a proxy. How FX reads keys and the `.env` file:
[Keys and live runs](05-running.md#keys-and-live-runs). A provider FX does not ship is declared
in `fx.yaml` with the variables of its own key and address
([below](#a-provider-fx-does-not-ship)).

## The built-in routes

| Capability | Grida Gateway | Codex, Grok Build | Your own keys |
|---|---|---|---|
| `structured.generate`, `agent.turn` | ✓ | | OpenRouter |
| `image.generate`, `image.edit` | ✓ | ✓ | OpenAI, OpenRouter, fal |
| `video.generate` | ✓ | | fal |
| `mesh.generate`, `mesh.rig` | ✓ | | Tripo, Meshy |
| `music.generate` | | | OpenRouter |
| `sound.generate`, `speech.generate` | | | ElevenLabs |

Use `latest@meshy` for image or multiview mesh generation and `rig@meshy` to rig a GLB. Meshy
rigging does not run a pre-check. Use a T- or A-pose humanoid facing +Z for biped rigging.

The routes themselves, with their models and planning prices, are in FX's built-in route table:
`grida fx nodes <type>` lists a capability's routes, and `grida fx doctor` says which ones a live
run could serve. A project can add or restate routes in its own `route_tables:`
([where prices come from](04-cost-and-cache.md#before-spending-the-plan)). An entry that
`extends:` a built-in route states only what differs, a price say, and keeps the rest, contract
included; restating the same route this way keeps its identity, so its cached results stay
([route tables](05-running.md#name-a-run-or-continue-it)).

A route's `contract` names the adapter that serves it, as `adapter` and `adapter_behavior`
([providers.md §2](../../spec/providers.md#2-the-built-in-adapters)), and the name picks the
adapter: a provider may have more than one for a capability. On a provider and capability FX
serves, FX fills in what a project route's contract leaves out: the provider's default for the
capability as `adapter`, and the `adapter_behavior` of the adapter the contract names. So such a
route always names its adapter. A contract that names an adapter FX does not have is served by
none: `grida fx doctor` says `no adapter`, and a live call on it is refused. Every adapter checks
its behaviour: up to 0.6.1, fal's and Tripo's checked only `adapter`, and served a route that
named another `adapter_behavior`.

## Image formats and layers

Set `output_format: svg` or `output_format: gif` on an `fx/image.generate@2`
workflow step. Select a project route with the `svg_output` or `gif_output`
feature and an adapter that delivers the format. Read the file on
`outputs.image`. An SVG route may also return a PNG on `outputs.preview`.
An animated GIF keeps its original frames and timing. Omit the format for PNG.

`fx/image.decompose@1` accepts one raster image and returns individually
addressable PNGs at `outputs.layers`. The list runs back to front and each layer
has the same canvas dimensions. CLI delivery and the Python and JavaScript run
APIs preserve that order.

To use fal's Nano Banana 3 SVG or decomposition endpoints, copy the managed
adapter into your project as `adapters/fal_media.py`. It uses the engine's queue
and download transport. Both endpoints accept PNG, JPEG and WebP inputs.
Decomposition also accepts GIF. Each call limits combined downloads to 64 MiB.
[Managed fal adapter source](../../fixtures/image-outputs/fal_adapter.py)

Add the provider and route table to your project. Set `FAL_MEDIA_KEY` in the
environment or project `.env`. It can hold your existing fal key.

```yaml
# fx.yaml
fx: project/v1
route_tables: [routes.yaml]
providers:
  fal_media:
    credential: { variable: FAL_MEDIA_KEY, scheme: Key }
    base_url: { default: "https://queue.fal.run" }
    download_hosts: [fal.media, "*.fal.media"]
    adapter: adapters/fal_media.py#fal_media
```

```yaml
# routes.yaml
fx: routes/v1
routes:
  - capability: image.generate
    route: google/nano-banana-3/svg-layering@fal_media
    features: [text_to_image, image_input, svg_output]
    max_input_pictures: 14
  - capability: image.decompose
    route: google/nano-banana-3/layer-decomposition@fal_media
```

Use a qualified route from the table on the corresponding workflow step. Run
`grida fx plan WORKFLOW --check` to validate the route and format before
spending. An unpriced route reports an unknown forecast. Live runs use the
normal approval and spending ceiling. [Running and costs](05-running.md)

## A model FX does not list

If a selected GG or OpenRouter `image.generate` or `image.edit` binding is missing locally,
FX reads that provider's metadata before the offline planner runs. It admits the model only
when the installed adapter supports its image interface and the metadata supports its requested
features. There is no import or manual synchronization step, and discovery never generates
an asset or authorizes spending.

Model execution facts and cost forecasts are independent. Compatible metadata resolves with
unknown cost when no applicable estimate exists. Shipped or authored prices and supported
flat per-output-image OpenRouter tariffs remain useful forecasts; scenario examples apply
only when their assumptions fit the request. Use `--require-estimates` to require coverage.
An explicit `price.cap_usd` remains an optional reservation allowance. Generation still needs
approval and a ceiling; unpriced calls reserve remaining applicable budget and unreported
charges book that reservation in full while actual cost stays unknown.

The optional metadata cache under `.fx/models/` is fresh for one hour. With
`GRIDA_FX_NETWORK=off`, FX sends no lookup and may use older cached metadata. It can also use
older metadata after a transient lookup failure, but not after an explicit missing-model
response. Without cached facts or an authored route, a new model cannot resolve offline.
The cache contains sanitized routes, no keys or raw provider responses. SDK plans retain
their resolved model data, so running a plan does not depend on this cache or rediscover models.

Your route tables remain authoritative and independent: automatic discovery does not replace
a binding or run with explicit `--routes`. Other providers and capabilities still use route
tables. On a provider FX speaks, a route of your own is enough when an existing adapter
supports its interface. Name the provider's native model, and give a cap when you do not know
its price:

```yaml
# routes/models.yaml, listed under route_tables: in fx.yaml
fx: routes/v1
routes:
  - capability: image.generate
    route: acme/img-a@openrouter        # made up: any image model OpenRouter serves
    price: { cap_usd: 0.20 }            # each call holds $0.20 and is booked at what OpenRouter reports
    features: [image_input]
    max_input_pictures: 8
  - capability: image.edit
    route: acme/img-a/edit@fal          # made up: fal's edit endpoint of a model
    price: { cap_usd: 0.20 }
    contract:
      provider_options: { fal: { seed: 7 } }
```

An optional `model_id` on either entry gives its canonical ID for unqualified selection with a
provider preference. Without it, unqualified selection matches the native model exactly.
The concrete qualified route and adapter contract still determine identity; adding this
selection metadata does not invalidate existing cached calls.

- **OpenRouter and fal images.** A route whose `contract` names no `adapter` gets FX's generic
  image adapter for the provider. It sends what the provider's image models share, the prompt and the input
  pictures, then your `provider_options`, and nothing FX chose for one model: no size, quality or
  background. The picture it gets back becomes a PNG, the same pixels. On fal the model is the
  endpoint id as fal publishes it, the generate endpoint for `image.generate` and the edit
  endpoint for `image.edit`. An exact `size`, a `mask` or a transparent `background` is refused
  before anything is sent: leave it out and give the model's own parameter in `provider_options`
  ([Parameters FX does not expose](#parameters-fx-does-not-expose)).
- **GPT Image.** The built-in OpenRouter and fal image routes name GPT Image's own adapters,
  which send what FX chose for it: maximum quality, its exact sizes and, on OpenRouter, its
  moderation. A route that `extends` one of them keeps that adapter, so extend one for a GPT
  Image model FX does not list, and declare a route whose contract names no adapter for any other
  model.
- **OpenRouter text.** A new model id is enough for structured output and agent turns: the route
  gets FX's OpenRouter chat adapters, which send the model, the messages and a strict JSON schema
  (or strict function tools). A route's `contract.request_policy` may pin OpenRouter's routing and
  reasoning effort, as the built-in `openai/gpt-6-astra@openrouter` route does
  ([OpenRouter's reference](../../crates/grida-fx-providers/src/openrouter/README.md)).
- **GG.** A new model id is enough for images, video, structured output and agent turns: GG
  checks each model's own request. A 3D route also names GG's `endpoint` in its `contract` (and a
  rig route may name a `check_endpoint`), as the built-in GG 3D routes do. GG image edits take at
  most the pictures the route declares (`max_input_pictures`, 16 on the built-in route).
- **fal video.** A video route of your own on fal draws the `resolution` tiers its price names and
  up to its `max_units` seconds; a capped route, whose price states neither, draws `360p`, `720p`,
  `1080p` and `4k`, from 3 to 10 seconds. It needs a first frame unless it declares the feature
  `text_to_video` (`features: [text_to_video]`), for a model that draws from the prompt alone.
  A new workflow plan on the built-in route reports a missing first frame before forecasting.
  The adapter sends the built-in route's request (`image_url`,
  `end_image_url`, a whole-number `duration`, `aspect_ratio`, `resolution`), so it fits only a
  fal endpoint that takes that shape.

Each adapter's reference lists what it sends and refuses
([providers.md §2](../../spec/providers.md#2-the-built-in-adapters)).

## A provider FX does not ship

A provider FX does not ship is a **community provider**: your project declares it in `fx.yaml`,
under `providers:`, by the name its routes give it (`<model>@acme`), with the variable its key
comes from, its address and the hosts its results may be downloaded from. Then it needs one of:

- **`family: openai-compatible`**, for a server that speaks the OpenAI Chat Completions API, a
  model server on your machine included: FX's own adapters serve its `structured.generate` and
  `agent.turn` routes, with no code of yours;
- **`adapter: <path>#<name>`**, for any other provider: an adapter you write in Python or
  TypeScript, a module of the project that turns FX's request into the provider's and its answer
  into FX's.

```yaml
# fx.yaml
fx: project/v1
providers:
  acme:
    credential: { variable: ACME_API_KEY }   # sent as authorization: Bearer <key>
    base_url: { variable: ACME_BASE_URL, default: "https://api.acme.test/v1" }
    family: openai-compatible                # or adapter: adapters/acme.py#acme
```

FX reads its key from the environment or `.env` as it reads its own, redacts it, and books its
calls in dollars against your ceiling, at a price or a cap its routes give; `grida fx doctor`
lists it (`provider  acme api.acme.test ACME_API_KEY missing`). FX keeps the checks, the
retries, the cache and the record, as for its own providers.
[Community providers](15-community-providers.md) is the whole job: the declaration and its
refusals, routes for it, the OpenAI-compatible family, writing an adapter in Python and in
TypeScript, checking it offline, identity, sharing it, and its limits.

## Parameters FX does not expose

A provider often takes parameters FX has no setting for: a seed, a style, a safety switch. Give
them in `provider_options`, by provider, on a step or in a route's `contract`:

```yaml
steps:
  facts:
    uses: fx/structured.generate@1
    with:
      prompt: Name a colour.
      schema: ./schemas/colour.json
      provider_options:
        openrouter: { seed: 7 }
```

- **Only the provider the call runs on reads its member.** The others are kept, so a step that may
  run on several routes can give each provider its own. The parameters go in the request after
  FX's own, as the provider's API names them.
- **A route can carry them too**, in its `contract` (`contract: { provider_options: { openrouter:
  { seed: 7 } } }`). A step's parameter replaces the route's of the same name, and adds the rest.
  An agent's turns take only their route's, since FX builds each turn's request itself.
- **FX's own settings stay FX's.** A parameter FX sets itself (`prompt`, `model`, `n`, `stream`,
  …) is refused before anything is sent, at $0, and so is a file: send files through the
  type's inputs. Each provider's list is in its adapter's reference
  ([providers.md §2](../../spec/providers.md#2-the-built-in-adapters)). Codex and Grok Build take
  none.
- **Options are part of the call.** Another value is another paid call, and the route's are part of
  its identity. They are recorded with the run, so never put a key in them: keys come only from the
  environment or `.env`.
- **What the provider does with them is the provider's.** Beyond those refusals, FX does not
  check a parameter's name or value: a provider that refuses it fails the call, and one that
  changes its answer so FX's checks refuse it fails the attempt, billed.
