import assert from "node:assert/strict";
import { Fx } from "@grida/fx";

const capability = "video.generate";
const route = "alibaba/wan-3.0@gg";
const fx = new Fx({ host: {
  directory: process.cwd(),
  authority: "acme-fixture",
  bindings: [{ capability, route }],
  env: { GRIDA_FX_NETWORK: "off" },
} });

const inputs = { prompt: "A paper lantern", duration: 5, resolution: "1280x720" };
const estimate = await fx.calls.estimate({ capability, route, inputs });
assert.equal(estimate.status, "estimated", JSON.stringify(estimate));
assert.equal(estimate.route, route);
const forecast = estimate.forecast;
const cli = JSON.parse(process.argv[2]);
assert.deepEqual(
  [forecast.lowUsd, forecast.highUsd, forecast.unpricedCalls],
  [cli.low_usd, cli.high_usd, cli.unpriced_calls],
);

const invalid = await fx.calls.estimate({
  capability, route, inputs: { ...inputs, resolution: "1280x-720" },
});
assert.equal(invalid.status, "refused", JSON.stringify(invalid));
assert.equal(invalid.error.code, "invalid_input");
console.log(`GG 1280x720 forecast → CLI planned · SDK estimated · USD ${forecast.lowUsd}–${forecast.highUsd}`);
