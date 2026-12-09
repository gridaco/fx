"""Exercise image output answer shapes through a managed adapter host."""

from __future__ import annotations

import os
import runpy
import shutil
import sys
from pathlib import Path

import pytest

import grida.fx as fx
from grida.fx import _api

HARNESS = Path(__file__).resolve().parents[2] / "fixtures/image-outputs/harness"
ENGINE = Path(os.environ.get(_api.BINARY_VARIABLE) or _api._packaged_binary()).resolve()
pytestmark = pytest.mark.skipif(
    os.name != "posix" or not ENGINE.is_file(), reason="needs a built engine on POSIX"
)

PROVIDER = """\
providers:
  acme:
    base_url: { default: "https://api.acme.test" }
    adapter: acme.py#managed
"""

ADAPTER = """\
from grida.fx import Accepted, Answered, adapter

from stand_in import answer


def send(call):
    image = answer(call)
    return Answered(files=image.files, data=image.data, cost_usd=0.02)


def submit(call):
    return Accepted({"request_id": "acme-layers"})


def collect(call):
    assert call.handle == {"request_id": "acme-layers"}
    image = answer(call)
    return Answered(files=image.files, data=image.data, cost_usd=0.04)


managed = adapter(
    requests=["image.generate"],
    jobs=["image.decompose"],
    send=send,
    submit=submit,
    collect=collect,
    version=1,
)
"""


@pytest.fixture
def project(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    root = tmp_path / "project"
    shutil.copytree(HARNESS, root)
    with (root / "fx.yaml").open("a", encoding="utf-8") as file:
        file.write(PROVIDER)
    (root / "acme.py").write_text(ADAPTER, encoding="utf-8")
    monkeypatch.setenv(_api.BINARY_VARIABLE, str(ENGINE))
    monkeypatch.setenv("GRIDA_FX_PYTHON", sys.executable)
    monkeypatch.setenv("GRIDA_FX_NETWORK", "off")
    monkeypatch.setenv("GRIDA_FX_DISABLE_DOTENV", "1")
    return root, runpy.run_path(str(root / "stand_in.py"))


@pytest.mark.parametrize("format", ["png", "svg", "gif"])
def test_managed_adapter_answer_kind_follows_request(project, format: str) -> None:
    root, media = project
    result = fx.run(
        "generate.yaml",
        cwd=root,
        live=True,
        max_usd=1,
        run_dir="runs/generated",
        inputs={"format": format, "prompt": "with preview"},
    )
    assert result.ok, result.failures
    assert result.cost == pytest.approx(0.02)
    image = result.outputs["image"]
    png = media["png"]((43, 167, 170, 255))
    kind, contents = {
        "png": ("image/png", png),
        "svg": ("image/svg+xml", media["SVG"]),
        "gif": ("image/gif", media["gif"]()),
    }[format]
    assert image.kind == kind
    assert image.read_bytes() == contents
    preview = result.outputs.get("preview")
    if format == "svg":
        assert preview.kind == "image/png"
        assert preview.read_bytes() == png
    else:
        assert preview is None


def test_managed_preview_only_fails_with_one_charge(project) -> None:
    root, media = project
    result = fx.run(
        "generate.yaml",
        cwd=root,
        live=True,
        max_usd=1,
        run_dir="runs/preview",
        inputs={"format": "svg", "prompt": "only preview"},
    )
    assert result.failed == ["draw#1"]
    assert "preview without the requested SVG" in result.failures["draw#1"].message
    assert result.cost == pytest.approx(0.02)
    attempts = [event for event in result.events if event["event"] == "call_attempt_failed"]
    assert len(attempts) == 1 and attempts[0]["retryable"] is False
    assert attempts[0]["charged_usd"] == pytest.approx(0.02)
    preview = attempts[0]["attempt_preview"]
    assert (result.run_dir / "attempts" / f"{preview['digest']}.png").read_bytes() == media["png"](
        (43, 167, 170, 255)
    )


def test_managed_collected_layers_follow_answer_order(project) -> None:
    root, media = project
    png = media["png"]
    (root / "source.png").write_bytes(png((43, 167, 170, 255)))
    result = fx.run(
        "decompose.yaml",
        cwd=root,
        live=True,
        max_usd=1,
        run_dir="runs/layers",
        inputs={"source": "source.png", "instructions": "three"},
    )
    assert result.ok, result.failures
    assert result.cost == pytest.approx(0.04)
    layers = result.outputs["layers"]
    assert [layer.kind for layer in layers] == ["image/png"] * 3
    assert [layer.read_bytes() for layer in layers] == [
        png((0, 0, 255, 255)),
        png((255, 0, 0, 128)),
        png((0, 255, 0, 255)),
    ]
