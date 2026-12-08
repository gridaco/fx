/**
 * Running the engine and reading what it prints.
 *
 * The engine runs in the caller's process group, so a Ctrl-C at the terminal reaches it as it
 * reaches the caller, and it stops a run as it would on its own: do not also abort the call on
 * that Ctrl-C (a second interruption makes the engine end at once). An `AbortSignal` stops it from
 * code: a run gets one idempotent SIGTERM and retains ownership until engine cleanup ends, without
 * an automatic force deadline. Other commands retain their ten-second SIGKILL fallback.
 *
 * A call ends when the engine exits, not when the last holder of its pipes closes them: a process
 * a node body started may outlive the engine on purpose.
 */

import { spawn } from "node:child_process";
import { realpathSync, statSync } from "node:fs";
import type { Socket } from "node:net";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { type Environment, findEngine, machineLookup, mergeEnvironment } from "./binary.js";
import { FxError } from "./errors.js";

/** The directory relative to which the engine prints paths. */
export function commandDirectory(cwd: string | undefined): string {
  const given = resolve(cwd ?? process.cwd());
  try {
    return realpathSync(given);
  } catch {
    // The engine reports an unavailable working directory.
    return given;
  }
}

/** Options every call takes. */
export interface CallOptions {
  /** The engine's working directory (default: the process's). Relative paths start here. */
  readonly cwd?: string;
  /** Variables over `process.env` for the engine (`undefined` removes one), e.g.
   * `GRIDA_FX_PYTHON`. `GRIDA_FX_BIN` here also chooses the binary. */
  readonly env?: Environment;
  /** Interrupts the engine once. A run waits for engine cleanup before rejecting with the
   * signal's reason; other commands retain a ten-second force fallback. */
  readonly signal?: AbortSignal;
}

/** How a call ended. */
export interface Exit {
  /** The exit status; null when a signal ended the engine. */
  readonly status: number | null;
  readonly signal: string | null;
  readonly stdout: string;
  readonly stderr: string;
  readonly args: readonly string[];
}

interface CallOutput {
  readonly onStdout?: (chunk: Buffer) => void;
  readonly maxBytes?: number;
  readonly ownsRun?: boolean;
  readonly isolatedEnvironment?: boolean;
}

/** The exit status of an unreadable input or a usage mistake. */
export const USAGE_OR_ERROR = 2;
/** The exit status of an interrupted command. */
export const INTERRUPTED = 130;
/** The stop grace for non-run commands. Run cleanup has no automatic force deadline. */
const STOP_GRACE_MS = 10_000;
/** How long the pipes are still read once the engine has exited. */
const DRAIN_MS = 500;
/** How the engine prefixes an error on stderr: the SDK always runs it as the `grida-fx` invoker
 * (spec/distribution.md §2), whichever command started this process. */
const ERROR_PREFIX = "grida-fx: ";

/**
 * What the engine needs to host TypeScript node bodies with this package (spec/distribution.md):
 * `GRIDA_FX_SDK_NODE`, the Node running it (not when that is Bun or Deno), and
 * `GRIDA_FX_SDK_NODE_HOST`, this package's own host program, when it is built. They replace
 * inherited values.
 */
export function hostVariables(): Record<string, string> {
  const variables: Record<string, string> = {};
  const versions = process.versions as Readonly<Record<string, string | undefined>>;
  if (versions.bun === undefined && versions.deno === undefined) {
    variables.GRIDA_FX_SDK_NODE = process.execPath;
  }
  const entry = fileURLToPath(new URL("./host-entry.js", import.meta.url));
  try {
    if (statSync(entry).isFile()) {
      variables.GRIDA_FX_SDK_NODE_HOST = entry;
    }
  } catch {
    // not built: the engine finds the project's own @grida/fx, if any
  }
  return variables;
}

/** Run the engine and collect its output. A string is written to its standard input.
 * A stand-in socket is transferred to the engine and closed here once the child holds it. */
export async function call(
  args: readonly string[],
  options: CallOptions = {},
  stdin?: Socket | string,
  observed: CallOutput = {},
): Promise<Exit> {
  const cwd = options.cwd ?? process.cwd();
  // An explicit `options.env` wins over the host variables.
  const env = observed.isolatedEnvironment
    ? Object.fromEntries(Object.entries(options.env ?? {}).filter((entry): entry is [string, string] => entry[1] !== undefined))
    : mergeEnvironment({ ...hostVariables(), ...options.env });
  // A value inherited from a launcher (a node body run under `grida fx`) would change the prefix.
  env.GRIDA_FX_INVOKER = "grida-fx";
  const ownsRun = observed.ownsRun ?? (args[0] === "run" || args[0] === "resume" || args[0] === "rerun");
  if (ownsRun) {
    // Marks signals from SDK-owned execution.
    env.GRIDA_FX_CANCEL_SOURCE = "sdk";
  }
  const engine = findEngine(machineLookup(env, cwd));
  options.signal?.throwIfAborted();
  return new Promise<Exit>((resolvePromise, reject) => {
    const child = spawn(engine, [...args], {
      cwd,
      env,
      stdio: [typeof stdin === "string" ? "pipe" : stdin ?? "ignore", "pipe", "pipe"],
    });
    if (typeof stdin === "string") {
      // Early command refusal can close stdin before the answer is fully read.
      child.stdin!.on("error", (error: NodeJS.ErrnoException) => {
        if (error.code !== "EPIPE") reject(error);
      });
      child.stdin!.end(stdin);
    } else {
      stdin?.destroy();
    }
    const stdout: Buffer[] = [];
    const stderr: Buffer[] = [];
    const output = child.stdout!;
    const errors = child.stderr!;
    let stdoutRoom = observed.maxBytes ?? Infinity;
    let stderrRoom = observed.maxBytes ?? Infinity;
    output.on("data", (chunk: Buffer) => {
      observed.onStdout?.(chunk);
      if (stdoutRoom > 0) {
        stdout.push(chunk.subarray(0, stdoutRoom));
        stdoutRoom -= chunk.length;
      }
    });
    errors.on("data", (chunk: Buffer) => {
      if (stderrRoom > 0) {
        stderr.push(chunk.subarray(0, stderrRoom));
        stderrRoom -= chunk.length;
      }
    });
    let killTimer: NodeJS.Timeout | undefined;
    let interrupted = false;
    const onAbort = () => {
      if (!interrupted && child.exitCode === null && child.signalCode === null) {
        interrupted = true;
        child.kill(ownsRun ? "SIGTERM" : "SIGINT");
        if (!ownsRun) {
          killTimer = setTimeout(() => child.kill("SIGKILL"), STOP_GRACE_MS);
        }
      }
    };
    options.signal?.addEventListener("abort", onAbort, { once: true });
    // An abort between the initial check and listener registration must still stop this child.
    if (options.signal?.aborted) {
      onAbort();
    }
    const finish = () => {
      options.signal?.removeEventListener("abort", onAbort);
      if (killTimer !== undefined) {
        clearTimeout(killTimer);
      }
    };
    child.once("error", (error) => {
      finish();
      reject(
        new FxError(`grida-fx could not be started (${engine}): ${error.message}`, {
          args,
          cause: error,
        }),
      );
    });
    child.once("exit", (status, signal) => {
      finish();
      // What the engine wrote before it exited is in the pipes: read it, then stop reading.
      const closed = new Promise<void>((done) => child.once("close", () => done()));
      const drained = new Promise<void>((done) => setTimeout(done, DRAIN_MS).unref());
      void Promise.race([closed, drained]).then(() => {
        output.destroy();
        errors.destroy();
        if (options.signal?.aborted) {
          reject(options.signal.reason);
          return;
        }
        resolvePromise({
          status,
          signal,
          stdout: Buffer.concat(stdout).toString("utf8"),
          stderr: Buffer.concat(stderr).toString("utf8"),
          args,
        });
      });
    });
  });
}

/** The error of a call that did not end as `verb` should. */
export function failure(verb: string, done: Exit): FxError {
  const details = {
    exitCode: done.status,
    signal: done.signal,
    stdout: done.stdout,
    stderr: done.stderr,
    args: done.args,
  };
  if (done.status === USAGE_OR_ERROR) {
    let text = done.stderr.trim() || done.stdout.trim();
    if (text.startsWith(ERROR_PREFIX)) {
      text = text.slice(ERROR_PREFIX.length);
    }
    return new FxError(text || `grida-fx exited with status ${done.status}`, details);
  }
  if (done.status === INTERRUPTED) {
    return new FxError(`grida-fx ${verb} was interrupted`, details);
  }
  const how =
    done.signal !== null ? `was ended by ${done.signal}` : `exited with status ${done.status}`;
  const tail = (done.stderr.trim() || done.stdout.trim()).slice(-2000);
  return new FxError(`grida-fx ${verb} ${how}${tail ? `: ${tail}` : ""}`, details);
}

/** The JSON document a verb prints, read when it exits with one of `statuses`. */
export async function document<T>(
  verb: string,
  args: readonly string[],
  options: CallOptions,
  statuses: readonly number[] = [0, 1],
): Promise<T> {
  const done = await call([verb, ...args], options);
  if (done.status === null || !statuses.includes(done.status)) {
    throw failure(verb, done);
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(done.stdout);
  } catch {
    throw failure(verb, done);
  }
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
    throw new FxError(`grida-fx ${verb} printed no JSON object`, {
      exitCode: done.status,
      stdout: done.stdout,
      stderr: done.stderr,
      args: done.args,
    });
  }
  return parsed as T;
}
