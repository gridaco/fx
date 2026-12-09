import { isValueViews, isValueLinks, type ValueView, type ValueLink } from "./value-views";
import { isWorkflowNotes, type WorkflowNote } from "./notes";
import { isNodePorts, isPortBindings, type NodePorts, type PortBinding } from "./ports";
import { isInterfaceBindings, isWorkflowScopes, type InterfaceBinding, type WorkflowScope } from "./scopes";
import { validateViewerApiBase } from "./route";
import { isSkipReason, type SkipReason } from "./skip";
import { isPrice, type Price } from "./graph";
export { VisualPreviewController } from "./visual-preview";
export { WaitingReviewController, countdownLabel, parseDraft, withReviewCards, type WaitingRequest } from "./waiting";
export { answerKinds, answerSchema, emptyAnswer, encodeAnswer, initialAnswer, scalarEnumOptions, type AnswerDraft, type AnswerKind, type AnswerSchema } from "./answer-draft";

export interface Artifact {
  digest: string;
  kind: string;
  name: string;
  size: number;
  available: boolean;
  url: string | null;
}

export interface RunNode {
  id: string;
  path: string;
  /** The declared step, when a record names it. */
  step?: string;
  take?: number[];
  key?: string | null;
  /** The run ended while this instance was running. */
  interrupted?: boolean;
  title: string;
  uses: string | null;
  state: string;
  /** Recorded resolution of this waiting step, independent of its execution state. */
  review_outcome?: "answered" | "expired";
  reads: string[];
  with: Record<string, unknown>;
  outputs: Record<string, unknown>;
  cache: string | null;
  error: string | null;
  /** Safe provider evidence recorded independently of node facts. */
  diagnostic?: Record<string, unknown>;
  /** Digest of the most recent PNG from a failed attempt. */
  attempt_preview?: string;
  /** Structured engine-recorded cause; absent on older or unexplained skips. */
  skip_reason?: SkipReason;
  duration_ms: number | null;
  /** When this instance last started, UTC; absent when the record cannot date it. */
  started_at?: string;
  /** A `waiting` instance's route, whose slot its paid call waits for. */
  waiting_for?: string;
  /** When a `waiting` instance's earliest open wait began, UTC; absent when the record cannot date it. */
  waiting_since?: string;
  /** How long its latest start waited in admitted waits, overlaps counted once; its work is the time since `started_at` less this. */
  waited_ms?: number;
  ports?: NodePorts;
  bindings?: PortBinding[];
  needs?: string[];
  judges?: string | null;
  interface_bindings?: InterfaceBinding[];
  preview?: import("./graph").PreviewDescriptor;
  routes?: Record<string, { route: string; fingerprint?: string }>;
  routing?: Record<string, import("./graph").ModelSelection>;
}

export interface ViewerRun {
  kind: "fx-viewer-run-v1";
  workflow: { id: string; title: string; description?: string };
  run_name: string;
  state: string;
  stand_in: boolean;
  charged_usd: number | null;
  /** How long its invocations ran, each through its last record, summed. */
  elapsed_ms?: number;
  /** When its last record was written; an unfinished run has run `elapsed_ms` plus the time since. */
  recorded_at?: string;
  estimate: Price | null;
  inputs: Record<string, unknown>;
  outputs: Record<string, unknown>;
  nodes: RunNode[];
  artifacts: Artifact[];
  warnings: string[];
  scopes?: WorkflowScope[];
  notes?: WorkflowNote[];
  value_views?: ValueView[];
  value_links?: ValueLink[];
  /** The repeats not yet expanded. */
  pending?: { path: string; step?: string; max: number; phase: number; waiting_on?: string[] }[];
}

function record(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function strings(value: unknown): value is string[] {
  return Array.isArray(value) && value.every((item) => typeof item === "string");
}

function nullableString(value: unknown): value is string | null {
  return value === null || typeof value === "string";
}

/** A real UTC calendar time in the records' RFC3339 form. */
export function utcTimestamp(value: unknown): value is string {
  if (typeof value !== "string") return false;
  const match = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(?:\.\d+)?Z$/.exec(value);
  if (!match) return false;
  const date = new Date(value);
  return Number.isFinite(date.getTime())
    && [date.getUTCFullYear(), date.getUTCMonth() + 1, date.getUTCDate(), date.getUTCHours(), date.getUTCMinutes(), date.getUTCSeconds()]
      .every((part, index) => part === Number(match[index + 1]));
}

function nullableNumber(value: unknown): value is number | null {
  return value === null || (typeof value === "number" && Number.isFinite(value));
}

function diagnostic(value: unknown): boolean {
  const allowed = new Set([
    "source", "phase", "operation", "http_status", "code", "field", "message", "request_id",
    "task_id", "thread_id", "turn_id", "ephemeral", "detail", "redacted", "truncated",
  ]);
  if (!record(value) || !["engine", "adapter", "transport", "provider"].includes(String(value.source))
    || !["validate", "upload", "send", "submit", "poll", "collect", "download"].includes(String(value.phase))) return false;
  if (Object.keys(value).some((key) => !allowed.has(key))) return false;
  for (const key of ["operation", "code", "field", "message", "request_id", "task_id", "thread_id", "turn_id"]) {
    if (value[key] !== undefined && typeof value[key] !== "string") return false;
  }
  return (value.http_status === undefined || typeof value.http_status === "number" && Number.isInteger(value.http_status) && value.http_status >= 100 && value.http_status <= 599)
    && (value.detail === undefined || ["available", "unavailable", "unreadable", "withheld"].includes(String(value.detail)))
    && ["ephemeral", "redacted", "truncated"].every((key) => value[key] === undefined || typeof value[key] === "boolean");
}

function node(value: unknown): value is RunNode {
  return record(value)
    && [value.id, value.path, value.title, value.state].every((item) => typeof item === "string")
    && nullableString(value.uses)
    && (value.step === undefined || typeof value.step === "string")
    && (value.take === undefined || Array.isArray(value.take) && value.take.length > 0 && value.take.every((take) => Number.isSafeInteger(take) && take >= 1))
    && (value.interrupted === undefined || typeof value.interrupted === "boolean")
    && strings(value.reads)
    && record(value.with)
    && record(value.outputs)
    && nullableString(value.cache)
    && nullableString(value.error)
    && (value.diagnostic === undefined || diagnostic(value.diagnostic))
    && (value.attempt_preview === undefined || typeof value.attempt_preview === "string" && /^[a-f0-9]{64}$/.test(value.attempt_preview))
    && (value.skip_reason === undefined || value.state === "skipped" && isSkipReason(value.skip_reason))
    && (value.review_outcome === undefined || (
      typeof value.uses === "string" && /^fx\/await@0*1$/.test(value.uses)
      && (value.state === "succeeded" && value.review_outcome === "answered"
        || (value.state === "succeeded" || value.state === "failed") && value.review_outcome === "expired")
    ))
    && nullableNumber(value.duration_ms)
    && (value.started_at === undefined || utcTimestamp(value.started_at))
    && (value.waiting_for === undefined || typeof value.waiting_for === "string")
    && (value.waiting_since === undefined || utcTimestamp(value.waiting_since))
    && (value.waited_ms === undefined || (typeof value.waited_ms === "number" && Number.isSafeInteger(value.waited_ms) && value.waited_ms >= 0))
    && (value.routes === undefined || record(value.routes) && Object.entries(value.routes).every(([capability, route]) => /^[a-z][a-z0-9_]*(?:\.[a-z][a-z0-9_]*)*$/.test(capability)
      && record(route) && typeof route.route === "string" && /^.+@[a-z0-9._-]+$/.test(route.route)
      && (route.fingerprint === undefined || typeof route.fingerprint === "string" && /^[a-f0-9]{64}$/.test(route.fingerprint))))
    && (value.routing === undefined || record(value.routing) && Object.values(value.routing).every((selection) => record(selection)
      && typeof selection.model === "string" && /^[^@\s]+$/.test(selection.model)
      && ["step", "planning_project", "workflow_home"].includes(String(selection.model_source))
      && typeof selection.provider_preference === "string" && /^[a-z0-9._-]+$/.test(selection.provider_preference)
      && ["planning_project", "workflow_home"].includes(String(selection.provider_source))))
    && (value.ports === undefined || isNodePorts(value.ports))
    && (value.bindings === undefined || isPortBindings(value.bindings))
    && (value.needs === undefined || strings(value.needs))
    && (value.judges === undefined || nullableString(value.judges))
    && (value.interface_bindings === undefined || isInterfaceBindings(value.interface_bindings))
    && (value.preview === undefined || isPreviewDescriptor(value.preview));
}

function artifact(value: unknown, apiBase: string): value is Artifact {
  return record(value)
    && typeof value.digest === "string" && /^[a-f0-9]{64}$/.test(value.digest)
    && typeof value.kind === "string"
    && typeof value.name === "string"
    && typeof value.size === "number" && Number.isFinite(value.size) && value.size >= 0
    && typeof value.available === "boolean"
    && nullableString(value.url)
    && (value.url === null || value.url === `${apiBase}/artifacts/${value.digest}`);
}

/** Validate the browser boundary before any artifact URL is used. */
export function parseViewerRun(value: unknown, apiBase = "/api"): ViewerRun {
  validateViewerApiBase(apiBase);
  if (!record(value) || value.kind !== "fx-viewer-run-v1") {
    throw new Error("This viewer does not support the returned run format.");
  }
  const valid = record(value.workflow)
    && typeof value.workflow.id === "string"
    && typeof value.workflow.title === "string"
    && (value.workflow.description === undefined || typeof value.workflow.description === "string")
    && typeof value.run_name === "string"
    && typeof value.state === "string"
    && typeof value.stand_in === "boolean"
    && nullableNumber(value.charged_usd)
    && (value.elapsed_ms === undefined || (typeof value.elapsed_ms === "number" && value.elapsed_ms >= 0))
    && (value.recorded_at === undefined || utcTimestamp(value.recorded_at))
    && (value.estimate === null || isPrice(value.estimate))
    && record(value.inputs) && record(value.outputs)
    && Array.isArray(value.nodes) && value.nodes.every(node)
    && Array.isArray(value.artifacts) && value.artifacts.every((item) => artifact(item, apiBase))
    && strings(value.warnings)
    && (value.scopes === undefined || isWorkflowScopes(value.scopes))
    && (value.notes === undefined || isWorkflowNotes(value.notes))
    && (value.value_views === undefined || isValueViews(value.value_views))
    && (value.value_links === undefined || isValueLinks(value.value_links))
    && (!Array.isArray(value.notes) || value.notes.every((note) => note.scope_id === null || Array.isArray(value.scopes) && value.scopes.some((scope) => scope.id === note.scope_id)));
  if (!valid) throw new Error("The run response is incomplete or malformed.");
  return value as unknown as ViewerRun;
}

export async function readRun(signal?: AbortSignal, apiBase = "/api"): Promise<ViewerRun> {
  const response = await fetch(`${validateViewerApiBase(apiBase)}/run`, { signal, cache: "no-store" });
  if (!response.ok) throw new Error(`The run could not be read (HTTP ${response.status}).`);
  return parseViewerRun(await response.json(), apiBase);
}

export type ViewerView = GraphDocument | ViewerRun;

export function parseViewerView(value: unknown, apiBase = "/api"): ViewerView {
  validateViewerApiBase(apiBase);
  if (record(value) && (value.kind === "fx-graph-v1" || value.kind === "fx-graph-v2")) return parseGraph(value);
  return parseViewerRun(value, apiBase);
}

export async function readView(signal?: AbortSignal, apiBase = "/api"): Promise<ViewerView> {
  const response = await fetch(`${validateViewerApiBase(apiBase)}/view`, { signal, cache: "no-store" });
  if (!response.ok) throw new Error(`The workflow could not be read (HTTP ${response.status}).`);
  return parseViewerView(await response.json(), apiBase);
}

import { isPreviewDescriptor, parseGraph, type GraphDocument } from "./graph";
export * from "./graph";
export * from "./controller";
export * from "./canvas";
export * from "./layout";
export * from "./deck";
export * from "./ports";
export * from "./state-icon";
export * from "./navigation";
export * from "./scopes";
export * from "./observation";
export { elapsedLabel } from "./card";
export * from "./route";
export * from "./service";
export * from "./run-history";
export * from "./run-actions";
export * from "./export";
export * from "./export-controller";
export * from "./values";
export * from "./outputs";
export * from "./skip";
export * from "./presentation";
export * from "./viewer-page";
export * from "./model";
export * from "./model-view";
export * from "./external-file";
export * from "./files";

export * from "./notes";

export * from "./value-views";
export * from "./display";
