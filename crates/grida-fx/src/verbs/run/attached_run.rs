//! Authored workflows funded by the launcher's FX host. Ordinary planning, accounting and
//! scheduling run against an admitted catalog and the funding scope's private store.

use super::{Delivery, INTERRUPTED};
use crate::attached::{Receipt, Session};
use crate::cli::RunArgs;
use crate::print::{labelled, print_line};
use crate::verbs::{event_name, read_log, run_catalog};
use grida_fx_core::Error;
use grida_fx_core::money::Usd;
use grida_fx_core::plan::{Estimate, output, render};
use grida_fx_core::project::{
    BoundRoutes, PlanRequest, Target, make_bound_planner, workflow_record_target,
};
use grida_fx_core::routes::RouteTable;
use grida_fx_core::val::Val;
use grida_fx_runtime::runner::{self, RunError, RunOptions};
use grida_fx_runtime::store::Store;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const KIND: &str = "workflow";
const MISSING_DEFERRED_ROUTING: &str =
    "the hosted workflow lacks its approved deferred routing settings";
const CHANGED_DEFERRED_ROUTING: &str = "the hosted workflow plan changed; restore its original routing settings or start a new approved run";

/// Private reconstruction data. The run record itself continues to carry only portable labels.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SavedWorkflow {
    target: String,
    cwd: PathBuf,
    project: PathBuf,
    inputs: Value,
    #[serde(default)]
    caller_workspace: Option<PathBuf>,
    #[serde(default)]
    input_sources: BTreeMap<String, PathBuf>,
    arguments: Vec<String>,
    project_routes: Vec<String>,
    graph_digest: String,
    #[serde(default)]
    deferred_routing_digest: Option<String>,
    defaulted_inputs_digest: Option<String>,
    workflow: String,
    routes: Vec<Value>,
    defaults: BTreeMap<String, String>,
    bindings: BTreeMap<String, BTreeMap<String, String>>,
    destinations: BTreeMap<String, PathBuf>,
}

/// The facts used to reconstruct a receipt written before it had a separate routing digest.
struct LegacyApproval {
    routes: Vec<Value>,
    forecast: Estimate,
}

impl LegacyApproval {
    fn from_record(saved: &SavedWorkflow, graph: &Value) -> Option<Self> {
        let mut routes = BTreeMap::new();
        for route in &saved.routes {
            let capability = route["capability"].as_str()?;
            let selector = route["route"].as_str()?;
            let binding = saved.bindings.get(capability)?.get(selector)?;
            if routes
                .insert(
                    (capability, selector),
                    json!({"route": route, "binding": binding}),
                )
                .is_some()
            {
                return None;
            }
        }
        let estimate = &graph["estimate"];
        let unpriced_calls = estimate
            .get("unpriced_calls")
            .map_or(Some(0), Value::as_u64)?;
        let (low, high) = if unpriced_calls == 0 {
            ("low_usd", "high_usd")
        } else {
            ("known_low_usd", "known_high_usd")
        };
        Some(Self {
            routes: routes.into_values().collect(),
            forecast: Estimate {
                low: Usd::from_value(&estimate[low]).ok()?,
                high: Usd::from_value(&estimate[high]).ok()?,
                unpriced_calls,
            },
        })
    }
}

pub(super) fn execute(args: &RunArgs, cwd: PathBuf, session: &Session) -> Result<u8, Error> {
    if args.resolved_models.is_some() || args.stand_in.is_some() {
        return Err(Error::usage(
            "the attached host supplies model facts and provider bindings",
        ));
    }
    if args.open || args.standalone {
        return Err(Error::usage(format!(
            "use {} inspect OPERATION_ID --standalone to open an accepted hosted run",
            crate::invoker::command(),
        )));
    }
    if args.recover {
        let receipt = match (&args.run, &args.resume) {
            (Some(label), None) => select(session, label, &cwd)?,
            (None, Some(name)) => {
                let request = request(args, &cwd, None)?;
                let mut host = crate::print::planning_host(&request.target, &request.cwd);
                let (workflow, source) = workflow_record_target(&request, &mut host)?;
                let folder =
                    run_catalog::resume_named(&session.runs_dir(), &workflow, &source, name)?;
                session.receipt_for_run(&folder)?
            }
            _ => {
                return Err(Error::usage(
                    "--recover needs an existing --run or --resume",
                ));
            }
        };
        return run_saved(session, &receipt, args.wait_for_answers, false);
    }
    if args.run.is_some() || args.resume.is_some() {
        return Err(Error::usage(
            "use --live --recover to continue an existing attached workflow",
        ));
    }
    if let Some(name) = &args.name {
        run_catalog::validate_name(name)?;
    }
    let max = args
        .max_usd
        .as_deref()
        .map(|amount| crate::verbs::planning::amount("--max-usd", amount))
        .transpose()?;
    let yes_up_to = args
        .yes_up_to
        .as_deref()
        .map(|amount| crate::verbs::planning::amount("--yes-up-to", amount))
        .transpose()?;
    let request = request(args, &cwd, max)?;
    let mut host = crate::print::planning_host(&request.target, &request.cwd);
    let bound = BoundRoutes {
        catalog: session.routes(),
        defaults: session.defaults(),
    };
    let mut planner = make_bound_planner(&request, &mut host, bound)?;
    let destinations = destinations(args, &cwd, &planner)?;
    if !destinations.is_empty() {
        session.require_explicit_publisher()?;
    }
    let runtime = crate::engine::runtime()?;
    let engine = crate::engine::engine_for(
        &runtime,
        &planner,
        args.live,
        None,
        std::slice::from_ref(&cwd),
        None,
    )?;
    let completed = (|| {
        let mut plan = crate::engine::plan(&engine, &mut planner, &mut host)?;
        if args.require_estimates {
            plan.require_estimates();
        }
        if !plan.ok() {
            print_line(&render::render(&plan, &planner));
            return Ok(1);
        }
        if plan.expansion.outputs.values().any(Val::may_contain_files) {
            session.require_publisher()?;
        }
        let graph_digest = output::plan_digest(&plan, &planner)
            .ok_or_else(|| Error::plan("the workflow has no resolved plan identity"))?;
        let plan_id = crate::verbs::planning::approval_plan_id(session, &plan, &planner)
            .ok_or_else(|| Error::plan("the workflow has no resolved approval identity"))?;
        let ceiling = if args.live {
            plan.ceiling
        } else {
            Some(Usd::ZERO)
        };
        let workflow = &planner.workflow.workflow.id;
        let Some(approval) = session.authorize(
            KIND,
            &plan_id,
            plan.estimate(),
            ceiling,
            json!({
                "workflow": workflow, "source": planner.workflow.source, "name": args.name,
                "live": args.live,
            }),
        )?
        else {
            print_line("refused: the FX host declined the workflow plan");
            return Ok(1);
        };
        plan.ceiling = Some(approval.ceiling);
        planner.max_usd = plan.ceiling;
        print_line(&render::render(&plan, &planner));
        if let Some(message) =
            runner::refused(&plan, engine.live, &engine.adapters.plan_providers())
        {
            print_line(&format!("refused: {message}"));
            return Ok(1);
        }
        let caller_workspace = crate::node_relay::workspace_root().map(Path::to_owned);
        let mut input_sources = BTreeMap::new();
        let inputs = input_value(
            &Val::Object(planner.inputs.given.clone()),
            "",
            &mut input_sources,
        )?;
        let saved = SavedWorkflow {
            target: mapped_target(&args.target, crate::node_relay::caller_path)?,
            cwd: crate::node_relay::caller_path(&cwd)?,
            project: crate::node_relay::caller_path(&planner.project.root)?,
            inputs,
            caller_workspace,
            input_sources,
            arguments: args.arg.clone(),
            project_routes: args
                .routes
                .iter()
                .map(|path| mapped_argument(path, crate::node_relay::caller_path))
                .collect::<Result<_, _>>()?,
            graph_digest,
            deferred_routing_digest: (!plan.expansion.pending.is_empty()).then(|| {
                grida_fx_core::value::digest(&crate::verbs::planning::workflow_routing(&planner))
            }),
            defaulted_inputs_digest: crate::verbs::repeat::defaulted_file_inputs_digest(&planner),
            workflow: workflow.clone(),
            routes: bound
                .catalog
                .entries
                .values()
                .map(crate::verbs::call::host::route_entry)
                .collect(),
            defaults: bound.defaults.clone(),
            bindings: admitted_bindings(session)?,
            destinations,
        };
        let recovery = serde_json::to_value(&saved)
            .map_err(|_| Error::internal("could not record workflow recovery context"))?;
        session.prepare_scope()?;
        let folder = match &args.name {
            Some(name) => run_catalog::create_named(
                &session.runs_dir(),
                workflow,
                &planner.workflow.source,
                name,
            )?,
            None => session.runs_dir().join(&approval.id),
        };
        let label = args
            .name
            .as_ref()
            .map_or_else(|| approval.id.clone(), |name| format!("{workflow}/{name}"));
        let options = RunOptions {
            folder: folder.clone(),
            label: label.clone(),
            name: args.name.clone(),
            wait_for_answers: args.wait_for_answers,
            require_estimates: args.require_estimates,
            yes_up_to,
            ..RunOptions::default()
        };
        let mut accepted = false;
        let outcome = runner::run_with_fallible_ready(
            engine.clone(),
            &mut planner,
            &mut host,
            plan,
            options,
            |ready| {
                session.accept(&approval, KIND, ready, recovery)?;
                accepted = true;
                crate::interrupt::runner_started();
                print_line(&labelled("operation", &approval.id));
                print_line(&labelled("run", &label));
                Ok(())
            },
        );
        crate::interrupt::runner_ended();
        if outcome.is_err() && !accepted && session.receipt(&approval.id).is_err() {
            // No paid work could start without acceptance. Release only this new claim.
            let _ = std::fs::remove_dir_all(&folder);
        }
        finish(session, &approval.id, outcome, Some(&saved.destinations))
    })();
    crate::engine::shutdown(&runtime, &engine);
    completed
}

fn request(args: &RunArgs, cwd: &Path, max_usd: Option<Usd>) -> Result<PlanRequest, Error> {
    Ok(PlanRequest {
        target: args.target.clone(),
        cwd: cwd.to_owned(),
        input_files: args.inputs.clone(),
        rest: args.rest.clone(),
        arguments: crate::args::parse_arguments(&args.arg)?,
        routes: args.routes.clone(),
        max_usd,
        builtin_routes: crate::engine::builtin_routes()?,
    })
}

// Capture the values already admitted by the planner. In particular, an SDK may remove
// its temporary argument file when its CLI invocation ends. File inputs still refer to
// the original source files and must match the original plan's digests on recovery.
fn input_value(
    value: &Val,
    pointer: &str,
    file_sources: &mut BTreeMap<String, PathBuf>,
) -> Result<Value, Error> {
    match value {
        Val::File(file) => {
            let location = file.location.as_deref().ok_or_else(|| {
                Error::input("a hosted input file has no recoverable source path")
            })?;
            let path = crate::node_relay::caller_path(location)?;
            if crate::node_relay::workspace_root().is_some() {
                file_sources.insert(pointer.to_owned(), path.clone());
            }
            path_text(path).map(Value::from)
        }
        Val::Object(entries) => entries
            .iter()
            .map(|(key, value)| {
                let key_part = key.replace('~', "~0").replace('/', "~1");
                input_value(value, &format!("{pointer}/{key_part}"), file_sources)
                    .map(|value| (key.clone(), value))
            })
            .collect::<Result<serde_json::Map<_, _>, _>>()
            .map(Value::Object),
        Val::List(items) => items
            .iter()
            .enumerate()
            .map(|(index, value)| input_value(value, &format!("{pointer}/{index}"), file_sources))
            .collect::<Result<_, _>>()
            .map(Value::Array),
        Val::Collection(items) => items
            .items
            .iter()
            .enumerate()
            .map(|(index, (_, value))| {
                input_value(value, &format!("{pointer}/{index}"), file_sources)
            })
            .collect::<Result<_, _>>()
            .map(Value::Array),
        value => value
            .plain()
            .ok_or_else(|| Error::input("a hosted workflow input is unresolved")),
    }
}

fn path_text(path: PathBuf) -> Result<String, Error> {
    path.into_os_string()
        .into_string()
        .map_err(|_| Error::usage("a hosted workflow path needs UTF-8"))
}

fn mapped_argument(
    text: &str,
    map: impl FnOnce(&Path) -> Result<PathBuf, Error>,
) -> Result<String, Error> {
    if Path::new(text).is_absolute() {
        path_text(map(Path::new(text))?)
    } else {
        Ok(text.to_owned())
    }
}

fn mapped_target(
    text: &str,
    map: impl FnOnce(&Path) -> Result<PathBuf, Error>,
) -> Result<String, Error> {
    match Target::parse(text) {
        Target::Workflow(target) => mapped_argument(&target, map),
        Target::Builder { file, function } => {
            Ok(format!("{}:{function}", mapped_argument(&file, map)?))
        }
    }
}

fn destinations(
    args: &RunArgs,
    cwd: &Path,
    planner: &grida_fx_core::project::Planner,
) -> Result<BTreeMap<String, PathBuf>, Error> {
    let declared: Vec<_> = planner
        .workflow
        .workflow
        .outputs
        .keys()
        .map(String::as_str)
        .collect();
    let cwd = crate::node_relay::caller_path(cwd)?;
    let mut destinations = BTreeMap::new();
    for pair in &args.deliver {
        let delivery = Delivery::parse(pair)?;
        delivery.check_name(&declared)?;
        if destinations
            .insert(delivery.name, cwd.join(delivery.pattern))
            .is_some()
        {
            return Err(Error::usage(
                "an attached output takes one delivery destination",
            ));
        }
    }
    Ok(destinations)
}

fn select(session: &Session, label: &str, cwd: &Path) -> Result<Receipt, Error> {
    if grida_fx_core::value::is_fresh_id(label) {
        return session.receipt(label);
    }
    if cwd.join(label).is_dir() {
        return session.receipt_for_run(&cwd.join(label));
    }
    if let Some((workflow, name)) = label.split_once('/')
        && let Some(run) = run_catalog::resolve(&session.runs_dir(), workflow, Some(name))?
    {
        return session.receipt_for_run(&run);
    }
    Err(Error::usage("the attached workflow run was not found"))
}

pub(crate) fn resume_attached(
    label: &str,
    options: &crate::cli::SavedRunOptions,
) -> Result<u8, Error> {
    let session = crate::attached::current()
        .ok_or_else(|| Error::usage("the workflow needs its original FX host attachment"))?;
    if !options.live {
        return Err(Error::usage("attached workflow recovery needs --live"));
    }
    let receipt = select(
        session,
        label,
        &crate::verbs::planning::working_directory()?,
    )?;
    if receipt.kind == "call" {
        return crate::verbs::call::recover_attached(&receipt, options.collect_only);
    }
    run_saved(
        session,
        &receipt,
        options.wait_for_answers,
        options.collect_only,
    )
}

fn run_saved(
    session: &Session,
    receipt: &Receipt,
    wait_for_answers: bool,
    collect_only: bool,
) -> Result<u8, Error> {
    if receipt.kind != KIND {
        return Err(Error::usage("this hosted operation is not a workflow run"));
    }
    let events = read_log(&receipt.run, &receipt.id, true)?;
    if crate::attached::completed_run(&events) {
        return if collect_only {
            Ok(0)
        } else {
            crate::attached::operation("deliver", &receipt.id)
        };
    }
    let mut saved: SavedWorkflow = serde_json::from_value(receipt.recovery.clone())
        .map_err(|_| Error::usage("the hosted workflow lacks its original execution context"))?;
    let mut legacy_approval = None;
    if saved.deferred_routing_digest.is_none() {
        let graph = crate::verbs::read_plan(&receipt.run, &receipt.id)?;
        let repeats = graph["pending"]
            .as_array()
            .ok_or_else(|| Error::plan(MISSING_DEFERRED_ROUTING))?;
        if !repeats.is_empty() {
            legacy_approval = Some(
                LegacyApproval::from_record(&saved, &graph)
                    .ok_or_else(|| Error::plan(MISSING_DEFERRED_ROUTING))?,
            );
        }
    }
    if let Some(workspace) = &saved.caller_workspace {
        if crate::node_relay::workspace_root() != Some(workspace) {
            return Err(Error::usage(
                "recovery needs the original confined workflow workspace",
            ));
        }
        saved.cwd = crate::node_relay::staged_path(&saved.cwd)?;
        saved.project = crate::node_relay::staged_path(&saved.project)?;
        saved.target = mapped_target(&saved.target, crate::node_relay::staged_path)?;
        for route in &mut saved.project_routes {
            *route = mapped_argument(route, crate::node_relay::staged_path)?;
        }
        for (pointer, path) in saved.input_sources {
            let value = saved
                .inputs
                .pointer_mut(&pointer)
                .ok_or_else(|| Error::usage("the hosted workflow lacks a recorded file input"))?;
            *value = Value::from(path_text(crate::node_relay::staged_path(&path)?)?);
        }
    }
    if saved.cwd.canonicalize().ok().as_ref() != Some(&saved.cwd) {
        return Err(Error::usage(
            "the hosted workflow's working directory is unavailable",
        ));
    }
    let expected = events
        .iter()
        .rfind(|event| event_name(event) == Some("run_started"))
        .and_then(|event| event["invocation_id"].as_str())
        .ok_or_else(|| Error::usage("the hosted workflow has no retained invocation"))?;
    let recovery_calls = crate::attached::retained_call_keys(&events);
    verify_job_bindings(session, &recovery_calls, &saved.bindings)?;
    let catalog = RouteTable::from_document(
        &json!({ "fx": "routes/v1", "routes": saved.routes }),
        "admitted host routes",
    )?;
    let inputs_root = if saved.caller_workspace.is_some() {
        &saved.cwd
    } else {
        &receipt.run
    };
    let mut inputs = tempfile::NamedTempFile::new_in(inputs_root)
        .map_err(|error| Error::io("hosted workflow inputs", &error))?;
    serde_json::to_writer(inputs.as_file_mut(), &saved.inputs)
        .map_err(|_| Error::internal("could not restore hosted workflow inputs"))?;
    let request = PlanRequest {
        target: saved.target,
        cwd: saved.cwd,
        input_files: vec![
            inputs
                .path()
                .to_str()
                .ok_or_else(|| {
                    Error::usage("the hosted workflow's input directory needs a UTF-8 path")
                })?
                .into(),
        ],
        routes: saved.project_routes,
        arguments: crate::args::parse_arguments(&saved.arguments)?,
        max_usd: Some(receipt.ceiling),
        builtin_routes: crate::engine::builtin_routes()?,
        ..PlanRequest::default()
    };
    let mut host = crate::print::planning_host(&request.target, &request.cwd);
    let mut planner = make_bound_planner(
        &request,
        &mut host,
        BoundRoutes {
            catalog: &catalog,
            defaults: &saved.defaults,
        },
    )?;
    if planner.project.root != saved.project || planner.workflow.workflow.id != saved.workflow {
        return Err(Error::usage(
            "the hosted workflow no longer selects its original project",
        ));
    }
    if let Some(digest) = &saved.deferred_routing_digest
        && *digest
            != grida_fx_core::value::digest(&crate::verbs::planning::workflow_routing(&planner))
    {
        return Err(Error::plan(CHANGED_DEFERRED_ROUTING));
    }
    let runtime = crate::engine::runtime()?;
    let engine = crate::engine::engine_for(
        &runtime,
        &planner,
        true,
        None,
        std::slice::from_ref(&request.cwd),
        None,
    )?;
    let recovered = (|| {
        let plan = crate::engine::plan(&engine, &mut planner, &mut host)?;
        if !plan.expansion.pending.is_empty()
            && saved.deferred_routing_digest.is_none()
            && legacy_approval.is_none()
        {
            return Err(Error::plan(MISSING_DEFERRED_ROUTING));
        }
        if !plan.ok()
            || output::plan_digest(&plan, &planner).as_deref() != Some(&saved.graph_digest)
            || crate::verbs::repeat::defaulted_file_inputs_digest(&planner)
                != saved.defaulted_inputs_digest
        {
            return Err(Error::plan(
                "the hosted workflow plan changed; restore the original workflow or start a new approved run",
            ));
        }
        if let Some(legacy) = &legacy_approval
            && crate::verbs::planning::approval_id_from_facts(
                &plan,
                &planner,
                &legacy.routes,
                legacy.forecast,
            )
            .as_deref()
                != Some(&receipt.plan_id)
        {
            return Err(Error::plan(CHANGED_DEFERRED_ROUTING));
        }
        let options = RunOptions {
            folder: receipt.run.clone(),
            label: receipt.id.clone(),
            recover: true,
            recovery_calls: Some(recovery_calls),
            existing: true,
            wait_for_answers,
            ..RunOptions::default()
        };
        let outcome = runner::run_with_guarded_ready(
            engine.clone(),
            &mut planner,
            &mut host,
            plan,
            options,
            Some(expected),
            |_| {
                crate::interrupt::runner_started();
                session.reannounce(receipt);
                print_line(&labelled("operation", &receipt.id));
                print_line(&labelled("mode", "recovery only"));
                Ok(())
            },
        );
        crate::interrupt::runner_ended();
        finish(
            session,
            &receipt.id,
            outcome,
            (!collect_only).then_some(&saved.destinations),
        )
    })();
    crate::engine::shutdown(&runtime, &engine);
    recovered
}

fn admitted_bindings(
    session: &Session,
) -> Result<BTreeMap<String, BTreeMap<String, String>>, Error> {
    let mut bindings = BTreeMap::<_, BTreeMap<_, _>>::new();
    for route in session.routes().entries.values() {
        let identity = session
            .binding_facts(route)
            .ok_or_else(|| Error::internal("an admitted route has no host binding"))?;
        bindings
            .entry(route.capability.clone())
            .or_default()
            .insert(route.id(), identity);
    }
    Ok(bindings)
}

fn verify_job_bindings(
    session: &Session,
    keys: &BTreeSet<String>,
    bindings: &BTreeMap<String, BTreeMap<String, String>>,
) -> Result<(), Error> {
    let store = Store::open(&session.cache_dir());
    for key in keys {
        let Some(job) = store.load_job(key)?.filter(|job| job.handle.is_some()) else {
            continue;
        };
        let saved = bindings
            .get(&job.capability)
            .and_then(|routes| routes.get(&job.route.id));
        let current = session
            .routes()
            .resolve(&job.capability, &job.route.id)
            .ok()
            .filter(|route| route.fingerprint() == job.route.fingerprint)
            .and_then(|route| session.binding_facts(route));
        if saved.is_none() || saved != current.as_ref() {
            return Err(Error::route(format!(
                "collection needs the original host binding for {}",
                job.route.id,
            )));
        }
    }
    Ok(())
}

fn finish(
    session: &Session,
    id: &str,
    outcome: Result<runner::RunOutcome, RunError>,
    destinations: Option<&BTreeMap<String, PathBuf>>,
) -> Result<u8, Error> {
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(RunError::Refused(message)) => {
            print_line(&format!("refused: {message}"));
            return Ok(1);
        }
        Err(RunError::Fatal(error)) => return Err(error),
    };
    if outcome.cancelled {
        return Ok(INTERRUPTED);
    }
    let status = if outcome.ok {
        "ok"
    } else if outcome.paused {
        "paused"
    } else if outcome.incomplete {
        "incomplete"
    } else {
        "failed"
    };
    print_line(&labelled(
        "result",
        &format!("{status}   booked {}", outcome.charged.dollars_2()),
    ));
    for (step, reason) in &outcome.failed {
        print_line(&labelled(
            "failed",
            &format!(
                "{step}: {}",
                reason.as_deref().unwrap_or("no reason recorded")
            ),
        ));
    }
    if let Some(reason) = &outcome.stopped {
        print_line(&labelled("stopped", reason));
    }
    if !outcome.ok {
        return Ok(1);
    }
    if let Some(destinations) = destinations {
        let delivered = session.deliver(id, &outcome.folder, &outcome.outputs, destinations)?;
        for (name, path) in delivered {
            print_line(&labelled("delivered", &format!("{name} {path}")));
        }
    }
    Ok(0)
}
