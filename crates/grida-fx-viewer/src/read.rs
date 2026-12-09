//! Read-only projection of one explicitly selected run folder.
//!
//! The bootstrap reads placed files only. It never discovers projects, opens a cache, loads
//! credentials, imports workflow code, or repairs a torn event tail. A missing input or a placed
//! filename collision remains unavailable; it is never substituted with another file's bytes.

use grida_fx_core::value::{is_digest, parse_json};
use grida_fx_runtime::folder::{
    attempt_preview_path, capped, keyed_path, named, step_file_path, step_folder, takes_of_id,
};
use grida_fx_runtime::store::records::FileEntry;
use indexmap::IndexMap;
use serde::Serialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, Read, Seek};
use std::path::{Component, Path, PathBuf};

/// Browser response for one run, independent of the original author's SDK.
#[derive(Debug, Serialize)]
pub struct RunDocument {
    pub kind: &'static str,
    pub workflow: Value,
    pub run_name: String,
    pub state: String,
    pub stand_in: bool,
    pub charged_usd: Option<f64>,
    /// How long its invocations ran, each through its last record, summed. Omitted before any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
    /// When its last record was written, dated as a node's `started_at` is; an unfinished run's
    /// time is `elapsed_ms` plus the time since. Omitted when the record cannot date it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recorded_at: Option<String>,
    pub estimate: Value,
    pub inputs: Value,
    pub outputs: Value,
    pub nodes: Vec<Node>,
    /// Captured authored documentation, independent of executable instances.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<Value>,
    /// Recorded effective values and lazy-expression occurrences, independent of execution.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_views: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_links: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scopes: Option<Value>,
    /// The repeats not yet expanded: the latest `scopes_updated` `pending`, else the plan's
    /// whose phase was not planned yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending: Option<Value>,
    pub artifacts: Vec<Artifact>,
    pub warnings: Vec<String>,
}

/// An executed or planned instance. Values keep their recorded FX encoding.
#[derive(Debug, Serialize)]
pub struct Node {
    pub id: String,
    pub path: String,
    /// The declared step: the plan instance's, else `node_started`'s, else the latest
    /// `scopes_updated` listing's. Omitted when no record names it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub take: Option<Vec<u64>>,
    /// The item key, `Some(None)` (null) for an instance that is not directly repeated.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<Option<String>>,
    pub title: String,
    pub uses: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub routes: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub routing: Option<Value>,
    pub state: String,
    /// The terminal fact recorded by a version-one waiting step for this occurrence.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_outcome: Option<&'static str>,
    pub reads: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ports: Option<Value>,
    /// Literal output selectors recorded by the engine, never expressions or file locations.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bindings: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interface_bindings: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needs: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub judges: Option<Value>,
    #[serde(rename = "with")]
    pub parameters: Value,
    pub outputs: Value,
    pub cache: Option<String>,
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<Value>,
    /// Digest of the most recent preview retained by a failed attempt of this instance.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempt_preview: Option<String>,
    /// A recorded engine cause, kept separate from diagnostics and never inferred from status.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip_reason: Option<Value>,
    pub duration_ms: Option<u64>,
    /// When this instance last started, UTC RFC3339 milliseconds: its invocation's
    /// `started_at` plus the start's `offset_ms`. Omitted when the record cannot date it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    /// The route a `waiting` instance waits for a slot of: its earliest open wait's `route`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_for: Option<String>,
    /// When a `waiting` instance's earliest open wait began, dated as `started_at` is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_since: Option<String>,
    /// How long this start waited for route slots: the time during which at least one of its
    /// waits that its `call_admitted` ended was open. Omitted when none ended so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waited_ms: Option<u64>,
    /// This start's open waits, in the order they began, by call key (spec/store.md §8).
    #[serde(skip)]
    waits: IndexMap<Option<String>, Wait>,
    /// The waits of this start that their admission ended: invocation, began and ended
    /// `offset_ms`.
    #[serde(skip)]
    waited: Vec<(String, u64, u64)>,
    /// The run ended while this instance was running (its `state` is then `failed`).
    pub interrupted: bool,
}

/// One open wait for a route's slot.
#[derive(Debug)]
struct Wait {
    route: Option<String>,
    /// When it began, dated as `started_at` is.
    since: Option<String>,
    /// Its invocation and `offset_ms`, which time it once it is admitted.
    at: Option<(String, u64)>,
}

/// A recorded file, including files whose bytes are not in the selected folder.
#[derive(Debug, Clone, Serialize)]
pub struct Artifact {
    pub digest: String,
    pub kind: String,
    pub name: String,
    pub size: u64,
    pub available: bool,
    pub url: Option<String>,
}

#[derive(Debug)]
struct Candidate {
    artifact: Artifact,
    paths: Vec<String>,
}

/// The browser document and its private, confined artifact inventory.
pub(crate) struct Snapshot {
    pub document: RunDocument,
    /// Original recorded graph, kept private for source-reference discovery.
    pub plan: Value,
    candidates: BTreeMap<String, Candidate>,
    pub recorded: Recorded,
}

/// What the layout reads besides the browser document (spec/layout.md §2, §4 rule 4).
#[derive(Default)]
pub(crate) struct Recorded {
    /// The validated scopes of the newest snapshot with every member kept; the document's
    /// `scopes` keep only the nodes it lists. `None` draws the run flat.
    pub scopes: Option<Value>,
    /// The latest `scopes_updated` `instances` (`{id, step, take, key}`, expansion order),
    /// when that event records them.
    pub instances: Option<Vec<Value>>,
    /// Every instance any recorded listing named, by id; one the newest listing leaves out
    /// became absent.
    pub listed: BTreeMap<String, Value>,
    /// Every pending repeat any `scopes_updated` recorded, by path, newest entry kept: an
    /// expanded repeat keeps its slot and its `waiting_on` edges (§4 rule 3).
    pub waited: BTreeMap<String, Value>,
    /// The instances with a recorded node event.
    pub started: BTreeSet<String>,
}

#[cfg(test)]
thread_local! {
    static VERIFIED_PATHS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
pub(crate) fn take_verified_paths() -> Vec<String> {
    VERIFIED_PATHS.with(|paths| std::mem::take(&mut *paths.borrow_mut()))
}

impl Snapshot {
    /// Recorded identities and whether this run ever placed their bytes.
    pub(crate) fn inventory(&self) -> Vec<(Artifact, bool)> {
        self.candidates
            .values()
            .map(|candidate| (candidate.artifact.clone(), !candidate.paths.is_empty()))
            .collect()
    }

    /// Opens exactly recorded bytes. Validation and serving use the same file handle.
    pub fn open_artifact(&self, root: &Path, digest: &str) -> io::Result<(File, Artifact)> {
        self.open_artifact_with_path(root, digest)
            .map(|(file, artifact, _)| (file, artifact))
    }

    /// The same verified lookup as HTTP serving, additionally returning its private path.
    pub(crate) fn open_artifact_with_path(
        &self,
        root: &Path,
        digest: &str,
    ) -> io::Result<(File, Artifact, PathBuf)> {
        let candidate = self
            .candidates
            .get(digest)
            .ok_or_else(|| missing("artifact is not recorded in this run"))?;
        for relative in &candidate.paths {
            if let Ok((file, path)) = verified_file_with_path(root, relative, &candidate.artifact) {
                return Ok((file, candidate.artifact.clone(), path));
            }
        }
        Err(missing("recorded artifact bytes are unavailable"))
    }
}

fn missing(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, message)
}

/// Reject both lexical escapes and symbolic links, including links into the selected root.
/// Hard links are normal FX placed artifacts and are permitted.
pub(crate) fn confined_file(root: &Path, relative: &str) -> io::Result<PathBuf> {
    let mut path = root.to_path_buf();
    for component in Path::new(relative).components() {
        let Component::Normal(part) = component else {
            return Err(missing("file is outside the selected run"));
        };
        path.push(part);
        if std::fs::symlink_metadata(&path)?.file_type().is_symlink() {
            return Err(missing("symbolic links are not served"));
        }
    }
    if !path.is_file() || !path.canonicalize()?.starts_with(root) {
        return Err(missing("file is outside the selected run"));
    }
    Ok(path)
}

/// Opens a regular file without following links in either the root or relative path.
/// The returned handle owns validation and reads; the path is only a point-in-time label.
#[cfg(unix)]
pub(crate) fn open_confined_file(root: &Path, relative: &str) -> io::Result<(File, PathBuf)> {
    use rustix::fs::{Mode, OFlags, open, openat};

    if !root.is_absolute() {
        return Err(missing("file root is not absolute"));
    }
    let path = root.join(relative);
    let relative: Vec<_> = Path::new(relative)
        .components()
        .map(|component| match component {
            Component::Normal(part) => Ok(part),
            _ => Err(missing("file is outside the selected root")),
        })
        .collect::<io::Result<_>>()?;
    let Some((name, parents)) = relative.split_last() else {
        return Err(missing("file is outside the selected root"));
    };
    #[cfg(target_os = "linux")]
    let directory_access = OFlags::PATH;
    // Darwin's sys/fcntl.h defines O_SEARCH as O_EXEC (0x40000000) | O_DIRECTORY.
    // Rustix exposes neither access flag; retain the bit for directory search access.
    #[cfg(target_os = "macos")]
    let directory_access = OFlags::from_bits_retain(0x40000000);
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let directory_access = OFlags::RDONLY;
    let directory_flags = directory_access | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut directory = open("/", directory_flags, Mode::empty())?;
    for component in root.components() {
        match component {
            Component::RootDir => {}
            Component::Normal(part) => {
                directory = openat(&directory, part, directory_flags, Mode::empty())?;
            }
            _ => return Err(missing("file root is not canonical")),
        }
    }
    for parent in parents {
        directory = openat(&directory, *parent, directory_flags, Mode::empty())?;
    }
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = File::from(openat(&directory, *name, flags, Mode::empty())?);
    if !file.metadata()?.is_file() {
        return Err(missing("file is not a regular file"));
    }
    Ok((file, path))
}

#[cfg(not(unix))]
pub(crate) fn open_confined_file(_root: &Path, _relative: &str) -> io::Result<(File, PathBuf)> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "confined file opening is unavailable",
    ))
}

fn verified_file(root: &Path, relative: &str, artifact: &Artifact) -> io::Result<File> {
    verified_file_with_path(root, relative, artifact).map(|(file, _)| file)
}

fn verified_file_with_path(
    root: &Path,
    relative: &str,
    artifact: &Artifact,
) -> io::Result<(File, PathBuf)> {
    #[cfg(test)]
    VERIFIED_PATHS.with(|paths| paths.borrow_mut().push(relative.to_string()));
    let (mut file, path) = open_confined_file(root, relative)?;
    if file.metadata()?.len() != artifact.size {
        return Err(missing("artifact size differs from its record"));
    }
    let mut hash = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    if format!("{:x}", hash.finalize()) != artifact.digest {
        return Err(missing("artifact digest differs from its record"));
    }
    file.rewind()?;
    Ok((file, path))
}

pub(crate) fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn object(value: Option<&Value>) -> Value {
    value
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}))
}

/// Keep only the workflow's literal, same-instance video/poster descriptor. A malformed saved
/// record must not become a browser URL or expression; ordinary previews remain available.
pub(crate) fn preview(value: Option<&Value>) -> Option<Value> {
    let value = value?.as_object()?;
    if value
        .keys()
        .any(|name| !matches!(name.as_str(), "video" | "poster"))
    {
        return None;
    }
    let port = |name: &str| {
        let name = value.get(name)?.as_str()?;
        let mut bytes = name.bytes();
        (bytes.next().is_some_and(|first| first.is_ascii_lowercase())
            && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'))
        .then_some(name)
    };
    let mut result = json!({"video": port("video")?});
    if value.contains_key("poster") {
        result["poster"] = json!(port("poster")?);
    }
    Some(result)
}

/// Project only the known structural skip vocabulary. Unknown future codes remain optional
/// evidence; arbitrary diagnostic strings and payload members never become portable causes.
pub(crate) fn skip_reason(value: Option<&Value>) -> Option<Value> {
    let value = value?.as_object()?;
    let code = value.get("code")?.as_str()?;
    if !matches!(
        code,
        "condition_false"
            | "earlier_take_accepted"
            | "earlier_take_settled"
            | "upstream_failed"
            | "upstream_absent"
            | "rejected"
            | "assertion_skip"
            | "no_candidate"
    ) {
        return None;
    }
    let sources = value.get("sources")?.as_array()?;
    let mut seen = BTreeSet::new();
    if sources.iter().any(|source| {
        source
            .as_str()
            .is_none_or(|id| id.is_empty() || !seen.insert(id))
    }) {
        return None;
    }
    Some(json!({"code": code, "sources": sources}))
}

pub(crate) fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

fn node(value: &Value, steps: &Map<String, Value>, types: &Map<String, Value>) -> Option<Node> {
    let id = text(value, "id")?.to_string();
    let path = text(value, "path").unwrap_or(&id).to_string();
    let title = steps
        .get(&path)
        .and_then(|step| text(step, "title"))
        .unwrap_or(&path)
        .to_string();
    let preview = preview(value.get("preview")).or_else(|| {
        steps
            .get(text(value, "step").unwrap_or(&path))
            .and_then(|step| preview(step.get("preview")))
    });
    Some(Node {
        id,
        path,
        step: text(value, "step").map(str::to_string),
        take: takes(value.get("take")),
        key: value
            .get("key")
            .filter(|key| key.is_null() || key.is_string())
            .map(|key| key.as_str().map(str::to_string)),
        title,
        preview,
        uses: text(value, "uses").map(str::to_string),
        routes: super::values::routes(value.get("routes")),
        routing: super::values::routing(value.get("routing")),
        state: if text(value, "state") == Some("done") {
            "succeeded"
        } else {
            "pending"
        }
        .into(),
        reads: strings(value.get("reads")),
        ports: value
            .get("ports")
            .or_else(|| {
                types
                    .get(text(value, "uses")?)
                    .and_then(|entry| entry.get("ports"))
            })
            .filter(|ports| ports.is_object())
            .cloned(),
        bindings: value.get("bindings").filter(|v| v.is_array()).cloned(),
        interface_bindings: value.get("interface_bindings").cloned(),
        needs: value.get("needs").map(|v| strings(Some(v))),
        judges: value.get("judges").cloned(),
        parameters: object(value.get("with")),
        outputs: json!({}),
        review_outcome: None,
        attempt_preview: None,
        cache: None,
        error: text(value, "reason").map(str::to_string),
        diagnostic: None,
        skip_reason: None,
        duration_ms: None,
        started_at: None,
        waiting_for: None,
        waiting_since: None,
        waited_ms: None,
        waits: IndexMap::new(),
        waited: Vec::new(),
        interrupted: false,
    })
}

fn is_waiting_step(uses: Option<&str>) -> bool {
    // The registry accepts leading zeros in a built-in major version.
    uses.and_then(|name| name.strip_prefix("fx/await@"))
        .is_some_and(|major| major.trim_start_matches('0') == "1")
}

fn review_outcome(uses: Option<&str>, event_name: &str, event: &Value) -> Option<&'static str> {
    if !is_waiting_step(uses) {
        return None;
    }
    match (event_name, text(event.get("facts")?, "outcome")?) {
        ("node_finished", "answered") => Some("answered"),
        ("node_finished" | "node_failed", "expired") => Some("expired"),
        _ => None,
    }
}

impl Node {
    /// Leaves every open wait behind untimed, keeping how long the admitted ones took.
    fn end_waits(&mut self) {
        self.waits.clear();
        self.show_waits();
    }

    /// Shows a start in progress `waiting` for its earliest open wait, or `running` without one.
    fn show_waits(&mut self) {
        if !matches!(self.state.as_str(), "running" | "waiting") {
            self.waiting_for = None;
            self.waiting_since = None;
            return;
        }
        let first = self.waits.values().next();
        self.state = if first.is_some() {
            "waiting"
        } else {
            "running"
        }
        .into();
        self.waiting_for = first.and_then(|wait| wait.route.clone());
        self.waiting_since = first.and_then(|wait| wait.since.clone());
    }

    /// Times an admitted wait: `waited_ms` counts the time at least one admitted wait was open,
    /// so waits that overlap are not counted twice.
    fn admit(&mut self, wait: Wait, now: Option<(&str, u64)>) {
        let (Some((invocation, began)), Some((now_invocation, now))) = (wait.at, now) else {
            return;
        };
        if invocation != now_invocation {
            return;
        }
        self.waited.push((invocation, began, now.max(began)));
        self.waited.sort();
        let mut total = 0;
        let mut open: Option<(&str, u64, u64)> = None;
        for (invocation, began, ended) in &self.waited {
            match open {
                Some((current, from, until)) if current == invocation && *began <= until => {
                    open = Some((current, from, until.max(*ended)));
                }
                _ => {
                    total += open.map_or(0, |(_, from, until)| until - from);
                    open = Some((invocation, *began, *ended));
                }
            }
        }
        total += open.map_or(0, |(_, from, until)| until - from);
        self.waited_ms = Some(total);
    }
}

/// When an event happened, UTC RFC3339 milliseconds: its invocation's recorded start plus its
/// `offset_ms`. `None` when the record cannot date it.
fn dated(starts: &BTreeMap<&str, chrono::DateTime<chrono::Utc>>, event: &Value) -> Option<String> {
    let start = starts.get(text(event, "invocation_id")?)?;
    let offset = event
        .get("offset_ms")
        .and_then(Value::as_u64)
        .and_then(|offset| i64::try_from(offset).ok())
        .and_then(chrono::TimeDelta::try_milliseconds)?;
    start
        .checked_add_signed(offset)
        .map(|time| time.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

/// A recorded take array: one positive integer per regenerating level.
pub(crate) fn takes(value: Option<&Value>) -> Option<Vec<u64>> {
    let takes: Vec<u64> = value?
        .as_array()?
        .iter()
        .map(|take| take.as_u64().filter(|take| *take >= 1))
        .collect::<Option<_>>()?;
    (!takes.is_empty()).then_some(takes)
}

/// Reads the browser response, checking availability of every recorded placed artifact.
pub(crate) fn read_run(root: &Path) -> io::Result<Snapshot> {
    verify_inventory(root, read_inventory(root)?)
}

/// Projects exactly the observation prefix; never rereads the live event log.
pub(crate) fn read_observed(
    root: &Path,
    observed: &grida_fx_runtime::observation::RunSnapshot,
) -> io::Result<Snapshot> {
    let snapshot = project_records(root, observed)?;
    verify_inventory(root, with_reviewed_artifacts(root, snapshot))
}

/// The projection of exactly the observation prefix, without opening artifact bytes. The layout
/// reads its records; serving a document goes through [`read_observed`].
pub(crate) fn project_records(
    root: &Path,
    observed: &grida_fx_runtime::observation::RunSnapshot,
) -> io::Result<Snapshot> {
    project_inventory(root, &observed.plan, &observed.events, Vec::new(), true)
}

/// Export values have one explicit encoding. Saved-plan values are plain JSON, unlike
/// event values, so wrap them before either projection or artifact discovery interprets them.
/// Keep the captured source plan itself unchanged for its fingerprint and layout evidence.
pub(crate) fn project_export_records(
    root: &Path,
    observed: &grida_fx_runtime::observation::RunSnapshot,
) -> io::Result<Snapshot> {
    fn encode_plain_map(value: &mut Value) {
        if let Some(values) = value.as_object_mut() {
            for value in values.values_mut() {
                *value = json!({"value": std::mem::take(value)});
            }
        }
    }
    let mut plan = observed.plan.clone();
    encode_plain_map(&mut plan["inputs"]);
    if let Some(instances) = plan["instances"].as_array_mut() {
        for instance in instances {
            encode_plain_map(&mut instance["with"]);
        }
    }
    // Exclude diagnostic previews before merging identical digests in the inventory. A preview
    // must never supply the placement or metadata for a recorded export artifact.
    project_inventory(root, &plan, &observed.events, Vec::new(), false)
}

fn verify_inventory(root: &Path, mut snapshot: Snapshot) -> io::Result<Snapshot> {
    for candidate in snapshot.candidates.values_mut() {
        candidate.artifact.available = candidate
            .paths
            .iter()
            .any(|path| verified_file(root, path, &candidate.artifact).is_ok());
        candidate.artifact.url = candidate
            .artifact
            .available
            .then(|| format!("/api/artifacts/{}", candidate.artifact.digest));
        snapshot.document.artifacts.push(candidate.artifact.clone());
    }
    if snapshot
        .document
        .artifacts
        .iter()
        .any(|artifact| !artifact.available)
    {
        snapshot.document.warnings.push("Some recorded files are unavailable in this run folder. This viewer does not open a project cache.".into());
    }
    snapshot.document.warnings.sort();
    snapshot.document.warnings.dedup();
    Ok(snapshot)
}

/// Loads records and artifact references without opening artifact bytes. An artifact request
/// uses this inventory, then validates only its selected digest through `open_artifact`.
pub(crate) fn read_inventory(root: &Path) -> io::Result<Snapshot> {
    Ok(with_reviewed_artifacts(
        root,
        read_recorded_inventory(root)?,
    ))
}

/// Catalog state and layout use the recorded projection without reading review payloads.
pub(crate) fn read_recorded_inventory(root: &Path) -> io::Result<Snapshot> {
    let path = confined_file(root, "plan.json")?;
    let plan = parse_json(&std::fs::read_to_string(path)?)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "plan.json is not valid JSON"))?;
    if !matches!(text(&plan, "kind"), Some("fx-graph-v1" | "fx-graph-v2"))
        || plan.get("workflow").and_then(|w| text(w, "id")).is_none()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "folder has no supported FX plan",
        ));
    }
    let mut warnings = Vec::new();
    let events = match confined_file(root, "events.jsonl") {
        Ok(path) => {
            let bytes = std::fs::read(&path)?;
            if bytes.last().is_some_and(|b| *b != b'\n') {
                warnings.push("An unfinished event tail is ignored until it is complete.".into());
            }
            let events = grida_fx_runtime::events::read_events_tolerant(&path)?;
            let whole_lines = bytes
                .split_inclusive(|b| *b == b'\n')
                .filter(|line| {
                    line.last() == Some(&b'\n') && !line.iter().all(u8::is_ascii_whitespace)
                })
                .count();
            if events.len() < whole_lines {
                warnings.push(
                    "The event log contains an unreadable line; only its readable prefix is shown."
                        .into(),
                );
            }
            events
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error),
    };
    let mut snapshot = project_inventory(root, &plan, &events, warnings, true)?;
    if snapshot.document.state == "unfinished"
        && grida_fx_runtime::observation::is_pausing(root, &events)
    {
        snapshot.document.state = "pausing".into();
    }
    Ok(snapshot)
}

fn with_reviewed_artifacts(root: &Path, mut snapshot: Snapshot) -> Snapshot {
    // The runner emits node_started before it publishes the durable request. An exit
    // before its subsequent waiting_request event still leaves a reviewable request.
    let review_steps = snapshot
        .document
        .nodes
        .iter()
        .filter(|node| {
            is_waiting_step(node.uses.as_deref()) && snapshot.recorded.started.contains(&node.id)
        })
        .map(|node| node.id.as_str())
        .collect::<BTreeSet<_>>();
    if !review_steps.is_empty() {
        match grida_fx_runtime::waiting::list(root) {
            Ok(requests) => {
                for request in requests {
                    if !review_steps.contains(request.spec.step.as_str()) {
                        continue;
                    }
                    collect_object(
                        &json!({"show": request.spec.show}),
                        Some(Placement::Value(root)),
                        &mut snapshot.candidates,
                    );
                    if let Some(choices) = request.spec.choices {
                        collect_object(
                            &json!(choices),
                            Some(Placement::Value(root)),
                            &mut snapshot.candidates,
                        );
                    }
                }
            }
            Err(_) => snapshot
                .document
                .warnings
                .push("Reviewed values cannot be read from the run's waiting records.".into()),
        }
    }
    snapshot
}

fn project_inventory(
    root: &Path,
    plan: &Value,
    events: &[Value],
    mut warnings: Vec<String>,
    include_attempt_previews: bool,
) -> io::Result<Snapshot> {
    let steps = plan
        .get("steps")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let types = plan
        .get("types")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut nodes: Vec<Node> = plan
        .get("instances")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|instance| text(instance, "state") != Some("absent"))
        .filter_map(|instance| node(instance, &steps, &types))
        .collect();
    let mut scopes = plan.get("scopes").cloned();
    let mut notes = crate::notes::Captured::from_plan(plan, &mut warnings);
    let mut values = crate::values::Captured::from_plan(plan, &mut warnings);
    let mut node_interfaces = None;
    let mut recorded = Recorded::default();
    // The latest scopes_updated `instances` and `pending`, and every listing recorded; borrowed
    // until the loop ends, so each listed entry is cloned once.
    let (mut newest_instances, mut newest_pending) = (None, None);
    let mut listings: Vec<&Vec<Value>> = Vec::new();
    let mut waits: Vec<&Vec<Value>> = Vec::new();
    let mut planned_phases = BTreeSet::new();
    let mut state = "planned".to_string();
    let mut recorded_run_name = None;
    let mut saw_first_start = false;
    let mut skip_reasons = BTreeMap::<String, Value>::new();
    let mut stand_in = plan.get("stand_in") == Some(&Value::Bool(true));
    let mut charged = None;
    let mut outputs = json!({});
    let mut candidates = BTreeMap::new();
    let mut attempt_previews = BTreeMap::new();
    let mut attempt_preview_files = BTreeMap::new();
    // Each invocation's recorded start, which dates its events' offset_ms.
    let mut invocation_starts = BTreeMap::new();
    // Each invocation's latest offset_ms, and the last record, which time the run.
    let mut spans: BTreeMap<&str, u64> = BTreeMap::new();
    let mut last_record = None;
    for current in &nodes {
        collect_object(&current.parameters, None, &mut candidates);
    }
    for event in events {
        if text(event, "kind") != Some("fx-run-events-v1") {
            warnings.push("An unsupported event kind was ignored.".into());
            continue;
        }
        if let (Some(expected), Some(recorded)) = (text(plan, "plan"), text(event, "plan"))
            && expected != recorded
        {
            warnings.push("An event for another plan was ignored.".into());
            continue;
        }
        // The record's invocation and offset, which time the run and the waits.
        let stamp =
            text(event, "invocation_id").zip(event.get("offset_ms").and_then(Value::as_u64));
        if let Some((invocation, offset)) = stamp {
            let span = spans.entry(invocation).or_default();
            *span = (*span).max(offset);
            last_record = Some(event);
        }
        match text(event, "event") {
            Some("scopes_updated") => {
                notes.capture(event.get("notes"), &mut warnings);
                values.capture(event, &mut warnings);
                // A current display snapshot replaces earlier absent-instance causes. Older
                // snapshots lacking the optional map cannot preserve a newer stale cause.
                skip_reasons = event
                    .get("skip_reasons")
                    .and_then(Value::as_object)
                    .into_iter()
                    .flatten()
                    .filter_map(|(id, reason)| {
                        skip_reason(Some(reason)).map(|reason| (id.clone(), reason))
                    })
                    .collect();
                scopes = Some(event.get("scopes").cloned().unwrap_or(Value::Null));
                node_interfaces = Some(
                    event
                        .get("node_interface_bindings")
                        .cloned()
                        .unwrap_or(Value::Null),
                );
                (newest_instances, newest_pending) = super::scopes::expansion(event, &mut warnings);
                listings.extend(newest_instances);
                waits.extend(newest_pending.and_then(Value::as_array));
            }
            Some("phase_planned") => {
                if let Some(phase) = event.get("phase").and_then(Value::as_u64) {
                    planned_phases.insert(phase);
                }
            }
            Some("run_started") => {
                if let (Some(invocation), Some(start)) = (
                    text(event, "invocation_id"),
                    text(event, "started_at")
                        .and_then(|time| chrono::DateTime::parse_from_rfc3339(time).ok()),
                ) {
                    invocation_starts.insert(invocation, start.to_utc());
                }
                // A new invocation leaves every earlier wait behind (spec/store.md §8).
                for current in &mut nodes {
                    current.end_waits();
                    current.skip_reason = None;
                }
                skip_reasons.clear();
                if !saw_first_start {
                    recorded_run_name = text(event, "name")
                        .filter(|name| super::service::safe_name(name))
                        .map(str::to_owned);
                    saw_first_start = true;
                }
                state = "unfinished".into();
                charged = event.get("charged_usd").and_then(Value::as_f64);
                outputs = json!({});
                stand_in |= event.get("stand_in") == Some(&Value::Bool(true));
            }
            Some("budget_settled") => {
                // The event records this call's booked charge; run_started supplies the
                // prior-invocation baseline. Absent older baseline evidence stays unknown.
                if let (Some(total), Some(settled)) =
                    (charged, event.get("charged_usd").and_then(Value::as_f64))
                {
                    charged = Some(total + settled);
                }
            }
            Some("call_attempt_failed") if include_attempt_previews => {
                if let Some((id, preview)) = attempt_preview(event) {
                    let digest = preview.digest.clone();
                    attempt_previews.insert(id, digest.clone());
                    attempt_preview_files.insert(digest, preview);
                }
            }
            Some(event_name @ ("run_finished" | "run_paused")) => {
                state = if event_name == "run_paused" {
                    "paused"
                } else if event.get("incomplete") == Some(&Value::Bool(true))
                    && event
                        .get("awaiting")
                        .and_then(Value::as_array)
                        .is_some_and(|ids| !ids.is_empty())
                {
                    "awaiting"
                } else if event.get("ok") == Some(&Value::Bool(true)) {
                    "succeeded"
                } else {
                    "failed"
                }
                .into();
                charged = event.get("charged_usd").and_then(Value::as_f64);
                outputs = object(event.get("outputs"));
                collect_object(&outputs, Some(Placement::Outputs), &mut candidates);
            }
            Some("run_cancelled") => {
                state = "cancelled".into();
                charged = event.get("charged_usd").and_then(Value::as_f64);
                outputs = json!({});
            }
            Some("waiting_request") => {
                let state = match text(event, "request_status") {
                    Some("pending") => "awaiting",
                    Some("answered" | "expired") => "running",
                    _ => continue,
                };
                if let Some(current) = nodes
                    .iter_mut()
                    .find(|node| Some(node.id.as_str()) == text(event, "id"))
                {
                    current.review_outcome = None;
                    current.state = state.into();
                }
            }
            Some(name @ ("node_started" | "node_finished" | "node_failed" | "node_skipped")) => {
                let Some(id) = text(event, "id") else {
                    continue;
                };
                let index = if let Some(index) = nodes.iter().position(|entry| entry.id == id) {
                    index
                } else if let Some(entry) = node(event, &steps, &types) {
                    nodes.push(entry);
                    nodes.len() - 1
                } else {
                    continue;
                };
                recorded.started.insert(id.to_string());
                let current = &mut nodes[index];
                // An actual node event supersedes display-only absent-instance evidence.
                skip_reasons.remove(id);
                current.skip_reason = None;
                // A plan instance's own step and take stay; a node only the run knows takes
                // them from its start.
                if current.step.is_none() {
                    current.step = text(event, "step").map(str::to_string);
                }
                if current.take.is_none() {
                    current.take = takes(event.get("take"));
                }
                // Runtime evidence is authoritative even when a dynamically-created node
                // failed or was blocked before dispatch. Absence preserves older records.
                if let Some(uses) = text(event, "uses") {
                    current.uses = Some(uses.to_string());
                }
                current.review_outcome = review_outcome(current.uses.as_deref(), name, event);
                if let Some(routes) = super::values::routes(event.get("routes")) {
                    current.routes = Some(routes);
                }
                if let Some(routing) = super::values::routing(event.get("routing")) {
                    current.routing = Some(routing);
                }
                if let Some(ports) = event.get("ports").filter(|v| v.is_object()) {
                    current.ports = Some(ports.clone());
                }
                if let Some(preview) = preview(event.get("preview")) {
                    current.preview = Some(preview);
                }
                if let Some(bindings) = event.get("bindings").filter(|v| v.is_array()) {
                    current.bindings = Some(bindings.clone());
                }
                if let Some(needs) = event.get("needs") {
                    current.needs = Some(strings(Some(needs)));
                }
                if let Some(judges) = event.get("judges") {
                    current.judges = Some(judges.clone());
                }
                if let Some(reads) = event.get("reads") {
                    current.reads = strings(Some(reads));
                }
                if let Some(parameters) = event.get("with") {
                    current.parameters = object(Some(parameters));
                    collect_object(&current.parameters, None, &mut candidates);
                }
                match name {
                    "node_started" => {
                        current.state = "running".into();
                        current.error = None;
                        current.diagnostic = None;
                        current.cache = None;
                        current.outputs = json!({});
                        current.duration_ms = None;
                        current.started_at = dated(&invocation_starts, event);
                        current.waited_ms = None;
                        current.waited.clear();
                        if let Some(path) = text(event, "path") {
                            current.path = path.into();
                        }
                        current.uses = text(event, "uses")
                            .map(str::to_string)
                            .or(current.uses.take());
                        current.reads = strings(event.get("reads"));
                        current.parameters = object(event.get("with"));
                    }
                    "node_finished" => {
                        current.state = "succeeded".into();
                        current.outputs = object(event.get("outputs"));
                        current.cache = text(event, "cache").map(str::to_string);
                        current.error = None;
                        current.diagnostic = None;
                        let placed_step = step_folder(&current.path, &takes_of_id(&current.id));
                        collect_object(
                            &current.outputs,
                            Some(Placement::Step(&placed_step)),
                            &mut candidates,
                        );
                    }
                    _ => {
                        current.state = if name == "node_failed" {
                            "failed"
                        } else {
                            "skipped"
                        }
                        .into();
                        current.outputs = json!({});
                        current.cache = None;
                        current.diagnostic = event.get("diagnostic").cloned();
                        current.error = text(event, "error")
                            .filter(|s| !s.is_empty())
                            .or_else(|| text(event, "reason"))
                            .map(str::to_string);
                        if name == "node_skipped" {
                            current.skip_reason = skip_reason(event.get("skip_reason"));
                        }
                    }
                }
                if name != "node_started" {
                    current.duration_ms = event.get("duration_ms").and_then(Value::as_u64);
                }
                // A start or an end leaves any wait behind; an ended start keeps how long it
                // waited.
                current.end_waits();
            }
            Some("node_retry") => {
                // A new attempt leaves its step's waits behind (spec/store.md §8).
                if let Some(current) =
                    text(event, "id").and_then(|id| nodes.iter_mut().find(|entry| entry.id == id))
                {
                    current.review_outcome = None;
                    current.end_waits();
                }
            }
            Some(name @ ("call_waiting" | "call_admitted")) => {
                // Only the start in progress waits for a route (spec/store.md §8).
                let Some(current) = text(event, "id")
                    .and_then(|id| nodes.iter_mut().find(|entry| entry.id == id))
                    .filter(|entry| matches!(entry.state.as_str(), "running" | "waiting"))
                else {
                    continue;
                };
                let call = text(event, "call").map(str::to_string);
                if name == "call_waiting" {
                    current.waits.entry(call).or_insert_with(|| Wait {
                        route: text(event, "route").map(str::to_string),
                        since: dated(&invocation_starts, event),
                        at: stamp.map(|(invocation, offset)| (invocation.into(), offset)),
                    });
                } else if let Some(wait) = current.waits.shift_remove(&call) {
                    // An admission of no open wait closes nothing.
                    current.admit(wait, stamp);
                }
                current.show_waits();
            }
            _ => {}
        }
    }
    if state == "paused" {
        for current in &mut nodes {
            if matches!(current.state.as_str(), "running" | "waiting") {
                current.state = "pending".into();
                current.end_waits();
            }
        }
    } else if matches!(state.as_str(), "succeeded" | "failed" | "cancelled") {
        for current in &mut nodes {
            if matches!(current.state.as_str(), "running" | "waiting") {
                current.state = "failed".into();
                current.end_waits();
                current.error = Some("The run ended before this step finished.".into());
                current.interrupted = true;
            } else if current.state == "pending" {
                current.state = "skipped".into();
            }
            if current.state == "skipped" && current.skip_reason.is_none() {
                current.skip_reason = skip_reasons.get(&current.id).cloned();
                if current.skip_reason.is_some() && !recorded.started.contains(&current.id) {
                    // Initial plan prose describes a possibility (for example, "only if the
                    // previous take is rejected"), not the recorded final decision.
                    current.error = None;
                }
            }
        }
    }
    if let Some(bindings) = &node_interfaces {
        for node in &mut nodes {
            // A complete snapshot supersedes earlier plan metadata, including empty arrays.
            node.interface_bindings = bindings.get(&node.id).cloned();
        }
    }
    // An id keeps the entry of the newest listing that names it.
    for entry in listings.iter().rev().copied().flatten() {
        if let Some(id) = text(entry, "id")
            && !recorded.listed.contains_key(id)
        {
            recorded.listed.insert(id.to_string(), entry.clone());
        }
    }
    for entry in waits.iter().rev().copied().flatten() {
        if let Some(path) = text(entry, "path")
            && !recorded.waited.contains_key(path)
        {
            recorded.waited.insert(path.to_string(), entry.clone());
        }
    }
    recorded.instances = newest_instances.cloned();
    let recorded_pending = newest_pending.cloned();
    // The newest listing names what the plan and the start events did not.
    if let Some(listing) = &recorded.instances {
        let newest: BTreeMap<_, _> = listing
            .iter()
            .filter_map(|entry| Some((text(entry, "id")?, entry)))
            .collect();
        for current in &mut nodes {
            let Some(entry) = newest.get(current.id.as_str()) else {
                continue;
            };
            if current.step.is_none() {
                current.step = text(entry, "step").map(str::to_string);
            }
            if current.take.is_none() {
                current.take = takes(entry.get("take"));
            }
            if current.key.is_none() {
                current.key = Some(text(entry, "key").map(str::to_string));
            }
        }
    }
    recorded.scopes = super::scopes::project_run(
        scopes,
        node_interfaces.as_ref(),
        plan,
        &mut nodes,
        &mut warnings,
    );
    let node_ids: BTreeSet<_> = nodes.iter().map(|node| node.id.clone()).collect();
    for node in &mut nodes {
        node.attempt_preview = attempt_previews.remove(node.id.as_str());
        if node.state != "skipped"
            || node.skip_reason.as_ref().is_some_and(|reason| {
                reason["sources"].as_array().is_none_or(|sources| {
                    sources
                        .iter()
                        .any(|source| source.as_str().is_none_or(|id| !node_ids.contains(id)))
                })
            })
        {
            node.skip_reason = None;
        }
    }
    let scopes = recorded.scopes.clone().map(|mut scopes| {
        super::scopes::retain_nodes(&mut scopes, &nodes);
        scopes
    });
    let pending = recorded_pending.or_else(|| {
        // An older record: the plan's repeats whose phase has not been planned yet.
        let unplanned: Vec<Value> = plan
            .get("pending")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|entry| {
                entry
                    .get("phase")
                    .and_then(Value::as_u64)
                    .is_some_and(|phase| !planned_phases.contains(&phase))
            })
            .cloned()
            .collect();
        super::scopes::valid_pending(Value::Array(unplanned))
    });
    let (value_views, value_links) = values.project(scopes.as_ref(), &nodes);
    for view in value_views
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(data) = view.get("data") {
            collect_object(
                &json!({"value":data}),
                Some(Placement::Value(root)),
                &mut candidates,
            );
        }
    }
    // Ordinary placements and metadata take precedence over a failed attempt with the same bytes.
    for (digest, preview) in attempt_preview_files {
        let Some(path) = attempt_preview_path(&digest) else {
            continue;
        };
        let candidate = candidates.entry(digest).or_insert_with(|| Candidate {
            artifact: Artifact {
                digest: preview.digest,
                kind: preview.kind,
                name: preview.name,
                size: preview.size,
                available: false,
                url: None,
            },
            paths: Vec::new(),
        });
        candidate.paths.push(path);
    }
    warnings.sort();
    warnings.dedup();
    let workflow = plan.get("workflow").cloned().unwrap_or_else(|| json!({}));
    let document = RunDocument {
        kind: "fx-viewer-run-v1",
        workflow,
        run_name: recorded_run_name.unwrap_or_else(|| {
            root.file_name()
                .map_or_else(|| "Run".into(), |name| name.to_string_lossy().into_owned())
        }),
        state,
        stand_in,
        charged_usd: charged,
        elapsed_ms: last_record.map(|_| spans.values().sum()),
        recorded_at: last_record.and_then(|event| dated(&invocation_starts, event)),
        estimate: plan.get("estimate").cloned().unwrap_or(Value::Null),
        inputs: object(plan.get("inputs")),
        outputs,
        nodes,
        notes: notes.project(scopes.as_ref()),
        value_views,
        value_links,
        scopes,
        pending,
        artifacts: Vec::new(),
        warnings,
    };
    Ok(Snapshot {
        document,
        plan: plan.clone(),
        candidates,
        recorded,
    })
}

fn attempt_preview(event: &Value) -> Option<(&str, FileEntry)> {
    let id = text(event, "id")?;
    let preview = FileEntry::from_value(event.get("attempt_preview")?).ok()?;
    (text(event, "capability") == Some("image.generate")
        && text(event, "outcome") == Some("failed")
        && event.get("retryable") == Some(&Value::Bool(false))
        && preview.kind == "image/png"
        && preview.name == "preview.png"
        && preview.size > 0
        && preview.key.is_none())
    .then_some((id, preview))
}

enum Placement<'a> {
    Step(&'a str),
    Outputs,
    /// Input snapshots are optional display copies, not required execution outputs.
    Value(&'a Path),
}

fn collect_object(
    value: &Value,
    placement: Option<Placement<'_>>,
    inventory: &mut BTreeMap<String, Candidate>,
) {
    let Some(values) = value.as_object() else {
        return;
    };
    for (port, value) in values {
        let mut found = Vec::new();
        collect_files(
            value,
            None,
            &mut found,
            matches!(placement, Some(Placement::Value(_))),
        );
        let one = found.len() == 1;
        for (index, (artifact, key)) in found.into_iter().enumerate() {
            let label = key.map_or_else(|| index.to_string(), |key| keyed_path(&key));
            let path = match placement {
                Some(Placement::Step(step)) => Some(step_file_path(
                    step,
                    port,
                    (!one).then_some(label.as_str()),
                    &artifact.kind,
                )),
                Some(Placement::Outputs) => {
                    let name = if value.get("file").is_some() {
                        port.clone()
                    } else {
                        format!("{port}/{label}")
                    };
                    Some(capped(
                        &format!("outputs/{}", named(&name, &artifact.kind)),
                        &artifact.kind,
                    ))
                }
                Some(Placement::Value(root)) => {
                    let relative = format!("values/{}", artifact.digest);
                    // A failed input snapshot is nonfatal and may retain metadata only.
                    // Existing unsafe entries remain candidates so verified serving/export
                    // explicitly refuses them rather than following a replacement.
                    let directory = std::fs::symlink_metadata(root.join("values"));
                    match directory {
                        // Do not probe a child through an unsafe replacement directory.
                        Ok(metadata) if !metadata.is_dir() => Some(relative),
                        Ok(_) => std::fs::symlink_metadata(root.join(&relative))
                            .is_ok()
                            .then_some(relative),
                        Err(_) => None,
                    }
                }
                None => None,
            };
            let entry = inventory
                .entry(artifact.digest.clone())
                .or_insert_with(|| Candidate {
                    artifact,
                    paths: Vec::new(),
                });
            if let Some(path) = path
                && !entry.paths.contains(&path)
            {
                entry.paths.push(path);
            }
        }
    }
}

fn collect_files(
    value: &Value,
    item_key: Option<&str>,
    files: &mut Vec<(Artifact, Option<String>)>,
    allow_objects: bool,
) {
    if let Some(file) = value.get("file").filter(|file| file.is_object()) {
        let (Some(digest), Some(kind), Some(size)) = (
            text(file, "digest"),
            text(file, "kind"),
            file.get("size").and_then(Value::as_u64),
        ) else {
            return;
        };
        if !is_digest(digest) {
            return;
        }
        files.push((
            Artifact {
                digest: digest.into(),
                kind: kind.into(),
                name: text(file, "name").unwrap_or(digest).into(),
                size,
                available: false,
                url: None,
            },
            text(file, "key")
                .filter(|key| !key.is_empty())
                .or(item_key)
                .map(str::to_string),
        ));
    } else if let Some(items) = value
        .get("object")
        .and_then(Value::as_object)
        .filter(|_| allow_objects)
    {
        for item in items.values() {
            collect_files(item, None, files, allow_objects);
        }
    } else if let Some(items) = value.get("list").and_then(Value::as_array) {
        for item in items {
            collect_files(item, None, files, allow_objects);
        }
    } else if let Some(items) = value.get("collection").and_then(Value::as_array) {
        for item in items {
            if let Some([key, value]) = item.as_array().map(Vec::as_slice) {
                collect_files(value, key.as_str(), files, allow_objects);
            }
        }
    }
}
