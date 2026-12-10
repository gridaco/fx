import { fstatSync } from "node:fs";
import { node } from "@grida/fx";

const unsafeEnvironment = ["GRIDA_FX_HOST", "GG_API_KEY", "OPENAI_API_KEY", "OPENROUTER_API_KEY", "FAL_KEY"];
const hasControlSocket = () => {
  try {
    return fstatSync(3).isSocket();
  } catch (error) {
    if (error.code !== "EBADF") throw error;
    return false;
  }
};

export const audit = node(
  { name: "audit", outputs: { report: "json" }, version: 1 },
  (ctx) => ({
    report: ctx.out.json({
      leaked: unsafeEnvironment.filter((name) => Object.hasOwn(process.env, name)),
      input_keys: Object.keys(ctx.inputs),
      inherited_control_socket: hasControlSocket(),
    }),
  }),
);

export const select = node(
  { name: "select", outputs: { items: "json" }, version: 1 },
  (ctx) => ({ items: ctx.out.json({ prompts: ["A forged route"] }) }),
);
