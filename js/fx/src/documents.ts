/**
 * The JSON documents the engine prints, as TypeScript types: written by hand from `spec/schemas/`
 * (fx-graph-v1, fx-run-events-v1) and the command line (`price`, `identity`, `project`,
 * `inspect --json`). Their fields keep the contracts' `lower_snake_case`. They cover what a
 * program reads; the schemas are complete.
 */

import type { JsonValue, VideoPreview } from "./workflow.js";

/** Safe evidence recorded with a failed managed call; older records may omit it. */
export interface RecordedDiagnostic {
  source: "engine" | "adapter" | "transport" | "provider";
  phase: "validate" | "upload" | "send" | "submit" | "poll" | "collect" | "download";
  operation?: string;
  http_status?: number;
  code?: string;
  field?: string;
  message?: string;
  request_id?: string;
  task_id?: string;
  thread_id?: string;
  turn_id?: string;
  ephemeral?: boolean;
  detail?: "available" | "unavailable" | "unreadable" | "withheld";
  redacted?: boolean;
  truncated?: boolean;
}

/** A problem that refuses a plan. */
export interface Problem {
  where: string;
  message: string;
  diagnostic?: RecordedDiagnostic;
}

/** An amount range in US dollars. */
export interface PriceRange {
  low_usd: number | null;
  high_usd: number | null;
  /** Known subtotal when the total forecast is unavailable. */
  known_low_usd?: number;
  known_high_usd?: number;
  unpriced_calls?: number;
}

/** A with-value of the graph: a plain value, or `{ pending: [<instance ids>] }` while it waits on
 * what runs before it. */
export type WithValue = JsonValue;

/** One step instance of the expanded graph. */
export interface GraphInstance {
  /** The instance id, e.g. `draw#1` or `entity['ada'].draw#1`. */
  id: string;
  /** The step path, with repeat keys. */
  path: string;
  /** The declared step's path, without repeat keys. */
  step: string;
  /** One take per regenerating level, outermost first. */
  take: number[];
  uses: string;
  /** The type identity; null when the type could not be resolved. */
  type: string | null;
  with: { [name: string]: WithValue };
  /** Each capability the type calls, with the route bound to it. */
  routes: { [capability: string]: { route: string; fingerprint: string } };
  state: "planned" | "maybe" | "absent" | "blocked" | "failed" | "done";
  /** The step identity; null while a with-value is pending. */
  identity: string | null;
  phase: number;
  key: string | null;
  judges: string | null;
  judged_by: string[];
  waiting_on: string[];
  needs: string[];
  reads: string[];
  /** `capped` when one of its calls has an explicit reservation allowance (`cap_usd`).
   * Its forecast is unknown in v2. Legacy v1 graphs included that allowance in `high_usd`. */
  price: PriceRange & { capped?: true };
  view?: boolean | string;
  /** Explicit video/poster output selection, when authored on this node step. */
  preview?: VideoPreview;
  [field: string]: unknown;
}

/** `grida-fx expand`, and `plan --json`: the expanded graph (fx-graph-v1 or fx-graph-v2). */
export interface Graph {
  kind: "fx-graph-v1" | "fx-graph-v2";
  workflow: { id: string; title: string; description?: string; file?: string };
  /** Each distinct `uses`, with its type identity (and a project type's source digests). */
  types?: {
    [uses: string]: {
      identity: string;
      source?: { files: { [label: string]: string }; resources: { [path: string]: string } };
    };
  };
  instances: GraphInstance[];
  /** Repeats whose instances a later phase expands, with their worst case. `step` is the
   * declared step's path and `waiting_on` what its list needs; both are absent in documents
   * written before they existed. */
  pending: {
    path: string;
    step?: string;
    max: number;
    phase: number;
    high_usd: number | null;
    known_high_usd?: number;
    unpriced_calls?: number;
    waiting_on?: string[];
  }[];
  estimate: PriceRange & { ceiling_usd: number | null };
  /** Why the plan is refused; empty when it is not. */
  problems: Problem[];
  [field: string]: unknown;
}

/** `grida-fx identity`: each live instance's identity, null while it is pending. */
export type Identities = { [instanceId: string]: string | null };

/** One phase of {@link Price}. */
export interface PricePhase extends PriceRange {
  phase: number;
  steps: number;
  /** The fewest and the most provider calls. */
  calls: [number, number];
  /** What the phase leaves to later phases (repeats over a run-time list). */
  then: string[];
}

/** `grida-fx price`: the plan's price by phase. */
export interface Price {
  /** Present for forecasts containing unpriced calls. */
  kind?: "fx-price-v2";
  phases: PricePhase[];
  estimate: PriceRange;
  ceiling_usd: number | null;
}

/** A file in a run's record: by digest. */
export interface FileRef {
  digest: string;
  /** The file kind (`image/png`, `json`, …). */
  kind: string;
  name: string;
  size: number;
  /** A collection item's key. */
  key?: string;
}

/** A value in a run's record (fx-run-events-v1 `encoded`). */
export type Encoded =
  | { file: FileRef }
  | { collection: [string, Encoded][] }
  | { list: Encoded[] }
  | { none: true }
  | { value: JsonValue };

/** One event of a run's `events.jsonl` (fx-run-events-v1), without `kind`; only the common fields
 * are typed. */
export interface RunEvent {
  event: string;
  plan?: string;
  [field: string]: unknown;
}

/** A managed call failure preserved from the invocation that attempted it. */
export interface CallAttemptFailed extends RunEvent {
  kind: "fx-run-events-v1";
  event: "call_attempt_failed";
  invocation_id: string;
  plan: string;
  offset_ms: number;
  id: string;
  capability: string;
  route: string;
  call: string;
  attempt: number;
  send?: number;
  outcome: "not_received" | "refused" | "failed" | "unsettled" | "unreachable";
  reason: string;
  diagnostic?: RecordedDiagnostic;
  /** Amount FX booked for this attempt, when settled. */
  charged_usd?: number;
  retryable: boolean;
  /** PNG retained in the run for a failed SVG generation attempt. */
  attempt_preview?: FileRef;
}

/** Recovery of a retained provider task, as reported by a run invocation. */
export interface CallRecovery extends RunEvent {
  kind: "fx-run-events-v1";
  event: "call_recovery";
  invocation_id: string;
  plan: string;
  offset_ms: number;
  id: string;
  capability: string;
  route: string;
  call: string;
  status: "available" | "legacy" | "unavailable" | "recovered";
  /** Amount FX booked for the original submission, where known. */
  original_charged_usd?: number;
}

/** The `run_finished` event. */
export interface RunFinished extends RunEvent {
  awaiting?: string[];
  event: "run_finished";
  ok: boolean;
  incomplete: boolean;
  stopped: string | null;
  charged_usd: number;
  failed: string[];
  outputs: { [name: string]: Encoded };
}

/** One instance in {@link Projection}. */
export interface ProjectedInstance {
  /** `waiting`: started, its paid call waiting for its route's slot (older records never have it). */
  state: "running" | "waiting" | "awaiting" | "succeeded" | "failed" | "skipped";
  request_id?: string;
  path: string;
  /** Waiting: the route it waits for. */
  waiting_for?: string | null;
  /** Succeeded: whether its result came from the cache. */
  cache?: "hit" | "miss" | null;
  /** Succeeded: the facts its body reported. */
  facts?: { [name: string]: JsonValue };
  /** Failed or skipped: why. */
  error?: string | null;
  /** Structured evidence recorded with a failed managed call. */
  diagnostic?: RecordedDiagnostic | undefined;
}

/** `grida-fx project <run>`: a run's record projected to its state. */
export interface Projection {
  instances: { [instanceId: string]: ProjectedInstance };
  run: {
    run_started?: RunEvent;
    run_finished?: RunFinished;
    run_cancelled?: RunEvent & { reason?: string; charged_usd?: number };
    run_paused?: RunEvent & { charged_usd: number; outputs?: { [name: string]: Encoded } };
    pause_requested?: RunEvent;
  };
}

/** One step of {@link Inspection}. */
export interface InspectedStep {
  id: string;
  path: string;
  state: "succeeded" | "failed" | "skipped" | "running" | "waiting" | "awaiting" | "pending";
  error?: string;
  cache?: "hit" | "miss";
  /** Waiting: the route whose slot it waits for. */
  waiting_for?: string;
  /** Its files, where the run placed them: paths relative to the run folder. */
  files: { path: string; digest: string; size: number }[];
  diagnostic?: RecordedDiagnostic;
}

/** `grida-fx inspect <run> --json`: a run's summary. */
export interface Inspection {
  run: {
    /** Stable identity of the run, when available. */
    run_id?: string;
    /** The selected attempt number, when available. */
    attempt_number?: number;
    /** Recorded external requests when the workflow has opened any. */
    requests?: import("./waiting.js").WaitingRequest[];
    workflow: string;
    /** The run folder, as it was named. */
    folder: string;
    state: "planned" | "unfinished" | "awaiting" | "pausing" | "paused" | "succeeded" | "failed" | "cancelled";
    /** What the run was charged; null before it ended. */
    charged_usd: number | null;
    steps: InspectedStep[];
    /** Recorded failures in event order, including those a later retry recovered. */
    call_attempt_failures?: CallAttemptFailed[];
    /** Recorded recovery checks and results, in event order. */
    call_recoveries?: CallRecovery[];
  };
  /** With `verify`: whether every placed file still matches its record. */
  verification?: { verified: boolean; problems: string[] };
}
