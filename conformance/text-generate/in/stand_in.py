"""Check the exact requests and return the same UTF-8 text through both entry points."""

from grida.fx import Answer, StandInCall

TEXT = "The lantern glowed beside the café.\n".encode()


def answer(call: StandInCall) -> Answer:
    assert call.capability == "text.generate"
    assert call.route.id == "text-a@acme"
    assert call.request == {
        "prompt": "Write one sentence about a lantern.",
        "system": "Use plain text.",
    }
    return Answer(files={"text": TEXT})


def answer_literal(call: StandInCall) -> Answer:
    assert call.capability == "text.generate"
    assert call.route.id == "text-a@acme"
    assert call.request == {
        "prompt": "Discuss ${{ inputs.prompt }}.",
        "system": "Keep ${{ inputs.system }} literal.",
    }
    return Answer(files={"text": TEXT})
