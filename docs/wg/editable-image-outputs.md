# Image generation formats and raster layer decomposition

**Status: implemented in source, 2026-12-09.** Track the work in
[#179](https://github.com/gridaco/fx/issues/179). `fx/image.generate@2` adds SVG and GIF
output formats. Its only new primitive is `image.decompose`.
[Capability contracts](../../spec/capabilities.md#2-imagegenerate)

## User jobs

A workflow author wants to deliver an editable graphic or a looping animation. In both cases
the next step consumes a single image file. Its SVG elements or GIF frames travel inside that
file. When decomposing an existing scene, the author needs independently addressable layers
to edit and recompose. Today's image generation node returns one PNG.

## Contracts

| Operation | Request | Required result |
|---|---|---|
| `image.generate` | A prompt, with `output_format` omitted or set to `png` | One PNG at `outputs.image` (`image/png`) |
| `image.generate` | `output_format: svg` | One SVG document at `outputs.image` (`image/svg+xml`). An optional flattened PNG goes to `outputs.preview`. |
| `image.generate` | `output_format: gif` | One GIF at `outputs.image` (`image/gif`). Preserve its animation frames and timing. |
| `image.decompose` | One raster image, with optional instructions when the route supports them | At least two decodable PNGs at `outputs.layers`, ordered back to front on a shared canvas. Preserve alpha and layer order through delivery and replay. |

The planner uses a known format to check both the selected route and downstream input kinds.
A consumer can reference `steps.draw.outputs.image` for any generation format. The adapter
must validate and deliver that kind, including the animation when it returns an animated GIF.
Keep operation-specific controls such as a particular provider's layer descriptions or thinking
level with the adapter until a shared meaning is established. The SVG contract accepts editable
vector paths, live text or embedded raster plates. It requires an SVG artifact and allows a
provider-supplied preview. The raster contract makes every layer separately usable and lets
consumers recompose the stack without guessing offsets or order. An opaque background and a
particular layer count are provider-specific behavior.

An SVG request can complete at the provider and return only the preview. FX should report
that the required SVG is missing and settle the received attempt through the normal ledger.
Preserve the preview as a failed-attempt artifact for inspection, outside successful workflow
outputs. Resume should collect an existing result where the provider supports recovery.
The Viewer uses the PNG for inline preview when available and offers the original SVG as a
download, following its current artifact policy.

## Design evidence

| Example | Documented behavior | What to exercise in FX |
|---|---|---|
| Nano Banana 3 on Google | Text or image to editable SVG, with a flattened PNG. Google documents a preview-only fallback. Raster decomposition yields aligned background and foreground plates. | SVG plus preview, preview-only response, and a compositable PNG stack. [SVG](https://docs.cloud.google.com/gemini/platform/models/capabilities/svg-layering) · [Raster layers](https://docs.cloud.google.com/gemini/platform/models/capabilities/transparent-images#decompose-an-image-into-raster-layers) |
| Nano Banana 3 on fal | The SVG endpoint requires `svg` and makes `preview_image` optional. The decomposition endpoint takes one `image_url` and returns `layers` in compositing order. | Map both native result shapes through the managed adapter. [SVG schema](https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=google/nano-banana-3/svg-layering) · [Decomposition schema](https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=google/nano-banana-3/layer-decomposition) |
| Recraft V4 Vector | Text to editable SVG paths. Cloudflare's API examples return a single SVG URL. | An SVG-only success with no preview, reference image or editable text requirement. [Recraft API example](https://developers.cloudflare.com/ai/models/recraft/recraftv4-vector/) |
| GPT-Image-2.6 Sunburst | Its generation API offers SVG and animated GIF. GIF requests can specify frame count and duration, and the result contains the finished animation. | Exercise both formats on the same output port. Replay a synthetic GIF with distinguishable frames and check their timing after delivery. [OpenAI image generation guide](https://developers.openai.com/api/docs/guides/image-generation) |
| Qwen-Image-Layered | One image to a variable number of RGBA layers. The reference pipeline emits the layers as individual PNGs and shows three- and eight-layer decompositions. | Different list lengths and alpha-preserving delivery. Keep fal's layer-count bounds local to its adapter. [Qwen model card](https://huggingface.co/Qwen/Qwen-Image-Layered) |

GPT-Image-2.6, Recraft and Qwen are engineering references. Use synthetic fixtures to exercise
their output shapes. The initial provider prototype covers the two fal endpoints.

## Delivery

1. The fal project adapter uses the engine's file store, identity, budgeting and retry owner
   for SVG and decomposition jobs. Synthetic wire tests exercise request mapping, collection
   and download. [Project setup](../guide/13-providers.md#image-formats-and-layers)
   [Provider boundary](provider-boundary.md#standard-and-native-operations)
2. `fx/image.generate@2` exposes format selection and preserves the call identity for an
   omitted PNG format. The planner checks known formats and the runtime retains a failed
   SVG attempt's preview. Offline fixtures verify CLI, Python and TypeScript delivery.
   [Acceptance evidence](../../AGENT_READINESS.md#engineering-acceptance-scenarios)
3. Bind each GG operation when Gateway documents its endpoint and result shape. Advertise each
   capability per binding. An OpenRouter listing that exposes one output image is evidence for
   that image route. A catalog description of decomposition leaves the layered wire contract
   to be established. [OpenRouter image catalog](https://openrouter.ai/api/v1/images/models)

## Acceptance scenarios

- Plan against a PNG-only route and refuse SVG, GIF or decomposition before paid work.
  Refuse a known GIF-to-PNG-only input connection. An existing PNG workflow still replays
  its cached call when the format is omitted.
- Deliver original SVG bytes through normal workflow output access in both SDKs and through
  CLI delivery. Exercise an SVG with a preview and one without. For preview only, record the
  missing SVG, keep the preview inspectable and settle the attempt once without publishing a
  successful SVG result or automatically submitting again.
- Deliver a synthetic two-frame GIF with different pixel content and unequal delays. Decode
  the file after delivery and after offline cache replay. Check frame order and delay values
  so a conversion that retains only the first frame fails the test.
- Feed an ordered stack of transparent PNGs to an offline compositing node. Compare the result
  against a synthetic expected image to catch reversed order, lost alpha or shifted layers.
  Read the same stack after cache replay. Exercise two distinct layer counts and reject a
  singleton result or mismatched canvas sizes.
- Verify that a started paid call uses the existing approval and reservation rules. A forecast
  may remain unknown. SVG markup, raster layers and previews can have different billing
  treatment from a flat image. [Google billing notes](https://docs.cloud.google.com/gemini/platform/models/capabilities/svg-layering#billing)

The [agent-readiness scenario](../../AGENT_READINESS.md#engineering-acceptance-scenarios)
tracks these user jobs through workflow authoring, execution and delivery.
