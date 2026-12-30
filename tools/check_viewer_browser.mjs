#!/usr/bin/env bun
/** Provider-free browser checks against the built viewer and the public client source.
 * bun --no-env-file run build:viewer
 * bun --no-env-file x playwright-core install chromium
 * bun --no-env-file run test:viewer:browser
 * FX_CHROMIUM_EXECUTABLE optionally selects an already installed Chromium.
 */
import assert from "node:assert/strict";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";

const root = fileURLToPath(new URL("../", import.meta.url));
const assets = resolve(root, "web/viewer/dist");
if (!await Bun.file(resolve(assets, "index.html")).exists()) throw new Error("Build the viewer first: bun --no-env-file run build:viewer");
const clientBuild = await Bun.build({ entrypoints: [resolve(root, "js/fx/src/viewer/client.ts")], target: "browser", format: "esm" });
assert.equal(clientBuild.success, true, String(clientBuild.logs));
const clientScript = await clientBuild.outputs[0].text();

// Synthetic recorded data: no author code, providers, credentials, or engine processes.
const instances = [1, 2, 3].map((take) => ({
  id: `prepare#${take}`, path: "sub.prepare", step: "sub.prepare", take: [1, take], uses: "./nodes.py#prepare",
  type: null, with: {}, routes: {}, state: "planned", identity: null, phase: 1, key: null,
  judges: null, judged_by: [], waiting_on: [], needs: [], reads: [], price: { low_usd: 0, high_usd: 0 },
}));
const plan = {
  kind: "fx-graph-v1", workflow: { id: "sample", title: "Sample", file: "workflows/sample.yaml" },
  instances, pending: [], problems: [], estimate: { low_usd: 0, high_usd: 0, ceiling_usd: null },
  scopes: [{ id: "scope:sub#1", parent: null, kind: "workflow", path: "sub", step: "sub", take: [1], title: "Imported workflow",
    source: null, ports: { inputs: {}, outputs: [] }, input_bindings: [], output_bindings: [], nodes: instances.map((node) => node.id), pending: [] }],
};
const run = {
  kind: "fx-viewer-run-v1", workflow: { id: "sample", title: "Sample" }, run_name: "recorded", state: "succeeded", stand_in: false,
  charged_usd: 0, estimate: null, inputs: {}, outputs: {}, artifacts: [], warnings: [], scopes: plan.scopes,
  nodes: instances.map((node) => ({
    id: node.id, path: node.path, step: node.step, take: node.take, title: `Prepare ${node.take.at(-1)}`, uses: node.uses,
    state: "succeeded", reads: [], with: Object.fromEntries(Array.from({ length: 25 }, (_, at) => [`field_${at}`, "synthetic value"])),
    outputs: {}, cache: null, error: null, duration_ms: 0,
  })),
};
const activePath = `/p/${"a".repeat(64)}/runs/${"c".repeat(64)}/`;
const planPath = `/p/${"a".repeat(64)}/plans/${"b".repeat(64)}/`;
const runId = "f".repeat(64);
const stablePath = `/p/${"a".repeat(64)}/run/${runId}/`;
const earlier = { attempt_number: 1, url: `/p/${"a".repeat(64)}/runs/${"d".repeat(64)}/`, state: "succeeded" };
const later = { attempt_number: 2, url: `/p/${"a".repeat(64)}/runs/${"e".repeat(64)}/`, state: "failed" };
let attempts = [earlier];
let latestAvailable = true;
const start = { kind: "fx-run-events-v1", event: "run_started", plan: "a".repeat(64), invocation_id: "first", offset_ms: 0 };
let activity = { active: true, state: "unfinished", events: [start] };
const requests = [];
const hostHtml = () => new Response("<!doctype html><title>Synthetic viewer host</title>", { headers: { "Content-Type": "text/html" } });
const server = Bun.serve({ hostname: "127.0.0.1", port: 0, async fetch(request) {
  const { pathname, searchParams } = new URL(request.url);
  requests.push({ method: request.method, pathname });
  if (request.method !== "GET") return new Response("Read only", { status: 405 });
  if (pathname === stablePath) return latestAvailable
    ? new Response(null, { status: 307, headers: { Location: attempts[0].url, "Cache-Control": "no-store" } })
    : new Response("Latest attempt unavailable", { status: 404 });
  const attempt = attempts.find(item => pathname.startsWith(item.url));
  if (attempt) {
    if (pathname === `${attempt.url}api/history`) return Response.json({
      kind: "fx-viewer-run-history-v1", run_id: runId, latest_url: stablePath, latest_available: latestAvailable,
      selected_attempt: attempt.attempt_number, attempts,
    });
    const view = { ...run, state: attempt.state, elapsed_ms: 32100 };
    if (attempt.url !== activePath) {
      if (pathname === `${attempt.url}api/view`) return Response.json(view);
      if (pathname === `${attempt.url}api/snapshot`) return Response.json({ kind: "fx-run-snapshot-v1", cursor: "fixture", plan, events: [], view });
    }
  }
  if (pathname.startsWith(activePath)) {
    const { active, state, events } = activity;
    const view = { ...run, state, run_name: "activity" };
    const headers = active ? { "x-fx-run-active": "1" } : {};
    const cursor = String(events.length);
    if (pathname.endsWith("/api/view")) return Response.json(view);
    if (pathname.endsWith("/api/snapshot")) return Response.json({ kind: "fx-run-snapshot-v1", cursor, plan, events, view }, { headers });
    if (pathname.endsWith("/api/events")) {
      const next = events.slice(Number(searchParams.get("after")));
      const watching = searchParams.get("plan") === start.plan
        && searchParams.get("invocation_id") === events.findLast((event) => event.event === "run_started").invocation_id;
      return Response.json({ kind: "fx-run-event-batch-v1", cursor, events: next, has_more: false }, { headers: watching && next.length === 0 ? headers : {} });
    }
  }
  if (pathname.endsWith("/api/view")) return Response.json(pathname.includes("/plans/") ? plan : run);
  if (pathname.endsWith("/api/viewer_config")) return Response.json({ display: { workflow_inputs: true, workflow_outputs: true, notes: true } });
  if (pathname.endsWith("/api/snapshot")) return Response.json({ kind: "fx-run-snapshot-v1", cursor: "fixture", plan, events: [], view: run });
  if (pathname.endsWith("/api/events")) return Response.json({ kind: "fx-run-event-batch-v1", cursor: "fixture", events: [], has_more: false });
  if (pathname.endsWith("/api/layout")) return new Response("No fixture report", { status: 404 });
  if (pathname === "/viewer-client.js") return new Response(clientScript, { headers: { "Content-Type": "text/javascript" } });
  if (pathname === "/host") return hostHtml();
  const asset = /\/(assets\/[^/]+|favicon(?:-active(?:-dim)?|-awaiting)?\.svg)$/.exec(pathname);
  return new Response(Bun.file(resolve(assets, asset?.[1] ?? "index.html")));
} });
const foreign = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: hostHtml });
const origin = server.url.origin;
const foreignOrigin = foreign.url.origin;
let browser;

/** Assert actual card geometry, including animated transforms, against the unobscured canvas. */
async function visibleCard(page, id) {
  await page.waitForFunction((id) => {
    const card = [...document.querySelectorAll("[data-node-id]")].find((node) => node.getAttribute("data-node-id") === `instance:${id}`);
    const pane = document.querySelector(".fx-canvas-pane");
    if (!card || !pane) return false;
    const box = card.getBoundingClientRect(), area = pane.getBoundingClientRect();
    const panel = document.querySelector(".fx-details")?.getBoundingClientRect();
    const list = document.querySelector(".fx-steps")?.getBoundingClientRect();
    const bar = document.querySelector(".fx-bar")?.getBoundingClientRect();
    return box.width > 0 && box.height > 0
      && box.left >= (list?.right ?? area.left) + 8 && box.right <= (panel?.left ?? area.right) - 8
      && box.top >= (bar?.bottom ?? area.top) + 8 && box.bottom <= area.bottom - 8;
  }, id, { timeout: 5000 });
}
async function ready(page, kind = "run") {
  await page.waitForFunction((kind) => {
    try { return window.fx_viewer.getContext().subject.kind === kind; } catch { return false; }
  }, kind);
  await page.getByRole("group", { name: "Workflow dependency canvas", exact: true }).waitFor();
}
function waitForIcon(page, name) {
  return page.waitForFunction((name) => {
    const link = document.querySelector('link[rel="icon"]');
    return new URL(link.href).pathname.split("/").at(-1) === name && link.href;
  }, name, { polling: 50 });
}

try {
  browser = await chromium.launch({ headless: true, ...(process.env.FX_CHROMIUM_EXECUTABLE ? { executablePath: process.env.FX_CHROMIUM_EXECUTABLE } : {}) });
  const context = await browser.newContext({ viewport: { width: 600, height: 650 }, reducedMotion: "no-preference" });
  context.setDefaultTimeout(10_000);
  context.setDefaultNavigationTimeout(10_000);
  const pageErrors = [];
  const consoleErrors = [];
  context.on("page", (page) => {
    page.on("pageerror", (error) => pageErrors.push(error.message));
    page.on("console", (message) => {
      if (message.type() !== "error" || message.text().includes("404")) return;
      const url = message.location().url;
      if (message.text().includes("503") && (url.endsWith("/api/history") || url.endsWith("/api/control"))) return;
      consoleErrors.push(message.text());
    });
  });
  await context.route("**/*", (route) => [origin, foreignOrigin].includes(new URL(route.request().url()).origin) ? route.continue() : route.abort());
  const host = await context.newPage();
  await host.goto(`${origin}/host`);
  const recognition = await host.evaluate(async (html) => {
    const { isFxViewerDocument } = await import("/viewer-client.js");
    const shell = new DOMParser().parseFromString(html, "text/html");
    const marker = shell.head.querySelector('meta[name="application-name"]');
    const initial = isFxViewerDocument(shell);
    marker.setAttribute("data-grida-fx-viewer", "2");
    const unknownVersion = isFxViewerDocument(shell);
    marker.removeAttribute("data-grida-fx-viewer");
    return { initial, unknownVersion, nameOnly: isFxViewerDocument(shell), host: isFxViewerDocument(document) };
  }, await Bun.file(resolve(assets, "index.html")).text());
  assert.deepEqual(recognition, { initial: true, unknownVersion: false, nameOnly: false, host: false });
  console.log("ok   SDK recognizes the built viewer head before scripts run, independently of its port");
  const firstPopup = host.waitForEvent("popup");
  await host.evaluate(() => { window.first = window.open("/"); });
  const page = await firstPopup;
  const secondPopup = host.waitForEvent("popup");
  await host.evaluate(() => { window.second = window.open("/"); });
  const other = await secondPopup;
  await Promise.all([ready(page), ready(other)]);
  assert.equal(await page.title(), "Run · Sample · recorded · FX Viewer");
  const description = page.locator('head meta[name="description"]');
  assert.equal(await description.getAttribute("content"), "Inspect run recorded for Sample.");
  await host.evaluate(async () => {
    const { ViewerClient } = await import("/viewer-client.js");
    window.Client = ViewerClient;
    window.client = new ViewerClient({ targetWindow: window.first, origin: location.origin, timeoutMs: 1000 });
    window.updates = [];
    window.unsubscribe = await window.client.subscribe((context) => window.updates.push(context));
  });

  // New details must be committed and measured before the first reveal in a narrow pane.
  const revealed = await host.evaluate(() => window.client.present({ action: "reveal_instance", instance_id: "prepare#2" }));
  assert.equal(revealed.scope_id, "scope:sub#1");
  assert.deepEqual(revealed.selection.take, [1, 2]);
  await visibleCard(page, "prepare#2");
  assert.equal((await other.evaluate(() => window.fx_viewer.getContext())).selection, null);
  console.log("ok   narrow-pane reveal measures new details and selects the exact take independently");

  await page.getByRole("button", { name: "Steps", exact: true }).click();
  await host.evaluate(() => window.client.present({ action: "reveal_instance", instance_id: "prepare#1" }));
  assert.equal(await page.locator(".fx-steps").count(), 0);
  await visibleCard(page, "prepare#1");

  // A person's selection updates the host; an open grid remains open when a member is revealed.
  await page.getByRole("button", { name: "Close details", exact: true }).click();
  await host.waitForFunction(() => window.updates.length >= 3 && window.updates.at(-1).selection === null);
  // Arrow keys inspect the exact takes of the current workflow, even in a closed deck.
  const take = () => page.evaluate(() => window.fx_viewer.getContext().selection?.take);
  const camera = () => page.locator(".fx-canvas > svg > g").evaluate((node) => node.style.transform);
  await page.keyboard.press("ArrowRight");
  assert.deepEqual(await take(), [1, 1]);
  await visibleCard(page, "prepare#1");
  // Leave room for all three offsets of the stack to fit beside the panel.
  await page.setViewportSize({ width: 1024, height: 650 });
  const firstCamera = await camera();
  await page.keyboard.down("ArrowRight");
  assert.deepEqual(await take(), [1, 2]);
  await page.keyboard.down("ArrowRight"); // Held key.
  assert.deepEqual(await take(), [1, 3]);
  await page.keyboard.up("ArrowRight");
  await page.keyboard.press("ArrowRight");
  assert.deepEqual(await take(), [1, 3]);
  assert.equal(await camera(), firstCamera);
  assert.equal(await page.locator(".fx-deck-bar").isVisible(), false);
  assert.equal(await page.locator(".fx-details h2").innerText(), "Prepare 3");
  await page.locator('[data-node-id="instance:prepare#3"]').focus();
  await page.keyboard.press("ArrowLeft");
  assert.deepEqual(await take(), [1, 2]);
  assert.equal(await page.locator(".fx-canvas:focus-within").count(), 1);
  await page.keyboard.press("Shift+ArrowLeft");
  await page.locator(".fx-details-close").focus();
  await page.keyboard.press("ArrowLeft");
  assert.deepEqual(await take(), [1, 2]);
  await page.keyboard.press("Escape");
  await page.keyboard.press("ArrowLeft");
  assert.deepEqual(await take(), [1, 3]);
  await page.keyboard.press("ArrowLeft");
  assert.deepEqual(await take(), [1, 2]);
  await page.keyboard.press("Escape");
  assert.equal(await take(), undefined);
  await page.setViewportSize({ width: 600, height: 650 });
  console.log("ok   arrows inspect collapsed takes in both directions, preserving camera and widget keys");

  // Restacking repeated groups also reparents their notes.
  const grouped = await context.newPage();
  const scopes = instances.map((node, index) => ({ ...plan.scopes[0], id: `scope:sub#${index + 1}`,
    kind: "group", take: [index + 1], nodes: [node.id] }));
  const notes = scopes.map(({ id }) => ({ id: `note:${id}:guide`, name: "guide", scope_id: id, about: null, format: "text", text: "Guide" }));
  const view = { ...run, scopes, notes };
  await grouped.route("**/api/view", route => route.fulfill({ json: view }));
  await grouped.route("**/api/snapshot", route => route.fulfill({ json: { kind: "fx-run-snapshot-v1", cursor: "fixture", plan: { ...plan, scopes, notes }, events: [], view } }));
  await grouped.goto(origin);
  await ready(grouped);
  await grouped.locator('[data-note-id="note:scope:sub#3:guide"]').focus();
  assert.equal(await grouped.locator(".fx-canvas-note:focus").count(), 1);
  await grouped.keyboard.press("ArrowRight");
  assert.deepEqual(await grouped.evaluate(() => window.fx_viewer.getContext().selection?.take), [1, 1]);
  assert.equal(await grouped.locator(".fx-canvas:focus-within").count(), 1);
  await grouped.close();
  console.log("ok   inspecting another group keeps focus in the canvas when its notes are restacked");

  await page.locator(".fx-deck-badge").click();
  assert.equal(await page.locator(".fx-deck-bar").isVisible(), true);
  await page.mouse.move(50, 500);
  await page.mouse.wheel(3000, 3000);
  await page.waitForFunction(() => document.querySelector('[data-node-id="instance:prepare#3"]').getBoundingClientRect().bottom < 0);
  await host.evaluate(() => window.client.present({ action: "reveal_instance", instance_id: "prepare#3" }));
  await visibleCard(page, "prepare#3");
  assert.equal(await page.locator(".fx-deck-bar").isVisible(), true);
  console.log("ok   an expanded-deck member is revealed at its grid position after panning away");

  await page.locator(".fx-canvas").focus();
  await page.keyboard.press("ArrowLeft");
  assert.deepEqual(await take(), [1, 2]);
  await visibleCard(page, "prepare#2");
  assert.equal(await page.locator(".fx-deck-bar").isVisible(), true);
  assert.equal(await page.locator(".fx-canvas:focus").count(), 1);
  const before = await camera();
  await host.evaluate(() => window.client.present({ action: "clear_selection" }));
  assert.equal(await camera(), before);
  assert.equal((await page.evaluate(() => window.fx_viewer.getContext())).selection, null);
  const refusal = await host.evaluate(async () => {
    try { await window.client.present({ action: "reveal_instance", instance_id: "missing" }); } catch (error) { return error.code; }
  });
  assert.equal(refusal, "not_found");
  assert.equal(await camera(), before);
  const fitted = await host.evaluate(() => window.client.present({ action: "fit" }));
  assert.equal(fitted.selection, null);
  await host.evaluate(() => window.client.present({ action: "open_scope", scope_id: null }));
  await host.evaluate(() => { window.unsubscribe(); window.client.dispose(); });
  console.log("ok   clear selection preserves the camera; unknown targets refuse; fit and root navigation apply");

  await page.reload();
  await ready(page);
  const fresh = await host.evaluate(async () => {
    const client = new window.Client({ targetWindow: window.first, origin: location.origin });
    const context = await client.getContext(); client.dispose(); return context;
  });
  assert.equal(fresh.selection, null);
  await page.goto(origin + planPath);
  await ready(page, "plan");
  assert.equal(await page.title(), "Plan · Sample · FX Viewer");
  assert.equal(await description.getAttribute("content"), "Inspect the execution plan for Sample.");
  const scoped = await page.evaluate(() => window.fx_viewer.getContext());
  assert.equal(scoped.subject.reference.entry_id, "b".repeat(64));
  console.log("ok   reload supports a fresh client and a scoped plan exposes its recorded reference");

  const activePage = await context.newPage();
  await activePage.goto(origin + activePath);
  await ready(activePage);
  await Promise.all([
    waitForIcon(other, "favicon.svg"),
    waitForIcon(page, "favicon.svg"),
    waitForIcon(activePage, "favicon-active.svg"),
  ]);
  const dim = await waitForIcon(activePage, "favicon-active-dim.svg");
  assert.equal(await dim.jsonValue(), origin + activePath + "favicon-active-dim.svg");
  const frame = await activePage.request.get(await dim.jsonValue());
  assert.match(frame.headers()["content-type"], /^image\/svg\+xml\b/);
  assert.match(await frame.text(), /prefers-color-scheme: dark/);

  await activePage.emulateMedia({ reducedMotion: "reduce" });
  await waitForIcon(activePage, "favicon-active.svg");
  await activePage.evaluate(() => {
    window.iconChanges = [];
    const icon = document.querySelector('link[rel="icon"]');
    new MutationObserver(() => window.iconChanges.push(icon.href)).observe(icon, { attributeFilter: ["href"] });
  });
  // Span two possible frame changes while Chrome still observes the live record.
  await activePage.waitForTimeout(1400);
  assert.deepEqual(await activePage.evaluate(() => window.iconChanges), []);

  activity.active = false;
  await waitForIcon(activePage, "favicon.svg");
  activity.active = true;
  await waitForIcon(activePage, "favicon-active.svg");
  await activePage.emulateMedia({ reducedMotion: "no-preference" });
  await waitForIcon(activePage, "favicon-active-dim.svg");
  activity = { active: true, state: "pausing", events: [...activity.events, { ...start, event: "pause_requested", source: "cli" }] };
  const runBar = activePage.getByRole("navigation", { name: "Workflow location" });
  await runBar.getByText("pausing", { exact: true }).waitFor();
  await activePage.waitForFunction(() => document.title.startsWith("Pausing ·"));
  if (process.env.FX_VIEWER_PAUSING_SCREENSHOT)
    await activePage.screenshot({ path: process.env.FX_VIEWER_PAUSING_SCREENSHOT });
  activity.active = false;
  await runBar.getByText("unfinished", { exact: true }).waitFor();
  assert.equal(await runBar.getByText("paused", { exact: true }).count(), 0);
  activity = { active: true, state: "unfinished", events: [...activity.events, { ...start, invocation_id: "recovered" }] };
  await waitForIcon(activePage, "favicon-active-dim.svg");
  const recovered = { ...start, invocation_id: "recovered" };
  activity = { active: false, state: "paused", events: [...activity.events,
    { ...recovered, event: "pause_requested", source: "cli" }, { ...recovered, event: "run_paused", charged_usd: 0, outputs: {} }] };
  await runBar.getByText("paused", { exact: true }).waitFor();
  await activePage.waitForFunction(() => document.title.startsWith("Paused ·"));
  await waitForIcon(activePage, "favicon.svg");
  if (process.env.FX_VIEWER_PAUSED_SCREENSHOT)
    await activePage.screenshot({ path: process.env.FX_VIEWER_PAUSED_SCREENSHOT });
  const continued = { ...start, invocation_id: "continued" };
  activity = { active: true, state: "unfinished", events: [...activity.events, continued] };
  await waitForIcon(activePage, "favicon-active-dim.svg");
  await runBar.getByText("unfinished", { exact: true }).waitFor();
  activity = { active: false, state: "succeeded", events: [...activity.events, { ...continued, event: "run_finished", ok: true }] };
  await waitForIcon(activePage, "favicon.svg");
  activity = { active: true, state: "unfinished", events: [...activity.events, { ...start, invocation_id: "resumed" }] };
  await waitForIcon(activePage, "favicon-active-dim.svg");
  await activePage.evaluate(() => {
    addEventListener("pagehide", () => {
      sessionStorage.setItem("icon_on_exit", document.querySelector('link[rel="icon"]').href);
    }, { once: true });
  });
  await activePage.goto(origin + planPath);
  await ready(activePage, "plan");
  await waitForIcon(activePage, "favicon.svg");
  assert.equal(await activePage.evaluate(() => sessionStorage.getItem("icon_on_exit")), origin + activePath + "favicon.svg");
  await activePage.close();
  console.log("ok   active tab pulses beside a completed run and plan; reduced motion, owner loss, pause, completion, resume and navigation");

  const pinned = await context.newPage();
  await pinned.setViewportSize({ width: 360, height: 650 });
  await pinned.goto(origin + stablePath);
  assert.equal(pinned.url(), origin + earlier.url);
  await ready(pinned);
  const historyToggle = pinned.getByRole("button", { name: "Attempt 1, run history" });
  await historyToggle.focus();
  await historyToggle.press("Enter");
  const panel = pinned.getByRole("complementary", { name: "Attempt history" });
  await panel.waitFor();
  assert.equal(await panel.getByRole("heading").evaluate(node => node === document.activeElement), true);
  assert.equal(await panel.getByRole("link", { name: /Attempt 1/ }).getAttribute("aria-current"), "page");
  assert.equal(await historyToggle.evaluate((button) => button.getBoundingClientRect().right <= button.closest("nav").getBoundingClientRect().right), true);
  attempts = [later, earlier];
  await panel.getByRole("link", { name: /Attempt 2 Latest failed/ }).waitFor();
  assert.equal(pinned.url(), origin + earlier.url);
  await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin });
  await panel.getByRole("button", { name: "Copy run link" }).click();
  await panel.getByRole("button", { name: "Copied" }).waitFor();
  assert.equal(await pinned.evaluate(() => navigator.clipboard.readText()), origin + stablePath);

  const latestPage = await context.newPage();
  await latestPage.goto(origin + stablePath);
  assert.equal(latestPage.url(), origin + later.url);
  const latestToggle = latestPage.getByRole("button", { name: "Attempt 2, run history" });
  await latestToggle.click();
  const latestPanel = latestPage.getByRole("complementary", { name: "Attempt history" });
  assert.equal(await latestPanel.getByRole("link", { name: /Attempt 1/ }).getAttribute("href"), earlier.url);
  if (process.env.FX_VIEWER_HISTORY_SCREENSHOT) await latestPage.screenshot({ path: process.env.FX_VIEWER_HISTORY_SCREENSHOT });
  await latestPanel.getByRole("link", { name: /Attempt 1/ }).click();
  assert.equal(latestPage.url(), origin + earlier.url);
  await latestPage.close();

  attempts = [earlier];
  latestAvailable = false;
  await panel.getByText("Latest attempt unavailable", { exact: true }).waitFor();
  assert.equal(await panel.getByRole("button", { name: "Copy run link" }).count(), 0);
  await pinned.keyboard.press("Escape");
  assert.equal(await historyToggle.getAttribute("aria-expanded"), "false");
  assert.equal(await historyToggle.evaluate(button => button === document.activeElement), true);
  await pinned.close();
  console.log("ok   stable links open the newest attempt while exact pages stay pinned and offer keyboard-accessible history");

  const controlled = await context.newPage();
  await controlled.setViewportSize({ width: 360, height: 650 });
  const sourceAttempt = { ...earlier, url: activePath, state: "unfinished" };
  attempts = [sourceAttempt];
  latestAvailable = true;
  const activeActions = { pause: true, resume: false, rerun: false, cancel: true };
  const pausedActions = { pause: false, resume: true, rerun: true, cancel: false };
  let control = { kind: "fx-viewer-run-control-v1", attempt_number: 1, invocation_id: "1".repeat(16), actions: activeActions };
  activity = { active: true, state: "unfinished", events: [{ ...start, invocation_id: control.invocation_id }] };
  const actionRequests = [];
  const acceptedAction = (fields = {}) => ({ kind: "fx-viewer-run-action-v1", outcome: "accepted", message: "Action accepted.", ...fields });
  let rerunCount = 0;
  let controlReads = 0;
  await controlled.route(/\/api\/control(?:\/[a-z]+)?$/, async route => {
    const request = route.request();
    if (request.method() === "GET") {
      if (++controlReads === 1) return route.fulfill({ status: 503 });
      return route.fulfill({ json: control });
    }
    const pathname = new URL(request.url()).pathname;
    const verb = pathname.split("/").at(-1);
    actionRequests.push({ pathname, body: request.postDataJSON(), header: await request.headerValue("X-FX-Action") });
    if (verb === "pause") {
      activity = { ...activity, state: "pausing", events: [...activity.events,
        { ...start, invocation_id: control.invocation_id, event: "pause_requested", source: "viewer" }] };
      control = { ...control, actions: { ...activeActions, pause: false } };
      return route.fulfill({ json: acceptedAction({ message: "Pause requested." }) });
    }
    if (verb === "resume") {
      control = { ...control, invocation_id: "2".repeat(16), actions: activeActions };
      activity = { active: true, state: "unfinished", events: [...activity.events, { ...start, invocation_id: control.invocation_id }] };
      return route.fulfill({ json: acceptedAction({ message: "Attempt resumed.", url: activePath }) });
    }
    if (verb === "cancel") {
      control = { ...control, actions: { ...pausedActions, resume: false } };
      sourceAttempt.state = "cancelled";
      activity = { ...activity, state: "cancelled", active: false, events: [...activity.events,
        { ...start, invocation_id: control.invocation_id, event: "run_cancelled" }] };
      return route.fulfill({ json: acceptedAction({ message: "Cancellation requested." }) });
    }
    rerunCount += 1;
    if (rerunCount === 1) return route.fulfill({ json: acceptedAction({
      outcome: "refused", message: "Rerun requires current spending approval.", cli_command: "grida fx rerun review --live --max-usd USD",
    }) });
    if (rerunCount === 2) return route.fulfill({ json: acceptedAction({
      outcome: "unknown", message: "FX could not confirm the request.",
    }) });
    attempts = [later, sourceAttempt];
    return route.fulfill({ json: acceptedAction({ message: "New attempt started.", url: later.url }) });
  });
  await controlled.goto(origin + activePath);
  await ready(controlled);
  const actionsToggle = controlled.getByRole("button", { name: "Run actions", exact: true });
  await actionsToggle.press("Enter");
  const actionsPanel = controlled.locator("#fx-run-actions");
  await actionsPanel.getByRole("heading", { name: "Run actions" }).waitFor();
  assert.equal(await actionsPanel.getByRole("heading").evaluate(node => node === document.activeElement), true);
  assert.equal(await actionsToggle.evaluate(button => button.getBoundingClientRect().right <= button.closest("nav").getBoundingClientRect().right), true);
  await actionsPanel.getByRole("button", { name: "Pause", exact: true }).click();
  await actionsPanel.getByRole("status").filter({ hasText: "Pause requested." }).waitFor();
  const controlledBar = controlled.getByRole("navigation", { name: "Workflow location" });
  await controlledBar.getByText("pausing", { exact: true }).waitFor();
  activity = { active: false, state: "paused", events: [...activity.events,
    { ...start, invocation_id: control.invocation_id, event: "run_paused", charged_usd: 0, outputs: {} }] };
  control = { ...control, actions: pausedActions };
  await controlledBar.getByText("paused", { exact: true }).waitFor();
  await actionsPanel.getByRole("button", { name: "Resume", exact: true }).waitFor();
  if (process.env.FX_VIEWER_ACTIONS_SCREENSHOT) await controlled.screenshot({ path: process.env.FX_VIEWER_ACTIONS_SCREENSHOT });
  await actionsPanel.getByRole("button", { name: "Resume", exact: true }).click();
  await actionsPanel.getByRole("status").filter({ hasText: "Attempt resumed." }).waitFor();
  assert.equal(controlled.url(), origin + activePath);
  const cancelRun = actionsPanel.getByRole("button", { name: "Cancel run", exact: true });
  const cancelDialog = controlled.getByRole("dialog", { name: "Cancel this run?", exact: true });
  const confirmCancel = cancelDialog.getByRole("button", { name: "Cancel run", exact: true });
  await cancelRun.click();
  await cancelDialog.waitFor();
  assert.equal(await cancelDialog.evaluate(dialog => dialog.matches(":modal")), true);
  assert.equal(actionRequests.length, 2);
  await controlled.keyboard.press("Escape");
  await cancelDialog.waitFor({ state: "hidden" });
  assert.equal(await cancelRun.evaluate(node => node === document.activeElement), true);
  assert.equal(actionRequests.length, 2);
  await cancelRun.click();
  await cancelDialog.waitFor();
  control = { ...control, invocation_id: "3".repeat(16) };
  await cancelDialog.getByRole("alert").waitFor();
  assert.equal(await confirmCancel.isEnabled(), false);
  await cancelDialog.getByRole("button", { name: "Back" }).click();
  await cancelDialog.waitFor({ state: "hidden" });
  await actionsPanel.getByRole("status").waitFor();
  assert.equal(await cancelRun.isEnabled(), false);
  assert.equal(actionRequests.length, 2);
  activity = { ...activity, events: [...activity.events, { ...start, invocation_id: control.invocation_id }] };
  await cancelRun.click();
  await cancelDialog.waitFor();
  await confirmCancel.click();
  await cancelDialog.waitFor({ state: "hidden" });
  await controlledBar.getByText("cancelled", { exact: true }).waitFor();

  const observer = await context.newPage();
  let historyReads = 0;
  await observer.route("**/api/history", route => ++historyReads === 1 ? route.fulfill({ status: 503 }) : route.continue());
  await observer.goto(origin + activePath);
  await ready(observer);
  await observer.getByRole("button", { name: "Run history", exact: true }).click();
  const observedHistory = observer.getByRole("complementary", { name: "Attempt history" });
  const observedSource = observedHistory.getByRole("link", { name: /Attempt 1/ });
  await observedSource.waitFor();
  assert.equal(await observedSource.getAttribute("aria-current"), "page");

  const rerunWorkflow = actionsPanel.getByRole("button", { name: "Rerun workflow", exact: true });
  const rerunDialog = controlled.getByRole("dialog", { name: "Rerun this workflow?", exact: true });
  const confirmRerun = rerunDialog.getByRole("button", { name: "Rerun workflow", exact: true });
  await rerunWorkflow.click();
  await rerunDialog.getByText(/\battempt 1\b/i).waitFor();
  assert.equal(await rerunDialog.evaluate(dialog => dialog.matches(":modal")), true);
  if (process.env.FX_VIEWER_CONFIRMATION_SCREENSHOT) await controlled.screenshot({ path: process.env.FX_VIEWER_CONFIRMATION_SCREENSHOT });
  assert.equal(actionRequests.length, 3);
  await confirmRerun.click();
  await rerunDialog.getByRole("alert").filter({ hasText: "Rerun requires current spending approval." }).waitFor();
  await rerunDialog.getByText("grida fx rerun review --live --max-usd USD", { exact: true }).waitFor();
  assert.equal(controlled.url(), origin + activePath);
  await rerunDialog.getByRole("button", { name: "Back" }).click();
  await rerunDialog.waitFor({ state: "hidden" });
  assert.equal(await rerunWorkflow.evaluate(node => node === document.activeElement), true);
  await rerunWorkflow.press("Enter");
  await rerunDialog.waitFor();
  await confirmRerun.click();
  await rerunDialog.getByRole("alert").filter({ hasText: "FX could not confirm the request." }).waitFor();
  await controlled.keyboard.press("Escape");
  await rerunDialog.waitFor({ state: "hidden" });
  await rerunWorkflow.click();
  const retry = rerunDialog.getByRole("button", { name: "Retry request" });
  await retry.waitFor();
  assert.equal(controlled.url(), origin + activePath);
  await Promise.all([controlled.waitForURL(origin + later.url), retry.click()]);
  await ready(controlled);
  await controlledBar.getByText("failed", { exact: true }).waitFor();
  await controlled.getByRole("button", { name: "Attempt 2, run history" }).waitFor();
  await observedHistory.getByRole("link", { name: /Attempt 2 Latest failed/ }).waitFor();
  assert.equal(observer.url(), origin + activePath);
  assert.deepEqual(actionRequests.map(({ pathname, header }) => [pathname, header]),
    ["pause", "resume", "cancel", "rerun", "rerun", "rerun"].map(verb => [`${activePath}api/control/${verb}`, verb]));
  assert.deepEqual(actionRequests.map(({ body }) => body.invocation_id), ["1", "1", "3", "3", "3", "3"].map(value => value.repeat(16)));
  assert(actionRequests[1].body.request_id);
  assert(actionRequests[4].body.request_id);
  assert.equal(actionRequests[4].body.request_id, actionRequests[5].body.request_id);
  await controlled.goBack();
  await controlled.waitForURL(origin + activePath);
  await ready(controlled);
  await controlledBar.getByText("cancelled", { exact: true }).waitFor();
  await observer.close();
  await controlled.close();
  console.log("ok   modal run confirmations protect exact invocation targets and restore focus; rerun opens the result in the initiating tab");

  const authored = 'Prepare the "before" & "after" frames.';
  await page.route("**/plans/*/api/view", (route) => route.fulfill({ json: {
    ...plan, workflow: { ...plan.workflow, description: authored },
  } }));
  await page.reload();
  await ready(page, "plan");
  assert.equal(await description.getAttribute("content"), authored);

  await page.route(/\/api\/(?:view|catalog)$/, (route) => route.fulfill({ json: {
    kind: "fx-service-index-v1", project_id: "a".repeat(64), title: "Studio", entries: [],
  } }));
  await page.goto(origin);
  await page.waitForFunction(() => document.title === "Project · Studio · FX Viewer");
  assert.equal(await description.getAttribute("content"), "Browse workflow plans and runs in the local FX viewer.");
  const destination = `${foreignOrigin}/from-viewer`;
  const navigation = page.waitForRequest(destination);
  await page.evaluate((url) => location.assign(url), destination);
  assert.equal(await (await navigation).headerValue("referer"), null);
  console.log("ok   viewer titles, workflow descriptions, fallbacks and referrer-free navigation");

  const outsider = await context.newPage();
  await outsider.goto(`${foreignOrigin}/`);
  const popup = outsider.waitForEvent("popup");
  await outsider.evaluate((origin) => { window.viewer = window.open(origin); }, origin);
  const viewer = await popup;
  await ready(viewer);
  await outsider.evaluate(async ({ code, origin }) => {
    const { ViewerClient } = await import(`data:text/javascript;base64,${btoa(code)}`);
    window.client = new ViewerClient({ targetWindow: window.viewer, origin, timeoutMs: 500 });
  }, { code: clientScript, origin });
  const probe = () => outsider.evaluate(async () => {
    try { return (await window.client.getContext()).subject.kind; } catch (error) { return error.code; }
  });
  assert.equal(await probe(), "timeout");
  await viewer.evaluate((origin) => { window.revoke = window.fx_viewer.allowHost(window.opener, origin); }, foreignOrigin);
  assert.equal(await probe(), "run");
  await viewer.evaluate(() => window.revoke());
  assert.equal(await probe(), "timeout");
  await outsider.evaluate(() => window.client.dispose());
  assert.deepEqual(pageErrors, []);
  assert.deepEqual(consoleErrors, []);
  assert(requests.every((request) => request.method === "GET"), "Presentation must not write through the HTTP API");
  console.log("ok   cross-origin refusal, explicit grant and revocation; no page errors or HTTP writes");
} finally {
  try { await browser?.close(); }
  finally { server.stop(true); foreign.stop(true); }
}
