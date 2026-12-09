"""Exercise image formats and ordered layers through the real engine with synthetic media."""

from __future__ import annotations

import io
import json
import os
import runpy
import shutil
import subprocess
import sys
from pathlib import Path

import pytest
from PIL import Image

import grida.fx as fx
from grida.fx import _api
from grida.fx._api import RunFile

REPO = Path(__file__).resolve().parents[2]
HARNESS = REPO / "fixtures/image-outputs/harness"
ENGINE = Path(os.environ.get(_api.BINARY_VARIABLE) or _api._packaged_binary()).resolve()
pytestmark = pytest.mark.skipif(
    os.name != "posix" or not ENGINE.is_file(), reason="needs a built engine on POSIX"
)


@pytest.fixture
def project(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    root = tmp_path / "project"
    shutil.copytree(HARNESS, root)
    monkeypatch.setenv(_api.BINARY_VARIABLE, str(ENGINE))
    monkeypatch.setenv("GRIDA_FX_PYTHON", sys.executable)
    monkeypatch.setenv("GRIDA_FX_NETWORK", "off")
    monkeypatch.setenv("GRIDA_FX_DISABLE_DOTENV", "1")
    media = runpy.run_path(str(root / "stand_in.py"))
    (root / "source.png").write_bytes(media["png"]((43, 167, 170, 255)))
    return root, media


@pytest.mark.parametrize("prompt", ["with preview", "svg only"])
def test_svg_is_delivered_on_image(project, prompt: str) -> None:
    root, media = project
    result = fx.run(
        "generate.yaml",
        cwd=root,
        run_dir="runs/svg",
        inputs={"format": "svg", "prompt": prompt},
        stand_in=media["answer"],
    )
    assert result.ok, result.failures
    result.deliver({"image": "design.svg"}, root=root)
    image = result.outputs["image"]
    assert isinstance(image, RunFile) and image.kind == "image/svg+xml"
    assert image.read_bytes() == (root / "design.svg").read_bytes() == media["SVG"]
    assert (root / "runs/svg/outputs/image.svg").read_bytes() == media["SVG"]
    preview = result.outputs.get("preview")
    if prompt == "with preview":
        assert isinstance(preview, RunFile) and preview.kind == "image/png"
        assert preview.read_bytes() == media["png"]((43, 167, 170, 255))
    else:
        assert preview is None


def test_svg_preview_only_fails_once_and_retains_attempt_artifact(project) -> None:
    root, media = project
    result = fx.run(
        "generate.yaml",
        cwd=root,
        run_dir="runs/preview",
        inputs={"format": "svg", "prompt": "only preview"},
        stand_in=media["answer"],
    )
    assert not result.ok
    assert "preview without the requested SVG" in result.failures["draw#1"].message
    assert result.outputs["image"] == {"failed": "draw#1"}
    failures = [event for event in result.events if event["event"] == "call_attempt_failed"]
    assert len(failures) == 1 and failures[0]["retryable"] is False
    assert failures[0]["charged_usd"] == 0
    preview = failures[0]["attempt_preview"]
    assert preview["kind"] == "image/png"
    assert (result.run_dir / "attempts" / f"{preview['digest']}.png").read_bytes() == (
        media["png"]((43, 167, 170, 255))
    )
    record = fx.load_run(result.run_dir)
    attempts = record.inspection["run"]["call_attempt_failures"]
    assert [entry["attempt_preview"]["digest"] for entry in attempts] == [preview["digest"]]
    files = record.list_files(instance_id="draw#1")
    assert any(
        entry.target.get("artifact", {}).get("digest") == preview["digest"] for entry in files
    )


def test_gif_cli_delivery_and_call_cache_keep_animation(project) -> None:
    root, media = project
    generate = (root / "generate.yaml").read_text(encoding="utf-8")
    # An unused render variable changes the step identity and leaves the call identity alone.
    (root / "replay.yaml").write_text(
        generate.replace(
            "      output_format:", "      vars: { replay: true }\n      output_format:"
        ),
        encoding="utf-8",
    )
    (root / "inputs.yaml").write_text("format: gif\n", encoding="utf-8")
    for index, target in enumerate(("generate.yaml", "replay.yaml")):
        completed = subprocess.run(
            [
                str(ENGINE),
                "run",
                target,
                "--inputs",
                "inputs.yaml",
                "--run",
                f"runs/gif{index}",
                "--stand-in",
                "stand_in.py#answer",
                "--deliver",
                f"image=motion{index}.gif",
                "--no-view",
            ],
            cwd=root,
            capture_output=True,
            text=True,
            check=False,
            timeout=30,
        )
        assert completed.returncode == 0, completed.stdout + completed.stderr
        encoded = (root / f"motion{index}.gif").read_bytes()
        assert encoded == media["gif"]()
        with Image.open(io.BytesIO(encoded)) as image:
            assert image.n_frames == 2
            for frame, (duration, rgb) in enumerate(((70, (255, 0, 0)), (130, (0, 0, 255)))):
                image.seek(frame)
                assert image.info["duration"] == duration
                assert image.convert("RGB").getpixel((0, 0)) == rgb
        events = [
            json.loads(line)
            for line in (root / f"runs/gif{index}/events.jsonl").read_text().splitlines()
        ]
        assert [event["cached"] for event in events if event["event"] == "call"] == [bool(index)]


@pytest.mark.parametrize(("instructions", "count"), [("two", 2), ("three", 3)])
def test_layers_keep_compositing_order_and_alpha_after_replay(project, instructions, count) -> None:
    root, media = project
    calls = []

    def answer(call):
        calls.append(call.key)
        return media["answer"](call)

    for folder in ("initial", "cached"):
        result = fx.run(
            "decompose.yaml",
            cwd=root,
            run_dir=f"runs/{folder}",
            inputs={"source": "source.png", "instructions": instructions},
            stand_in=answer,
        )
        assert result.ok, result.failures
        result.deliver({"layers": f"{folder}/{{key}}.png"}, root=root)
        layers = result.outputs["layers"]
        assert len(layers) == count
        canvas = Image.new("RGBA", media["DIMENSIONS"])
        for i, layer in enumerate(layers):
            assert isinstance(layer, RunFile) and layer.kind == "image/png"
            assert (root / f"{folder}/{i}.png").read_bytes() == layer.read_bytes()
            with Image.open(io.BytesIO(layer.read_bytes())) as plate:
                pixels = plate.convert("RGBA")
                if i == 1:
                    assert pixels.getpixel((0, 0)) == (255, 0, 0, 128)
                canvas = Image.alpha_composite(canvas, pixels)
        assert canvas.getpixel((0, 0)) == ((128, 0, 127, 255) if count == 2 else (0, 255, 0, 255))
    assert len(calls) == 1


@pytest.mark.parametrize(
    ("instructions", "reason"), [("singleton", "at least two"), ("unaligned", "canvas")]
)
def test_malformed_layers_publish_no_output(project, instructions, reason) -> None:
    root, media = project
    result = fx.run(
        "decompose.yaml",
        cwd=root,
        run_dir="runs/malformed",
        inputs={"source": "source.png", "instructions": instructions},
        stand_in=media["answer"],
    )
    assert not result.ok
    assert reason in result.failures["split#1"].message
    assert result.outputs["layers"] == {"failed": "split#1"}


def test_legacy_png_call_replays_when_v2_omits_format(project) -> None:
    root, media = project
    calls = []

    def answer(call):
        calls.append(call.request)
        return media["answer"](call)

    template = """\
fx: workflow/v1
id: png
title: PNG
steps:
  draw:
    uses: fx/image.generate@{major}
    with: {prompt: Draw a kite}
outputs:
  image: ${{ steps.draw.outputs.image }}
"""
    for major in (1, 2):
        target = f"png{major}.yaml"
        (root / target).write_text(template.replace("{major}", str(major)), encoding="utf-8")
        result = fx.run(target, cwd=root, run_dir=f"runs/png{major}", stand_in=answer)
        assert result.ok, result.failures
        assert result.outputs["image"].kind == "image/png"
        assert [event["cached"] for event in result.events if event["event"] == "call"] == [
            major == 2
        ]
    assert len(calls) == 1 and "output_format" not in calls[0]
