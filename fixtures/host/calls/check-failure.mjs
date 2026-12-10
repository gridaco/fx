// A reported charge is provider evidence. Booking the allowance after a lost
// adapter reply only records the engine's accounting.
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { adapter, Fx } from "@grida/fx";

export async function checkRequestFailures() {
  for (const [kind, reported] of [
    ["request", true], ["request", false], ["job", true], ["job", false],
  ]) {
    const status = reported ? "failed" : "uncertain";
    const dispatch = reported ? "dispatched" : "unknown";
    const chargedUsd = reported ? 0.01 : 0.04;
    const directory = mkdtempSync(join(process.cwd(), "sdk-call-failure-"));
    const host = { directory, authority: "acme-fixture", env: { GRIDA_FX_NETWORK: "off" } };
    const route = kind === "request" ? {
      capability: "image.generate", route: "image-a@acme", price: { usd: 0.04 },
    } : {
      capability: "video.generate", route: "motion-a@acme", price: { usd: 0.04 },
      features: ["text_to_video"],
    };
    const request = {
      capability: route.capability, route: route.route, inputs: { prompt: "A paper lantern" },
    };
    const requestId = "00000000000000000000000000000001";
    const approval = { requestId, maxUsd: 0.04 };
    let sends = 0;
    const failureOutcome = () => {
      sends++;
      if (!reported && kind === "request") throw new Error("fixture lost the send reply");
      return {
        outcome: "failed", reason: "fixture provider failed the request", retryable: false,
        ...(reported ? { costUsd: 0.01 } : {}),
      };
    };
    const responder = kind === "request" ? adapter({
      version: 1,
      requests: ["image.generate"],
      send: failureOutcome,
    }) : adapter({
      version: 1,
      jobs: ["video.generate"],
      submit: failureOutcome,
      collect: () => { throw new Error("the fixture never supplies a handle"); },
    });
    const fx = new Fx({ host: { ...host, bindings: [{ route, adapter: responder }] } });
    const started = await fx.calls.start(request, approval);
    const events = readFileSync(join(started.run, "events.jsonl"), "utf8")
      .trim().split("\n").map((line) => JSON.parse(line));
    const failure = events.find(({ event }) => event === "call_attempt_failed");
    assert.equal(failure?.outcome, "failed");
    assert.equal(failure?.retryable, false);
    const settlements = events.filter(({ event }) => event === "budget_settled");
    assert.equal(settlements.length, 1);
    assert.equal(settlements[0].reported, reported);
    assert.equal(settlements[0].charged_usd, chargedUsd);
    if (kind === "job") {
      const retained = JSON.parse(readFileSync(join(directory, ".fx", "cache", "jobs", `${failure.call}.json`), "utf8"));
      assert.equal(retained.state, "settled");
      assert.equal(retained.handle, null);
    }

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
    console.log(`SDK ${kind === "job" ? "video submission" : "request"} outcome → ${status} · ${dispatch} · booked USD ${chargedUsd}`);
  }
}
