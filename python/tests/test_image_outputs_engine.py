"""Exercise image formats and ordered layers through the real engine with synthetic media."""

from __future__ import annotations

import hashlib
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


ENCODE = """\
fx: workflow/v1
id: encode
title: Local WebP
inputs:
  source: {type: file, kind: image}
steps:
  encode:
    uses: fx/image.encode@1
    with:
      image: ${{ inputs.source }}
      format: webp
outputs:
  image: ${{ steps.encode.outputs.image }}
"""


@pytest.mark.parametrize("mode", ["RGB", "RGBA", "L", "LA", "P", "1"])
def test_webp_pixels_and_receipt(project, mode) -> None:
    root, _ = project
    # Odd width, fully transparent nonblack pixels and all 256 alpha levels.
    rgba = Image.frombytes(
        "RGBA", (257, 3), b"".join(bytes((43, i % 256, 170, i % 256)) for i in range(771))
    )
    original = rgba.convert(mode)
    if mode == "P":
        original = Image.frombytes("P", rgba.size, rgba.getchannel("G").tobytes())
        original.putpalette(bytes(range(256)) * 3)
        original.info["transparency"] = bytes(range(256))
    source = root / "source.png"
    original.save(source, bits=8)
    expected = original.convert("RGBA")
    for quality in (None, 0, 85, 100):
        settings = "" if quality is None else f"      quality: {quality}\n"
        (root / "local.yaml").write_text(ENCODE.replace("outputs:", settings + "outputs:"))
        run = fx.run(
            "local.yaml", cwd=root, inputs={"source": "source.png"}, run_dir=f"runs/{quality}"
        )
        assert run.ok, run.failures
        image = run.outputs["image"]
        assert isinstance(image, RunFile) and image.kind == "image/webp"
        data = image.read_bytes()
        assert data[:4] == b"RIFF" and data[8:12] == b"WEBP"
        assert (b"VP8L" if quality is None else b"VP8 ") in data
        assert image.size == len(data) and image.digest == hashlib.sha256(data).hexdigest()
        assert (run.run_dir / "outputs/image.webp").read_bytes() == data
        assert (run.run_dir / "files/encode/image.webp").read_bytes() == data
        terminal = json.loads((run.run_dir / "events.jsonl").read_text().splitlines()[-1])
        assert terminal["output_files"] == [
            {"output": "image", "path": "outputs/image.webp", "digest": image.digest}
        ]
        facts = run.steps["encode"].facts
        assert facts["source_digest"] == hashlib.sha256(source.read_bytes()).hexdigest()
        assert facts["format"] == "webp" and facts["lossless"] is (quality is None)
        assert facts.get("quality") == quality
        with Image.open(io.BytesIO(data)) as decoded:
            assert decoded.size == original.size and decoded.format == "WEBP"
            actual = decoded.convert("RGBA")
            assert actual.getchannel("A").tobytes() == expected.getchannel("A").tobytes()
            if quality is None:
                assert actual.tobytes() == expected.tobytes()


@pytest.mark.parametrize(
    ("case", "reason"),
    [
        ("animation", "animated PNG"),
        ("16bit", "16-bit"),
        ("truncated", "valid still PNG"),
        ("oversize", "pixels per side"),
    ],
)
def test_webp_refuses_unsupported_pngs(project, case, reason) -> None:
    root, _ = project
    source = root / "source.png"
    if case == "animation":
        Image.new("RGB", (1, 1), "red").save(
            source, save_all=True, append_images=[Image.new("RGB", (1, 1), "blue")]
        )
    elif case == "16bit":
        Image.new("I;16", (1, 1), 513).save(source)
    elif case == "oversize":
        Image.new("L", (16384, 1)).save(source)
    else:
        source.write_bytes(source.read_bytes()[:-18])
    (root / "local.yaml").write_text(ENCODE)
    run = fx.run("local.yaml", cwd=root, inputs={"source": "source.png"}, run_dir="runs/bad")
    assert not run.ok and reason in run.failures["encode#1"].message
    assert not list(run.run_dir.rglob("*.webp"))


def test_webp_retry_after_encoding_timeout_reuses_generation(project) -> None:
    root, media = project
    calls = []

    def answer(call):
        calls.append(call.request)
        return fx.Answer(files={"image": media["png"]((53, 21, 11, 127), (1024, 1024))})

    workflow = (root / "webp.yaml").read_text()
    (root / "partial.yaml").write_text(
        workflow.replace("  encode:\n", "  encode:\n    timeout: 0.001\n")
    )
    failed = fx.run("partial.yaml", cwd=root, run_dir="runs/partial", stand_in=answer)
    assert not failed.ok and "ran past" in failed.failures["encode#1"].message
    assert (failed.run_dir / "files/draw/image.png").is_file()
    assert not list(failed.run_dir.rglob("*.webp"))
    for i, quality in enumerate((85, 50, 85)):
        run = fx.run(
            "webp.yaml", cwd=root, run_dir=f"runs/{i}", inputs={"quality": quality}, stand_in=answer
        )
        assert run.ok, run.failures
        assert run.steps["draw"].cache == "hit"
        assert run.steps["encode"].cache == ("hit" if i == 2 else "miss")
        assert run.steps["encode"].facts["quality"] == quality
    assert len(calls) == 1
    assert "quality" not in calls[0] and "export" not in calls[0] and "format" not in calls[0]


@pytest.mark.parametrize(
    ("replacement", "message"),
    [
        ("format: jpeg", "format must be webp"),
        ("format: webp\n      quality: 101", "integer from 0 to 100"),
        ("format: webp\n      quality: -1", "integer from 0 to 100"),
        ("format: webp\n      quality: 2.5", "integer from 0 to 100"),
        ("format: webp\n      quality: true", "integer from 0 to 100"),
    ],
)
def test_webp_invalid_plan(project, replacement, message) -> None:
    root, _ = project
    (root / "local.yaml").write_text(ENCODE.replace("format: webp", replacement))
    plan = fx.plan("local.yaml", cwd=root, inputs={"source": "source.png"})
    assert any(message in problem["message"] for problem in plan.problems), plan.problems


@pytest.mark.parametrize("kind", ["gif", "svg"])
def test_webp_rejects_incompatible_generation_before_dispatch(project, kind) -> None:
    root, _ = project
    workflow = (root / "webp.yaml").read_text().replace("generate@1", "generate@2")
    (root / "wrong.yaml").write_text(
        workflow.replace("Draw a kite}", "Draw a kite, output_format: " + kind + "}")
    )
    plan = fx.plan("wrong.yaml", cwd=root)
    assert any(f"expects image/png, got image/{kind}" in p["message"] for p in plan.problems)


def test_webp_rejects_known_non_image_and_reencoding(project) -> None:
    root, _ = project
    second = """\
  second:
    uses: fx/image.encode@1
    with:
      image: ${{ steps.encode.outputs.image }}
      format: webp
"""
    (root / "two.yaml").write_text(ENCODE.replace("\noutputs:", "\n" + second + "outputs:"))
    plan = fx.plan("two.yaml", cwd=root, inputs={"source": "source.png"})
    assert any("expects image/png, got image/webp" in p["message"] for p in plan.problems)
    (root / "local.yaml").write_text(ENCODE)
    (root / "other.jpg").write_bytes(b"wrong kind")
    plan = fx.plan("local.yaml", cwd=root, inputs={"source": "other.jpg"})
    assert any("needs image/png, got image/jpeg" in p["message"] for p in plan.problems)
    text = """\
  text:
    uses: fx/text.generate@1
    with: {prompt: Write a caption}
"""
    workflow = ENCODE.replace("  encode:\n", text + "  encode:\n").replace(
        "inputs.source", "steps.text.outputs.text"
    )
    (root / "text.yaml").write_text(workflow)
    plan = fx.plan("text.yaml", cwd=root, inputs={"source": "source.png"})
    assert any("needs image/png, got text/plain" in p["message"] for p in plan.problems), (
        plan.problems
    )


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
