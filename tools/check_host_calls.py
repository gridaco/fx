"""Exercise direct calls using an installed grida launcher and its installed Node SDK.

    python tools/check_host_calls.py /path/to/node_modules/.bin/grida

`check_host.py` invokes this check with the launcher and packages it installed.
The fixture's adapters run entirely offline. `GRIDA_FX_PYTHON` selects a Python
with Pillow, as installed by the FX Python SDK.
"""

from __future__ import annotations

import argparse
import json
import os
import shlex
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from check_host import ROOT, environment

FIXTURE = ROOT / "fixtures" / "host" / "calls"
VIDEO = ("video.generate", "--prompt", "A turning lantern", "--duration", "1.001")
GIF = ("image.generate", "--prompt", "A blinking lantern", "--output-format", "gif")
VIDEO_ROUTE = "motion-b@acme-jobs"
GIF_ROUTE = "image-a@acme"


def prepare(directory: Path, python: str) -> None:
    shutil.copytree(FIXTURE, directory, dirs_exist_ok=True)
    shutil.copyfile(ROOT / "spec/vectors/facts/mp4/h264_2997.mp4", directory / "source.mp4")
    subprocess.run([python, str(FIXTURE / "media.py"), "make", str(directory)], check=True)


def provider_trace(directory: Path) -> list[dict]:
    path = directory / "provider.jsonl"
    return [json.loads(line) for line in path.read_text().splitlines()] if path.is_file() else []


def cli_check(command: list[str], directory: Path, env: dict[str, str], python: str) -> None:
    def project(name: str) -> Path:
        return shutil.copytree(directory, directory.parent / name)

    def call(cwd: Path, args: tuple[str, ...], *, ok: bool = True) -> dict:
        argv = [*command, "call", "--json", *args]
        done = subprocess.run(argv, cwd=cwd, env=env, capture_output=True, text=True, timeout=60)
        assert (done.returncode == 0) is ok, f"{shlex.join(argv)}\n{done.stdout}{done.stderr}"
        result = json.loads(done.stdout)
        assert result["kind"] == "fx-call-result-v1", result
        return result

    for args, route, extension, low, high in (
        (VIDEO, VIDEO_ROUTE, "mp4", 0.2, 0.4),
        (GIF, GIF_ROUTE, "gif", 0.02, 0.04),
    ):
        # The ordinary CLI project default is used without any preliminary plan.
        direct = project(f"cli-{extension}")
        output = f"lantern.{extension}"
        result = call(direct, (*args, "--out", output, "--live"))
        assert (result["status"], result["route"], result["cache"]) == ("ok", route, "miss"), result
        assert result["ceiling_usd"] == 1, result
        before = provider_trace(direct)
        methods = [item["method"] for item in before]
        assert methods == (["submit", "collect"] if extension == "mp4" else ["send"]), before
        assert all(item["route"] == route and item["attempt"] == 1 for item in before), before
        expected = (directory / f"source.{extension}").read_bytes()
        assert (direct / output).read_bytes() == expected
        assert (direct / result["artifact"]).read_bytes() == expected
        if extension == "mp4":
            assert result["data"]["facts"] == {
                "width": 64,
                "height": 48,
                "duration_seconds": 1.001,
                "fps": 29.97003,
            }, result
        else:
            subprocess.run(
                [python, str(FIXTURE / "media.py"), "check", str(direct / output)], check=True
            )

        # Cache-only offline replay can deliver again; --fresh is a new paid attempt.
        replay = call(direct, (*args, "--out", f"replay.{extension}"))
        assert replay["cache"] in ("step", "call") and replay["charged_usd"] == 0, replay
        assert (direct / f"replay.{extension}").read_bytes() == expected
        assert provider_trace(direct) == before
        fresh = call(direct, (*args, "--out", f"fresh.{extension}", "--fresh", "--live"))
        assert fresh["status"] == "ok" and fresh["cache"] == "miss", fresh
        assert (direct / f"fresh.{extension}").read_bytes() == expected
        assert provider_trace(direct) == before * 2

        estimate = project(f"cli-estimate-{extension}")
        planned = call(estimate, (*args, "--route", route, "--dry-run"))
        assert (planned["status"], planned["route"], planned["run"]) == ("planned", route, None), (
            planned
        )
        forecast = planned["forecast"]
        assert (forecast["low_usd"], forecast["high_usd"]) == (low, high), planned
        assert not (estimate / "runs").exists() and not (estimate / ".fx").exists()
        assert not provider_trace(estimate)
        routes_file = estimate / "routes.json"
        routes = json.loads(routes_file.read_text())
        selected = next(item for item in routes["routes"] if item["route"] == route)
        selected["price"] = {"usd": 0.75}
        routes_file.write_text(json.dumps(routes))
        refused = call(estimate, (*args, "--max-usd", str(high), "--live"), ok=False)
        assert refused["status"] in ("failed", "refused"), refused
        assert not provider_trace(estimate)

    unsupported = project("cli-unsupported")
    failed = call(unsupported, (*GIF, "--route", "image-b@acme", "--live"), ok=False)
    assert "gif_output" in failed["error"]["message"], failed
    call(unsupported, (*VIDEO, "--background", "transparent", "--live"), ok=False)
    assert not provider_trace(unsupported)

    png = project("cli-png")
    result = call(
        png, ("image.generate", "--prompt", "A lantern", "--out", "lantern.png", "--live")
    )
    assert result["status"] == "ok", result
    assert (png / "lantern.png").read_bytes() == (directory / "source.png").read_bytes()

    before = provider_trace(png)
    result = call(
        png,
        (
            "image.generate",
            "--prompt",
            "A lantern",
            "--export-format",
            "webp",
            "--out",
            "lantern.webp",
        ),
    )
    assert result["status"] == "ok" and result["media_kind"] == "image/webp", result
    assert result["charged_usd"] == 0 and provider_trace(png) == before
    assert (png / "lantern.webp").read_bytes()[8:12] == b"WEBP"

    # Exact pixel dimensions use the ordinary GG route and its installed forecast.
    # Use a fresh directory with no provider declaration or credential.
    gg = directory.parent / "estimate-gg"
    gg.mkdir(mode=0o700)
    result = call(
        gg,
        (
            "video.generate",
            "--route",
            "alibaba/wan-3.0@gg",
            "--prompt",
            "A paper lantern",
            "--duration",
            "5",
            "--resolution",
            "1280x720",
            "--dry-run",
        ),
    )
    assert result["status"] == "planned" and result["run"] is None, result
    forecast = result["forecast"]
    assert (forecast["low_usd"], forecast["high_usd"]) == (0.25, 1), forecast
    subprocess.run(
        ["node", str(directory / "check-estimate.mjs"), json.dumps(forecast)],
        cwd=gg,
        env=env,
        check=True,
        timeout=60,
    )
    assert not (gg / "runs").exists() and not (gg / ".fx").exists()
    print(
        "check_host_calls: installed CLI video, GIF and PNG, estimates, ceiling, cache and fresh",
        flush=True,
    )


def check(grida: Path, env: dict[str, str]) -> None:
    # The fixture runs below this prefix so that both its project adapters and its
    # SDK client resolve the installed SDK using ordinary Node resolution.
    python = env.get("GRIDA_FX_PYTHON", sys.executable)
    if os.sep in python:
        python = os.path.abspath(python)
    env = {**env, "GRIDA_FX_PYTHON": python}
    with tempfile.TemporaryDirectory(prefix="fx-host-calls-", dir=grida.parents[2]) as folder:
        directory = Path(folder) / "fixture"
        prepare(directory, python)
        cli_check([str(grida), "fx"], directory, env, python)
        subprocess.run(
            ["node", str(directory / "check.mjs"), python, str(grida)],
            cwd=directory,
            env=env,
            check=True,
            timeout=120,
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("grida", type=Path, help="the installed node_modules/.bin/grida launcher")
    args = parser.parse_args()
    check(args.grida.absolute(), environment())
