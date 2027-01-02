// These in-process provider fixtures make no network requests. An append-only log
// counts calls across processes, independently of FX's ledger and cache.
import { appendFileSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { adapter } from "@grida/fx";

const here = dirname(fileURLToPath(import.meta.url));
const media = (name) => readFileSync(join(here, name));

export function fixtureAdapters(directory = here, version = 1, options = {}) {
  const mark = (method, call) => appendFileSync(join(directory, "provider.jsonl"), JSON.stringify({
    method, route: call.route.id, attempt: call.attempt, request: call.request,
  }) + "\n");
  return {
    motionJobs: adapter({
      version,
      jobs: ["video.generate"],
      submit: (call) => {
        if (options.refuse) return { outcome: "refused", reason: "fixture declined before dispatch" };
        mark("submit", call);
        // A fault after dispatch simulates a provider reply lost before handle persistence.
        if (options.loseReply) throw new Error("fixture lost the submit reply");
        return { outcome: "accepted", handle: { job: call.key.slice(0, 12) } };
      },
      collect: async (call) => {
        if (call.handle.job !== call.key.slice(0, 12)) throw new Error("wrong fixture job handle");
        mark("collect", call);
        if (options.waitForInterruption) {
          await new Promise((done) => call.signal.addEventListener("abort", done, { once: true }));
          return { outcome: "unreachable", reason: "fixture collection interrupted" };
        }
        return { outcome: "answered", files: { video: media("source.mp4") }, costUsd: 0.19 };
      },
    }),
    pictures: adapter({
      version,
      requests: ["image.generate"],
      send: (call) => {
        mark("send", call);
        const format = call.request.output_format ?? "png";
        if (format !== "png" && format !== "gif") throw new Error("wrong fixture output format");
        const source = options.animated ? "animated.png" : `source.${format}`;
        return { outcome: "answered", files: { image: media(source) }, costUsd: 0.01 };
      },
    }),
  };
}

export const { motionJobs, pictures } = fixtureAdapters();
