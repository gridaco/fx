import { spawn } from "node:child_process";
import { writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { node } from "@grida/fx";

export const wait = node({ name: "wait", outputs: { done: "json" }, version: 1 }, () => {
  const ready = fileURLToPath(new URL("./interrupt-child.ready", import.meta.url));
  const child = spawn(process.execPath, [
    "-e", "require('node:fs').writeFileSync(process.argv[1], 'ready'); setInterval(() => {}, 1000)", ready,
  ], { stdio: "inherit" });
  if (child.pid === undefined) throw new Error("could not start the interruption fixture's child");
  writeFileSync(new URL("./interrupt-pids.json", import.meta.url), JSON.stringify([process.pid, child.pid]));
  // The runtime must end the owned process group after the cooperative grace expires.
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0);
});
