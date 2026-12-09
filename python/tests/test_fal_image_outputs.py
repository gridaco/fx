"""Replay the documented fal queue exchanges through the managed adapter API."""

import asyncio
import base64
import hashlib
import json
import runpy
from pathlib import Path

from grida.fx import (
    Accepted,
    AdapterCall,
    Answered,
    Failed,
    NotReceived,
    Refused,
    Uncertain,
    Unreachable,
)
from grida.fx._adapter import COLLECT, SUBMIT

ADAPTER = runpy.run_path(
    str(Path(__file__).resolve().parents[2] / "fixtures/image-outputs/fal_adapter.py")
)
BASE = "https://queue.acme.test"
MODEL = "acme/art"
RESULT = f"{BASE}/{MODEL}/requests/req-7"


def _response(body, status=200):
    if isinstance(body, dict):
        body = json.dumps(body).encode()
    return {"status": status, "headers": [], "base64": base64.b64encode(body).decode()}


def _call(operation, method, fetch, *, source=None, source_kind="image/png", handle=None):
    mode = "svg-layering" if operation == "image.generate" else "layer-decomposition"
    model = f"{MODEL}/{mode}"
    params = {
        "call_id": "wire-test",
        "adapter": {"path": "adapter.py", "attribute": "fal_media"},
        "capability": operation,
        "route": {"id": f"{model}@acme", "model": model, "provider": "acme", "contract": {}},
        "request": {"prompt": "A simple study", "output_format": "svg"},
        "files": {},
        "base_url": BASE,
        "take": [1],
        "key": "wire-test",
        "attempt": 1,
    }
    if source is not None:
        digest = hashlib.sha256(source.read_bytes()).hexdigest()
        params["request"] = {"image": {"file": digest}}
        params["files"][digest] = {
            "digest": digest,
            "kind": source_kind,
            "size": source.stat().st_size,
            "path": str(source),
        }
    if handle is not None:
        params["handle"] = handle
    return AdapterCall(params, method, fetch=fetch)


def test_svg_queue_handle_and_artifacts():
    requests = []
    svg = b'<svg xmlns="http://www.w3.org/2000/svg"/>'
    png_preview = b"synthetic preview bytes"
    replies = iter(
        [
            _response(
                {"request_id": "req-7", "status_url": f"{RESULT}/status", "response_url": RESULT}
            ),
            _response({"status": "COMPLETED", "request_id": "req-7"}),
            _response(
                {
                    "svg": {"url": "https://cdn.acme.test/graphic.svg"},
                    "preview_image": {"url": "https://cdn.acme.test/preview.png"},
                    "usage": {"cost": 0.035},
                }
            ),
            _response(svg),
            _response(png_preview),
        ]
    )

    async def fetch(params):
        requests.append(params)
        return next(replies)

    job = asyncio.run(ADAPTER["submit"](_call("image.generate", SUBMIT, fetch)))
    assert isinstance(job, Accepted)
    assert job.handle == {"request_id": "req-7", "result_path": "acme/art/requests/req-7"}
    result = asyncio.run(
        ADAPTER["collect"](_call("image.generate", COLLECT, fetch, handle=job.handle))
    )
    assert isinstance(result, Answered)
    assert result.files["image"].data == svg
    assert result.files["preview"].data == png_preview
    assert result.cost_usd == 0.035
    assert [request["method"] for request in requests] == ["POST", "GET", "GET", "GET", "GET"]
    assert requests[0]["url"] == f"{BASE}/{MODEL}/svg-layering"
    assert requests[0]["headers"] == [["x-fal-no-retry", "1"]]
    assert requests[0]["body"]["json"] == {"prompt": "A simple study"}
    assert all(request["credential"] for request in requests[:3])
    assert all(
        request["lane"] == "download" and not request.get("credential") for request in requests[3:]
    )


def test_decomposition_preserves_the_provider_order(tmp_path):
    source = tmp_path / "scene.gif"
    source.write_bytes(b"synthetic input bytes")
    requests = []
    artifacts = ["base", "middle", "front"]
    replies = iter(
        [
            _response(
                {"request_id": "req-7", "status_url": f"{RESULT}/status", "response_url": RESULT}
            ),
            _response({"status": "COMPLETED"}),
            _response(
                {"layers": [{"url": f"https://cdn.acme.test/{name}.png"} for name in artifacts]}
            ),
            *[_response(name.encode()) for name in artifacts],
        ]
    )

    async def fetch(params):
        requests.append(params)
        return next(replies)

    call = _call("image.decompose", SUBMIT, fetch, source=source, source_kind="image/gif")
    call.request["provider_options"] = {"acme": None}
    job = asyncio.run(ADAPTER["submit"](call))
    assert isinstance(job, Accepted)
    result = asyncio.run(
        ADAPTER["collect"](
            _call(
                "image.decompose",
                COLLECT,
                fetch,
                source=source,
                source_kind="image/gif",
                handle=job.handle,
            )
        )
    )
    assert isinstance(result, Answered)
    assert requests[0]["body"]["json"] == {
        "image_url": "data:image/gif;base64," + base64.b64encode(source.read_bytes()).decode()
    }
    names = result.data["layers"]
    assert names == ["layer_0", "layer_1", "layer_2"]
    assert [result.files[name].data for name in names] == [name.encode() for name in artifacts]


def test_queue_refuses_to_persist_unexpected_result_url():
    async def fetch(_params):
        return _response(
            {
                "request_id": "req-7",
                "response_url": "https://other.acme.test/result",
                "status_url": f"{RESULT}/status",
            }
        )

    assert isinstance(
        asyncio.run(ADAPTER["submit"](_call("image.generate", SUBMIT, fetch))), Uncertain
    )

    async def no_fetch(_params):
        raise AssertionError("invalid stored paths must be refused before an exchange")

    handle = {"request_id": "req-7", "result_path": "other/result"}
    assert isinstance(
        asyncio.run(ADAPTER["collect"](_call("image.generate", COLLECT, no_fetch, handle=handle))),
        Unreachable,
    )


def test_submit_reports_rejection_and_rate_limit():
    async def rejected(_params):
        return _response({}, status=422)

    async def limited(_params):
        return {
            **_response({}, status=429),
            "headers": [["retry-after", "3"], ["retry-after-ms", "2500"]],
        }

    refused = asyncio.run(ADAPTER["submit"](_call("image.generate", SUBMIT, rejected)))
    assert isinstance(refused, Failed)
    assert refused.cost_usd is None and refused.retryable is False
    deferred = asyncio.run(ADAPTER["submit"](_call("image.generate", SUBMIT, limited)))
    assert isinstance(deferred, NotReceived) and deferred.retry_after_s == 2.5


def test_submit_refuses_a_short_prompt_before_fetching():
    async def no_fetch(_params):
        raise AssertionError("a schema-invalid prompt must be refused before an exchange")

    call = _call("image.generate", SUBMIT, no_fetch)
    call.request["prompt"] = "Hi"
    assert isinstance(asyncio.run(ADAPTER["submit"](call)), Refused)


def test_collect_survives_a_transient_status_failure(monkeypatch):
    async def skip_sleep(_seconds):
        pass

    monkeypatch.setattr(asyncio, "sleep", skip_sleep)
    requests = []
    qualified_path = f"{MODEL}/svg-layering/requests/req-7"
    replies = iter(
        [
            _response({}, status=503),
            _response(b"malformed status"),
            _response({"status": "COMPLETED", "request_id": "req-7"}),
            _response(
                {
                    "preview_image": {"url": "https://cdn.acme.test/preview.png"},
                    "usage": {"cost": "0.035"},
                }
            ),
            _response(b"synthetic preview bytes"),
        ]
    )

    async def fetch(params):
        requests.append(params)
        return next(replies)

    handle = {"request_id": "req-7", "result_path": qualified_path}
    result = asyncio.run(ADAPTER["collect"](_call("image.generate", COLLECT, fetch, handle=handle)))
    assert isinstance(result, Answered)
    assert list(result.files) == ["preview"]
    assert result.cost_usd is None
    assert [request["url"] for request in requests[:3]] == [f"{BASE}/{qualified_path}/status"] * 3
