//! Direct calls use the same admission, run records and recovery as authored workflows.

use super::{
    EVENTS_LIMIT, Report, RouteRefusal, Socket, StoredReservation, accept, authority_digest,
    check_private_directory, checked_socket_path, claim, confirmed_refusal, declared_routes, emit,
    native::Native, read_json, read_regular_file, record_path, reservation, route_component,
    run_path, socket_adapter, sync_directory, validate_id,
};
use crate::engine;
use grida_fx_core::Error;
use grida_fx_core::builtins::image_encode::ImageExport;
use grida_fx_core::host::NoHost;
use grida_fx_core::money::{Units, Usd};
use grida_fx_core::project::{
    GenerationCall, GenerationCapability, Planner, make_host_call_planner,
};
use grida_fx_core::routes::{PriceUnit, Route, RoutePrice, RouteTable, parse_route_id};
use grida_fx_core::value::digest;
use grida_fx_protocol::CallKind;
use grida_fx_providers::Adapters;
use grida_fx_providers::adapter::{CallRequest, RouteLimits, RouteRef};
use grida_fx_providers::fal::video as fal_video;
use grida_fx_providers::gg::video as gg_video;
use grida_fx_providers::live::Network;
use grida_fx_runtime::engine::Engine;
use grida_fx_runtime::runner::{self, RunOptions};
use grida_fx_runtime::store::{Store, records::JobState};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::fs::{File, TryLockError};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const ACCEPTED: &str = "fx-host-call-accepted-v2";
const STORE: &str = ".fx/cache";

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Operation {
    List {
        capability: String,
        #[serde(default)]
        bindings: Vec<Binding>,
    },
    Estimate {
        call: Call,
        #[serde(default)]
        bindings: Vec<Binding>,
    },
    Start {
        call: Call,
        request_id: String,
        max_usd: String,
        #[serde(default)]
        bindings: Vec<Binding>,
    },
    Status {
        request_id: String,
    },
    Collect {
        request_id: String,
        #[serde(default)]
        bindings: Vec<Binding>,
    },
    ResolveFile {
        request_id: String,
        reference: Value,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Call {
    capability: String,
    route: String,
    // Validate the object in the operation so a malformed input can close admission for its ID.
    inputs: Value,
    #[serde(
        default,
        deserialize_with = "present_export",
        skip_serializing_if = "Option::is_none"
    )]
    export: Option<Box<Value>>,
}

// Preserve an explicitly null export for validation. Only omission requests
// the unchanged generation and its existing request identity.
fn present_export<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Box<Value>>, D::Error> {
    Box::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Binding {
    Installed {
        capability: String,
        route: String,
        credential: Option<String>,
    },
    Application {
        route: Map<String, Value>,
        adapter_version: u64,
        adapter_kind: CallKind,
        adapter_socket: Option<PathBuf>,
    },
}

enum Connection {
    Installed(Box<Native>),
    Application {
        version: u64,
        kind: CallKind,
        socket: Option<PathBuf>,
    },
}

struct Selected {
    routes: RouteTable,
    connection: Connection,
}

impl Selected {
    fn route(&self) -> &Route {
        self.routes.entries.values().next().expect("one route")
    }

    fn identity(&self) -> String {
        let source = match &self.connection {
            Connection::Installed(_) => json!("installed"),
            Connection::Application { kind, .. } => json!(["application", kind]),
        };
        digest(&json!([self.route().fingerprint(), source]))
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Reservation {
    authority: String,
    request: String,
    capability: String,
    route: String,
    // Store exact microdollars for replays and recovery.
    ceiling: i64,
    forecast: Value,
    disposition: Disposition,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Disposition {
    Closed {
        error: Value,
    },
    Admitted {
        call: Call,
        binding: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        route_entry: Option<Value>,
    },
}

#[derive(Default)]
struct Reply {
    report: Report,
    capability: Option<String>,
    request_id: Option<String>,
    attempt: Option<u64>,
    forecast: Value,
    dispatch: Option<&'static str>,
    routes: Option<Vec<Value>>,
    outputs: Value,
    data: Value,
    resolution: Value,
}

impl Reply {
    fn refuse(&mut self, code: &str, message: &str) {
        self.report
            .failure("refused", Some(code), message, Value::Null);
    }

    fn status(&mut self, status: &'static str) {
        self.report.status = status;
        self.report.error = Value::Null;
    }

    fn route_refusal(&mut self, refusal: RouteRefusal) {
        self.refuse(refusal.0, refusal.1);
    }
}

pub(super) fn run(mut input: Value) -> u8 {
    let mut reply = Reply::default();
    if handle(&mut input, &mut reply).is_err() {
        // Inputs, credentials and scope paths are private at this boundary.
        reply.report.failure(
            "error",
            Some("host_call_failed"),
            "the hosted call could not be processed",
            Value::Null,
        );
        reply.dispatch = None;
    }
    let mut document = reply.report.document("", false);
    document["kind"] = json!("fx-host-call-result-v2");
    document["capability"] = json!(reply.capability);
    document["request_id"] = json!(reply.request_id);
    document["attempt"] = json!(reply.attempt);
    document["forecast"] = reply.forecast;
    document["dispatch"] = json!(reply.dispatch);
    document["routes"] = json!(reply.routes);
    document["outputs"] = reply.outputs;
    document["data"] = reply.data;
    for field in ["target", "local_path", "reason"] {
        document[field] = reply.resolution[field].take();
    }
    let _ = emit(&document);
    match reply.report.status {
        "ok" | "estimated" => 0,
        "cancelled" => 130,
        "error" => 2,
        _ => 1,
    }
}

fn hosted_direct_capability(name: &str) -> Option<GenerationCapability> {
    GenerationCapability::from_name(name).filter(|capability| {
        matches!(
            capability,
            GenerationCapability::Image | GenerationCapability::Video
        )
    })
}

fn handle(input: &mut Value, reply: &mut Reply) -> Result<(), Error> {
    let invalid = || Error::usage("invalid hosted operation");
    let object = input.as_object_mut().ok_or_else(invalid)?;
    object.remove("version");
    let authority = object.remove("authority").ok_or_else(invalid)?;
    let authority = authority_digest(authority.as_str().ok_or_else(invalid)?)?;
    let operation = serde_json::from_value(input.take()).map_err(|_| invalid())?;
    let cwd = super::super::working_directory()?;
    check_private_directory(&cwd)?;
    match operation {
        Operation::List {
            capability,
            bindings,
        } => {
            if hosted_direct_capability(&capability).is_none() {
                reply.refuse(
                    "unsupported_capability",
                    "choose image.generate or video.generate",
                );
            } else if let Some(table) = bindings_table(bindings, &capability, None, reply)? {
                reply.capability = Some(capability.clone());
                reply.routes = Some(
                    table
                        .values()
                        .map(Selected::route)
                        .map(route_facts)
                        .collect(),
                );
                reply.status("ok");
            }
        }
        Operation::Estimate { call, bindings } => {
            if prepare(&cwd, &call, bindings, None, reply)?.is_some() {
                reply.status("estimated");
            }
        }
        Operation::Start {
            call,
            request_id,
            max_usd,
            bindings,
        } => {
            validate_id(&request_id)?;
            reply.request_id = Some(request_id.clone());
            let ceiling = Usd::parse(&max_usd).map_err(|_| invalid())?;
            start(
                &cwd,
                &authority,
                &request_id,
                call,
                ceiling,
                bindings,
                reply,
            )?;
        }
        Operation::Status { request_id } => {
            if let Some(record) = lookup(&cwd, &authority, &request_id, reply)? {
                observe(&cwd, &request_id, &record, reply)?;
            }
        }
        Operation::Collect {
            request_id,
            bindings,
        } => {
            if let Some(record) = lookup(&cwd, &authority, &request_id, reply)? {
                collect(&cwd, &request_id, &record, bindings, reply)?;
            }
        }
        Operation::ResolveFile {
            request_id,
            reference,
        } => {
            if let Some(record) = lookup(&cwd, &authority, &request_id, reply)? {
                resolve(&cwd, &request_id, &record, &reference, reply)?;
            }
        }
    }
    Ok(())
}

const UNSUPPORTED: RouteRefusal = RouteRefusal(
    "unsupported_route",
    "choose an admitted exact route for this capability",
);

fn bindings_table(
    bindings: Vec<Binding>,
    capability: &str,
    selector: Option<&str>,
    reply: &mut Reply,
) -> Result<Option<BTreeMap<String, Selected>>, Error> {
    let mut declarations = BTreeMap::new();
    for binding in bindings {
        let (declared_capability, declared_route) = binding.key();
        if declared_capability != Some(capability)
            || selector.is_some_and(|selector| declared_route != Some(selector))
        {
            continue;
        }
        let Some(route) = declared_route else {
            reply.route_refusal(UNSUPPORTED);
            return Ok(None);
        };
        if declarations.insert(route.to_owned(), binding).is_some() {
            reply.refuse(
                "ambiguous_binding",
                "more than one binding serves an exact route",
            );
            return Ok(None);
        }
    }
    let mut table = BTreeMap::new();
    for (route, binding) in declarations {
        let selected = match binding.select()? {
            Ok(selected) => selected,
            Err(refusal) => {
                reply.route_refusal(refusal);
                return Ok(None);
            }
        };
        table.insert(route, selected);
    }
    Ok(Some(table))
}

impl Binding {
    fn key(&self) -> (Option<&str>, Option<&str>) {
        match self {
            Self::Installed {
                capability, route, ..
            } => (Some(capability), Some(route)),
            Self::Application { route, .. } => (
                route.get("capability").and_then(Value::as_str),
                route.get("route").and_then(Value::as_str),
            ),
        }
    }

    fn select(self) -> Result<Result<Selected, RouteRefusal>, Error> {
        match self {
            Self::Installed {
                capability,
                route,
                credential,
            } => {
                if hosted_direct_capability(&capability).is_none() {
                    return Ok(Err(UNSUPPORTED));
                }
                let Some(native) = Native::select(&capability, &route, &|_| credential.clone())?
                else {
                    return Ok(Err(UNSUPPORTED));
                };
                // Resolve only installed routes served by an API-key adapter.
                if native.adapters(false)?.is_none() {
                    return Ok(Err(UNSUPPORTED));
                }
                Ok(Ok(Selected {
                    routes: native.routes(),
                    connection: Connection::Installed(Box::new(native)),
                }))
            }
            Self::Application {
                route,
                adapter_version,
                adapter_kind,
                adapter_socket,
            } => {
                let builtin = route
                    .contains_key("extends")
                    .then(engine::builtin_routes)
                    .transpose()?;
                let bases: Vec<_> = builtin.iter().collect();
                let selected = (|| {
                    let capability = route
                        .get("capability")
                        .and_then(Value::as_str)
                        .ok_or(UNSUPPORTED)?;
                    let selector = route
                        .get("route")
                        .and_then(Value::as_str)
                        .ok_or(UNSUPPORTED)?;
                    let (model, provider) = parse_route_id(selector).map_err(|_| UNSUPPORTED)?;
                    if hosted_direct_capability(capability).is_none()
                        || !route_component(&model)
                        || !route_component(&provider)
                        || (capability == "video.generate" && adapter_kind != CallKind::Job)
                    {
                        return Err(UNSUPPORTED);
                    }
                    let routes = declared_routes(&route, capability, adapter_version, &bases)
                        .map_err(|refusal| {
                            if refusal.0 == super::UNSUPPORTED_ROUTE.0 {
                                UNSUPPORTED
                            } else {
                                refusal
                            }
                        })?;
                    Ok(Selected {
                        routes,
                        connection: Connection::Application {
                            version: adapter_version,
                            kind: adapter_kind,
                            socket: adapter_socket,
                        },
                    })
                })();
                Ok(selected)
            }
        }
    }
}

fn route_facts(route: &Route) -> Value {
    let limits = RouteLimits::of(route);
    json!({
        "capability": route.capability, "route": route.id(), "model_id": route.model_id,
        "features": route.features, "max_input_pictures": route.max_input_pictures,
        "concurrency": route.concurrency, "requests_per_minute": route.requests_per_minute,
        "max_duration_seconds": limits.max_seconds.map(|units| units.mantissa as f64 / 10_f64.powi(units.scale as i32)),
        "resolutions": limits.tiers_by("resolution"),
        "contract": route.contract,
    })
}

/// Reconstructible routes/v1 facts for the private receipt, free of connection details.
pub(crate) fn route_entry(route: &Route) -> Value {
    let mut entry = json!({
        "capability": route.capability,
        "route": route.id(),
        "features": route.features,
        "contract": route.contract,
        "price": route_price(&route.price),
    });
    for (member, value) in [
        ("model_id", json!(route.model_id)),
        ("max_input_pictures", json!(route.max_input_pictures)),
        ("concurrency", json!(route.concurrency)),
        ("requests_per_minute", json!(route.requests_per_minute)),
    ] {
        if !value.is_null() {
            entry[member] = value;
        }
    }
    entry
}

fn route_price(price: &RoutePrice) -> Value {
    let dollars = |usd: Usd| route_number(i128::from(usd.0), 6);
    if price.unknown {
        return Value::Null;
    }
    if price.capped {
        return json!({"cap_usd": dollars(price.high)});
    }
    let mut entry = json!({
        "low_usd": dollars(price.low),
        "high_usd": dollars(price.high),
        "unit": match price.unit {
            PriceUnit::Call => "call",
            PriceUnit::Second => "second",
            PriceUnit::KChars => "1k_chars",
        },
    });
    if let Some(units) = price.max_units {
        entry["max_units"] = route_number(units.mantissa, units.scale);
    }
    if let Some(by) = &price.by {
        entry["by"] = json!(by);
        entry["tiers"] = Value::Object(
            price
                .tiers
                .iter()
                .map(|(name, (low, high))| {
                    (
                        name.clone(),
                        json!({"low_usd": dollars(*low), "high_usd": dollars(*high)}),
                    )
                })
                .collect(),
        );
    }
    entry
}

fn route_number(mantissa: i128, scale: u32) -> Value {
    // Parse the exact decimal rather than divide two rounded binary floats.
    json!(
        format!("{mantissa}e-{scale}")
            .parse::<f64>()
            .expect("normalized route decimal")
    )
}

fn restore_route(selected: &mut Selected, call: &Call, entry: Option<&Value>) -> Result<(), Error> {
    let invalid = || Error::internal("invalid hosted route receipt");
    if let Some(entry) = entry {
        let routes = RouteTable::from_document(
            &json!({"fx": "routes/v1", "routes": [entry]}),
            "admitted hosted route",
        )?;
        let route = routes
            .resolve(&call.capability, &call.route)
            .map_err(|_| invalid())?;
        if route.fingerprint() != selected.route().fingerprint() {
            return Err(invalid());
        }
        selected.routes = routes;
    } else {
        // Older receipts pin the binding without snapshotting route facts. The original
        // admission proves these required features were present. Recovery never reserves
        // the compatible route's current allowance or submits new work.
        let route = selected
            .routes
            .entries
            .values_mut()
            .next()
            .ok_or_else(invalid)?;
        if call.capability == "video.generate" {
            route.features.insert("text_to_video".into());
        } else if let Ok(format) =
            grida_fx_providers::capabilities::image_output_format(&call.inputs)
        {
            route.features.insert(format.feature().into());
        }
    }
    Ok(())
}

struct Execution {
    runtime: tokio::runtime::Runtime,
    engine: Arc<Engine>,
    planner: Planner,
    plan: grida_fx_core::plan::Plan,
    binding: String,
    route_entry: Value,
}

impl Drop for Execution {
    fn drop(&mut self) {
        self.runtime.block_on(self.engine.adapters.shutdown());
        engine::shutdown(&self.runtime, &self.engine);
    }
}

fn prepare(
    cwd: &Path,
    call: &Call,
    bindings: Vec<Binding>,
    approval: Option<(&str, Usd)>,
    reply: &mut Reply,
) -> Result<Option<Execution>, Error> {
    reply.capability = Some(call.capability.clone());
    let Some(capability) = hosted_direct_capability(&call.capability) else {
        reply.refuse(
            "unsupported_capability",
            "choose image.generate or video.generate",
        );
        return Ok(None);
    };
    let Some(mut table) = bindings_table(bindings, &call.capability, Some(&call.route), reply)?
    else {
        return Ok(None);
    };
    let Some(selected) = table.remove(&call.route) else {
        reply.route_refusal(UNSUPPORTED);
        return Ok(None);
    };
    reply.report.route = Some(call.route.clone());
    let Some(inputs) = call.inputs.as_object() else {
        reply.refuse("invalid_input", "call inputs must be an object");
        return Ok(None);
    };
    if let Err(message) = grida_fx_core::video_duration::validate(
        selected.route(),
        inputs.get("duration").and_then(Value::as_f64),
    ) {
        reply.report.failure(
            "refused",
            Some("invalid_input"),
            &message,
            json!(grida_fx_core::video_duration::diagnostic()),
        );
        return Ok(None);
    }
    if capability == GenerationCapability::Image
        && let Ok(format) = grida_fx_providers::capabilities::image_output_format(&call.inputs)
        && !format.is_supported(&RouteLimits::of(selected.route()).image_output_features)
    {
        reply.refuse(
            "unsupported_format",
            &format!("the selected route does not declare {}", format.feature()),
        );
        return Ok(None);
    }
    if !valid_generation_inputs(capability, &call.inputs, selected.route()) {
        reply.refuse(
            "invalid_input",
            "the selected route does not accept these inputs",
        );
        return Ok(None);
    }
    let mut prepared = execution(cwd, call, inputs, capability, selected, approval, reply)?;
    if let Some(execution) = &mut prepared {
        let estimate = execution.plan.estimate();
        reply.report.forecast = Some(estimate);
        reply.forecast = reply.report.document("", false)["forecast"].clone();
        let allowance = execution
            .plan
            .live()
            .map(|instance| instance.high())
            .sum::<Usd>();
        if let Some((_, ceiling)) = approval
            && (ceiling < allowance
                || (ceiling == Usd::ZERO
                    && execution
                        .plan
                        .live()
                        .any(|instance| instance.unknown_calls() != 0)))
        {
            reply.refuse(
                "budget_required",
                "the approved spending ceiling does not cover the route allowance",
            );
            return Ok(None);
        }
        if !execution.plan.ok() {
            reply.refuse(
                "invalid_input",
                "the selected route does not accept these inputs",
            );
            return Ok(None);
        }
    }
    Ok(prepared)
}

pub(crate) fn valid_generation_inputs(
    capability: GenerationCapability,
    inputs: &Value,
    route: &Route,
) -> bool {
    if !inputs["prompt"]
        .as_str()
        .is_some_and(|prompt| !prompt.trim().is_empty() && prompt.len() <= 8192)
    {
        return false;
    }
    let request = CallRequest {
        route: RouteRef::of(route),
        request: inputs.clone(),
        files: Default::default(),
        take: Vec::new(),
        key: String::new(),
        attempt: 1,
    };
    if grida_fx_providers::checks::request_on_route(&request).is_err() {
        return false;
    }
    match capability {
        GenerationCapability::Text => true,
        GenerationCapability::Image => {
            grida_fx_providers::wire::parse_size(inputs.get("size")).is_ok()
        }
        GenerationCapability::Video => {
            let limits = &request.route.limits;
            limits.text_to_video
                && inputs["duration"].as_f64().is_none_or(|seconds| {
                    let duration = Units::from_f64(seconds);
                    seconds > 0.0
                        && limits
                            .max_seconds
                            .is_none_or(|max| duration.min(max) == duration)
                })
                && inputs["resolution"].as_str().is_none_or(|resolution| {
                    match route.contract["adapter"].as_str() {
                        Some(gg_video::ADAPTER) => gg_video::accepts_resolution(resolution),
                        Some(fal_video::CONTRACT_ADAPTER) => {
                            fal_video::accepts_resolution(resolution, limits)
                        }
                        // Application adapters own their supported resolutions. Tiers price calls.
                        _ => true,
                    }
                })
        }
    }
}

fn execution(
    cwd: &Path,
    call: &Call,
    inputs: &Map<String, Value>,
    capability: GenerationCapability,
    selected: Selected,
    approval: Option<(&str, Usd)>,
    reply: &mut Reply,
) -> Result<Option<Execution>, Error> {
    let export = if let Some(value) = call.export.as_deref() {
        match serde_json::from_value::<ImageExport>(value.clone()) {
            Ok(export @ ImageExport::Webp { quality })
                if capability == GenerationCapability::Image
                    && inputs.get("output_format").is_none_or(|v| v == "png")
                    && !value.get("quality").is_some_and(Value::is_null)
                    && quality.is_none_or(|q| q <= 100) =>
            {
                Some(export)
            }
            _ => {
                reply.refuse("invalid_input", "WebP export requires PNG generation and an optional integer quality from 0 to 100");
                return Ok(None);
            }
        }
    } else {
        None
    };
    let runtime = engine::runtime()?;
    let binding = selected.identity();
    let route_entry = route_entry(selected.route());
    let live = approval.is_some();
    let (adapters, peer) = {
        let _entered = runtime.enter();
        match adapters(cwd, &selected, live)? {
            Ok(value) => value,
            Err(refusal) => {
                reply.route_refusal(refusal);
                return Ok(None);
            }
        }
    };
    let call_inputs = GenerationCall {
        capability,
        route: Some(&call.route),
        inputs,
        export,
    };
    let Ok(mut planner) = make_host_call_planner(
        cwd,
        selected.routes,
        approval.map(|(_, ceiling)| ceiling),
        call_inputs,
    ) else {
        reply.refuse(
            "invalid_input",
            "the selected route does not accept these inputs",
        );
        return Ok(None);
    };
    planner.fresh_id = Some(match approval {
        Some((id, _)) => id.to_owned(),
        None => super::super::fresh_id()?,
    });
    let worker = Arc::new(
        Engine::without_node_hosts(
            runtime.handle().clone(),
            cwd.to_owned(),
            &cwd.join(STORE),
            adapters,
            live,
        )
        .with_private_roots([cwd.to_owned()]),
    );
    let plan = engine::plan(&worker, &mut planner, &mut NoHost)?;
    let execution = Execution {
        runtime,
        engine: worker,
        planner,
        plan,
        binding,
        route_entry,
    };
    if let Some(peer) = peer
        && execution.runtime.block_on(peer.verify()).is_err()
    {
        reply.refuse(
            "setup_required",
            "the hosted adapter needs a verified connection",
        );
        return Ok(None);
    }
    Ok(Some(execution))
}

type AdapterSetup = (
    Adapters,
    Option<Arc<grida_fx_runtime::adapter_host::AdapterHost>>,
);

fn adapters(
    cwd: &Path,
    selected: &Selected,
    live: bool,
) -> Result<Result<AdapterSetup, RouteRefusal>, Error> {
    match &selected.connection {
        Connection::Installed(native) => {
            if live {
                if native.setup_missing().is_some() {
                    return Ok(Err(RouteRefusal(
                        "setup_required",
                        "the selected provider needs an explicit credential",
                    )));
                }
                if native.network == Network::Off {
                    return Ok(Err(RouteRefusal(
                        "execution_unavailable",
                        "FX network access is disabled for this call",
                    )));
                }
            }
            Ok(native
                .adapters(live)?
                .map(|adapters| (adapters, None))
                .ok_or(UNSUPPORTED))
        }
        Connection::Application {
            version,
            kind,
            socket,
        } => {
            if !live {
                return Ok(Ok((Adapters::new(), None)));
            }
            let Some(path) = socket else {
                return Ok(Err(RouteRefusal(
                    "setup_required",
                    "the hosted adapter needs a verified connection",
                )));
            };
            let path = checked_socket_path(cwd, path)?;
            let owner = cwd
                .metadata()
                .map_err(|error| Error::io("hosted directory", &error))?
                .uid();
            let route = selected.route();
            let peer = Arc::new(socket_adapter(
                &route.capability,
                &route.provider,
                *version,
                *kind,
                &Socket { path, owner },
            ));
            let mut adapters = Adapters::new();
            peer.register(&mut adapters, &route.provider);
            Ok(Ok((adapters, Some(peer))))
        }
    }
}

fn start(
    cwd: &Path,
    authority: &str,
    id: &str,
    call: Call,
    ceiling: Usd,
    bindings: Vec<Binding>,
    reply: &mut Reply,
) -> Result<(), Error> {
    let request = digest(&json!([
        "fx-host-direct-request-v2",
        authority,
        ceiling.0.to_string(),
        call
    ]));
    if let Some(existing) = reservation(cwd, id)? {
        return repeat(cwd, id, &request, &existing, reply);
    }
    reply.report.ceiling = Some(ceiling);
    let mut prepared = prepare(cwd, &call, bindings, Some((id, ceiling)), reply)?;
    if let Some(execution) = &prepared
        && runner::refused(
            &execution.plan,
            true,
            &execution.engine.adapters.plan_providers(),
        )
        .is_some()
    {
        reply.refuse(
            "execution_unavailable",
            "the selected route cannot run in this environment",
        );
        prepared = None;
    }
    let record = Reservation {
        authority: authority.to_owned(),
        request,
        capability: call.capability.clone(),
        route: call.route.clone(),
        ceiling: ceiling.0,
        forecast: reply.forecast.clone(),
        disposition: match &prepared {
            Some(execution) => Disposition::Admitted {
                call,
                binding: execution.binding.clone(),
                route_entry: Some(execution.route_entry.clone()),
            },
            None => Disposition::Closed {
                error: reply.report.error.clone(),
            },
        },
    };
    let path = record_path(cwd, id);
    if let Some(existing) = claim(cwd, &path, &record)? {
        return repeat(cwd, id, &record.request, &existing, reply);
    }
    if let Some(execution) = &mut prepared {
        let run = run_path(id);
        let outcome = runner::run_with_fallible_ready(
            Arc::clone(&execution.engine),
            &mut execution.planner,
            &mut NoHost,
            execution.plan.clone(),
            RunOptions {
                folder: cwd.join(&run),
                label: run.clone(),
                single_attempt: true,
                ..RunOptions::default()
            },
            |ready| accept(&path, id, &run, ready, ACCEPTED),
        );
        crate::interrupt::runner_ended();
        if matches!(outcome, Err(runner::RunError::Refused(_))) {
            super::publish(&path.join("refused.json"), &true)?;
        }
    }
    observe(cwd, id, &record, reply)?;
    Ok(())
}

fn repeat(
    cwd: &Path,
    id: &str,
    request: &str,
    existing: &StoredReservation,
    reply: &mut Reply,
) -> Result<(), Error> {
    *reply = Reply {
        request_id: Some(id.to_owned()),
        ..Reply::default()
    };
    if let StoredReservation::Direct(record) = existing
        && record.request == request
    {
        observe(cwd, id, record, reply)?;
    } else {
        reply.refuse(
            "request_conflict",
            "this request ID already belongs to another approval",
        );
    }
    Ok(())
}

fn lookup(
    cwd: &Path,
    authority: &str,
    id: &str,
    reply: &mut Reply,
) -> Result<Option<Reservation>, Error> {
    validate_id(id)?;
    reply.request_id = Some(id.to_owned());
    if let Some(StoredReservation::Direct(record)) = reservation(cwd, id)?
        && record.authority == authority
    {
        return Ok(Some(record));
    }
    reply.refuse("request_unknown", "the hosted call was not found");
    Ok(None)
}

fn read_run(cwd: &Path, id: &str, reply: &mut Reply) -> Result<Vec<Value>, Error> {
    let run = run_path(id);
    let Some(accepted): Option<Value> = read_json(&record_path(cwd, id).join("accepted.json"))?
    else {
        return Ok(Vec::new());
    };
    let attempt = accepted["attempt"].as_u64().filter(|number| *number > 0);
    let invocation = accepted["invocation_id"].as_str();
    if accepted["kind"] != ACCEPTED
        || accepted["request_id"] != id
        || accepted["run"] != run
        || attempt.is_none()
        || invocation.is_none()
    {
        return Err(Error::internal("invalid hosted call acceptance"));
    }
    reply.attempt = attempt;
    reply.report.invocation = invocation.map(str::to_owned);
    reply.report.run = Some(run.clone());
    let data = read_regular_file(&cwd.join(run).join("events.jsonl"), EVENTS_LIMIT)?;
    let events = data
        .as_deref()
        .map(grida_fx_runtime::events::parse_events_tolerant)
        .unwrap_or_default();
    if !events.first().is_some_and(|event| {
        event["event"] == "run_started"
            && event["invocation_id"].as_str() == invocation
            && event["attempt_number"].as_u64() == attempt
    }) {
        return Ok(Vec::new());
    }
    Ok(events)
}

fn observe(
    cwd: &Path,
    id: &str,
    record: &Reservation,
    reply: &mut Reply,
) -> Result<Vec<Value>, Error> {
    reply.capability = Some(record.capability.clone());
    reply.report.route = Some(record.route.clone());
    reply.report.ceiling = Some(Usd(record.ceiling));
    reply.forecast = record.forecast.clone();
    let path = record_path(cwd, id);
    if let Disposition::Closed { error } = &record.disposition {
        sync_directory(&path)?;
        reply.report.status = "refused";
        reply.report.error = error.clone();
        reply.dispatch = Some("not_dispatched");
        return Ok(Vec::new());
    }
    if read_json::<bool>(&path.join("refused.json"))? == Some(true) {
        reply.refuse("execution_unavailable", "the run could not start");
        reply.dispatch = Some("not_dispatched");
        return Ok(Vec::new());
    }
    // Read events after probing the writer so a collector that just finished is visible.
    let run_active = File::open(cwd.join(run_path(id)).join("run.lock"))
        .is_ok_and(|file| matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)));
    let events = read_run(cwd, id, reply)?;
    let terminal = events.last().filter(|last| {
        matches!(
            last["event"].as_str(),
            Some("run_finished" | "run_cancelled")
        )
    });
    if let Some(last) = terminal {
        reply.report.charged = Usd::from_value(&last["charged_usd"]).ok();
        if last["ok"] == true && result_outputs(id, record, last, &events, reply) {
            reply.status("ok");
            reply.dispatch = Some("dispatched");
            return Ok(events);
        }
    }

    // Read the retained job by its original ledger hold, never by scanning another run's jobs.
    let call_hold = events
        .iter()
        .filter(|event| event["event"] == "budget_reserved")
        .find_map(|event| Some((event, event["call"].as_str()?)));
    if run_active {
        reply.status("pending");
        reply.dispatch = Some("unknown");
    } else if let Some((hold, key)) = call_hold {
        let store = Store::open(&cwd.join(STORE));
        let job = store.load_job(key)?;
        let saved = store.load_call(key).is_some();
        if saved
            && terminal.is_some_and(|last| {
                last["event"] == "run_finished"
                    && events.iter().rev().any(|event| {
                        event["invocation_id"] == last["invocation_id"]
                            && event["event"] == "node_failed"
                            && event["id"] == "encode#1"
                    })
            })
        {
            reply.report.failure(
                "failed",
                Some("export_failed"),
                "The PNG was generated. FX could not encode it as a WebP still.",
                Value::Null,
            );
            reply.dispatch = Some("dispatched");
        } else if saved
            || job
                .as_ref()
                .is_some_and(|job| job.state != JobState::Unavailable && job.handle.is_some())
        {
            reply.status("recoverable");
            reply.dispatch = Some("dispatched");
        } else if job
            .as_ref()
            .is_some_and(|job| job.state == JobState::Unavailable)
        {
            reply.report.failure(
                "failed",
                Some("result_unavailable"),
                "the original provider result is unavailable",
                Value::Null,
            );
            reply.dispatch = Some("dispatched");
        } else if job.is_some_and(|job| job.state == JobState::Submitting) {
            uncertain(reply);
        } else {
            let failure = terminal.and_then(|_| {
                events
                    .iter()
                    .rfind(|event| {
                        event["event"] == "call_attempt_failed"
                            && event["call"] == key
                            && event["invocation_id"] == hold["invocation_id"]
                    })
                    .filter(|event| event["retryable"] == false)
            });
            if let Some((code, message)) = failure.and_then(confirmed_refusal) {
                reply.refuse(code, message);
                reply.dispatch = Some("not_dispatched");
            } else if failure.is_some_and(|event| event["outcome"] == "failed")
                && events.iter().any(|event| {
                    // FX also books the hold after a lost reply. Only a provider-reported
                    // cost on this attempt establishes dispatch from its failure record.
                    event["event"] == "budget_settled"
                        && event["node_id"] == hold["node_id"]
                        && event["invocation_id"] == hold["invocation_id"]
                        && event["reported"] == true
                })
            {
                reply.report.failure(
                    "failed",
                    Some("call_failed"),
                    "the provider call failed after dispatch",
                    Value::Null,
                );
                reply.dispatch = Some("dispatched");
            } else {
                uncertain(reply);
            }
        }
    } else if let Some(last) = terminal {
        if last["event"] == "run_cancelled" {
            reply.status("cancelled");
        } else {
            reply.refuse(
                "execution_unavailable",
                "the selected route could not dispatch the call",
            );
        }
        reply.dispatch = Some("not_dispatched");
    } else {
        uncertain(reply);
    }
    Ok(events)
}

fn uncertain(reply: &mut Reply) {
    reply.report.failure(
        "uncertain",
        Some("generation_unconfirmed"),
        "the generation could not be confirmed",
        Value::Null,
    );
    reply.dispatch = Some("unknown");
}

fn result_outputs(
    id: &str,
    record: &Reservation,
    last: &Value,
    events: &[Value],
    reply: &mut Reply,
) -> bool {
    let Some(capability) = hosted_direct_capability(&record.capability) else {
        return false;
    };
    let port = capability.output();
    let file = &last["outputs"][port]["file"];
    let Some(kind) = file["kind"].as_str() else {
        return false;
    };
    if file["size"].as_u64().is_none() || file["digest"].as_str().is_none() {
        return false;
    }
    let name = grida_fx_runtime::folder::named(port, kind);
    reply.outputs = json!({ (port): {
        "request_id": id,
        "target": { "kind": "artifact", "artifact": {
            "name": name, "kind": kind, "digest": file["digest"], "size": file["size"], "url": null,
        }},
    }});
    if let GenerationCapability::Video = capability
        && let Some(node) = events
            .iter()
            .rfind(|event| event["event"] == "node_finished")
    {
        reply.data = json!({"facts": super::super::video_facts(&node["facts"])});
    }
    true
}

fn collect(
    cwd: &Path,
    id: &str,
    record: &Reservation,
    bindings: Vec<Binding>,
    reply: &mut Reply,
) -> Result<(), Error> {
    let events = observe(cwd, id, record, reply)?;
    if reply.report.status != "recoverable" && reply.report.error["code"] != "export_failed" {
        return Ok(());
    }
    let Disposition::Admitted {
        call,
        binding,
        route_entry,
    } = &record.disposition
    else {
        return Ok(());
    };
    let Some(mut table) = bindings_table(bindings, &call.capability, Some(&call.route), reply)?
    else {
        return Ok(());
    };
    let Some(mut selected) = table
        .remove(&call.route)
        .filter(|selected| selected.identity() == *binding)
    else {
        reply.refuse(
            "binding_changed",
            "collection needs the original route and adapter contract",
        );
        return Ok(());
    };
    restore_route(&mut selected, call, route_entry.as_ref())?;
    let capability = hosted_direct_capability(&call.capability)
        .ok_or_else(|| Error::internal("invalid hosted record"))?;
    let inputs = call
        .inputs
        .as_object()
        .ok_or_else(|| Error::internal("invalid hosted record"))?;
    let Some(mut execution) = execution(
        cwd,
        call,
        inputs,
        capability,
        selected,
        Some((id, Usd(record.ceiling))),
        reply,
    )?
    else {
        return Ok(());
    };
    let expected =
        last_invocation(&events).ok_or_else(|| Error::internal("invalid hosted record"))?;
    let run = run_path(id);
    // The runner checks the last invocation and takes the folder lock before recovery; a
    // concurrent collector observes the winning invocation without acquiring another hold.
    let outcome = runner::run_with_expected_invocation(
        Arc::clone(&execution.engine),
        &mut execution.planner,
        &mut NoHost,
        execution.plan.clone(),
        RunOptions {
            folder: cwd.join(&run),
            label: run,
            existing: true,
            recover: true,
            single_attempt: true,
            ..RunOptions::default()
        },
        Some(expected),
        |_| crate::interrupt::runner_started(),
    );
    crate::interrupt::runner_ended();
    if let Err(runner::RunError::Fatal(error)) = outcome {
        return Err(error);
    }
    observe(cwd, id, record, reply)?;
    if matches!(outcome, Err(runner::RunError::Refused(_))) && reply.report.status == "recoverable"
    {
        reply.refuse(
            "recovery_unavailable",
            "the retained run could not start collection",
        );
    }
    Ok(())
}

fn last_invocation(events: &[Value]) -> Option<&str> {
    events
        .iter()
        .rfind(|event| event["event"] == "run_started")
        .and_then(|event| event["invocation_id"].as_str())
}

fn resolve(
    cwd: &Path,
    id: &str,
    record: &Reservation,
    reference: &Value,
    reply: &mut Reply,
) -> Result<(), Error> {
    observe(cwd, id, record, reply)?;
    if !reply
        .outputs
        .as_object()
        .is_some_and(|outputs| outputs.values().any(|output| output == reference))
    {
        reply.refuse(
            "file_unknown",
            "the file reference is not an output of this request",
        );
        return Ok(());
    }
    let path = cwd.join(run_path(id));
    if path.canonicalize().ok().as_ref() != Some(&path) {
        return Err(Error::internal("invalid hosted run path"));
    }
    let native = json!({"subject":{"kind":"run"}, "target":reference["target"]});
    match grida_fx_viewer::files::resolve(&path, &native, None, None) {
        Ok(resolution) => reply.resolution = resolution,
        Err(_) => {
            reply.resolution = json!({
                "target": reference["target"], "local_path": null,
                "reason": "Recorded artifact bytes are unavailable.",
            });
        }
    }
    Ok(())
}
