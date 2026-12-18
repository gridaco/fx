//! Versioned one-shot calls in a private application scope (spec/call.md).

mod capability;
pub(crate) mod native;
pub(crate) use capability::{route_entry, valid_generation_inputs};

use super::{Report, runner};
use crate::engine;
use grida_fx_core::Error;
use grida_fx_core::host::NoHost;
use grida_fx_core::money::Usd;
use grida_fx_core::plan::{Estimate, output::plan_digest};
use grida_fx_core::project::{ImageCall, make_host_image_call_planner};
use grida_fx_core::providers::{
    BaseUrl, Declaration, Declarations, DeclaredAdapter, LoadedAdapter,
};
use grida_fx_core::routes::{RouteTable, parse_route_id};
use grida_fx_core::value::{digest, file_digest, is_digest, is_fresh_id};
use grida_fx_protocol::CallKind;
use grida_fx_providers::clock::SystemClock;
use grida_fx_providers::live::Network;
use grida_fx_providers::transport::Offline;
use grida_fx_providers::{Adapters, Keys, Setup};
use grida_fx_runtime::adapter_host::{AdapterHost, Launch, Launched};
use grida_fx_runtime::engine::Engine;
use grida_fx_runtime::host::connection::{Connection, Incoming, NoIncoming};
use grida_fx_runtime::runner::{ReadyRun, RunOptions};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, atomic::AtomicBool};
use std::time::Duration;

const CAPABILITY: &str = "image.generate";
const REQUEST_LIMIT: u64 = 32 * 1024;
const EVENTS_LIMIT: u64 = 4 * 1024 * 1024;
const IMAGE_LIMIT: usize = 64 * 1024 * 1024;
const RESULT_KIND: &str = "fx-host-call-result-v1";
const ACCEPTED_KIND: &str = "fx-host-call-accepted-v1";
const SOCKET: &str = "adapter.sock";

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Prepare {
        authority: String,
        call: Call,
        adapter_socket: Option<PathBuf>,
    },
    Start {
        authority: String,
        request_id: String,
        plan_id: String,
        max_usd: String,
        call: Call,
        adapter_socket: Option<PathBuf>,
    },
    Status {
        authority: String,
        request_id: String,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Call {
    prompt: String,
    route: Value,
    adapter_version: Option<u64>,
    background: Option<String>,
    size: Option<String>,
}

struct Start<'a> {
    id: &'a str,
    plan_id: &'a str,
    ceiling: Usd,
}

#[derive(Deserialize, Serialize)]
struct Reservation {
    authority: String,
    request: String,
    plan_id: String,
    route: String,
    ceiling_usd: Value,
    low_usd: Value,
    high_usd: Value,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StoredReservation {
    Direct(capability::Reservation),
    Image(Reservation),
}

#[derive(Serialize)]
struct Accepted {
    kind: &'static str,
    request_id: String,
    run: String,
    invocation_id: String,
    attempt: u64,
}

#[derive(Default)]
struct Reply {
    report: Report,
    request_id: Option<String>,
    plan_id: Option<String>,
    attempt: Option<u64>,
    setup: Option<&'static str>,
}

impl Reply {
    fn refuse(&mut self, code: &str, message: &str) {
        self.report
            .failure("refused", Some(code), message, Value::Null);
    }
}

pub fn run() -> Result<u8, Error> {
    let input = read_bounded(io::stdin().lock(), REQUEST_LIMIT)
        .ok()
        .and_then(|bytes| grida_fx_core::value::parse_json(std::str::from_utf8(&bytes).ok()?).ok());
    if let Some(input) = input.as_ref().filter(|input| input["version"] == 2) {
        return Ok(capability::run(input.clone()));
    }
    let mut reply = Reply::default();
    if handle(input, &mut reply).is_err() {
        // A protocol or filesystem failure may mention a caller's inputs or its private paths.
        reply.report.failure(
            "error",
            Some("host_call_failed"),
            "the hosted call could not be processed",
            Value::Null,
        );
    }
    let mut document = reply.report.document(CAPABILITY, false);
    document["kind"] = RESULT_KIND.into();
    document["request_id"] = json!(reply.request_id);
    document["plan_id"] = json!(reply.plan_id);
    document["attempt"] = json!(reply.attempt);
    document["setup"] = json!(reply.setup);
    let _ = emit(&document);
    Ok(match reply.report.status {
        "planned" | "ok" => 0,
        "cancelled" => 130,
        "error" => 2,
        _ => 1,
    })
}

fn handle(input: Option<Value>, reply: &mut Reply) -> Result<(), Error> {
    let request: Request = input
        .and_then(|value| serde_json::from_value(value).ok())
        .ok_or_else(|| Error::usage("invalid hosted call request"))?;
    let cwd = super::working_directory()?;
    check_private_directory(&cwd)?;
    match request {
        Request::Prepare {
            authority,
            call,
            adapter_socket,
        } => execute(
            &cwd,
            &authority,
            &call,
            adapter_socket.as_deref(),
            None,
            reply,
        ),
        Request::Start {
            authority,
            request_id,
            plan_id,
            max_usd,
            call,
            adapter_socket,
        } => {
            validate_id(&request_id)?;
            if !is_digest(&plan_id) {
                return Err(Error::usage("invalid hosted call plan ID"));
            }
            reply.request_id = Some(request_id.clone());
            let ceiling =
                Usd::parse(&max_usd).map_err(|_| Error::usage("invalid hosted call budget"))?;
            execute(
                &cwd,
                &authority,
                &call,
                adapter_socket.as_deref(),
                Some(Start {
                    id: &request_id,
                    plan_id: &plan_id,
                    ceiling,
                }),
                reply,
            )
        }
        Request::Status {
            authority,
            request_id,
        } => {
            validate_id(&request_id)?;
            reply.request_id = Some(request_id.clone());
            let authority = authority_digest(&authority)?;
            match reservation(&cwd, &request_id)? {
                Some(StoredReservation::Image(binding)) if binding.authority == authority => {
                    observe(&cwd, &request_id, &binding, reply)
                }
                _ => {
                    reply.refuse("request_unknown", "the hosted call was not found");
                    Ok(())
                }
            }
        }
    }
}

fn execute(
    cwd: &Path,
    authority: &str,
    call: &Call,
    adapter_socket: Option<&Path>,
    start: Option<Start<'_>>,
    reply: &mut Reply,
) -> Result<(), Error> {
    let authority = authority_digest(authority)?;
    if call.route.is_string() && (call.adapter_version.is_some() || adapter_socket.is_some()) {
        reply.refuse(
            "unsupported_route",
            "a built-in route takes no socket adapter",
        );
        return Ok(());
    }
    let request = start.as_ref().map(|start| {
        digest(&json!([
            "fx-host-call-request-v1",
            authority,
            start.plan_id,
            start.ceiling.to_value(),
            call,
        ]))
    });
    if let (Some(start), Some(request)) = (&start, &request)
        && let Some(binding) = reservation(cwd, start.id)?
    {
        return repeat(cwd, start.id, request, &binding, reply);
    }

    if call.prompt.trim().is_empty()
        || call.prompt.len() > 8 * 1024
        || call
            .background
            .as_deref()
            .is_some_and(|value| !matches!(value, "auto" | "opaque" | "transparent"))
        || grida_fx_providers::wire::parse_size(call.size.as_deref().map(Value::from).as_ref())
            .is_err()
    {
        reply.refuse("invalid_input", "invalid hosted image input");
        return Ok(());
    }
    let runtime = engine::runtime()?;
    let selection = {
        let _entered = runtime.enter();
        select(cwd, call, adapter_socket, start.is_some())?
    };
    let (route, routes, adapters, binding) = match selection {
        Ok(selection) => selection,
        Err(refusal) => {
            reply.refuse(refusal.0, refusal.1);
            return Ok(());
        }
    };
    let max_usd = start.as_ref().map(|start| start.ceiling);
    let mut planner = make_host_image_call_planner(
        cwd,
        routes,
        max_usd,
        ImageCall {
            prompt: &call.prompt,
            route: Some(&route),
            background: call.background.as_deref(),
            size: call.size.as_deref(),
        },
    )?;
    let worker = Arc::new(
        Engine::without_node_hosts(
            runtime.handle().clone(),
            cwd.to_owned(),
            &planner.project.cache_dir(),
            adapters,
            start.is_some(),
        )
        .with_private_roots([cwd.to_owned()]),
    );

    let result = (|| {
        let mut host = NoHost;
        // Separate deliberate invocations even when the user submits identical inputs.
        planner.fresh_id = Some(match &start {
            Some(start) => start.id.to_owned(),
            None => super::fresh_id()?,
        });
        let plan = engine::plan(&worker, &mut planner, &mut host)?;
        if !plan.ok() {
            reply.refuse(
                "invalid_input",
                "the selected route does not accept these inputs",
            );
            return Ok(());
        }
        let estimate = plan.estimate();
        reply.report.route = Some(route.clone());
        reply.report.forecast = Some(estimate);
        reply.report.ceiling = max_usd;
        if estimate.unpriced_calls != 0 {
            reply.refuse(
                "price_unavailable",
                "the selected image route has no spending forecast",
            );
            return Ok(());
        }
        let fresh = planner.fresh_id.take();
        let planned = plan_digest(&plan, &planner)
            .ok_or_else(|| Error::internal("hosted call plan has pending input"))?;
        planner.fresh_id = fresh;
        let plan_id = digest(&json!([
            "fx-host-call-plan-v1",
            planned,
            authority,
            call,
            estimate.low.to_value(),
            estimate.high.to_value(),
        ]));
        let Some(start) = start else {
            reply.plan_id = Some(plan_id);
            if let Some(message) = binding.prepare(&runtime, reply) {
                reply.refuse("setup_required", message);
            } else {
                reply.report.status = "planned";
            }
            return Ok(());
        };
        if start.plan_id != plan_id {
            reply.refuse("plan_changed", "the image plan changed; prepare it again");
            return Ok(());
        }
        reply.plan_id = Some(plan_id.clone());
        if start.ceiling < estimate.high {
            reply.refuse(
                "budget_required",
                "the approved spending ceiling is below the forecast",
            );
            return Ok(());
        }
        if let Some(message) = binding.setup_missing() {
            reply.setup = Some("required");
            reply.refuse("setup_required", message);
            return Ok(());
        }
        if matches!(
            &binding,
            Binding::Native {
                network: Network::Off,
                ..
            }
        ) {
            reply.refuse(
                "execution_unavailable",
                "FX network access is disabled for this call",
            );
            return Ok(());
        }
        if runner::refused(&plan, worker.live, &worker.adapters.plan_providers()).is_some() {
            reply.refuse(
                "execution_unavailable",
                "the image route cannot run in this environment",
            );
            return Ok(());
        }
        let binding = Reservation {
            authority,
            request: request.expect("start has a request digest"),
            plan_id,
            route,
            ceiling_usd: start.ceiling.to_value(),
            low_usd: estimate.low.to_value(),
            high_usd: estimate.high.to_value(),
        };
        let path = record_path(cwd, start.id);
        if let Some(existing) = claim(cwd, &path, &binding)? {
            return repeat(cwd, start.id, &binding.request, &existing, reply);
        }
        let run = run_path(start.id);
        let outcome = runner::run_with_fallible_ready(
            Arc::clone(&worker),
            &mut planner,
            &mut host,
            plan,
            RunOptions {
                folder: cwd.join(&run),
                label: run.clone(),
                single_attempt: true,
                ..RunOptions::default()
            },
            |ready| accept(&path, start.id, &run, ready, ACCEPTED_KIND),
        );
        crate::interrupt::runner_ended();
        if matches!(outcome, Err(runner::RunError::Refused(_))) {
            publish(&path.join("refused.json"), &Value::Bool(true))?;
        }
        observe(cwd, start.id, &binding, reply)
    })();

    // The prepare process may have connected a peer without entering the runner.
    if !worker.live {
        runtime.block_on(worker.adapters.shutdown());
    }
    engine::shutdown(&runtime, &worker);
    result
}

enum Binding {
    Native {
        network: Network,
        setup_error: Option<String>,
    },
    Socket {
        adapter: Arc<AdapterHost>,
        socket: Socket,
    },
}

impl Binding {
    fn prepare(&self, runtime: &tokio::runtime::Runtime, reply: &mut Reply) -> Option<&str> {
        let missing = match self {
            Self::Native { setup_error, .. } => setup_error.as_deref(),
            Self::Socket { adapter, .. } if runtime.block_on(adapter.verify()).is_ok() => None,
            Self::Socket { .. } => Some("the hosted adapter needs a verified connection"),
        };
        reply.setup = Some(match (self, &missing) {
            (_, Some(_)) => "required",
            (Self::Native { .. }, None) => "configured",
            (Self::Socket { .. }, None) => "verified",
        });
        missing
    }

    fn setup_missing(&self) -> Option<&str> {
        match self {
            Self::Native { setup_error, .. } => setup_error.as_deref(),
            Self::Socket { socket, .. } if socket.available() => None,
            Self::Socket { .. } => Some("the hosted adapter needs a verified connection"),
        }
    }
}

pub(crate) struct RouteRefusal(pub(crate) &'static str, pub(crate) &'static str);

const UNSUPPORTED_ROUTE: RouteRefusal =
    RouteRefusal("unsupported_route", "choose a qualified hosted image route");

type SelectedRoute = (String, RouteTable, Adapters, Binding);

fn select(
    cwd: &Path,
    call: &Call,
    adapter_socket: Option<&Path>,
    live: bool,
) -> Result<Result<SelectedRoute, RouteRefusal>, Error> {
    if let Some(id) = call.route.as_str() {
        let Some(native) = native::Native::select(CAPABILITY, id, &engine::process_env)? else {
            return Ok(Err(UNSUPPORTED_ROUTE));
        };
        let Some(adapters) = native.adapters(live)? else {
            return Ok(Err(UNSUPPORTED_ROUTE));
        };
        return Ok(Ok((
            id.to_owned(),
            native.routes(),
            adapters,
            Binding::Native {
                network: native.network,
                setup_error: native.setup_missing(),
            },
        )));
    }
    let path = match adapter_socket {
        Some(path) => checked_socket_path(cwd, path)?,
        None => PathBuf::from(SOCKET),
    };
    let owner = cwd
        .metadata()
        .map_err(|error| Error::io("hosted directory", &error))?
        .uid();
    let socket = Socket { path, owner };
    let (route, routes, adapter) = match route_and_adapter(call, &socket) {
        Ok(route) => route,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let mut adapters = Adapters::new();
    let adapter = Arc::new(adapter);
    let (_, provider) = parse_route_id(&route).expect("the route was parsed");
    adapter.register(&mut adapters, &provider);
    Ok(Ok((
        route,
        routes,
        adapters,
        Binding::Socket { adapter, socket },
    )))
}

fn route_and_adapter(
    call: &Call,
    socket: &Socket,
) -> Result<(String, RouteTable, AdapterHost), RouteRefusal> {
    let row = call.route.as_object().ok_or(UNSUPPORTED_ROUTE)?;
    let version = call.adapter_version.ok_or(UNSUPPORTED_ROUTE)?;
    let route = row
        .get("route")
        .and_then(Value::as_str)
        .ok_or(UNSUPPORTED_ROUTE)?;
    let (model, provider) = parse_route_id(route).map_err(|_| UNSUPPORTED_ROUTE)?;
    if row.get("capability").and_then(Value::as_str) != Some(CAPABILITY)
        || row.contains_key("extends")
        || !route_component(&model)
        || !route_component(&provider)
    {
        return Err(UNSUPPORTED_ROUTE);
    }
    let routes = declared_routes(row, CAPABILITY, version, &[])?;
    let host = socket_adapter(CAPABILITY, &provider, version, CallKind::Request, socket);
    Ok((route.to_owned(), routes, host))
}

pub(crate) fn declared_routes(
    row: &serde_json::Map<String, Value>,
    capability: &str,
    version: u64,
    bases: &[&RouteTable],
) -> Result<RouteTable, RouteRefusal> {
    let mut row = row.clone();
    let mut contract = match row.remove("contract") {
        Some(Value::Object(contract)) => contract,
        None => serde_json::Map::new(),
        _ => return Err(UNSUPPORTED_ROUTE),
    };
    for (name, value) in [
        ("adapter", json!("host#adapter")),
        ("adapter_behavior", json!(version)),
    ] {
        if contract
            .get(name)
            .is_some_and(|supplied| *supplied != value)
        {
            return Err(UNSUPPORTED_ROUTE);
        }
        contract.insert(name.into(), value);
    }
    row.insert("contract".into(), Value::Object(contract));
    RouteTable::from_document_over(
        &json!({"fx": "routes/v1", "routes": [&row]}),
        "host route",
        bases,
        &Declarations::built_in(),
    )
    .map_err(|_| {
        // Validate the price on its own so other malformed route fields keep their refusal.
        let invalid_forecast = row.get("price").is_some_and(|price| {
            let document = json!({"fx": "routes/v1", "routes": [{
                "capability": capability, "route": "example@host", "price": price,
            }]});
            RouteTable::from_document(&document, "host price").is_err()
        });
        if invalid_forecast {
            RouteRefusal(
                "invalid_forecast",
                "the hosted route has an invalid spending forecast",
            )
        } else {
            UNSUPPORTED_ROUTE
        }
    })
}

fn socket_adapter(
    capability: &str,
    provider: &str,
    version: u64,
    kind: CallKind,
    socket: &Socket,
) -> AdapterHost {
    application_adapter(
        capability,
        provider,
        version,
        kind,
        Arc::new(socket.clone()),
    )
}

pub(crate) fn application_adapter(
    capability: &str,
    provider: &str,
    version: u64,
    kind: CallKind,
    launch: Arc<dyn Launch>,
) -> AdapterHost {
    let loaded = LoadedAdapter {
        version: Some(version),
        capabilities: indexmap::IndexMap::from([(capability.to_owned(), kind)]),
        source: Default::default(),
        drift: None,
    };
    let adapter = DeclaredAdapter {
        path: "host".into(),
        attribute: "adapter".into(),
        loaded: None,
    };
    let setup = Setup::new(
        Arc::new(Offline),
        Keys::none(),
        Arc::new(SystemClock::new()),
    );
    let declaration = Declaration {
        name: provider.to_owned(),
        label: provider.to_owned(),
        credential: None,
        base_url: BaseUrl {
            variable: None,
            default: "https://adapter.invalid".into(),
        },
        download_hosts: Vec::new(),
        family: None,
        adapter: None,
    };
    AdapterHost::new(
        &adapter,
        loaded,
        setup.declared_client(&declaration),
        Vec::new(),
        launch,
    )
    .with_setup_timeout(Duration::from_secs(5))
    .with_file_size_limit(IMAGE_LIMIT)
}

fn route_component(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'/' | b':')
        })
}

#[derive(Clone)]
struct Socket {
    path: PathBuf,
    owner: u32,
}

impl Socket {
    fn available(&self) -> bool {
        fs::symlink_metadata(&self.path)
            .is_ok_and(|metadata| metadata.uid() == self.owner && metadata.file_type().is_socket())
    }
}

impl Launch for Socket {
    fn launch(
        &self,
        _: Arc<dyn Incoming>,
        _: Arc<AtomicBool>,
    ) -> grida_fx_providers::BoxFuture<'_, Result<Launched, String>> {
        Box::pin(async move {
            if !self.available() {
                return Err("the hosted adapter socket is unavailable".into());
            }
            let stream = tokio::net::UnixStream::connect(&self.path)
                .await
                .map_err(|_| "the hosted adapter socket is unavailable".to_owned())?;
            if !stream
                .peer_cred()
                .is_ok_and(|identity| identity.uid() == self.owner)
            {
                return Err("the hosted adapter socket has a different owner".into());
            }
            let (read, write) = stream.into_split();
            Ok(Launched {
                // The authenticated peer performs provider I/O itself. It has no FX fetch grant.
                connection: Connection::start(read, write, Arc::new(NoIncoming)),
                process: None,
            })
        })
    }
}

fn checked_socket_path(cwd: &Path, path: &Path) -> Result<PathBuf, Error> {
    let invalid = || Error::usage("invalid hosted adapter socket");
    let parent = path
        .parent()
        .filter(|dir| dir.is_absolute())
        .ok_or_else(invalid)?;
    check_private_directory(parent)?;
    let metadata = parent.metadata().map_err(|_| invalid())?;
    if !cwd.metadata().is_ok_and(|cwd| cwd.uid() == metadata.uid()) || path.file_name().is_none() {
        return Err(invalid());
    }
    Ok(path.to_owned())
}

pub(crate) fn authority_digest(authority: &str) -> Result<String, Error> {
    if authority.is_empty()
        || authority.len() > 128
        || !authority
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return Err(Error::usage("invalid hosted call authority"));
    }
    Ok(digest(&json!(["fx-host-call-authority-v1", authority])))
}

pub(crate) fn validate_id(id: &str) -> Result<(), Error> {
    if !is_fresh_id(id) {
        return Err(Error::usage("invalid hosted request ID"));
    }
    Ok(())
}

fn repeat(
    cwd: &Path,
    id: &str,
    request: &str,
    binding: &StoredReservation,
    reply: &mut Reply,
) -> Result<(), Error> {
    if let StoredReservation::Image(binding) = binding
        && binding.request == request
    {
        return observe(cwd, id, binding, reply);
    }
    reply.refuse(
        "request_conflict",
        "this request ID already belongs to another approval",
    );
    Ok(())
}

fn observe(cwd: &Path, id: &str, binding: &Reservation, reply: &mut Reply) -> Result<(), Error> {
    reply.plan_id = Some(binding.plan_id.clone());
    reply.report.route = Some(binding.route.clone());
    reply.report.ceiling = Usd::from_value(&binding.ceiling_usd).ok();
    reply.report.forecast = Some(Estimate {
        low: Usd::from_value(&binding.low_usd).map_err(Error::internal)?,
        high: Usd::from_value(&binding.high_usd).map_err(Error::internal)?,
        unpriced_calls: 0,
    });
    let path = record_path(cwd, id);
    if read_json::<bool>(&path.join("refused.json"))? == Some(true) {
        reply.refuse("execution_unavailable", "the image run did not start");
        return Ok(());
    }
    reply.report.failure(
        "uncertain",
        Some("generation_unconfirmed"),
        "the image generation could not be confirmed",
        Value::Null,
    );
    let Some(accepted): Option<Value> = read_json(&path.join("accepted.json"))? else {
        return Ok(());
    };
    let run = run_path(id);
    let Some(invocation) = accepted["invocation_id"].as_str() else {
        return Ok(());
    };
    let attempt = accepted["attempt"].as_u64();
    if accepted["kind"] != ACCEPTED_KIND
        || accepted["request_id"] != id
        || accepted["run"] != run
        || invocation.len() != 16
        || !invocation
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        || attempt.is_none_or(|attempt| attempt == 0)
    {
        return Err(Error::internal("invalid hosted call acceptance"));
    }
    reply.report.run = Some(run.clone());
    reply.report.invocation = Some(invocation.to_owned());
    reply.attempt = attempt;
    let Ok(Some(data)) = read_regular_file(&cwd.join(&run).join("events.jsonl"), EVENTS_LIMIT)
    else {
        return Ok(());
    };
    let events = grida_fx_runtime::events::parse_events_tolerant(&data);
    if !events.first().is_some_and(|event| {
        event["event"] == "run_started"
            && event["invocation_id"] == invocation
            && event["attempt_number"].as_u64() == attempt
    }) {
        return Ok(());
    }
    // A later standalone resume of this run does not supply evidence for the accepted request.
    let events = events
        .iter()
        .take_while(|event| event["invocation_id"] == invocation)
        .collect::<Vec<_>>();
    let Some(final_event) = events.last() else {
        return Ok(());
    };
    match final_event["event"].as_str() {
        Some("run_finished") if final_event["ok"] == true => {
            let output = &final_event["outputs"]["image"]["file"];
            if let Some(artifact) = artifact(cwd, &run, output) {
                reply.report.status = "ok";
                reply.report.error = Value::Null;
                reply.report.artifact = Some(artifact.clone());
                reply.report.output = Some(artifact);
                reply.report.cache = Some("miss");
            } else {
                reply.report.failure(
                    "failed",
                    Some("artifact_unavailable"),
                    "the image was generated but its saved file is unavailable",
                    Value::Null,
                );
            }
        }
        Some("run_cancelled") => {
            if !events
                .iter()
                .any(|event| event["event"] == "budget_reserved")
            {
                reply.report.status = "cancelled";
                reply.report.error = Value::Null;
            }
        }
        Some("run_finished") => {
            if let Some((code, message)) = events
                .iter()
                .rfind(|event| event["event"] == "call_attempt_failed")
                .and_then(|event| confirmed_refusal(event))
            {
                reply.refuse(code, message);
            }
        }
        _ => return Ok(()),
    }
    reply.report.charged = Usd::from_value(&final_event["charged_usd"]).ok();
    Ok(())
}

fn confirmed_refusal(event: &Value) -> Option<(&'static str, &'static str)> {
    let refusal = match event["outcome"].as_str()? {
        "refused" => (
            "adapter_refused",
            "the selected adapter refused this request before dispatch",
        ),
        "not_received" => ("not_received", "the provider did not receive the request"),
        _ => return None,
    };
    let reported = &event["diagnostic"];
    if reported["source"] == "provider" && reported["phase"] == "send" {
        match reported["http_status"].as_u64() {
            Some(401 | 403) => return Some(("setup_required", "the provider denied access")),
            Some(402) => return Some(("payment_required", "the provider requires payment")),
            Some(429) => return Some(("rate_limited", "the provider limited this request")),
            _ => {}
        }
    }
    Some(refusal)
}

fn artifact(cwd: &Path, run: &str, output: &Value) -> Option<String> {
    let kind = output["kind"].as_str()?;
    if !matches!(kind, "image/png" | "image/jpeg" | "image/webp") {
        return None;
    }
    let name = grida_fx_runtime::folder::named("image", kind);
    let relative = format!("{run}/outputs/{name}");
    let bytes = read_regular_file(&cwd.join(&relative), IMAGE_LIMIT as u64).ok()??;
    (output["size"].as_u64() == Some(bytes.len() as u64)
        && output["digest"].as_str() == Some(file_digest(&bytes).as_str()))
    .then_some(relative)
}

fn accept(
    path: &Path,
    id: &str,
    run: &str,
    ready: &ReadyRun,
    kind: &'static str,
) -> Result<(), Error> {
    let accepted = Accepted {
        kind,
        request_id: id.to_owned(),
        run: run.to_owned(),
        invocation_id: ready.invocation_id.clone(),
        attempt: ready.attempt.attempt_number,
    };
    File::open(ready.folder.join("events.jsonl"))
        .and_then(|log| log.sync_all())
        .map_err(|error| Error::io("hosted run start", &error))?;
    sync_directory(&ready.folder)?;
    publish(&path.join("accepted.json"), &accepted)?;
    crate::interrupt::runner_started();
    let _ = emit(&accepted);
    Ok(())
}

fn run_path(id: &str) -> String {
    format!(".fx/host-calls/{id}/run")
}

fn record_path(cwd: &Path, id: &str) -> PathBuf {
    cwd.join(".fx/host-calls").join(id)
}

fn reservation(cwd: &Path, id: &str) -> Result<Option<StoredReservation>, Error> {
    read_reservation(&record_path(cwd, id).join("reservation.json"))
}

fn read_reservation(path: &Path) -> Result<Option<StoredReservation>, Error> {
    // The direct receipt adds scope, identity, forecast and disposition to the bounded request.
    read_regular_file(path, REQUEST_LIMIT * 2)?
        .map(|bytes| {
            serde_json::from_slice(&bytes)
                .map_err(|_| Error::internal("invalid hosted call record"))
        })
        .transpose()
}

fn claim(
    cwd: &Path,
    path: &Path,
    binding: &impl Serialize,
) -> Result<Option<StoredReservation>, Error> {
    for path in [cwd.join(".fx"), cwd.join(".fx/host-calls"), path.to_owned()] {
        if let Err(error) = fs::DirBuilder::new().mode(0o700).create(&path)
            && error.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(Error::io("hosted call records", &error));
        }
        check_private_directory(&path)?;
        sync_directory(path.parent().expect("record has a parent"))?;
    }
    let reservation = path.join("reservation.json");
    let mut temporary = tempfile::NamedTempFile::new_in(path)
        .map_err(|error| Error::io("hosted call records", &error))?;
    serde_json::to_writer(&mut temporary, binding)
        .map_err(|_| Error::internal("cannot encode hosted call record"))?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| Error::io("hosted call records", &error))?;
    match temporary.persist_noclobber(&reservation) {
        Ok(_) => {
            sync_directory(path)?;
            Ok(None)
        }
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
            let existing = read_reservation(&reservation)?
                .ok_or_else(|| Error::internal("the hosted call reservation disappeared"))?;
            Ok(Some(existing))
        }
        Err(error) => Err(Error::io("hosted call records", &error.error)),
    }
}

pub(crate) fn check_private_directory(path: &Path) -> Result<(), Error> {
    let metadata =
        fs::symlink_metadata(path).map_err(|error| Error::io("hosted directory", &error))?;
    if !metadata.is_dir()
        || metadata.permissions().mode() & 0o077 != 0
        || path.canonicalize().ok().as_deref() != Some(path)
    {
        return Err(Error::usage("hosted calls need a private directory"));
    }
    Ok(())
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, Error> {
    read_regular_file(path, REQUEST_LIMIT)?
        .map(|bytes| {
            serde_json::from_slice(&bytes)
                .map_err(|_| Error::internal("invalid hosted call record"))
        })
        .transpose()
}

fn read_regular_file(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, Error> {
    match path.symlink_metadata() {
        Ok(metadata) if metadata.is_file() && path.canonicalize().ok().as_deref() == Some(path) => {
            let bytes = File::open(path)
                .and_then(|file| read_bounded(file, limit))
                .map_err(|error| Error::io("hosted call record", &error))?;
            Ok(Some(bytes))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        _ => Err(Error::usage("invalid hosted call record path")),
    }
}

fn read_bounded(input: impl Read, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::other("hosted call input exceeds its limit"));
    }
    Ok(bytes)
}

fn publish(path: &Path, value: &impl Serialize) -> Result<(), Error> {
    let bytes = serde_json::to_vec(value)
        .map_err(|_| Error::internal("cannot encode hosted call record"))?;
    grida_fx_runtime::store::atomic_write(path, &bytes, true)
        .map_err(|error| Error::io("hosted call record", &error))?;
    sync_directory(path.parent().expect("record has a parent"))
}

pub(crate) fn sync_directory(path: &Path) -> Result<(), Error> {
    File::open(path)
        .and_then(|folder| folder.sync_all())
        .map_err(|error| Error::io("hosted call records", &error))
}

fn emit(value: &impl Serialize) -> io::Result<()> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    let mut output = io::stdout().lock();
    output.write_all(&line)?;
    output.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_rejections_require_a_definite_refusal_or_non_delivery() {
        let mut event = json!({
            "outcome": "failed",
            "charged_usd": 0,
            "diagnostic": {"source": "provider", "phase": "send", "http_status": 402}
        });
        assert!(confirmed_refusal(&event).is_none());
        event["charged_usd"] = json!(0.01);
        assert!(confirmed_refusal(&event).is_none());

        event["charged_usd"] = json!(0);
        event["outcome"] = json!("refused");
        assert_eq!(confirmed_refusal(&event).unwrap().0, "payment_required");
        event["outcome"] = json!("not_received");
        event["diagnostic"]["http_status"] = json!(429);
        assert_eq!(confirmed_refusal(&event).unwrap().0, "rate_limited");
        event["diagnostic"] = Value::Null;
        assert_eq!(confirmed_refusal(&event).unwrap().0, "not_received");
    }
}
