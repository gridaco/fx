"""Exercise ordinary attached commands with an installed grida CLI and Node SDK.

    python tools/check_host_session.py /path/to/node_modules/.bin/grida
    python tools/check_host_session.py --engine target/debug/grida-fx --sdk /tmp/grida-fx-0.15.0.tgz

The second form uses an installed SDK/launcher with a local source build through
GRIDA_FX_BIN. It does not need a release-shaped engine package.
GRIDA_FX_NODE selects the Node 24+ application fixture runtime without changing
the Node that runs the installed launcher from PATH.
"""

from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path
from unittest.mock import patch

from check_host import ROOT, environment, install, pack_fixture

FIXTURE = ROOT / "fixtures" / "host" / "session"


def check(grida: Path, env: dict[str, str]) -> None:
    python = env.get("GRIDA_FX_PYTHON", sys.executable)
    if os.sep in python:
        python = os.path.abspath(python)
    node = env.get("GRIDA_FX_NODE") or "node"
    if os.sep in node:
        node = os.path.abspath(node)
        env = {**env, "GRIDA_FX_NODE": node}
    # Resolve the SDK through the installed prefix, including for authored local nodes.
    with tempfile.TemporaryDirectory(prefix="fx-host-session-", dir=grida.parents[2]) as folder:
        fixture = shutil.copytree(FIXTURE, Path(folder) / "fixture")
        shutil.copyfile(ROOT / "spec/vectors/facts/mp4/h264_2997.mp4", fixture / "source.mp4")
        media = ROOT / "fixtures" / "host" / "calls" / "media.py"
        subprocess.run([python, str(media), "make", str(fixture)], check=True)
        subprocess.run(
            [node, str(fixture / "check.mjs"), str(grida)],
            cwd=fixture,
            env={**env, "GRIDA_FX_PYTHON": python},
            check=True,
            timeout=180,
        )


def check_source(engine: Path, sdk: Path, env: dict[str, str]) -> None:
    engine = engine.resolve(strict=True)
    sdk = sdk.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="fx-source-host-") as folder:
        work = Path(folder)
        # The selected debug engine is supplied explicitly. Install only the two local
        # tarballs and keep npm offline while resolving optional platform packages.
        with patch.dict(os.environ, {"npm_config_offline": "true", "npm_config_omit": "optional"}):
            grida = install([sdk, pack_fixture(work / "host")], work / "prefix")
        check(grida, {**env, "GRIDA_FX_BIN": str(engine)})


def main() -> None:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument(
        "grida", nargs="?", type=Path, help="the installed node_modules/.bin/grida launcher"
    )
    parser.add_argument("--engine", type=Path, help="a local grida-fx executable")
    parser.add_argument("--sdk", type=Path, help="a local packed @grida/fx tarball")
    args = parser.parse_args()
    if args.grida is not None and args.engine is None and args.sdk is None:
        check(args.grida.absolute(), environment())
    elif args.grida is None and args.engine is not None and args.sdk is not None:
        check_source(args.engine, args.sdk, environment())
    else:
        parser.error("supply an installed grida launcher or both --engine and --sdk")


if __name__ == "__main__":
    main()
