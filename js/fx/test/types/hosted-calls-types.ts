// Compiled by the SDK typecheck as an application consuming the public exports.
import {
  adapter, Fx, type HostedArtifactReference, type HostedCallCredentials, HostedCalls, type HostedCapabilityRequest,
} from "../../src/index.js";

function expectType<T>(_value: T): void {}

declare const credential: HostedCallCredentials;
expectType<"openai" | "openrouter" | "gg" | "fal">(credential.provider);

export async function makeImage(directory: string, authority: string, signal: AbortSignal) {
  const client = new HostedCalls({
    directory,
    authority,
    adapter: {
      version: 1,
      forecast: { lowUsd: 0.01, highUsd: 0.02 },
      check: () => Promise.resolve(true),
      send: (call) => {
        expectType<string>(call.request.prompt);
        expectType<AbortSignal>(call.signal);
        // @ts-expect-error An application-owned adapter makes its own provider exchange.
        void call.fetch;
        return { outcome: "refused", reason: "The host has no credits" };
      },
    },
  });
  const preview = await client.prepare({ route: "img-a@acme", prompt: "Draw a lantern" }, { signal });
  const requestId = "a".repeat(32);
  // @ts-expect-error A refusal cannot authorize a paid start.
  void client.start(preview, { requestId, maxUsd: 0.02 });
  if (preview.status === "planned") {
    // @ts-expect-error Start requires an explicit approved ceiling.
    void client.start(preview, { requestId });
    const started = await client.start(preview, {
      requestId,
      maxUsd: 0.02,
      onAccepted: (receipt) => expectType<string>(receipt.invocationId),
    });
    expectType<string | null>(started.artifact);
  }
  const recovered = await new HostedCalls({ directory, authority }).status(requestId);
  expectType<string | null>(recovered.artifact);
  if (recovered.status === "ok") {
    expectType<string>(recovered.route);
    expectType<number>(recovered.ceilingUsd);
  }
  return recovered;
}

export async function makeAsset(directory: string, authority: string, signal: AbortSignal) {
  const motionJobs = adapter({
    jobs: ["video.generate"], version: 1,
    submit(call) {
      expectType<"video.generate">(call.capability);
      return { outcome: "accepted", handle: { job: "motion-1" } };
    },
    collect(call) {
      expectType<"video.generate">(call.capability);
      expectType<string>(call.route.id);
      return { outcome: "unreachable", reason: "Fixture still running" };
    },
  });
  const fx = new Fx({ host: {
    directory, authority, bindings: [{
      route: { capability: "video.generate", route: "motion-b@acme", price: { usd: 0.2 } },
      adapter: motionJobs,
    }],
  } });
  const request = {
    capability: "video.generate",
    route: "motion-b@acme",
    inputs: { prompt: "A turning lantern", duration: 5 },
  } as const satisfies HostedCapabilityRequest;
  const requestId = "b".repeat(32);
  // @ts-expect-error A direct start still requires an authorized ceiling.
  void fx.calls.start(request, { requestId });
  // @ts-expect-error Duration belongs to video generation, even when inputs were declared separately.
  void fx.calls.estimate({ ...request, capability: "image.generate" });
  // @ts-expect-error GIF is the output format of an image request.
  void fx.calls.estimate({ ...request, inputs: { ...request.inputs, output_format: "gif" } });
  // @ts-expect-error A local WebP export requires an image request.
  void fx.calls.estimate({ ...request, export: { format: "webp" } });
  // @ts-expect-error An animated GIF cannot be exported as a WebP still.
  void fx.calls.estimate({ capability: "image.generate", route: "image-a@acme", inputs: { prompt: "A kite", output_format: "gif" }, export: { format: "webp" } });
  void fx.calls.estimate({
    capability: "image.generate", route: "image-a@acme",
    inputs: { prompt: "A kite" }, export: { format: "webp", quality: 85 },
  });
  const started = await fx.calls.start(request, { requestId, maxUsd: 0.2, signal });
  if (started.status === "ok" && started.capability === "video.generate") {
    expectType<number>(started.data.facts.duration_seconds);
    expectType<HostedArtifactReference<"video/mp4">>(started.outputs.video);
    // @ts-expect-error A video result has a video port.
    void started.outputs.image;
    const file = await new Fx({ host: { directory, authority } }).calls.resolveFile(requestId, started.outputs.video);
    expectType<string | null>(file.localPath);
  }
  if (started.status === "ok" && started.capability === "image.generate") {
    expectType<HostedArtifactReference>(started.outputs.image);
    // @ts-expect-error An image result has an image port.
    void started.outputs.video;
  }
}
