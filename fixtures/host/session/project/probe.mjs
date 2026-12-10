import assert from "node:assert/strict";
import { appendFileSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

function denied(access) {
  try {
    access();
    return false;
  } catch (error) {
    if (error.code !== "EACCES" && error.code !== "EPERM") throw error;
    return true;
  }
}

export function probe(paths) {
  return paths.map((path) => ({
    read: denied(() => readFileSync(path)),
    write: denied(() => appendFileSync(path, "the sandbox allowed a write\n")),
  }));
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  assert.deepEqual(probe(process.argv.slice(2)), [{ read: true, write: true }, { read: true, write: true }]);
}
