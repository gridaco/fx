# Meshy

| Capability | Contract `adapter` | `adapter_behavior` |
|---|---|---|
| `mesh.generate` | `meshy-mesh` | `1` |
| `mesh.rig` | `meshy-rig` | `1` |

Meshy v2 uses `MESHY_API_KEY` as a bearer credential only at
`https://api.meshy.ai/openapi/v2`. FX sends `grida-fx/<version>` as its API User-Agent.

- `latest@meshy` takes `image` (PNG, JPEG or WebP) or `views` (`front` and at least one of
  `back`, `left`, `right`). It sends the files as data URIs to
  [Image to 3D](https://docs.meshy.ai/api/v2/image-to-3d.md) or
  [Multi-Image to 3D](https://docs.meshy.ai/api/v2/multi-image-to-3d.md), with front first.
  The geometry model comes from the route's native model ID. The built-in uses `latest`.
  Textured meshes default to `texture_model: meshy-7`; override it with
  `provider_options.meshy.texture_model`. Meshy 7 is not used as a geometry model.
  `quad: true` requests FBX to preserve quads. Other requests return a GLB. A `face_limit`
  requests Meshy's remesh target rather than an exact maximum.
- `rig@meshy` takes a GLB up to 100 MB as a data URI and calls
  [Rigging](https://docs.meshy.ai/api/v2/rigging.md). It defaults to a biped with the
  `mixamo` skeleton. Use `rig_type: quadruped` without a skeleton for a four-legged animal.
  There is no free riggability check, so the check facts are null and the advisory override is false.

The mesh adapter owns `ai_model`, `image_url`, `image_urls`, `input_task_id`, `should_texture`,
`enable_pbr`, `should_remesh`, `target_polycount`, `topology`, and `target_formats`.
The rig adapter owns `input_task_id`, `model_url`, `animation_type`, and `skeleton_template`.
Other provider options go in the create request. Check Meshy's pricing when setting charged
options on a custom route.

Both adapters submit one job, poll the saved task ID on `GET /tasks/{id}`, then download only
the relevant output without credentials. FX records no download URL. Meshy reports credits,
not a dollar charge, so FX settles paid jobs at the route hold and refunded failures at zero.
