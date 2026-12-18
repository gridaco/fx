"""Return fixed UTF-8 text through a local request adapter without making a network request."""

from grida.fx import AdapterCall, Answered, adapter


def send(call: AdapterCall) -> Answered:
    assert call.capability == "text.generate"
    assert call.route.id == "text-a@acme"
    assert call.request == {
        "prompt": "Write one sentence about a lantern.",
        "system": "Use plain text.",
    }
    return Answered(
        files={"text": "  Café lights reflected in the lantern.\n".encode()}, cost_usd=0
    )


acme = adapter(requests=["text.generate"], send=send)
