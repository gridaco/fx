# Capabilities

A capability is a kind of paid call: `image.generate`, `agent.turn`, `mesh.rig`, and so on. This document defines, for each capability FX ships:
- its canonical request: the members, their types, and which are files;
- what an answer returns: files by name, with kinds, and `data`;
- the features and limits a route may declare.

How a provider's adapter turns a request into an exchange, and how it is billed, is [adapters.md](adapters.md). How the call is keyed is [identity.md](identity.md) §9.

## 1. Requests and answers

**Requests.**
- A request is a JSON object: the **canonical request** ([identity.md](identity.md) §9). Files are file values (`{"file": "<digest>"}`, [protocol.md](protocol.md) §3.2).
- A body's `ctx` call sends whatever members it gives. A paid built-in sends its params, without `vars`, then its input ports (§14). The member tables below list the members in that order; `agent.turn`, which no built-in sends, in the order of [protocol.md](protocol.md) §6.2, then `provider_options`.
- A paid built-in leaves out a param the step did not give and that has no default, and an input port without a value: neither is a member of the request. A param whose value is missing or `null` goes as `null` (§14; [protocol.md](protocol.md) §5.3 `params`). Absent and `null` are different requests, and so different call keys ([identity.md](identity.md) §9).
- A request MUST be checked against its capability right after its route's contract, before anything else ([adapters.md](adapters.md) §4 step 2). The engine checks it before an adapter FX ships or a project adapter ([adapters.md](adapters.md) §9) sees the call, and before a stand-in is asked ([protocol.md](protocol.md) §6.1), with these sentences:
  - A request that is not an object: `a request for <capability> is a JSON object`.
  - A member the capability does not define is refused: `<capability> takes no member <name>`.
  - Then each member, in the table's order:
    - A member whose value is `null` is absent. It stays in the call key, but no adapter reads it.
    - A required member that is absent: `<capability> needs <name>`.
    - A member of the wrong type: `<name> is <type>`. The type words are `text`, `a number`, `a whole number`, `true or false`, `an object`, `a list`, `a file`, `a list of files`, `files by name`, and `a JSON file or object`.
- Capability-wide value checks apply to every route as specified below. Other checks on member values belong to the route and are documented in its adapter's reference ([providers.md](providers.md) §2).
- **`provider_options`.** Every capability takes an optional object `provider_options`: parameters FX does not expose, by provider (`{"fal": {"seed": 7}}`). Only the adapter of the call's route reads a member, its provider's, and adds its parameters to what it sends, over the route's own `contract.provider_options` ([adapters.md](adapters.md) §8). The other members are carried and not read, so one step may give options for each provider it may run on. The request check holds it to an object; what is in it is its adapter's to refuse. It is part of the request, so of the call key, and is recorded with it: it never holds a credential.

In the tables below, a member's type is one of:
- `text`, `number`, `integer` (a number with no fractional part), `boolean`, `object` or `list`;
- `file` (a file value);
- `file[]` (a list of file values);
- `file{}` (an object of file values by name);
- `file | object` (a `json` file, or the JSON object inline).

**Answers.**
- An answer holds files by name, which the engine stores ([store.md](store.md) §3), and `data`: JSON, or `null`. It holds what the sections below name and nothing else.
- A section's *Every route's check* (or *Check*) holds on every route of its capability. The engine makes it on each answer of an adapter FX ships, after the adapter's own check ([adapters.md](adapters.md) §3.4), on each answer of a project adapter, after its shape ([adapters.md](adapters.md) §9), and on a stand-in's answer on a route FX has no adapter for ([protocol.md](protocol.md) §6.1, *Stand-in answers*). *A route's check* is its adapter's alone.
- A stand-in's answer ([protocol.md](protocol.md) §5.7), or a project adapter's ([adapters.md](adapters.md) §9), which no adapter FX ships shaped, is held to this before any other check ([protocol.md](protocol.md) §6.1, *Stand-in answers* and step 7), with these sentences, the first that applies winning:
  - a file a section below names is missing: `the answer holds no <name>`;
  - a file it does not name: `<capability> returns no file named <name>`;
  - a file of another kind than the one named (for `mesh.generate`, than `model/fbx` or `model/gltf-binary`): `<name> is <kind>, not <kind>`;
  - `data` that is not `null` where a section names none: `<capability> returns no data`;
  - `structured.generate` data that is not an object holding only `json`: `structured.generate returns its data as {"json": <value>}`;
  - `mesh.rig` data that is not `{"facts": {"riggable", "checked_rig_type", "advisory_override"}}` with the types §8 gives: `mesh.rig returns its data as {"facts": {"riggable", "checked_rig_type", "advisory_override"}}`.

  A file without a kind takes the kind named for it here; `mesh.generate`'s `model` takes the kind its bytes show (binary glTF or binary FBX by their signatures, else `model is neither binary glTF nor binary FBX`). The data of `video.generate` (§6) and `mesh.generate` (§7) is taken from the answer's file, so a stand-in answers `null` (`<capability>'s data is taken from its file: answer null`) and the engine writes it, `video.generate`'s from the clip's facts (`the answer's video is not a clip FX can read: <reason>` when they are refused). `agent.turn` data is left to the engine's check ([protocol.md](protocol.md) §6.2).
- A paid built-in maps an answer onto its outputs this way:
  - each output port takes the file of its name, else the first file whose kind's family matches the port's;
  - `fx/image.generate@2` takes the exact `image` and optional `preview` files by name. `fx/image.decompose@1` takes its `layers` output from the ordered names in `data.layers` (§15);
  - a declared `json` output takes `data.json`;
  - each member of `data.facts` becomes a node fact, and a string `data.verdict` becomes the fact `verdict`.

**Features.**
- A route declares the features it supports, in its table entry ([identity.md](identity.md) §7). A step's `requires:` names features of the capabilities its type calls. A name that is a feature of none of them is refused while planning: `<name> is not a(n) <capability>[ or <capability>] feature (spec/capabilities.md)`, followed by `; FX calls it <feature>` for a renamed feature ([providers.md](providers.md) §4). A capability without a section here (§13, or a project's own) is not checked this way. A known feature the step's route lacks is refused as `<route> does not support <features>`.
- **A step's own request implies features.** A step whose type is a capability (a built-in such as `fx/image.generate@1`) sends its with-values as the request, so the plan reads from them what its route must honour, besides what `requires:` names. For `image.generate` and `image.edit`:
  - `image_input` for a `references` list with an item;
  - `mask` for a `mask`;
  - `exact_size` for a `size` of `<W>x<H>`;
  - `alpha` for `background: transparent`, and `opaque_background` for `background: opaque`.

  A value the plan does not know yet (a step's output that is only a list as a whole, say) implies nothing. A feature the route lacks is refused as `<route> does not support <feature>` at `<w>.with.<member>`, once per feature, and not again for `requires:`. So a request the route's adapter would refuse is refused while planning, at $0. A call a node's body makes at run time is checked only before it is sent ([adapters.md](adapters.md) §4).
- **Input-picture limits.** A route may declare `max_input_pictures`, the most input pictures it takes in one call (`image` and `references`; a mask does not count). A step whose request would carry more is refused while planning, at `<w>.with.references`: `<route> takes at most <n> input pictures, not <count>`. The count is known while the list's length is, even when its pictures are not made yet.
- Each capability's section lists its features. Only those names have a meaning for it. A route in the built-in table ([providers.md](providers.md) §3) MUST declare only names from its capability's list, and only what its adapter honours.
- PNG generation and editing use the selected adapter's image controls. The Grok Build and generic OpenRouter and fal image adapters can convert a provider's raster result to PNG. Routes that serve SVG or GIF preserve the requested artifact's bytes (§2).

## 2. `image.generate`

A picture from a prompt.

| Member | Type | | |
|---|---|---|---|
| `prompt` | text | required | sent verbatim; the rendered template of a built-in |
| `size` | text | optional | `auto`, or `<W>x<H>` in pixels: an exact size the answer must have |
| `background` | text | optional | `auto` (the default), `opaque` or `transparent` |
| `output_format` | text | optional | `png`, `svg` or `gif`. Omission requests PNG and preserves the legacy canonical request. |
| `provider_options` | object | optional | parameters FX does not expose, by provider (§1) |
| `references` | file[] | optional | input pictures; a route without `image_input` refuses a non-empty list |

**Answer:** one file named `image` of kind `image/png`, `image/svg+xml` or `image/gif`, as requested, with `data: null`. An SVG answer may also supply a flattened PNG named `preview`.

**Every PNG answer's checks:**
1. the file is a PNG, by its kind and signature: `the answer is <kind>, not image/png`;
2. it decodes: `the image data is not decodable`;
3. an exact `size` matches: `the image is <w>x<h>, not <W>x<H>`;
4. `transparent`: the image has an alpha channel (the `has_alpha` fact): `the picture asked for as transparent has no alpha channel`; and a pixel that is not opaque (the `opaque` fact is false): `the picture asked for as transparent has no transparent pixels`. A background painted to look transparent, such as a checkerboard, is opaque;
5. `opaque`: every pixel is opaque (the `opaque` fact): `the picture asked for as opaque has transparent pixels`.

For SVG and GIF, use auto or omitted size and background in the standard request.
Routes can expose their own controls through `provider_options`. SVG validation reads
XML without external resource resolution. If supplied, the PNG preview must decode. A
preview alone fails the SVG request and is retained for inspection of the settled attempt.
GIF validation decodes the animation within limits. SVG and GIF delivery preserve the original bytes.

**Features:**

| Feature | Meaning |
|---|---|
| `text_to_image` | the route draws from the prompt alone |
| `alpha` | `background: transparent` is honoured: the answer has an alpha channel |
| `opaque_background` | `background: opaque` is honoured |
| `auto_background` | `background: auto` is honoured |
| `exact_size` | a `size` of `<W>x<H>` is honoured exactly |
| `custom_exact_size` | any `<W>x<H>` within the route's envelope is served, not only a fixed list of sizes |
| `flexible_size` | `size` may be absent or `auto` |
| `image_input` | the route takes input pictures: `references` |
| `png_output` | the route returns PNG |
| `svg_output` | the route returns SVG with `output_format: svg` |
| `gif_output` | the route returns GIF with `output_format: gif` |
| `maximum_quality` | the route asks for the model's highest quality |
| `authored_prompt_passthrough` | the prompt is sent verbatim, never rewritten |

**Limits a route may have:** an exact-size envelope or a fixed list of sizes, no transparency, no references, and a limit on the number of input pictures (§1). They are enforced as refusals (each adapter's reference, [providers.md](providers.md) §2), and while planning where §1 says. Of the routes FX ships, only Codex's and Grok Build's take references for `image.generate` (at most 5 and 3), so only they declare `image_input` for it.

**Pricing:** per call, in tiers by `size` ([identity.md](identity.md) §12; the built-in tiers are in [providers.md](providers.md) §3).

A known output format must be supported by the selected route. Existing routes that declare neither
SVG nor GIF support can serve the legacy PNG request. A route advertising either new format
declares `png_output` to opt into PNG. If the caller sets `output_format`, it owns the wire format.
A matching format default in the route contract is allowed. Request `provider_options` cannot set
the wire format alongside `output_format`. Planning checks known MIME mismatches at consuming inputs.
The engine checks the resolved request again before provider dispatch.

## 3. `image.edit`

A picture made from input pictures, optionally within a mask.

| Member | Type | | |
|---|---|---|---|
| `prompt` | text | required | |
| `size` | text | optional | as for `image.generate` |
| `background` | text | optional | as for `image.generate` |
| `provider_options` | object | optional | as for `image.generate` |
| `image` | file | required | the first input picture |
| `mask` | file | optional | which part of `image` may change: a PNG the size of `image` whose fully transparent pixels (alpha 0) mark the editable region. This is GPT Image's convention, which every route FX ships that takes a mask follows; adapters pass the mask through unchanged. It is a strong hint, not a protected region |
| `references` | file[] | optional | more input pictures, after `image` |

**Answer and check:** the file `image` (`image/png`), with `data: null`, and the PNG checks of §2.

**Features:**

| Feature | Meaning |
|---|---|
| `alpha` | as for `image.generate` |
| `opaque_background` | as for `image.generate` |
| `auto_background` | as for `image.generate` |
| `exact_size` | as for `image.generate` |
| `custom_exact_size` | as for `image.generate` |
| `flexible_size` | as for `image.generate` |
| `image_input` | the route takes input pictures: `image`, then `references` |
| `png_output` | as for `image.generate` |
| `maximum_quality` | as for `image.generate` |
| `authored_prompt_passthrough` | as for `image.generate` |
| `mask` | the route takes a `mask` |

**Limits a route may have:** an exact-size envelope or a fixed list of sizes, no transparency, no mask, and a limit on the number of input pictures. They are enforced as refusals (each adapter's reference, [providers.md](providers.md) §2), and while planning where §1 says. The routes FX ships take at most 16 input pictures (`image` and `references`; the mask does not count), Codex's at most 5 and Grok Build's at most 3, as each declares ([providers.md](providers.md) §3).

**Pricing:** as for `image.generate`, with a larger allowance for the input pictures ([providers.md](providers.md) §3).

## 4. `structured.generate`

A JSON value that meets a schema.

| Member | Type | | |
|---|---|---|---|
| `prompt` | text | required | |
| `system` | text | optional | a system prompt; blank means none |
| `matte` | text | optional | the colour pictures are flattened on when a route reduces them; `#ffffff` by default |
| `max_tokens` | integer | optional | at least 1; 16 000 by default |
| `provider_options` | object | optional | as for `image.generate` |
| `schema` | file \| object | required | a JSON Schema (draft 2020-12) whose root is an object |
| `context` | file[] | optional | pictures (`image/*`) are shown; any other file is read as UTF-8 text and appended to the prompt |

**Answer:** no files. `data` is `{"json": <value>}`.

**Every route's check:** the value meets `schema`, as given, not as a route reshapes it for its provider. The refusal is `<where>: <message>`, for the error at the smallest instance location.

**Features:**

| Feature | Meaning |
|---|---|
| `structured_output` | the provider is held to the schema while it answers |
| `image_input` | pictures in `context` are shown to the model |

## 5. `agent.turn`

One turn of the engine's agent loop ([protocol.md](protocol.md) §6.2). The engine builds every request of an agent run; a body may also send one itself, through `ctx.capability` ([protocol.md](protocol.md) §6.1).

| Member | Type | | |
|---|---|---|---|
| `system` | text | required | |
| `messages` | list | required | the transcript, windowed: `{"role": "user", "content", "images"?}`, `{"role": "assistant", "content", "tool_calls": [{"id", "name", "arguments": <canonical JSON text>}]}`, `{"role": "tool", "name", "tool_call_id"?, "content", "images"?}`; `images` are file values |
| `tools` | list | required | `[{"name", "description", "parameters": <JSON Schema>}]`, the engine's `submit` included |
| `tool_choice` | text | required | `auto` or `required` |
| `max_tokens` | integer | optional | at least 1 |
| `provider_options` | object | optional | as for `image.generate`; the engine's agent loop sends none ([protocol.md](protocol.md) §6.2), so an agent run's turns take only their route's `contract.provider_options`, and a body's own `agent.turn` call may carry its own |

**Answer:** no files. `data` is `{"text": <text>, "tool_calls": [{"id": <text>, "name": <text>, "arguments": <object>}]}`. The engine checks this shape ([protocol.md](protocol.md) §6.2).

**Features:**

| Feature | Meaning |
|---|---|
| `tool_use` | the model calls the request's tools |
| `image_input` | pictures in the transcript are shown to the model |

## 6. `video.generate`

A clip from a prompt and frames. A long job.

| Member | Type | | |
|---|---|---|---|
| `prompt` | text | required | |
| `duration` | number | optional | seconds; a route may take whole seconds only |
| `resolution` | text | optional | a route's tier name, such as `720p`, or `<W>x<H>` where a route takes an exact size |
| `aspect_ratio` | text | optional | such as `9:16` |
| `provider_options` | object | optional | as for `image.generate` |
| `first_frame` | file | optional | the opening frame; a route may require it, unless it declares `text_to_video` |
| `last_frame` | file | optional | the closing frame; needs `first_frame` |

An entry can publish binding-specific `video_limits` in [routes/v1](schemas/fx-routes-v1.schema.json).
It may declare an inclusive `min_duration` and `max_duration` or a discrete `durations` list,
all in whole seconds, plus supported `resolutions` and `aspect_ratios`. FX validates known
options before pricing and approval. Deferred options are checked once resolved, before file
approval or provider dispatch. A refusal identifies the field and the binding's allowed values.
An `openrouter-video` binding can name `contract.video_defaults` for absent or null options. The adapter and
forecast use those defaults. Unknown settings in pending work keep the applicable price range.
OpenRouter text-to-video requires a nonblank prompt of at most 8192 UTF-8 bytes.

**Answer:** the file `video` (`video/mp4`). `data` is `{"facts": {"width", "height", "duration_seconds", "fps"}}`, with numbers from the clip's file facts ([facts.md](facts.md)).

**A route's check:** the clip's size and duration against the request. The OpenRouter adapter also verifies portrait, landscape, or square output according to the effective aspect ratio. [fal](../crates/grida-fx-providers/src/fal/README.md) · [GG](../crates/grida-fx-providers/src/gg/README.md) · [OpenRouter](../crates/grida-fx-providers/src/openrouter/README.md#text-to-video)

**Features:**

| Feature | Meaning |
|---|---|
| `text_to_video` | the route draws from the prompt alone, without a `first_frame` |
| `first_last_frame` | both `first_frame` and `last_frame` are honoured |

**Pricing:** per second, in tiers by `resolution` ([identity.md](identity.md) §12).

## 7. `mesh.generate`

A 3D model from one image or named views of one subject. A long job.

| Member | Type | | |
|---|---|---|---|
| `face_limit` | integer | optional | the most faces |
| `quad` | boolean | optional | quad topology |
| `texture` | boolean | optional | a textured model |
| `pbr` | boolean | optional | PBR materials |
| `provider_options` | object | optional | as for `image.generate` |
| `views` | file{} | optional | pictures by view name; the multiview route takes `front` (required) and at least one of `back`, `left`, `right`, each PNG or JPEG |
| `image` | file | optional | one source image; the route must support `image_input` |

Exactly one non-null source is required, after the member type checks:
`mesh.generate needs exactly one of image or views`. An empty `views` object
still selects multiview input and is subject to the adapter's view checks.
The built-in's plan checks source selection and the route's `image_input` or
`multiview` feature, including when the selected file is a pending step output.
The Tripo adapter forwards an integer `face_limit` without a provider-specific
range check. The provider owns model and topology limits and reports a rejection
through its diagnostic. Local Tripo mesh encoding, provider-option and source
format refusals carry `source: adapter`, `phase: validate`.

**Answer:** the file `model`, whose kind is `model/fbx` or `model/gltf-binary`, taken from its bytes. `data` is `{"facts": {"model_kind": <kind>}}`.

**Features:**

| Feature | Meaning |
|---|---|
| `image_input` | the route takes one source `image` |
| `multiview` | the route takes several named views of the subject |
| `textured_mesh` | `texture: true` is honoured |
| `quad` | `quad: true` is honoured |
| `pbr` | `pbr: true` is honoured |

## 8. `mesh.rig`

A rigged model from an unrigged one. A long job.

| Member | Type | | |
|---|---|---|---|
| `rig_type` | text | optional | `biped` by default |
| `skeleton` | text | optional | the skeleton convention; `mixamo` by default |
| `allow_negative_check` | boolean | optional | rig a model the provider's free pre-check doubts; false by default |
| `provider_options` | object | optional | as for `image.generate` |
| `model` | file | required | `model/gltf-binary` |

**Answer:** the file `model` (`model/gltf-binary`). `data` is `{"facts": {"riggable": <boolean or null>, "checked_rig_type": <the check's answer or null>, "advisory_override": <boolean>}}`.

**Features:**

| Feature | Meaning |
|---|---|
| `biped` | `rig_type: biped` is served |
| `glb_input` | the route takes a `model/gltf-binary` model |
| `rig_check` | a free pre-check runs before the paid rig |

## 9. `music.generate`

A piece of music.

| Member | Type | | |
|---|---|---|---|
| `prompt` | text | required | structure and length are asked for in the prompt |
| `duration` | number | optional | seconds; part of the call key and of pricing, but no route FX ships sends it |
| `provider_options` | object | optional | as for `image.generate` |

**Answer:** the file `audio` (`audio/mpeg`), with `data: null`. **Check:** the MP3 signature.

**Features:** none.

## 10. `sound.generate`

A sound effect.

| Member | Type | | |
|---|---|---|---|
| `prompt` | text | required | |
| `duration` | number | optional | seconds; the model chooses when absent |
| `prompt_influence` | number | optional | 0 to 1 |
| `loop` | boolean | optional | a seamless loop; false by default |
| `provider_options` | object | optional | as for `image.generate` |

**Answer:** the file `audio` (`audio/mpeg`), with `data: null`. **Check:** not empty, MP3, the MP3 signature.

**Features:**

| Feature | Meaning |
|---|---|
| `exact_duration` | an explicit `duration` is honoured |

## 11. `speech.generate`

Spoken text.

| Member | Type | | |
|---|---|---|---|
| `text` | text | required | sent verbatim, delivery tags such as `[excited]` included |
| `voice` | text | required | the provider's voice id |
| `stability` | number | optional | 0 to 1 |
| `language_code` | text | optional | an ISO language code; `""` counts as absent |
| `max_chars` | integer | optional | the most characters, for pricing per thousand characters; never sent |
| `provider_options` | object | optional | as for `image.generate` |

**Answer:** the file `audio` (`audio/mpeg`), with `data: null`. **Check:** as for `sound.generate`.

**Features:**

| Feature | Meaning |
|---|---|
| `audio_tags` | bracketed delivery tags are performed, not spoken |
| `stability` | `stability` is honoured |

## 12. `background.remove`

A picture's subject on a transparent background.

| Member | Type | | |
|---|---|---|---|
| `provider_options` | object | optional | as for `image.generate` |
| `image` | file | required | |

**Answer:** the file `image` (`image/png`), with `data: null`. **Check:** a PNG by kind and signature.

**Features:** none.

FX ships an adapter for it on fal, but the built-in route table has no route for it yet ([providers.md](providers.md) §3).

## 13. Capabilities without an adapter

`vision.annotate`, `vision.review` and `structured.review` are declared by the standard library's annotator and judges, but FX ships no adapter for them. A call on one is `no_route`, unless its route's provider is declared with a project adapter that declares the capability ([adapters.md](adapters.md) §9).

## 14. The standard library

The paid built-ins send the requests above:
- every param except `vars`, then every input port, in the order the member tables list them;
- each name a member of its capability, with a type the member admits;
- not a param the step left out and that has no default, and not an input port without a value: these are absent from the request;
- a param whose value is missing or `null` as `null`, which an adapter reads as absent (§1).

A member is required exactly when the built-in requires it: an input port without `?`, or a param with no `default` that is not `x-fx-optional`. Each output port of a built-in names a file of its capability's answer, or is the `json` output that takes `data.json`.

The engine's tests hold the built-in catalog, and the engine's own table of capabilities, to this document.

`fx/image.generate@1` uses the PNG workflow interface. `fx/image.generate@2` exposes
`output_format` and an optional `preview` port. Its `image` port has the requested MIME kind
when the planner knows the format. The built-in omits an unset format from the canonical request.

## 15. `image.decompose`

Split one raster image into full-canvas layers in compositing order.

| Member | Type | | |
|---|---|---|---|
| `prompt` | text | optional | decomposition instructions |
| `provider_options` | object | optional | as for `image.generate` |
| `image` | file | required | raster PNG, JPEG, WebP or GIF |

**Answer:** at least two uniquely named files of kind `image/png`. The answer's `data` is
`{"layers": [<file name>, …]}`, which lists every file exactly once, back to front. All layers
must decode as PNGs and share canvas dimensions. The engine preserves alpha and order on the
`image/png[]` output `layers`. Providers can set their own request and response limits.

**Features:** none.

## 16. `text.generate`

Generate one plain-text response from a prompt.

| Member | Type | | |
|---|---|---|---|
| `prompt` | text | required | must contain a non-whitespace character |
| `system` | text | optional | system instructions. Blank means none |
| `provider_options` | object | optional | as for `image.generate` |

The answer holds the file `text` (`text/plain`), with `data: null`. `fx/text.generate@1` exposes
the file on `outputs.text`. The file contains the completed response and preserves its spacing
and line endings.

FX checks that the file decodes as UTF-8 under [identity.md §5](identity.md#5-text) and contains
a non-whitespace character.

**Features:** none.
