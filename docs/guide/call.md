---
sidebar_label: Generate an image
sidebar_position: 1.5
description: Generate a PNG from Claude Code or the terminal with Grida FX. Choose an image provider, preview the cost and save the file in your project.
---

# Generate AI images from Claude Code or the terminal

Use `grida fx call image.generate` when you need one image, such as a transparent icon
for the app you're building. Claude Code can run the command in your repo, or you can
run it yourself. FX sends your prompt to the image provider you choose and saves a PNG.
You can start in any directory without creating an FX workflow.

## Generate an image from Claude Code

Install the Grida CLI with Node.js 24 or later:

```sh
npm install -g grida
```

This example uses `imagegen@codex`. It requires [Codex installed and signed in](12-codex.md#set-up)
on the machine where Claude Code runs. Generation uses your ChatGPT plan's quota.
If you use an API key instead, choose a [metered image route](13-providers.md) and set a spending ceiling.

In Claude Code, ask:

> Use `grida fx call image.generate` with the `imagegen@codex` route to make a brass
> compass icon with a transparent background. Show me the dry run first. Once I approve,
> generate it and save it as `./compass.png`.

## Run the same request in a terminal

Preview the resolved route and cost forecast:

```sh
grida fx call image.generate --route imagegen@codex --prompt "A brass compass icon" \
  --background transparent --dry-run
```

When you're ready to use your plan, run:

```sh
grida fx call image.generate --route imagegen@codex --prompt "A brass compass icon" \
  --background transparent --out ./compass.png --live
```

Open `compass.png` in the current directory. Choose an unused filename for `--out`.
FX also keeps the image as `outputs/image.png` in the run folder it prints.

## Switch providers, get a new image or use the result in a script

- **Choose a provider.** Set `--route` to your model and provider, or omit it to use
  `routes.image.generate` from the nearest `fx.yaml`. For a dollar-billed route, set
  a ceiling with `--max-usd` or the project's `budget.max_usd`. [Image providers](13-providers.md)
- **Get a new image from the same prompt.** FX can replay a cached image. Add `--fresh`
  to the live command and choose a new output filename to request another generation.
- **Use the result in a script.** Add `--json` and check the exit status. On success,
  `output` gives the image path and `run` identifies the run folder for `grida fx inspect`.
  For offline tests, `--stand-in FILE#FUNCTION` supplies the result in place of a live provider.
  [Call flags, result fields and exit codes](../../spec/call.md)

For video generation from a coding agent such as Codex, use an FX workflow with
`fx/video.generate@1`. The [movie sprite example](../../examples/movie-sprite/README.md)
shows how to animate a still image with a video provider and process the clip locally.
