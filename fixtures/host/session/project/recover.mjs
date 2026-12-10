import { node } from "@grida/fx";

export const empty = node(
  { name: "empty", outputs: { items: "json" }, version: 1 },
  (ctx) => ({ items: ctx.out.json({ prompts: [] }) }),
);
