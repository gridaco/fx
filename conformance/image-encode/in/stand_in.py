"""Synthesize two pixels with different alpha values using a single stored deflate block."""

import struct
import zlib
from pathlib import Path

from grida.fx import Answer, StandInCall


def chunk(tag: bytes, data: bytes) -> bytes:
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))


def answer(call: StandInCall) -> Answer:
    assert call.capability == "image.generate"
    assert call.request["background"] == "transparent"
    assert not {"export", "quality", "output_format"} & set(call.request)
    with Path("requests.txt").open("a") as log:
        log.write("png\n")
    row = bytes([0, 43, 167, 170, 0, 160, 90, 40, 127])
    block = b"\x78\x01\x01" + struct.pack("<HH", len(row), 65535 - len(row)) + row
    image = (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", 2, 1, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", block + struct.pack(">I", zlib.adler32(row)))
        + chunk(b"IEND", b"")
    )
    return Answer(files={"image": image})
