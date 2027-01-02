//! Direct CLI calls admitted by the attached launcher.

use super::{CallArgs, Delivery, Report, fresh_id, host, video_facts};
use crate::attached::{Receipt, Session};
use crate::{engine, interrupt};
use grida_fx_core::Error;
use grida_fx_core::docs::project::Project;
use grida_fx_core::host::NoHost;
use grida_fx_core::money::Usd;
use grida_fx_core::plan::output::plan_digest;
use grida_fx_core::project::{
    BoundRoutes, GenerationCall, GenerationCapability, PlanRequest, make_bound_call_planner,
    make_host_call_planner,
};
use grida_fx_core::routes::RouteTable;
use grida_fx_core::val::Val;
use grida_fx_runtime::engine::Engine;
use grida_fx_runtime::runner::{self, RunError, RunOptions};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(super) fn execute(
    session: &Session,
    args: &CallArgs,
    capability: GenerationCapability,
    inputs: &Map<String, Value>,
    request: PlanRequest,
    report: &mut Report,
) -> Result<u8, Error> {
    if args.stand_in.is_some() {
        return Err(Error::usage(
            "a hosted call uses the attached provider binding",
        ));
    }
    let caller_cwd = crate::supervised::caller_cwd();
    let destination = args
        .out
        .as_deref()
        .map(|path| Delivery::validate(caller_cwd.as_deref().unwrap_or(&request.cwd), path))
        .transpose()?;
    let project = Project::find(&request.cwd)?;
    let name = capability.name();
    let candidate = args
        .route
        .as_deref()
        .or_else(|| {
            project
                .document
                .routes
                .get(name)
                .map(|route| route.route.as_str())
        })
        .or_else(|| session.defaults().get(name).map(String::as_str));
    let Some(candidate) = candidate else {
        report.failure(
            "refused",
            Some("no_route"),
            "select an admitted route with --route",
            Value::Null,
        );
        return Ok(1);
    };
    let route = match session.routes().resolve_selector(
        name,
        candidate,
        project
            .document
            .provider_preferences
            .get(name)
            .map(String::as_str),
    ) {
        Ok(route) => route,
        Err(message) => {
            report.failure("refused", Some("unsupported_route"), &message, Value::Null);
            return Ok(1);
        }
    };
    let selector = route.id();
    report.route = Some(selector.clone());
    if let Err(message) = grida_fx_core::video_duration::validate(
        route,
        inputs.get("duration").and_then(Value::as_f64),
    ) {
        report.failure(
            "refused",
            Some("invalid_input"),
            &message,
            json!(grida_fx_core::video_duration::diagnostic()),
        );
        return Ok(1);
    }
    if !host::valid_generation_inputs(capability, &Value::Object(inputs.clone()), route) {
        report.failure(
            "refused",
            Some("invalid_input"),
            "the selected route does not accept these inputs",
            Value::Null,
        );
        return Ok(1);
    }
    let mut host_node = NoHost;
    let mut planner = make_bound_call_planner(
        &request,
        GenerationCall {
            capability,
            route: Some(&selector),
            inputs,
            export: report.export,
        },
        &mut host_node,
        BoundRoutes {
            catalog: session.routes(),
            defaults: session.defaults(),
        },
    )?;
    let fresh = args.fresh.then(fresh_id).transpose()?;
    planner.fresh_id = fresh.clone();
    let runtime = engine::runtime()?;
    let worker = worker(session, &runtime, &request.cwd, args.live)?;
    let mut plan = engine::plan(&worker, &mut planner, &mut host_node)?;
    let forecast = plan.estimate();
    report.ceiling = plan.ceiling;
    report.forecast = Some(forecast);
    if let Some(message) = runner::refused(&plan, false, &worker.adapters.plan_providers()) {
        report.failure("refused", None, &message, Value::Null);
        return Ok(1);
    }
    if args.dry_run {
        report.status = "planned";
        return Ok(0);
    }
    let publishing = session.require_publisher().and_then(|()| {
        if destination.is_some() {
            session.require_explicit_publisher()?;
        }
        Ok(())
    });
    if let Err(error) = publishing {
        report.failure(
            "refused",
            Some("delivery_required"),
            &error.message,
            Value::Null,
        );
        return Ok(1);
    }
    let plan_id = plan_digest(&plan, &planner)
        .ok_or_else(|| Error::internal("the hosted call has no plan identity"))?;
    let subject = json!({"capability":name,"route":selector});
    let ceiling = if args.live {
        plan.ceiling
    } else {
        Some(Usd::ZERO)
    };
    let Some(approval) = session.authorize("call", &plan_id, forecast, ceiling, subject)? else {
        report.failure(
            "refused",
            Some("host_declined"),
            "the host declined this call",
            Value::Null,
        );
        return Ok(1);
    };
    let uncached = || {
        plan.live()
            .filter(|instance| !plan.cached.contains(&instance.id))
    };
    let allowance = uncached().map(|instance| instance.high()).sum::<Usd>();
    if args.live
        && (approval.ceiling < allowance
            || (approval.ceiling == Usd::ZERO
                && uncached().any(|instance| instance.unknown_calls() != 0)))
    {
        report.failure(
            "refused",
            Some("budget_required"),
            "the approved spending ceiling does not cover the call",
            Value::Null,
        );
        return Ok(1);
    }
    let destinations: BTreeMap<String, PathBuf> = destination
        .map(|delivery| BTreeMap::from([(capability.output().to_owned(), delivery.requested)]))
        .unwrap_or_default();
    let mut recovery = json!({
        "capability":name,"route":selector,"inputs":inputs,"fresh_id":fresh,
        "route_entry":host::route_entry(route),"binding":session.binding_facts(route),
        "destinations":destinations,
    });
    if let Some(export) = report.export {
        recovery["export"] = json!(export);
    }
    session.prepare_scope()?;
    let run = session.runs_dir().join(&approval.id);
    let label = format!("hosted call {}", approval.id);
    plan.ceiling = Some(approval.ceiling);
    report.ceiling = plan.ceiling;
    let result = runner::run_with_fallible_ready(
        Arc::clone(&worker),
        &mut planner,
        &mut host_node,
        plan,
        RunOptions {
            folder: run.clone(),
            label,
            single_attempt: true,
            ..RunOptions::default()
        },
        |ready| {
            session.accept(&approval, "call", ready, recovery)?;
            report.run = Some(if caller_cwd.is_some() {
                approval.id.clone()
            } else {
                run.to_string_lossy().into_owned()
            });
            report.invocation = Some(ready.invocation_id.clone());
            report.operation = Some(approval.id.clone());
            Ok(())
        },
    );
    interrupt::runner_ended();
    engine::shutdown(&runtime, &worker);
    let outcome = match result {
        Ok(outcome) => outcome,
        Err(RunError::Refused(message)) => {
            report.failure("refused", None, &message, Value::Null);
            return Ok(1);
        }
        Err(RunError::Fatal(error)) => return Err(error),
    };
    report.charged = Some(outcome.charged);
    if outcome.cancelled {
        report.status = "cancelled";
        return Ok(super::INTERRUPTED);
    }
    let events = super::super::read_log(&run, "hosted call", true)?;
    report.read_execution(&events);
    let port = capability.output();
    if !outcome.ok || !outcome.outputs.contains_key(port) {
        if report.error.is_null() {
            report.failure(
                "failed",
                None,
                "the hosted call has no completed output",
                Value::Null,
            );
        }
        return Ok(1);
    }
    if let Some(Val::File(file)) = outcome.outputs.get(port) {
        report.media_kind = Some(file.kind.clone());
        let artifact_root = if caller_cwd.is_some() {
            Path::new(&approval.id)
        } else {
            &run
        };
        report.artifact = grida_fx_runtime::folder::output_files(port, &Val::File(file.clone()))
            .into_iter()
            .next()
            .map(|(path, _)| artifact_root.join(path).to_string_lossy().into_owned());
    }
    if capability == GenerationCapability::Video
        && let Some(node) = events
            .iter()
            .rfind(|event| event["event"] == "node_finished")
    {
        report.data = Some(json!({"facts":video_facts(&node["facts"])}));
    }
    match session.deliver(&approval.id, &run, &outcome.outputs, &destinations) {
        Ok(paths) => {
            report.output = paths.get(port).cloned();
            report.status = "ok";
            Ok(0)
        }
        Err(error) => {
            report.failure(
                "failed",
                Some("delivery_failed"),
                &error.message,
                Value::Null,
            );
            Ok(1)
        }
    }
}

fn worker(
    session: &Session,
    runtime: &tokio::runtime::Runtime,
    cwd: &Path,
    live: bool,
) -> Result<Arc<Engine>, Error> {
    let _guard = runtime.enter();
    Ok(Arc::new(
        Engine::without_node_hosts(
            runtime.handle().clone(),
            cwd.to_owned(),
            &session.cache_dir(),
            session.adapters(live)?,
            live,
        )
        .with_private_roots([cwd.to_owned(), session.runs_dir(), session.cache_dir()]),
    ))
}

pub(crate) fn recover(receipt: &Receipt, collect_only: bool) -> Result<u8, Error> {
    let session = crate::attached::current()
        .ok_or_else(|| Error::usage("attach the original FX host to recover this call"))?;
    let events = super::super::read_log(&receipt.run, "hosted call", true)?;
    if crate::attached::completed_run(&events) {
        return if collect_only {
            Ok(0)
        } else {
            crate::attached::operation("deliver", &receipt.id)
        };
    }
    let invalid = || Error::usage("the original hosted call could not be recovered");
    let stored = &receipt.recovery;
    let name = stored["capability"].as_str().ok_or_else(invalid)?;
    let selector = stored["route"].as_str().ok_or_else(invalid)?;
    let fresh = stored["fresh_id"].as_str();
    let capability = GenerationCapability::from_name(name).ok_or_else(invalid)?;
    let inputs = stored["inputs"].as_object().ok_or_else(invalid)?;
    let routes = RouteTable::from_document(
        &json!({"fx":"routes/v1","routes":[stored["route_entry"]]}),
        "admitted host route",
    )
    .map_err(|_| invalid())?;
    let current = session
        .routes()
        .resolve(name, selector)
        .map_err(|_| invalid())?;
    if json!(session.binding_facts(current)) != stored["binding"] {
        return Err(Error::usage(
            "the original hosted call needs a compatible route binding",
        ));
    }
    let expected = events
        .iter()
        .rfind(|event| event["event"] == "run_started")
        .and_then(|event| event["invocation_id"].as_str())
        .ok_or_else(invalid)?;
    let mut planner = make_host_call_planner(
        &receipt.run,
        routes,
        Some(receipt.ceiling),
        GenerationCall {
            capability,
            route: Some(selector),
            inputs,
            export: stored
                .get("export")
                .map(|value| serde_json::from_value(value.clone()))
                .transpose()
                .map_err(|_| invalid())?,
        },
    )?;
    planner.fresh_id = fresh.map(str::to_owned);
    let runtime = engine::runtime()?;
    let engine = worker(session, &runtime, &receipt.run, true)?;
    let mut no_host = NoHost;
    let plan = engine::plan(&engine, &mut planner, &mut no_host)?;
    if plan_digest(&plan, &planner).as_deref() != Some(&receipt.plan_id) {
        return Err(invalid());
    }
    let result = runner::run_with_expected_invocation(
        Arc::clone(&engine),
        &mut planner,
        &mut no_host,
        plan,
        RunOptions {
            folder: receipt.run.clone(),
            label: "hosted call".into(),
            recover: true,
            existing: true,
            single_attempt: true,
            recovery_calls: Some(crate::attached::retained_call_keys(&events)),
            ..RunOptions::default()
        },
        Some(expected),
        |_| {
            interrupt::runner_started();
            session.reannounce(receipt);
        },
    );
    interrupt::runner_ended();
    engine::shutdown(&runtime, &engine);
    match result {
        Ok(outcome) if outcome.ok && collect_only => Ok(0),
        Ok(outcome) if outcome.ok => crate::attached::operation("deliver", &receipt.id),
        Ok(outcome) if outcome.cancelled => Ok(super::INTERRUPTED),
        Ok(_) => Ok(1),
        Err(RunError::Refused(_)) => Err(invalid()),
        Err(RunError::Fatal(error)) => Err(error),
    }
}
