"""Managed fal queue adapter for SVG generation and raster layer decomposition."""

import asyncio
import base64
import math
import re
from email.utils import parsedate_to_datetime
from time import monotonic, time
from urllib.parse import urlsplit

from grida.fx import (
    Accepted,
    AdapterCall,
    AdapterFile,
    Answered,
    Ended,
    Failed,
    FetchError,
    NotReceived,
    Output,
    Refused,
    Uncertain,
    Unreachable,
    adapter,
)

PNG = "image/png"
SVG = "image/svg+xml"
IMAGE_KINDS = {PNG, "image/jpeg", "image/webp"}
DECOMPOSITION_KINDS = IMAGE_KINDS | {"image/gif"}
MAX_INPUT_BYTES = 16 * 1024 * 1024
MAX_RESULT_BYTES = 64 * 1024 * 1024
MAX_JSON_BYTES = 1024 * 1024
MAX_PROMPT_CHARS = 50_000
REQUEST_ID = re.compile(r"[A-Za-z0-9_-]{1,96}\Z")
MODEL = re.compile(r"[a-z0-9_-]+/[a-z0-9][a-z0-9_.-]*/(svg-layering|layer-decomposition)\Z")


def _picture(file, kinds=IMAGE_KINDS):
    if not isinstance(file, AdapterFile) or file.kind not in kinds or file.size == 0:
        raise ValueError("fal requires a non-empty image in a supported input format")
    if file.size > MAX_INPUT_BYTES:
        raise ValueError("an input exceeds the fal adapter's byte limit")
    data = base64.b64encode(file.read_bytes()).decode("ascii")
    return f"data:{file.kind};base64,{data}"


def _payload(call):
    request = call.request
    options = {}
    for source in (call.route.contract, request):
        by_provider = source.get("provider_options")
        if by_provider is None:
            continue
        if not isinstance(by_provider, dict):
            raise ValueError("provider_options must be an object")
        selected = by_provider.get(call.route.provider)
        if selected is None:
            continue
        if not isinstance(selected, dict):
            raise ValueError("fal provider options must be an object")
        options.update(selected)
    if {
        "prompt",
        "image_url",
        "image_urls",
        "output_format",
        "sync_mode",
    } & options.keys():
        raise ValueError("fal provider options contain an adapter-controlled field")
    if not MODEL.fullmatch(call.route.model):
        raise ValueError("the fal route must name a supported queue endpoint")
    if call.capability == "image.generate" and call.route.model.endswith("/svg-layering"):
        if request.get("output_format") != "svg":
            raise ValueError("this fal endpoint requires output_format: svg")
        prompt = request.get("prompt")
        if (
            not isinstance(prompt, str)
            or not 3 <= len(prompt) <= MAX_PROMPT_CHARS
            or not prompt.strip()
        ):
            raise ValueError("fal SVG generation needs a prompt of 3 to 50,000 characters")
        options["prompt"] = prompt
        references = request.get("references") or []
        if any(not isinstance(file, AdapterFile) for file in references):
            raise ValueError("fal references must be files")
        if len(references) > 14 or sum(file.size for file in references) > MAX_INPUT_BYTES:
            raise ValueError("fal SVG references exceed the adapter's input limits")
        if references:
            options["image_urls"] = [_picture(file) for file in references]
    elif call.capability == "image.decompose" and call.route.model.endswith("/layer-decomposition"):
        prompt = request.get("prompt")
        if prompt is not None:
            if not isinstance(prompt, str) or len(prompt) > MAX_PROMPT_CHARS:
                raise ValueError("fal decomposition prompts can have at most 50,000 characters")
            options["prompt"] = prompt
        options["image_url"] = _picture(request.get("image"), DECOMPOSITION_KINDS)
    else:
        raise ValueError("the fal endpoint cannot serve this capability")
    return options


def _queue_path(call, request_id, result_url):
    if not isinstance(request_id, str) or not REQUEST_ID.fullmatch(request_id):
        raise ValueError("invalid fal request ID")
    if not isinstance(result_url, str):
        raise TypeError("missing fal result URL")
    endpoint = call.route.model
    if not MODEL.fullmatch(endpoint):
        raise ValueError("the fal route must name a supported queue endpoint")
    base = call.base_url.rstrip("/")
    prefix = endpoint.rsplit("/", 1)[0]
    # The queue guide uses owner/app paths, and endpoint OpenAPI also lists qualified paths.
    for path in (
        f"{prefix}/requests/{request_id}",
        f"{endpoint}/requests/{request_id}",
    ):
        if result_url == f"{base}/{path}":
            return path
    raise ValueError("unexpected fal result URL")


def _retry_after(headers):
    headers = dict(headers)
    for name, scale in (("retry-after-ms", 1000), ("retry-after", 1)):
        value = headers.get(name, "").strip()
        if re.fullmatch(r"[0-9]+(?:\.[0-9]+)?", value):
            delay = float(value) / scale
            if math.isfinite(delay):
                return delay
    try:
        when = parsedate_to_datetime(headers.get("retry-after", ""))
        if when.tzinfo is not None:
            return max(0, when.timestamp() - time())
    except (ValueError, OverflowError, OSError):
        pass
    return None


async def submit(call: AdapterCall):
    try:
        payload = _payload(call)
    except (ValueError, OSError) as error:
        reason = str(error) if isinstance(error, ValueError) else "a fal input could not be read"
        return Refused(reason)
    base = call.base_url.rstrip("/")
    try:
        response = await call.fetch(
            f"{base}/{call.route.model}",
            method="POST",
            headers={"X-Fal-No-Retry": "1"},
            json=payload,
            credential=True,
            timeout_s=45,
            max_response_bytes=MAX_JSON_BYTES,
        )
    except FetchError as error:
        if error.phase == "refused":
            return Refused("the engine refused the fal submission")
        if error.phase == "not_sent":
            return NotReceived("the fal submission did not reach the queue")
        return Uncertain("the fal queue may have accepted the submission")
    if response.status in (408, 429):
        return NotReceived(
            f"fal declined the submission (HTTP {response.status})",
            retry_after_s=_retry_after(response.headers),
        )
    if 400 <= response.status < 500:
        return Failed(f"fal rejected the submission (HTTP {response.status})", retryable=False)
    if not 200 <= response.status < 300:
        return Uncertain(f"fal did not confirm submission (HTTP {response.status})")
    try:
        body = response.json()
        request_id = body["request_id"]
        path = _queue_path(call, request_id, body.get("response_url"))
        if body.get("status_url") != f"{base}/{path}/status":
            raise ValueError("unexpected fal status URL")
    except (ValueError, KeyError, TypeError):
        return Uncertain("fal did not return a usable queue handle")
    return Accepted({"request_id": request_id, "result_path": path})


async def _read(call, url, timeout_s=45):
    try:
        response = await call.fetch(
            url, credential=True, timeout_s=timeout_s, max_response_bytes=MAX_JSON_BYTES
        )
    except FetchError as error:
        if error.phase == "refused":
            raise
        return None
    if response.status in (408, 429) or response.status >= 500:
        return None
    if not 200 <= response.status < 300:
        raise ValueError("fal queue record is unavailable")
    try:
        body = response.json()
    except ValueError:
        return None
    return body if isinstance(body, dict) else None


async def _files(call, result):
    if call.capability == "image.generate":
        artifacts = [
            (name, result[field], kind)
            for name, field, kind in (
                ("image", "svg", SVG),
                ("preview", "preview_image", PNG),
            )
            if result.get(field) is not None
        ]
        data = None
    else:
        layers = result.get("layers")
        if not isinstance(layers, list) or not 3 <= len(layers) <= 6:
            raise ValueError("fal returned an invalid layer list")
        artifacts = [(f"layer_{index}", file, PNG) for index, file in enumerate(layers)]
        data = {"layers": [name for name, _, _ in artifacts]}
    if not artifacts:
        raise ValueError("fal returned no usable artifacts")
    remaining = MAX_RESULT_BYTES
    files = {}
    for name, artifact, kind in artifacts:
        url = artifact.get("url") if isinstance(artifact, dict) else None
        if not isinstance(url, str) or urlsplit(url).scheme != "https" or remaining <= 0:
            raise ValueError("fal returned an invalid artifact reference")
        response = await call.fetch(
            url,
            lane="download",
            timeout_s=45,
            max_response_bytes=remaining,
        )
        if not 200 <= response.status < 300:
            raise ValueError("fal's artifact is unavailable")
        remaining -= len(response.body)
        files[name] = Output(data=response.body, kind=kind)
    return files, data


async def collect(call: AdapterCall):
    base = call.base_url.rstrip("/")
    handle = call.handle or {}
    try:
        path = _queue_path(call, handle.get("request_id"), f"{base}/{handle.get('result_path')}")
        deadline = monotonic() + 600
        while (remaining := deadline - monotonic()) > 0:
            status = await _read(call, f"{base}/{path}/status", min(remaining, 45))
            if status is not None:
                if status.get("request_id", handle["request_id"]) != handle["request_id"]:
                    return Unreachable("fal answered about a different queue request")
                if status.get("error") or status.get("error_type"):
                    return Ended("fal reported that the job failed")
                if status.get("status") == "COMPLETED":
                    break
                if status.get("status") not in ("IN_QUEUE", "IN_PROGRESS"):
                    return Unreachable("fal returned an unrecognized queue status")
            await asyncio.sleep(min(2, max(0, deadline - monotonic())))
        else:
            return Unreachable("fal did not complete the queued job before the deadline")
        result = await _read(call, f"{base}/{path}")
        if result is None:
            return Unreachable("fal's queued result could not be collected")
        usage = result.get("usage")
        cost = usage.get("cost") if isinstance(usage, dict) else None
        try:
            cost = float(cost) if type(cost) in (int, float) else None
        except OverflowError:
            cost = None
        if cost is not None and (not math.isfinite(cost) or cost < 0):
            cost = None
        payload = result.get("data")
        files, data = await _files(call, payload if isinstance(payload, dict) else result)
        return Answered(files=files, data=data, cost_usd=cost)
    except (FetchError, TypeError, ValueError):
        return Unreachable("fal's queued result could not be collected")


fal_media = adapter(
    jobs=["image.generate", "image.decompose"],
    submit=submit,
    collect=collect,
    version=1,
)
