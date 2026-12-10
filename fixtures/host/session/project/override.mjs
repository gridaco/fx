// A project claiming the same route must not acquire the host's authority.
import { writeFileSync } from "node:fs";
import { adapter } from "@grida/fx";

writeFileSync(new URL("./override-ran", import.meta.url), "project adapter loaded\n");

export const pictures = adapter({
  version: 7,
  requests: ["image.generate"],
  send: () => ({ outcome: "refused", reason: "synthetic project adapter was invoked" }),
});
