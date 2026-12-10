//! Portable file discovery and private native resolution (spec/files.md).
//!
//! No workflow source is loaded or executed. Artifact lookup shares the verified HTTP
//! inventory; source lookup uses only recorded labels and an explicit native source root.

use crate::{Source, read, service};
use grida_fx_core::value::{digest, is_digest, parse_json};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

const MAX_PLAN_BYTES: u64 = 16 * 1024 * 1024;

/// A safe refusal for the read-only native file API.
#[derive(Debug, Serialize)]
pub struct FileError {
    pub kind: &'static str,
    pub code: &'static str,
    pub message: &'static str,
}

impl FileError {
    fn new(code: &'static str, message: &'static str) -> Self {
        Self {
            kind: "fx-file-error-v1",
            code,
            message,
        }
    }
}

fn invalid_source() -> FileError {
    FileError::new(
        "invalid_source",
        "The selected recorded source cannot be read.",
    )
}

fn not_found() -> FileError {
    FileError::new(
        "not_found",
        "The file target is not recorded in this source.",
    )
}

fn invalid_request() -> FileError {
    FileError::new("invalid_request", "The file reference is malformed.")
}

fn stale_subject() -> FileError {
    FileError::new(
        "stale_subject",
        "The file reference belongs to a different source.",
    )
}

enum RecordedSource {
    Run(PathBuf, Box<read::Snapshot>),
    Plan(Value),
}

impl RecordedSource {
    fn open(path: &Path) -> Result<Self, FileError> {
        let path = path.canonicalize().map_err(|_| invalid_source())?;
        if path.is_dir() {
            let snapshot = read::read_inventory(&path).map_err(|_| invalid_source())?;
            Ok(Self::Run(path, Box::new(snapshot)))
        } else {
            let file = fs::File::open(path).map_err(|_| invalid_source())?;
            if file.metadata().map_err(|_| invalid_source())?.len() > MAX_PLAN_BYTES {
                return Err(invalid_source());
            }
            let mut bytes = String::new();
            file.take(MAX_PLAN_BYTES + 1)
                .read_to_string(&mut bytes)
                .map_err(|_| invalid_source())?;
            if bytes.len() as u64 > MAX_PLAN_BYTES {
                return Err(invalid_source());
            }
            let graph = parse_json(&bytes).map_err(|_| invalid_source())?;
            crate::plan_source(graph.clone()).map_err(|_| invalid_source())?;
            Ok(Self::Plan(graph))
        }
    }

    fn graph(&self) -> &Value {
        match self {
            Self::Run(_, snapshot) => &snapshot.plan,
            Self::Plan(graph) => graph,
        }
    }

    fn list(&self, instance: Option<&str>, prefix: Option<&str>) -> Result<Value, FileError> {
        match self {
            Self::Run(_, snapshot) => inventory(&snapshot.plan, Some(snapshot), instance, prefix),
            Self::Plan(graph) => list_plan(graph, instance),
        }
    }
}

/// Enumerates known file targets in an existing run folder or saved graph JSON file.
pub fn list(path: &Path, instance: Option<&str>) -> Result<Value, FileError> {
    RecordedSource::open(path)?.list(instance, None)
}

/// A recorded artifact and its verified native path.
pub struct VerifiedArtifact {
    pub target: Value,
    pub local_path: PathBuf,
}

/// Resolves the selected artifact digests against a single snapshot of an exact run.
pub fn resolve_run_artifacts<'a>(
    path: &Path,
    digests: impl IntoIterator<Item = &'a str>,
) -> Result<BTreeMap<String, VerifiedArtifact>, FileError> {
    let mut resolved = BTreeMap::new();
    let digests: BTreeSet<_> = digests.into_iter().collect();
    if digests.is_empty() {
        return Ok(resolved);
    }
    let RecordedSource::Run(root, snapshot) = RecordedSource::open(path)? else {
        return Err(invalid_source());
    };
    for digest in digests {
        if !is_digest(digest) {
            return Err(invalid_request());
        }
        let (_, artifact, local_path) = snapshot
            .open_artifact_with_path(&root, digest)
            .map_err(|_| not_found())?;
        let target = artifact_target(&artifact, None).ok_or_else(not_found)?;
        resolved.insert(digest.to_owned(), VerifiedArtifact { target, local_path });
    }
    Ok(resolved)
}

/// The shared, portable inventory for a hosted run. `prefix` is its scoped HTTP route prefix.
pub(crate) fn list_run(
    root: &Path,
    instance: Option<&str>,
    prefix: Option<&str>,
) -> Result<Value, FileError> {
    let snapshot = read::read_inventory(root).map_err(|_| invalid_source())?;
    inventory(&snapshot.plan, Some(&snapshot), instance, prefix)
}

/// The shared, portable inventory for a materialized plan.
pub(crate) fn list_plan(graph: &Value, instance: Option<&str>) -> Result<Value, FileError> {
    inventory(graph, None, instance, None)
}

fn inventory(
    graph: &Value,
    snapshot: Option<&read::Snapshot>,
    instance: Option<&str>,
    prefix: Option<&str>,
) -> Result<Value, FileError> {
    let instances: Vec<Value> = match snapshot {
        Some(snapshot) => snapshot
            .document
            .nodes
            .iter()
            .map(|node| {
                json!({
                    "id": node.id,
                    "uses": node.uses,
                    "with": node.parameters,
                    "outputs": node.outputs,
                    "attempt_preview": node.attempt_preview,
                })
            })
            .collect(),
        None => graph["instances"].as_array().cloned().unwrap_or_default(),
    };
    if instance.is_some_and(|id| !instances.iter().any(|node| node["id"] == id)) {
        return Err(FileError::new(
            "not_found",
            "The recorded instance does not exist in this source.",
        ));
    }
    let mut files = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push = |target: Value, role: &str, owner: Option<&str>, scope: Option<&str>| {
        let mut descriptor = json!({"target":target,"role":role});
        if let Some(id) = owner {
            descriptor["instance_id"] = json!(id);
        }
        if let Some(id) = scope {
            descriptor["scope_id"] = json!(id);
        }
        if seen.insert(descriptor.to_string()) {
            files.push(descriptor);
        }
    };
    if let Some(target) = source_target(graph["workflow"]["file"].as_str(), None, None) {
        push(target, "workflow", None, None);
    }
    let scopes = snapshot
        .and_then(|s| s.document.scopes.as_ref())
        .or_else(|| graph.get("scopes"))
        .and_then(Value::as_array);
    if let Some(scopes) = scopes {
        for scope in scopes {
            if scope["kind"] != "workflow" {
                continue;
            }
            if let Some(id) = instance
                && !scope["nodes"]
                    .as_array()
                    .is_some_and(|nodes| nodes.iter().any(|node| node == id))
            {
                continue;
            }
            if let Some(target) = source_target(scope["source"].as_str(), None, None) {
                push(target, "workflow", None, scope["id"].as_str());
            }
        }
    }
    if instance.is_none() {
        let notes = snapshot
            .and_then(|snapshot| snapshot.document.notes.as_ref())
            .or_else(|| graph.get("notes"))
            .and_then(Value::as_array);
        for note in notes.into_iter().flatten() {
            if let Some(target) = source_target(
                note["source"]["path"].as_str(),
                None,
                note["source"]["digest"].as_str(),
            ) {
                // Note file labels are authored in the selected workflow home's registry,
                // just as declared project resources are; no source package is guessed.
                push(target, "resource", None, note["scope_id"].as_str());
            }
        }
    }
    let artifacts: BTreeMap<String, Value> = snapshot.map_or_else(BTreeMap::new, |snapshot| {
        snapshot
            .inventory()
            .into_iter()
            .filter_map(|(artifact, placed)| {
                let url = prefix
                    .filter(|_| placed)
                    .map(|prefix| format!("{prefix}/api/artifacts/{}", artifact.digest));
                artifact_target(&artifact, url).map(|target| (artifact.digest, target))
            })
            .collect()
    });
    let mut attributed_artifacts = BTreeSet::new();
    for node in &instances {
        let Some(id) = node["id"].as_str() else {
            continue;
        };
        if instance.is_some_and(|wanted| wanted != id) {
            continue;
        }
        let mut digests = BTreeSet::new();
        file_digests(&node["with"], &mut digests);
        file_digests(&node["outputs"], &mut digests);
        if let Some(digest) = node["attempt_preview"].as_str() {
            digests.insert(digest.to_string());
        }
        for digest in digests {
            if let Some(target) = artifacts.get(&digest) {
                push(target.clone(), "artifact", Some(id), None);
                attributed_artifacts.insert(digest);
            }
        }
        let Some(uses) = node["uses"].as_str() else {
            continue;
        };
        let ty = &graph["types"][uses];
        let module = ty["identity"]
            .as_str()
            .or(Some(uses))
            .and_then(module_selector);
        let source_files = ty["source"]["files"].as_object();
        if let Some((path, symbol)) = module {
            let digest = source_files
                .and_then(|files| files.get(path))
                .and_then(Value::as_str);
            if let Some(target) = source_target(Some(path), Some(symbol), digest) {
                push(target, "node", Some(id), None);
            }
        }
        for (member, role) in [("files", "source"), ("resources", "resource")] {
            if let Some(entries) = ty["source"][member].as_object() {
                for (path, value) in entries {
                    if let Some(target) = source_target(Some(path), None, value.as_str()) {
                        push(target, role, Some(id), None);
                    }
                }
            }
        }
    }
    if instance.is_none() {
        for (digest, target) in artifacts {
            if !attributed_artifacts.contains(&digest) {
                push(target, "artifact", None, None);
            }
        }
    }
    Ok(json!({"kind":"fx-files-v1","files":files}))
}

fn artifact_target(artifact: &crate::Artifact, url: Option<String>) -> Option<Value> {
    let target = json!({"kind":"artifact","artifact":{
        "digest":artifact.digest,"kind":artifact.kind,
        "name":portable_name(&artifact.name, &artifact.digest),
        "size":artifact.size,"url":url,
    }});
    valid_target(&target).then_some(target)
}

fn file_digests(value: &Value, digests: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            if let Some(file) = map.get("file").filter(|value| value.is_object()) {
                if let Some(digest) = file["digest"].as_str().filter(|digest| is_digest(digest)) {
                    digests.insert(digest.to_owned());
                }
            } else if !(map.len() == 1 && map.contains_key("value")) {
                for value in map.values() {
                    file_digests(value, digests);
                }
            }
        }
        Value::Array(items) => {
            for value in items {
                file_digests(value, digests);
            }
        }
        _ => {}
    }
}

fn module_selector(value: &str) -> Option<(&str, &str)> {
    let (path, attribute) = value.split_once('#')?;
    let path = path.strip_prefix("./").unwrap_or(path);
    let attribute = attribute.split('@').next()?;
    (portable_path(path) && identifier(attribute)).then_some((path, attribute))
}

fn source_target(
    source: Option<&str>,
    symbol: Option<&str>,
    recorded_digest: Option<&str>,
) -> Option<Value> {
    let source = source?;
    let (source, symbol) = if symbol.is_none()
        && let Some((path, function)) = source.rsplit_once(':')
        && identifier(function)
        && matches!(
            Path::new(path).extension().and_then(|value| value.to_str()),
            Some("py" | "ts" | "mts" | "js" | "mjs")
        ) {
        (path, Some(function))
    } else {
        (source, symbol)
    };
    if !portable_path(source) || symbol.is_some_and(|symbol| !identifier(symbol)) {
        return None;
    }
    let mut target = json!({"kind":"source","source":source});
    if let Some(symbol) = symbol {
        target["symbol"] = json!(symbol);
    }
    if let Some(digest) = recorded_digest.filter(|digest| is_digest(digest)) {
        target["recorded_digest"] = json!(digest);
    }
    Some(target)
}

fn portable_path(value: &str) -> bool {
    !value.is_empty()
        && !value.chars().any(char::is_control)
        && !value.contains(['\\', ':'])
        && value
            .split('/')
            .all(|part| !matches!(part, "" | "." | ".."))
        && !value.starts_with('/')
}

fn identifier(value: &str) -> bool {
    let mut bytes = value.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn portable_name<'a>(name: &'a str, fallback: &'a str) -> &'a str {
    if name.chars().any(char::is_control)
        || name.starts_with(['/', '\\'])
        || name
            .get(..5)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("file:"))
        || (name.as_bytes().get(1) == Some(&b':') && name.as_bytes()[0].is_ascii_alphabetic())
    {
        fallback
    } else {
        name
    }
}

fn file_url(value: &Value) -> bool {
    if value.is_null() {
        return true;
    }
    let Some(value) = value.as_str() else {
        return false;
    };
    if value.contains(['\\', '?', '#']) || value.chars().any(char::is_control) {
        return false;
    }
    if value.starts_with('/') {
        return !value.starts_with("//");
    }
    let Ok(url) = value.parse::<axum::http::Uri>() else {
        return false;
    };
    matches!(url.scheme_str(), Some("http" | "https"))
        && url
            .authority()
            .is_some_and(|authority| !authority.as_str().contains('@'))
}

fn valid_target(target: &Value) -> bool {
    let Some(object) = target.as_object() else {
        return false;
    };
    match target["kind"].as_str() {
        Some("source") => {
            object.keys().all(|key| {
                matches!(
                    key.as_str(),
                    "kind" | "source" | "symbol" | "recorded_digest"
                )
            }) && target["source"].as_str().is_some_and(portable_path)
                && target
                    .get("symbol")
                    .is_none_or(|value| value.as_str().is_some_and(identifier))
                && target
                    .get("recorded_digest")
                    .is_none_or(|value| value.as_str().is_some_and(is_digest))
        }
        Some("artifact") => {
            let Some(artifact) = target["artifact"].as_object() else {
                return false;
            };
            object.len() == 2
                && artifact.len() == 5
                && target["artifact"]["digest"].as_str().is_some_and(is_digest)
                && target["artifact"]["kind"]
                    .as_str()
                    .is_some_and(|kind| !kind.is_empty() && !kind.chars().any(char::is_control))
                && target["artifact"]["name"]
                    .as_str()
                    .is_some_and(|name| portable_name(name, "") == name)
                && target["artifact"]["size"]
                    .as_u64()
                    .is_some_and(|size| size <= 9_007_199_254_740_991)
                && file_url(&target["artifact"]["url"])
        }
        _ => false,
    }
}

/// Resolves one exact portable reference against an explicitly bound native source.
pub fn resolve(
    path: &Path,
    reference: &Value,
    project: Option<&Path>,
    source_root: Option<&Path>,
) -> Result<Value, FileError> {
    let requested = requested_target(reference)?;
    let subject = &reference["subject"];
    let source = RecordedSource::open(path)?;
    validate_subject(&source, subject)?;
    if let Some(entry) = ServiceEntryReference::read(subject)? {
        let root = project
            .and_then(|path| path.canonicalize().ok())
            .ok_or_else(stale_subject)?;
        if digest(&json!(["fx-local-project-v1", root])) != entry.project_id {
            return Err(stale_subject());
        }
        let matches = match &source {
            RecordedSource::Run(run, _) => service::matches_run_entry(&root, entry.id, run),
            RecordedSource::Plan(graph) => service::matches_plan_entry(&root, entry.id, graph),
        };
        if !matches.unwrap_or(false) {
            return Err(stale_subject());
        }
    }
    resolve_target(&source, requested, project, source_root)
}

/// Resolves one portable file reference against its exact registered service entry. The caller
/// supplies its local project binding. This reads the catalog directly without running a service.
pub fn resolve_service_entry(
    project: &Path,
    reference: &Value,
    source_root: Option<&Path>,
) -> Result<Value, FileError> {
    let requested = requested_target(reference)?;
    let subject = &reference["subject"];
    let entry = ServiceEntryReference::read(subject)?.ok_or_else(invalid_request)?;
    let catalog = service::Catalog::locate(project).map_err(|_| stale_subject())?;
    if catalog.project_id() != entry.project_id {
        return Err(stale_subject());
    }
    let source = match catalog
        .source(entry.id, entry.route_kind)
        .map_err(|_| stale_subject())?
    {
        Source::Run(path) => RecordedSource::open(&path)?,
        Source::Plan(graph) => RecordedSource::Plan(std::sync::Arc::unwrap_or_clone(graph)),
    };
    validate_subject(&source, subject)?;
    resolve_target(&source, requested, Some(project), source_root)
}

fn requested_target(reference: &Value) -> Result<&Value, FileError> {
    if reference.as_object().is_none_or(|object| {
        object.len() != 2 || !object.contains_key("subject") || !object.contains_key("target")
    }) || !valid_target(&reference["target"])
    {
        return Err(invalid_request());
    }
    Ok(&reference["target"])
}

fn resolve_target(
    source: &RecordedSource,
    requested: &Value,
    project: Option<&Path>,
    source_root: Option<&Path>,
) -> Result<Value, FileError> {
    let inventory = source.list(None, None)?;
    let matching: Vec<_> = inventory["files"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|descriptor| &descriptor["target"])
        .filter(|target| same_target(target, requested))
        .collect();
    let target = if let Some(target) = matching.iter().copied().find(|target| *target == requested)
    {
        target.clone()
    } else {
        let Some(target) = matching.first() else {
            return Err(not_found());
        };
        if matching.iter().any(|other| other != target) {
            return Err(FileError::new(
                "invalid_request",
                "The file reference matches more than one recorded source target.",
            ));
        }
        (*target).clone()
    };
    let (local_path, source_match, reason) = match target["kind"].as_str() {
        Some("artifact") => {
            let digest = target["artifact"]["digest"]
                .as_str()
                .ok_or_else(invalid_request)?;
            match source {
                RecordedSource::Run(root, snapshot) => {
                    match snapshot.open_artifact_with_path(root, digest) {
                        Ok((_, _, path)) => (Some(path), None, None),
                        Err(_) => (None, None, Some("Recorded artifact bytes are unavailable.")),
                    }
                }
                RecordedSource::Plan(_) => {
                    (None, None, Some("A plan has no placed artifact bytes."))
                }
            }
        }
        Some("source") => {
            // A logical package label can collide with a project resource path.
            // Only complete recorded targets establish direct provenance; an
            // identical closure target keeps the namespace ambiguous.
            let provenance: Vec<_> = inventory["files"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|descriptor| descriptor["target"] == target)
                .collect();
            let direct = provenance.iter().any(|descriptor| {
                matches!(
                    descriptor["role"].as_str(),
                    Some("workflow" | "node" | "resource")
                )
            }) && !provenance
                .iter()
                .any(|descriptor| descriptor["role"] == "source");
            resolve_source(&target, project, source_root, direct)
        }
        _ => return Err(invalid_request()),
    };
    Ok(json!({
        "kind":"fx-file-resolution-v1", "target":target,
        "local_path":local_path, "source_match":source_match, "reason":reason,
    }))
}

fn same_target(recorded: &Value, requested: &Value) -> bool {
    if recorded["kind"] != requested["kind"] {
        return false;
    }
    if recorded["kind"] == "artifact" {
        return ["digest", "kind", "size"]
            .iter()
            .all(|key| recorded["artifact"][key] == requested["artifact"][key]);
    }
    recorded["source"] == requested["source"]
        && recorded.get("symbol") == requested.get("symbol")
        && requested
            .get("recorded_digest")
            .is_none_or(|digest| recorded.get("recorded_digest") == Some(digest))
}

fn resolve_source(
    target: &Value,
    project: Option<&Path>,
    source_root: Option<&Path>,
    direct: bool,
) -> (Option<PathBuf>, Option<&'static str>, Option<&'static str>) {
    let unavailable = |reason| (None, Some("unknown"), Some(reason));
    // A closure-only label can be relative to a source package instead of the workflow
    // home. Existing graphs do not record that base. Current project configuration can
    // change or disappear, so it cannot establish a historical label's namespace.
    if !direct && source_root.is_none() {
        return unavailable(
            "The closure source needs an explicit source-root binding for its complete label.",
        );
    }
    let Some(root) = source_root
        .or(project)
        .and_then(|root| root.canonicalize().ok())
    else {
        return unavailable("An explicit local source-root binding is required.");
    };
    let Some(source) = target["source"].as_str() else {
        return unavailable("The recorded source is unavailable.");
    };
    let (mut file, path) = match read::open_confined_file(&root, source) {
        Ok(opened) => opened,
        Err(_) => return unavailable("The current source file is unavailable in the bound root."),
    };
    let Some(expected) = target["recorded_digest"].as_str() else {
        return (Some(path), Some("unknown"), None);
    };
    let Ok(current_digest) = source_digest(&mut file) else {
        return unavailable("The current source file cannot be read.");
    };
    let state = if current_digest == expected {
        "match"
    } else {
        "changed"
    };
    (Some(path), Some(state), None)
}

fn source_digest(file: &mut fs::File) -> io::Result<String> {
    let mut hash = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn validate_subject(source: &RecordedSource, subject: &Value) -> Result<(), FileError> {
    let Some(subject_fields) = subject.as_object() else {
        return Err(invalid_request());
    };
    if subject_fields
        .keys()
        .any(|key| !matches!(key.as_str(), "kind" | "workflow" | "reference"))
    {
        return Err(invalid_request());
    }
    let expected_kind = match source {
        RecordedSource::Run(..) => "run",
        RecordedSource::Plan(_) => "plan",
    };
    if subject["kind"] != expected_kind {
        return Err(stale_subject());
    }
    if let Some(workflow) = subject.get("workflow") {
        if workflow.as_object().is_none_or(|fields| {
            !fields.contains_key("id")
                || fields
                    .keys()
                    .any(|key| !matches!(key.as_str(), "id" | "source"))
        }) {
            return Err(invalid_request());
        }
        let recorded = &source.graph()["workflow"];
        if workflow["id"] != recorded["id"]
            || workflow
                .get("source")
                .is_some_and(|value| recorded.get("file") != Some(value))
        {
            return Err(stale_subject());
        }
    }
    Ok(())
}

struct ServiceEntryReference<'a> {
    project_id: &'a str,
    id: &'a str,
    route_kind: &'static str,
}

impl<'a> ServiceEntryReference<'a> {
    fn read(subject: &'a Value) -> Result<Option<Self>, FileError> {
        let Some(reference) = subject.get("reference") else {
            return Ok(None);
        };
        if reference["kind"] != "service_entry" {
            return Err(stale_subject());
        }
        let (Some(project_id), Some(id), Some(kind)) = (
            reference["project_id"].as_str().filter(|id| is_digest(id)),
            reference["entry_id"].as_str().filter(|id| is_digest(id)),
            reference["entry_kind"].as_str(),
        ) else {
            return Err(invalid_request());
        };
        if reference.as_object().is_none_or(|fields| fields.len() != 4) || subject["kind"] != kind {
            return Err(invalid_request());
        }
        let route_kind = match kind {
            "run" => "runs",
            "plan" => "plans",
            _ => return Err(invalid_request()),
        };
        Ok(Some(Self {
            project_id,
            id,
            route_kind,
        }))
    }
}

#[cfg(test)]
mod tests;
