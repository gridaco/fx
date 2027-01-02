"""Plans and runs the examples offline through the Python SDK: what CI checks on a fresh clone
(examples/README.md, "From a clone").

    uv run --project python python tools/check_examples.py [<check> ...]

Each check works on a copy of its example in a temporary folder, so the checkout stays clean and
every run starts with an empty cache. The engine is the one ``tools/build_engine.py`` put beside
the SDK (or ``GRIDA_FX_BIN``); node bodies run in this interpreter (``GRIDA_FX_PYTHON``, unless
set). An example with a ``package.json`` is a TypeScript project: its copy gets the checkout's
built ``js/fx`` as ``node_modules/@grida/fx``, as ``npm install`` would put it, and is type checked
with ``js/fx``'s own ``tsc`` and ``@types/node`` before it runs; its bodies run on Node 24 or later
(``GRIDA_FX_NODE``, else ``node`` on ``PATH``).

Nothing runs live: the provider keys are removed from the environment, the network is off, and a
paid call is refused at $0 with ``<capability> on <route> is a paid call; run with --live``. A
check named ``<example>:refused`` runs a workflow that has paid steps, to hold it to that refusal;
the others run only free steps, or have the example's stand-in answer the paid ones.
``self-contained`` checks, without running anything, that no example links outside its own folder
except by absolute URL.

The engine installs indexed templates with ``add`` or ``init --template`` from a release-shaped
archive served on loopback. Git archive selects committed members using the working-tree
attributes. The fixture uses their working-tree contents so local edits can be tested.
For ``add``, also verify the receipt and that its advertised starter plans once fixtures
supply any declared inputs. ``templates`` checks that each indexed template has a check and
that its project file, declared workflow and bundled preset ship as regular files.
The checker associates one template with each example folder and refuses an ambiguous index.

Prints one line per check and exits 1 when any fails. Names given run only those checks.
"""

from __future__ import annotations

import gzip
import http.server
import importlib.util
import io
import json
import os
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import threading
import traceback
import zipfile
from collections.abc import Callable
from pathlib import Path
from typing import Any

from PIL import Image, ImageOps

import grida.fx as fx
from grida.fx import RunResult, _api

ROOT = Path(__file__).resolve().parent.parent
EXAMPLES = ROOT / "examples"
#: The checkout's JavaScript SDK: its ``dist`` is built by ``bun run build`` there.
JS_SDK = ROOT / "js" / "fx"

#: The keys of FX's built-in providers (spec/providers.md §1), kept out of the runs; in step with
#: the engine's (crates/grida-fx/tests/key_lists.rs).
KEYS = (
    "GG_API_KEY",
    "OPENAI_API_KEY",
    "OPENROUTER_API_KEY",
    "FAL_KEY",
    "TRIPO_API_KEY",
    "MESHY_API_KEY",
    "ELEVENLABS_API_KEY",
)
REFUSED = "is a paid call; run with --live"


class Failed(Exception):
    pass


def expect(condition: object, message: str) -> None:
    if not condition:
        raise Failed(message)


def planned(target: str, home: Path, **options: object) -> fx.Plan:
    plan = fx.plan(target, cwd=home, **options)
    expect(plan.ok, f"the plan of {target} has problems: {plan.problems}")
    return plan


def finished(result: RunResult, what: str) -> RunResult:
    expect(result.ok, f"{what} did not finish ok (failed: {result.failed})")
    expect(result.cost == 0, f"{what} was charged ${result.cost}")
    return result


def refused(result: RunResult, what: str) -> RunResult:
    """An offline run of a workflow with paid steps: $0, not ok, and the refusal says why."""
    expect(not result.ok, f"{what} finished ok offline, though it has paid steps")
    expect(result.cost == 0, f"{what} was charged ${result.cost}")
    said = [event for event in result.events if REFUSED in json.dumps(event)]
    expect(said, f"no event of {what} says a paid call needs --live")
    return result


def edges_meet(path: Path) -> bool:
    """Whether a picture's right edge column equals its left one: it repeats without a seam."""
    with Image.open(path) as opened:
        picture = opened.convert("RGBA")
    width, height = picture.size
    left = picture.crop((0, 0, 1, height)).tobytes()
    return left == picture.crop((width - 1, 0, width, height)).tobytes()


# ------------------------------------------------------------------------------------------------
# The checks, by example


def hello(home: Path) -> str:
    inputs = ["inputs/badges.yaml"]
    plan = planned("hello", home, input_files=inputs)
    expect(plan.estimate() == (0.0, 0.0), f"hello is estimated at {plan.estimate()}")
    first = finished(fx.run("hello", input_files=inputs, cwd=home), "the first run")
    misses = [path for path, step in first.steps.items() if step.cache != "miss"]
    expect(not misses, f"the first run took these from a cache it cannot have: {misses}")
    expect(set(first.outputs["badges"]) == {"sun", "leaf", "stone"}, "the badges are not keyed")
    with Image.open(first.outputs["sheet"].path) as sheet:
        expect(sheet.size == (3 * 64 + 4 * 8, 64 + 2 * 8), f"the sheet is {sheet.size}")
    second = finished(fx.run("hello", input_files=inputs, cwd=home), "the second run")
    ran = [path for path, step in second.steps.items() if step.cache != "hit"]
    expect(not ran, f"the second run ran these again instead of reading the cache: {ran}")
    return f"{len(first.steps)} steps ran at $0, then all {len(second.steps)} from the cache"


def image_recolor(home: Path) -> str:
    subprocess.run([sys.executable, "make_input.py"], cwd=home, check=True)
    inputs = ["inputs/example.yaml"]
    plan = planned("image-recolor", home, input_files=inputs)
    expect(plan.estimate() == (0.0, 0.0), "image-recolor has a nonzero estimate")
    first = finished(fx.run("image-recolor", input_files=inputs, cwd=home), "the first recolor")
    expect(set(first.steps) == {"input", "recolor", "delay"}, "the three image steps did not run")
    expect(all(step.cache == "miss" for step in first.steps.values()), "the first run was cached")
    with Image.open(first.outputs["before"].path) as before:
        red, green, blue, alpha = before.convert("RGBA").split()
        expected = Image.merge("RGBA", (blue, red, green, alpha)).tobytes()
    with Image.open(first.outputs["after"].path) as after:
        expect(after.size == (480, 320), f"the output dimensions changed: {after.size}")
        expect(after.convert("RGBA").tobytes() == expected, "the channel rotation is incorrect")
    expect(first.outputs["before"].digest != first.outputs["after"].digest, "no colors changed")
    delay = next(
        event
        for event in first.events
        if event.get("event") == "node_finished" and event.get("path") == "delay"
    )
    expect(delay["duration_ms"] >= 4900, "the uncached delay did not wait five seconds")
    expect(first.steps["delay"].facts["wait_seconds"] == 5, "the delay lost its parameter")
    second = finished(fx.run("image-recolor", input_files=inputs, cwd=home), "the cached recolor")
    expect(all(step.cache == "hit" for step in second.steps.values()), "a step missed the cache")
    expect(
        second.outputs["after"].digest == first.outputs["after"].digest, "cache changed the image"
    )
    return "three code-only steps at $0, exact recolor and five-second delay; then all cached"


def hello_ts(home: Path) -> str:
    inputs = ["inputs/badges.yaml"]
    plan = planned("hello", home, input_files=inputs)
    expect(plan.estimate() == (0.0, 0.0), f"hello-ts is estimated at {plan.estimate()}")
    first = finished(fx.run("hello", input_files=inputs, cwd=home), "the first run")
    misses = [path for path, step in first.steps.items() if step.cache != "miss"]
    expect(not misses, f"the first run took these from a cache it cannot have: {misses}")
    expect(len(first.steps) == 10, f"the first run ran {len(first.steps)} steps, not 10")
    expect(list(first.outputs["badges"]) == ["sun", "leaf", "stone"], "the badges are not keyed")
    for key, file in first.outputs["badges"].items():
        with Image.open(file.path) as badge:
            expect(badge.size == (64, 64), f"badge {key} is {badge.size}")
            expect(badge.getchannel("A").getextrema()[0] == 0, f"badge {key} has no clear pixel")
    with Image.open(first.outputs["sheet"].path) as sheet:
        expect(sheet.size == (3 * 64 + 4 * 8, 64 + 2 * 8), f"the sheet is {sheet.size}")
    second = finished(fx.run("hello", input_files=inputs, cwd=home), "the second run")
    ran = [path for path, step in second.steps.items() if step.cache != "hit"]
    expect(not ran, f"the second run ran these again instead of reading the cache: {ran}")
    return f"{len(first.steps)} TypeScript steps ran at $0, then all from the cache"


ITEM_ICONS = "workflows/icons.ts:build"
ITEMS = ["copper_key", "storm_lantern", "moon_compass"]


def stand_in_run(home: Path, folder: str, *options: str) -> RunResult:
    """A run of item-icons answered by its TypeScript stand-in, through the engine's command line
    (the SDK's ``stand_in`` takes a Python function)."""
    command = [str(_api.binary()), "run", ITEM_ICONS, "--stand-in", "stand_in.ts#answer"]
    done = subprocess.run(
        [*command, "--run", folder, *options, "--no-view"],
        cwd=home,
        env=_api.engine_environment(),
        capture_output=True,
        text=True,
    )
    expect(done.returncode == 0, f"the stand-in run exited {done.returncode}: {done.stderr}")
    result = RunResult(home / folder, _api._read_events(home / folder))
    result._store = _api._project_store(home)
    return finished(result, f"the stand-in run {folder}")


def item_icons(home: Path) -> str:
    plan = planned(ITEM_ICONS, home)
    low, high = plan.estimate()
    expect(0 < low <= high, f"item-icons is estimated at {(low, high)}")
    paths = sorted(instance["path"] for instance in plan.document["instances"])
    expect(paths == sorted(f"icon['{item}']" for item in ITEMS), f"the plan has {paths}")
    shutil.rmtree(home / "public" / "icons", ignore_errors=True)
    first = stand_in_run(home, "runs/first", "--deliver", "icons=public/icons/{key}.png")
    expect(first.stand_in, "the run does not say it was answered by a stand-in")
    expect(list(first.outputs["icons"]) == ITEMS, "the icons are not keyed by the items")
    for item in ITEMS:
        with Image.open(home / "public" / "icons" / f"{item}.png") as icon:
            expect(icon.size == (1024, 1024), f"the icon of {item} is {icon.size}")
            expect(icon.getchannel("A").getextrema()[0] == 0, f"the icon of {item} is opaque")
    second = stand_in_run(home, "runs/second")
    ran = [path for path, step in second.steps.items() if step.cache != "hit"]
    expect(not ran, f"the second stand-in run asked again for {ran}")
    return f"planned at ${low:.2f} – ${high:.2f}; the stand-in drew and delivered 3 icons at $0"


def item_icons_refused(home: Path) -> str:
    refused(fx.run(ITEM_ICONS, cwd=home), "the icons run")
    return "each icon is refused at $0 without a stand-in"


TEXT_TO_3D = "asset.py:generate_3d_asset"


def text_to_3d(home: Path) -> str:
    arguments = {"text": "A small moss-green lantern with a literal ${{ untouched }} mark."}
    plan = planned(TEXT_TO_3D, home, arguments=arguments)
    expect(len(plan.document["instances"]) == 2, "text-to-3d is not two steps")
    routes = {
        capability: route["route"]
        for instance in plan.document["instances"]
        for capability, route in instance["routes"].items()
    }
    expect(
        routes
        == {
            "image.generate": "openai/gpt-image-2.5-sunburst@openrouter",
            "mesh.generate": "P2-20260801@tripo",
        },
        f"text-to-3d uses unexpected routes: {routes}",
    )
    spec = importlib.util.spec_from_file_location("text_to_3d_stand_in", home / "stand_in.py")
    expect(spec is not None and spec.loader is not None, "the stand-in cannot be loaded")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    calls: list[str] = []
    mesh_inputs: list[str] = []

    def answer(call: fx.StandInCall) -> fx.Answer:
        calls.append(call.capability)
        if call.capability == "image.generate":
            expect(arguments["text"] in call.request["prompt"], "the prompt lost the description")
        if call.capability == "mesh.generate":
            mesh_inputs.append(call.request["image"].digest)
        return module.answer(call)

    first = finished(
        fx.run(TEXT_TO_3D, arguments=arguments, stand_in=answer, cwd=home), "text-to-3d"
    )
    expect(first.stand_in, "the synthetic run is not identified as a stand-in")
    expect(calls == ["image.generate", "mesh.generate"], f"unexpected calls: {calls}")
    expect(set(first.outputs) == {"reference", "model"}, "the two deliverables are missing")
    expect(first.outputs["reference"].kind == "image/png", "the reference is not PNG")
    expect(first.outputs["model"].kind == "model/gltf-binary", "the model is not GLB")
    expect(first.outputs["model"].read_bytes()[:4] == b"glTF", "the model is not a GLB container")
    expect(
        mesh_inputs == [first.outputs["reference"].digest],
        "the model did not read its generated reference",
    )
    first.deliver(
        {"reference": str(home / "out/reference.png"), "model": str(home / "out/model.glb")}
    )
    expect((home / "out/model.glb").is_file(), "the model was not delivered")
    second = finished(
        fx.run(TEXT_TO_3D, arguments=arguments, stand_in=answer, cwd=home), "cached text-to-3d"
    )
    expect(all(step.cache == "hit" for step in second.steps.values()), "the second run missed")
    expect(len(calls) == 2, "a cached run asked the stand-in again")
    expect(second.outputs["model"].digest == first.outputs["model"].digest, "the cache changed GLB")
    configuration = home / "fx.yaml"
    original = configuration.read_text("utf-8")
    alternative = original.replace("image.generate: openrouter", "image.generate: openai")
    expect(alternative != original, "the example has no independent image provider preference")
    configuration.write_text(alternative, "utf-8")
    try:
        switched = planned(TEXT_TO_3D, home, arguments=arguments)
        reference = next(
            instance
            for instance in switched.document["instances"]
            if instance["step"] == "reference"
        )
        expect(
            reference["routes"]["image.generate"]["route"] == "gpt-image-2.5-sunburst@openai",
            "changing only the preference did not select the same model on OpenAI",
        )
        third = finished(
            fx.run(TEXT_TO_3D, arguments=arguments, stand_in=answer, cwd=home),
            "switched text-to-3d",
        )
        expect(calls == ["image.generate", "mesh.generate", "image.generate"], "unexpected resend")
        expect(third.steps["model"].cache == "hit", "the identical reference regenerated its mesh")
        expect(third.outputs["model"].digest == first.outputs["model"].digest, "the mesh changed")
    finally:
        configuration.write_text(original, "utf-8")
    return (
        "two direct-provider steps, handoff, delivery and cache; "
        "image provider changed independently"
    )


def text_to_3d_refused(home: Path) -> str:
    run = fx.run(TEXT_TO_3D, cwd=home)
    refused(run, "text-to-3d without live approval")
    expect(
        not any(event.get("event") == "budget_reserved" for event in run.events),
        "an offline run reserved a provider attempt",
    )
    return "OpenRouter generation is refused at $0; Tripo is not submitted"


def looping_parallax(home: Path) -> str:
    planned("looping-parallax", home, input_files=["inputs/harbor.yaml"])
    run = fx.run("looping-parallax", input_files=["inputs/mirror-only.yaml"], cwd=home)
    finished(run, "the mirror-only run")
    layers = run.outputs["layers"]
    expect(set(layers) == {"far_cliffs", "near_masts"}, f"layers: {sorted(layers)}")
    seams = [key for key, file in layers.items() if not edges_meet(file.path)]
    expect(not seams, f"these layers do not repeat: {seams}")
    with Image.open(run.outputs["preview"].path) as preview:
        expect(preview.size == (640, 360), f"the preview is {preview.size}")
    manifest = json.loads(Path(run.outputs["manifest"].path).read_text(encoding="utf-8"))
    order = [layer["id"] for layer in manifest["layers"]]
    expect(order == ["far_cliffs", "near_masts"], f"the manifest lists {order}")
    return "planned with a repaint; mirrored both layers at $0"


def looping_parallax_refused(home: Path) -> str:
    run = fx.run("looping-parallax", input_files=["inputs/harbor.yaml"], cwd=home)
    refused(run, "the harbor run")
    expect("layer['far_cliffs'].chosen" in run.steps, "far_cliffs, which mirrors, did not finish")
    return "far_cliffs mirrored; the repaint of near_masts is refused at $0"


def meadow_parallax(home: Path) -> str:
    options = {"input_files": ["inputs/meadow-fixture.yaml"]}
    plan = planned("workflows/meadow.yaml", home, inputs={"render_preview": True}, **options)
    low, high = plan.estimate()
    expect(0 < low <= high, f"meadow-parallax is estimated at {(low, high)}")
    paths = {instance["path"] for instance in plan.document.get("instances", [])}
    expect(
        {"far", "middle", "foreground", "render_preview"} <= paths,
        "the meadow plan is missing extraction or its optional preview renderer",
    )
    without_preview = planned("workflows/meadow.yaml", home, **options)
    expect(
        all(
            instance["path"] != "render_preview"
            for instance in without_preview.document["instances"]
        ),
        "disabling the meadow preview still plans its renderer",
    )
    return f"concept extraction and optional local preview planned at ${low:.2f} - ${high:.2f}"


def meadow_parallax_refused(home: Path) -> str:
    run = fx.run("workflows/meadow.yaml", input_files=["inputs/meadow-fixture.yaml"], cwd=home)
    refused(run, "the meadow run")
    expect(
        not any(event.get("event") == "budget_reserved" for event in run.events),
        "the offline meadow run reserved a provider attempt",
    )
    return "concept-to-layer generation is refused offline at $0"


def concept_gallery(home: Path) -> str:
    plan = planned("concept-gallery", home, input_files=["inputs/tidebell.yaml"])
    low, high = plan.estimate()
    expect(0 < low <= high, f"concept-gallery is estimated at {(low, high)}")
    return f"planned at ${low:.2f} – ${high:.2f}"


def concept_gallery_refused(home: Path) -> str:
    run = fx.run("concept-gallery", input_files=["inputs/tidebell.yaml"], cwd=home)
    refused(run, "the gallery run")
    expect("poster_small" in run.steps, "the free resize of the poster did not run")
    return "the poster was resized; the first paid call is refused at $0"


GAME = "kitewharf/assets"  # inside the game-build example
BUILDER = {"target": "level_art.py:build", "arguments": {"level": "../levels/docks.toml"}}


def game_build(home: Path) -> str:
    plan = planned(BUILDER["target"], home / GAME, arguments=BUILDER["arguments"])
    low, high = plan.estimate()
    return f"the builder planned at ${low:.2f} – ${high:.2f}"


def game_build_refused(home: Path) -> str:
    run = fx.run(BUILDER["target"], arguments=BUILDER["arguments"], cwd=home / GAME)
    refused(run, "the level art run")
    mirrored = [path for path in run.steps if path.endswith(".mirror")]
    expect(len(mirrored) == 2, f"the sky mirrored {mirrored}")
    return "the sky mirrored; the plate and the icons are refused at $0"


PET = ["inputs/pebble.yaml"]
PET_ROWS = [
    ("idle", 6),
    ("running-right", 8),
    ("running-left", 8),
    ("waving", 4),
    ("jumping", 5),
    ("failed", 8),
    ("waiting", 6),
    ("running", 6),
    ("review", 6),
]


def pet(home: Path) -> str:
    plan = planned("pet", home, input_files=PET)
    expect(plan.estimate() == (0.0, 0.0), f"pet, all on Codex, is estimated at {plan.estimate()}")
    loaded = importlib.util.spec_from_file_location("pet_stand_in", home / "stand_in.py")
    expect(loaded is not None and loaded.loader is not None, "the pet's stand-in does not load")
    stand_in = importlib.util.module_from_spec(loaded)
    loaded.loader.exec_module(stand_in)
    first = finished(
        fx.run("pet", input_files=PET, cwd=home, stand_in=stand_in.answer), "the stand-in run"
    )
    width, height = 192, 208
    with Image.open(first.outputs["spritesheet"].path) as opened:
        sheet = opened.convert("RGBA")
    expect(sheet.size == (8 * width, 9 * height), f"the sheet is {sheet.size}")

    def cell(row: int, column: int) -> Image.Image:
        return sheet.crop((column * width, row * height, (column + 1) * width, (row + 1) * height))

    for row, (state, frames) in enumerate(PET_ROWS):
        for column in range(8):
            empty = cell(row, column).getchannel("A").getbbox() is None
            expect(empty == (column >= frames), f"{state} cell {column}: empty is {empty}")
    flipped = [ImageOps.mirror(cell(1, column)).tobytes() for column in range(8)]
    left = [cell(2, column).tobytes() for column in range(8)]
    expect(flipped == left, "running-left is not running-right flipped frame by frame")
    manifest = json.loads(Path(first.outputs["pet"].path).read_text(encoding="utf-8"))
    expect(
        manifest
        == {
            "id": "pebble",
            "displayName": "Pebble",
            "description": "A small river stone that keeps you company while you work.",
            "spritesheetPath": "spritesheet.webp",
        },
        f"pet.json is {manifest}",
    )
    previews = first.outputs["previews"]
    expect(list(previews) == [state for state, _ in PET_ROWS], f"previews: {list(previews)}")
    with Image.open(previews["waving"].path) as gif:
        expect(gif.n_frames == 4, f"the waving preview has {gif.n_frames} frames")
    second = finished(
        fx.run("pet", input_files=PET, cwd=home, stand_in=stand_in.answer), "the second run"
    )
    # `base` is fx/select@1, which the engine runs every time: it keeps no result to read.
    ran = [p for p, step in second.steps.items() if step.cache == "miss" and p != "base"]
    expect(not ran, f"the second run ran these again instead of reading the cache: {ran}")
    # From a picture: the base is an edit of it, and every strip is drawn again from that base.
    # The picture is synthesized here.
    reference = home / "reference.png"
    Image.new("RGBA", (320, 320), (200, 120, 60, 255)).save(reference)
    third = finished(
        fx.run(
            "pet",
            input_files=PET,
            inputs={"reference": str(reference)},
            cwd=home,
            stand_in=stand_in.answer,
        ),
        "the run from a picture",
    )
    finished_steps = set(third.steps)
    expect("sketch" not in finished_steps, "the base was sketched although a picture was given")
    expect("redraw" in finished_steps, "the base was not redrawn from the picture")
    drawn = [path for path, step in third.steps.items() if path.endswith(".draw")]
    expect(
        drawn and all(third.steps[path].cache == "miss" for path in drawn),
        "the strips drawn from another base picture came from the cache",
    )
    return (
        "planned at $0 on Codex; a stand-in drew a base and 8 strips from it into a 9-state "
        "Codex pet, then cached; from a picture, the base is an edit and the strips redrawn"
    )


def pet_refused(home: Path) -> str:
    refused(fx.run("pet", input_files=PET, cwd=home), "the pet run")
    return "every strip is a Codex call, refused offline at $0"


def rigged_character(home: Path) -> str:
    plan = planned("rigged-character", home, input_files=["inputs/wren.yaml"])
    low, high = plan.estimate()
    return f"planned at ${low:.2f} – ${high:.2f} (plan-only: no review adapter, no Blender here)"


CHECKS: dict[str, tuple[str, Callable[[Path], str]]] = {
    "hello": ("hello", hello),
    "hello-ts": ("hello-ts", hello_ts),
    "image-recolor": ("image-recolor", image_recolor),
    "looping-parallax": ("looping-parallax", looping_parallax),
    "looping-parallax:refused": ("looping-parallax", looping_parallax_refused),
    "looping-parallax:meadow": ("looping-parallax", meadow_parallax),
    "looping-parallax:meadow-refused": ("looping-parallax", meadow_parallax_refused),
    "item-icons": ("item-icons", item_icons),
    "item-icons:refused": ("item-icons", item_icons_refused),
    "text-to-3d": ("text-to-3d", text_to_3d),
    "text-to-3d:refused": ("text-to-3d", text_to_3d_refused),
    "concept-gallery": ("concept-gallery", concept_gallery),
    "concept-gallery:refused": ("concept-gallery", concept_gallery_refused),
    "game-build": ("game-build", game_build),
    "game-build:refused": ("game-build", game_build_refused),
    "pet": ("pet", pet),
    "pet:refused": ("pet", pet_refused),
    "rigged-character": ("rigged-character", rigged_character),
}


def offline() -> None:
    for key in KEYS:
        os.environ.pop(key, None)
    os.environ["GRIDA_FX_NETWORK"] = "off"
    os.environ["GRIDA_FX_DISABLE_DOTENV"] = "1"
    os.environ.setdefault("GRIDA_FX_PYTHON", sys.executable)


def typescript(home: Path, check_types: bool) -> None:
    """Installs the checkout's ``@grida/fx`` into a TypeScript example's copy, as ``npm install``
    would (copied, not linked), with ``js/fx``'s ``typescript`` and ``@types/node``, then, with
    ``check_types``, checks the example's types with them."""
    expect((JS_SDK / "dist" / "host-entry.js").is_file(), "js/fx is not built: bun run build there")
    modules = home / "node_modules"
    (modules / "@grida" / "fx").mkdir(parents=True)
    shutil.copy2(JS_SDK / "package.json", modules / "@grida" / "fx" / "package.json")
    shutil.copytree(JS_SDK / "dist", modules / "@grida" / "fx" / "dist")
    (modules / "@types").mkdir()
    (modules / "@types" / "node").symlink_to(JS_SDK / "node_modules" / "@types" / "node")
    (modules / "typescript").symlink_to(JS_SDK / "node_modules" / "typescript")
    if not check_types:
        return
    node = os.environ.get("GRIDA_FX_NODE", "node")
    checked = subprocess.run(
        [node, str(modules / "typescript" / "bin" / "tsc"), "-p", str(home)],
        capture_output=True,
        text=True,
    )
    expect(checked.returncode == 0, f"tsc found errors:\n{checked.stdout}{checked.stderr}")


#: A markdown link's target, as written: ``[text](target)``.
LINK = re.compile(r"\]\(([^)\s]+)\)")


def self_contained() -> list[str]:
    """Every markdown link in an example that leaves its folder, as ``file: target``.

    An example is copied out on its own (a template, a user's project), so a link to anything
    outside it must be an absolute URL; links within it stay relative (AGENTS.md, "Examples run").
    """
    found = []
    for example in sorted(path for path in EXAMPLES.iterdir() if path.is_dir()):
        for page in sorted(example.rglob("*.md")):
            if any(part in {".venv", "runs", ".fx", "node_modules"} for part in page.parts):
                continue
            for target in LINK.findall(page.read_text(encoding="utf-8")):
                if re.match(r"^([a-z][a-z0-9+.-]*:|#)", target):
                    continue
                resolved = (page.parent / target.split("#")[0]).resolve()
                if not resolved.is_relative_to(example.resolve()):
                    found.append(f"{page.relative_to(ROOT)}: {target}")
    return found


def templates() -> dict[str, dict[str, Any]]:
    """The templates the engine offers, by example folder name."""
    index = json.loads((EXAMPLES / "templates.json").read_text(encoding="utf-8"))
    offered: dict[str, dict[str, Any]] = {}
    for entry in index["templates"]:
        folder = Path(entry["path"]).name
        if folder in offered:
            raise Failed(
                f"templates {offered[folder]['name']} and {entry['name']} share examples/{folder}. "
                "The example checker tests one template per folder."
            )
        offered[folder] = entry
    return offered


def template_problems(offered: dict[str, dict[str, Any]], members: dict[str, int]) -> list[str]:
    problems = []
    checked = {example for example, _ in CHECKS.values()}
    for folder, entry in offered.items():
        if folder not in checked:
            problems.append(f"template {entry['name']} ({folder}) has no check here")
        paths = ["fx.yaml"]
        if starter := entry.get("starter"):
            paths.append(starter["workflow_entry"])
            if inputs := starter.get("inputs_file"):
                paths.append(inputs)
        for path in paths:
            file = f"{entry['path']}/{path}"
            if file not in members:
                problems.append(f"template {entry['name']} needs {file}, absent from its archive")
            elif members[file] not in (0, stat.S_IFREG):
                problems.append(f"template {entry['name']} needs {file} as a regular archive file")
    return problems


def release_members(folders: set[str]) -> dict[str, int]:
    """Select committed example files and their archive types using Git's export rules."""
    archived = subprocess.run(
        ["git", "archive", "--format=zip", "--worktree-attributes", "HEAD", "--", "examples"],
        cwd=ROOT,
        capture_output=True,
        check=True,
    ).stdout
    with zipfile.ZipFile(io.BytesIO(archived)) as source:
        # Git ZIP archives omit the Unix mode for ordinary non-executable files.
        return {
            member.filename: stat.S_IFMT(member.external_attr >> 16)
            for member in source.infolist()
            if not member.is_dir() and Path(member.filename).parts[1] in folders
        }


def release_archive(members: dict[str, int]) -> bytes:
    """A release-shaped ``.tar.gz`` with selected files' working-tree contents."""
    buffer = io.BytesIO()
    with tarfile.open(
        fileobj=buffer,
        mode="w",
        format=tarfile.PAX_FORMAT,
        pax_headers={"comment": "0" * 40},
    ) as archive:
        root = tarfile.TarInfo("fx-check/")
        root.type = tarfile.DIRTYPE
        root.mode = 0o755
        archive.addfile(root)
        for name in sorted(members):
            path = ROOT / name
            if path.is_file() or path.is_symlink():
                archive.add(path, arcname=f"fx-check/{name}", recursive=False)
    return gzip.compress(buffer.getvalue())


def serve(archive: bytes) -> tuple[str, http.server.ThreadingHTTPServer]:
    """Serves ``archive`` on loopback, as codeload serves a tag's archive."""

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self) -> None:  # noqa: N802 (the handler's interface)
            self.send_response(200)
            self.send_header("content-type", "application/x-gzip")
            self.send_header("content-length", str(len(archive)))
            self.end_headers()
            self.wfile.write(archive)

        def log_message(self, *args: object) -> None:
            pass

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f"http://127.0.0.1:{server.server_address[1]}/gridaco/fx/tar.gz/vcheck", server


def started(entry: dict[str, Any], home: Path, source: str) -> dict[str, Any]:
    """Install through the CLI, with network on for the loopback source only."""
    environment = _api.engine_environment()
    environment.pop("GRIDA_FX_NETWORK", None)
    name, starter = entry["name"], entry.get("starter")
    args = ["add", name, str(home)] if starter else ["init", str(home), "--template", name]
    command = [str(_api.binary()), *args]
    result = subprocess.run(
        [*command, "--template-source", source, "--json"],
        env=environment,
        capture_output=True,
        text=True,
    )
    if result.returncode != 0:
        raise Failed(f"{args[0]} for {name} failed: {result.stderr.strip()}")
    outcome = json.loads(result.stdout)
    expect(outcome["template"] == {"name": name, "source": "local"}, f"wrong template for {name}")
    expect(
        outcome["created"] and Path(outcome["project_root"]) == home.resolve(),
        f"wrong root for {name}",
    )
    for file in ("fx.yaml", "AGENTS.md", ".gitignore", ".agents/skills/grida-fx/SKILL.md"):
        expect((home / file).is_file(), f"{args[0]} for {name} wrote no {file}")
    if starter:
        for key in ("workflow_entry", "inputs_file", "prerequisites"):
            expect(
                outcome.get(key) == starter.get(key, [] if key == "prerequisites" else None),
                f"wrong {key} for {name}",
            )
        missing = [
            file for file in starter.get("required_inputs", []) if not (home / file).is_file()
        ]
        expect(outcome["missing_inputs"] == missing, f"wrong missing_inputs for {name}")
    return outcome


def main(names: list[str]) -> int:
    unknown = sorted(set(names) - set(CHECKS) - {"self-contained", "templates"})
    if unknown:
        print(f"check_examples: no check {', '.join(unknown)}; the checks: {', '.join(CHECKS)}")
        return 2
    offline()
    failures = 0
    try:
        offered = templates()
    except Failed as failure:
        print(f"FAIL templates: {failure}")
        return 1
    members = release_members(set(offered))
    if not names or "templates" in names:
        problems = template_problems(offered, members)
        if problems:
            failures += 1
            print("FAIL templates: " + "; ".join(problems))
        else:
            names_offered = ", ".join(entry["name"] for entry in offered.values())
            print(f"ok   templates: {names_offered} each have a check and ship")
    url, server = serve(release_archive(members))
    typed: set[str] = set()  # the TypeScript examples whose types are checked: once each
    if not names or "self-contained" in names:
        leaving = self_contained()
        if leaving:
            failures += 1
            print("FAIL self-contained: links that leave their example; make them absolute URLs:")
            for link in leaving:
                print(f"     {link}")
        else:
            print("ok   self-contained: every example links outside itself by absolute URL")
    for name, (example, check) in CHECKS.items():
        if names and name not in names:
            continue
        with tempfile.TemporaryDirectory(prefix="fx-example-") as scratch:
            home = Path(scratch) / example
            try:
                outcome = {}
                if example in offered:
                    outcome = started(offered[example], home, url)
                else:
                    shutil.copytree(
                        EXAMPLES / example,
                        home,
                        ignore=shutil.ignore_patterns(
                            ".fx",
                            "runs",
                            ".venv",
                            ".showcase-inputs",
                            "node_modules",
                            ".env",
                            ".env.*",
                        ),
                    )
                if (home / "package.json").is_file():
                    typescript(home, check_types=example not in typed)
                    typed.add(example)
                detail = check(home)
                if "workflow_entry" in outcome:
                    missing = [
                        file for file in outcome["missing_inputs"] if not (home / file).is_file()
                    ]
                    expect(
                        not missing,
                        f"starter inputs missing after fixture setup: {', '.join(missing)}",
                    )
                    inputs = outcome.get("inputs_file")
                    planned(outcome["workflow_entry"], home, input_files=[inputs] if inputs else [])
                print(f"ok   {name}: {detail}")
            except Failed as failure:
                failures += 1
                print(f"FAIL {name}: {failure}")
            except Exception:  # an SDK or engine error is a failed check, not a crash
                failures += 1
                print(f"FAIL {name}:\n{traceback.format_exc()}")
    server.shutdown()
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
