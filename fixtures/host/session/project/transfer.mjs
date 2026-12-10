import { copyFileSync } from "node:fs";
import { node } from "@grida/fx";

export const transfer = node(
  { name: "transfer", outputs: { receipt: "json" }, calls: { "image.generate": 1 }, version: 1 },
  async (ctx) => {
    const path = ctx.out.path("reference.png");
    copyFileSync(new URL("./reference-source.png", import.meta.url), path);
    await ctx.capability("image.generate", {
      prompt: "Use the synthetic reference",
      references: [ctx.out.file(path)],
    });
    return { receipt: ctx.out.json({ transferred: true }) };
  },
);
