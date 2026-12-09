"""Generate the harness media from synthetic colours and geometry with Pillow."""

from io import BytesIO

from PIL import Image

from grida.fx import Answer, StandInCall

SVG = (
    b'<svg xmlns="http://www.w3.org/2000/svg" width="160" height="120" viewBox="0 0 4 3">'
    b'<g id="kite"><path fill="#2ba7aa" d="M1 1h2v2H1z"/></g></svg>'
)
DIMENSIONS = (160, 120)


def png(pixel, dimensions=DIMENSIONS):
    image = Image.new("RGBA", dimensions, pixel)
    with BytesIO() as out:
        image.save(out, "PNG")
        return out.getvalue()


def gif():
    first = Image.new("RGB", DIMENSIONS, (255, 0, 0))
    second = Image.new("RGB", DIMENSIONS, (0, 0, 255))
    with BytesIO() as out:
        first.save(out, "GIF", save_all=True, append_images=[second], duration=[70, 130], loop=0)
        return out.getvalue()


def answer(call: StandInCall) -> Answer:
    prompt = call.request.get("prompt")
    if call.capability == "image.decompose":
        background = png((0, 0, 255, 255))
        subject = png((255, 0, 0, 128), (2, 2) if prompt == "unaligned" else DIMENSIONS)
        if prompt == "singleton":
            return Answer(files={"back": background}, data={"layers": ["back"]})
        files = {"subject": subject, "back": background}
        ordered = ["back", "subject"]
        if prompt == "three":
            files["front"] = png((0, 255, 0, 255))
            ordered.append("front")
        return Answer(files=files, data={"layers": ordered})

    output_format = call.request.get("output_format", "png")
    preview = png((43, 167, 170, 255))
    if output_format == "svg":
        if prompt == "only preview":
            return Answer(files={"preview": preview})
        if prompt == "with preview":
            return Answer(files={"image": SVG, "preview": preview})
        return Answer(files={"image": SVG})
    return Answer(files={"image": gif() if output_format == "gif" else preview})
