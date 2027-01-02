# Nodes

A node type is one kind of work. You use built-in ones by name. When none fits, write your own in
[Python](#writing-a-node-type-in-python) or [TypeScript](#writing-a-node-type-in-typescript), or in
[any language](#other-languages) that speaks the node protocol. A provider FX does not ship is
served by an [adapter](#adapters-a-provider-of-your-own), project code of the same kind.

## Built-in node types (`fx/...`)

Every built-in type is declared, so a workflow using it plans and prices. A type marked
**planned** has no body (or, for a paid type, no route) yet: it plans, and runs once that lands.

**Generation** (paid; each needs a route):

| Type | Inputs and settings → output |
|---|---|
| `image.generate@1` | `prompt`, `size`, `background` → `image`. It also takes `references`, input pictures to draw from: of the built-in routes, only `imagegen@codex` (up to 5) and `imagine@grok` (up to 3) accept them, and so does a route of your own on OpenRouter that declares `image_input` ([AI providers](13-providers.md#a-model-fx-does-not-list)); on the other routes, use `image.edit@1`. |
| `image.edit@1` | `image`, `mask` (a PNG the size of `image`: fully transparent pixels mark where it may change; a strong hint, not a guarantee), `references`, `prompt`, `size`, `background` → `image` |
| `text.generate@1` | `prompt` and optional `system` instructions → `text` (`text/plain`) |
| `structured.generate@1` | `prompt`, `system`, `context` (text, json and images; images are reduced and flattened onto `matte:`, white by default), `schema`, `max_tokens` → `json` |
| `video.generate@1` | `prompt`, `first_frame`, `last_frame`, `duration`, `resolution`, `aspect_ratio` → `video` |
| `speech.generate@1` | `text` (delivery as audio tags, `[whispering] ...`), `voice`, `stability`, `language_code`, `max_chars` → `audio` |
| `sound.generate@1` | `prompt`, `duration`, `prompt_influence`, `loop` → `audio` |
| `music.generate@1` | `prompt`, `duration` → `audio` |
| `mesh.generate@1` | exactly one of `image` or `views` (pictures by side: `front` and at least one of `back`, `left`, `right`), `face_limit`, `quad`, `texture`, `pbr` → `model` |
| `mesh.rig@1` | `model`, `rig_type`, `skeleton`, `allow_negative_check` → rigged `model` (binary glTF) |
| `background.remove@1` | `image` → `image` with alpha (**planned**: FX can call fal for it, but ships no route yet; a route in your own table makes it run) |

For a minimal description-to-model pipeline, use
[text-to-3D](../../examples/text-to-3d/). Its Python builder,
`generate_3d_asset(text: str)`, generates one reference image on OpenRouter and
passes it to `P2-20260801@tripo` as `image`. The project explicitly uses
`OPENROUTER_API_KEY` and `TRIPO_API_KEY`. Its two outputs retain the reference
image and model for inspection. Single-image generation needs a route with
`image_input`; the built-in GG mesh route supports named views only.

- **A prompt may be a template file** (`prompt: ./prompts/draw.md`), rendered with the step's
  `vars:` and the workflow's `inputs`.
- **Some calls are long provider jobs** (video, rigging). FX submits once, polls, and after a
  crash collects instead of submitting again.
- **Length-priced calls** (speech by characters, music by seconds) are priced from `max_chars` or
  `duration` when the text isn't known yet.
- **Every generation type also takes `provider_options`**, parameters FX does not expose, by
  provider: only the provider the call runs on reads its own
  ([Parameters FX does not expose](13-providers.md#parameters-fx-does-not-expose)).

**Judges and annotators** (see [Annotations and judges](06-annotations-and-judges.md); the free
ones are local and run on Python):

| Type | What it does |
|---|---|
| `image.check_alpha@1` | free: is the picture transparent where it should be (`expect: transparent`), or fully opaque (`expect: opaque`) |
| `image.check_size@1` | free: is the picture `width` × `height` |
| `vision.annotate@1` | **planned:** `image` or `images`, a `prompt`, optional `shapes`, `fields` and `grounding` → `annotations` |
| `vision.review@1` | **planned:** `image` or `images`, a `question` (a template) or `criteria`, optional `report`, `review_size` and `feedback` (marks from an earlier take) → `annotations`, a `mask`, and a verdict |
| `structured.review@1` | **planned:** `subject` (json), a `rubric` file, a `question` or `criteria`, and optional `context` files → a verdict, with per-criterion reasons |
| `audio.check_duration@1` | **planned:** is the clip between `min_s` and `max_s` |

**Media** (local and free)

- [`image.encode@1`](#export-a-still-png-as-webp) runs in the engine. It takes a still PNG and returns a WebP.
- Image processing with [Python](01-getting-started.md#when-fx-needs-python) includes `resize` (`longest_side`, or `width` and `height`), `crop` (`box`, `padding`, or a
  `region` from annotations), `pad` (`width`, `height`), `mirror_repeat` (`axis`: `x`, `y` or
  `xy`);
- **planned:** image `compose`, `key` (chroma), `sheet`, `contact_sheet`; video `probe`, `frames`,
  `encode`; audio `normalize`, `trim`, `concat`, `mix`; annotations `mask`, `filter`.

**Plumbing** (local, free; all but `select` run on Python):
- `select@1`: the first of `first_of` that exists and wasn't rejected (it runs in the engine);
- `json.merge@1`: `documents` → one `json`;
- `package@1`: lay results out by destination path (`files`) beside a `manifest` you write in YAML;
  it returns both;
- `files.copy@1`: `file` → `file`.

`grida fx nodes` lists every type. `grida fx nodes speech.generate` shows one type's settings,
outputs and the routes that can serve it.

### Export a still PNG as WebP

Use `fx/image.encode@1` after a generation or edit. Choose `format: webp`
for lossless color. Add `quality: 85` for lossy color, with any whole number
from 0 to 100. Even 100 selects lossy compression. Both modes preserve
dimensions and transparency. You can use the WebP as another step's input.

This complete workflow also works with a PNG you already have. Save it as
`export.yaml` in your project.

```yaml
fx: workflow/v1
id: export
title: Export a still
inputs:
  source: {type: file, kind: image/png}
steps:
  encode:
    uses: fx/image.encode@1
    with:
      image: ${{ inputs.source }}
      format: webp
outputs:
  image: ${{ steps.encode.outputs.image }}
```

```sh
grida fx run export.yaml --source kite.png --run runs/kite --no-view
grida fx inspect runs/kite --verify
```

The file is at `runs/kite/outputs/image.webp`. From Python or JavaScript,
run the same workflow with a `source` input and read `result.outputs.image`
(`result.outputs["image"]` in Python). Its kind is `image/webp`.

In a workflow that already produces a PNG, replace `${{ inputs.source }}`
with `${{ steps.draw.outputs.image }}` and use your step name in place of
`draw`. Changing only the quality lets FX reuse the original generation.
[Try a complete example with a stand-in.](../../conformance/image-encode/in/)

Use a single PNG still with up to 8 bits per sample. FX refuses animation,
16-bit samples and images over the [size limits](../../spec/image-encode.md).
The WebP omits metadata such as orientation and color profiles.

### Generate a text file

`fx/text.generate@1` takes a nonblank prompt and optional system instructions. It saves the
UTF-8 response to `outputs.text`, preserving whitespace and line endings. A workflow can
pass that file to later steps or deliver a copy under a named output.

Use a [project adapter](#adapters-a-provider-of-your-own) that declares `text.generate` for
live calls. The [provider-free fixture](../../conformance/text-generate/in/) includes a route
and stand-in. Copy the fixture into a project folder and run from that folder.

```sh
grida fx plan draft --check
grida fx run draft --stand-in stand_in.py#answer --deliver draft=draft.txt --no-view
```

## Writing a node type in Python

```python
# nodes/mirror.py
from grida.fx import node, Ctx
from PIL import Image, ImageOps


@node(
    "mirror_repeat",
    inputs={"image": "image"},
    params={"axes": ("x", "y", "xy")},
    outputs={"image": "image/png"},
)
def mirror_repeat(ctx: Ctx) -> dict:
    src = ctx.read.image("image")  # a PIL image of the staged input
    out = Image.new(src.mode, (src.width * 2, src.height))
    out.paste(src, (0, 0))
    out.paste(ImageOps.mirror(src), (src.width, 0))
    return {"image": ctx.out.png(out)}  # FX validates, stores and records it
```

Use it from a workflow with `uses: ./nodes/mirror.py#mirror_repeat`. Helper modules import from
the project root: `from nodes.seams_math import wrap_seam_error`.

What you do and don't do in a node:

- **Do:** read what you declared, do the work, return the declared outputs.
- **Don't:** write files outside `ctx`, read files you didn't declare, call providers directly (use
  capabilities, below), retry, cache, or record provenance. FX does all of that.
- **Outputs must match the declaration.** Returning an undeclared output, or omitting a declared
  one, fails the step. An optional output (`"image?"`) may be omitted, or returned as `None`.

`def` or `async def` both work.

### Declaring a node

```python
@node(
    "layer_repaint",                       # the type name, unique in your project
    inputs={"image": "image", "refs": "image[]", "lines": "audio{}", "spec": "json?"},
    params={"opaque": bool, "strength": float, "labels": list, "options": dict},
    outputs={"image": "image/png", "report": "json"},
    calls={"image.edit": 1},               # paid calls it makes, at most, per run (priced by plans)
    resources=["prompts/seam.md"],         # project files this node reads
    tools=["ffmpeg"],                      # external programs; checked by doctor and by plans
    version=None,                          # see Versions
)
```

**Input shapes:**

| Notation | Meaning |
|---|---|
| `"image"` | one file |
| `"image[]"` | a list |
| `"image{}"` | a keyed collection: an ordered `{key: file}` |
| a trailing `?` | optional, `None` when absent |

**Params** are any JSON value: `int`, `float`, `bool`, `str`, `list`, `dict`, a tuple of allowed
values, or a JSON Schema dict.

### What `ctx` gives you

| | |
|---|---|
| `ctx.read.image(name)`, `.json(name)`, `.text(name)`, `.annotations(name)`, `.bytes(name)` | read a declared input (`.image` returns PIL) |
| `ctx.inputs[name]` | the file itself: `.path`, `.kind`, `.digest`, `.key`, `.facts` (its file facts, computed by FX: `bytes`, `kind`, and for images `width`, `height`, `has_alpha`, `opaque`; for WAV audio `duration`; for MP4, WebM and Matroska video `width`, `height`, `fps`, `duration`, `frames`, `has_alpha`) |
| `ctx.params` | your settings, typed |
| `ctx.out.png(img)`, `.json(obj)`, `.text(s)`, `.bytes(data, kind)` | produce an output value to return. FX writes a JSON value itself, in one canonical layout, so every SDK writes the same bytes. |
| `ctx.out.path(name)` then `ctx.out.file(path)` | for tools that write a file themselves: get a path, then return it |
| `ctx.work_path(name)`, `ctx.state` | scratch space and state for this node's run (tools, agents) |
| `ctx.fact(name, value)` | report a node fact, a small value about this result: a score, a verdict, a measurement. Workflows read it as `steps.<name>.facts.<fact>` in `if:` and judges, and `grida fx inspect` shows it. |
| `ctx.annotate(shape=…, label=…, color=…, tag=…, **fields)` | add a mark to this node's `annotations` output |
| `ctx.capability(...)`, or typed: `ctx.image_generate(...)`, `ctx.image_edit(...)`, `ctx.structured_generate(...)` | a paid call through FX: routed, priced, budgeted, retried by the engine, recorded, call-cached. Results give files (`result.image`) and conveniences (`result.pil()`). |
| `ctx.agent(...)` | a tool-using model loop (below) |
| `ctx.tool("ffmpeg").run([...argv])` | an external program you declared, run in a session of its own and stopped with everything it started at a timeout |
| `ctx.prompt(path, **vars)` | render one of your declared `resources` with `${{ }}` |
| `ctx.progress(text, fraction)` | shown live by `grida fx run` |
| `ctx.cancelled` | check it in long loops; FX also stops you at the step timeout |
| `raise ctx.fail(message)` | a broken result: the step fails with your message (not a take) |

### Paid calls inside your node

```python
@node(
    "layer_repaint",
    inputs={"image": "image"},
    outputs={"image": "image/png"},
    calls={"image.edit": 1},
    resources=["prompts/seam.md"],
)
async def layer_repaint(ctx: Ctx) -> dict:
    seam = make_seam_mask(ctx.read.image("image"))
    result = await ctx.image_edit(
        image=ctx.inputs["image"],
        mask=ctx.out.png(seam),
        prompt=ctx.prompt("prompts/seam.md"),
    )
    return {"image": result.image}
```

- **Declare what you call.** `calls={"image.edit": 1}` says the most calls of each capability one
  run of the node makes. The plan prices the node from it, and a call you did not declare fails
  the step instead of spending.
- **Every capability call is kept by its request.** If your node runs again with an identical
  request (same prompt, same input bytes, same route, same take), the answer comes from the cache
  and nothing is billed. That's why editing your node's code is safe; see
  [Cost](04-cost-and-cache.md).
- **Don't retry a capability call yourself.** The engine is its only retry owner: at most 6
  attempts, each one reserved, recorded and settled
  ([The workflow file](02-workflow-file.md#judges) has the three kinds of failure).
- **Calling a provider your own way** (an HTTP API FX doesn't know) is possible. Declare
  `retry="engine"` and FX runs your node again after it raises an exception, at most 6 runs in
  all; calls an earlier run completed come from the cache. A node that failed with
  `ctx.fail(...)`, through a paid call that failed or was refused, or by running past its
  `timeout:` is never run again. FX cannot price or hold a call it does not route, so
  the plan and the ceiling don't see it; declaring its price is planned. Prefer a capability when
  one exists.
- **Errors that won't change on retry** (an unknown voice, invalid settings) fail at once. They are
  not retried.

### Judges you write

Declare `judge=True`: the node must then report a `verdict` fact, and the plan can check, offline,
that every `judges:` step really is a judge. A judge may have outputs too.

```python
@node(
    "loops_already", inputs={"image": "image"}, outputs={"annotations": "annotations?"}, judge=True
)
def loops_already(ctx: Ctx) -> dict:
    err = seam_error(ctx.read.image("image"))
    ctx.fact("seam_error", err)
    if err >= 0.02:
        ctx.annotate(
            shape="box", box=[0.97, 0.0, 1.0, 1.0], label=f"visible step at the seam ({err:.3f})"
        )
    ctx.fact("verdict", "accept" if err < 0.02 else "reject")
    return {}
```

### Agents

```python
from grida.fx import Ctx, ToolReply, node, tool


def blender(ctx: Ctx, script: str, *args: str) -> None:
    ctx.tool("blender").run(["--background", "--python", script, "--", *args])


@tool
def rotate(ctx: Ctx, degrees: float) -> str:
    """Rotate the mesh around its vertical axis."""
    blender(ctx, "blender/rotate.py", str(ctx.state["mesh"]), str(degrees))
    return "rotated"


@tool
def render_views(ctx: Ctx) -> ToolReply:
    """Render front, side and top views."""
    folder = ctx.work_path("views")
    folder.mkdir(parents=True, exist_ok=True)
    blender(ctx, "blender/render_views.py", str(ctx.state["mesh"]), str(folder))
    return ToolReply("front, side and top", images=sorted(folder.glob("*.png")))


@node(
    "orient",
    inputs={"mesh": "model"},
    outputs={"mesh": "model"},
    calls={"agent.turn": 30},
    tools=["blender"],
    resources=["prompts/orient.md", "blender/rotate.py", "blender/render_views.py"],
)
async def orient(ctx: Ctx) -> dict:
    ctx.state["mesh"] = ctx.inputs["mesh"].copy_to(ctx.work_path("mesh.glb"))
    agent = ctx.agent(system=ctx.prompt("prompts/orient.md"), tools=[rotate, render_views])
    await agent.run("Stand the character upright, facing +Y, feet on the ground.", max_steps=30)
    return {"mesh": ctx.out.file(ctx.state["mesh"])}
```

- **Declare the turns:** `calls={"agent.turn": 30}` bounds the agent, and the plan prices it from
  that. `routes:` in `fx.yaml` (or the step's `route:`) picks the model for `agent.turn`.
- **Your tools run on your machine.** A tool returns text, or a `ToolReply` when the model should
  see pictures too. Each model turn is a paid capability call: priced, budgeted, recorded and kept
  by request, so a resumed run replays the turns it already paid for.
- **A structured answer:** `agent.run(..., submit=schema, check=fn)` gives the agent a `submit`
  tool; the run ends with the answer your `check` accepts.

### External programs

```python
tools = ["blender", "ffmpeg"]
```

What that gets you:
- `grida fx doctor` checks that the tools exist, and a run refuses to start, before any spend, when
  a step that may run declares one that is missing.
- `GRIDA_FX_TOOL_<NAME>` points at a particular build
  (`GRIDA_FX_TOOL_BLENDER=/opt/blender/blender`); otherwise the tool is found on `PATH`.
- Recording each tool's exact version with its results, and version constraints
  (`"blender>=5.2"`), are planned.

Scripts you pass to a tool (`blender/rotate.py`) are declared `resources`, so they count as part
of the node.

### Versions

Every node type has an identity, and results are kept per identity. For a node type in your
project you choose how that identity is set:

- **Omit `version`** (the default for your own nodes): the identity follows your source. "Source"
  means:
  - the node's module;
  - the project modules it imports;
  - the files of a package you list under `sources:` in `fx.yaml`;
  - its declared `resources`.

  Edit any of them, and its results are recomputed on the next run. Paid calls inside it are still
  kept by request, so only calls whose request actually changed bill again.
- **Set `version=3`:** the identity changes only when you bump the number. Use this once a node is
  stable and its local work is expensive.
  - `grida fx lock` records the source digest in `fx.lock`. A source change without a bump makes
    `grida fx plan` stop and ask: bump, or confirm "no change in behaviour" with
    `grida fx lock --same nodes/mirror.py#mirror_repeat`.
  - A versioned node with no `fx.lock` entry yet plans normally; `grida fx lock --check` reports
    it as unlocked.

Built-in node types always carry versions; their major version is in `uses:`. Your own
[adapters](#adapters-a-provider-of-your-own) are versioned and locked the same way.

## Writing a node type in TypeScript

```ts
// nodes/pack.ts
import { node } from "@grida/fx";
import { layOut } from "#lib/atlas.ts";

export const packAtlas = node(
  {
    name: "pack_atlas",
    inputs: { icons: "image{}" },
    params: { columns: "integer", cell: { type: "integer", default: 64, minimum: 8 } },
    outputs: { atlas: "image/png", index: "json" },
  },
  async (ctx) => {
    const icons = [...ctx.inputs.icons]; // [key, InputFile] pairs, in the collection's order
    // Your own code: draws the atlas with the image library you choose, and returns its PNG
    // bytes and where each icon went, as [{ key, x, y }, …].
    const atlas = await layOut(icons, ctx.params.columns, ctx.params.cell);
    return { atlas: ctx.out.png(atlas.png), index: ctx.out.json(atlas.cells) };
  },
);
```

Use it from a workflow with `uses: ./nodes/pack.ts#packAtlas`, the name of the export (letters,
digits and `_`). `node(declaration, body)` declares a node type; every export that holds one is a
type FX finds in the module, and other exports are left alone. The body may be `async`. What it
should and shouldn't do is what [a Python node](#writing-a-node-type-in-python) should and
shouldn't.

Node 24 or later runs the project's `.ts` files as they are, stripping their types: there is no
build step, and FX never type checks (`tsc` does, when you ask it to). Write ES modules
(`"type": "module"` in `package.json`) in erasable syntax only (no `enum`, `namespace` or parameter
properties), name the `.ts` file in imports (`./seams.ts`), and use package.json `imports`
(`#lib/atlas.ts`) rather than tsconfig `paths`. The [hello-ts](../../examples/hello-ts/) example
is a whole project, and the [JavaScript SDK](../../js/fx/README.md#writing-node-types) has the
`tsconfig.json` for `tsc`.

### Declaring a node in TypeScript

```ts
export const layerRepaint = node(
  {
    name: "layer_repaint", // the type name, unique in your project
    inputs: { image: "image", refs: "image[]", lines: "audio{}", spec: "json?" },
    params: {
      opaque: "boolean",
      strength: "number",
      side: ["left", "right"], // one of these values
      labels: { type: "array", items: { type: "string" } }, // any JSON Schema
      note: { type: "string", optional: true }, // a step may leave it out
    },
    outputs: { image: "image/png", report: "json" },
    calls: { "image.edit": 1 }, // paid calls it makes, at most, per run
    resources: ["prompts/seam.md"], // project files this node reads
    tools: ["ffmpeg"], // external programs
    version: null, // see Versions
  },
  async (ctx) => {
    // ctx.inputs.refs is a readonly InputFile[], ctx.inputs.lines a ReadonlyMap<string,
    // InputFile>, ctx.inputs.spec an InputFile or undefined; ctx.params.side "left" | "right".
    const report = { side: ctx.params.side, lines: [...ctx.inputs.lines.keys()] };
    return { image: ctx.inputs.image, report: ctx.out.json(report) };
  },
);
```

The fields are `@node`'s, with the type's name as `name`. The body's types follow from them:

| Declared | In the body |
|---|---|
| input `"image"` | `ctx.inputs.image`, an `InputFile` |
| input `"image[]"` | a `readonly InputFile[]` |
| input `"audio{}"` | a `ReadonlyMap<string, InputFile>`, in the collection's order |
| input with a trailing `?` | an optional property, `undefined` when absent |
| param `"string"`, `"integer"`, `"number"`, `"boolean"` | `string`, `number`, `number`, `boolean` |
| param `"array"`, `"object"` | `readonly JsonValue[]`, `{ readonly [key: string]: JsonValue }`: JSON values you can pass on to a call's request, a fact or `ctx.out.json` |
| param `["left", "right"]` | `"left" \| "right"` |
| param as a JSON Schema object | its type, read from `type`, `enum`, `const`, `prefixItems`, `items` and `properties`, and a `JsonValue` where they say nothing narrower; `optional: true` makes it an optional property, with a `default` or without |
| output `"image/png"` | an `Output` made by `ctx.out`, or an `InputFile` |
| output `"image[]"` or `"image{}"` | a readonly array of them, or a `ReadonlyMap` of them |
| output `"json?"` | may be left out, or `null` |

- **`tsc` checks the body against its declaration:** an undeclared param, input or output, a
  missing output, a param used as another type, or an optional one used as if always there.
- **FX checks param values when it runs the node,** since `with:` can bind one to an expression:
  the first that doesn't fit fails the step (`param side: "up" is not one of ["left","right"]`).
- **Keyed collections are `Map`s, both ways:** return a `Map` for a keyed output, since a plain
  object reorders integer-like keys.

### What `ctx` gives you in TypeScript

| | |
|---|---|
| `ctx.inputs.name` | the file, an `InputFile`: `.path`, `.kind`, `.digest`, `.size`, `.name`, `.key`, `.facts` (its [file facts](#what-ctx-gives-you)), and `await .bytes()`, `.text()`, `.json()` |
| `await ctx.read.bytes(name)`, `.text(name)`, `.json(name)` | read an input of one file that isn't optional, by its name, or any `InputFile`. `text` is strict UTF-8. There is no image decoding: read `.path` with the image library you choose |
| `ctx.params` | your settings, typed from the declaration |
| `ctx.out.png(bytes)`, `.json(value)`, `.text(text)`, `.bytes(data, kind)` | produce an output value to return; `png` takes encoded PNG bytes |
| `ctx.out.path(name)` then `ctx.out.file(path)` | for tools that write a file themselves: get a path, then return it |
| `ctx.workPath(name)`, `ctx.workDir`, `ctx.state` | scratch space and state for this node's run (tools, agents) |
| `await ctx.fact(name, value)` | report a node fact |
| `await ctx.annotate({ shape, label, color, tag, … })` | add a mark to this node's `annotations` output |
| `await ctx.capability(capability, request)`, or typed: `ctx.imageGenerate(…)`, `ctx.imageEdit(…)`, `ctx.structuredGenerate(…)` | a paid call through FX. The result has `.image`, `.audio`, `.video` (its first file of that kind), `.files`, `.json`, `.data`, `.cached` and `.costUsd` |
| `ctx.agent({ system, tools })` | a tool-using model loop (below) |
| `await ctx.tool("ffmpeg").run([...argv])` | an external program you declared, as in Python; it resolves to `{ status, stdout, stderr }` |
| `await ctx.prompt(path, variables)` | render one of your declared `resources` with `${{ }}` |
| `ctx.progress(text, fraction)` | shown live by `grida fx run` |
| `ctx.signal` | an `AbortSignal`, aborted when FX stops the node (its step's `timeout:`, a stopped run): pass it on to what you await, or check `ctx.signal.aborted` in long loops |
| `throw ctx.fail(message)` | a broken result: the step fails with your message (not a take) |
| `ctx.instance` | `.id`, `.path`, `.step`, `.key`, `.take` and `.takes` of the instance running |

JSON values you give FX (facts, marks, `ctx.out.json`, a call's request) are checked, not coerced
as `JSON.stringify` would ([the JavaScript SDK](../../js/fx/README.md#writing-node-types)).

### Paid calls, judges and agents in TypeScript

A paid call, as [in Python](#paid-calls-inside-your-node): declare it, and never retry it
yourself. `retry: "engine"` runs the node again after it throws, as `retry="engine"` does.

```ts
export const layerRepaint = node(
  {
    name: "layer_repaint",
    inputs: { image: "image" },
    outputs: { image: "image/png" },
    calls: { "image.edit": 1 },
    resources: ["prompts/seam.md"],
  },
  async (ctx) => {
    const seam = await seamMask(ctx.inputs.image); // PNG bytes, from your own code
    const result = await ctx.imageEdit({
      image: ctx.inputs.image,
      mask: ctx.out.png(seam),
      prompt: await ctx.prompt("prompts/seam.md"),
    });
    return { image: result.image };
  },
);
```

A [judge](#judges-you-write) declares `judge: true` and reports a `verdict` fact:

```ts
export const loopsAlready = node(
  {
    name: "loops_already",
    inputs: { image: "image" },
    outputs: { annotations: "annotations?" },
    judge: true,
  },
  async (ctx) => {
    const err = await seamError(ctx.inputs.image);
    await ctx.fact("seam_error", err);
    if (err >= 0.02) {
      await ctx.annotate({
        shape: "box",
        box: [0.97, 0, 1, 1],
        label: `visible step at the seam (${err.toFixed(3)})`,
      });
    }
    await ctx.fact("verdict", err < 0.02 ? "accept" : "reject");
    return {};
  },
);
```

An [agent](#agents) works as in Python: `ctx.agent({ system, tools })`, then
`await agent.run(instructions, { maxSteps, submit, check })`. A tool is declared with `tool(…)`,
and its `parameters`, a JSON Schema written in place, types the handler's arguments:

```ts
const rotate = tool(
  {
    name: "rotate",
    description: "Rotate the mesh around its vertical axis.",
    parameters: {
      type: "object",
      properties: { degrees: { type: "number" } },
      required: ["degrees"],
    },
  },
  async ({ degrees }, ctx) => {
    const args = [String(ctx.state["mesh"]), String(degrees)];
    await ctx.tool("blender").run(["--background", "--python", "blender/rotate.py", "--", ...args]);
    return "rotated";
  },
);
```

A tool returns text, another JSON value, or a `ToolReply` when the model should see pictures too.
[External programs](#external-programs) are declared the same way: `tools: ["blender"]`.

### Versions in TypeScript

[Versions](#versions) work as in Python: `version: 3` in the declaration, and
`grida fx lock --same nodes/pack.ts#packAtlas` to confirm a change. Without a version, a module's
imports count by their literal paths (relative, `#` and `.json` alike; `import type` adds
nothing), whether or not they run. Import project files statically and spell paths as they are
on disk: a body that loads a project file outside that list when it runs fails its step and says
why. List a file that only a package, a worker or a child process loads under `resources`.

## Adapters: a provider of your own

A node never calls a provider itself: it asks FX, which routes, prices, checks, retries and
caches each call. When the provider is one FX does not ship, a
[community provider](15-community-providers.md), you write its **adapter** instead, a module of
the project in Python or TypeScript that maps FX's request to the provider's and its answer back,
and `fx.yaml` names it on the provider's declaration:

```yaml
# fx.yaml
providers:
  acme:
    credential: { variable: ACME_API_KEY }
    base_url: { default: "https://api.acme.test/v1" }
    adapter: adapters/acme.py#acme
```

```python
# adapters/acme.py
from grida.fx import Answered, adapter


async def send(call):  # structured.generate on any <model>@acme route
    response = await call.fetch(
        f"{call.base_url}/answers",
        method="POST",
        json={"model": call.route.model, "prompt": call.request["prompt"]},
        credential=True,  # FX attaches the key, only to the base URL's origin
    )
    body = response.json()
    return Answered.json(body["answer"], cost_usd=body.get("cost_usd"))


acme = adapter(requests=["structured.generate"], send=send, version=1)
```

An adapter is project code as a node type is: FX loads it in the node host of its language,
while planning too, and its identity follows its `version`, whose source `grida fx lock` pins, or,
without one, its source. Every node then reaches the provider through its routes, `<model>@acme`,
as it reaches FX's own.
[Community providers](15-community-providers.md#outcomes-and-what-each-costs) explains the
outcomes an adapter returns (this sketch returns only an answer, so a failed exchange is billed in
full), how it reaches the network, and how to test it with the network off.

## Other languages

Any other language can implement the node protocol (JSON-RPC 2.0 over stdio, specified in
[`spec/`](../../spec/): the engine sends the request, the node calls back to the engine, and
answers with its outputs) and be used the same way. FX picks a module's host by its suffix: `.py`
for Python; `.ts`, `.mts`, `.js` and `.mjs` for TypeScript.
