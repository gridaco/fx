//! Launcher-owned execution authority for the ordinary CLI.

use crate::engine;
use crate::verbs::call::{fresh_id, host};
use grida_fx_core::Error;
use grida_fx_core::money::Usd;
use grida_fx_core::plan::{Estimate, output::forecast_document};
use grida_fx_core::routes::{Route, RouteTable};
use grida_fx_core::val::Val;
use grida_fx_core::value::digest;
use grida_fx_protocol::CallKind;
use grida_fx_providers::adapter::RouteRef;
use grida_fx_providers::{Adapters, BoxFuture};
use grida_fx_runtime::adapter_host::{Launch, Launched};
use grida_fx_runtime::host::connection::{Connection, Incoming, NoIncoming};
use grida_fx_runtime::runner::ReadyRun;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::os::fd::FromRawFd;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, atomic::AtomicBool};
use std::time::Duration;

pub const VARIABLE: &str = "GRIDA_FX_HOST";
const MARKER: &str = "host-bound.json";
static SESSION: OnceLock<Session> = OnceLock::new();

pub struct Session {
    runtime: tokio::runtime::Runtime,
    connection: Connection,
    scope: PathBuf,
    routes: RouteTable,
    defaults: BTreeMap<String, String>,
    bindings: BTreeMap<(String, String), Binding>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Attachment {
    version: u32,
    directory: PathBuf,
    authority: String,
    bindings: Vec<Declaration>,
    #[serde(default)]
    defaults: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Declaration {
    Installed {
        capability: String,
        route: String,
        credential: Option<String>,
    },
    Application {
        route: Map<String, Value>,
        adapter_version: u64,
        adapter_kind: CallKind,
    },
}

enum Binding {
    Installed(Box<host::native::Native>),
    Application { version: u64, kind: CallKind },
}

#[derive(Clone, Debug)]
pub struct Approval {
    pub id: String,
    pub plan_id: String,
    pub ceiling: Usd,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Receipt {
    pub id: String,
    pub kind: String,
    pub plan_id: String,
    pub run: PathBuf,
    pub invocation_id: String,
    pub attempt: u64,
    #[serde(rename = "ceiling_usd", with = "money")]
    pub ceiling: Usd,
    pub recovery: Value,
}

mod money {
    use super::*;
    pub fn serialize<S: serde::Serializer>(value: &Usd, serializer: S) -> Result<S::Ok, S::Error> {
        value.to_value().serialize(serializer)
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Usd, D::Error> {
        Usd::from_value(&Value::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

pub fn current() -> Option<&'static Session> {
    SESSION.get()
}

/// Takes the locator before FX starts its runtime or any child processes.
#[allow(unsafe_code)]
pub fn startup_locator() -> Option<OsString> {
    let locator = std::env::var_os(VARIABLE);
    if locator.is_some() {
        // Called once on the executable's main thread, before FX starts any other thread.
        unsafe {
            std::env::remove_var(VARIABLE);
            for key in grida_fx_providers::KeyName::ALL {
                std::env::remove_var(key.variable());
            }
        }
    }
    locator
}

pub fn attach(locator: OsString) -> Result<(), Error> {
    let unavailable =
        || Error::usage("the requested FX host attachment is unavailable or incompatible");
    let locator = locator
        .to_str()
        .filter(|locator| !locator.is_empty())
        .ok_or_else(unavailable)?;
    let inherited = locator
        .strip_prefix("fd:")
        .map(inherited_socket)
        .transpose()
        .map_err(|_| unavailable())?;
    let socket = if inherited.is_none() {
        let path = Path::new(locator);
        let parent = path
            .parent()
            .filter(|path| path.is_absolute())
            .ok_or_else(unavailable)?;
        host::check_private_directory(parent).map_err(|_| unavailable())?;
        let metadata = path.symlink_metadata().map_err(|_| unavailable())?;
        if !metadata.file_type().is_socket() {
            return Err(unavailable());
        }
        Some((path, metadata.uid()))
    } else {
        None
    };
    let runtime = engine::runtime()?;
    let connection = runtime.block_on(async {
        let stream = match inherited {
            Some(stream) => tokio::net::UnixStream::from_std(stream).map_err(|_| unavailable())?,
            None => {
                let (path, owner) = socket.ok_or_else(unavailable)?;
                let stream = tokio::time::timeout(
                    Duration::from_secs(5),
                    tokio::net::UnixStream::connect(path),
                )
                .await
                .map_err(|_| unavailable())?
                .map_err(|_| unavailable())?;
                if !stream.peer_cred().is_ok_and(|peer| peer.uid() == owner) {
                    return Err(unavailable());
                }
                stream
            }
        };
        let (read, write) = stream.into_split();
        Ok(Connection::start(read, write, Arc::new(NoIncoming)))
    })?;
    let value = request(
        &runtime,
        &connection,
        "host.attach",
        json!({"version":1}),
        Duration::from_secs(5),
    )
    .map_err(|_| unavailable())?;
    let attachment: Attachment = serde_json::from_value(value).map_err(|_| unavailable())?;
    if attachment.version != 1 || !valid_authority(&attachment.authority) {
        return Err(unavailable());
    }
    host::check_private_directory(&attachment.directory).map_err(|_| unavailable())?;
    let authority = digest(&json!(["fx-launcher-authority-v1", attachment.authority]));
    let scope = attachment
        .directory
        .join(".fx")
        .join("launcher")
        .join(&authority);
    let mut session = Session {
        runtime,
        connection,
        scope,
        routes: RouteTable::new(),
        defaults: attachment.defaults,
        bindings: BTreeMap::new(),
    };
    for declaration in attachment.bindings {
        session.admit(declaration)?;
    }
    for (capability, route) in &session.defaults {
        if session.routes.resolve(capability, route).is_err() {
            return Err(Error::usage(
                "a host default must name an admitted exact route",
            ));
        }
    }
    SESSION
        .set(session)
        .map_err(|_| Error::internal("an FX host is already attached"))
}

#[allow(unsafe_code)]
fn inherited_socket(text: &str) -> std::io::Result<UnixStream> {
    let fd = text
        .parse::<i32>()
        .ok()
        .filter(|fd| *fd >= 3)
        .ok_or_else(|| std::io::Error::other("invalid inherited socket descriptor"))?;
    // The launcher handed FX ownership of this inherited descriptor. Check that it is open
    // before wrapping it and set close-on-exec before any node host can be started.
    let stream = unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFD);
        if flags < 0 || libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) < 0 {
            return Err(std::io::Error::last_os_error());
        }
        UnixStream::from_raw_fd(fd)
    };
    stream.peer_addr()?;
    stream.set_nonblocking(true)?;
    Ok(stream)
}

fn valid_authority(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn request(
    runtime: &tokio::runtime::Runtime,
    connection: &Connection,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value, Error> {
    let unavailable = || Error::usage("the FX host disconnected or declined the protocol request");
    runtime.block_on(async {
        tokio::time::timeout(timeout, connection.request(method, Some(params)))
            .await
            .map_err(|_| unavailable())?
            .map_err(|_| unavailable())
    })
}

impl Session {
    fn admit(&mut self, declaration: Declaration) -> Result<(), Error> {
        let unsupported = || Error::usage("the host declared an unavailable route binding");
        let (routes, binding) = match declaration {
            Declaration::Installed {
                capability,
                route,
                credential,
            } => {
                let native =
                    host::native::Native::select(&capability, &route, &|_| credential.clone())?
                        .filter(|native| {
                            native
                                .adapters(false)
                                .is_ok_and(|adapters| adapters.is_some())
                        })
                        .ok_or_else(unsupported)?;
                (native.routes(), Binding::Installed(Box::new(native)))
            }
            Declaration::Application {
                route,
                adapter_version,
                adapter_kind,
            } => {
                let capability = route
                    .get("capability")
                    .and_then(Value::as_str)
                    .ok_or_else(unsupported)?;
                let builtins = route
                    .contains_key("extends")
                    .then(engine::builtin_routes)
                    .transpose()?;
                let bases: Vec<_> = builtins.iter().collect();
                let routes = host::declared_routes(&route, capability, adapter_version, &bases)
                    .map_err(|_| unsupported())?;
                (
                    routes,
                    Binding::Application {
                        version: adapter_version,
                        kind: adapter_kind,
                    },
                )
            }
        };
        let (key, _) = routes.entries.first().ok_or_else(unsupported)?;
        if self.bindings.insert(key.clone(), binding).is_some() {
            return Err(Error::usage(
                "more than one host binding serves an exact route",
            ));
        }
        self.routes.overlay(routes);
        Ok(())
    }

    pub fn routes(&self) -> &RouteTable {
        &self.routes
    }
    pub fn defaults(&self) -> &BTreeMap<String, String> {
        &self.defaults
    }
    pub fn cache_dir(&self) -> PathBuf {
        self.scope.join("cache")
    }
    pub fn runs_dir(&self) -> PathBuf {
        self.scope.join("runs")
    }

    pub fn binding_facts(&self, route: &Route) -> Option<String> {
        let key = (route.capability.clone(), route.id());
        let source = match self.bindings.get(&key)? {
            Binding::Installed(_) => json!("installed"),
            Binding::Application { kind, .. } => json!(["application", kind]),
        };
        Some(digest(&json!([route.fingerprint(), source])))
    }

    /// Sets up the scoped store before the runner creates a folder. Discovery and
    /// planning can inspect the store without creating a reservation.
    pub fn prepare_scope(&self) -> Result<(), Error> {
        let launcher = self.scope.parent().expect("launcher directory");
        let fx = launcher.parent().expect("FX directory");
        for path in [fx, launcher, &self.scope, &self.runs_dir()] {
            make_private(path)?;
        }
        Ok(())
    }

    pub fn adapters(&self, live: bool) -> Result<Adapters, Error> {
        let mut adapters = Adapters::new();
        if !live {
            return Ok(adapters);
        }
        for ((capability, selector), binding) in &self.bindings {
            let route = self
                .routes
                .resolve(capability, selector)
                .map_err(Error::internal)?;
            match binding {
                Binding::Installed(native) => {
                    let Some(installed) = native.adapters(true)? else {
                        continue;
                    };
                    if let Some(adapter) = installed.serving(&RouteRef::of(route)) {
                        adapters.register_exact(capability, selector, adapter.clone());
                    }
                }
                Binding::Application { version, kind } => {
                    let kind_text = if *kind == CallKind::Job {
                        "job"
                    } else {
                        "request"
                    };
                    let adapter = host::application_adapter(
                        capability,
                        &route.provider,
                        *version,
                        *kind,
                        Arc::new(Shared(self.connection.clone())),
                    )
                    .with_shared_connection(format!("adapter:{version}:{kind_text}:{capability}"));
                    Arc::new(adapter).register_exact(&mut adapters, capability, selector, *kind);
                }
            }
        }
        Ok(adapters)
    }

    pub fn authorize(
        &self,
        kind: &str,
        plan_id: &str,
        estimate: Estimate,
        ceiling: Option<Usd>,
        subject: Value,
    ) -> Result<Option<Approval>, Error> {
        let id = fresh_id()?;
        let mut params = subject;
        params["id"] = json!(id);
        params["kind"] = json!(kind);
        params["plan_id"] = json!(plan_id);
        params["forecast"] =
            forecast_document(estimate.low, estimate.high, estimate.unpriced_calls);
        params["forecast"]["unpriced_calls"] = json!(estimate.unpriced_calls);
        params["ceiling_usd"] = json!(ceiling.map(Usd::to_value));
        let result = request(
            &self.runtime,
            &self.connection,
            "host.authorize",
            params,
            Duration::from_secs(300),
        )?;
        if result.is_null() {
            return Ok(None);
        }
        let allowed = result["max_usd"]
            .as_str()
            .and_then(|amount| Usd::parse(amount).ok())
            .ok_or_else(|| Error::usage("the FX host returned an invalid USD ceiling"))?;
        Ok(Some(Approval {
            id,
            plan_id: plan_id.to_owned(),
            ceiling: ceiling.map_or(allowed, |requested| requested.min(allowed)),
        }))
    }

    pub fn accept(
        &self,
        approval: &Approval,
        kind: &str,
        ready: &ReadyRun,
        recovery: Value,
    ) -> Result<(), Error> {
        self.prepare_scope()?;
        let run = self.checked_run(&ready.folder)?;
        File::open(run.join("events.jsonl"))
            .and_then(|log| log.sync_all())
            .map_err(|error| Error::io("hosted run log", &error))?;
        let receipt = Receipt {
            id: approval.id.clone(),
            plan_id: approval.plan_id.clone(),
            kind: kind.to_owned(),
            ceiling: approval.ceiling,
            run: run.clone(),
            invocation_id: ready.invocation_id.clone(),
            attempt: ready.attempt.attempt_number,
            recovery,
        };
        let receipts = self.scope.join("operations");
        make_private(&receipts)?;
        let path = receipts.join(format!("{}.json", receipt.id));
        publish(&path, &receipt)?;
        publish(&run.join(MARKER), &receipt.id)?;
        self.reannounce(&receipt);
        Ok(())
    }

    pub fn reannounce(&self, receipt: &Receipt) {
        // Notification delivery cannot erase durable acceptance or reopen admission.
        let _ = request(
            &self.runtime,
            &self.connection,
            "host.accepted",
            receipt.public(),
            Duration::from_secs(5),
        );
    }

    pub fn receipt_for_run(&self, run: &Path) -> Result<Receipt, Error> {
        let run = self.checked_run(run)?;
        let id: String = read(&run.join(MARKER))?;
        let receipt = self.receipt(&id)?;
        if receipt.run != run {
            return Err(unknown());
        }
        Ok(receipt)
    }

    pub fn receipt(&self, id: &str) -> Result<Receipt, Error> {
        host::validate_id(id)?;
        let receipt: Receipt = read(&self.scope.join("operations").join(format!("{id}.json")))?;
        let marker: String = read(&receipt.run.join(MARKER))?;
        if receipt.id != id || self.checked_run(&receipt.run)? != receipt.run || marker != id {
            return Err(unknown());
        }
        Ok(receipt)
    }

    fn checked_run(&self, run: &Path) -> Result<PathBuf, Error> {
        let canonical = run.canonicalize().map_err(|_| unknown())?;
        if canonical != run
            || !canonical.is_dir()
            || canonical == self.runs_dir()
            || !canonical.starts_with(self.runs_dir())
        {
            return Err(unknown());
        }
        Ok(canonical)
    }

    pub fn deliver(
        &self,
        id: &str,
        run: &Path,
        outputs: &IndexMap<String, Val>,
        destinations: &BTreeMap<String, PathBuf>,
    ) -> Result<BTreeMap<String, String>, Error> {
        let receipt = self.receipt(id)?;
        if receipt.run != run {
            return Err(unknown());
        }
        let expanded;
        let destinations = if receipt.kind == "workflow" {
            expanded = crate::verbs::run::hosted_destinations(outputs, destinations)?;
            &expanded
        } else {
            destinations
        };
        let output = self.output_refs(run, outputs, destinations)?;
        self.publish_outputs(id, output)
    }

    fn publish_outputs(
        &self,
        id: &str,
        outputs: Vec<Value>,
    ) -> Result<BTreeMap<String, String>, Error> {
        if outputs.is_empty() {
            return Ok(BTreeMap::new());
        }
        let names: Vec<String> = outputs
            .iter()
            .filter_map(|output| output["name"].as_str().map(str::to_owned))
            .collect();
        let result = request(
            &self.runtime,
            &self.connection,
            "host.deliver",
            json!({"id":id,"outputs":outputs}),
            Duration::from_secs(300),
        )?;
        let paths: BTreeMap<String, String> = serde_json::from_value(result["paths"].clone())
            .map_err(|_| Error::usage("the FX host returned invalid delivery paths"))?;
        if paths.len() != names.len()
            || !names.iter().all(|name| {
                paths
                    .get(name)
                    .is_some_and(|path| !path.trim().is_empty() && !path.contains('\0'))
            })
        {
            return Err(Error::usage(
                "the FX host did not deliver every recorded output",
            ));
        }
        Ok(paths)
    }

    fn output_refs(
        &self,
        run: &Path,
        outputs: &IndexMap<String, Val>,
        destinations: &BTreeMap<String, PathBuf>,
    ) -> Result<Vec<Value>, Error> {
        let mut files = Vec::new();
        let inventory = grida_fx_viewer::files::list(run, None)
            .map_err(|_| Error::usage("the original hosted output cannot be verified"))?;
        let mut requested = destinations.clone();
        for (name, value) in outputs {
            let placed = grida_fx_runtime::folder::output_files(name, value);
            for (index, (_, digest)) in placed.iter().enumerate() {
                let named = if placed.len() == 1 {
                    name.clone()
                } else {
                    format!("{name}[{index}]")
                };
                let target = inventory["files"]
                    .as_array()
                    .and_then(|entries| {
                        entries.iter().find_map(|entry| {
                            let target = &entry["target"];
                            (target["kind"] == "artifact"
                                && target["artifact"]["digest"] == *digest)
                                .then_some(target)
                        })
                    })
                    .ok_or_else(|| Error::usage("the original hosted output cannot be verified"))?;
                let native = json!({"subject":{"kind":"run"},"target":target});
                let verified = grida_fx_viewer::files::resolve(run, &native, None, None)
                    .map_err(|_| Error::usage("the original hosted output cannot be verified"))?;
                if verified["local_path"].is_null() {
                    return Err(Error::usage(
                        "the original hosted output cannot be verified",
                    ));
                }
                let destination = requested.remove(&named);
                files.push(
                    json!({"name": named, "reference": target, "local_path": verified["local_path"],
                    "requested_path": destination}),
                );
            }
        }
        if !requested.is_empty() {
            return Err(Error::usage("a requested hosted output is unavailable"));
        }
        Ok(files)
    }
}

impl Receipt {
    fn public(&self) -> Value {
        let mut value = serde_json::to_value(self).expect("receipt is JSON");
        value
            .as_object_mut()
            .expect("receipt is an object")
            .remove("recovery");
        value
    }
}

struct Shared(Connection);

impl Launch for Shared {
    fn launch(
        &self,
        _: Arc<dyn Incoming>,
        _: Arc<AtomicBool>,
    ) -> BoxFuture<'_, Result<Launched, String>> {
        Box::pin(async {
            if !self.0.is_open() {
                return Err("the FX host disconnected".into());
            }
            Ok(Launched {
                connection: self.0.clone(),
                process: None,
            })
        })
    }
}

pub fn is_managed_run(path: &Path) -> bool {
    path.join(MARKER).symlink_metadata().is_ok()
}

/// A run folder or a saved plan inside it needs its original attached authority.
pub fn check_run_access(path: &Path) -> Result<(), Error> {
    let Ok(path) = path.canonicalize() else {
        return Ok(());
    };
    let folder = if path.is_dir() {
        Some(path.as_path())
    } else {
        path.parent()
    };
    if let Some(folder) = folder.filter(|folder| is_managed_run(folder)) {
        current().ok_or_else(unknown)?.receipt_for_run(folder)?;
    }
    Ok(())
}

/// Call keys whose provider allowance was recorded in this run before dispatch.
pub fn retained_call_keys(events: &[Value]) -> std::collections::BTreeSet<String> {
    events
        .iter()
        .filter(|event| event["event"] == "budget_reserved")
        .filter_map(|event| event["call"].as_str())
        .filter(|key| grida_fx_core::value::is_digest(key))
        .map(str::to_owned)
        .collect()
}

fn unknown() -> Error {
    Error::usage("the hosted operation is unavailable in this funding scope")
}

fn make_private(path: &Path) -> Result<(), Error> {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => {
            host::sync_directory(path.parent().expect("private directory parent"))?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(Error::io("hosted state directory", &error)),
    }
    host::check_private_directory(path)
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, Error> {
    if path.canonicalize().ok().as_deref() != Some(path)
        || !path
            .metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() <= 16 * 1024 * 1024)
    {
        return Err(unknown());
    }
    serde_json::from_reader(File::open(path).map_err(|_| unknown())?).map_err(|_| unknown())
}

fn publish(path: &Path, value: &impl Serialize) -> Result<(), Error> {
    let data =
        serde_json::to_vec(value).map_err(|_| Error::internal("cannot encode hosted receipt"))?;
    grida_fx_runtime::store::atomic_write(path, &data, true)
        .map_err(|error| Error::io("hosted receipt", &error))?;
    host::sync_directory(path.parent().expect("receipt parent"))
}

pub fn completed_run(events: &[Value]) -> bool {
    events
        .last()
        .is_some_and(|event| event["event"] == "run_finished" && event["ok"] == true)
}

/// Local reconciliation of a durable operation in the attached funding scope.
pub fn operation(action: &str, id: &str) -> Result<u8, Error> {
    let session =
        current().ok_or_else(|| Error::usage("attach an FX host to inspect this operation"))?;
    let receipt = session.receipt(id)?;
    let active = File::open(receipt.run.join("run.lock"))
        .is_ok_and(|file| matches!(file.try_lock_shared(), Err(fs::TryLockError::WouldBlock)));
    let events = grida_fx_runtime::events::read_events_tolerant(&receipt.run.join("events.jsonl"))
        .map_err(|_| unknown())?;
    let last = events.last().unwrap_or(&Value::Null);
    let store = grida_fx_runtime::store::Store::open(&session.cache_dir());
    let jobs = events
        .iter()
        .filter_map(|event| {
            (event["event"] == "budget_reserved")
                .then_some(&event["call"])
                .and_then(Value::as_str)
        })
        .filter_map(|key| store.load_job(key).ok().flatten())
        .collect::<Vec<_>>();
    use grida_fx_runtime::store::records::JobState;
    let status = if completed_run(&events) {
        "ok"
    } else if active {
        "pending"
    } else if jobs
        .iter()
        .any(|job| job.handle.is_some() && job.state != JobState::Unavailable)
    {
        "recoverable"
    } else if jobs.iter().any(|job| job.state == JobState::Submitting) {
        "uncertain"
    } else {
        match last["event"].as_str() {
            Some("run_finished") => "failed",
            Some("run_cancelled") => "cancelled",
            _ => "uncertain",
        }
    };
    let paths = if action == "deliver" {
        if status != "ok" {
            return Err(Error::usage(
                "the hosted operation has no completed outputs",
            ));
        }
        let outputs = last["outputs"].as_object().ok_or_else(unknown)?;
        let outputs: IndexMap<String, Val> = outputs
            .iter()
            .map(|(name, value)| {
                let value =
                    grida_fx_runtime::events::decode(value, &store).map_err(Error::internal)?;
                Ok::<_, Error>((name.clone(), value))
            })
            .collect::<Result<_, _>>()?;
        let destinations = receipt
            .recovery
            .get("destinations")
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|_| unknown())?
            .unwrap_or_default();
        Some(session.deliver(id, &receipt.run, &outputs, &destinations)?)
    } else {
        None
    };
    crate::print::print_json(&json!({
        "kind":"fx-host-operation-v1","receipt":receipt.public(),"status":status,"paths":paths,
    }));
    Ok(0)
}
