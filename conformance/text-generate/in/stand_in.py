"""Return deterministic UTF-8 text for the exact request made by the example workflow."""

from grida.fx import Answer, StandInCall


def answer(call: StandInCall) -> Answer:
    assert call.capability == "text.generate"
    assert call.route.id == "text-a@acme"
    assert call.request == {
        "prompt": "Write one sentence about a lantern.",
        "system": "Use plain text.",
    }
    return Answer(files={"text": "The lantern glowed beside the café.\n".encode()})
