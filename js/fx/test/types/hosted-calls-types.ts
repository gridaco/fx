// Compiled by the SDK typecheck as an application consuming the public exports.
import { type HostedCallCredentials, HostedCalls } from "../../src/index.js";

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
