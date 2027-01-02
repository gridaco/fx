# Local still-image encoding

`fx/image.encode@1` runs in the engine, offline, without a node host, route,
provider request or charge. It accepts one `image/png` file at `image` and
produces one `image/webp` file at `outputs.image`. It can follow generation,
editing or any step that supplies a PNG, or read a project input.

| Setting | Meaning |
|---|---|
| `format` | Required. The only value in this version is `webp`. |
| `quality` | Optional integer from 0 to 100 inclusive. Omit for lossless encoding. Any supplied quality, including 100, selects lossy color compression. |

The plan names the local PNG to WebP conversion. Planning rejects incompatible
known file kinds, shapes and settings. Deferred
values are checked as they resolve. The WebP output kind is known even while
the source bytes are pending. Encoding checks the actual bytes before accepting
a result. It accepts a single PNG still with up to 8 bits per sample, expanding
palette, grayscale and transparency information. It refuses APNG, 16-bit
samples, invalid data, sides above 16,383 pixels and canvases above 33,554,432
pixels. It preserves dimensions and every alpha value in both modes. Lossless
encoding also preserves the RGB values of fully transparent pixels. Color
samples are encoded as stored, without orientation or color conversion from
metadata. Ancillary metadata is omitted.

The built-in version identifies the encoder behavior. A change that can change
the output bytes for the same settings requires a new type identity
([identity](identity.md#6-node-type-identity)). The input digest and settings
participate in the usual step identity. A successful result records the source
digest in the read set and records `source_digest`, `format`, `lossless` and,
when supplied, `quality` as node facts. The file record supplies kind, size and
digest. The terminal event records named [output paths](store.md#8-run-folders)
and their digests in `output_files`. A failed
or cancelled encode publishes no successful encoding record. A retained PNG
can be encoded again without generation.

[One-shot calls](call.md#1-arguments-and-planning) use this same step.
The provider's [image format](capabilities.md#2-imagegenerate), request,
route fingerprint, price and generation cache key are independent of export.
