---
sidebar_label: Generate media
sidebar_position: 1.5
description: Generate video, music, 3D models and images from Claude Code, Codex or your terminal. Grida FX routes each request to the provider you choose and saves the result locally.
---

# Generate video, music, 3D models and images from Claude Code or Codex

Grida FX is a local CLI that routes media generation to the provider you choose.
Ask your coding agent for a five-second clip, a title theme or a 3D prop, and it can
use the same `grida fx` commands you would run yourself. FX previews the cost,
reuses cached results and records which model produced each file.

Install the CLI with Node.js 24 or later in the environment where your agent runs:

```sh
npm install -g grida
```

**Try this in Codex or Claude Code:**

> Make a five-second video of a brass compass needle settling on north. Use Grida FX
> with the Grida Gateway video route below. Show me the cost
> estimate first. Wait for my approval and spending limit before generating `compass.mp4`.

The agent runs the CLI locally. The selected provider generates the media and bills
the account associated with that route. You can plan the examples below before
configuring credentials. For a single image or text-to-video clip, `grida fx call` takes a prompt directly.
For music and 3D, give `grida fx plan` and `grida fx run` a workflow file.
For live generation, [choose a provider](13-providers.md)
and set its key in your environment or sign in to the supported local tool.

## Generate a video from Codex or the terminal

The Grida Gateway route accepts a text prompt. Forecast a five-second clip:

```sh
grida fx call video.generate --route alibaba/wan-3.0@gg \
  --prompt "A brass compass needle swings once and settles on north. Overhead shot." \
  --duration 5 --resolution 720p --aspect-ratio 16:9 --dry-run
```

When you approve the forecast, set `APPROVED_USD` to your dollar limit and make
`GG_API_KEY` available to FX. This command generates the clip and copies it to
`compass.mp4`:

```sh
grida fx call video.generate --route alibaba/wan-3.0@gg \
  --prompt "A brass compass needle swings once and settles on north. Overhead shot." \
  --duration 5 --resolution 720p --aspect-ratio 16:9 \
  --live --max-usd "$APPROVED_USD" --out compass.mp4
```

To animate an existing illustration, see the [image-to-video example](../../examples/movie-sprite/README.md).

For OpenRouter text-to-video, choose an exact route and preview its cost. This
three-second Gemini Omni 1.2 Flash request uses the route's default resolution
and aspect ratio.

```sh
grida fx call video.generate --route google/gemini-omni-1.2-flash@openrouter \
  --prompt 'A brass compass needle settles on north' --duration 3 --dry-run
```

FX checks declared video options before showing a forecast. A one-second request
on this route reports the supported range of 3 to 15 seconds. List installed
video routes with `grida fx nodes video.generate`.

## Generate music for a scene

Save this as `theme.yaml`. Here the provider is OpenRouter and the output is audio.
Use `OPENROUTER_API_KEY` for a live run.

```yaml
fx: workflow/v1
id: title-theme
title: Navigation game title theme
steps:
  score:
    uses: fx/music.generate@1
    route: google/lyria-3-pro-preview@openrouter
    with:
      prompt: A quiet instrumental title theme for a navigation game. Plucked strings and marimba.
outputs:
  theme: ${{ steps.score.outputs.audio }}
```

```sh
grida fx plan theme.yaml
# After approval, with APPROVED_USD set to your limit:
grida fx run theme.yaml --live --max-usd "$APPROVED_USD" --deliver theme=theme.mp3
```

## Create a 3D model from a reference image

Save this as `prop.yaml` and put your reference image beside it as `compass.png`.
This Tripo route accepts a single image and needs `TRIPO_API_KEY` for a live run.

```yaml
fx: workflow/v1
id: compass-prop
title: Brass compass prop
inputs:
  reference: { type: file, kind: image }
steps:
  sculpt:
    uses: fx/mesh.generate@1
    route: P2-20260801@tripo
    with:
      image: ${{ inputs.reference }}
outputs:
  prop: ${{ steps.sculpt.outputs.model }}
```

```sh
grida fx plan prop.yaml --reference ./compass.png
# After approval, with APPROVED_USD set to your limit:
grida fx run prop.yaml --live --max-usd "$APPROVED_USD" --deliver prop=compass.glb --reference ./compass.png
```

Starting from a description? The [text-to-3D example](../../examples/text-to-3d/README.md)
connects image generation and mesh generation in one workflow.

## Generate an image from Claude Code with a single command

For one text-to-image request, `grida fx call image.generate` accepts the prompt
directly. The example uses [Codex installed and signed in](12-codex.md#set-up) on
the same machine and draws on your ChatGPT plan's quota. Ask Claude Code:

> Use `grida fx call image.generate` with the `imagegen@codex` route to draw a brass
> compass icon on a transparent background. Show me the cost forecast with `--dry-run`, then wait for
> my approval before saving the PNG as `./compass.png`.

The same request from a terminal:

```sh
grida fx call image.generate --route imagegen@codex --prompt "A brass compass icon" \
  --background transparent --dry-run
# After approval:
grida fx call image.generate --route imagegen@codex --prompt "A brass compass icon" \
  --background transparent --out ./compass.png --live
```

Choose an unused filename for `--out`. FX keeps a copy in the run folder and can
replay a cached image. Add `--fresh` to the live command for another generation,
or `--json` to read the output path in a script. For a metered image route, set a
ceiling with `--max-usd` or the project's `budget.max_usd`. [One-shot call reference](../../spec/call.md)

For an animated GIF, choose a configured route that declares `gif_output` and
add `--output-format gif --out compass.gif` to the live image call. You can preview
the same request with `--output-format gif --dry-run`.

To see which models your installation can route to, run `grida fx nodes video.generate`
(or `music.generate`, `mesh.generate` or `image.generate`). A project can also keep
its preferred routes in `fx.yaml`. [Model and provider selection](13-providers.md#choose-a-model-and-a-provider)
