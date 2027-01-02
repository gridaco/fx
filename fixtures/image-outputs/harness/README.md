# Image output harness

This project exercises the public workflow path with the stand-in store and synthetic media.
`stand_in.py` draws the PNGs and two-frame GIF using the SDK's Pillow dependency, and writes
the SVG from a literal. The fixtures use the imaginary provider `acme`.

- `generate.yaml` selects the format with the `format` input. For SVG, the prompt
  `with preview` returns both files, and `only preview` exercises a failed attempt.
- `webp.yaml` generates a PNG and encodes it locally. Run twice with different
  `--quality` values to reuse the generation and inspect the two WebP artifacts.
- `decompose.yaml` takes a source image and returns the layers in the order the stand-in lists
  them in `data.layers`. The `instructions` input selects the two-layer default, `three`,
  `singleton`, or `unaligned`.

The Python integration tests copy this project to a temporary folder. They run the CLI GIF
workflow, compare delivery and call-cache replay bytes and frame delays, and recompose the
returned layers to verify order and alpha. The TypeScript SDK tests run the same workflow
definitions with an in-process stand-in.
