// A reported charge is provider evidence. Booking the allowance after a lost
// adapter reply only records the engine's accounting.
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { adapter, Fx } from "@grida/fx";

export async function checkRequestFailures() {
  for (const [status, dispatch, chargedUsd] of [
    ["failed", "dispatched", 0.01],
    ["uncertain", "unknown", 0.04],
  ]) {
    const directory = mkdtempSync(join(process.cwd(), "sdk-request-failure-"));
    const host = { directory, authority: "acme-fixture", env: { GRIDA_FX_NETWORK: "off" } };
    const route = {
      capability: "image.generate", route: "image-a@acme", price: { usd: 0.04 },
    };
    const request = {
      capability: route.capability, route: route.route, inputs: { prompt: "A paper lantern" },
    };
    const requestId = "00000000000000000000000000000001";
    const approval = { requestId, maxUsd: 0.04 };
    let sends = 0;
    const pictures = adapter({
      version: 1,
      requests: ["image.generate"],
      send: () => {
        sends++;
        if (status === "uncertain") throw new Error("fixture lost the send reply");
        return { outcome: "failed", reason: "fixture provider failed the request", costUsd: 0.01, retryable: false };
      },
    });
    const fx = new Fx({ host: { ...host, bindings: [{ route, adapter: pictures }] } });
    const started = await fx.calls.start(request, approval);
    const events = readFileSync(join(started.run, "events.jsonl"), "utf8")
      .trim().split("\n").map((line) => JSON.parse(line));
    const failure = events.find(({ event }) => event === "call_attempt_failed");
    assert.equal(failure?.outcome, "failed");
    assert.equal(failure?.retryable, false);
    const settlements = events.filter(({ event }) => event === "budget_settled");
    assert.equal(settlements.length, 1);
    assert.equal(settlements[0].reported, status === "failed");
    assert.equal(settlements[0].charged_usd, chargedUsd);

    const offline = new Fx({ host });
    const observed = await offline.calls.status(requestId);
    const replayed = await fx.calls.start(request, approval);
    for (const result of [started, observed, replayed]) {
      assert.deepEqual(
        { status: result.status, dispatch: result.dispatch, chargedUsd: result.chargedUsd },
        { status, dispatch, chargedUsd },
      );
      assert.equal(result.error?.code, status === "failed" ? "call_failed" : "generation_unconfirmed");
      assert.equal(result.invocationId, started.invocationId);
      assert.equal(result.outputs, null);
    }
    assert.equal(sends, 1);
    console.log(`SDK request outcome → ${status} · ${dispatch} · booked USD ${chargedUsd}`);
  }
}
