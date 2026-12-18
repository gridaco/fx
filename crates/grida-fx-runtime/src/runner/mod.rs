//! One run invocation (spec/store.md §8; spec/protocol.md §5.3; spec/schemas/fx-run-events-v1).
//!
//! [`run`] is synchronous and runs on the command's thread, which owns the planner (the core is
//! not `Send`). Instances run as tokio tasks ([`dispatch::dispatch`]) on the engine's runtime and
//! report back over a channel the loop waits on with `blocking_recv`.
//!
//! Before anything is written, in order (each is [`RunError::Refused`], printed `refused:
//! <message>`, exit 1):
//! 1. the plan has problems: `the plan is refused:` and one `<where>: <message>` line each;
//! 2. a live run without a ceiling (docs/wg/overview.md, decision 5): `a live run needs a
//!    ceiling: pass --max-usd, or set budget.max_usd in the workflow or in fx.yaml`. A plan
//!    priced at $0 whose calls are all on providers that bill the user's own plan (their adapters
//!    say so: `Billing::Plan`, the user's Codex) runs without one, under a
//!    ceiling of $0, and its ledger admits no other provider;
//! 3. a tool a live instance declares is not installed: `a program the run needs is not
//!    installed:` and one line per tool, sorted: `<name> (for <steps, sorted, ", ">): install it,
//!    or set GRIDA_FX_TOOL_<NAME>`;
//! 4. another invocation holds the folder's lock (`folder::RunFolder::lock`); 5. the folder holds
//!    another plan (`folder::check_plan`, read once the lock is held, so no invocation can write
//!    `plan.json` in between), or its `events.jsonl` holds an event of another plan:
//!    `<folder> holds a run of another workflow or other inputs; choose a new folder`; 6. the
//!    folder holds a run of the other mode, a stand-in run resumed without a stand-in or the
//!    reverse (`folder::check_mode`, right after `check_plan`; spec/store.md §8 "Stand-in
//!    runs").
//!
//! Then: read the earlier events (`events::read_events_noting`: a torn tail is cut off, with a
//! note on stderr, `note: <folder>/events.jsonl ended in a line an earlier invocation did not
//! finish writing; it was left out`); remove what killed invocations left behind
//! (`RunFolder::sweep`, `Store::sweep`); write `plan.json` once (`folder::plan_document`); replay
//! finished steps into `planner.results` ([`replay::replay`]); open the event log; build the
//! ledger (ceiling = the plan's, or $0 for a run on the user's plan) and replay it; emit `run_started {workflow, resumed, ceiling_usd,
//! charged_usd, estimate, stand_in?}` (`resumed`: there were earlier events; `estimate` the fresh
//! plan's; `stand_in: true` only when the engine has a stand-in, which `plan.json` records too).
//! A stand-in run's store, every lookup and every record included, is the stand-in store the
//! engine was opened on.
//! The ledger finds the step budgets of earlier holds in the expansion with the replayed results
//! (the plan's own expansion when that expansion fails), so run-time instances keep their scopes.
//!
//! The loop, until nothing runs and nothing can start:
//! - expand again with every result so far (`grida_fx_core::expand::expand`); run-time problems
//!   emit one `problem` each and stop the run: `a value the run produced breaks the workflow:
//!   <where>: <message>`; running tasks are cancelled (their attempts settle);
//! - settle instances that will never run ([`schedule::settle`]): blocked → failed result and
//!   `node_skipped {reason, blocked: true}`; failed by an assertion → `node_failed {error}`; a
//!   succeeded one a run-time assertion has since failed ([`schedule::overturned`]) → failed,
//!   `node_failed {error}`; then expand again, so what reads them settles in turn. A running
//!   instance whose assertion fails is stopped (its own cancellation, no `run_cancelled`) and
//!   gets `node_failed {error}` with the assertion's message once its dispatch reports;
//! - the phase gate ([`schedule::Gate`]): `phase_planned` per phase as it is reached; with
//!   `--yes-up-to`, a phase after the first whose worst case takes the run past it stops the run
//!   once nothing runs: `phase <p> may cost up to $<high, 2 places>, which takes the run past
//!   --yes-up-to <amount as JCS number>; approve it with a higher --yes-up-to`; while it holds,
//!   nothing new starts, and it is checked again after each completion;
//! - dispatch every ready instance ([`schedule::ready`]) in listing order; an instance whose job
//!   cannot be made (`executor::InstanceJob::from_instance`) fails at once with that sentence
//!   (`node_failed {error}`, no `node_started`);
//! - wait for one completion, a stop, or cancellation (Ctrl-C or SIGTERM:
//!   [`crate::engine::Cancel`]; nothing new starts after it). A completion's `stop`
//!   (`dispatch::Done::stop`) stops the run like a run-time problem: one `problem {where:
//!   <instance id>, message: <stop>}`, and `stopped` is that message. When the run stops, what
//!   still runs is cancelled and waited for; a dispatch that finished anyway keeps its result.
//!   In a stand-in run, the answerer going away while something runs
//!   ([`crate::stand_in::StandIn::lost`]) stops the run the same way: one `problem {where:
//!   stand_in, message: the stand-in answerer exited}`, and `stopped` is that message.
//!   An event that any part of the run could not write (`EventLog::fault`) is an engine fault.
//!
//! After the loop: expand once more; the declared outputs; `incomplete` when stopped, when an
//! output is still pending, or when a planned instance never ran (each named in a `problem`
//! event, `{where: <path>, message: never ran: it waits on <ids, ", ">}`, or `never ran` when it
//! waits on no step, only when the run was not stopped: a stopped run leaves work undone on
//! purpose); `ok` when this invocation failed nothing and is not incomplete; `failed` lists
//! what it failed in the expansion's listing order, never in completion order; place
//! `outputs/` (a file that cannot be placed is a `problem {where: outputs.<name>}` and stops the
//! run with `cannot place <folder>/<path>: <reason>`). Before that publication, wait until no
//! paid call of the invocation runs (`Services::calls_settled`: a step that ran past its timeout,
//! or whose host exited, may have left one in flight, which completes and settles), then
//! serialize finalization with cancellation acceptance; emit `run_finished`, whose
//! `charged_usd` therefore counts every attempt sent. Cancellation instead:
//! running tasks are told to stop (`$/cancel`, a host killed 5 seconds later), the calls in
//! flight end and settle their holds in full, then
//! `run_cancelled {reason: "interrupted", charged_usd}` is emitted, no outputs are placed, and
//! the outcome says `cancelled` (exit 130), with `ok: false`, `incomplete: true`, no `stopped`
//! and no outputs. An engine fault after the folder was locked (an
//! expansion that fails, an event that cannot be written) cancels what runs, waits for its paid
//! calls to settle, writes `problem {where: <workflow id>}` and `run_finished {ok: false,
//! incomplete: true, stopped: <fault>}` where it still can, and is returned as
//! [`RunError::Fatal`]. The host pool is shut down whatever happened.

mod awaiting;
pub mod dispatch;
pub mod replay;
pub mod schedule;

use crate::engine::{Cancel, Engine, Services};
use crate::events::{Event, EventLog};
use crate::executor::InstanceJob;
use crate::folder::RunFolder;
use crate::ledger::{Ledger, Scopes};
use crate::run_control::{CancelSource, RunControl};
use crate::stand_in::ANSWERER_EXITED;
use crate::store::Store;
use dispatch::Done;
use grida_fx_core::Error;
use grida_fx_core::error::{ErrorKind, Problem, io_reason, unique};
use grida_fx_core::expand::{ExpandEnv, Expansion, Instance, ResultStatus, State};
use grida_fx_core::host::{NodeHost, ResultCache};
use grida_fx_core::money::Usd;
use grida_fx_core::plan::Plan;
use grida_fx_core::plan::output::pending_document;
use grida_fx_core::project::Planner;
use grida_fx_core::val::Val;
use indexmap::IndexMap;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::{mpsc, watch};

/// The `where` of the `problem` a lost stand-in answerer writes.
const STAND_IN_WHERE: &str = "stand_in";

/// How to run.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RunOptions {
    /// The run folder, absolute.
    pub folder: PathBuf,
    /// How messages name it (as typed, or relative to the working directory).
    pub label: String,
    /// Optional run name; used only on first creation, outside execution identities.
    pub name: Option<String>,
    /// Identity assigned for a fresh rerun. Ordinary starts allocate their own identity.
    pub attempt: Option<RerunStart>,
    /// `--yes-up-to`.
    pub yes_up_to: Option<Usd>,
    /// Keep the invoking runner attached while workflow steps wait for an external answer.
    pub wait_for_answers: bool,
    /// Require applicable forecasts for uncached chargeable work, including new expansions.
    pub require_estimates: bool,
    /// Permit only call cache hits and collection of retained jobs.
    pub recover: bool,
    /// When present, only these recorded call keys may contact a provider during recovery.
    pub recovery_calls: Option<BTreeSet<String>>,
    /// Allow one attempt per call. A send proven not received can still be resent.
    pub single_attempt: bool,
    /// The workflow's takes file, project-relative (recorded in `plan.json`).
    pub takes_file: String,
    /// The folder holds a run already (`--resume`): one removed in the meantime is refused, never
    /// started afresh.
    pub existing: bool,
    /// Where to record the folder when it lies outside the project's runs tree
    /// (`crate::run_index`).
    pub index: Option<crate::run_index::RunIndex>,
    /// `run_started`'s `repeat` (spec/store.md §8, "Repeating a run"): the arguments that repeat
    /// this invocation's run, when it has them.
    pub repeat: Option<serde_json::Value>,
    /// Sanitized discovered route facts, independently retained for offline recovery.
    pub resolved_models: Option<serde_json::Value>,
}

/// Start metadata shared by a run's attempts.
#[derive(Debug, Clone, PartialEq)]
pub struct RerunStart {
    pub identity: crate::attempts::Attempt,
    pub run_created_at: String,
}

/// How an invocation ended.
#[derive(Debug, Clone, PartialEq)]
pub struct RunOutcome {
    pub folder: PathBuf,
    pub ok: bool,
    pub incomplete: bool,
    pub stopped: Option<String>,
    /// Charged in this folder over every invocation.
    pub charged: Usd,
    /// `(instance id, error)` for each instance this invocation failed: in the expansion's
    /// listing order when the run ended, else in the order they failed.
    pub failed: Vec<(String, Option<String>)>,
    /// The declared outputs that exist.
    pub outputs: IndexMap<String, Val>,
    /// Ctrl-C stopped it.
    pub cancelled: bool,
    /// The operator paused this invocation at a step boundary.
    pub paused: bool,
}

/// Why a run did not start, or broke.
#[derive(Debug, Clone, PartialEq)]
pub enum RunError {
    /// Printed `refused: <message>`; exit 1.
    Refused(String),
    /// `grida-fx: <message>`; exit 2.
    Fatal(Error),
}

/// Runs a plan (module doc). `host` is the planning host (re-expansion may describe again).
pub fn run(
    engine: Arc<Engine>,
    planner: &mut Planner,
    host: &mut dyn NodeHost,
    plan: Plan,
    options: RunOptions,
) -> Result<RunOutcome, RunError> {
    run_with_ready(engine, planner, host, plan, options, |_| {})
}

/// Runs a plan, calling `ready` after the run folder and its `run_started` event are
/// persisted, before any run-phase step is dispatched. A host can publish an observation
/// URL here. The callback has no result: hosts handle observation failures themselves.
/// Planning may already have executed explicit `at: plan` steps before this boundary.
pub fn run_with_ready(
    engine: Arc<Engine>,
    planner: &mut Planner,
    host: &mut dyn NodeHost,
    plan: Plan,
    options: RunOptions,
    ready: impl FnOnce(&Path),
) -> Result<RunOutcome, RunError> {
    run_with_control_ready(engine, planner, host, plan, options, |run| {
        ready(&run.folder)
    })
}

/// Initialized run identity, independently of any viewer or project service.
#[derive(Debug, Clone)]
pub struct ReadyRun {
    pub folder: PathBuf,
    pub attempt: crate::attempts::Attempt,
    /// Whether this invocation continued a record with earlier events.
    pub resumed: bool,
    pub invocation_id: String,
    pub control_available: bool,
}

/// Like [`run_with_ready`], also exposing the invocation and verified control readiness.
pub fn run_with_control_ready(
    engine: Arc<Engine>,
    planner: &mut Planner,
    host: &mut dyn NodeHost,
    plan: Plan,
    options: RunOptions,
    ready: impl FnOnce(&ReadyRun),
) -> Result<RunOutcome, RunError> {
    run_with_expected_invocation(engine, planner, host, plan, options, None, ready)
}

/// Run with an optional guard on the last recorded invocation, checked under the run lock.
pub fn run_with_expected_invocation(
    engine: Arc<Engine>,
    planner: &mut Planner,
    host: &mut dyn NodeHost,
    plan: Plan,
    options: RunOptions,
    expected_invocation: Option<&str>,
    ready: impl FnOnce(&ReadyRun),
) -> Result<RunOutcome, RunError> {
    run_with_guarded_ready(
        engine,
        planner,
        host,
        plan,
        options,
        expected_invocation,
        |run| {
            ready(run);
            Ok(())
        },
    )
}

/// Runs a plan with a caller-owned acceptance record. If publishing it fails, close
/// the invocation before dispatching any run-phase steps.
pub fn run_with_fallible_ready(
    engine: Arc<Engine>,
    planner: &mut Planner,
    host: &mut dyn NodeHost,
    plan: Plan,
    options: RunOptions,
    ready: impl FnOnce(&ReadyRun) -> Result<(), Error>,
) -> Result<RunOutcome, RunError> {
    run_with_guarded_ready(engine, planner, host, plan, options, None, ready)
}

/// Publishes a caller-owned receipt under the same run lock that checks the source invocation.
/// A publication error closes the new invocation before executing its run-phase steps.
pub fn run_with_guarded_ready(
    engine: Arc<Engine>,
    planner: &mut Planner,
    host: &mut dyn NodeHost,
    plan: Plan,
    options: RunOptions,
    expected_invocation: Option<&str>,
    ready: impl FnOnce(&ReadyRun) -> Result<(), Error>,
) -> Result<RunOutcome, RunError> {
    let outcome = invoke(
        &engine,
        planner,
        host,
        plan,
        &options,
        expected_invocation,
        |run, _control| ready(run),
    );
    engine.handle.block_on(engine.hosts.shutdown());
    outcome
}

/// The ledger's ceiling: the plan's, else $0 for a live run, which only a plan on the user's own
/// plan starts without one (module doc, 2). Such a ledger admits only the providers that bill a plan, so no
/// call that a deferred repeat adds can slip past it either.
fn ceiling(plan: &Plan, live: bool) -> Option<Usd> {
    plan.ceiling.or(live.then_some(Usd::ZERO))
}

/// Whether a plan runs entirely on the user's own plan: priced at $0, and every call of every live
/// instance on a provider whose adapters bill a plan (`plan_providers`, from the registry). Prices
/// alone do not say it: a project's route table can price any route at $0.
fn on_the_users_plan(plan: &Plan, plan_providers: &BTreeSet<String>) -> bool {
    plan.unpriced_calls() == 0
        && plan.estimate().high == Usd::ZERO
        && plan.live().all(|instance| {
            instance
                .routes
                .values()
                .all(|route| plan_providers.contains(&route.provider))
        })
}

/// The refusals that come before anything is written (module doc, 1 to 3), with the process's
/// environment: a command checks them before it makes a new folder, so a refused run leaves
/// nothing behind.
pub fn refused(plan: &Plan, live: bool, plan_providers: &BTreeSet<String>) -> Option<String> {
    refused_for_run(plan, live, plan_providers, false)
}

/// Checks admission for a run, including a recovery-only invocation that cannot reserve budget.
pub fn refused_for_run(
    plan: &Plan,
    live: bool,
    plan_providers: &BTreeSet<String>,
    recover: bool,
) -> Option<String> {
    let env = |name: &str| std::env::var(name).ok();
    refusal(plan, live && !recover, plan_providers, &env)
}

/// The refusals that come before anything is written (module doc, 1 to 3). `env` reads the
/// environment (tool overrides, `PATH`).
fn refusal(
    plan: &Plan,
    live: bool,
    plan_providers: &BTreeSet<String>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    if !plan.ok() {
        let lines: Vec<String> = plan.problems.iter().map(Problem::to_string).collect();
        return Some(format!("the plan is refused:\n{}", lines.join("\n")));
    }
    if live && plan.ceiling.is_none() && !on_the_users_plan(plan, plan_providers) {
        return Some(
            "a live run needs a ceiling: pass --max-usd, or set budget.max_usd in the workflow or \
             in fx.yaml"
                .to_string(),
        );
    }
    let mut missing: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for instance in plan.live() {
        for entry in &instance.ty.spec.tools {
            let name = crate::tools::tool_name(entry);
            if crate::tools::resolve_tool(name, env).is_none() {
                missing
                    .entry(name.to_string())
                    .or_default()
                    .insert(instance.step.clone());
            }
        }
    }
    if missing.is_empty() {
        return None;
    }
    let lines: Vec<String> = missing
        .iter()
        .map(|(name, steps)| {
            let steps: Vec<&str> = steps.iter().map(String::as_str).collect();
            format!(
                "{name} (for {}): install it, or set {}",
                steps.join(", "),
                crate::tools::tool_env_var(name)
            )
        })
        .collect();
    Some(format!(
        "a program the run needs is not installed:\n{}",
        lines.join("\n")
    ))
}

/// `<label>/<name>`: a file of the run folder as messages name it.
fn in_folder(label: &str, name: &str) -> String {
    if label.is_empty() {
        name.to_string()
    } else if label.ends_with('/') {
        format!("{label}{name}")
    } else {
        format!("{label}/{name}")
    }
}

/// Places the stored file `digest` at `relative` in the folder; the error is a sentence that
/// names the place as the folder's label does.
fn place_file(
    store: &Store,
    folder: &RunFolder,
    relative: &str,
    digest: &str,
) -> Result<(), String> {
    let place = in_folder(&folder.label, relative);
    let source = store
        .file_path(digest)
        .map_err(|error| format!("cannot place {place}: {error}"))?;
    folder
        .place(relative, &source)
        .map_err(|error| format!("cannot place {place}: {}", io_reason(&error)))
}

/// Expands the workflow with every result so far.
fn expand(planner: &mut Planner, host: &mut dyn NodeHost) -> grida_fx_core::Result<Expansion> {
    grida_fx_core::expand::expand_with_fresh_id(
        ExpandEnv {
            workflow: &planner.workflow,
            inputs: &planner.inputs.values,
            registry: &mut planner.registry,
            host,
            routes: &planner.routes,
            takes: &planner.takes,
            results: &planner.results,
        },
        planner.fresh_id.as_deref(),
    )
}

/// The step budgets of an instance id in an expansion (empty when it lists no such instance).
fn scopes_of(expansion: &Expansion, id: &str) -> Scopes {
    expansion
        .instances
        .get(id)
        .and_then(|instance| instance.budget.clone())
        .into_iter()
        .collect()
}

/// Declarations already resolved for an instance, without execution values.
fn node_display(instance: &Instance) -> crate::events::NodeDisplay {
    crate::events::NodeDisplay {
        uses: instance.uses.clone(),
        reads: instance.inputs_from().into_iter().collect(),
        ports: grida_fx_core::plan::output::ports_document(&instance.ty.spec),
        bindings: instance.bindings.clone(),
        needs: instance.needs.clone(),
        judges: instance.judges.clone(),
        preview: instance.preview.as_deref().cloned(),
    }
}

/// A placeholder type is not evidence that a failed node has no ports.
fn terminal_display(instance: &Instance) -> Option<crate::events::NodeDisplay> {
    (!instance.ty.identity.is_empty()).then(|| node_display(instance))
}

/// The `node_started` event of an instance about to be dispatched.
fn node_started(instance: &Instance) -> Event {
    let display = node_display(instance);
    Event::NodeStarted {
        id: instance.id.clone(),
        path: instance.path.clone(),
        step: instance.step.clone(),
        take: instance.takes.clone(),
        identity: instance.identity.clone(),
        uses: display.uses,
        reads: display.reads,
        ports: display.ports,
        bindings: display.bindings,
        needs: display.needs,
        judges: display.judges,
        preview: display.preview,
        routes: instance
            .routes
            .iter()
            .map(|(capability, route)| (capability.clone(), route.id()))
            .collect(),
        with: instance
            .with
            .iter()
            .map(|(name, value)| (name.clone(), crate::events::encode(value)))
            .collect(),
    }
}

/// The `problem` message of an instance that never ran.
fn never_ran(waits: &[String]) -> String {
    if waits.is_empty() {
        "never ran".to_string()
    } else {
        format!("never ran: it waits on {}", waits.join(", "))
    }
}

/// The outputs that exist: neither pending nor missing.
fn existing_outputs(outputs: &IndexMap<String, Val>) -> IndexMap<String, Val> {
    outputs
        .iter()
        .filter(|(_, value)| !value.contains_pending() && !matches!(value, Val::Missing))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// Correlate old charges with provider task IDs. A call key can outlive several submissions,
/// so a ledger entry for the same key alone cannot tell us what a retained task cost.
fn prior_call_charges(prior: &[serde_json::Value]) -> HashMap<String, HashMap<String, Usd>> {
    let mut charges: HashMap<String, HashMap<String, Usd>> = HashMap::new();
    for event in prior {
        if event["event"] == "call_attempt_failed"
            && event["send"].as_u64().is_some()
            && let Some(call) = event["call"].as_str()
            && let Some(task) = event["diagnostic"]["task_id"].as_str()
            && let Ok(charged) = Usd::from_value(&event["charged_usd"])
        {
            charges
                .entry(call.to_string())
                .or_default()
                .insert(task.to_string(), charged);
        }
    }
    charges
}

/// One invocation, before the host pool is shut down.
fn invoke(
    engine: &Arc<Engine>,
    planner: &mut Planner,
    host: &mut dyn NodeHost,
    mut plan: Plan,
    options: &RunOptions,
    expected_invocation: Option<&str>,
    ready: impl FnOnce(&ReadyRun, &Arc<RunControl>) -> Result<(), Error>,
) -> Result<RunOutcome, RunError> {
    if options.recover
        && (!engine.live || engine.stand_in_run() || !options.existing || options.name.is_some())
    {
        return Err(RunError::Refused(
            "--recover needs --live and an existing run, without --stand-in".into(),
        ));
    }
    let plan_providers = engine.adapters.plan_providers();
    let normalize_plan_routes = planner
        .routes
        .entries
        .values()
        .any(|route| route.price.unknown && plan_providers.contains(&route.provider));
    planner.routes.apply_plan_billing(&plan_providers);
    // Refresh aggregate pending-repeat forecasts when a direct runtime caller planned before
    // trusted adapter billing was injected. Route/call identities do not include prices.
    if normalize_plan_routes {
        plan.expansion = expand(planner, host).map_err(RunError::Fatal)?;
    }
    plan.apply_plan_billing(&plan_providers);
    if options.require_estimates && !engine.stand_in_run() && !options.recover {
        plan.require_estimates();
    }
    if let Some(refused) = refused_for_run(&plan, engine.live, &plan_providers, options.recover) {
        return Err(RunError::Refused(refused));
    }
    let digest = grida_fx_core::plan::output::plan_digest(&plan, planner).ok_or_else(|| {
        RunError::Fatal(Error::internal(
            "the plan has no digest: an input holds a value only a run produces",
        ))
    })?;
    // Listening starts before anything is written, so an interruption is never missed.
    let cancel = Cancel::new();
    let (sender, receiver) = mpsc::unbounded_channel();
    let (control_ready, mut control_receiver) = watch::channel::<Option<Arc<RunControl>>>(None);
    let signal_source = if std::env::var("GRIDA_FX_CANCEL_SOURCE").as_deref() == Ok("sdk") {
        CancelSource::Sdk
    } else {
        CancelSource::Signal
    };
    let watcher = {
        let cancel = cancel.clone();
        let sender = sender.clone();
        engine.handle.spawn(async move {
            let signal = tokio::select! {
                signal = interruption() => signal,
                () = cancel.cancelled() => false,
            };
            if signal {
                let control = control_receiver
                    .wait_for(|control| control.is_some())
                    .await
                    .ok()
                    .and_then(|control| control.clone());
                if let Some(control) = control {
                    control.request_cancel(signal_source);
                }
            }
            let _ = sender.send(Message::Interrupted);
        })
    };
    // A stand-in run stops when its answerer goes away while the run still runs.
    let answerer = engine.stand_in.as_ref().map(|stand_in| {
        let stand_in = Arc::clone(stand_in);
        let sender = sender.clone();
        engine.handle.spawn(async move {
            stand_in.lost().await;
            let _ = sender.send(Message::AnswererLost);
        })
    });
    let watchers = move || {
        watcher.abort();
        if let Some(answerer) = &answerer {
            answerer.abort();
        }
    };
    let started = prepare(
        engine,
        planner,
        &plan,
        options,
        &digest,
        expected_invocation,
    );
    let (folder, prior) = match started {
        Ok(started) => started,
        Err(error) => {
            watchers();
            return Err(error);
        }
    };
    let events_label = in_folder(&options.label, "events.jsonl");
    match replay::replay_run(&prior, &engine.store, &folder.path) {
        Ok(results) => planner.results.extend(results),
        Err(error) => {
            watchers();
            return Err(RunError::Fatal(error));
        }
    }
    let invocation_id = crate::events::new_invocation_id();
    let attempt = prior
        .iter()
        .find(|event| event["event"] == "run_started")
        .map(|first| crate::attempts::from_start(first, &folder.path))
        .or_else(|| options.attempt.as_ref().map(|start| start.identity.clone()))
        .unwrap_or_else(|| crate::attempts::first(&invocation_id));
    let log = match EventLog::open(&folder.events_path(), &invocation_id, &digest) {
        Ok(log) => Arc::new(log),
        Err(error) => {
            watchers();
            return Err(RunError::Fatal(Error::io(&events_label, &error)));
        }
    };
    let first = expand(planner, host);
    let mut run_ceiling = ceiling(&plan, engine.live);
    if options.recover
        && let Some(started) = prior
            .iter()
            .rev()
            .find(|event| event["event"] == "run_started")
    {
        run_ceiling = Usd::from_value(&started["ceiling_usd"]).ok();
    }
    let mut ledger = Ledger::new(run_ceiling, Some(Arc::clone(&log)));
    if engine.live && plan.ceiling.is_none() {
        ledger = ledger.only_on(engine.adapters.plan_providers());
    }
    let ledger = Arc::new(ledger);
    let scoped = first.as_ref().unwrap_or(&plan.expansion);
    ledger.replay(&prior, &|id: &str| scopes_of(scoped, id));
    let folder = Arc::new(folder);
    let mut services = Services::run(
        Arc::clone(engine),
        Arc::clone(&ledger),
        Arc::clone(&log),
        Arc::clone(&folder),
        invocation_id,
        cancel.clone(),
    );
    services.fresh_id.clone_from(&planner.fresh_id);
    services.recover = options.recover;
    services.recovery_calls.clone_from(&options.recovery_calls);
    services.single_attempt = options.single_attempt;
    services.prior_call_charges = prior_call_charges(&prior);
    let services = Arc::new(services);
    let workflow = planner.workflow.workflow.id.clone();
    let captured_value_views = captured_value_views(&folder, &prior);
    let mut scheduler = Scheduler {
        engine: Arc::clone(engine),
        planner,
        host,
        options,
        folder,
        log,
        ledger,
        services,
        events_label,
        workflow,
        sender,
        receiver,
        running: IndexMap::new(),
        awaiting: IndexMap::new(),
        parked: false,
        overturned: IndexMap::new(),
        groups: schedule::Groups::resume(&prior),
        gate: schedule::Gate::new(),
        failed: Vec::new(),
        tasks: Vec::new(),
        display_snapshot: None,
        captured_value_views,
        known_instances: known_instances(&plan.expansion, &prior),
        cleanup_verified: true,
        cleanup_completed: false,
    };
    let estimate = plan.estimate();
    let (recorded_name, created_at) = if prior
        .iter()
        .any(|event| event.get("event").and_then(serde_json::Value::as_str) == Some("run_started"))
    {
        let legacy_created = std::fs::metadata(scheduler.folder.plan_path())
            .and_then(|metadata| metadata.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        crate::events::run_metadata(&prior, legacy_created)
    } else {
        (
            options.name.clone(),
            options.attempt.as_ref().map_or_else(
                || crate::events::created_at(std::time::SystemTime::now()),
                |start| start.run_created_at.clone(),
            ),
        )
    };
    if options.attempt.is_none()
        && let Some(index) = &options.index
        && let Err(error) = crate::attempts::confirm_before_resume(
            &index.project_root,
            &attempt,
            &scheduler.folder.path,
        )
    {
        watchers();
        return Err(RunError::Fatal(Error::io("run history", &error)));
    }
    let resumed = !prior.is_empty();
    let started = Event::RunStarted {
        attempt: Some(attempt.clone()),
        name: recorded_name,
        created_at,
        workflow: scheduler.workflow.clone(),
        resumed,
        ceiling_usd: scheduler.ledger.ceiling(),
        charged_usd: scheduler.ledger.charged(),
        estimate_low: estimate.low,
        estimate_high: estimate.high,
        estimate_unpriced_calls: estimate.unpriced_calls,
        stand_in: engine.stand_in_run(),
        repeat: options.repeat.clone(),
    };
    let mut endpoint = None;
    let outcome = match scheduler.emit(&started).and_then(|()| {
        if let Some(start) = &options.attempt {
            let index = options
                .index
                .as_ref()
                .ok_or_else(|| Error::internal("a rerun requires the project run index"))?;
            crate::attempts::confirm_start(
                &index.project_root,
                &start.identity,
                &scheduler.folder.path,
            )
            .map_err(|error| Error::io("run history", &error))?;
        }
        Ok(())
    }) {
        Ok(()) => {
            endpoint = match crate::control::ControlServer::start(
                &options.folder,
                &digest,
                &scheduler.services.invocation_id,
                Arc::clone(&scheduler.services.control),
                &engine.handle,
            ) {
                Ok(endpoint) => Some(endpoint),
                Err(_) => {
                    crate::stderr::line(
                        "note: local run control is unavailable; signal cancellation remains available",
                    );
                    None
                }
            };
            control_ready.send_replace(Some(Arc::clone(&scheduler.services.control)));
            match ready(
                &ReadyRun {
                    attempt,
                    folder: options.folder.clone(),
                    resumed,
                    invocation_id: scheduler.services.invocation_id.clone(),
                    control_available: endpoint.is_some(),
                },
                &scheduler.services.control,
            ) {
                Ok(()) => scheduler.conclude(first),
                Err(error) => Err(scheduler.fault(error)),
            }
        }
        Err(error) => Err(RunError::Fatal(error)),
    };
    watchers();
    scheduler.join();
    let cleanup_verified = scheduler.cleanup_hosts();
    let terminal = scheduler.services.control.terminal();
    // No task or host retains the folder now. Release its writer before certifying cleanup.
    drop(scheduler);
    if cleanup_verified
        && let (Some(endpoint), Some(terminal)) = (&endpoint, terminal)
        && endpoint.complete(&terminal).is_err()
    {
        crate::stderr::line(
            "note: local cleanup completed, but its control receipt could not be saved",
        );
    }
    if !cleanup_verified {
        crate::stderr::line(
            "note: node-host cleanup could not be verified; no completion receipt was saved",
        );
    }
    outcome
}

/// Resolves on Ctrl-C (SIGINT) or, where there is one, SIGTERM; `false` when neither can be
/// listened for.
async fn interruption() -> bool {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            return tokio::select! {
                interrupted = tokio::signal::ctrl_c() => interrupted.is_ok(),
                Some(()) = terminate.recv() => true,
            };
        }
    }
    tokio::signal::ctrl_c().await.is_ok()
}

/// The folder, locked and checked, and its earlier events, with `plan.json` written (module doc:
/// refusals 4 to 6, and what comes before the event log).
fn prepare(
    engine: &Arc<Engine>,
    planner: &mut Planner,
    plan: &Plan,
    options: &RunOptions,
    digest: &str,
    expected_invocation: Option<&str>,
) -> Result<(RunFolder, Vec<serde_json::Value>), RunError> {
    // The run holds the store's lock from here on (spec/store.md §6): a prune that holds it past
    // the wait refuses the run before anything of it is written.
    engine.store.lease().map_err(|_| {
        RunError::Refused(
            "the cache is being pruned (grida-fx cache prune); run again when it ends".into(),
        )
    })?;
    let folder =
        if options.existing || expected_invocation.is_some() || options.attempt.is_some() {
            RunFolder::lock_existing(&options.folder, &options.label)
        } else {
            RunFolder::lock(&options.folder, &options.label)
        }
        .map_err(|refused| RunError::Refused(refused.0))?;
    if let Some(start) = &options.attempt {
        let index = options.index.as_ref().ok_or_else(|| {
            RunError::Fatal(Error::internal("a rerun requires the project run index"))
        })?;
        crate::attempts::verify_reservation(&index.project_root, &start.identity, &folder.path)
            .map_err(|error| RunError::Refused(error.to_string()))?;
    }
    if (options.existing || expected_invocation.is_some()) && !folder.plan_path().is_file() {
        return Err(RunError::Refused(format!(
            "{} no longer holds a run",
            options.label
        )));
    }
    crate::folder::check_plan(&options.folder, &options.label, digest)
        .map_err(|refused| RunError::Refused(refused.0))?;
    crate::folder::check_mode(&options.folder, &options.label, engine.stand_in_run())
        .map_err(|refused| RunError::Refused(refused.0))?;
    let events_label = in_folder(&options.label, "events.jsonl");
    // The reader's sentences name `events.jsonl`; the folder says which one.
    let (prior, torn) =
        crate::events::read_events_noting(&folder.events_path()).map_err(|message| {
            RunError::Fatal(Error::new(
                ErrorKind::Io,
                format!("{}: {message}", options.label),
            ))
        })?;
    if let Some(expected) = expected_invocation {
        let invocation = prior
            .iter()
            .rfind(|event| {
                event.get("event").and_then(serde_json::Value::as_str) == Some("run_started")
            })
            .and_then(|event| event.get("invocation_id"))
            .and_then(serde_json::Value::as_str);
        if invocation != Some(expected) {
            return Err(RunError::Refused(format!(
                "{} changed invocations while preparing to resume; inspect the record and try again",
                options.label
            )));
        }
    }
    if options.attempt.is_some() && !prior.is_empty() {
        return Err(RunError::Refused(format!(
            "{} already contains an execution record",
            options.label
        )));
    }
    if torn {
        crate::stderr::line(format_args!(
            "note: {events_label} ended in a line an earlier invocation did not finish writing; \
             it was left out"
        ));
    }
    let another = prior
        .iter()
        .any(|event| event.get("plan").and_then(serde_json::Value::as_str) != Some(digest));
    if another {
        return Err(RunError::Refused(format!(
            "{} holds a run of another workflow or other inputs; choose a new folder",
            options.label
        )));
    }
    if let Some(index) = &options.index {
        index.record(&options.folder).map_err(|error| {
            RunError::Refused(format!(
                "cannot record {} in the project's run index: {error}",
                options.label
            ))
        })?;
    }
    folder.sweep();
    engine.store.sweep();
    let document = crate::folder::plan_document(
        plan,
        planner,
        digest,
        &options.takes_file,
        engine.stand_in_run(),
    );
    if !folder.plan_path().exists() {
        folder.capture_value_files(&plan.expansion.value_files);
    }
    folder.write_plan_once(&document).map_err(|error| {
        RunError::Fatal(Error::io(&in_folder(&options.label, "plan.json"), &error))
    })?;
    let saved = std::fs::read(folder.plan_path()).map_err(|error| {
        RunError::Fatal(Error::io(&in_folder(&options.label, "plan.json"), &error))
    })?;
    let saved: serde_json::Value = serde_json::from_slice(&saved)
        .map_err(|_| RunError::Fatal(Error::document("saved plan has invalid note evidence")))?;
    let templates = serde_json::from_value(
        saved
            .get("note_templates")
            .cloned()
            .unwrap_or_else(|| serde_json::json!([])),
    )
    .map_err(|_| RunError::Fatal(Error::document("saved plan has invalid note evidence")))?;
    planner.registry.restore_note_templates(templates);
    if let Some(models) = &options.resolved_models {
        let path = folder.path.join("resolved-models.json");
        // Keep the original facts. Current configuration is still replanned and checked above.
        if !path.exists() {
            crate::store::atomic_write(
                &path,
                &serde_json::to_vec(models).expect("model facts are JSON"),
                true,
            )
            .map_err(|error| {
                RunError::Fatal(Error::io(
                    &in_folder(&options.label, "resolved-models.json"),
                    &error,
                ))
            })?;
        }
    }
    Ok((folder, prior))
}

/// Only new normally-evaluated input occurrences may capture bytes. Unioning historical
/// known input IDs (not just the latest snapshot) preserves failed first-capture outcomes.
fn captured_value_views(folder: &RunFolder, events: &[serde_json::Value]) -> BTreeSet<String> {
    let saved = std::fs::read(folder.plan_path())
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    saved
        .iter()
        .chain(events.iter())
        .flat_map(|document| {
            document
                .get("value_views")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
        })
        .filter(|view| {
            view.get("kind").and_then(serde_json::Value::as_str) == Some("input")
                && view.get("state").and_then(serde_json::Value::as_str) == Some("known")
        })
        .filter_map(|view| {
            view.get("id")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        })
        .collect()
}

/// One running instance: the concurrency group it takes a place in, and its own cancellation
/// (a child of the run's).
struct Running {
    group: Option<String>,
    cancel: Cancel,
    /// The instance path, for the events the scheduler writes for it.
    path: String,
    display: crate::events::NodeDisplay,
}

/// What reaches the loop.
#[derive(Debug)]
enum Message {
    Done(Box<Done>),
    Interrupted,
    PauseRequested,
    /// A stand-in run's answerer is gone ([`crate::stand_in::StandIn::lost`]).
    AnswererLost,
    /// A workflow waiting step has accepted an answer or reached its deadline.
    RequestResolved,
}

/// The loop's state (module doc).
struct Scheduler<'a> {
    /// Input views already recorded as known: a resume cannot repair their missing snapshots.
    captured_value_views: BTreeSet<String>,
    display_snapshot: Option<serde_json::Value>,
    /// Previously declared members, including conditional positions absent from a later expansion.
    known_instances: BTreeMap<String, (String, Vec<u32>)>,
    engine: Arc<Engine>,
    planner: &'a mut Planner,
    host: &'a mut dyn NodeHost,
    options: &'a RunOptions,
    folder: Arc<RunFolder>,
    log: Arc<EventLog>,
    ledger: Arc<Ledger>,
    services: Arc<Services>,
    /// `<folder>/events.jsonl` as messages name it.
    events_label: String,
    /// The workflow id.
    workflow: String,
    sender: mpsc::UnboundedSender<Message>,
    receiver: mpsc::UnboundedReceiver<Message>,
    /// Request IDs for the waiting step occurrences reached in this invocation.
    awaiting: IndexMap<String, String>,
    /// Reached quiescence and returned execution to the caller for these external requests.
    parked: bool,
    /// Running instances by id.
    running: IndexMap<String, Running>,
    /// Running instances a run-time assertion failed and the run stopped: the assertion's
    /// message (module doc).
    overturned: IndexMap<String, String>,
    groups: schedule::Groups,
    gate: schedule::Gate,
    /// What this invocation failed, in the order it failed (in listing order once it ends).
    failed: Vec<(String, Option<String>)>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    /// Failed cleanup verification remains failed across repeated shutdown barriers.
    cleanup_verified: bool,
    cleanup_completed: bool,
}

/// Resolves display-only omitted positions against previously known instance metadata.
/// No absent member is added to the expansion order, and no instance id is parsed.
fn skip_reasons_document(
    expansion: &Expansion,
    known: &BTreeMap<String, (String, Vec<u32>)>,
) -> serde_json::Value {
    let mut reasons = serde_json::Map::new();
    for (id, (path, takes)) in known {
        let reason = expansion.skip_reasons.get(id).or_else(|| {
            expansion
                .skipped_positions
                .iter()
                .filter(|position| position.contains(path, takes))
                .max_by_key(|position| (position.takes.len(), position.path.len()))
                .map(|position| &position.reason)
        });
        if let Some(reason) = reason {
            let mut reason = reason.clone();
            reason.sources.retain(|source| known.contains_key(source));
            reasons.insert(id.clone(), reason.to_value());
        }
    }
    serde_json::Value::Object(reasons)
}

/// Restore display identities from declarations, never from encoded instance-id syntax.
fn known_instances(
    expansion: &Expansion,
    prior: &[serde_json::Value],
) -> BTreeMap<String, (String, Vec<u32>)> {
    let mut known: BTreeMap<_, _> = expansion
        .instances
        .iter()
        .filter(|(_, instance)| instance.state != State::Absent)
        .map(|(id, instance)| (id.clone(), (instance.path.clone(), instance.takes.clone())))
        .collect();
    for event in prior {
        let entries: Vec<_> = match event["event"].as_str() {
            Some("scopes_updated") => event["instances"]
                .as_array()
                .map(|entries| entries.iter().collect())
                .unwrap_or_default(),
            Some("node_started") => vec![event],
            _ => Vec::new(),
        };
        for entry in entries {
            let (Some(id), Some(path), Some(takes)) = (
                entry["id"].as_str(),
                entry["path"].as_str(),
                entry["take"].as_array(),
            ) else {
                continue;
            };
            let takes: Option<Vec<u32>> = takes
                .iter()
                .map(|take| take.as_u64().and_then(|take| u32::try_from(take).ok()))
                .collect();
            if let Some(takes) = takes.filter(|takes| !takes.is_empty()) {
                known.insert(id.to_string(), (path.to_string(), takes));
            }
        }
    }
    known
}

impl Scheduler<'_> {
    /// Writes one event; a failure is an engine fault.
    fn emit(&self, event: &Event) -> Result<(), Error> {
        self.log
            .emit(event)
            .map_err(|error| Error::io(&self.events_label, &error))
    }

    /// Record only changed display metadata, before the nodes that depend on its scopes. The
    /// snapshot lists the expansion's instances other than absent ones, which are never drawn,
    /// in expansion order, and its pending repeats, so a reader knows every member and its step
    /// before it starts.
    fn emit_scopes(&mut self, expansion: &Expansion) -> Result<(), Error> {
        let fresh_inputs: BTreeSet<_> = expansion
            .value_views
            .iter()
            .filter(|view| {
                view.kind == "input"
                    && view.state == "known"
                    && !self.captured_value_views.contains(&view.id)
            })
            .map(|view| view.id.clone())
            .collect();
        self.folder.capture_value_files(
            expansion
                .value_files
                .iter()
                .filter(|source| fresh_inputs.contains(&source.value_id)),
        );
        self.captured_value_views.extend(fresh_inputs);
        for instance in expansion
            .ordered()
            .filter(|instance| instance.state != State::Absent)
        {
            self.known_instances.insert(
                instance.id.clone(),
                (instance.path.clone(), instance.takes.clone()),
            );
        }
        let skip_reasons = skip_reasons_document(expansion, &self.known_instances);
        let node_interface_bindings: BTreeMap<_, _> = expansion
            .instances
            .iter()
            .map(|(id, instance)| (id, &instance.interface_bindings))
            .collect();
        let instances: Vec<_> = expansion
            .ordered()
            .filter(|instance| instance.state != State::Absent)
            .map(|instance| {
                serde_json::json!({
                    "id": instance.id, "path": instance.path, "step": instance.step, "take": instance.takes,
                    "key": instance.key,
                })
            })
            .collect();
        let pending: Vec<_> = expansion.pending.iter().map(pending_document).collect();
        let mut snapshot = serde_json::json!({
            "scopes": expansion.scopes, "node_interface_bindings": node_interface_bindings,
            "instances": instances, "pending": pending,
            "skip_reasons": skip_reasons,
            "value_views": expansion.value_views,
            "value_links": expansion.value_links,
        });
        if !self.planner.registry.note_templates().is_empty() {
            snapshot["notes"] = serde_json::to_value(&expansion.notes).expect("serializable notes");
        }
        if self.display_snapshot.as_ref() != Some(&snapshot) {
            self.emit(&Event::ScopesUpdated {
                scopes: snapshot["scopes"].clone(),
                node_interface_bindings: snapshot["node_interface_bindings"].clone(),
                instances: snapshot["instances"].clone(),
                pending: snapshot["pending"].clone(),
                skip_reasons: Some(snapshot["skip_reasons"].clone()),
                notes: snapshot.get("notes").cloned(),
                value_views: snapshot.get("value_views").cloned(),
                value_links: snapshot.get("value_links").cloned(),
            })?;
            self.display_snapshot = Some(snapshot);
        }
        Ok(())
    }

    fn interrupted(&self) -> bool {
        self.services.control.cancellation_requested()
    }

    fn running_ids(&self) -> HashSet<String> {
        self.running.keys().cloned().collect()
    }

    /// The loop, then the end of the invocation (module doc).
    fn conclude(
        &mut self,
        first: grida_fx_core::Result<Expansion>,
    ) -> Result<RunOutcome, RunError> {
        let driven = first.and_then(|expansion| self.drive(expansion));
        let stopped = match driven {
            Ok(stopped) => stopped,
            Err(fault) => return Err(self.fault(fault)),
        };
        let ordinary_stop =
            stopped.is_some() && (!self.parked || self.services.control.begin_parking());
        if self.interrupted() || ordinary_stop {
            self.drain();
        }
        // Finalization cannot race still-running calls or tasks, including calls left by a
        // timed-out node. Acceptance may win throughout this drain.
        self.join();
        self.settle_calls();
        self.engine
            .handle
            .block_on(self.services.control.drain_admissions());
        // An already-admitted RPC can register a paid task after the first zero-call sample.
        // Its local wait may end on handler closure before that task settles bookkeeping.
        self.settle_calls();
        self.check_log().map_err(|fault| self.fault(fault))?;
        let final_expansion = if self.interrupted() {
            None
        } else {
            Some(expand(self.planner, self.host).map_err(|fault| self.fault(fault))?)
        };
        // A host can answer its top-level run while a nested tool is still serving. End
        // every owned host before finalization, with the existing bounded host grace.
        // Cancellation remains acceptable throughout this barrier.
        if !self.cleanup_hosts() {
            return Err(self.fault(Error::internal("node-host cleanup could not be verified")));
        }
        let finish = self
            .services
            .control
            .begin_finalization()
            .map_err(|message| self.fault(Error::internal(message)))?;
        if !finish && self.interrupted() {
            let cancelled = Event::RunCancelled {
                reason: "interrupted".to_string(),
                charged_usd: self.ledger.charged(),
            };
            self.emit_terminal(&cancelled).map_err(RunError::Fatal)?;
            return Ok(RunOutcome {
                folder: self.options.folder.clone(),
                ok: false,
                incomplete: true,
                stopped: None,
                charged: self.ledger.charged(),
                failed: self.failed.clone(),
                outputs: IndexMap::new(),
                cancelled: true,
                paused: false,
            });
        }
        let expansion = final_expansion
            .ok_or_else(|| self.fault(Error::internal("the run has no final expansion")))?;
        self.close(stopped, expansion)
            .map_err(|fault| self.fault(fault))
    }

    /// Runs the loop until nothing runs and nothing can start; the stop message, if the run
    /// stopped. Returns at once on Ctrl-C (the flag says so).
    fn drive(&mut self, first: Expansion) -> Result<Option<String>, Error> {
        let mut next = Some(first);
        loop {
            self.check_log()?;
            if self.interrupted() {
                return Ok(None);
            }
            let expansion = match next.take() {
                Some(expansion) => expansion,
                None => expand(self.planner, self.host)?,
            };
            if self.options.require_estimates
                && !self.engine.stand_in_run()
                && !self.options.recover
                && !self.services.control.pause_requested()
            {
                let strict = Plan {
                    expansion: expansion.clone(),
                    problems: Vec::new(),
                    ceiling: self.ledger.ceiling(),
                    cached: expansion
                        .ordered()
                        .filter(|instance| self.engine.store.has_result(instance))
                        .map(|instance| instance.id.clone())
                        .collect(),
                };
                let mut strict = strict;
                strict.require_estimates();
                if let Some(problem) = strict.problems.first() {
                    self.emit(&Event::Problem {
                        where_: problem.where_.clone(),
                        message: problem.message.clone(),
                        diagnostic: problem.video_input.as_ref().map(|error| error.diagnostic()),
                    })?;
                    return Ok(Some(problem.to_string()));
                }
            }
            self.emit_scopes(&expansion)?;
            if !expansion.problems.is_empty() {
                let problems = unique(expansion.problems);
                for problem in &problems {
                    self.emit(&Event::Problem {
                        where_: problem.where_.clone(),
                        message: problem.message.clone(),
                        diagnostic: problem.video_input.as_ref().map(|error| error.diagnostic()),
                    })?;
                }
                return Ok(Some(format!(
                    "a value the run produced breaks the workflow: {}",
                    problems[0]
                )));
            }
            let running = self.running_ids();
            self.stop_overturned(&expansion);
            let mut settled = schedule::settle(&expansion, &self.planner.results, &running);
            settled.extend(schedule::overturned(
                &expansion,
                &self.planner.results,
                &running,
            ));
            if !settled.is_empty() {
                for settled in settled {
                    self.emit(&settled.event)?;
                    self.failed
                        .push((settled.id.clone(), settled.result.error.clone()));
                    self.planner.results.insert(settled.id, settled.result);
                }
                // What reads them settles once they are known.
                continue;
            }
            if self.services.control.pause_requested() {
                if self.running.is_empty() {
                    return Ok(None);
                }
            } else {
                let check = self.gate.check_with_ledger(
                    &expansion,
                    &self.planner.results,
                    &self.ledger,
                    self.options.yes_up_to.filter(|_| !self.options.recover),
                );
                for planned in &check.planned {
                    self.emit(planned)?;
                }
                let mut result_ready = false;
                // Nothing new starts once a person stopped the run.
                if check.stop.is_none() && !self.interrupted() {
                    let ready =
                        schedule::ready(&expansion, &self.planner.results, &running, &self.groups);
                    for id in ready {
                        if let Some(instance) = expansion.instances.get(&id) {
                            result_ready |= !self.start(instance)?;
                        }
                    }
                }
                if result_ready {
                    continue;
                }
                if self.running.is_empty() {
                    if self.services.control.pause_requested() {
                        continue;
                    }
                    if check.stop.is_some() {
                        return Ok(check.stop);
                    }
                    if self.awaiting.is_empty() {
                        return Ok(None);
                    }
                    if !self.options.wait_for_answers {
                        self.parked = true;
                        return Ok(Some(format!(
                            "awaiting external answers for {}",
                            self.awaiting
                                .keys()
                                .map(String::as_str)
                                .collect::<Vec<_>>()
                                .join(", ")
                        )));
                    }
                }
            }
            let messages = self.wait_for_work()?;
            if messages.is_empty() {
                // Every sender is gone, so nothing running can report any more.
                return Err(Error::internal(
                    "the run lost track of the steps it started",
                ));
            }
            let mut stop = None;
            let mut lost = false;
            for message in messages {
                match message {
                    Message::Done(done) => {
                        if let Some(stopped) = self.finish(*done)? {
                            stop.get_or_insert(stopped);
                        }
                    }
                    Message::AnswererLost => lost = true,
                    Message::Interrupted | Message::PauseRequested | Message::RequestResolved => {}
                }
            }
            // A call that met the loss first has already stopped the run with it.
            if lost && stop.is_none() {
                self.emit(&Event::Problem {
                    where_: STAND_IN_WHERE.to_string(),
                    message: ANSWERER_EXITED.to_string(),
                    diagnostic: None,
                })?;
                stop = Some(ANSWERER_EXITED.to_string());
            }
            self.check_log()?;
            if stop.is_some() {
                return Ok(stop);
            }
        }
    }

    /// An event some part of the run could not write is an engine fault (module doc).
    fn check_log(&self) -> Result<(), Error> {
        match self.log.fault() {
            Some(fault) => Err(Error::new(
                ErrorKind::Io,
                format!("{}: {fault}", self.events_label),
            )),
            None => Ok(()),
        }
    }

    /// Stops each running instance whose state a run-time assertion turned `failed` (module doc).
    fn stop_overturned(&mut self, expansion: &Expansion) {
        for (id, running) in &self.running {
            if self.overturned.contains_key(id) {
                continue;
            }
            if let Some(error) = expansion
                .instances
                .get(id)
                .and_then(schedule::assertion_failed)
            {
                self.overturned.insert(id.clone(), error);
                running.cancel.cancel();
            }
        }
    }

    /// Waits until no paid call of the invocation runs (module doc).
    fn settle_calls(&self) {
        self.engine.handle.block_on(self.services.calls_settled());
    }

    /// Dispatches a job or opens a waiting step. `false` means an immediate result needs expansion.
    fn start(&mut self, instance: &Instance) -> Result<bool, Error> {
        let Some(admission) = self.services.control.admit_step() else {
            return Ok(true);
        };
        if instance.ty.is_await() {
            return self.waiting_step(instance);
        }
        let env = |name: &str| std::env::var(name).ok();
        let job = match InstanceJob::from_instance(instance, self.planner, &env) {
            Ok(job) => job,
            Err(error) => {
                let error = self.engine.scrub(&error);
                self.emit(&Event::NodeFailed {
                    diagnostic: None,
                    id: instance.id.clone(),
                    path: instance.path.clone(),
                    error: Some(error.clone()),
                    code: None,
                    facts: None,
                    duration_ms: None,
                    display: terminal_display(instance),
                })?;
                self.planner
                    .results
                    .insert(instance.id.clone(), crate::executor::failed(&error));
                self.failed.push((instance.id.clone(), Some(error)));
                return Ok(false);
            }
        };
        let group = schedule::group_of(instance).map(|(group, _)| group.to_string());
        if let Some(group) = &group {
            self.groups.start(group);
        }
        // `Cancel::child` follows its parent from a task of the runtime.
        let cancel = {
            let _runtime = self.engine.handle.enter();
            self.services.cancel.child()
        };
        self.running.insert(
            instance.id.clone(),
            Running {
                group,
                cancel: cancel.clone(),
                path: instance.path.clone(),
                display: node_display(instance),
            },
        );
        let started = node_started(instance);
        let services = Arc::clone(&self.services);
        let folder = Arc::clone(&self.folder);
        let sender = self.sender.clone();
        let id = instance.id.clone();
        let task = self.engine.handle.spawn(async move {
            let _admission = admission;
            let dispatched = tokio::spawn(dispatch::dispatch(
                services,
                Arc::new(job),
                started,
                folder,
                cancel,
            ));
            let done = match dispatched.await {
                Ok(done) => done,
                // A fault in the engine itself: the run stops with a terminal event.
                Err(_) => {
                    let stop = format!("the engine failed while running {id}");
                    Done {
                        id,
                        result: crate::executor::failed(&stop),
                        stop: Some(stop),
                        cancelled: false,
                    }
                }
            };
            let _ = sender.send(Message::Done(Box::new(done)));
        });
        self.tasks.push(task);
        Ok(true)
    }

    /// Waits for at least one message, then takes every one already there.
    fn wait(&mut self) -> Vec<Message> {
        let mut messages = Vec::new();
        let handle = self.engine.handle.clone();
        if let Some(message) = handle.block_on(self.recv()) {
            messages.push(message);
        }
        while let Ok(message) = self.receiver.try_recv() {
            messages.push(message);
        }
        messages
    }

    async fn recv(&mut self) -> Option<Message> {
        tokio::select! {
            message = self.receiver.recv() => message,
            () = self.services.control.pause_changed() => Some(Message::PauseRequested),
        }
    }

    /// Takes a completion in: its group place back, its result kept, its failure counted. Its
    /// stop, when it has one, is written as a `problem` and returned.
    fn finish(&mut self, done: Done) -> Result<Option<String>, Error> {
        let running = self.running.shift_remove(&done.id);
        let display = running.as_ref().map(|running| running.display.clone());
        let path = running
            .as_ref()
            .map_or_else(|| done.id.clone(), |running| running.path.clone());
        if let Some(group) = running.and_then(|running| running.group) {
            self.groups.finish(&group);
        }
        let overturned = self.overturned.shift_remove(&done.id);
        if done.cancelled
            && !self.services.cancel.is_cancelled()
            && let Some(error) = overturned
        {
            // Stopped by its own assertion: the failure is the assertion's.
            self.emit(&Event::NodeFailed {
                diagnostic: None,
                id: done.id.clone(),
                path,
                error: Some(error.clone()),
                code: None,
                facts: None,
                duration_ms: None,
                display,
            })?;
            self.failed.push((done.id.clone(), Some(error.clone())));
            self.planner
                .results
                .insert(done.id.clone(), crate::executor::failed(&error));
            return Ok(None);
        }
        if !done.cancelled {
            if done.result.status == ResultStatus::Failed {
                self.failed
                    .push((done.id.clone(), done.result.error.clone()));
            }
            self.planner.results.insert(done.id.clone(), done.result);
        }
        match done.stop {
            Some(stop) => {
                self.emit(&Event::Problem {
                    where_: done.id,
                    message: stop.clone(),
                    diagnostic: None,
                })?;
                Ok(Some(stop))
            }
            None => Ok(None),
        }
    }

    /// Cancels what runs and waits for every dispatch to report, keeping what finished.
    fn drain(&mut self) {
        self.services.control.close_admission();
        self.services.cancel.cancel();
        while !self.running.is_empty() {
            let messages = self.wait();
            if messages.is_empty() {
                break;
            }
            for message in messages {
                if let Message::Done(done) = message {
                    let _ = self.finish(*done);
                }
            }
        }
    }

    /// The end of an invocation that was not cancelled (module doc).
    fn close(
        &mut self,
        stopped: Option<String>,
        expansion: Expansion,
    ) -> Result<RunOutcome, Error> {
        self.emit_scopes(&expansion)?;
        in_listing_order(&mut self.failed, &expansion);
        let mut stopped = stopped;
        let remaining = schedule::stuck(&expansion, &self.planner.results);
        let outputs_pending = expansion.outputs.values().any(Val::contains_pending);
        let pause_pending = self.services.control.pause_requested()
            && self.failed.is_empty()
            && (stopped.is_none() || self.parked)
            && (!remaining.is_empty() || !expansion.pending.is_empty() || outputs_pending);
        if pause_pending && self.parked {
            stopped = None;
        }
        let mut incomplete = pause_pending || stopped.is_some() || outputs_pending;
        if stopped.is_none() && !pause_pending {
            for (id, waits) in remaining {
                let path = expansion
                    .instances
                    .get(&id)
                    .map_or_else(|| id.clone(), |instance| instance.path.clone());
                self.emit(&Event::Problem {
                    where_: path,
                    message: never_ran(&waits),
                    diagnostic: None,
                })?;
                incomplete = true;
            }
        }
        for (name, value) in &expansion.outputs {
            for (relative, digest) in crate::folder::output_files(name, value) {
                if let Err(sentence) =
                    place_file(&self.engine.store, &self.folder, &relative, &digest)
                {
                    self.emit(&Event::Problem {
                        where_: format!("outputs.{name}"),
                        message: sentence.clone(),
                        diagnostic: None,
                    })?;
                    stopped.get_or_insert(sentence);
                    incomplete = true;
                }
            }
        }
        let ok = self.failed.is_empty() && !incomplete;
        let outputs = existing_outputs(&expansion.outputs);
        self.check_log()?;
        let charged = self.ledger.charged();
        let paused = pause_pending && stopped.is_none();
        let recorded_outputs = outputs
            .iter()
            .map(|(name, value)| (name.clone(), crate::events::encode(value)))
            .collect();
        let terminal = if paused {
            Event::RunPaused {
                charged_usd: charged,
                outputs: recorded_outputs,
            }
        } else {
            Event::RunFinished {
                ok,
                incomplete,
                stopped: stopped.clone(),
                awaiting: if self.parked {
                    self.awaiting.values().cloned().collect()
                } else {
                    Vec::new()
                },
                charged_usd: charged,
                failed: self.failed.iter().map(|(id, _)| id.clone()).collect(),
                outputs: recorded_outputs,
            }
        };
        self.emit_terminal(&terminal)?;
        Ok(RunOutcome {
            folder: self.options.folder.clone(),
            ok,
            incomplete,
            stopped,
            charged,
            failed: self.failed.clone(),
            outputs,
            cancelled: false,
            paused,
        })
    }

    /// An engine fault after the lock (module doc): what runs is cancelled and drained, and the
    /// fault is written where it still can be.
    fn fault(&mut self, fault: Error) -> RunError {
        self.drain();
        self.join();
        self.settle_calls();
        self.engine
            .handle
            .block_on(self.services.control.drain_admissions());
        self.settle_calls();
        let cleanup_verified = self.cleanup_hosts();
        let _ = self.emit(&Event::Problem {
            where_: self.workflow.clone(),
            message: fault.message.clone(),
            diagnostic: None,
        });
        if cleanup_verified {
            let _ = self.services.control.begin_finalization();
        }
        let _ = self.emit_terminal(&Event::RunFinished {
            ok: false,
            incomplete: true,
            stopped: Some(fault.message.clone()),
            awaiting: Vec::new(),
            charged_usd: self.ledger.charged(),
            failed: self.failed.iter().map(|(id, _)| id.clone()).collect(),
            outputs: IndexMap::new(),
        });
        RunError::Fatal(fault)
    }

    /// Waits for every task this invocation spawned, so none outlives it.
    fn join(&mut self) {
        for task in self.tasks.drain(..) {
            let _ = self.engine.handle.block_on(task);
        }
    }

    /// Ends host-owned authored work before either finalization or a cleanup receipt.
    fn cleanup_hosts(&mut self) -> bool {
        if self.cleanup_completed {
            return self.cleanup_verified;
        }
        self.cleanup_verified &= self.engine.handle.block_on(self.engine.hosts.shutdown());
        self.cleanup_verified &= self.engine.handle.block_on(self.engine.adapters.shutdown());
        if let Some(stand_in) = &self.engine.stand_in {
            self.cleanup_verified &= self.engine.handle.block_on(stand_in.shutdown());
        }
        self.cleanup_completed = true;
        self.cleanup_verified
    }

    fn emit_terminal(&self, event: &Event) -> Result<(), Error> {
        self.services
            .control
            .emit_terminal(event)
            .map_err(|error| Error::io(&self.events_label, &error))
    }
}

/// Orders what an invocation failed as the expansion lists its instances, so `run_finished` and
/// the outcome do not depend on which of several concurrent steps ended first. An id the
/// expansion does not list keeps its place after the others.
fn in_listing_order(failed: &mut [(String, Option<String>)], expansion: &Expansion) {
    failed.sort_by_key(|(id, _)| {
        expansion
            .instances
            .get_index_of(id.as_str())
            .unwrap_or(usize::MAX)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use grida_fx_core::expand::State;
    use grida_fx_core::registry::{ResolvedType, TypeOrigin};
    use grida_fx_core::spec::{BodyKind, NodeSpec, Retry};
    use std::collections::HashMap;
    use std::rc::Rc;

    #[test]
    fn skip_snapshots_name_only_known_instances_and_reset_with_the_expansion() {
        use grida_fx_core::expand::skip::{SkipCode, SkipReason, SkippedPosition};
        let known = BTreeMap::from([
            (
                "gate.branch.draw#2.1".into(),
                ("gate.branch.draw".into(), vec![2, 1]),
            ),
            (
                "gate.branch.draw#1.1".into(),
                ("gate.branch.draw".into(), vec![1, 1]),
            ),
            ("check#1".into(), ("check".into(), vec![1])),
        ]);
        let expansion = Expansion {
            skipped_positions: vec![SkippedPosition {
                path: "gate.branch".into(),
                takes: vec![2],
                reason: SkipReason::new(
                    SkipCode::ConditionFalse,
                    ["check#1".into(), "not-recorded#1".into()],
                ),
            }],
            ..Expansion::default()
        };
        assert_eq!(
            skip_reasons_document(&expansion, &known),
            serde_json::json!({
                "gate.branch.draw#2.1": {"code":"condition_false", "sources":["check#1"]}
            })
        );
        assert_eq!(
            skip_reasons_document(&Expansion::default(), &known),
            serde_json::json!({})
        );
    }

    #[test]
    fn resume_recovers_dynamic_member_paths_without_parsing_ids() {
        let prior = [serde_json::json!({"event":"scopes_updated", "instances":[
            {"id":"opaque-id", "path":"branch.draw", "step":"branch.draw", "take":[2,1], "key":null},
            {"id":"legacy-id", "step":"branch.draw", "take":[1,1], "key":null},
        ]})];
        let known = known_instances(&Expansion::default(), &prior);
        assert_eq!(
            known.get("opaque-id"),
            Some(&("branch.draw".into(), vec![2, 1]))
        );
        assert!(!known.contains_key("legacy-id"));
    }

    /// Simulates a nested authored tool that survives the top-level run response. The host
    /// itself observes the event record when shutdown begins, avoiding an observer race.
    #[cfg(unix)]
    #[test]
    fn owned_hosts_end_nested_work_before_normal_or_cancelled_finalization() {
        use crate::host::process::HostSpec;
        use grida_fx_core::host::FakeHost;
        use grida_fx_core::project::{PlanRequest, make_planner};
        use grida_fx_protocol::{
            ClosureEntry, DescribedType, ModuleDescription, RetryMode, TypeSpec,
        };
        use grida_fx_providers::Adapters;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::{Duration, Instant};

        struct CleanupAnswerer {
            root: PathBuf,
            checked: AtomicBool,
        }
        impl crate::stand_in::Answerer for CleanupAnswerer {
            fn answer<'a>(
                &'a self,
                _params: grida_fx_protocol::StandInAnswerParams,
                _cancel: &'a Cancel,
            ) -> grida_fx_providers::BoxFuture<
                'a,
                Result<crate::stand_in::Reply, crate::stand_in::AnswererError>,
            > {
                Box::pin(async { panic!("this fixture has no paid calls") })
            }

            fn shutdown(&self) -> grida_fx_providers::BoxFuture<'_, ()> {
                Box::pin(async move {
                    if !self.checked.swap(true, Ordering::SeqCst) {
                        let events = crate::events::read_events_tolerant(
                            &self.root.join("runs/one/events.jsonl"),
                        )
                        .unwrap();
                        assert!(!events.iter().any(|event| matches!(
                            event["event"].as_str(),
                            Some("run_finished" | "run_cancelled")
                        )));
                        std::fs::write(self.root.join("stand-in-ended"), "ended").unwrap();
                    }
                })
            }
        }

        const HOST: &str = r#"
import json, os, sys, threading
from pathlib import Path
stop = threading.Event()
tool = None
pending = None
def read():
    length = None
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        if line == b'\r\n':
            break
        name, _, value = line.decode('ascii').partition(':')
        if name.strip().lower() == 'content-length':
            length = int(value.strip())
    return json.loads(sys.stdin.buffer.read(length))
def answer(id, result):
    body = json.dumps({'jsonrpc': '2.0', 'id': id, 'result': result}).encode()
    sys.stdout.buffer.write(b'Content-Length: %d\r\n\r\n' % len(body) + body)
    sys.stdout.buffer.flush()
while (message := read()) is not None:
    method = message.get('method')
    if method == 'initialize':
        answer(message['id'], {'protocol': message['params']['protocol'],
            'host': {'language': 'python', 'version': '3', 'sdk_version': '0'}})
    elif method == 'run':
        tool = threading.Thread(target=stop.wait)
        tool.start()
        Path('tool-active').write_text(str(os.getpid()))
        if Path('cancel-mode').exists():
            pending = message['id']
        else:
            answer(message['id'], {'outputs': {}})
    elif method == '$/cancel' and pending is not None:
        # Like the supported Python host, the run can settle while a nested tool persists.
        answer(pending, {'outputs': {}})
        pending = None
    elif method == 'shutdown':
        events = [json.loads(line) for line in Path('runs/one/events.jsonl').read_text().splitlines()]
        Path('shutdown-observation.json').write_text(json.dumps({
            'tool_active': tool.is_alive(),
            'terminal': any(e['event'] in ('run_finished', 'run_cancelled') for e in events)}))
        stop.set()
        tool.join()
        Path('tool-ended').write_text('ended')
        answer(message['id'], None)
    elif method == 'exit':
        break
"#;
        for cancelled in [false, true] {
            let temporary = tempfile::tempdir().unwrap();
            let root = temporary.path().canonicalize().unwrap();
            std::fs::create_dir(root.join("nodes")).unwrap();
            std::fs::write(
                root.join("nodes/case.py"),
                "# Described by the planning stand-in.\n",
            )
            .unwrap();
            std::fs::write(root.join("host.py"), HOST).unwrap();
            std::fs::write(root.join("fx.yaml"), "fx: project/v1\n").unwrap();
            std::fs::write(root.join("workflow.yaml"), "fx: workflow/v1\nid: cleanup\ntitle: Host cleanup fixture\nsteps:\n  body:\n    uses: ./nodes/case.py#body\n").unwrap();
            if cancelled {
                std::fs::write(root.join("cancel-mode"), "cancel").unwrap();
            }
            let python = root.join("python-stub");
            grida_fx_providers::testing::write_program(
                &python,
                "#!/bin/sh\nexec python3 \"$(dirname \"$0\")/host.py\"\n",
            );
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .unwrap();
            let engine = Arc::new(
                Engine::new(
                    runtime.handle().clone(),
                    HostSpec::python(python, "python-stub", root.clone(), Vec::new()).unchecked(),
                    &root.join("cache"),
                    1,
                    Adapters::new(),
                    false,
                )
                .with_stand_in(Arc::new(crate::stand_in::StandIn::new(Arc::new(
                    CleanupAnswerer {
                        root: root.clone(),
                        checked: AtomicBool::new(false),
                    },
                )))),
            );
            let mut host = FakeHost::new().with_module(ModuleDescription::Described {
                path: "nodes/case.py".into(),
                types: vec![DescribedType {
                    attribute: "body".into(),
                    spec: TypeSpec {
                        name: "body".into(),
                        description: None,
                        inputs: IndexMap::new(),
                        params: IndexMap::new(),
                        outputs: IndexMap::new(),
                        judge: false,
                        calls: IndexMap::new(),
                        resources: Vec::new(),
                        tools: Vec::new(),
                        view: None,
                        version: Some(1),
                        retry: RetryMode::Service,
                    },
                }],
                closure: vec![ClosureEntry {
                    label: "nodes/case.py".into(),
                    path: root.join("nodes/case.py").to_string_lossy().into_owned(),
                }],
            });
            let mut planner = make_planner(
                &PlanRequest {
                    target: "workflow.yaml".into(),
                    cwd: root.clone(),
                    ..PlanRequest::default()
                },
                &mut host,
            )
            .unwrap();
            let plan = grida_fx_core::plan::make_plan(
                &mut planner,
                &mut host,
                None,
                engine.store.as_ref(),
            )
            .unwrap();
            assert!(plan.ok(), "{:?}", plan.problems);
            let folder = root.join("runs/one");
            let mut cancelling = None;
            let outcome = invoke(
                &engine,
                &mut planner,
                &mut host,
                plan,
                &RunOptions {
                    attempt: None,
                    folder: folder.clone(),
                    label: "runs/one".into(),
                    name: None,
                    yes_up_to: None,
                    require_estimates: false,
                    takes_file: String::new(),
                    ..RunOptions::default()
                },
                None,
                |_ready, control| {
                    if cancelled {
                        let control = Arc::clone(control);
                        let root = root.clone();
                        cancelling = Some(std::thread::spawn(move || {
                            let deadline = Instant::now() + Duration::from_secs(5);
                            while !root.join("tool-active").exists() {
                                assert!(
                                    Instant::now() < deadline,
                                    "the host did not start its tool"
                                );
                                std::thread::sleep(Duration::from_millis(5));
                            }
                            assert_eq!(
                                control.request_cancel(CancelSource::Cli),
                                crate::run_control::CancelAcceptance::Accepted,
                            );
                        }));
                    }
                    Ok(())
                },
            )
            .unwrap();
            if let Some(cancelling) = cancelling {
                cancelling.join().unwrap();
            }
            assert_eq!(outcome.cancelled, cancelled, "{outcome:?}");
            assert!(outcome.ok || cancelled, "{outcome:?}");
            let observed: serde_json::Value = serde_json::from_slice(
                &std::fs::read(root.join("shutdown-observation.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(
                observed,
                serde_json::json!({"tool_active": true, "terminal": false})
            );
            assert!(root.join("tool-ended").exists());
            assert!(root.join("stand-in-ended").exists());
            let pid = std::fs::read_to_string(root.join("tool-active")).unwrap();
            let status = std::process::Command::new("kill")
                .args(["-0", &pid])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(!status.success(), "the owned host survived finalization");
            let events = crate::events::read_events_tolerant(&folder.join("events.jsonl")).unwrap();
            assert!(events.iter().any(|event| event["event"]
                == if cancelled {
                    "run_cancelled"
                } else {
                    "run_finished"
                }));
        }
    }

    #[test]
    fn readiness_publishes_a_readable_record_before_execution() {
        use crate::host::process::HostSpec;
        use grida_fx_core::host::NoHost;
        use grida_fx_core::project::{PlanRequest, make_planner};
        use grida_fx_providers::Adapters;

        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        std::fs::write(root.join("workflow.yaml"), "fx: workflow/v1\nid: ready\ntitle: Readiness fixture\nsteps:\n  choose:\n    uses: fx/select@1\n    with: {first_of: [1]}\n").unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let engine = Arc::new(Engine::new(
            runtime.handle().clone(),
            HostSpec::python(
                root.join("unused-python"),
                "unused-python",
                root.clone(),
                Vec::new(),
            )
            .unchecked(),
            &root.join("cache"),
            1,
            Adapters::new(),
            false,
        ));
        let mut host = NoHost;
        let mut planner = make_planner(
            &PlanRequest {
                target: "workflow.yaml".into(),
                cwd: root.clone(),
                ..PlanRequest::default()
            },
            &mut host,
        )
        .unwrap();
        let plan =
            grida_fx_core::plan::make_plan(&mut planner, &mut host, None, engine.store.as_ref())
                .unwrap();
        assert!(plan.ok(), "{:?}", plan.problems);
        let folder = root.join("runs/one");
        let mut ready_called = false;
        let outcome = run_with_ready(
            Arc::clone(&engine),
            &mut planner,
            &mut host,
            plan.clone(),
            RunOptions {
                attempt: None,
                folder: folder.clone(),
                label: "runs/one".into(),
                name: None,
                yes_up_to: None,
                require_estimates: false,
                takes_file: String::new(),
                ..RunOptions::default()
            },
            |observed_folder| {
                ready_called = true;
                assert_eq!(observed_folder, folder);
                let snapshot = crate::observation::snapshot(observed_folder).unwrap();
                assert_eq!(snapshot.events.len(), 1);
                assert_eq!(snapshot.events[0]["event"], "run_started");
            },
        )
        .unwrap();
        assert!(ready_called);
        assert!(outcome.ok, "{outcome:?}");
        assert!(
            crate::observation::snapshot(&folder)
                .unwrap()
                .events
                .iter()
                .any(|event| event["event"] == "run_finished")
        );

        let unaccepted = root.join("runs/unaccepted");
        let error = run_with_fallible_ready(
            Arc::clone(&engine),
            &mut planner,
            &mut host,
            plan.clone(),
            RunOptions {
                folder: unaccepted.clone(),
                label: "runs/unaccepted".into(),
                ..RunOptions::default()
            },
            |_| Err(Error::internal("cannot save acceptance")),
        );
        assert_eq!(
            error,
            Err(RunError::Fatal(Error::internal("cannot save acceptance")))
        );
        let snapshot = crate::observation::snapshot(&unaccepted).unwrap();
        let events: Vec<_> = snapshot
            .events
            .iter()
            .map(|event| event["event"].as_str().unwrap())
            .collect();
        assert_eq!(events, ["run_started", "problem", "run_finished"]);
        assert_eq!(snapshot.events[2]["ok"], false);

        let mut refused = plan;
        refused
            .problems
            .push(Problem::new("choose", "deliberately refused"));
        let error = run_with_ready(
            engine,
            &mut planner,
            &mut host,
            refused,
            RunOptions {
                attempt: None,
                folder: root.join("runs/refused"),
                label: "runs/refused".into(),
                name: None,
                yes_up_to: None,
                require_estimates: false,
                takes_file: String::new(),
                ..RunOptions::default()
            },
            |_| panic!("a refused run cannot advertise a viewer"),
        );
        assert!(matches!(error, Err(RunError::Refused(_))));
    }

    fn instance(id: &str, step: &str, tools: &[&str], state: State) -> Instance {
        let spec = NodeSpec {
            name: "render".into(),
            description: None,
            inputs: IndexMap::new(),
            params: IndexMap::new(),
            outputs: IndexMap::new(),
            judge: false,
            capability: None,
            calls: IndexMap::new(),
            resources: Vec::new(),
            tools: tools.iter().map(|t| t.to_string()).collect(),
            view: None,
            version: Some(1),
            retry: Retry::Service,
        };
        Instance {
            id: id.into(),
            path: step.into(),
            step: step.into(),
            takes: vec![1],
            uses: "./nodes/render.py#render".into(),
            ty: Rc::new(ResolvedType {
                uses: "./nodes/render.py#render".into(),
                identity: "nodes/render.py#render@source:0".into(),
                spec: Rc::new(spec),
                origin: TypeOrigin::Project {
                    path: "nodes/render.py".into(),
                    attribute: "render".into(),
                },
                body: BodyKind::Project,
                source: None,
                drift: None,
            }),
            with: IndexMap::new(),
            needs: Vec::new(),
            state,
            identity: None,
            routes: IndexMap::new(),
            prices: Vec::new(),
            phase: 1,
            key: None,
            judges: None,
            judge_policy: None,
            judged_by: Vec::new(),
            view: serde_json::Value::Bool(false),
            preview: None,
            at_plan: false,
            budget: None,
            concurrency_group: None,
            concurrency: None,
            timeout_s: None,
            reason: None,
            reads: BTreeSet::new(),
            bindings: Vec::new(),
            interface_bindings: Vec::new(),
            display_scope: None,
        }
    }

    fn plan(instances: Vec<Instance>, problems: Vec<Problem>, ceiling: Option<Usd>) -> Plan {
        Plan {
            expansion: Expansion {
                instances: instances.into_iter().map(|i| (i.id.clone(), i)).collect(),
                ..Expansion::default()
            },
            problems,
            ceiling,
            cached: BTreeSet::new(),
        }
    }

    fn env_of(vars: HashMap<String, String>) -> impl Fn(&str) -> Option<String> {
        move |name| vars.get(name).cloned()
    }

    #[test]
    fn refusals_in_order() {
        let nothing = env_of(HashMap::new());
        let problems = vec![
            Problem::new("draw.with.prompt", "image.generate needs setting prompt"),
            Problem::new("join", "no step x"),
        ];
        let mut priced = instance("a#1", "a", &["blender>=4.2"], State::Planned);
        priced.prices = vec![grida_fx_core::expand::CallPrice {
            capability: "image.generate".into(),
            route: "img-a@acme".into(),
            calls: 1,
            low: Usd::ZERO,
            high: Usd::parse("0.5").unwrap(),
            capped: false,
            unknown: false,
        }];
        let tooled = vec![priced];
        assert_eq!(
            refusal(
                &plan(tooled.clone(), problems, None),
                true,
                &plan_billed(),
                &nothing
            )
            .as_deref(),
            Some(
                "the plan is refused:\ndraw.with.prompt: image.generate needs setting \
                 prompt\njoin: no step x"
            )
        );
        assert_eq!(
            refusal(
                &plan(tooled.clone(), Vec::new(), None),
                true,
                &plan_billed(),
                &nothing
            )
            .as_deref(),
            Some(
                "a live run needs a ceiling: pass --max-usd, or set budget.max_usd in the \
                 workflow or in fx.yaml"
            )
        );
        let ceiling = Some(Usd::parse("1").unwrap());
        assert!(
            refusal(
                &plan(tooled, Vec::new(), ceiling),
                true,
                &plan_billed(),
                &nothing
            )
            .unwrap()
            .starts_with("a program the run needs is not installed:")
        );
        assert_eq!(
            refusal(
                &plan(Vec::new(), Vec::new(), None),
                false,
                &plan_billed(),
                &nothing
            ),
            None
        );
        // On the user's own plan (a provider that bills a plan, priced at $0): no ceiling needed, and the
        // run is held to $0.
        let routed = |provider: &str| {
            let table = format!(
                "fx: routes/v1\nroutes:\n  - capability: image.generate\n    route: m@{provider}\n    \
                 price: {{ usd: 0 }}\n"
            );
            let document = grida_fx_core::yaml::load(table.as_bytes(), "routes.yaml").unwrap();
            let table =
                grida_fx_core::routes::RouteTable::from_document(&document, "routes.yaml").unwrap();
            let route = table.entries.values().next().unwrap().clone();
            let mut drawn = instance("b#1", "b", &[], State::Planned);
            drawn.routes.insert("image.generate".into(), route);
            plan(vec![drawn], Vec::new(), None)
        };
        let codex = routed("codex");
        assert_eq!(refusal(&codex, true, &plan_billed(), &nothing), None);
        assert_eq!(super::ceiling(&codex, true), Some(Usd::ZERO));
        assert_eq!(super::ceiling(&codex, false), None);
        // A route a project priced at $0 is not the user's plan: it still needs a ceiling.
        assert_eq!(
            refusal(&routed("openai"), true, &plan_billed(), &nothing).as_deref(),
            Some(
                "a live run needs a ceiling: pass --max-usd, or set budget.max_usd in the \
                 workflow or in fx.yaml"
            )
        );
        // No paid call at all: nothing to bound.
        let local = plan(
            vec![instance("c#1", "c", &[], State::Planned)],
            Vec::new(),
            None,
        );
        assert_eq!(refusal(&local, true, &plan_billed(), &nothing), None);
        assert_eq!(
            super::ceiling(&plan(Vec::new(), Vec::new(), ceiling_1()), true),
            ceiling_1()
        );
    }

    #[test]
    fn an_omitted_price_on_a_trusted_plan_provider_needs_neither_estimate_nor_usd_ceiling() {
        let document = grida_fx_core::yaml::load(
            b"fx: routes/v1\nroutes:\n  - capability: image.generate\n    route: m@codex\n",
            "routes.yaml",
        )
        .unwrap();
        let routes =
            grida_fx_core::routes::RouteTable::from_document(&document, "routes.yaml").unwrap();
        let route = routes.entries.values().next().unwrap().clone();
        let mut drawn = instance("draw#1", "draw", &[], State::Planned);
        drawn.prices = vec![grida_fx_core::expand::bind::call_price(
            &route,
            &IndexMap::new(),
            1,
        )];
        drawn.routes.insert("image.generate".into(), route);
        let mut planned = plan(vec![drawn], Vec::new(), None);
        planned.apply_plan_billing(&plan_billed());
        planned.require_estimates();
        assert!(planned.ok());
        assert_eq!(planned.unpriced_calls(), 0);
        assert_eq!(refusal(&planned, true, &plan_billed(), &|_| None), None);
        assert_eq!(super::ceiling(&planned, true), Some(Usd::ZERO));
    }

    /// The providers a live run's adapters say bill a plan: Codex.
    fn plan_billed() -> BTreeSet<String> {
        BTreeSet::from(["codex".to_string()])
    }

    fn ceiling_1() -> Option<Usd> {
        Some(Usd::parse("1").unwrap())
    }

    #[test]
    fn missing_tools_one_line_each_sorted_with_their_steps() {
        let dir = tempfile::tempdir().unwrap();
        let found = dir.path().join("magick");
        std::fs::write(&found, "").unwrap();
        let env = env_of(HashMap::from([(
            "GRIDA_FX_TOOL_MAGICK".to_string(),
            found.to_str().unwrap().to_string(),
        )]));
        let instances = vec![
            instance(
                "b#1",
                "scene['b'].render",
                &["blender>=4.2", "magick"],
                State::Planned,
            ),
            instance("a#1", "scene['a'].render", &["blender"], State::Maybe),
            instance("c#1", "audio-mix", &["sox-ng"], State::Planned),
            instance("d#1", "cut", &["ffmpeg"], State::Absent),
            instance("e#1", "zed", &["blender"], State::Planned),
        ];
        assert_eq!(
            refusal(
                &plan(instances, Vec::new(), None),
                false,
                &plan_billed(),
                &env
            )
            .as_deref(),
            Some(
                "a program the run needs is not installed:\nblender (for scene['a'].render, \
                 scene['b'].render, zed): install it, or set GRIDA_FX_TOOL_BLENDER\nsox-ng (for \
                 audio-mix): install it, or set GRIDA_FX_TOOL_SOX_NG"
            )
        );
    }

    #[test]
    fn folder_labels() {
        assert_eq!(
            in_folder("runs/one", "events.jsonl"),
            "runs/one/events.jsonl"
        );
        assert_eq!(in_folder("runs/one/", "plan.json"), "runs/one/plan.json");
        assert_eq!(in_folder("", "plan.json"), "plan.json");
    }

    #[test]
    fn instances_that_never_ran() {
        assert_eq!(never_ran(&[]), "never ran");
        assert_eq!(
            never_ran(&["a#1".to_string(), "b['x']#2".to_string()]),
            "never ran: it waits on a#1, b['x']#2"
        );
    }

    #[test]
    fn existing_outputs_leave_out_pending_and_missing_values() {
        let pending = Val::Pending(Box::new(grida_fx_core::val::Pending::of("a#1", None)));
        let outputs: IndexMap<String, Val> = [
            ("one".to_string(), Val::Number(1.0)),
            ("later".to_string(), pending.clone()),
            (
                "some".to_string(),
                Val::List(vec![Val::Number(2.0), pending]),
            ),
            ("gone".to_string(), Val::Missing),
            ("bad".to_string(), Val::Failed("b#1".into())),
            ("none".to_string(), Val::Null),
        ]
        .into();
        let existing = existing_outputs(&outputs);
        let kept: Vec<&String> = existing.keys().collect();
        assert_eq!(kept, ["one", "bad", "none"]);
    }

    #[test]
    fn node_started_lists_reads_routes_and_with() {
        let mut i = instance("join#1", "join", &[], State::Planned);
        i.preview = Some(Box::new(grida_fx_core::docs::workflow::Preview {
            video: "clip".into(),
            poster: Some("cover".into()),
        }));
        i.reads = ["b#1".to_string(), "join#1".to_string()].into();
        i.needs = vec!["c#1".into()];
        i.judges = Some("b#1".into());
        i.bindings.push(grida_fx_core::expand::wiring::Binding {
            source: "b#1".into(),
            source_port: "image".into(),
            target_port: "parts".into(),
            source_kind: grida_fx_core::expand::wiring::SourceKind::Output,
        });
        i.with.insert(
            "parts".into(),
            Val::Pending(Box::new(grida_fx_core::val::Pending::of("a#1", None))),
        );
        let Event::NodeStarted {
            id,
            take,
            reads,
            routes,
            with,
            ports,
            bindings,
            needs,
            judges,
            preview,
            ..
        } = node_started(&i)
        else {
            panic!();
        };
        assert_eq!(id, "join#1");
        assert_eq!(take, [1]);
        assert_eq!(reads, ["a#1", "b#1", "c#1"]);
        assert!(routes.is_empty());
        assert_eq!(with.keys().collect::<Vec<_>>(), ["parts"]);
        assert_eq!(
            ports,
            serde_json::json!({"inputs": {}, "outputs": {}, "params": {}})
        );
        assert_eq!(bindings, i.bindings);
        assert_eq!(needs, ["c#1"]);
        assert_eq!(judges.as_deref(), Some("b#1"));
        assert_eq!(preview.as_ref(), i.preview.as_deref());
        let started = node_started(&i);
        assert_eq!(
            started.node_display().unwrap().preview.as_ref(),
            i.preview.as_deref()
        );
        assert_eq!(
            started.to_fields()["preview"],
            serde_json::json!({"video":"clip","poster":"cover"})
        );
        i.preview = None;
        assert!(!node_started(&i).to_fields().contains_key("preview"));
    }

    #[test]
    fn budgets_by_instance_id() {
        let mut scoped = instance("scene['a'].draw#1", "scene['a'].draw", &[], State::Planned);
        scoped.budget = Some(("scene['a']".into(), Usd::parse("0.5").unwrap()));
        let e = Expansion {
            instances: [(scoped.id.clone(), scoped)].into_iter().collect(),
            ..Expansion::default()
        };
        assert_eq!(
            scopes_of(&e, "scene['a'].draw#1"),
            vec![("scene['a']".to_string(), Usd::parse("0.5").unwrap())]
        );
        assert!(scopes_of(&e, "other#1").is_empty());
    }

    #[test]
    fn failures_are_listed_in_listing_order() {
        let e = Expansion {
            instances: ["ok#1", "nope#1", "bang#1", "after#1"]
                .into_iter()
                .map(|id| {
                    let step = id.trim_end_matches("#1");
                    (id.to_string(), instance(id, step, &[], State::Planned))
                })
                .collect(),
            ..Expansion::default()
        };
        // In the order they happened to fail; an id the expansion does not list goes last.
        let mut failed: Vec<(String, Option<String>)> = ["gone#1", "bang#1", "after#1", "nope#1"]
            .into_iter()
            .map(|id| (id.to_string(), Some(format!("{id} failed"))))
            .collect();
        in_listing_order(&mut failed, &e);
        let ids: Vec<&str> = failed.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["nope#1", "bang#1", "after#1", "gone#1"]);
        assert_eq!(failed[0].1.as_deref(), Some("nope#1 failed"));
    }
}
