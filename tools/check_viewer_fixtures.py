"""Generate and check the canonical viewer development fixtures, entirely offline.

    uv run --project python python tools/check_viewer_fixtures.py
    uv run --project python python tools/check_viewer_fixtures.py --output .fx/viewer-fixtures/demo

Without --output, all generated data is temporary. With it, keep real plans, runs,
read-only viewer responses and a report for manual UI development. The destination
must be empty. No provider keys, dotenv, live mode or paid calls are used.
"""

from __future__ import annotations

import argparse
import copy
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request
import wave
from collections.abc import Iterator
from contextlib import contextmanager
from pathlib import Path
from typing import Any

from PIL import Image

import grida.fx as fx

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "fixtures" / "viewer"
PROVIDER_KEYS = (
    "GG_API_KEY",
    "OPENAI_API_KEY",
    "OPENROUTER_API_KEY",
    "FAL_KEY",
    "TRIPO_API_KEY",
    "MESHY_API_KEY",
    "ELEVENLABS_API_KEY",
)
WORKFLOWS = {
    "topology": "viewer-topology",
    "failure": "viewer-failure",
    "running": "viewer-running",
    "takes": "viewer-takes",
    "ports": "viewer-ports",
    "dynamic-failure": "viewer-dynamic-failure",
    "nesting": "viewer-nesting",
    "nesting-failure": "viewer-nesting-failure",
    "posters": "viewer-posters",
    "media-previews": "viewer-media-previews",
}


def expect(condition: object, message: str) -> None:
    if not condition:
        raise ValueError(message)


def offline() -> None:
    for key in PROVIDER_KEYS:
        os.environ.pop(key, None)
    os.environ["GRIDA_FX_DISABLE_DOTENV"] = "1"
    os.environ["GRIDA_FX_NETWORK"] = "off"
    os.environ["GRIDA_FX_PYTHON"] = sys.executable


def write_json(path: Path, document: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(document, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def events(path: Path) -> list[dict[str, Any]]:
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line]


def prepare_output(path: Path) -> Path:
    destination = path.absolute()
    for parent in [destination, *destination.parents]:
        expect(not parent.is_symlink(), f"the output path contains a symbolic link: {parent}")
    destination = destination.resolve(strict=False)
    source = SOURCE.resolve()
    expect(
        not destination.is_relative_to(source) and not source.is_relative_to(destination),
        "the output directory must not overlap the fixture source",
    )
    expect(not destination.exists() or destination.is_dir(), "the output must be a directory")
    expect(
        not destination.exists() or not any(destination.iterdir()),
        f"the output directory is not empty: {destination}; choose a new directory",
    )
    destination.mkdir(parents=True, exist_ok=True)
    return destination


@contextmanager
def viewer(run: Path, logs: Path) -> Iterator[tuple[str, urllib.request.OpenerDirector]]:
    """Use the public CLI and HTTP contract, without importing viewer internals."""
    logs.parent.mkdir(parents=True, exist_ok=True)
    with logs.open("w", encoding="utf-8") as stream:
        process = subprocess.Popen(
            [sys.executable, "-m", "grida.fx", "view", "--run", str(run), "--no-open"],
            cwd=run.parent,
            env=os.environ.copy(),
            stdout=stream,
            stderr=subprocess.STDOUT,
        )
    try:
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            logged = logs.read_text(encoding="utf-8")
            address = re.search(r"^http://127\.0\.0\.1:\d+/\s*$", logged, re.MULTILINE)
            if address:
                yield (
                    address.group().strip(),
                    urllib.request.build_opener(urllib.request.ProxyHandler({})),
                )
                return
            expect(process.poll() is None, f"viewer exited before listening: {logged.strip()}")
            time.sleep(0.025)
        raise ValueError("viewer did not report a loopback URL within 15 seconds")
    finally:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=5)


def project_run(run: Path, output: Path, name: str) -> dict[str, Any]:
    with viewer(run, output / "logs" / f"{name}.log") as (base, client):
        with client.open(base + "api/view", timeout=5) as response:
            document = json.load(response)
        expect(document.get("kind") == "fx-viewer-run-v1", f"{name}: no run response")
        for artifact in document["artifacts"]:
            if artifact["available"]:
                expect(
                    artifact["url"] == f"/api/artifacts/{artifact['digest']}",
                    f"{name}: a file has a noncanonical artifact URL",
                )
                with client.open(base.rstrip("/") + artifact["url"], timeout=5) as response:
                    content = response.read()
                    expect(len(content) == artifact["size"], f"{name}: wrong file size")
                    expect(
                        hashlib.sha256(content).hexdigest() == artifact["digest"],
                        f"{name}: served bytes differ from their recorded digest",
                    )
        write_json(output / "views" / f"{name}.json", document)
        return document


def running_prefix(completed: Path, target: Path, path: str) -> None:
    """Keep a genuine event prefix, not a fabricated or still-running workflow."""
    recorded = events(completed / "events.jsonl")
    boundary = next(
        (
            index
            for index, event in enumerate(recorded)
            if event.get("event") == "node_started" and event.get("path") == path
        ),
        None,
    )
    expect(boundary is not None, f"the running fixture did not start its {path} step")
    shutil.copytree(completed, target)
    lines = (completed / "events.jsonl").read_bytes().splitlines(keepends=True)
    (target / "events.jsonl").write_bytes(b"".join(lines[: boundary + 1]))


def missing_artifact(completed: Path, target: Path, digest: str | list[str]) -> None:
    """Damage only a copy of a real run to exercise unavailable-artifact presentation."""
    shutil.copytree(completed, target)
    wanted = {digest} if isinstance(digest, str) else set(digest)
    removed = set()
    for path in target.rglob("*"):
        if path.is_file() and (found := hashlib.sha256(path.read_bytes()).hexdigest()) in wanted:
            path.unlink()
            removed.add(found)
    expect(removed == wanted, "the missing-artifact fixture did not remove each placed file")


def legacy_graph(document: dict[str, Any]) -> dict[str, Any]:
    """Remove optional display metadata, preserving the old graph and authored values."""
    old = copy.deepcopy(document)
    for field in ("scopes", "value_views", "value_links"):
        old.pop(field, None)
    for definition in old.get("types", {}).values():
        definition.pop("ports", None)
    for instance in old.get("instances", []):
        instance.pop("bindings", None)
        instance.pop("interface_bindings", None)
    return old


def legacy_run(completed: Path, target: Path) -> None:
    """Copy a genuine run without the new display metadata to check old-record fallback."""
    shutil.copytree(completed, target)
    plan = json.loads((target / "plan.json").read_text(encoding="utf-8"))
    write_json(target / "plan.json", legacy_graph(plan))
    recorded = [
        event for event in events(target / "events.jsonl") if event.get("event") != "scopes_updated"
    ]
    for event in recorded:
        if event.get("event") in {"node_started", "node_failed", "node_skipped"}:
            for field in ("ports", "bindings", "interface_bindings", "needs", "judges"):
                event.pop(field, None)
    (target / "events.jsonl").write_text(
        "".join(json.dumps(event, sort_keys=True) + "\n" for event in recorded), encoding="utf-8"
    )


def checked_run(
    home: Path,
    target: str,
    folder: Path,
    *,
    succeeded: bool = True,
    inputs: dict[str, Any] | None = None,
) -> fx.RunResult:
    result = fx.run(target, cwd=home, run_dir=folder, max_usd=0, inputs=inputs)
    expect(result.ok == succeeded, f"{target}: unexpected success/failure: {result.failures}")
    expect(result.cost == 0, f"{target}: a fixture recorded nonzero spend")
    expect(
        not any(event.get("event") == "call" for event in result.events),
        f"{target}: a fixture attempted a paid call",
    )
    return result


def prepare_project(output: Path, focus: str | None = None) -> tuple[Path, dict[str, Any]]:
    """Copy source only, with either the broad baseline or one focused case's expectations."""
    home = output / "project"
    shutil.copytree(
        SOURCE,
        home,
        ignore=shutil.ignore_patterns(".env*", ".fx", "runs", "__pycache__", "*.pyc"),
    )
    expected = json.loads((SOURCE / "expected.json").read_text(encoding="utf-8"))
    if focus is not None:
        for section in ["plans", "views"]:
            expected[section] = [
                case for case in expected[section] if case["file"] == f"{focus}.json"
            ]
            expect(expected[section], f"no {section} expectation for {focus}")
    write_json(output / "expected.json", expected)
    return home, expected


def check_browser_contracts(output: Path) -> None:
    subprocess.run(
        [
            "bun",
            "--no-env-file",
            "run",
            str(ROOT / "tools" / "check_viewer_fixtures.ts"),
            str(output),
        ],
        cwd=ROOT,
        check=True,
    )


def generate_media_previews(output: Path) -> dict[str, Any]:
    """Generate the combined media case alone for a short, inspectable preview session."""
    offline()
    home, _ = prepare_project(output, "media-previews")
    workflow = WORKFLOWS["media-previews"]
    planned = fx.plan(workflow, cwd=home, max_usd=0)
    expect(planned.ok, f"{workflow}: planning problems: {planned.problems}")
    expect(planned.estimate() == (0.0, 0.0), f"{workflow}: nonzero plan estimate")
    write_json(output / "plans" / "media-previews.json", planned.document)
    result = checked_run(home, workflow, output / "runs" / "media-previews")
    validate_media_previews(result)
    document = project_run(output / "runs" / "media-previews", output, "media-previews")
    check_browser_contracts(output)
    report = {
        "kind": "fx-viewer-fixture-report-v1",
        "provider_calls": 0,
        "charged_usd": 0,
        "views": {
            "media-previews": {
                "state": document["state"],
                "nodes": len(document["nodes"]),
                "available_artifacts": sum(item["available"] for item in document["artifacts"]),
            }
        },
    }
    write_json(output / "report.json", report)
    return report


def generate(output: Path) -> dict[str, Any]:
    home, expected = prepare_project(output)
    for name, workflow in WORKFLOWS.items():
        planned = fx.plan(workflow, cwd=home, max_usd=0)
        expect(planned.ok, f"{workflow}: planning problems: {planned.problems}")
        expect(planned.estimate() == (0.0, 0.0), f"{workflow}: nonzero plan estimate")
        write_json(output / "plans" / f"{name}.json", planned.document)
        if name in {"ports", "nesting"}:
            write_json(output / "plans" / f"{name}-legacy.json", legacy_graph(planned.document))

    cold = checked_run(home, WORKFLOWS["topology"], output / "runs" / "cold")
    cached = checked_run(home, WORKFLOWS["topology"], output / "runs" / "cached")
    expect(cold.steps, "the topology fixture completed no steps")
    expect(
        sorted(path for path, step in cached.steps.items() if step.cache != "hit")
        == expected["warm_cache_miss_paths"],
        "the warm topology run changed which steps reuse the cache",
    )
    expect(cold.outputs.keys() == cached.outputs.keys(), "the warm run changed its output ports")
    checked_run(home, WORKFLOWS["failure"], output / "runs" / "failure", succeeded=False)
    dynamic_failure = checked_run(
        home, WORKFLOWS["dynamic-failure"], output / "runs" / "dynamic-failure", succeeded=False
    )
    takes = checked_run(home, WORKFLOWS["takes"], output / "runs" / "takes")
    ports = checked_run(home, WORKFLOWS["ports"], output / "runs" / "ports")
    posters = checked_run(home, WORKFLOWS["posters"], output / "runs" / "posters")
    media_previews = checked_run(
        home, WORKFLOWS["media-previews"], output / "runs" / "media-previews"
    )
    for missing, port in [("posters-missing", "poster"), ("posters-source-missing", "video")]:
        missing_artifact(
            output / "runs" / "posters",
            output / "runs" / missing,
            [posters.outputs[f"{name}_{port}"].digest for name in ["ffv1", "native"]],
        )
    nesting = checked_run(home, WORKFLOWS["nesting"], output / "runs" / "nesting")
    nesting_failure = checked_run(
        home, WORKFLOWS["nesting-failure"], output / "runs" / "nesting-failure", succeeded=False
    )
    legacy_run(output / "runs" / "ports", output / "runs" / "ports-legacy")
    legacy_run(output / "runs" / "nesting", output / "runs" / "nesting-legacy")
    alternative = checked_run(
        home, WORKFLOWS["topology"], output / "runs" / "alternative", inputs={"enabled": False}
    )
    checked_run(home, WORKFLOWS["running"], output / "runs" / "running-completed")
    running_prefix(
        output / "runs" / "running-completed",
        output / "runs" / "running",
        expected["running_step"],
    )
    missing_artifact(
        output / "runs" / "cold", output / "runs" / "missing", cold.outputs["sheet"].digest
    )

    documents = {
        name: project_run(output / "runs" / name, output, name)
        for name in [
            "cold",
            "cached",
            "alternative",
            "failure",
            "dynamic-failure",
            "nesting",
            "nesting-failure",
            "nesting-legacy",
            "takes",
            "ports",
            "ports-legacy",
            "running",
            "missing",
            "posters",
            "posters-missing",
            "posters-source-missing",
            "media-previews",
        ]
    }
    validate_scenarios(output, documents, cold, cached, alternative, takes)
    validate_ports(ports)
    validate_dynamic_failure(dynamic_failure, documents["dynamic-failure"])
    validate_nesting(nesting, nesting_failure)
    validate_posters(posters)
    validate_media_previews(media_previews)
    check_browser_contracts(output)
    report = {
        "kind": "fx-viewer-fixture-report-v1",
        "provider_calls": 0,
        "charged_usd": 0,
        "running_is_recorded_prefix": True,
        "legacy_is_metadata_omission": True,
        "views": {
            name: {
                "state": document["state"],
                "nodes": len(document["nodes"]),
                "available_artifacts": sum(item["available"] for item in document["artifacts"]),
            }
            for name, document in documents.items()
        },
    }
    write_json(output / "report.json", report)
    return report


def validate_posters(result: fx.RunResult) -> None:
    """Verify the fixture's real codecs, frames and deliberately distinct poster artwork."""
    for name, codec in [("ffv1", "ffv1"), ("native", "vp9")]:
        probe = subprocess.run(
            [
                "ffprobe",
                "-v",
                "error",
                "-count_frames",
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=codec_name,width,height,nb_read_frames",
                "-of",
                "json",
                str(result.outputs[f"{name}_video"].path),
            ],
            check=True,
            capture_output=True,
            text=True,
        )
        streams = json.loads(probe.stdout)["streams"]
        expect(
            streams == [{"codec_name": codec, "width": 64, "height": 48, "nb_read_frames": "4"}],
            f"{name}: synthesized video codec or frame contract changed",
        )
        with Image.open(result.outputs[f"{name}_poster"].path) as poster:
            expect(
                poster.size == (96, 64) and poster.getpixel((0, 0)) == (244, 233, 205),
                f"{name}: the authored cream poster changed",
            )


def validate_media_previews(result: fx.RunResult) -> None:
    """Hold the combined showcase to real images, distinct codecs, posters and GLB clips."""
    image_ports = ["image", "video_poster", "unsupported_poster"]
    expect(
        len({result.outputs[name].digest for name in image_ports}) == 3,
        "the image and two authored posters must remain visibly distinct artifacts",
    )
    for name in image_ports:
        expect(result.outputs[name].kind == "image/png", f"{name}: expected a PNG image")
        with Image.open(result.outputs[name].path) as picture:
            expect(
                picture.size == (320, 180) and picture.getpixel((0, 0)) == (244, 233, 205),
                f"{name}: the original cream-backed image contract changed",
            )
    for name, codec, kind in [
        ("video", "vp9", "video/webm"),
        ("unsupported_video", "ffv1", "video/x-matroska"),
        ("video_with_poster", "vp9", "video/webm"),
        ("unsupported_with_poster", "ffv1", "video/x-matroska"),
    ]:
        original = result.outputs[name]
        expect(original.kind == kind, f"{name}: video media type changed")
        probe = subprocess.run(
            [
                "ffprobe",
                "-v",
                "error",
                "-count_frames",
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=codec_name,width,height,nb_read_frames,r_frame_rate",
                "-of",
                "json",
                str(original.path),
            ],
            check=True,
            capture_output=True,
            text=True,
        )
        expect(
            json.loads(probe.stdout)["streams"]
            == [
                {
                    "codec_name": codec,
                    "width": 320,
                    "height": 180,
                    "r_frame_rate": "12/1",
                    "nb_read_frames": "48",
                }
            ],
            f"{name}: expected four seconds of real {codec} video",
        )
    for name, clips in [("static_model", []), ("animated_model", ["Turn", "Bob"])]:
        original = result.outputs[name]
        data = original.path.read_bytes()
        expect(original.kind == "model/gltf-binary", f"{name}: model media type changed")
        expect(
            data[:4] == b"glTF"
            and int.from_bytes(data[4:8], "little") == 2
            and int.from_bytes(data[8:12], "little") == len(data),
            f"{name}: expected an intact GLB 2 container",
        )
        document = json.loads(data[20 : 20 + int.from_bytes(data[12:16], "little")])
        expect(
            len(document["meshes"]) == 1
            and len(document["materials"]) == 1
            and len(document["images"]) == 1
            and "bufferView" in document["images"][0]
            and all("uri" not in buffer for buffer in document["buffers"]),
            f"{name}: expected textured mesh geometry with embedded resources",
        )
        expect(
            [clip["name"] for clip in document.get("animations", [])] == clips,
            f"{name}: static/animated clip scope changed",
        )
    expect(
        result.outputs["static_model"].digest != result.outputs["animated_model"].digest,
        "static and animated cards must retain their own recorded models",
    )


def validate_nesting(result: fx.RunResult, failure: fx.RunResult) -> None:
    """Imported scopes preserve keyed outputs, alias identity and real descendant failures."""
    expect(list(result.outputs["previews"]) == ["warm", "cool"], "imported workflow keys changed")
    expect(list(result.outputs["accents"]) == ["warm", "cool"], "inline group outputs lost keys")
    expect(
        result.outputs["previews"]["warm"].digest != result.outputs["previews"]["cool"].digest,
        "the two imported instances did not keep distinct image results",
    )
    expect(
        json.loads(result.outputs["same_aliases"].read_bytes())
        == {"same_bytes": True, "same_digest": True},
        "the distinct public aliases did not preserve their shared internal output",
    )
    with Image.open(result.outputs["sheet"].path) as image:
        expect(image.size == (120, 52), "the imported thumbnails did not join at the expected size")
    expect(
        set(failure.failed)
        == {"broken_wrapper.inner.fail#1", "broken_wrapper.inner.blocked#1", "dependent#1"},
        "the imported failure did not block its inner and outer consumers",
    )
    expect(set(failure.steps) == {"seed", "independent"}, "the independent branch did not finish")


def validate_dynamic_failure(result: fx.RunResult, document: dict[str, Any]) -> None:
    """A child absent from the initial plan can fail input resolution without starting."""
    failed = "branch['broken'].fail#1"
    blocked = "branch['broken'].blocked#1"
    expect(set(result.failed) == {failed, blocked}, "the dynamic failure IDs changed")
    started = {event["id"] for event in result.events if event.get("event") == "node_started"}
    expect(failed in started, "the intentional dynamic failure never started")
    expect(blocked not in started, "the blocked dynamic consumer falsely recorded a start")
    nodes = {node["id"]: node for node in document["nodes"]}
    expect(
        nodes[blocked]["uses"] == "./nodes/dynamic_failure.py#blocked",
        "the terminal-only dynamic child lost its node type",
    )
    expect(
        nodes[blocked]["ports"]
        == {"inputs": {"report": "json"}, "outputs": {"report": "json"}, "params": {}},
        "the terminal-only dynamic child lost its declared ports",
    )
    expect(
        nodes[blocked]["bindings"]
        == [
            {
                "source": failed,
                "source_port": "report",
                "target_port": "report",
                "source_kind": "output",
            }
        ],
        "the terminal-only dynamic child lost its exact failed-input binding",
    )


def validate_ports(result: fx.RunResult) -> None:
    """Distinct declared outputs remain distinct even when their file digests are identical."""
    split = result.steps["split"].outputs
    expect(split["color"].digest == split["copy"].digest, "the duplicate-content ports differ")
    expect(split["color"].digest != split["mask"].digest, "the image and alpha mask are identical")
    expect(
        json.loads(result.outputs["same"].read_bytes())
        == {"same_bytes": True, "same_digest": True},
        "the two named inputs did not receive their equal-content outputs",
    )
    expect(
        json.loads(result.outputs["settings"].read_bytes())
        == {
            "width": 161,
            "label": "Size 160 x 120",
            "pixels": 19200,
            "file_width": 160,
            "literal": "A literal setting has no upstream socket",
        },
        "computed output, node-fact, file-fact or literal settings changed",
    )
    expect(
        json.loads(result.steps["keyed"].outputs["keys"].read_bytes()) == ["seed", "warm", "cool"],
        "the keyed output collection lost its keys",
    )
    expect(
        json.loads(result.steps["wildcard"].outputs["keys"].read_bytes()) == ["amber", "teal"],
        "the wildcard image input lost its repeat keys",
    )


def validate_scenarios(
    output: Path,
    documents: dict[str, dict[str, Any]],
    cold: fx.RunResult,
    cached: fx.RunResult,
    alternative: fx.RunResult,
    takes: fx.RunResult,
) -> None:
    """Assert declared scenario behavior in addition to generic browser invariants."""
    # Specific topology and take assertions are kept alongside the source fixture.
    expected = json.loads((output / "expected.json").read_text(encoding="utf-8"))
    for case in expected["views"]:
        document = documents[Path(case["file"]).stem]
        nodes = {node["id"]: node for node in document["nodes"]}
        for identifier, state in case.get("node_states", {}).items():
            expect(
                identifier in nodes and nodes[identifier]["state"] == state,
                f"{case['file']}: {identifier} did not have expected state {state}",
            )
    for port in expected.get("stable_output_ports", []):
        expect(
            cold.outputs[port].digest == cached.outputs[port].digest,
            f"cache reuse changed the {port} artifact",
        )
    sheet = cold.outputs["sheet"].digest
    missing = next(item for item in documents["missing"]["artifacts"] if item["digest"] == sheet)
    expect(not missing["available"] and missing["url"] is None, "missing image was still served")
    expect(
        len([path for path in cold.steps if path.startswith("matrix[")]) == 6,
        "the 2 by 3 matrix did not execute all six combinations",
    )
    expect(set(cold.outputs["badges"]) == {"sun", "leaf", "stone"}, "badge keys changed")
    expect(set(cold.outputs["dynamic"]) == {"amber", "fern", "slate"}, "dynamic keys changed")
    expect(set(cold.outputs["collection"]) == {"seed", "warm", "cool"}, "collection keys changed")
    expect(len(cold.outputs["images"]) == 3, "the output image list changed")
    expect(
        len({cold.steps[path].outputs["image"].digest for path in ["seed", "warm", "cool"]}) == 3,
        "the two image branches did not produce distinct results",
    )
    with Image.open(cold.outputs["sheet"].path) as image:
        expect(image.size == (512, 136), "the join did not assemble its three images")
    with wave.open(str(cold.outputs["audio"].path), "rb") as audio:
        expect(
            (audio.getnchannels(), audio.getsampwidth(), audio.getframerate(), audio.getnframes())
            == (1, 2, 8000, 1200),
            "the synthesized audio contract changed",
        )
    expect(
        alternative.outputs["chosen"].digest == alternative.steps["skipped"].outputs["image"].digest
        and alternative.outputs["chosen"].digest != cold.outputs["chosen"].digest,
        "the reversed condition did not select its alternative image",
    )
    reviewed = [
        event
        for event in takes.events
        if event.get("event") == "node_finished" and event.get("path") == "review"
    ]
    expect(
        [(event["id"], event["facts"]["verdict"]) for event in reviewed]
        == [("review#1", "reject"), ("review#2", "accept")],
        "the local judge did not reject take one and accept take two",
    )
    rendered = {
        event["id"]: event["outputs"]["image"]["file"]["digest"]
        for event in takes.events
        if event.get("event") == "node_finished" and event.get("path") == "render"
    }
    expect(
        takes.outputs["image"].digest == rendered["render#2"] != rendered["render#1"],
        "downstream did not receive the second, accepted take",
    )
    causes = next(
        event.get("skip_reasons", {})
        for event in reversed(takes.events)
        if event.get("event") == "scopes_updated"
    )
    accepted = {"code": "earlier_take_accepted", "sources": ["render#2"]}
    expect(
        causes.get("render#3") == accepted and causes.get("review#3") == accepted,
        "unused takes did not record their accepted predecessor",
    )
    for result, skipped in [(cold, "skipped#1"), (alternative, "selected#1")]:
        causes = next(
            event.get("skip_reasons", {})
            for event in reversed(result.events)
            if event.get("event") == "scopes_updated"
        )
        expect(
            causes.get(skipped) == {"code": "condition_false", "sources": ["metrics#1"]},
            "the runtime-false branch did not record its causal condition read",
        )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument(
        "--output", type=Path, help="keep generated evidence in a new empty directory"
    )
    parser.add_argument(
        "--case", choices=["media-previews"], help="check only the combined media preview showcase"
    )
    args = parser.parse_args()
    offline()
    generate_selected = generate_media_previews if args.case == "media-previews" else generate
    try:
        if args.output is not None:
            destination = prepare_output(args.output)
            report = generate_selected(destination)
            print(f"check_viewer_fixtures: passed; evidence at {destination}")
        else:
            with tempfile.TemporaryDirectory(prefix="fx-viewer-fixtures-") as temporary:
                report = generate_selected(Path(temporary))
            print("check_viewer_fixtures: passed; temporary evidence removed")
        print(f"{len(report['views'])} real run views checked, provider calls 0, recorded spend $0")
        return 0
    except (OSError, ValueError, KeyError, fx.FxError, subprocess.SubprocessError) as error:
        print(f"check_viewer_fixtures: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
