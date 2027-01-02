"""Generate original raster fixtures, or verify both decoded frames of a delivered GIF."""

import sys
from pathlib import Path

from PIL import Image

SIZE = (160, 120)
COLORS = [(224, 49, 56), (38, 104, 208)]
DELAYS = [70, 130]


def make(directory: Path) -> None:
    first, second = [Image.new("RGB", SIZE, color) for color in COLORS]
    first.save(directory / "source.png")
    first.save(directory / "animated.png", save_all=True, append_images=[second])
    first.save(
        directory / "source.gif", save_all=True, append_images=[second], duration=DELAYS, loop=0
    )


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
