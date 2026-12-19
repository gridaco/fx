//! The call path (spec/protocol.md §6.1), the paid built-ins' requests and a run's host requests
//! (spec/protocol.md §6).
//!
//! Most tests drive the call path, `request_of` and the run handler alone; the end-to-end ones
//! go through the real store, ledger, retry owner, staging and event log. The stand-in ones
//! (spec/protocol.md §6.1 "Stand-in answers") answer with an answerer in the test, or over an
//! in-memory socket.

use grida_fx_core::builtins::builtin;
use grida_fx_core::money::{Units, Usd};
use grida_fx_core::routes::{PriceUnit, Route, RoutePrice, RouteTable};
use grida_fx_core::spec::{CallBound, NodeSpec, Port};
use grida_fx_core::val::{FileContent, FileValue, Val};
use grida_fx_core::value::{digest, file_digest};
use grida_fx_protocol::{ErrorCode, RetryMode, RpcError, StandInAnswerParams};
use grida_fx_providers::fake::{FakeAdapter, FakeCall};
use grida_fx_providers::testing::media;
use grida_fx_providers::{
    Adapter, Adapters, Answer, AnsweredFile, BoxFuture, CallRequest, Collected, LongJob, Sent,
    Submitted,
};
use grida_fx_runtime::calls::pacing::Pacing;
use grida_fx_runtime::calls::{CallAnswer, CallCounter, CallError, CallSite, call};
use grida_fx_runtime::engine::{Cancel, Engine, RunFiles, Services};
use grida_fx_runtime::events::{EventLog, read_events};
use grida_fx_runtime::executor::capability_node::{request_of, run as run_node};
use grida_fx_runtime::executor::requests::RunHandler;
use grida_fx_runtime::executor::{InstanceJob, JobBody};
use grida_fx_runtime::host::connection::{Connection, NoIncoming};
use grida_fx_runtime::host::pool::RunRequests;
use grida_fx_runtime::host::process::HostSpec;
use grida_fx_runtime::ledger::Ledger;
use grida_fx_runtime::stand_in::{
    Answerer, AnswererError, ConnectionAnswerer, Reply, StandIn, StandInFile,
};
use grida_fx_runtime::store::Store;
use grida_fx_runtime::store::records::{
    CallRecord, FileEntry, JobRecord, JobState, RouteEntry, call_key,
};
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

/// The cache-replay case's route fingerprint and call key (conformance/cache-replay/README.md).
const IMG_A_FINGERPRINT: &str = "4d41b81c56215efdd18574eab8e2b704a8ecc86af08d569f55cd29973c4e7ed4";
const LANTERN_KEY: &str = "3aa41bf6e466138e920882b87c9b7ef9fc22dc245a2861c121f80adaaafd066d";

fn route(capability: &str, model: &str, provider: &str, high_micros: i64) -> Route {
    Route {
        capability: capability.into(),
        model: model.into(),
        provider: provider.into(),
        model_id: None,
        selection: None,
        price: RoutePrice {
            low: Usd(high_micros / 4),
            high: Usd(high_micros),
            unit: PriceUnit::Call,
            max_units: None,
            by: None,
            tiers: IndexMap::new(),
            capped: false,
            unknown: false,
        },
        features: Default::default(),
        concurrency: None,
        requests_per_minute: None,
        max_input_pictures: None,
        contract: json!({}),
        drift: None,
    }
}

fn img_a() -> Route {
    route("image.generate", "img-a", "acme", 40_000)
}

fn site(routes: Vec<Route>, calls: &[(&str, u32)]) -> CallSite {
    CallSite {
        instance_id: "draw#1".into(),
        path: "draw".into(),
        step: "draw".into(),
        type_name: "image.generate".into(),
        takes: vec![1],
        calls: calls.iter().map(|(c, n)| (c.to_string(), *n)).collect(),
        routes: routes
            .into_iter()
            .map(|r| (r.capability.clone(), r))
            .collect(),
        limits: IndexMap::new(),
        scopes: Vec::new(),
        cancel: Cancel::new(),
    }
}

fn engine(root: &Path, adapters: Adapters, live: bool) -> Arc<Engine> {
    Arc::new(Engine::new(
        tokio::runtime::Handle::current(),
        HostSpec::python(
            PathBuf::from("python3"),
            "python3",
            root.to_path_buf(),
            Vec::new(),
        )
        .unchecked(),
        &root.join(".fx/cache"),
        1,
        adapters,
        live,
    ))
}

/// A live run's services without an event log.
fn live(engine: Arc<Engine>, ceiling: Option<Usd>) -> Arc<Services> {
    live_with(engine, Arc::new(Ledger::new(ceiling, None)), None)
}

fn live_with(
    engine: Arc<Engine>,
    ledger: Arc<Ledger>,
    events: Option<Arc<EventLog>>,
) -> Arc<Services> {
    let cancel = Cancel::new();
    let control = match &events {
        Some(events) => {
            grida_fx_runtime::run_control::RunControl::new(Arc::clone(events), cancel.clone())
        }
        None => grida_fx_runtime::run_control::RunControl::unrecorded(cancel.clone()),
    };
    Arc::new(Services {
        control,
        engine,
        ledger: Some(ledger),
        events,
        run_folder: None,
        pacing: Arc::new(Pacing::new()),
        cancel,
        invocation_id: "inv".into(),
        fresh_id: None,
        recover: false,
        recovery_calls: None,
        single_attempt: false,
        prior_call_charges: Default::default(),
        runs: AtomicU64::new(0),
        holds: AtomicU64::new(0),
    })
}

fn rpc(result: Result<impl std::fmt::Debug, CallError>) -> RpcError {
    match result {
        Err(CallError::Rpc(error)) => error,
        other => panic!("expected an RPC error, got {other:?}"),
    }
}

fn file(bytes: &[u8], kind: &str, name: &str) -> FileValue {
    FileValue {
        digest: file_digest(bytes),
        kind: kind.into(),
        name: name.into(),
        size: bytes.len() as u64,
        key: None,
        content: None,
        location: None,
    }
}

/// A job of a built-in, as `InstanceJob::from_instance` would make it.
fn builtin_job(name: &str, with: Vec<(&str, Val)>, routes: Vec<Route>) -> InstanceJob {
    let builtin = builtin(name, 1).expect("a built-in");
    let capability = builtin.spec.capability.clone().expect("a paid built-in");
    InstanceJob {
        id: "draw#1".into(),
        path: "draw".into(),
        step: "draw".into(),
        key: None,
        takes: vec![1],
        uses: builtin.uses.clone(),
        type_identity: builtin.identity(),
        spec: Arc::new(builtin.spec.clone()),
        body: JobBody::Capability {
            capability: capability.clone(),
        },
        with: with.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
        identity: None,
        read: BTreeMap::new(),
        calls: IndexMap::from([(capability, 1)]),
        routes: routes
            .into_iter()
            .map(|r| (r.capability.clone(), r))
            .collect(),
        limits: IndexMap::new(),
        scopes: Vec::new(),
        resources: IndexMap::new(),
        tools: IndexMap::new(),
        timeout_s: None,
        retry: RetryMode::Service,
        picked: None,
    }
}

fn lantern_job() -> InstanceJob {
    builtin_job(
        "image.generate",
        vec![
            ("prompt", Val::Str("a lantern".into())),
            ("background", Val::Str("auto".into())),
            ("vars", Val::Object(IndexMap::new())),
        ],
        vec![img_a()],
    )
}

// ---------------------------------------------------------------------------------------------
// The canonical request of a paid built-in.

#[test]
fn the_canonical_request_of_cache_replay() {
    let job = lantern_job();
    let request = request_of(&job).unwrap();
    assert_eq!(
        request,
        json!({"prompt": "a lantern", "background": "auto"})
    );
    assert_eq!(img_a().fingerprint(), IMG_A_FINGERPRINT);
    let key = digest(&json!({
        "kind": "fx-call-v1",
        "capability": "image.generate",
        "route": IMG_A_FINGERPRINT,
        "request": request,
        "take": [1]
    }));
    assert_eq!(key, LANTERN_KEY);
}

#[test]
fn a_text_file_param_is_its_content() {
    // spec/identity.md §14 "A call with a text file param".
    let bytes = b"\xEF\xBB\xBFHello.\r\n";
    let mut text = file(bytes, "text/plain", "line.txt");
    text.content = Some(FileContent::Text("Hello.\r\n".into()));
    let voice = route("speech.generate", "voice-a", "acme", 10_000);
    let job = builtin_job(
        "speech.generate",
        vec![
            ("text", Val::File(Box::new(text))),
            ("voice", Val::Str("narrator-a".into())),
        ],
        vec![voice.clone()],
    );
    let request = request_of(&job).unwrap();
    assert_eq!(
        request,
        json!({"text": "Hello.\r\n", "voice": "narrator-a"})
    );
    let key = digest(&json!({
        "kind": "fx-call-v1",
        "capability": "speech.generate",
        "route": voice.fingerprint(),
        "request": request,
        "take": [1]
    }));
    assert_eq!(
        key,
        "a789cf0e3723acd1caa7e89f4049e93fb445916b48c52676fdbdc26981c638d8"
    );
}

#[test]
fn inputs_are_files_on_top_of_the_params() {
    let image = file(b"img", "image/png", "a.png");
    let reference = file(b"ref", "image/png", "r.png");
    let job = builtin_job(
        "image.edit",
        vec![
            ("image", Val::File(Box::new(image.clone()))),
            ("mask", Val::Missing),
            (
                "references",
                Val::List(vec![Val::File(Box::new(reference.clone()))]),
            ),
            ("prompt", Val::Str("Make it blue.".into())),
            ("background", Val::Str("auto".into())),
            ("vars", Val::Object(IndexMap::new())),
        ],
        vec![route("image.edit", "img-a", "acme", 50_000)],
    );
    let request = request_of(&job).unwrap();
    assert_eq!(
        request,
        json!({
            "prompt": "Make it blue.",
            "background": "auto",
            "image": {"file": image.digest},
            "references": [{"file": reference.digest}]
        })
    );
    // Params first, then inputs.
    let names: Vec<_> = request.as_object().unwrap().keys().cloned().collect();
    assert_eq!(names, ["prompt", "background", "image", "references"]);
}

#[test]
fn a_keyed_input_is_an_object_by_key() {
    let front = file(b"front", "image/png", "front.png");
    let mut views = IndexMap::new();
    views.insert("front".to_string(), Val::File(Box::new(front.clone())));
    let job = builtin_job(
        "mesh.generate",
        vec![
            ("views", Val::Object(views)),
            ("quad", Val::Bool(false)),
            ("texture", Val::Bool(true)),
            ("pbr", Val::Bool(false)),
        ],
        vec![route("mesh.generate", "mesh-a", "acme", 300_000)],
    );
    assert_eq!(
        request_of(&job).unwrap(),
        json!({
            "quad": false, "texture": true, "pbr": false,
            "views": {"front": {"file": front.digest}}
        })
    );
}

#[test]
fn a_value_no_call_can_send_is_refused() {
    let job = builtin_job(
        "image.generate",
        vec![
            ("prompt", Val::Failed("brief#1".into())),
            ("background", Val::Str("auto".into())),
        ],
        vec![img_a()],
    );
    assert_eq!(
        request_of(&job).unwrap_err(),
        "prompt holds a failed result, which a paid call cannot send"
    );
}

// ---------------------------------------------------------------------------------------------
// The call path's refusals, before anything is stored or sent.

#[tokio::test]
async fn an_undeclared_capability_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let services = Services::planning(engine(dir.path(), Adapters::new(), false));
    let site = site(vec![img_a()], &[("image.generate", 1)]);
    let error = rpc(call(
        &services,
        &site,
        &CallCounter::new(),
        &RunFiles::new(),
        "image.edit",
        json!({"prompt": "p"}),
    )
    .await);
    assert_eq!(error.code, ErrorCode::CapabilityUndeclared.code());
    assert_eq!(
        error.message,
        "image.generate calls image.edit without declaring it"
    );
    assert_eq!(error.data, Some(json!({"capability": "image.edit"})));
}

#[tokio::test]
async fn a_call_that_is_not_live_still_counts_toward_the_bound() {
    let dir = tempfile::tempdir().unwrap();
    let services = Services::planning(engine(dir.path(), Adapters::new(), true));
    let site = site(vec![img_a()], &[("image.generate", 1)]);
    let counter = CallCounter::new();
    let files = RunFiles::new();
    let request = json!({"prompt": "a lantern", "background": "auto"});
    let error = rpc(call(
        &services,
        &site,
        &counter,
        &files,
        "image.generate",
        request.clone(),
    )
    .await);
    assert_eq!(error.code, ErrorCode::NotLive.code());
    assert_eq!(
        error.message,
        "image.generate on img-a@acme is a paid call; run with --live"
    );
    let data = error.data.unwrap();
    assert_eq!(data["capability"], json!("image.generate"));
    assert_eq!(data["route"], json!("img-a@acme"));
    assert!(data.get("key").is_some());
    let error = rpc(call(
        &services,
        &site,
        &counter,
        &files,
        "image.generate",
        request,
    )
    .await);
    assert_eq!(error.code, ErrorCode::OverBound.code());
    assert_eq!(
        error.message,
        "image.generate declared at most 1 image.generate calls"
    );
    assert_eq!(counter.cost(), None);
}

#[tokio::test]
async fn a_capability_without_a_route_is_no_route() {
    let dir = tempfile::tempdir().unwrap();
    let services = Services::planning(engine(dir.path(), Adapters::new(), false));
    let site = site(vec![], &[("image.generate", 2)]);
    let error = rpc(call(
        &services,
        &site,
        &CallCounter::new(),
        &RunFiles::new(),
        "image.generate",
        json!({}),
    )
    .await);
    assert_eq!(error.code, ErrorCode::NoRoute.code());
    assert_eq!(error.message, "no route serves image.generate for draw");
}

#[tokio::test]
async fn requests_hold_only_ordinary_values_and_handed_files() {
    let dir = tempfile::tempdir().unwrap();
    let services = Services::planning(engine(dir.path(), Adapters::new(), false));
    let site = site(vec![img_a()], &[("image.generate", 10)]);
    let counter = CallCounter::new();
    let files = RunFiles::new();
    let handed = file(b"x", "image/png", "x.png");
    files.insert(&handed);

    let error = rpc(call(
        &services,
        &site,
        &counter,
        &files,
        "image.generate",
        json!({"prompt": {"missing": true}}),
    )
    .await);
    assert_eq!(error.code, ErrorCode::InvalidParams.code());
    assert_eq!(
        error.message,
        "request.prompt: an object holding only `missing` in this shape is reserved for FX's own values"
    );
    assert_eq!(
        error.data,
        Some(json!({"capability": "image.generate", "route": "img-a@acme"}))
    );

    let stranger = file_digest(b"never handed");
    let error = rpc(call(
        &services,
        &site,
        &counter,
        &files,
        "image.generate",
        json!({"references": [{"file": handed.digest}, {"file": stranger}]}),
    )
    .await);
    assert_eq!(error.code, ErrorCode::UnknownFile.code());
    assert_eq!(
        error.message,
        format!("request.references[1] names the file {stranger}, which this run was not handed")
    );

    let error = rpc(call(
        &services,
        &site,
        &counter,
        &files,
        "image.generate",
        json!([1]),
    )
    .await);
    assert_eq!(error.code, ErrorCode::InvalidParams.code());
    assert_eq!(error.message, "a capability request is a JSON object");

    // A handed file passes the request checks; planning then refuses the paid call.
    let error = rpc(call(
        &services,
        &site,
        &counter,
        &files,
        "image.generate",
        json!({"references": [{"file": handed.digest}], "ordinary": {"file": "a.png"}}),
    )
    .await);
    assert_eq!(error.code, ErrorCode::NotLive.code());
}

#[tokio::test]
async fn no_adapter_is_checked_after_the_live_check() {
    let dir = tempfile::tempdir().unwrap();
    let services = live(
        engine(dir.path(), Adapters::new(), true),
        Some(Usd(1_000_000)),
    );
    let site = site(vec![img_a()], &[("image.generate", 1)]);
    let error = rpc(call(
        &services,
        &site,
        &CallCounter::new(),
        &RunFiles::new(),
        "image.generate",
        json!({"prompt": "a lantern"}),
    )
    .await);
    assert_eq!(error.code, ErrorCode::NoRoute.code());
    assert_eq!(
        error.message,
        "no adapter serves image.generate on img-a@acme"
    );
}

#[tokio::test]
async fn an_engine_that_is_not_live_makes_no_paid_call() {
    let dir = tempfile::tempdir().unwrap();
    let services = live(engine(dir.path(), Adapters::new(), false), None);
    let site = site(vec![img_a()], &[("image.generate", 1)]);
    let error = rpc(call(
        &services,
        &site,
        &CallCounter::new(),
        &RunFiles::new(),
        "image.generate",
        json!({"prompt": "a lantern"}),
    )
    .await);
    assert_eq!(error.code, ErrorCode::NotLive.code());
}

#[tokio::test]
async fn a_run_without_a_ceiling_admits_only_the_users_own_plan() {
    let dir = tempfile::tempdir().unwrap();
    // The adapter would answer; the ledger refuses first, before anything is reserved.
    let ledger = Ledger::new(Some(Usd::ZERO), None)
        .only_on(std::collections::BTreeSet::from(["codex".to_string()]));
    assert!(ledger.admits("codex") && !ledger.admits("acme"));
    let services = live_with(
        engine(dir.path(), Adapters::new(), true),
        Arc::new(ledger),
        None,
    );
    let site = site(vec![img_a()], &[("image.generate", 1)]);
    let error = rpc(call(
        &services,
        &site,
        &CallCounter::new(),
        &RunFiles::new(),
        "image.generate",
        json!({"prompt": "a lantern"}),
    )
    .await);
    assert_eq!(error.code, ErrorCode::NotLive.code());
    assert!(
        error.message.starts_with(
            "image.generate on img-a@acme is a paid call, and this run has no ceiling"
        ),
        "{}",
        error.message
    );
}

// ---------------------------------------------------------------------------------------------
// A run's host requests.

/// A project type that calls `structured.generate` once and reads `prompts/a.md`.
fn caption_job(resource: &Path) -> InstanceJob {
    let spec = NodeSpec {
        name: "caption".into(),
        description: None,
        inputs: IndexMap::from([("image".to_string(), Port::parse("image").unwrap())]),
        params: IndexMap::from([
            ("question".to_string(), json!({"type": "string"})),
            ("n".to_string(), json!({"type": "integer"})),
        ]),
        outputs: IndexMap::from([("caption".to_string(), Port::parse("text").unwrap())]),
        judge: false,
        capability: None,
        calls: IndexMap::from([("structured.generate".to_string(), CallBound::Count(1))]),
        resources: vec!["prompts/a.md".into()],
        tools: Vec::new(),
        view: None,
        version: Some(1),
        retry: RetryMode::Service,
    };
    InstanceJob {
        id: "caption#1".into(),
        path: "caption".into(),
        step: "caption".into(),
        key: None,
        takes: vec![1],
        uses: "./nodes/caption.py#caption".into(),
        type_identity: "nodes/caption.py#caption@1".into(),
        spec: Arc::new(spec),
        body: JobBody::Project {
            path: "nodes/caption.py".into(),
            attribute: "caption".into(),
        },
        with: IndexMap::from([
            (
                "image".to_string(),
                Val::File(Box::new(file(b"img", "image/png", "a.png"))),
            ),
            ("question".to_string(), Val::Str("What is it?".into())),
            ("n".to_string(), Val::Number(3.0)),
        ]),
        identity: None,
        read: BTreeMap::new(),
        calls: IndexMap::from([("structured.generate".to_string(), 1)]),
        routes: IndexMap::from([(
            "structured.generate".to_string(),
            route("structured.generate", "llm-a", "acme", 2_000),
        )]),
        limits: IndexMap::new(),
        scopes: Vec::new(),
        resources: IndexMap::from([("prompts/a.md".to_string(), resource.to_path_buf())]),
        tools: IndexMap::new(),
        timeout_s: None,
        retry: RetryMode::Service,
        picked: None,
    }
}

struct Run {
    _dir: tempfile::TempDir,
    handler: Arc<RunHandler>,
    files: Arc<RunFiles>,
    work: PathBuf,
}

fn run_with(services: impl FnOnce(Arc<Engine>) -> Arc<Services>) -> Run {
    run_for_prompt(None, services)
}

fn run_for(job: InstanceJob, services: impl FnOnce(Arc<Engine>) -> Arc<Services>) -> Run {
    run_for_prompt(Some(job), services)
}

/// A run of `job` (else the caption job, whose `prompts/a.md` is written here).
fn run_for_prompt(
    job: Option<InstanceJob>,
    services: impl FnOnce(Arc<Engine>) -> Arc<Services>,
) -> Run {
    let dir = tempfile::tempdir().unwrap();
    let prompts = dir.path().join("prompts");
    std::fs::create_dir_all(&prompts).unwrap();
    std::fs::write(
        prompts.join("a.md"),
        "\u{FEFF}<!-- a note -->\n${{ question }} (${{ n }}) about ${{ topic }}\r\n",
    )
    .unwrap();
    let work = dir.path().join(".fx/cache/work/inv-1");
    std::fs::create_dir_all(&work).unwrap();
    let services = services(engine(dir.path(), Adapters::new(), false));
    let files = Arc::new(RunFiles::new());
    let connection = Connection::start(tokio::io::empty(), tokio::io::sink(), Arc::new(NoIncoming));
    let handler = Arc::new(RunHandler::new(
        services,
        Arc::new(job.unwrap_or_else(|| caption_job(&prompts.join("a.md")))),
        "inv-1".into(),
        work.clone(),
        Arc::clone(&files),
        connection,
        Cancel::new(),
    ));
    Run {
        _dir: dir,
        handler,
        files,
        work,
    }
}

fn planning_run() -> Run {
    run_with(|engine| Arc::new(Services::planning(engine)))
}

async fn ask(handler: &Arc<RunHandler>, method: &str, params: Value) -> Result<Value, RpcError> {
    Arc::clone(handler)
        .request(method.to_string(), params)
        .await
}

#[tokio::test]
async fn an_incoming_agent_rpc_is_tracked_before_its_detached_task_starts() {
    let run = planning_run();
    let control = Arc::clone(&run.handler.services.control);
    // The connection creates this future synchronously, then spawns it separately from the
    // top-level node run. Its permit already exists even while its task has not been polled.
    let incoming = Arc::clone(&run.handler).request("agent.run".into(), json!({"run_id": "inv-1"}));
    run.handler.services.calls_settled().await;
    let draining = {
        let control = Arc::clone(&control);
        tokio::spawn(async move { control.drain_admissions().await })
    };
    tokio::task::yield_now().await;
    assert!(!draining.is_finished());
    run.handler.close();
    assert_eq!(
        incoming.await.unwrap_err().kind(),
        Some(ErrorCode::Cancelled)
    );
    draining.await.unwrap();
    assert_eq!(control.begin_finalization(), Ok(true));
}

#[tokio::test]
async fn facts_are_recorded_in_order_and_cost_usd_is_the_engines() {
    let run = planning_run();
    let h = &run.handler;
    assert_eq!(
        ask(
            h,
            "fact",
            json!({"run_id": "inv-1", "name": "score", "value": 0.5})
        )
        .await,
        Ok(json!({}))
    );
    assert_eq!(
        ask(
            h,
            "fact",
            json!({"run_id": "inv-1", "name": "words", "value": [1, "a"]})
        )
        .await,
        Ok(json!({}))
    );
    assert_eq!(
        ask(
            h,
            "fact",
            json!({"run_id": "inv-1", "name": "score", "value": 0.75})
        )
        .await,
        Ok(json!({}))
    );
    let error = ask(
        h,
        "fact",
        json!({"run_id": "inv-1", "name": "cost_usd", "value": 1}),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidParams.code());
    assert_eq!(
        error.message,
        "cost_usd is the engine's own fact; name yours otherwise"
    );
    let error = ask(
        h,
        "fact",
        json!({"run_id": "inv-1", "name": "x", "value": {"a": {"failed": "b#1"}}}),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidParams.code());
    assert_eq!(
        error.message,
        "fact x.a: an object holding only `failed` in this shape is reserved for FX's own values"
    );
    let error = ask(h, "fact", json!({"run_id": "inv-1", "value": 1}))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidParams.code());
    let facts = h.facts();
    assert_eq!(
        facts.into_iter().collect::<Vec<_>>(),
        vec![
            ("score".to_string(), json!(0.75)),
            ("words".to_string(), json!([1, "a"])),
        ]
    );
}

#[tokio::test]
async fn marks_are_checked_and_kept() {
    let run = planning_run();
    let h = &run.handler;
    let good = json!({"shape": "box", "box": [0.1, 0.1, 0.5, 0.6], "label": "cat", "score": 0.9});
    assert_eq!(
        ask(h, "annotate", json!({"run_id": "inv-1", "mark": good})).await,
        Ok(json!({}))
    );
    assert_eq!(
        ask(
            h,
            "annotate",
            json!({"run_id": "inv-1", "mark": {"label": "whole"}})
        )
        .await,
        Ok(json!({}))
    );
    for (mark, message) in [
        (
            json!({"shape": "point"}),
            Some("a point mark needs at: [x, y]"),
        ),
        (
            json!({"shape": "points", "points": [[0, 0]]}),
            Some("a points mark needs points: at least 2 [x, y] pairs"),
        ),
        (
            json!({"shape": "point", "at": [0.5, 2]}),
            Some("a mark's at lies in fractions of the image from 0 to 1, not 2"),
        ),
        (json!({"shape": "box", "box": [0, 0, 1]}), None),
        (json!({"shape": "circle"}), None),
        (json!({"label": 3}), None),
        (
            json!({"label": "x", "extra": {"collection": []}}),
            Some(
                "mark.extra: an object holding only `collection` in this shape is reserved for FX's own values",
            ),
        ),
    ] {
        let error = ask(h, "annotate", json!({"run_id": "inv-1", "mark": mark}))
            .await
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidParams.code(), "{mark}");
        if let Some(message) = message {
            assert_eq!(error.message, message, "{mark}");
        }
    }
    let marks = h.marks();
    assert_eq!(marks.len(), 2);
    assert_eq!(serde_json::to_value(&marks[0]).unwrap(), good);
}

#[tokio::test]
async fn requests_name_this_run_and_end_with_it() {
    let run = planning_run();
    let h = &run.handler;
    let error = ask(
        h,
        "fact",
        json!({"run_id": "other", "name": "a", "value": 1}),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidParams.code());
    assert_eq!(error.message, "no run other is pending on this host");
    let error = ask(h, "describe", json!({"run_id": "inv-1"}))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::MethodNotFound.code());
    // A notification of this run is shown; of another, ignored. Neither panics.
    h.notify(
        "progress".into(),
        json!({"run_id": "inv-1", "text": "half", "fraction": 0.5}),
    );
    h.notify("progress".into(), json!({"run_id": "other", "text": "x"}));
    h.close();
    let error = ask(
        h,
        "fact",
        json!({"run_id": "inv-1", "name": "a", "value": 1}),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::Cancelled.code());
    assert!(h.facts().is_empty());
}

#[tokio::test]
async fn a_cancelled_run_answers_cancelled() {
    let run = planning_run();
    run.handler.cancel.cancel();
    let error = ask(
        &run.handler,
        "prompt.render",
        json!({"run_id": "inv-1", "path": "prompts/a.md", "variables": {}}),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::Cancelled.code());
}

#[tokio::test]
async fn a_run_its_lease_stopped_answers_cancelled() {
    // What the lease does at a step's deadline, before it sends `$/cancel`.
    let run = planning_run();
    run.handler.stop();
    assert!(run.handler.cancel.is_cancelled());
    let error = ask(
        &run.handler,
        "fact",
        json!({"run_id": "inv-1", "name": "late", "value": 1}),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::Cancelled.code());
    assert!(run.handler.facts().is_empty());
}

#[tokio::test]
async fn prompts_render_over_the_params_with_variables_on_top() {
    let run = planning_run();
    let h = &run.handler;
    let rendered = ask(
        h,
        "prompt.render",
        json!({"run_id": "inv-1", "path": "prompts/a.md", "variables": {"topic": "cats", "n": 4}}),
    )
    .await
    .unwrap();
    assert_eq!(rendered, json!({"text": "What is it? (4) about cats\r\n"}));

    let error = ask(
        h,
        "prompt.render",
        json!({"run_id": "inv-1", "path": "prompts/a.md", "variables": {}}),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::ExpressionError.code());
    assert_eq!(
        error.message,
        "the prompt names 'topic', which nobody gave it"
    );

    let error = ask(
        h,
        "prompt.render",
        json!({"run_id": "inv-1", "path": "./prompts/a.md", "variables": {}}),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::UndeclaredResource.code());
    assert_eq!(
        error.message,
        "./prompts/a.md is not one of caption's declared resources"
    );

    // A file variable renders as its content; one the run was not handed is refused.
    let mut brief = file(b"a lantern", "text/plain", "brief.txt");
    brief.content = Some(FileContent::Text("a lantern".into()));
    run.files.insert(&brief);
    let rendered = ask(
        h,
        "prompt.render",
        json!({"run_id": "inv-1", "path": "prompts/a.md", "variables": {"topic": {"file": brief.digest}}}),
    )
    .await
    .unwrap();
    assert_eq!(
        rendered,
        json!({"text": "What is it? (3) about a lantern\r\n"})
    );
    let stranger = file_digest(b"nobody");
    let error = ask(
        h,
        "prompt.render",
        json!({"run_id": "inv-1", "path": "prompts/a.md", "variables": {"topic": [{"file": stranger}]}}),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::UnknownFile.code());
    assert_eq!(
        error.message,
        format!("variables.topic[0] names the file {stranger}, which this run was not handed")
    );
    let error = ask(
        h,
        "prompt.render",
        json!({"run_id": "inv-1", "path": "prompts/a.md", "variables": {"topic": {"pending": 1}}}),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidParams.code());
}

#[tokio::test]
async fn file_puts_are_refused_before_anything_is_stored() {
    let run = planning_run();
    let h = &run.handler;
    std::fs::write(run.work.join("a.png"), b"png").unwrap();
    let error = ask(
        h,
        "file.put",
        json!({"run_id": "inv-1", "work_path": "../escape.png"}),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::OutsideWorkDir.code());
    assert_eq!(
        error.message,
        "../escape.png names nothing inside the work dir"
    );
    let error = ask(
        h,
        "file.put",
        json!({"run_id": "inv-1", "work_path": "b.png"}),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::OutsideWorkDir.code());
    let error = ask(h, "file.put", json!({"run_id": "inv-1", "base64": "AAE"}))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidParams.code());
    assert_eq!(error.message, "base64 is not RFC 4648 base64 with padding");
    let error = ask(
        h,
        "file.put",
        json!({"run_id": "inv-1", "json": {"a": {"missing": true}}}),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidParams.code());
    assert_eq!(
        error.message,
        "json.a: an object holding only `missing` in this shape is reserved for FX's own values"
    );
    // Exactly one source, members it takes, and text where text belongs: each said as a
    // sentence, never as the reader's own text.
    for (params, message) in [
        (
            json!({"run_id": "inv-1", "base64": "AAE=", "json": 1}),
            "file.put takes exactly one of work_path, base64, json",
        ),
        (
            json!({"run_id": "inv-1", "kind": "json"}),
            "file.put takes exactly one of work_path, base64, json",
        ),
        (
            json!({"run_id": "inv-1", "base64": "AAE=", "colour": "red"}),
            "file.put: colour is not one of its fields",
        ),
        (
            json!({"run_id": "inv-1", "work_path": 3}),
            "file.put: work_path is text",
        ),
        (
            json!({"run_id": "inv-1", "base64": "AAE=", "kind": 3}),
            "file.put: it holds the number 3 where text belongs",
        ),
    ] {
        let error = ask(h, "file.put", params.clone()).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidParams.code(), "{params}");
        assert_eq!(error.message, message, "{params}");
    }
    let error = ask(
        h,
        "file.put",
        json!({"run_id": "inv-1", "base64": "AAE=", "kind": ""}),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidParams.code());
}

#[tokio::test]
async fn a_capability_request_goes_through_the_call_path() {
    let run = planning_run();
    let error = ask(
        &run.handler,
        "capability",
        json!({"run_id": "inv-1", "capability": "structured.generate", "request": {"prompt": "p"}}),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::NotLive.code());
    assert_eq!(
        error.message,
        "structured.generate on llm-a@acme is a paid call; run with --live"
    );
    let error = ask(
        &run.handler,
        "capability",
        json!({"run_id": "inv-1", "capability": "structured.generate", "request": {"prompt": "p"}}),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::OverBound.code());
    assert_eq!(
        error.message,
        "caption declared at most 1 structured.generate calls"
    );
}

#[tokio::test]
async fn agent_pictures_must_be_files_the_run_was_handed() {
    let run = planning_run();
    let stranger = file_digest(b"nobody");
    let error = ask(
        &run.handler,
        "agent.run",
        json!({
            "run_id": "inv-1", "agent_id": "a1", "system": "s", "instructions": "i",
            "images": [{"file": stranger}], "tools": [], "max_steps": 1, "submit": null, "check": false
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::UnknownFile.code());
    assert_eq!(
        error.message,
        format!("images[0] names the file {stranger}, which this run was not handed")
    );
    // The project type declares no agent.turn: the first turn is refused by the call path.
    let error = ask(
        &run.handler,
        "agent.run",
        json!({
            "run_id": "inv-1", "agent_id": "a1", "system": "s", "instructions": "i",
            "tools": [], "max_steps": 1, "submit": null, "check": false
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::CapabilityUndeclared.code());
    assert_eq!(
        error.message,
        "caption calls agent.turn without declaring it"
    );
    // The loop had started: the error carries the transcript so far, for the body to read.
    assert_eq!(
        error.data.as_ref().unwrap()["transcript"],
        json!([{"role": "user", "content": "i"}])
    );
    assert_eq!(
        error.data.as_ref().unwrap()["capability"],
        json!("agent.turn")
    );
    // Refused before the first turn: no transcript.
    let error = ask(
        &run.handler,
        "agent.run",
        json!({
            "run_id": "inv-1", "agent_id": "a1", "system": "s", "instructions": "i",
            "tools": [], "max_steps": 0, "submit": null, "check": false
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidParams.code());
    assert_eq!(error.data, None);
}

// ---------------------------------------------------------------------------------------------
// End to end, with the store, the ledger, the retry owner and the FakeAdapter.

fn lantern_png() -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join(
            "../../conformance/cache-replay/in/.fx/cache/files/f3/f3945de0c1182a1b279816f51ef2e79938d04957c7bfde94cd4bf2eb4c2170b4",
        ),
    )
    .unwrap()
}

/// Seeds the store with the cache-replay case's call record.
fn seed_lantern(store: &Store) {
    let bytes = lantern_png();
    let stored = store.put_bytes(&bytes).unwrap();
    store
        .save_call(&CallRecord {
            key: LANTERN_KEY.into(),
            capability: "image.generate".into(),
            route: RouteEntry {
                id: "img-a@acme".into(),
                fingerprint: IMG_A_FINGERPRINT.into(),
            },
            request: json!({"background": "auto", "prompt": "a lantern"}),
            take: vec![1],
            fresh_id: None,
            files: IndexMap::from([(
                "image".to_string(),
                FileEntry {
                    digest: stored.digest,
                    kind: "image/png".into(),
                    name: "image".into(),
                    size: stored.size,
                    key: None,
                },
            )]),
            data: Value::Null,
            cost_usd: Some(Usd(20_000)),
            usage: None,
        })
        .unwrap();
}

fn answered(bytes: &[u8], cost: Option<Usd>) -> Answer {
    Answer {
        files: IndexMap::from([(
            "image".to_string(),
            AnsweredFile {
                kind: "image/png".into(),
                bytes: bytes.to_vec(),
            },
        )]),
        data: json!({"revised_prompt": "a lantern"}),
        cost,
        usage: None,
    }
}

fn lantern_request() -> Value {
    json!({"prompt": "a lantern", "background": "auto"})
}

#[test]
fn the_cache_replay_key_is_the_call_key() {
    assert_eq!(
        call_key(
            "image.generate",
            IMG_A_FINGERPRINT,
            &lantern_request(),
            &[1]
        ),
        LANTERN_KEY
    );
}

#[tokio::test]
async fn a_recorded_call_replays_offline_without_adapters() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path(), Adapters::new(), false);
    seed_lantern(&engine.store);
    // A leftover job record of an answered call is removed by the hit.
    engine
        .store
        .save_job(&JobRecord {
            key: LANTERN_KEY.into(),
            capability: "image.generate".into(),
            route: RouteEntry {
                id: "img-a@acme".into(),
                fingerprint: IMG_A_FINGERPRINT.into(),
            },
            request: lantern_request(),
            take: vec![1],
            fresh_id: None,
            state: JobState::Submitting,
            handle: None,
            charged_usd: None,
            note: None,
            diagnostic: None,
        })
        .unwrap();
    let services = Services::planning(Arc::clone(&engine));
    let counter = CallCounter::new();
    let files = RunFiles::new();
    let site = site(vec![img_a()], &[("image.generate", 1)]);
    let answer = call(
        &services,
        &site,
        &counter,
        &files,
        "image.generate",
        lantern_request(),
    )
    .await
    .unwrap();
    assert_eq!(answer.key, LANTERN_KEY);
    assert!(answer.cached);
    assert_eq!(answer.cost, Some(Usd::ZERO));
    assert_eq!(answer.charged, Usd::ZERO);
    let image = &answer.files["image"];
    assert_eq!(image.digest, file_digest(&lantern_png()));
    assert!(image.location.is_some());
    assert!(files.get(&image.digest).is_some());
    assert_eq!(counter.cost(), None);
    assert_eq!(engine.store.load_job(LANTERN_KEY).unwrap(), None);
}

#[tokio::test]
async fn the_lantern_node_replays_its_output_under_its_own_name() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path(), Adapters::new(), false);
    seed_lantern(&engine.store);
    let services = Services::planning(engine);
    let produced = run_node(
        &services,
        &lantern_job(),
        &CallCounter::new(),
        &RunFiles::new(),
        Cancel::new(),
    )
    .await
    .unwrap();
    let Val::File(image) = &produced.outputs["image"] else {
        panic!("{:?}", produced.outputs)
    };
    assert_eq!(image.name, "draw/image");
    assert_eq!(image.kind, "image/png");
    assert_eq!(image.digest, file_digest(&lantern_png()));
    assert!(produced.facts.is_empty());
}

#[tokio::test]
async fn a_live_miss_is_sent_stored_recorded_and_then_replayed() {
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeAdapter::plain(vec![Sent::Answered(answered(
        b"new png",
        Some(Usd(20_000)),
    ))]);
    let mut adapters = Adapters::new();
    adapters.register("image.generate", "acme", fake.as_request());
    let engine = engine(dir.path(), adapters, true);
    let log_path = dir.path().join("events.jsonl");
    let events = Arc::new(EventLog::open(&log_path, "inv", "plan").unwrap());
    let ledger = Arc::new(Ledger::new(Some(Usd(1_000_000)), Some(Arc::clone(&events))));
    let services = live_with(Arc::clone(&engine), Arc::clone(&ledger), Some(events));
    let site = site(vec![img_a()], &[("image.generate", 2)]);
    let counter = CallCounter::new();
    let files = RunFiles::new();

    let answer = call(
        &services,
        &site,
        &counter,
        &files,
        "image.generate",
        lantern_request(),
    )
    .await
    .unwrap();
    assert_eq!(answer.key, LANTERN_KEY);
    assert!(!answer.cached);
    assert_eq!(answer.cost, Some(Usd(20_000)));
    assert_eq!(answer.charged, Usd(20_000));
    assert_eq!(answer.data, json!({"revised_prompt": "a lantern"}));
    assert_eq!(answer.files["image"].digest, file_digest(b"new png"));
    assert_eq!(counter.cost(), Some(Usd(20_000)));
    assert_eq!(ledger.charged(), Usd(20_000));
    let record = engine.store.load_call(LANTERN_KEY).unwrap();
    assert_eq!(record.request, lantern_request());
    assert_eq!(record.take, vec![1]);
    assert_eq!(record.cost_usd, Some(Usd(20_000)));
    assert_eq!(record.computed_key(), LANTERN_KEY);
    match &fake.log()[..] {
        [FakeCall::Send(request)] => {
            assert_eq!(request.key, LANTERN_KEY);
            assert_eq!(request.route.id(), "img-a@acme");
            assert_eq!(request.take, vec![1]);
        }
        other => panic!("{other:?}"),
    }

    // The same call again is answered by the record: no send, nothing billed.
    let again = call(
        &services,
        &site,
        &counter,
        &files,
        "image.generate",
        lantern_request(),
    )
    .await
    .unwrap();
    assert!(again.cached);
    assert_eq!(again.cost, Some(Usd::ZERO));
    assert_eq!(fake.log().len(), 1);
    assert_eq!(counter.cost(), Some(Usd(20_000)));

    let events = read_events(&log_path).unwrap();
    let names: Vec<_> = events
        .iter()
        .map(|e| e["event"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(names, ["budget_reserved", "budget_settled", "call", "call"]);
    assert_eq!(events[2]["cached"], json!(false));
    assert_eq!(events[2]["cost_usd"], json!(0.02));
    assert_eq!(events[2]["id"], json!("draw#1"));
    assert_eq!(events[2]["route"], json!("img-a@acme"));
    assert_eq!(events[2]["call"], json!(LANTERN_KEY));
    assert_eq!(events[3]["cached"], json!(true));
    assert_eq!(events[3]["cost_usd"], json!(0));
}

#[tokio::test]
async fn an_unreported_cost_charges_the_hold_and_reports_null() {
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeAdapter::plain(vec![Sent::Answered(answered(b"png", None))]);
    let mut adapters = Adapters::new();
    adapters.register("image.generate", "acme", fake.as_request());
    let services = live(engine(dir.path(), adapters, true), Some(Usd(1_000_000)));
    let counter = CallCounter::new();
    let answer = call(
        &services,
        &site(vec![img_a()], &[("image.generate", 1)]),
        &counter,
        &RunFiles::new(),
        "image.generate",
        lantern_request(),
    )
    .await
    .unwrap();
    assert_eq!(answer.cost, None);
    assert_eq!(answer.charged, Usd(40_000));
    assert_eq!(counter.cost(), Some(Usd(40_000)));
}

#[tokio::test]
async fn a_billed_failure_before_the_answer_is_part_of_the_charge() {
    let dir = tempfile::tempdir().unwrap();
    use grida_fx_protocol::{
        AdapterDiagnostic, DiagnosticDetail, DiagnosticPhase, DiagnosticSource,
    };
    let mut diagnostic = AdapterDiagnostic::new(DiagnosticSource::Provider, DiagnosticPhase::Send);
    diagnostic.http_status = Some(502);
    diagnostic.detail = DiagnosticDetail::Unreadable;
    diagnostic.request_id = Some("req-7".into());
    let fake = FakeAdapter::plain(vec![
        Sent::not_received("provider rejected before admission"),
        Sent::Failed {
            reason: "the provider timed out for a lantern".into(),
            cost: Some(Usd(10_000)),
            retryable: true,
        }
        .with_diagnostic(diagnostic),
        Sent::Answered(answered(b"png", Some(Usd(20_000)))),
    ]);
    let mut adapters = Adapters::new();
    adapters.register("image.generate", "acme", fake.as_request());
    let log_path = dir.path().join("events.jsonl");
    let events = Arc::new(EventLog::open(&log_path, "inv", "plan").unwrap());
    let ledger = Arc::new(Ledger::new(Some(Usd(1_000_000)), Some(events.clone())));
    let services = live_with(engine(dir.path(), adapters, true), ledger, Some(events));
    let counter = CallCounter::new();
    let answer = call(
        &services,
        &site(vec![img_a()], &[("image.generate", 1)]),
        &counter,
        &RunFiles::new(),
        "image.generate",
        lantern_request(),
    )
    .await
    .unwrap();
    assert_eq!(answer.cost, Some(Usd(20_000)));
    assert_eq!(answer.charged, Usd(30_000));
    assert_eq!(counter.cost(), Some(Usd(30_000)));
    let events = read_events(&log_path).unwrap();
    let failures: Vec<_> = events
        .iter()
        .filter(|event| event["event"] == "call_attempt_failed")
        .collect();
    let [resend, retry] = failures.as_slice() else {
        panic!("expected two failed sends, got {failures:?}");
    };
    assert_eq!(resend["attempt"], json!(1));
    assert_eq!(resend["send"], json!(1));
    assert_eq!(resend["outcome"], "not_received");
    assert_eq!(resend["retryable"], true);
    assert!(resend.get("charged_usd").is_none());
    assert_eq!(retry["id"], "draw#1");
    assert_eq!(retry["call"], LANTERN_KEY);
    assert_eq!(retry["attempt"], json!(1));
    assert_eq!(retry["send"], json!(2));
    assert_eq!(retry["outcome"], "failed");
    assert_eq!(retry["charged_usd"], json!(0.01));
    assert_eq!(retry["reason"], "the provider timed out for [redacted]");
    assert_eq!(retry["diagnostic"]["http_status"], json!(502));
    assert_eq!(retry["diagnostic"]["detail"], "unreadable");
    assert_eq!(retry["diagnostic"]["request_id"], "req-7");
    assert_eq!(events.last().unwrap()["event"], "call");
}

#[tokio::test]
async fn refusals_and_failures_of_the_retry_owner_map_to_their_codes() {
    let cases = [
        (
            Sent::Refused {
                reason: "no key for acme".into(),
            },
            ErrorCode::CapabilityRefused,
            "image.generate on img-a@acme was refused: no key for acme",
            Some(Usd::ZERO),
        ),
        (
            Sent::Failed {
                reason: "the picture was empty".into(),
                cost: Some(Usd(5_000)),
                retryable: false,
            },
            ErrorCode::CallFailed,
            "image.generate on img-a@acme failed: the picture was empty",
            Some(Usd(5_000)),
        ),
    ];
    for (sent, code, message, cost) in cases {
        let dir = tempfile::tempdir().unwrap();
        let fake = FakeAdapter::plain(vec![sent]);
        let mut adapters = Adapters::new();
        adapters.register("image.generate", "acme", fake.as_request());
        let services = live(engine(dir.path(), adapters, true), Some(Usd(1_000_000)));
        let counter = CallCounter::new();
        let error = rpc(call(
            &services,
            &site(vec![img_a()], &[("image.generate", 1)]),
            &counter,
            &RunFiles::new(),
            "image.generate",
            lantern_request(),
        )
        .await);
        assert_eq!(error.code, code.code());
        assert_eq!(error.message, message);
        assert_eq!(
            error.data,
            Some(
                json!({"capability": "image.generate", "route": "img-a@acme", "key": LANTERN_KEY})
            )
        );
        assert_eq!(counter.cost(), cost);
        assert!(services.engine.store.load_call(LANTERN_KEY).is_none());
    }
}

#[tokio::test]
async fn a_hold_past_the_ceiling_is_ceiling_exceeded() {
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeAdapter::plain(vec![Sent::Answered(answered(b"png", Some(Usd(20_000))))]);
    let mut adapters = Adapters::new();
    adapters.register("image.generate", "acme", fake.as_request());
    let services = live(engine(dir.path(), adapters, true), Some(Usd(10_000)));
    let error = rpc(call(
        &services,
        &site(vec![img_a()], &[("image.generate", 1)]),
        &CallCounter::new(),
        &RunFiles::new(),
        "image.generate",
        lantern_request(),
    )
    .await);
    assert_eq!(error.code, ErrorCode::CeilingExceeded.code());
    let data = error.data.unwrap();
    assert_eq!(data["needed_usd"], json!(0.04));
    assert_eq!(data["remaining_usd"], json!(0.01));
    assert_eq!(data["key"], json!(LANTERN_KEY));
    assert!(fake.log().is_empty());
}

/// An image route priced per call in tiers by `size` (spec/providers.md §3): one tier,
/// $0.21–0.29, inside the whole range, $0.09–0.70.
fn img_sized() -> Route {
    let mut sized = route("image.generate", "img-s", "acme", 700_000);
    sized.price.low = Usd(90_000);
    sized.price.by = Some("size".into());
    sized.price.tiers = IndexMap::from([("1024x1024".to_string(), (Usd(210_000), Usd(290_000)))]);
    sized
}

/// A route priced per second in tiers by `resolution`, at most 10 seconds: one tier, $0.05–0.10
/// a second, inside the whole range, $0.03–0.30 a second.
fn clip_sized() -> Route {
    let mut sized = route("video.generate", "clip-s", "acme", 300_000);
    sized.price.low = Usd(30_000);
    sized.price.unit = PriceUnit::Second;
    sized.price.max_units = Some(Units::whole(10));
    sized.price.by = Some("resolution".into());
    sized.price.tiers = IndexMap::from([("720p".to_string(), (Usd(50_000), Usd(100_000)))]);
    sized
}

/// A call on `route_` whose answer reports no cost, under a $10 ceiling: the one hold it
/// reserved (`budget_reserved`'s `amount_usd`) and what it was charged.
async fn held_and_charged(route_: Route, request: Value) -> (Value, Usd) {
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeAdapter::plain(vec![Sent::Answered(answered(b"png", None))]);
    let mut adapters = Adapters::new();
    adapters.register(&route_.capability, &route_.provider, fake.as_request());
    let log_path = dir.path().join("events.jsonl");
    let events = Arc::new(EventLog::open(&log_path, "inv", "plan").unwrap());
    let ledger = Arc::new(Ledger::new(
        Some(Usd(10_000_000)),
        Some(Arc::clone(&events)),
    ));
    let services = live_with(
        engine(dir.path(), adapters, true),
        Arc::clone(&ledger),
        Some(events),
    );
    let capability = route_.capability.clone();
    let answer = call(
        &services,
        &site(vec![route_], &[(capability.as_str(), 1)]),
        &CallCounter::new(),
        &RunFiles::new(),
        &capability,
        request,
    )
    .await
    .unwrap();
    assert_eq!(answer.cost, None);
    assert_eq!(ledger.charged(), answer.charged);
    let reserved: Vec<Value> = read_events(&log_path)
        .unwrap()
        .into_iter()
        .filter(|event| event["event"] == "budget_reserved")
        .map(|event| event["amount_usd"].clone())
        .collect();
    let [amount] = &reserved[..] else {
        panic!("one hold, not {reserved:?}")
    };
    (amount.clone(), answer.charged)
}

#[tokio::test]
async fn an_image_hold_is_the_high_of_the_request_s_own_size() {
    let cases = [
        (json!({"prompt": "a lantern", "size": "1024x1024"}), 290_000),
        (json!({"prompt": "a lantern", "size": "auto"}), 700_000),
        (json!({"prompt": "a lantern", "size": "2048x2048"}), 700_000),
        (json!({"prompt": "a lantern"}), 700_000),
    ];
    for (request, micros) in cases {
        let (reserved, charged) = held_and_charged(img_sized(), request.clone()).await;
        assert_eq!(reserved, Usd(micros).to_value(), "{request}");
        assert_eq!(charged, Usd(micros), "{request}");
    }
}

#[tokio::test]
async fn a_per_second_hold_is_the_high_of_the_request_s_own_tier_and_length() {
    let cases = [
        (
            json!({"prompt": "a tide", "duration": 4, "resolution": "720p"}),
            400_000,
        ),
        (
            json!({"prompt": "a tide", "duration": 4, "resolution": "1080p"}),
            1_200_000,
        ),
        (json!({"prompt": "a tide", "duration": 4}), 1_200_000),
        (
            json!({"prompt": "a tide", "duration": 20, "resolution": "720p"}),
            1_000_000,
        ),
        (json!({"prompt": "a tide", "resolution": "720p"}), 1_000_000),
    ];
    for (request, micros) in cases {
        let (reserved, charged) = held_and_charged(clip_sized(), request.clone()).await;
        assert_eq!(reserved, Usd(micros).to_value(), "{request}");
        assert_eq!(charged, Usd(micros), "{request}");
    }
}

#[tokio::test]
async fn a_ceiling_between_two_tiers_refuses_only_the_larger_hold() {
    let ceiling = Some(Usd(500_000));
    let small = json!({"prompt": "a lantern", "size": "1024x1024"});
    let large = json!({"prompt": "a lantern", "size": "auto"});
    for (request, refused) in [(small, false), (large, true)] {
        let dir = tempfile::tempdir().unwrap();
        let fake = FakeAdapter::plain(vec![Sent::Answered(answered(b"png", None))]);
        let mut adapters = Adapters::new();
        adapters.register("image.generate", "acme", fake.as_request());
        let services = live(engine(dir.path(), adapters, true), ceiling);
        let outcome = call(
            &services,
            &site(vec![img_sized()], &[("image.generate", 1)]),
            &CallCounter::new(),
            &RunFiles::new(),
            "image.generate",
            request,
        )
        .await;
        if !refused {
            assert_eq!(outcome.unwrap().charged, Usd(290_000));
            assert_eq!(fake.log().len(), 1);
            continue;
        }
        let error = rpc(outcome);
        assert_eq!(error.code, ErrorCode::CeilingExceeded.code());
        let data = error.data.unwrap();
        assert_eq!(data["needed_usd"], json!(0.7));
        assert_eq!(data["remaining_usd"], json!(0.5));
        assert!(fake.log().is_empty());
    }
}

/// `img-x@acme`, capped at $1.50 a call, read from a table as a project's would be.
fn img_capped() -> Route {
    let table = b"fx: routes/v1\nroutes:\n  \
        - { capability: image.generate, route: img-x@acme, price: { cap_usd: 1.5 } }\n";
    let document = grida_fx_core::yaml::load(table, "routes.yaml").unwrap();
    let table = RouteTable::from_document(&document, "routes.yaml").unwrap();
    table
        .resolve("image.generate", "img-x@acme")
        .unwrap()
        .clone()
}

/// One call on [`img_capped`] under `ceiling`, answered at `cost`: the holds it reserved, and
/// its answer or refusal, and what the ledger charged.
async fn capped_call(
    ceiling: Usd,
    cost: Option<Usd>,
) -> (Vec<Value>, Result<CallAnswer, CallError>, Usd) {
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeAdapter::plain(vec![Sent::Answered(answered(b"png", cost))]);
    let mut adapters = Adapters::new();
    adapters.register("image.generate", "acme", fake.as_request());
    let log_path = dir.path().join("events.jsonl");
    let events = Arc::new(EventLog::open(&log_path, "inv", "plan").unwrap());
    let ledger = Arc::new(Ledger::new(Some(ceiling), Some(Arc::clone(&events))));
    let services = live_with(
        engine(dir.path(), adapters, true),
        Arc::clone(&ledger),
        Some(events),
    );
    let outcome = call(
        &services,
        &site(vec![img_capped()], &[("image.generate", 1)]),
        &CallCounter::new(),
        &RunFiles::new(),
        "image.generate",
        lantern_request(),
    )
    .await;
    let reserved = read_events(&log_path)
        .unwrap()
        .into_iter()
        .filter(|event| event["event"] == "budget_reserved")
        .map(|event| event["amount_usd"].clone())
        .collect();
    (reserved, outcome, ledger.charged())
}

#[tokio::test]
async fn a_capped_call_holds_its_cap_and_is_charged_what_is_reported_else_the_cap() {
    for (reported, charged) in [
        (Some(Usd(300_000)), Usd(300_000)),
        // The cap is what FX holds, not a limit: a cost above it is charged in full.
        (Some(Usd(2_000_000)), Usd(2_000_000)),
        (None, Usd(1_500_000)),
    ] {
        let (reserved, outcome, ledger) = capped_call(Usd(10_000_000), reported).await;
        assert_eq!(reserved, [json!(1.5)], "{reported:?}");
        let answer = outcome.unwrap();
        assert_eq!(answer.cost, reported);
        assert_eq!((answer.charged, ledger), (charged, charged));
    }
    // A ceiling below the cap refuses the call before it is sent.
    let (reserved, outcome, ledger) = capped_call(Usd(1_000_000), Some(Usd(1))).await;
    assert!(reserved.is_empty());
    let error = rpc(outcome);
    assert_eq!(error.code, ErrorCode::CeilingExceeded.code());
    assert_eq!(error.data.unwrap()["needed_usd"], json!(1.5));
    assert_eq!(ledger, Usd::ZERO);
}

fn job_record(state: JobState, handle: Option<Value>) -> JobRecord {
    JobRecord {
        key: LANTERN_KEY.into(),
        capability: "image.generate".into(),
        route: RouteEntry {
            id: "img-a@acme".into(),
            fingerprint: IMG_A_FINGERPRINT.into(),
        },
        request: lantern_request(),
        take: vec![1],
        fresh_id: None,
        state,
        handle,
        charged_usd: None,
        note: None,
        diagnostic: None,
    }
}

#[tokio::test]
async fn hosted_video_duration_rejects_new_calls_and_can_collect_an_old_job() {
    let dir = tempfile::tempdir().unwrap();
    let capability = "video.generate";
    let mut route = route(
        capability,
        "google/gemini-omni-1.2-flash",
        "openrouter",
        20_000,
    );
    route.contract = json!({"adapter":"host#adapter", "adapter_behavior":1});
    let request = json!({"prompt":"A paper kite", "duration":1});
    let fingerprint = route.fingerprint();
    let key = call_key(capability, &fingerprint, &request, &[1]);
    let handle = json!({"id":"clip-a"});
    let job = JobRecord {
        key: key.clone(),
        capability: capability.into(),
        route: RouteEntry {
            id: route.id(),
            fingerprint,
        },
        request: request.clone(),
        ..job_record(JobState::Submitted, Some(handle.clone()))
    };
    let site = site(vec![route], &[(capability, 1)]);
    let mp4 = media::mp4(640, 360, 24, 24);
    let fake = FakeAdapter::long_job(
        Vec::new(),
        vec![Collected::Answered(
            Answer::new(Value::Null, None).with_file("video", "video/mp4", mp4),
        )],
    );
    let mut adapters = Adapters::new();
    adapters.register_exact(capability, &job.route.id, fake.as_job());
    let engine = engine(dir.path(), adapters, true);
    let attempt = |services: Arc<Services>| {
        let site = &site;
        let request = request.clone();
        async move {
            call(
                &services,
                site,
                &CallCounter::new(),
                &RunFiles::new(),
                capability,
                request,
            )
            .await
        }
    };

    let services = live(engine.clone(), Some(Usd(1_000_000)));
    let refusal = rpc(attempt(services.clone()).await);
    assert_eq!(refusal.code, ErrorCode::InvalidParams.code());
    assert_eq!(refusal.data.unwrap()["diagnostic"]["field"], "duration");
    assert_eq!(services.holds.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert!(fake.log().is_empty());

    engine.store.save_job(&job).unwrap();
    let mut recovery = live(engine, Some(Usd::ZERO));
    let options = Arc::get_mut(&mut recovery).unwrap();
    options.recover = true;
    options.recovery_calls = Some([key].into());
    let answer = attempt(recovery).await.unwrap();
    assert_eq!(answer.charged, Usd::ZERO);
    assert!(matches!(fake.log().as_slice(), [FakeCall::Collect(_, h)] if *h == handle));
}

#[tokio::test]
async fn an_uncertain_submit_s_reason_is_kept_for_the_next_run() {
    let reason = "submit for [redacted] may have succeeded (request req-7) at [redacted path]";
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeAdapter::long_job(
        vec![Submitted::Uncertain {
            reason: "submit for a lantern may have succeeded (request req-7) at /private/input"
                .into(),
        }],
        Vec::new(),
    );
    let mut adapters = Adapters::new();
    adapters.register("image.generate", "acme", fake.as_job());
    let engine_ = engine(dir.path(), adapters, true);
    let site = site(vec![img_a()], &[("image.generate", 5)]);
    let files = RunFiles::new();
    let call_once = |services: Arc<Services>| {
        let site = &site;
        let files = &files;
        async move {
            rpc(call(
                &services,
                site,
                &CallCounter::new(),
                files,
                "image.generate",
                lantern_request(),
            )
            .await)
        }
    };
    let message = format!(
        "image.generate on img-a@acme (take 1) was being submitted when a run stopped, and \
         nobody can say whether the provider took it. Check the provider's dashboard, then run \
         grida-fx jobs --forget {LANTERN_KEY} to submit it again"
    );

    // Retain the provider's reason and request ID after removing the input and path.
    let log_path = dir.path().join("events.jsonl");
    let events = Arc::new(EventLog::open(&log_path, "inv", "plan").unwrap());
    let ledger = Arc::new(Ledger::new(Some(Usd(1_000_000)), Some(events.clone())));
    let error = call_once(live_with(Arc::clone(&engine_), ledger, Some(events))).await;
    assert_eq!(error.code, ErrorCode::JobUnsettled.code());
    assert_eq!(error.message, message);
    assert_eq!(error.data.as_ref().unwrap()["reason"], json!(reason));
    let record = engine_.store.load_job(LANTERN_KEY).unwrap().unwrap();
    assert_eq!(record.state, JobState::Submitting);
    assert_eq!(record.handle, None);
    assert_eq!(record.note.as_deref(), Some(reason));
    assert_eq!(fake.log().len(), 1);
    let events = read_events(&log_path).unwrap();
    let event = events.last().unwrap();
    assert_eq!(event["event"], "call_attempt_failed");
    assert_eq!(event["outcome"], "unsettled");
    assert_eq!(event["attempt"], json!(1));
    assert_eq!(event["send"], json!(1));
    assert_eq!(event["reason"], reason);
    assert_eq!(event["charged_usd"], json!(0.04));
    assert_eq!(event["retryable"], false);

    // A later run stops for a person, with the same reason, and submits nothing.
    let error = call_once(live(Arc::clone(&engine_), Some(Usd(1_000_000)))).await;
    assert_eq!(error.code, ErrorCode::JobUnsettled.code());
    assert_eq!(error.message, message);
    let data = error.data.unwrap();
    assert_eq!(data["reason"], json!(reason));
    assert_eq!(data["key"], json!(LANTERN_KEY));
    assert_eq!(fake.log().len(), 1, "never submitted again");

    // A record written before a submit that never returned has no note, and no reason.
    engine_
        .store
        .save_job(&job_record(JobState::Submitting, None))
        .unwrap();
    let error = call_once(live(Arc::clone(&engine_), Some(Usd(1_000_000)))).await;
    assert_eq!(error.code, ErrorCode::JobUnsettled.code());
    assert!(error.data.unwrap().get("reason").is_none());
}

#[tokio::test]
async fn job_records_decide_what_a_call_may_do() {
    // `submitting`: nobody knows whether the provider took it.
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeAdapter::long_job(Vec::new(), Vec::new());
    let mut adapters = Adapters::new();
    adapters.register("image.generate", "acme", fake.as_job());
    let engine_ = engine(dir.path(), adapters, true);
    engine_
        .store
        .save_job(&job_record(JobState::Submitting, None))
        .unwrap();
    let services = live(Arc::clone(&engine_), Some(Usd(1_000_000)));
    let site = site(vec![img_a()], &[("image.generate", 5)]);
    let counter = CallCounter::new();
    let files = RunFiles::new();
    let error = rpc(call(
        &services,
        &site,
        &counter,
        &files,
        "image.generate",
        lantern_request(),
    )
    .await);
    assert_eq!(error.code, ErrorCode::JobUnsettled.code());
    assert_eq!(
        error.message,
        format!(
            "image.generate on img-a@acme (take 1) was being submitted when a run stopped, and \
             nobody can say whether the provider took it. Check the provider's dashboard, then \
             run grida-fx jobs --forget {LANTERN_KEY} to submit it again"
        )
    );
    assert!(fake.log().is_empty());

    // `submitted` with a long-job adapter: collected by its handle, billing nothing new.
    let handle = json!({"request_id": "R1"});
    let fake = FakeAdapter::long_job(
        Vec::new(),
        vec![Collected::Answered(answered(b"video", Some(Usd(300_000))))],
    );
    let mut adapters = Adapters::new();
    adapters.register("image.generate", "acme", fake.as_job());
    let dir = tempfile::tempdir().unwrap();
    let engine_ = engine(dir.path(), adapters, true);
    engine_
        .store
        .save_job(&job_record(JobState::Submitted, Some(handle.clone())))
        .unwrap();
    let ledger = Arc::new(Ledger::new(Some(Usd(1_000_000)), None));
    let services = live_with(Arc::clone(&engine_), Arc::clone(&ledger), None);
    let counter = CallCounter::new();
    let answer = call(
        &services,
        &site,
        &counter,
        &files,
        "image.generate",
        lantern_request(),
    )
    .await
    .unwrap();
    assert!(!answer.cached);
    assert_eq!(answer.cost, Some(Usd::ZERO));
    assert_eq!(answer.charged, Usd::ZERO);
    assert_eq!(counter.cost(), Some(Usd::ZERO));
    assert_eq!(ledger.charged(), Usd::ZERO);
    assert!(matches!(&fake.log()[..], [FakeCall::Collect(_, h)] if *h == handle));
    assert_eq!(engine_.store.load_job(LANTERN_KEY).unwrap(), None);
    assert!(engine_.store.load_call(LANTERN_KEY).is_some());

    // `submitted` meeting a plain adapter cannot be collected.
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeAdapter::plain(Vec::new());
    let mut adapters = Adapters::new();
    adapters.register("image.generate", "acme", fake.as_request());
    let engine_ = engine(dir.path(), adapters, true);
    engine_
        .store
        .save_job(&job_record(JobState::Submitted, Some(handle)))
        .unwrap();
    let services = live(engine_, Some(Usd(1_000_000)));
    let error = rpc(call(
        &services,
        &site,
        &CallCounter::new(),
        &files,
        "image.generate",
        lantern_request(),
    )
    .await);
    assert_eq!(error.code, ErrorCode::JobUnsettled.code());
    assert!(fake.log().is_empty());

    // `settled`: submitted anew.
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeAdapter::long_job(
        vec![Submitted::Accepted {
            handle: json!({"request_id": "R2"}),
        }],
        vec![Collected::Answered(answered(b"again", Some(Usd(30_000))))],
    );
    let mut adapters = Adapters::new();
    adapters.register("image.generate", "acme", fake.as_job());
    let engine_ = engine(dir.path(), adapters, true);
    engine_
        .store
        .save_job(&job_record(JobState::Settled, None))
        .unwrap();
    let services = live(Arc::clone(&engine_), Some(Usd(1_000_000)));
    let answer = call(
        &services,
        &site,
        &CallCounter::new(),
        &files,
        "image.generate",
        lantern_request(),
    )
    .await
    .unwrap();
    assert_eq!(answer.cost, Some(Usd(30_000)));
    assert!(matches!(
        &fake.log()[..],
        [FakeCall::Submit(_), FakeCall::Collect(..)]
    ));
    assert_eq!(engine_.store.load_job(LANTERN_KEY).unwrap(), None);
}

#[tokio::test]
async fn an_unreadable_job_record_stops_the_run() {
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeAdapter::plain(Vec::new());
    let mut adapters = Adapters::new();
    adapters.register("image.generate", "acme", fake.as_request());
    let engine = engine(dir.path(), adapters, true);
    let jobs = dir.path().join(".fx/cache/jobs");
    std::fs::create_dir_all(&jobs).unwrap();
    std::fs::write(jobs.join(format!("{LANTERN_KEY}.json")), b"{not json").unwrap();
    let services = live(engine, Some(Usd(1_000_000)));
    let result = call(
        &services,
        &site(vec![img_a()], &[("image.generate", 1)]),
        &CallCounter::new(),
        &RunFiles::new(),
        "image.generate",
        lantern_request(),
    )
    .await;
    match result {
        Err(CallError::Fault(message)) => {
            assert!(
                message.starts_with(&format!(
                    "the job record jobs/{LANTERN_KEY}.json is unreadable"
                )),
                "{message}"
            );
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_completed_job_rejected_by_the_engine_is_collected_without_a_second_charge() {
    let dir = tempfile::tempdir().unwrap();
    let handle = json!({"request_id": "R1"});
    let good = json!({"text": "ready", "tool_calls": []});
    let price = Usd(500_000);
    let fake = FakeAdapter::long_job(
        vec![Submitted::Accepted {
            handle: handle.clone(),
        }],
        vec![
            Collected::Answered(Answer::new(json!({"text": 42}), Some(price))),
            Collected::Answered(Answer::new(good.clone(), Some(price))),
        ],
    );
    let mut adapters = Adapters::new();
    adapters.register("agent.turn", "acme", fake.as_job());
    let engine = engine(dir.path(), adapters, true);
    let site = site(
        vec![route("agent.turn", "llm-a", "acme", price.0)],
        &[("agent.turn", 1)],
    );
    let files = RunFiles::new();
    let first = live(Arc::clone(&engine), Some(price));
    let error = rpc(call(
        &first,
        &site,
        &CallCounter::new(),
        &files,
        "agent.turn",
        json!({}),
    )
    .await);
    assert_eq!(error.code, ErrorCode::CallFailed.code());
    let data = error.data.unwrap();
    assert_eq!(
        data["recovery"],
        json!({"status": "available", "original_charged_usd": 0.5})
    );
    assert_eq!(first.ledger.as_ref().unwrap().charged(), price);
    let key = data["key"].as_str().unwrap();
    let job = engine.store.load_job(key).unwrap().unwrap();
    assert_eq!(job.state, JobState::Recoverable);
    assert_eq!(job.handle, Some(handle.clone()));
    assert_eq!(job.charged_usd, Some(price));

    let log_path = dir.path().join("recovery.jsonl");
    let log = Arc::new(EventLog::open(&log_path, "second", "plan").unwrap());
    let ledger = Arc::new(Ledger::new(Some(Usd::ZERO), Some(Arc::clone(&log))));
    let resumed = live_with(Arc::clone(&engine), Arc::clone(&ledger), Some(log));
    let answer = call(
        &resumed,
        &site,
        &CallCounter::new(),
        &files,
        "agent.turn",
        json!({}),
    )
    .await
    .unwrap();
    assert_eq!(answer.data, good);
    assert_eq!(answer.cost, Some(Usd::ZERO));
    assert_eq!(ledger.charged(), Usd::ZERO);
    assert_eq!(engine.store.load_job(key).unwrap(), None);
    assert!(
        matches!(&fake.log()[..], [FakeCall::Submit(_), FakeCall::Collect(_, collected), FakeCall::Collect(_, recovered)] if *collected == handle && *recovered == handle)
    );
    let events = read_events(&log_path).unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["event"], "call_recovery");
    assert_eq!(events[0]["status"], "recovered");
    assert_eq!(events[0]["original_charged_usd"], json!(0.5));
    assert_eq!(events[1]["event"], "call");
    assert_eq!(events[1]["cost_usd"], json!(0));
}

#[tokio::test]
async fn concurrent_invocations_share_one_long_job_submission() {
    struct GatedSubmit {
        fake: FakeAdapter,
        entered: Arc<tokio::sync::Notify>,
        release: Arc<tokio::sync::Notify>,
    }

    impl LongJob for GatedSubmit {
        fn submit<'a>(&'a self, call: &'a CallRequest) -> BoxFuture<'a, Submitted> {
            Box::pin(async move {
                self.entered.notify_one();
                self.release.notified().await;
                self.fake.submit(call).await
            })
        }

        fn collect<'a>(
            &'a self,
            call: &'a CallRequest,
            handle: &'a Value,
        ) -> BoxFuture<'a, Collected> {
            self.fake.collect(call, handle)
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let fake = FakeAdapter::long_job(
        vec![Submitted::Accepted {
            handle: json!({"request_id": "R1"}),
        }],
        vec![Collected::Answered(answered(b"image", Some(Usd(20_000))))],
    );
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let mut adapters = Adapters::new();
    adapters.register(
        "image.generate",
        "acme",
        Adapter::Job(Arc::new(GatedSubmit {
            fake: fake.clone(),
            entered: Arc::clone(&entered),
            release: Arc::clone(&release),
        })),
    );
    let engine = engine(dir.path(), adapters, true);
    let site = site(vec![img_a()], &[("image.generate", 1)]);
    let files = RunFiles::new();
    let first = live(Arc::clone(&engine), Some(Usd(100_000)));
    let second = live(Arc::clone(&engine), Some(Usd(100_000)));
    let call_once = |services: Arc<Services>| {
        let site = &site;
        let files = &files;
        async move {
            call(
                &services,
                site,
                &CallCounter::new(),
                files,
                "image.generate",
                lantern_request(),
            )
            .await
        }
    };
    let first_answer = call_once(Arc::clone(&first));
    let second_answer = call_once(Arc::clone(&second));
    tokio::pin!(first_answer, second_answer);
    tokio::select! {
        () = entered.notified() => {}
        result = &mut first_answer => panic!("initial submit returned early: {result:?}"),
    }
    tokio::select! {
        () = tokio::time::sleep(std::time::Duration::from_millis(20)) => {}
        result = &mut second_answer => panic!("other invocation did not wait for the job: {result:?}"),
    }
    release.notify_one();
    let (first_answer, second_answer) = tokio::join!(first_answer, second_answer);
    assert!(!first_answer.unwrap().cached);
    assert!(second_answer.unwrap().cached);
    assert!(matches!(
        &fake.log()[..],
        [FakeCall::Submit(_), FakeCall::Collect(..)]
    ));
    assert_eq!(first.ledger.as_ref().unwrap().charged(), Usd(20_000));
    assert_eq!(second.ledger.as_ref().unwrap().charged(), Usd::ZERO);
}

#[tokio::test]
async fn scoped_recovery_collects_only_jobs_recorded_by_the_original_run() {
    let dir = tempfile::tempdir().unwrap();
    let handle = json!({"request_id": "R1"});
    let fake = FakeAdapter::long_job(
        Vec::new(),
        vec![Collected::Answered(answered(b"picture", Some(Usd(20_000))))],
    );
    let mut adapters = Adapters::new();
    adapters.register("image.generate", "acme", fake.as_job());
    let engine = engine(dir.path(), adapters, true);
    let job = job_record(JobState::Submitted, Some(handle.clone()));
    engine.store.save_job(&job).unwrap();
    let site = site(vec![img_a()], &[("image.generate", 1)]);
    let files = RunFiles::new();
    let recover = |keys| {
        let mut services = live(Arc::clone(&engine), Some(Usd::ZERO));
        let options = Arc::get_mut(&mut services).unwrap();
        options.recover = true;
        options.recovery_calls = Some(keys);
        let site = &site;
        let files = &files;
        async move {
            call(
                &services,
                site,
                &CallCounter::new(),
                files,
                "image.generate",
                lantern_request(),
            )
            .await
        }
    };

    let error = rpc(recover(Default::default()).await);
    assert_eq!(error.code, ErrorCode::NotLive.code());
    assert!(fake.log().is_empty());
    assert_eq!(engine.store.load_job(LANTERN_KEY).unwrap(), Some(job));

    let collected = recover([LANTERN_KEY.to_owned()].into()).await.unwrap();
    assert!(!collected.cached);
    assert!(matches!(&fake.log()[..], [FakeCall::Collect(_, h)] if *h == handle));

    let cached = recover(Default::default()).await.unwrap();
    assert!(cached.cached);
    assert_eq!(fake.log().len(), 1);
}

#[tokio::test]
async fn legacy_and_unavailable_jobs_block_paid_submission() {
    let dir = tempfile::tempdir().unwrap();
    let handle = json!({"request_id": "R1"});
    let fake = FakeAdapter::long_job(
        Vec::new(),
        vec![Collected::Ended {
            reason: "the provider no longer serves this task".into(),
            cost: None,
        }],
    );
    let mut adapters = Adapters::new();
    adapters.register("image.generate", "acme", fake.as_job());
    let engine = engine(dir.path(), adapters, true);
    engine
        .store
        .save_job(&job_record(JobState::Settled, Some(handle.clone())))
        .unwrap();
    let site = site(vec![img_a()], &[("image.generate", 1)]);
    let files = RunFiles::new();
    let call_once = |services: Arc<Services>| {
        let site = &site;
        let files = &files;
        async move {
            rpc(call(
                &services,
                site,
                &CallCounter::new(),
                files,
                "image.generate",
                lantern_request(),
            )
            .await)
        }
    };
    let cap = Some(Usd(1_000_000));
    let mut normal = live(Arc::clone(&engine), cap);
    Arc::get_mut(&mut normal)
        .unwrap()
        .prior_call_charges
        .insert(
            LANTERN_KEY.to_string(),
            [("different-task".into(), Usd(900_000))].into(),
        );
    let error = call_once(normal).await;
    assert_eq!(error.data.unwrap()["recovery"], json!({"status": "legacy"}));
    assert!(fake.log().is_empty());

    let mut explicit = live(Arc::clone(&engine), Some(Usd::ZERO));
    let options = Arc::get_mut(&mut explicit).unwrap();
    options.recover = true;
    options.prior_call_charges.insert(
        LANTERN_KEY.to_string(),
        [("R1".into(), Usd(500_000))].into(),
    );
    let error = call_once(explicit).await;
    assert_eq!(
        error.data.unwrap()["recovery"],
        json!({"status": "unavailable", "original_charged_usd": 0.5})
    );
    assert!(matches!(&fake.log()[..], [FakeCall::Collect(_, collected)] if *collected == handle));

    let error = call_once(live(Arc::clone(&engine), cap)).await;
    assert_eq!(error.data.unwrap()["recovery"]["status"], "unavailable");
    assert!(error.message.contains("Forget the retained job"));
    let retained = engine.store.load_job(LANTERN_KEY).unwrap().unwrap();
    assert_eq!(retained.state, JobState::Unavailable);
    assert_eq!(retained.handle, Some(handle));
    assert_eq!(retained.charged_usd, Some(Usd(500_000)));
    assert_eq!(fake.log().len(), 1);
}

#[tokio::test]
async fn a_judge_built_in_reports_its_verdict_and_facts() {
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeAdapter::plain(vec![Sent::Answered(Answer {
        files: IndexMap::new(),
        data: json!({"verdict": "accept", "facts": {"score": 0.9, "cost_usd": 3}, "json": {"ok": true}}),
        cost: Some(Usd(2_000)),
        usage: None,
    })]);
    let mut adapters = Adapters::new();
    adapters.register("structured.review", "acme", fake.as_request());
    let services = live(engine(dir.path(), adapters, true), Some(Usd(1_000_000)));
    let mut subject = file(b"{}", "json", "subject.json");
    subject.content = Some(FileContent::Json(json!({})));
    let location = dir.path().join("subject.json");
    std::fs::write(&location, b"{}").unwrap();
    subject.location = Some(location);
    let job = builtin_job(
        "structured.review",
        vec![("subject", Val::File(Box::new(subject)))],
        vec![route("structured.review", "llm-a", "acme", 4_000)],
    );
    let produced = run_node(
        &services,
        &job,
        &CallCounter::new(),
        &RunFiles::new(),
        Cancel::new(),
    )
    .await
    .unwrap();
    assert!(produced.outputs.is_empty());
    assert_eq!(
        produced.facts.into_iter().collect::<Vec<_>>(),
        vec![
            ("verdict".to_string(), json!("accept")),
            ("score".to_string(), json!(0.9)),
        ]
    );
}

#[tokio::test]
async fn a_file_put_answers_the_stored_files_ref() {
    let run = planning_run();
    std::fs::write(run.work.join("out.txt"), b"hello\n").unwrap();
    let reference = ask(
        &run.handler,
        "file.put",
        json!({"run_id": "inv-1", "work_path": "out.txt"}),
    )
    .await
    .unwrap();
    assert_eq!(reference["digest"], json!(file_digest(b"hello\n")));
    assert_eq!(reference["kind"], json!("text/plain"));
    assert_eq!(reference["name"], json!("out.txt"));
    assert!(run.files.get(&file_digest(b"hello\n")).is_some());
    let reference = ask(
        &run.handler,
        "file.put",
        json!({"run_id": "inv-1", "json": {"b": 1, "a": [true]}}),
    )
    .await
    .unwrap();
    let written = "{\n \"a\": [\n  true\n ],\n \"b\": 1\n}";
    assert_eq!(reference["digest"], json!(file_digest(written.as_bytes())));
    assert_eq!(reference["kind"], json!("json"));
    let reference = ask(
        &run.handler,
        "file.put",
        json!({"run_id": "inv-1", "base64": "AAE=", "kind": "image/png", "name": "pic.png"}),
    )
    .await
    .unwrap();
    assert_eq!(reference["digest"], json!(file_digest(&[0, 1])));
    assert_eq!(reference["kind"], json!("image/png"));
    assert_eq!(reference["name"], json!("pic.png"));
}

#[tokio::test]
async fn only_the_engines_own_faults_stop_the_run() {
    let run = planning_run();
    // A resource that cannot be read fails the request; the run goes on.
    let resource = run.handler.job.resources["prompts/a.md"].clone();
    std::fs::remove_file(&resource).unwrap();
    let error = ask(
        &run.handler,
        "prompt.render",
        json!({"run_id": "inv-1", "path": "prompts/a.md", "variables": {}}),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::Internal.code());
    assert_eq!(error.message, "cannot read prompts/a.md: no such file");
    assert_eq!(run.handler.fault(), None);
    // A store that cannot be written is the engine's fault: the first one is kept.
    let store = run.work.parent().unwrap().parent().unwrap().to_path_buf();
    std::fs::write(store.join("files"), b"in the way").unwrap();
    for _ in 0..2 {
        let error = ask(
            &run.handler,
            "file.put",
            json!({"run_id": "inv-1", "base64": "AAE="}),
        )
        .await
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::Internal.code());
    }
    let fault = run.handler.fault().unwrap();
    let digest = file_digest(&[0, 1]);
    assert!(
        fault.starts_with(&format!("the store's files/{}/{digest}: ", &digest[..2])),
        "{fault}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_work_file_the_engine_cannot_read_is_the_bodys_not_the_stores() {
    use std::os::unix::fs::PermissionsExt;
    let run = planning_run();
    let secret = run.work.join("secret.txt");
    std::fs::write(&secret, b"hidden").unwrap();
    std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&secret).is_ok() {
        eprintln!("skipped: this user reads files whatever their mode");
        return;
    }
    let error = ask(
        &run.handler,
        "file.put",
        json!({"run_id": "inv-1", "work_path": "secret.txt"}),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidParams.code());
    assert_eq!(error.message, "cannot read secret.txt: permission denied");
    // The request failed; the run has no fault, so it goes on.
    assert_eq!(run.handler.fault(), None);
    std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o644)).unwrap();
}

#[tokio::test]
async fn facts_and_marks_the_record_cannot_hold_are_refused() {
    let run = planning_run();
    let h = &run.handler;
    let nested = |depth: usize| {
        let mut value = json!(1);
        for _ in 0..depth {
            value = json!([value]);
        }
        value
    };
    let depth = grida_fx_runtime::events::VALUE_DEPTH;
    assert_eq!(
        ask(
            h,
            "fact",
            json!({"run_id": "inv-1", "name": "deep", "value": nested(depth)})
        )
        .await,
        Ok(json!({}))
    );
    let error = ask(
        h,
        "fact",
        json!({"run_id": "inv-1", "name": "deeper", "value": nested(depth + 1)}),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidParams.code());
    assert_eq!(
        error.message,
        format!(
            "fact deeper is nested deeper than {depth} levels, which the run's record cannot hold"
        )
    );
    let error = ask(
        h,
        "annotate",
        json!({"run_id": "inv-1", "mark": {"label": "x", "extra": nested(depth)}}),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidParams.code());
    assert_eq!(
        error.message,
        format!("mark is nested deeper than {depth} levels, which the run's record cannot hold")
    );
    assert_eq!(h.facts().keys().collect::<Vec<_>>(), ["deep"]);
    assert!(h.marks().is_empty());
    // Params FX cannot read are told as a sentence.
    let error = ask(h, "fact", json!({"run_id": "inv-1", "name": "n"}))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidParams.code());
    assert_eq!(error.message, "fact: it has no value");
}

#[tokio::test]
async fn a_capability_hit_answers_the_host_with_file_refs() {
    let run = run_for(lantern_job(), |engine| {
        seed_lantern(&engine.store);
        Arc::new(Services::planning(engine))
    });
    let result = ask(
        &run.handler,
        "capability",
        json!({"run_id": "inv-1", "capability": "image.generate", "request": lantern_request()}),
    )
    .await
    .unwrap();
    assert_eq!(result["key"], json!(LANTERN_KEY));
    assert_eq!(result["cached"], json!(true));
    assert_eq!(result["cost_usd"], json!(0.0));
    assert_eq!(result["data"], Value::Null);
    let image = &result["files"]["image"];
    assert_eq!(image["digest"], json!(file_digest(&lantern_png())));
    assert_eq!(image["kind"], json!("image/png"));
    assert_eq!(image["facts"]["width"], json!(1));
    assert!(Path::new(image["path"].as_str().unwrap()).is_absolute());
    assert!(run.files.get(&file_digest(&lantern_png())).is_some());
    assert_eq!(run.handler.counter.cost(), None);
}

// ---------------------------------------------------------------------------------------------
// Stand-in answers (spec/protocol.md §6.1 "Stand-in answers"), with an answerer in the test.

/// How the fake answerer answers one call.
type Answering = dyn Fn(&StandInAnswerParams) -> Result<Reply, AnswererError> + Send + Sync;

/// An answerer in the test: it keeps what it was asked, may wait for a permit before it answers,
/// and may wait for the call's cancellation instead of answering the first time it is asked.
struct FakeAnswerer {
    answering: Box<Answering>,
    asked: std::sync::Mutex<Vec<StandInAnswerParams>>,
    gate: Option<Arc<tokio::sync::Semaphore>>,
    hang_first: bool,
}

impl FakeAnswerer {
    fn new(
        answering: impl Fn(&StandInAnswerParams) -> Result<Reply, AnswererError> + Send + Sync + 'static,
    ) -> FakeAnswerer {
        FakeAnswerer {
            answering: Box::new(answering),
            asked: std::sync::Mutex::new(Vec::new()),
            gate: None,
            hang_first: false,
        }
    }

    fn asked(&self) -> Vec<StandInAnswerParams> {
        self.asked.lock().unwrap().clone()
    }
}

impl Answerer for FakeAnswerer {
    fn answer<'a>(
        &'a self,
        params: StandInAnswerParams,
        cancel: &'a Cancel,
    ) -> grida_fx_providers::BoxFuture<'a, Result<Reply, AnswererError>> {
        Box::pin(async move {
            let first = {
                let mut asked = self.asked.lock().unwrap();
                asked.push(params.clone());
                asked.len() == 1
            };
            if self.hang_first && first {
                cancel.cancelled().await;
                return Err(AnswererError::Cancelled);
            }
            if let Some(gate) = &self.gate {
                gate.acquire().await.unwrap().forget();
            }
            (self.answering)(&params)
        })
    }

    fn shutdown(&self) -> grida_fx_providers::BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

/// A stand-in run's engine over the stand-in store in `root`, with no adapters.
fn stand_in_engine(root: &Path, answerer: Arc<dyn Answerer>) -> Arc<Engine> {
    Arc::new(
        Engine::new(
            tokio::runtime::Handle::current(),
            HostSpec::python(
                PathBuf::from("python3"),
                "python3",
                root.to_path_buf(),
                Vec::new(),
            )
            .unchecked(),
            &root.join(".fx/cache/stand-in"),
            1,
            Adapters::new(),
            false,
        )
        .with_stand_in(Arc::new(StandIn::new(answerer))),
    )
}

/// A stand-in run's services: a run (a ledger, no ceiling) with an event log at `log`.
fn stand_in_services(engine: Arc<Engine>, log: &Path) -> (Arc<Services>, Arc<Ledger>) {
    let events = Arc::new(EventLog::open(log, "inv", "plan").unwrap());
    let ledger = Arc::new(Ledger::new(None, Some(Arc::clone(&events))));
    (live_with(engine, Arc::clone(&ledger), Some(events)), ledger)
}

fn kite_request() -> Value {
    json!({"prompt": "a kite", "size": "64x64", "background": "opaque"})
}

fn picture(bytes: Vec<u8>, kind: Option<&str>) -> Reply {
    Reply::Answer {
        files: IndexMap::from([(
            "image".to_string(),
            StandInFile {
                kind: kind.map(str::to_string),
                bytes,
            },
        )]),
        data: Value::Null,
    }
}

fn opaque_kite() -> Vec<u8> {
    media::png(64, 64, None)
}

fn site_of(instance: &str, routes: Vec<Route>, calls: &[(&str, u32)]) -> CallSite {
    CallSite {
        instance_id: instance.into(),
        ..site(routes, calls)
    }
}

/// Lets spawned tasks run until `done` holds.
async fn until(done: impl Fn() -> bool) {
    for _ in 0..10_000 {
        if done() {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!("waited too long");
}

#[tokio::test]
async fn a_stand_in_is_asked_once_per_key_and_its_answer_is_recorded_at_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let answerer = Arc::new(FakeAnswerer {
        gate: Some(Arc::clone(&gate)),
        ..FakeAnswerer::new(|_| Ok(picture(opaque_kite(), None)))
    });
    let engine = stand_in_engine(dir.path(), answerer.clone());
    let log = dir.path().join("events.jsonl");
    let (services, ledger) = stand_in_services(Arc::clone(&engine), &log);

    // Three instances make the same call at once: one leads, two follow.
    let mut calls = Vec::new();
    for instance in ["draw#1", "draw#2", "draw#3"] {
        let services = Arc::clone(&services);
        let site = site_of(instance, vec![img_a()], &[("image.generate", 1)]);
        calls.push(tokio::spawn(async move {
            let counter = CallCounter::new();
            let answer = call(
                &services,
                &site,
                &counter,
                &RunFiles::new(),
                "image.generate",
                kite_request(),
            )
            .await;
            (answer, counter.cost())
        }));
    }
    until(|| answerer.asked().len() == 1 && services.calls_running() == 3).await;
    gate.add_permits(1);
    let mut answers = Vec::new();
    for task in calls {
        answers.push(task.await.unwrap());
    }
    assert_eq!(answerer.asked().len(), 1);
    let led: Vec<_> = answers
        .iter()
        .filter(|(answer, _)| !answer.as_ref().unwrap().cached)
        .collect();
    assert_eq!(led.len(), 1);
    let (answer, cost) = led[0];
    let answer = answer.as_ref().unwrap();
    assert_eq!(answer.cost, Some(Usd::ZERO));
    assert_eq!(answer.charged, Usd::ZERO);
    assert_eq!(
        *cost,
        Some(Usd::ZERO),
        "a stand-in's answer counts as paid at 0"
    );
    assert_eq!(answer.files["image"].kind, "image/png");
    assert_eq!(answer.files["image"].digest, file_digest(&opaque_kite()));

    // What the stand-in was asked.
    let asked = &answerer.asked()[0];
    assert_eq!(asked.capability, "image.generate");
    assert_eq!(asked.route.id, "img-a@acme");
    assert_eq!(asked.route.fingerprint, IMG_A_FINGERPRINT);
    assert_eq!(
        Value::Object(asked.request.clone().into_iter().collect()),
        kite_request()
    );
    assert_eq!(asked.take, vec![1]);
    assert_eq!(asked.key, answer.key);
    assert_eq!(asked.instance.path, "draw");
    assert_eq!(asked.instance.step, "draw");
    assert!(asked.files.is_empty());

    // Recorded in the stand-in store at nothing; the next call is a hit and asks nothing.
    let record = engine.store.load_call(&answer.key).unwrap();
    assert_eq!(record.cost_usd, Some(Usd::ZERO));
    assert_eq!(record.files["image"].kind, "image/png");
    let again = call(
        &services,
        &site(vec![img_a()], &[("image.generate", 1)]),
        &CallCounter::new(),
        &RunFiles::new(),
        "image.generate",
        kite_request(),
    )
    .await
    .unwrap();
    assert!(again.cached);
    assert_eq!(answerer.asked().len(), 1);

    // No holds, no ledger lines, no job records.
    assert_eq!(ledger.charged(), Usd::ZERO);
    assert!(!dir.path().join(".fx/cache/stand-in/jobs").exists());
    assert!(!dir.path().join(".fx/cache/calls").exists());
    let events = read_events(&log).unwrap();
    let names: Vec<_> = events
        .iter()
        .map(|e| e["event"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["call"; 4]);
    let answered: Vec<_> = events
        .iter()
        .filter(|e| e.get("stand_in").is_some())
        .collect();
    assert_eq!(answered.len(), 1);
    assert_eq!(answered[0]["stand_in"], json!(true));
    assert_eq!(answered[0]["cached"], json!(false));
    assert_eq!(answered[0]["cost_usd"], json!(0));
    assert!(
        events
            .iter()
            .filter(|e| e.get("stand_in").is_none())
            .all(|e| e["cached"] == json!(true))
    );
}

#[tokio::test]
async fn a_declined_call_is_not_live_and_asked_again() {
    let dir = tempfile::tempdir().unwrap();
    let answerer = Arc::new(FakeAnswerer::new(|_| Ok(Reply::Decline)));
    let engine = stand_in_engine(dir.path(), answerer.clone());
    let (services, _) = stand_in_services(engine, &dir.path().join("events.jsonl"));
    let site = site(vec![img_a()], &[("image.generate", 2)]);
    for asked in 1..=2 {
        let error = rpc(call(
            &services,
            &site,
            &CallCounter::new(),
            &RunFiles::new(),
            "image.generate",
            kite_request(),
        )
        .await);
        assert_eq!(error.kind(), Some(ErrorCode::NotLive));
        assert_eq!(
            error.message,
            "image.generate on img-a@acme is a paid call the stand-in declined"
        );
        assert_eq!(answerer.asked().len(), asked);
    }
}

#[tokio::test]
async fn a_refused_or_failed_call_ends_its_key_and_records_nothing() {
    for (said, code, message) in [
        (
            AnswererError::Refused("no kites today".into()),
            ErrorCode::CapabilityRefused,
            "image.generate on img-a@acme was refused: no kites today",
        ),
        (
            AnswererError::Failed("the kite tore".into()),
            ErrorCode::CallFailed,
            "image.generate on img-a@acme failed: the kite tore",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let said = said.clone();
        let answerer = Arc::new(FakeAnswerer::new(move |_| Err(said.clone())));
        let engine = stand_in_engine(dir.path(), answerer.clone());
        let (services, _) = stand_in_services(Arc::clone(&engine), &dir.path().join("e.jsonl"));
        let site = site(vec![img_a()], &[("image.generate", 2)]);
        for _ in 0..2 {
            let error = rpc(call(
                &services,
                &site,
                &CallCounter::new(),
                &RunFiles::new(),
                "image.generate",
                kite_request(),
            )
            .await);
            assert_eq!(error.kind(), Some(code));
            assert_eq!(error.message, message);
        }
        // The key ended for the invocation: asked once, and nothing recorded.
        assert_eq!(answerer.asked().len(), 1);
        let key = answerer.asked()[0].key.clone();
        assert!(engine.store.load_call(&key).is_none());
        // A new invocation asks again.
        let (next, _) = stand_in_services(engine, &dir.path().join("f.jsonl"));
        let _ = call(
            &next,
            &site,
            &CallCounter::new(),
            &RunFiles::new(),
            "image.generate",
            kite_request(),
        )
        .await;
        assert_eq!(answerer.asked().len(), 2);
    }
}

/// One stand-in call of `capability` on `route` with `request`, answered by `reply`: the
/// outcome and how often the stand-in was asked.
async fn answered_once(
    capability: &str,
    route_: Route,
    request: Value,
    reply: Reply,
) -> (
    Result<grida_fx_runtime::calls::CallAnswer, CallError>,
    usize,
) {
    let dir = tempfile::tempdir().unwrap();
    let answerer = Arc::new(FakeAnswerer::new(move |_| Ok(reply.clone())));
    let engine = stand_in_engine(dir.path(), answerer.clone());
    let (services, _) = stand_in_services(engine, &dir.path().join("events.jsonl"));
    let site = site(vec![route_], &[(capability, 1)]);
    let outcome = call(
        &services,
        &site,
        &CallCounter::new(),
        &RunFiles::new(),
        capability,
        request,
    )
    .await;
    let asked = answerer.asked().len();
    (outcome, asked)
}

#[tokio::test]
async fn a_stand_ins_answer_meets_every_check_in_order() {
    let failed = |outcome: Result<grida_fx_runtime::calls::CallAnswer, CallError>| {
        let error = rpc(outcome);
        assert_eq!(
            error.kind(),
            Some(ErrorCode::CallFailed),
            "{}",
            error.message
        );
        error.message
    };

    // 1. A request its capability refuses is refused before the stand-in is asked.
    let (outcome, asked) = answered_once(
        "image.generate",
        img_a(),
        json!({"size": "64x64"}),
        picture(opaque_kite(), None),
    )
    .await;
    let error = rpc(outcome);
    assert_eq!(error.kind(), Some(ErrorCode::CapabilityRefused));
    assert_eq!(
        error.message,
        "image.generate on img-a@acme was refused: image.generate needs prompt"
    );
    assert_eq!(asked, 0);

    // 3.1 The shape: a file of another kind, and a file the capability does not name.
    let (outcome, asked) = answered_once(
        "image.generate",
        img_a(),
        kite_request(),
        picture(b"a kite".to_vec(), Some("text/plain")),
    )
    .await;
    assert_eq!(asked, 1);
    assert_eq!(
        failed(outcome),
        "image.generate on img-a@acme failed: image is text/plain, not image/png"
    );
    let Reply::Answer { mut files, data } = picture(opaque_kite(), None) else {
        unreachable!()
    };
    files.insert(
        "extra".into(),
        StandInFile {
            kind: None,
            bytes: b"x".to_vec(),
        },
    );
    let (outcome, _) = answered_once(
        "image.generate",
        img_a(),
        kite_request(),
        Reply::Answer { files, data },
    )
    .await;
    assert_eq!(
        failed(outcome),
        "image.generate on img-a@acme failed: image.generate returns no file named extra"
    );

    // 3.2 The route's check: a route no adapter serves gets the capability's every-route check,
    // a route FX's adapter serves gets that adapter's.
    let (outcome, _) = answered_once(
        "image.generate",
        img_a(),
        kite_request(),
        picture(media::png(32, 32, None), None),
    )
    .await;
    assert_eq!(
        failed(outcome),
        "image.generate on img-a@acme failed: the image is 32x32, not 64x64"
    );
    let sized = json!({"prompt": "a kite", "size": "big"});
    let (outcome, _) = answered_once(
        "image.generate",
        img_a(),
        sized.clone(),
        picture(opaque_kite(), None),
    )
    .await;
    assert_eq!(
        failed(outcome),
        "image.generate on img-a@acme failed: size must be auto or WIDTHxHEIGHT"
    );
    let openai = route("image.generate", "gpt-image-2.5-sunburst", "openai", 40_000);
    let (outcome, _) = answered_once(
        "image.generate",
        openai,
        sized,
        picture(opaque_kite(), None),
    )
    .await;
    assert_eq!(
        failed(outcome),
        "image.generate on gpt-image-2.5-sunburst@openai failed: OpenAI image size must be auto \
         or WIDTHxHEIGHT"
    );

    // 3.3 The round trip of the data through the record's canonical JSON.
    let mut deep = json!(1);
    for _ in 0..600 {
        deep = json!([deep]);
    }
    let thing = route("acme.thing", "thing-a", "acme", 0);
    let (outcome, _) = answered_once(
        "acme.thing",
        thing.clone(),
        json!({"x": 1}),
        Reply::Answer {
            files: IndexMap::new(),
            data: deep,
        },
    )
    .await;
    let message = failed(outcome);
    assert!(
        message
            .starts_with("acme.thing on thing-a@acme failed: the answer's data cannot be recorded"),
        "{message}"
    );
    // A capability FX does not ship keeps its data as it is.
    let (outcome, _) = answered_once(
        "acme.thing",
        thing,
        json!({"x": 1}),
        Reply::Answer {
            files: IndexMap::new(),
            data: json!({"anything": [1, 2]}),
        },
    )
    .await;
    assert_eq!(outcome.unwrap().data, json!({"anything": [1, 2]}));

    // 3.4 The engine's check of agent.turn.
    let turn_request = json!({
        "system": "s",
        "messages": [{"role": "user", "content": "hi"}],
        "tools": [],
        "tool_choice": "auto"
    });
    let llm = route("agent.turn", "llm-a", "acme", 4_000);
    let (outcome, _) = answered_once(
        "agent.turn",
        llm.clone(),
        turn_request.clone(),
        Reply::Answer {
            files: IndexMap::new(),
            data: json!({"text": 7}),
        },
    )
    .await;
    assert!(
        failed(outcome).starts_with("agent.turn on llm-a@acme failed: "),
        "the engine's turn check refuses it"
    );
    let (outcome, _) = answered_once(
        "agent.turn",
        llm,
        turn_request,
        Reply::Answer {
            files: IndexMap::new(),
            data: json!({"text": "done", "tool_calls": []}),
        },
    )
    .await;
    assert_eq!(
        outcome.unwrap().data,
        json!({"text": "done", "tool_calls": []})
    );
}

#[tokio::test]
async fn a_clips_data_is_taken_from_its_file() {
    let video = route("video.generate", "vid-a", "acme", 100_000);
    let clip = media::mp4(640, 360, 24, 48);
    let answer = |data: Value| Reply::Answer {
        files: IndexMap::from([(
            "video".to_string(),
            StandInFile {
                kind: None,
                bytes: clip.clone(),
            },
        )]),
        data,
    };
    let (outcome, _) = answered_once(
        "video.generate",
        video.clone(),
        json!({"prompt": "a kite"}),
        answer(Value::Null),
    )
    .await;
    let answered = outcome.unwrap();
    assert_eq!(answered.files["video"].kind, "video/mp4");
    assert_eq!(
        answered.data,
        json!({"facts": {"width": 640, "height": 360, "duration_seconds": 2, "fps": 24}})
    );
    let (outcome, _) = answered_once(
        "video.generate",
        video,
        json!({"prompt": "a kite"}),
        answer(json!({"facts": {"fps": 24}})),
    )
    .await;
    let error = rpc(outcome);
    assert_eq!(error.kind(), Some(ErrorCode::CallFailed));
    assert_eq!(
        error.message,
        "video.generate on vid-a@acme failed: video.generate's data is taken from its file: \
         answer null"
    );
}

#[tokio::test]
async fn a_cancelled_leader_abandons_its_question_and_a_follower_asks_again() {
    let dir = tempfile::tempdir().unwrap();
    let answerer = Arc::new(FakeAnswerer {
        hang_first: true,
        ..FakeAnswerer::new(|_| Ok(picture(opaque_kite(), None)))
    });
    let engine = stand_in_engine(dir.path(), answerer.clone());
    let (services, _) = stand_in_services(Arc::clone(&engine), &dir.path().join("e.jsonl"));
    let leader_site = site_of("draw#1", vec![img_a()], &[("image.generate", 1)]);
    let leader_cancel = leader_site.cancel.clone();
    let leader = {
        let services = Arc::clone(&services);
        tokio::spawn(async move {
            call(
                &services,
                &leader_site,
                &CallCounter::new(),
                &RunFiles::new(),
                "image.generate",
                kite_request(),
            )
            .await
        })
    };
    until(|| answerer.asked().len() == 1).await;
    let follower = {
        let services = Arc::clone(&services);
        tokio::spawn(async move {
            call(
                &services,
                &site_of("draw#2", vec![img_a()], &[("image.generate", 1)]),
                &CallCounter::new(),
                &RunFiles::new(),
                "image.generate",
                kite_request(),
            )
            .await
        })
    };
    until(|| services.calls_running() == 2).await;
    leader_cancel.cancel();
    assert_eq!(leader.await.unwrap(), Err(CallError::Cancelled));
    let followed = follower.await.unwrap().unwrap();
    assert!(!followed.cached, "the follower led in its place");
    assert_eq!(answerer.asked().len(), 2);
    assert_eq!(answerer.asked()[1].instance.id, "draw#2");
}

#[tokio::test]
async fn a_fault_of_the_stand_in_stops_the_run() {
    let dir = tempfile::tempdir().unwrap();
    let answerer = Arc::new(FakeAnswerer::new(|_| {
        Err(AnswererError::Fault(
            "the stand-in failed: AssertionError: 2 != 3".into(),
        ))
    }));
    let engine = stand_in_engine(dir.path(), answerer);
    let (services, _) = stand_in_services(Arc::clone(&engine), &dir.path().join("e.jsonl"));
    let outcome = call(
        &services,
        &site(vec![img_a()], &[("image.generate", 1)]),
        &CallCounter::new(),
        &RunFiles::new(),
        "image.generate",
        kite_request(),
    )
    .await;
    assert_eq!(
        outcome,
        Err(CallError::Fault(
            "the stand-in failed: AssertionError: 2 != 3".into()
        ))
    );
    // A paid built-in's attempt stops the run with the stand-in's sentence, `internal`.
    let job = builtin_job(
        "image.generate",
        vec![
            ("prompt", Val::Str("a kite".into())),
            ("size", Val::Str("64x64".into())),
            ("background", Val::Str("opaque".into())),
            ("vars", Val::Object(IndexMap::new())),
        ],
        vec![img_a()],
    );
    let attempt = grida_fx_runtime::executor::execute(services, Arc::new(job), Cancel::new()).await;
    assert_eq!(
        attempt.stop.as_deref(),
        Some("the stand-in failed: AssertionError: 2 != 3")
    );
    assert_eq!(attempt.code, Some(ErrorCode::Internal));
}

/// The answerer's end of an in-memory connection.
struct Peer {
    input: tokio::io::BufReader<tokio::io::DuplexStream>,
    output: tokio::io::DuplexStream,
}

impl Peer {
    async fn read(&mut self) -> Value {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt};
        let mut length = 0;
        loop {
            let mut line = String::new();
            self.input.read_line(&mut line).await.unwrap();
            if line == "\r\n" {
                break;
            }
            if let Some(n) = line.strip_prefix("Content-Length: ") {
                length = n.trim().parse().unwrap();
            }
        }
        let mut body = vec![0; length];
        self.input.read_exact(&mut body).await.unwrap();
        serde_json::from_slice(&body).unwrap()
    }

    async fn write(&mut self, message: Value) {
        use tokio::io::AsyncWriteExt;
        let body = serde_json::to_vec(&message).unwrap();
        let mut frame = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
        frame.extend(body);
        self.output.write_all(&frame).await.unwrap();
    }
}

#[tokio::test]
async fn a_cancelled_question_sends_cancel_and_drops_the_late_answer() {
    let (engine_reads, peer_writes) = tokio::io::duplex(1 << 20);
    let (peer_reads, engine_writes) = tokio::io::duplex(1 << 20);
    let mut peer = Peer {
        input: tokio::io::BufReader::new(peer_reads),
        output: peer_writes,
    };
    let dir = tempfile::tempdir().unwrap();
    let starting = tokio::spawn({
        let root = dir.path().to_path_buf();
        async move { ConnectionAnswerer::start_socket(engine_reads, engine_writes, &root, &[]).await }
    });
    let initialize = peer.read().await;
    assert_eq!(initialize["method"], json!("initialize"));
    assert_eq!(
        initialize["params"]["project_root"],
        json!(dir.path().to_str().unwrap())
    );
    peer.write(json!({"jsonrpc": "2.0", "id": initialize["id"], "result": {
        "protocol": "fx-node-protocol-v1",
        "host": {"language": "python", "version": "3.12", "sdk_version": "0.1.0"}
    }}))
    .await;
    let answerer: Arc<dyn Answerer> = Arc::new(starting.await.unwrap().unwrap());
    let engine = stand_in_engine(dir.path(), answerer);
    let (services, _) = stand_in_services(Arc::clone(&engine), &dir.path().join("e.jsonl"));
    let site = site(vec![img_a()], &[("image.generate", 1)]);
    let cancel = site.cancel.clone();
    let asking = tokio::spawn({
        let services = Arc::clone(&services);
        async move {
            call(
                &services,
                &site,
                &CallCounter::new(),
                &RunFiles::new(),
                "image.generate",
                kite_request(),
            )
            .await
        }
    });
    let asked = peer.read().await;
    assert_eq!(asked["method"], json!("stand_in.answer"));
    assert_eq!(asked["params"]["capability"], json!("image.generate"));
    cancel.cancel();
    assert_eq!(asking.await.unwrap(), Err(CallError::Cancelled));
    let cancelled = peer.read().await;
    assert_eq!(cancelled["method"], json!("$/cancel"));
    assert_eq!(cancelled["params"]["id"], asked["id"]);
    // The answer that comes after is dropped: nothing is recorded.
    peer.write(json!({"jsonrpc": "2.0", "id": asked["id"], "result": {"files": {}, "data": null}}))
        .await;
    tokio::task::yield_now().await;
    assert!(!dir.path().join(".fx/cache/stand-in/calls").exists());
    assert_eq!(services.calls_running(), 0);
}

#[tokio::test]
async fn provider_file_consent_covers_the_concrete_verified_bytes() {
    use grida_fx_runtime::engine::ProviderFileConsent;

    struct Consent(&'static str);

    impl ProviderFileConsent for Consent {
        fn authorize<'a>(
            &'a self,
            capability: &'a str,
            route: &'a str,
            key: &'a str,
            files: &'a [FileValue],
        ) -> grida_fx_providers::BoxFuture<'a, Result<bool, String>> {
            Box::pin(async move {
                assert_eq!((capability, route), ("image.generate", "img-a@acme"));
                assert!(grida_fx_core::value::is_digest(key));
                let [file] = files else {
                    panic!("expected precisely the referenced file");
                };
                assert_eq!(
                    (file.name.as_str(), file.kind.as_str(), file.size),
                    ("brief.txt", "text/plain", 5)
                );
                let path = file.location.as_ref().unwrap();
                assert_eq!(std::fs::read(path).unwrap(), b"first");
                assert_eq!(file.digest, file_digest(b"first"));
                if self.0 == "change" {
                    std::fs::remove_file(path).unwrap();
                    std::fs::write(path, b"other").unwrap();
                }
                Ok(self.0 != "deny")
            })
        }
    }

    for decision in ["approve", "deny", "change"] {
        let dir = tempfile::tempdir().unwrap();
        let fake = FakeAdapter::plain(vec![Sent::Answered(answered(&lantern_png(), Some(Usd(1))))]);
        let mut adapters = Adapters::new();
        adapters.register("image.generate", "acme", fake.as_request());
        let engine = engine(dir.path(), adapters, true);
        let engine = Arc::new(
            Arc::into_inner(engine)
                .unwrap_or_else(|| panic!("unshared engine"))
                .with_provider_file_consent(Arc::new(Consent(decision))),
        );
        let input = file(b"first", "text/plain", "brief.txt");
        let files = RunFiles::new();
        files.insert(&input);
        engine.store.put_bytes(b"first").unwrap();
        let services = live(engine, Some(Usd(1_000_000)));
        let result = call(
            &services,
            &site(vec![img_a()], &[("image.generate", 1)]),
            &CallCounter::new(),
            &files,
            "image.generate",
            json!({"prompt":"A kite", "input": {"file":input.digest}}),
        )
        .await;
        if decision == "approve" {
            assert!(result.is_ok(), "{result:?}");
            assert!(matches!(fake.log().as_slice(), [FakeCall::Send(_)]));
        } else {
            let error = rpc(result);
            assert_eq!(error.code, ErrorCode::CapabilityRefused.code());
            assert!(error.message.contains(if decision == "change" {
                "changed before transfer"
            } else {
                "host declined"
            }));
            assert!(fake.log().is_empty());
            assert_eq!(services.ledger.as_ref().unwrap().charged(), Usd::ZERO);
        }
    }
}

#[tokio::test]
async fn tripo_single_image_runs_through_managed_calls_and_preserves_provider_evidence() {
    use grida_fx_providers::adapter::Adapter;
    use grida_fx_providers::testing::{setup, test_keys};
    use grida_fx_providers::transport::replay::{Expect, ExpectBody, ReplayTransport};
    use grida_fx_providers::transport::{HttpResponse, Lane, Method, Part};
    use grida_fx_providers::tripo::{TripoApi, mesh::TripoMesh};
    let api = "https://openapi.tripo3d.ai/v3";
    for status in [200, 400, 500] {
        let root = tempfile::tempdir().unwrap();
        let png = lantern_png();
        let upload = Expect::new(Method::Post, format!("{api}/files"), Lane::Upload)
            .credential("authorization", "Bearer test-tripo-key")
            .body(ExpectBody::Multipart(vec![Part::file(
                "file",
                "image.png",
                "image/png",
                png.clone(),
            )]))
            .reply(HttpResponse::json(
                200,
                &json!({"code":0,"data":{"file_token":"temporary-upload-token"}}),
            ));
        let body = if status == 200 {
            json!({"code":0,"data":{"task_id":"task-single"}})
        } else {
            json!({"code":1004,"field":"face_limit","request_id":"req-single", "message":"Unsupported face_limit temporary-upload-token"})
        };
        let post = Expect::new(Method::Post, format!("{api}/generation/image-to-model"), Lane::Provider)
            .credential("authorization", "Bearer test-tripo-key")
            .body(ExpectBody::Json(json!({"model":"P2-20260801","quad":false,"texture":true,"pbr":false,"face_limit":40000,"input":"temporary-upload-token"})))
            .reply(HttpResponse::json(status, &body));
        let mut exchanges = vec![upload, post];
        if status == 200 {
            exchanges.push(Expect::new(Method::Get, format!("{api}/tasks/task-single"), Lane::Provider)
                .credential("authorization", "Bearer test-tripo-key")
                .reply(HttpResponse::json(200, &json!({"code":0,"data":{"task_id":"task-single","status":"success","credits_consumed":12,"output":{"model_url":"https://assets.acme.test/model.glb"}}}))));
            exchanges.push(
                Expect::new(
                    Method::Get,
                    "https://assets.acme.test/model.glb",
                    Lane::Download,
                )
                .reply(HttpResponse::new(200, media::GLB.to_vec())),
            );
        }
        let transport = Arc::new(ReplayTransport::new(exchanges));
        let setup = setup(transport.clone(), test_keys());
        let mut adapters = Adapters::new();
        adapters.register(
            "mesh.generate",
            "tripo",
            Adapter::Job(Arc::new(TripoMesh::new(TripoApi::new(&setup)))),
        );
        let engine = engine(root.path(), adapters, true);
        engine.store.put_bytes(&png).unwrap();
        let files = RunFiles::new();
        let input = file(&png, "image/png", "source.png");
        files.insert(&input);
        let route = grida_fx_providers::routes::default_table()
            .unwrap()
            .resolve("mesh.generate", "P2-20260801@tripo")
            .unwrap()
            .clone();
        let site = site(vec![route], &[("mesh.generate", 3)]);
        let services = live(Arc::clone(&engine), Some(Usd(10_000_000)));
        let request =
            json!({"image":{"file":input.digest},"face_limit":40000,"texture":true,"pbr":false});
        let result = call(
            &services,
            &site,
            &CallCounter::new(),
            &files,
            "mesh.generate",
            request.clone(),
        )
        .await;
        if status == 200 {
            let answer = result.unwrap();
            assert_eq!(answer.charged, Usd(120_000));
            let offline = Services::planning(Arc::clone(&engine));
            let replayed = call(
                &offline,
                &site,
                &CallCounter::new(),
                &files,
                "mesh.generate",
                request,
            )
            .await
            .unwrap();
            assert!(replayed.cached);
        } else {
            let error = rpc(result);
            assert_eq!(
                error.code,
                if status == 400 {
                    ErrorCode::CallFailed.code()
                } else {
                    ErrorCode::JobUnsettled.code()
                }
            );
            assert!(error.message.contains("Unsupported face_limit"));
            let evidence = &error.data.as_ref().unwrap()["diagnostic"];
            assert_eq!(evidence["source"], "provider");
            assert_eq!(evidence["http_status"], status);
            assert_eq!(evidence["request_id"], "req-single");
            assert!(!error.message.contains("temporary-upload-token"));
            assert!(!evidence.to_string().contains("temporary-upload-token"));
            // A provider rejection with no documented cost charges the hold; a 5xx does too,
            // but keeps the job unresolved rather than inviting another submission.
            assert_eq!(services.ledger.as_ref().unwrap().charged(), Usd(2_500_000));
            if status == 500 {
                let again = rpc(call(
                    &services,
                    &site,
                    &CallCounter::new(),
                    &files,
                    "mesh.generate",
                    request,
                )
                .await);
                assert_eq!(again.code, ErrorCode::JobUnsettled.code());
                assert_eq!(again.data.unwrap()["diagnostic"], *evidence);
            }
        }
        transport.assert_done();
    }
}
