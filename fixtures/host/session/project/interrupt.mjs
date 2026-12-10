import { spawn } from "node:child_process";
import { writeFileSync } from "node:fs";
import { node } from "@grida/fx";

export const wait = node({ name: "wait", outputs: { done: "json" }, version: 1 }, () => {
  const child = spawn(process.execPath, ["-e", "setInterval(() => {}, 1000)"], { stdio: "ignore" });
  writeFileSync(new URL("./interrupt-pids.json", import.meta.url), JSON.stringify([process.pid, child.pid]));
  // The runtime must end the owned process group after the cooperative grace expires.
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0);
});
