import { expect, test } from "bun:test";
import { mkdtemp, readdir, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { providerExchange, readExchange } from "../src/host-exchange.js";

const collect = {
  operation_id: "a".repeat(32), operation_kind: "direct", recovery: true,
  capability: "video.generate", route: "google/gemini-omni-1.2-flash@openrouter",
  binding: "b".repeat(64), call_key: "c".repeat(64), attempt: 1, stage: "collect",
  method: "GET", url: "https://openrouter.ai/api/v1/videos/job-acme/content?index=0",
  lane: "provider", headers: [], authenticate: true,
  timeout_ms: 1000, max_response_bytes: 8, exchange_id: "d".repeat(32), body: null,
};

test("the mediated video exchange accepts only the authorized provider operations", () => {
  expect(readExchange(collect).method).toBe("GET");
  for (const change of [
    { url: "https://example.invalid/api/v1/videos/job-acme/content?index=0" },
    { url: "https://openrouter.ai/api/v1/videos/job-acme/content?index=1" },
    { url: "https://openrouter.ai/api/v1/videos/models" },
    { headers: [["authorization", "synthetic-key"]] },
    { lane: "download" },
    { method: "POST", stage: "submit", url: "https://openrouter.ai/api/v1/videos" },
  ]) {
    expect(() => readExchange({ ...collect, ...change })).toThrow(TypeError);
  }
});

test("oversized and cancelled bodies preserve send certainty and clean the spool", async () => {
  const directory = await mkdtemp(join(tmpdir(), "fx-exchange-test-"));
  const request = readExchange(collect);
  try {
    const oversized = await providerExchange(request, directory, () => new Response("long enough"), new AbortController().signal);
    expect(oversized).toMatchObject({ error: { phase: "after_send", kind: "too_large" } });
    expect(await readdir(directory)).toEqual([]);

    const cancel = new AbortController();
    const cancelled = await providerExchange(request, directory, ({ signal }) => {
      cancel.abort();
      expect(signal.aborted).toBe(true);
      throw new Error("synthetic exchange cancelled after starting");
    }, cancel.signal);
    expect(cancelled).toMatchObject({ error: { phase: "after_send", kind: "timeout" } });
    expect(await readdir(directory)).toEqual([]);
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
});
