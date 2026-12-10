//! `plan`, `expand`, `identity`, `price`.
//!
//! Each: build a [`grida_fx_core::project::PlanRequest`] from the arguments (cwd = the process's
//! working directory, canonical; `--max-usd` through `Usd::parse`), make the planner with lazy
//! node hosts (one per language) for the home project, then make the plan through the engine
//! ([`crate::engine::plan`]): `at: plan` steps run on the plan-time runner, and `cached` is what
//! the planning project's store holds. Planning never writes a run folder and never spends (an
//! `at: plan` step is never paid). Then print:
//! - `plan`: [`grida_fx_core::plan::render::render`] + `\n`, or with `--json` the graph; exit 1
//!   with `--check` and problems; with `--expect-cached`, `not cached: <ids, ", " or "pending
//!   repeats">` and exit 1 when anything live is uncached, unknown or pending;
//! - `expand`: the graph document; `identity`: the identity document; `price`: the price
//!   document; each exits 1 when the plan has problems (the document is still printed).
//!
//! `plan --open`, `plan --standalone` and `view <workflow>` serve a materialized plan
//! ([`materialized`]): the graph with `steps` and `takes_file` added, as a run's `plan.json` has
//! them. `expand` and `plan --json` print the graph alone.

use crate::cli::PlanArgs;
use crate::print::{labelled, print_json, print_line};
use grida_fx_core::Error;
use grida_fx_core::docs::project::Project;
use grida_fx_core::money::Usd;
#[cfg(unix)]
use grida_fx_core::plan::Estimate;
use grida_fx_core::plan::{Plan, output, render};
#[cfg(unix)]
use grida_fx_core::project::{BoundRoutes, make_bound_planner};
use grida_fx_core::project::{PlanRequest, Planner, make_planner};
use serde_json::Value;
#[cfg(unix)]
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Which planning verb.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanVerb {
    Plan { register: bool },
    Expand,
    Identity,
    Price,
}

/// Runs a planning verb.
pub fn run(verb: PlanVerb, args: &PlanArgs) -> Result<u8, Error> {
    let (plan, planner, resolved_models) = planned(args)?;
    let refused = u8::from(!plan.ok());
    let status = match verb {
        PlanVerb::Plan { register } => {
            if register {
                let graph = materialized(&plan, &planner);
                let receipt =
                    super::service::register_plan_receipt(&planner.project, &graph, plan.ok())?;
                if args.json {
                    print_json(&receipt);
                } else {
                    print_line(&render::render(&plan, &planner));
                    print_line(&labelled(
                        "registered",
                        receipt["route"].as_str().unwrap_or_default(),
                    ));
                }
            } else if args.json {
                let graph = output::graph_document(&plan, &planner);
                if args.prepared {
                    let prepared = serde_json::json!({"kind":"fx-prepared-plan-v1", "graph":graph,
                        "price":output::price_document(&plan), "resolved_models":resolved_models});
                    #[cfg(unix)]
                    let mut prepared = prepared;
                    #[cfg(unix)]
                    if let Some(session) = crate::attached::current() {
                        prepared["plan_id"] =
                            serde_json::json!(approval_plan_id(session, &plan, &planner));
                    }
                    print_json(&prepared);
                } else {
                    print_json(&graph);
                }
            } else {
                print_line(&render::render(&plan, &planner));
            }
            let mut status = if args.check || args.require_estimates {
                refused
            } else {
                0
            };
            if args.expect_cached
                && let Some(line) = not_cached(&plan)
            {
                if !register || !args.json {
                    print_line(&line);
                }
                status = 1;
            }
            status
        }
        PlanVerb::Expand => {
            print_json(&output::graph_document(&plan, &planner));
            refused
        }
        PlanVerb::Identity => {
            print_json(&output::identity_document(&plan));
            refused
        }
        PlanVerb::Price => {
            print_json(&output::price_document(&plan));
            refused
        }
    };
    if matches!(verb, PlanVerb::Plan { .. }) && (args.open || args.standalone) {
        let graph = materialized(&plan, &planner);
        let declarations = planner.project.declarations();
        if args.standalone || !planner.project.has_file {
            super::view::serve(
                Some(graph),
                None,
                0,
                args.open,
                &declarations,
                &planner.project.root,
            )?;
        } else {
            super::view::report_service(
                super::service::register_plan(&planner.project, &graph),
                args.open,
                &declarations,
            );
        }
    }
    Ok(status)
}

/// Uses the same offline planner as `plan` to materialize a browser's static graph, and gives
/// the planning project with it. A refused plan remains inspectable, with its planning problems
/// in the document.
pub(crate) fn graph(args: &PlanArgs) -> Result<(Value, Project), Error> {
    let (plan, planner, _) = planned(args)?;
    Ok((materialized(&plan, &planner), planner.project))
}

/// The graph a viewer serves for a plan: the graph document with `steps` (every declared step,
/// with its declaration order) and `takes_file` (project-relative; left out when empty), the
/// members a run's `plan.json` adds for its readers. Neither enters the plan digest.
fn materialized(plan: &Plan, planner: &Planner) -> Value {
    let mut graph = output::graph_document(plan, planner);
    if let Value::Object(map) = &mut graph {
        let steps = output::steps_document(&planner.workflow.workflow.steps);
        map.insert("steps".into(), Value::Object(steps));
        let takes_file = super::takes_file(planner);
        if !takes_file.is_empty() {
            map.insert("takes_file".into(), Value::from(takes_file));
        }
    }
    graph
}

fn planned(args: &PlanArgs) -> Result<(Plan, Planner, Value), Error> {
    let request = request(args)?;
    let mut host = crate::print::planning_host(&request.target, &request.cwd);
    #[cfg(unix)]
    if let Some(session) = crate::attached::current() {
        if args.resolved_models.is_some() {
            return Err(Error::usage("the attached host supplies all model facts"));
        }
        let mut planner = make_bound_planner(
            &request,
            &mut host,
            BoundRoutes {
                catalog: session.routes(),
                defaults: session.defaults(),
            },
        )?;
        let runtime = crate::engine::runtime()?;
        let engine = crate::engine::engine_for(
            &runtime,
            &planner,
            false,
            None,
            std::slice::from_ref(&request.cwd),
            None,
        )?;
        let plan = crate::engine::plan(&engine, &mut planner, &mut host);
        crate::engine::shutdown(&runtime, &engine);
        let mut plan = plan?;
        if args.require_estimates {
            plan.require_estimates();
        }
        return Ok((plan, planner, Value::Null));
    }
    let mut planner = make_planner(&request, &mut host)?;
    let snapshot = args
        .resolved_models
        .as_ref()
        .map(|file| crate::models::read(&request.cwd.join(file)))
        .transpose()?;
    let prepared = crate::models::prepare(
        &mut planner,
        &mut host,
        snapshot.as_ref(),
        !args.routes.is_empty(),
        true,
    )?;
    let runtime = crate::engine::runtime()?;
    let engine = crate::engine::engine_for(
        &runtime,
        &planner,
        false,
        None,
        std::slice::from_ref(&request.cwd),
        None,
    )?;
    let plan = crate::engine::plan(&engine, &mut planner, &mut host);
    crate::engine::shutdown(&runtime, &engine);
    let mut plan = plan?;
    if args.require_estimates {
        plan.require_estimates();
    }
    Ok((plan, planner, prepared.facts))
}

/// Approval covers the execution graph and the route facts the host presented with its forecast.
/// A pending repeat may resolve more host routes while running, so bind its entire admitted
/// catalog and the planner's merged routing settings. Concrete graphs bind routes per step.
#[cfg(unix)]
pub(crate) fn approval_plan_id(
    session: &crate::attached::Session,
    plan: &Plan,
    planner: &Planner,
) -> Option<String> {
    let deferred = !plan.expansion.pending.is_empty();
    let mut routes = BTreeMap::new();
    if deferred {
        routes.extend(
            session
                .routes()
                .entries
                .iter()
                .map(|(key, route)| (key.clone(), route)),
        );
    } else {
        for route in plan
            .expansion
            .ordered()
            .flat_map(|instance| instance.routes.values())
        {
            let key = (route.capability.clone(), route.id());
            routes.insert(
                key.clone(),
                session.routes().entries.get(&key).unwrap_or(route),
            );
        }
    }
    let facts: Vec<_> = routes
        .values()
        .map(|route| {
            serde_json::json!({
                "route": crate::verbs::call::host::route_entry(route),
                "binding": session.binding_facts(route),
            })
        })
        .collect();
    approval_id_from_facts(plan, planner, &facts, plan.estimate())
}

/// Hashes a resolved workflow and the route and forecast facts supplied at admission.
#[cfg(unix)]
pub(crate) fn approval_id_from_facts(
    plan: &Plan,
    planner: &Planner,
    facts: &[Value],
    estimate: Estimate,
) -> Option<String> {
    let graph = output::plan_digest(plan, planner)?;
    let step_routes: BTreeMap<_, Vec<_>> = plan
        .expansion
        .ordered()
        .filter(|step| !step.routes.is_empty())
        .map(|step| {
            (
                &step.id,
                step.routes
                    .values()
                    .map(|route| route.fingerprint())
                    .collect(),
            )
        })
        .collect();
    let deferred_routing = (!plan.expansion.pending.is_empty()).then(|| workflow_routing(planner));
    Some(grida_fx_core::value::digest(&serde_json::json!({
        "kind": "fx-host-workflow-approval-v1",
        "graph": graph,
        "routes": facts,
        "step_routes": step_routes,
        "deferred_routing": deferred_routing,
        "defaulted_file_inputs": crate::verbs::repeat::defaulted_file_inputs_digest(planner),
        "forecast": [estimate.low.0, estimate.high.0, estimate.unpriced_calls],
    })))
}

/// Effective selector and provider preferences shared by approval and recovery.
#[cfg(unix)]
pub(crate) fn workflow_routing(planner: &Planner) -> Value {
    serde_json::json!({
        "route_defaults": planner.registry.route_defaults,
        "provider_preferences": planner.registry.provider_preferences,
    })
}

/// The request of a planning verb's arguments.
fn request(args: &PlanArgs) -> Result<PlanRequest, Error> {
    let max_usd = args.max_usd.as_deref().map(max_usd).transpose()?;
    let arguments = crate::args::parse_arguments(&args.arg)?;
    Ok(PlanRequest {
        target: args.target.clone(),
        cwd: working_directory()?,
        input_files: args.inputs.clone(),
        rest: args.rest.clone(),
        arguments,
        routes: args.routes.clone(),
        max_usd,
        builtin_routes: crate::engine::builtin_routes()?,
    })
}

/// `--max-usd`, read with the money rules (identity.md §12): a usage error when it is not an
/// amount.
fn max_usd(text: &str) -> Result<Usd, Error> {
    amount("--max-usd", text)
}

/// An amount given to `option` (`--max-usd`, `--yes-up-to`), read with the money rules
/// (identity.md §12): a negative, non-finite or over-precise amount is a usage error
/// (`<option> <text>: <reason>`).
pub(crate) fn amount(option: &str, text: &str) -> Result<Usd, Error> {
    Usd::parse(text).map_err(|reason| Error::usage(format!("{option} {text}: {reason}")))
}

/// The process's working directory, absolute with symbolic links resolved.
pub(crate) fn working_directory() -> Result<PathBuf, Error> {
    std::env::current_dir()
        .and_then(|cwd| cwd.canonicalize())
        .map_err(|error| Error::io("the working directory", &error))
}

/// `plan --expect-cached`: `not cached: <ids>` when a live instance with a known identity is not
/// cached (first), a live instance's identity is unknown (then), or, with neither, when a repeat
/// is still pending (`not cached: pending repeats`). `None` when everything is cached.
fn not_cached(plan: &Plan) -> Option<String> {
    let live: Vec<_> = plan.live().collect();
    let mut ids: Vec<&str> = live
        .iter()
        .filter(|i| i.identity.is_some() && !plan.cached.contains(&i.id))
        .map(|i| i.id.as_str())
        .collect();
    ids.extend(
        live.iter()
            .filter(|i| i.identity.is_none())
            .map(|i| i.id.as_str()),
    );
    if ids.is_empty() && plan.expansion.pending.is_empty() {
        return None;
    }
    let named = if ids.is_empty() {
        "pending repeats".to_string()
    } else {
        ids.join(", ")
    };
    Some(format!("not cached: {named}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use grida_fx_core::expand::{Expansion, Instance, PendingRepeat, State};
    use grida_fx_core::registry::{ResolvedType, TypeOrigin};
    use grida_fx_core::spec::{BodyKind, NodeSpec, Retry};
    use indexmap::IndexMap;
    use std::collections::BTreeSet;
    use std::rc::Rc;

    fn instance(id: &str, state: State, identity: Option<&str>) -> Instance {
        let spec = NodeSpec {
            name: "files.copy".into(),
            description: None,
            inputs: IndexMap::new(),
            params: IndexMap::new(),
            outputs: IndexMap::new(),
            judge: false,
            capability: None,
            calls: IndexMap::new(),
            resources: Vec::new(),
            tools: Vec::new(),
            view: None,
            version: Some(1),
            retry: Retry::Service,
        };
        Instance {
            id: id.into(),
            path: id.split('#').next().unwrap().into(),
            step: id.split('#').next().unwrap().into(),
            takes: vec![1],
            uses: "fx/files.copy@1".into(),
            ty: Rc::new(ResolvedType {
                uses: "fx/files.copy@1".into(),
                identity: "fx/files.copy@1.1".into(),
                spec: Rc::new(spec),
                origin: TypeOrigin::Builtin {
                    name: "files.copy".into(),
                    major: 1,
                },
                body: BodyKind::Python,
                source: None,
                drift: None,
            }),
            with: IndexMap::new(),
            needs: Vec::new(),
            state,
            identity: identity.map(str::to_string),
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

    fn plan(instances: Vec<Instance>, cached: &[&str], pending: bool) -> Plan {
        let mut expansion = Expansion::default();
        for i in instances {
            expansion.instances.insert(i.id.clone(), i);
        }
        if pending {
            expansion.pending.push(PendingRepeat {
                display_scope: None,
                path: "draw".into(),
                step: "draw".into(),
                max: 6,
                waiting_on: BTreeSet::new(),
                per_instance_low: Usd(0),
                per_instance_high: Usd(0),
                per_instance_known_high: Usd(0),
                per_instance_unpriced_calls: 0,
                per_instance_unknown_calls: 0,
                phase: 2,
            });
        }
        Plan {
            expansion,
            problems: Vec::new(),
            ceiling: None,
            cached: cached.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn uncached_ids_then_unknown_ones() {
        let digest = "a".repeat(64);
        let plan = plan(
            vec![
                instance("late#1", State::Planned, None),
                instance("count#1", State::Planned, Some(&digest)),
                instance("done#1", State::Done, Some(&digest)),
                instance("gone#1", State::Absent, Some(&digest)),
                instance("cached#1", State::Maybe, Some(&digest)),
                instance("draw#1", State::Maybe, Some(&digest)),
            ],
            &["cached#1"],
            true,
        );
        assert_eq!(
            not_cached(&plan).as_deref(),
            Some("not cached: count#1, draw#1, late#1")
        );
    }

    #[test]
    fn pending_repeats_alone() {
        let digest = "b".repeat(64);
        let plan = plan(
            vec![instance("count#1", State::Planned, Some(&digest))],
            &["count#1"],
            true,
        );
        assert_eq!(
            not_cached(&plan).as_deref(),
            Some("not cached: pending repeats")
        );
    }

    #[test]
    fn everything_cached() {
        let digest = "c".repeat(64);
        let plan = plan(
            vec![
                instance("count#1", State::Planned, Some(&digest)),
                instance("blocked#1", State::Blocked, None),
            ],
            &["count#1"],
            false,
        );
        assert_eq!(not_cached(&plan), None);
    }

    #[test]
    fn a_bad_ceiling_is_a_usage_error() {
        let error = max_usd("nan").unwrap_err();
        assert_eq!(error.kind, grida_fx_core::ErrorKind::Usage);
        assert!(error.message.starts_with("--max-usd nan: "), "{error}");
        for text in ["-1", "inf", "1e400", "0.0000001", "x"] {
            let error = amount("--yes-up-to", text).unwrap_err();
            assert_eq!(error.kind, grida_fx_core::ErrorKind::Usage);
            assert!(
                error.message.starts_with(&format!("--yes-up-to {text}: ")),
                "{error}"
            );
        }
        assert_eq!(amount("--yes-up-to", "0.5").unwrap(), Usd(500_000));
    }
}
