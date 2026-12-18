"""Generate original raster fixtures, or verify both decoded frames of a delivered GIF."""

import sys
from pathlib import Path
from struct import pack

from PIL import Image

SIZE = (160, 120)
COLORS = [(224, 49, 56), (38, 104, 208)]
DELAYS = [70, 130]


def video_facts_mp4(width: int, height: int, seconds: int) -> bytes:
    """Synthesize the MP4 sample-table facts without encoded pixels, as in Rust testing::media."""

    def box(kind: bytes, contents: bytes) -> bytes:
        return pack(">I4s", 8 + len(contents), kind) + contents

    def full(kind: bytes, contents: bytes, flags: int = 0) -> bytes:
        return box(kind, pack(">I", flags) + contents)

    frames = seconds * 24
    avc1 = box(b"avc1", bytes(24) + pack(">HH", width, height) + bytes(46) + b"\0\x18\xff\xff")
    stbl = box(
        b"stbl",
        full(b"stsd", pack(">I", 1) + avc1)
        + full(b"stts", pack(">III", 1, frames, 1))
        + full(b"stsz", pack(">II", 100, frames)),
    )
    mdia = box(
        b"mdia",
        full(b"mdhd", bytes(8) + pack(">II", 24, frames) + bytes(4))
        + full(b"hdlr", bytes(4) + b"vide" + bytes(13))
        + box(b"minf", stbl),
    )
    trak = box(b"trak", full(b"tkhd", bytes(8) + pack(">I", 1) + bytes(68), 3) + mdia)
    mvhd = full(b"mvhd", bytes(8) + pack(">II", 1000, 0) + bytes(80))
    return box(b"ftyp", b"isom\0\0\x02\0isom") + box(b"moov", mvhd + trak)


def make(directory: Path) -> None:
    first, second = [Image.new("RGB", SIZE, color) for color in COLORS]
    first.save(directory / "source.png")
    first.save(
        directory / "source.gif", save_all=True, append_images=[second], duration=DELAYS, loop=0
    )
    (directory / "synthetic-720p.mp4").write_bytes(video_facts_mp4(1280, 720, 3))


def check(path: Path) -> None:
    with Image.open(path) as output:
        assert (output.format, output.size, output.n_frames) == ("GIF", SIZE, 2)
        for index, (color, delay) in enumerate(zip(COLORS, DELAYS, strict=True)):
            output.seek(index)
            assert output.convert("RGB").getpixel((79, 59)) == color
            assert output.info["duration"] == delay


if __name__ == "__main__":
    mode, path = sys.argv[1:]
    {"make": make, "check": check}[mode](Path(path))
