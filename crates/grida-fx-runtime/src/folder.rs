//! Run folders (spec/store.md §8).
//!
//! ```text
//! <run folder>/
//!   plan.json         fx-graph-v1: the plan the run started from, written once
//!   events.jsonl      fx-run-events-v1 (crate::events)
//!   run.lock          an exclusive OS lock held by the invocation running the folder
//!   files/<step>/<port><suffix>      each succeeded instance's output files
//!   outputs/<name><suffix>           the workflow's declared outputs
//!   attempts/<digest>.png           a failed attempt's preview
//! ```
//!
//! - Where: `--run <folder>` relative to the working directory, else
//!   `<runs>/<workflow id>/<YYYY-MM-DD>-<n>` with the local date when the command starts and the
//!   smallest free `n` from 1 ([`new_folder`]), claimed by making it: two invocations starting at
//!   once never get the same new folder.
//! - [`check_plan`]: a folder whose `plan.json` records another plan digest is refused before
//!   anything runs: `<folder> holds a run of another workflow or other inputs; choose a new
//!   folder` (`<folder>` as the user typed it, or relative to the working directory). The runner
//!   checks it once it holds the lock, so no other invocation can write `plan.json` in between.
//! - [`check_mode`]: right after it, a folder of the other mode is refused (spec/store.md §8,
//!   "Stand-in runs"): `<folder> holds a stand-in run; resume it with --stand-in, or choose a new
//!   folder`, or `<folder> holds a run without a stand-in; resume it without --stand-in, or
//!   choose a new folder`. A folder holds a stand-in run when its `plan.json` says `"stand_in":
//!   true` ([`holds_stand_in`]); a folder without `plan.json` holds nothing yet.
//! - [`RunFolder::lock`]: `run.lock` locked without waiting (`File::try_lock`); held until the
//!   value drops. Refused at once with `another invocation is running <folder>`, and with
//!   `<folder> was removed while this invocation started` when the locked file is no longer the
//!   folder's `run.lock` (a removal took it away). [`RunFolder::lock_existing`] (a resume) never
//!   makes the folder: `<folder> no longer exists`.
//! - [`RunFolder::sweep`]: what a killed invocation left half placed (temporary names) is removed
//!   by the next one that holds the lock.
//! - [`plan_document`]: the graph document `grida-fx expand` prints, with `plan`, `steps` (every
//!   declared step by its path: `{title, description, uses, view, order}`,
//!   [`output::steps_document`]), `inputs` (plain) and
//!   `view_origins` added, plus `takes_file` (the project-relative path of the workflow's takes
//!   file, which `reroll` and `pick` write; spec/store.md §8 records it), and `"stand_in": true`
//!   for a stand-in run only (not part of the plan digest). Written with
//!   `value::write_json` under a temporary name and renamed (`store::atomic_write`), once.
//! - Placing ([`RunFolder::place`]): a hard link to the store's copy, or a copy where linking
//!   fails, under a temporary name in the destination folder (`.<16 hex>.part`, short enough to
//!   fit wherever the final name fits), renamed over the final name; a name that already holds
//!   the same bytes is left alone (compared by size, then by digest).
//! - Names ([`safe_name`], [`keyed_path`], [`named`], [`step_folder`], [`capped`]): store.md §8
//!   "Names"; labels and the "one file or several" rule in [`step_files`] and [`output_files`].
//!
//! Messages name the folder by its label and files by their place in it, never by an absolute
//! path.

use grida_fx_core::kinds::suffix_of_kind;
use grida_fx_core::plan::{Plan, output};
use grida_fx_core::project::Planner;
use grida_fx_core::val::{FileValue, Val};
use grida_fx_core::value::{is_digest, parse_json, write_json};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The private marker connecting a launcher-hosted run to its operation receipt.
pub const HOST_BOUND_MARKER: &str = "host-bound.json";

/// Only an attached engine may expose a marked run or the reserved launcher runs tree.
/// Recognize the tree during initialization too, before the receipt marker is durable.
pub fn is_hosted_run(path: &Path) -> bool {
    path.join(HOST_BOUND_MARKER).symlink_metadata().is_ok()
        || path.ancestors().any(|ancestor| {
            ancestor.file_name().is_some_and(|part| part == "runs")
                && ancestor.parent().is_some_and(|scope| {
                    scope
                        .file_name()
                        .and_then(|part| part.to_str())
                        .is_some_and(is_digest)
                        && scope
                            .parent()
                            .is_some_and(|path| path.ends_with(".fx/launcher"))
                })
        })
}

/// A run folder the invocation holds the lock of.
#[derive(Debug)]
pub struct RunFolder {
    pub path: PathBuf,
    /// How messages name it: as typed, or relative to the working directory.
    pub label: String,
    /// Held, never read: the OS lock lasts while the file is open, and ends with the process.
    #[allow(dead_code)]
    lock: File,
}

/// Why a folder cannot be used: printed as `refused: <message>` (exit 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderRefused(pub String);

impl RunFolder {
    /// Makes the folder (and its parents) when missing and takes its lock.
    pub fn lock(path: &Path, label: &str) -> Result<RunFolder, FolderRefused> {
        std::fs::create_dir_all(path)
            .map_err(|e| FolderRefused(format!("cannot make {label}: {}", reason(&e))))?;
        RunFolder::lock_existing(path, label)
    }

    /// Takes the lock of a folder that must exist already (a resume): a folder removed in the
    /// meantime is refused, never made again.
    pub fn lock_existing(path: &Path, label: &str) -> Result<RunFolder, FolderRefused> {
        // A folder given as a symbolic link is the folder it names.
        if !std::fs::metadata(path).is_ok_and(|meta| meta.is_dir()) {
            return Err(FolderRefused(format!("{label} no longer exists")));
        }
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.join("run.lock"))
            .map_err(|e| FolderRefused(format!("cannot open {label}/run.lock: {}", reason(&e))))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                return Err(FolderRefused(format!(
                    "another invocation is running {label}"
                )));
            }
            Err(TryLockError::Error(e)) => {
                return Err(FolderRefused(format!(
                    "cannot lock {label}/run.lock: {}",
                    reason(&e)
                )));
            }
        }
        // `runs remove` holds the lock while it takes the folder away and unlinks `run.lock`
        // last (spec/store.md §8, "Removing a run"): a lock taken on a file that is no longer the
        // folder's own was taken on a run that is gone.
        if !same_file(&lock, &path.join("run.lock")) {
            return Err(FolderRefused(format!(
                "{label} was removed while this invocation started"
            )));
        }
        Ok(RunFolder {
            path: path.to_path_buf(),
            label: label.to_string(),
            lock,
        })
    }

    pub fn plan_path(&self) -> PathBuf {
        self.path.join("plan.json")
    }

    pub fn events_path(&self) -> PathBuf {
        self.path.join("events.jsonl")
    }

    /// Writes `plan.json` when the folder has none (module doc).
    pub fn write_plan_once(&self, document: &Value) -> std::io::Result<()> {
        let path = self.plan_path();
        if std::fs::symlink_metadata(&path).is_ok() {
            return Ok(());
        }
        crate::store::atomic_write(&path, write_json(document).as_bytes(), false)
    }

    /// Places the store file `source` at `relative` (POSIX, under the folder).
    pub fn place(&self, relative: &str, source: &Path) -> std::io::Result<()> {
        let target = self.inside(relative)?;
        let source_meta = std::fs::metadata(source)?;
        if let Ok(target_meta) = std::fs::metadata(&target)
            && target_meta.is_file()
            && same_bytes(source, &source_meta, &target, &target_meta)?
        {
            return Ok(());
        }
        let (Some(parent), Some(_)) = (target.parent(), target.file_name()) else {
            return Err(invalid(relative));
        };
        std::fs::create_dir_all(parent)?;
        let temporary = parent.join(temporary_name());
        let _ = std::fs::remove_file(&temporary);
        let put = std::fs::hard_link(source, &temporary)
            .or_else(|_| copy_read_only(source, &temporary))
            .and_then(|()| std::fs::rename(&temporary, &target));
        if put.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        put
    }

    /// Snapshots already-bound typed input candidates from any concrete workflow scope.
    /// Failure is presentation unavailability, never a reason to fail executable work. Sources
    /// are copied through one regular-file handle and verified against captured bytes; a hard
    /// link would let later source edits change this historical recording. Callers pass only
    /// first-capture candidates, never current source files to repair a historical recording.
    pub fn capture_value_files<'a>(
        &self,
        files: impl IntoIterator<Item = &'a grida_fx_core::expand::values::ValueFileSource>,
    ) {
        let mut copied = std::collections::BTreeSet::new();
        for source in files {
            if !copied.contains(&source.file.digest)
                && self.capture_value_file(&source.file).is_ok()
            {
                copied.insert(source.file.digest.clone());
            }
        }
    }

    /// Snapshot reviewed files that might have no output placement or visible input card.
    /// An existing historical snapshot stays untouched.
    pub fn capture_waiting_files<'a>(&self, files: impl IntoIterator<Item = &'a FileValue>) {
        let directory = self.path.join("values");
        for file in files {
            if is_digest(&file.digest)
                && std::fs::symlink_metadata(directory.join(&file.digest))
                    .is_err_and(|error| error.kind() == ErrorKind::NotFound)
            {
                let _ = self.capture_value_file(file);
            }
        }
    }

    /// Capture a failed attempt's validated PNG inside this run, before recording its reference.
    pub fn place_attempt_preview(
        &self,
        file: &crate::store::records::FileEntry,
        source: &Path,
    ) -> std::io::Result<()> {
        let name = attempt_preview_name(&file.digest)
            .filter(|_| file.kind == "image/png")
            .ok_or_else(|| invalid("attempt preview"))?;
        self.capture_file(source, file.size, &file.digest, "attempts", &name)
    }

    fn capture_value_file(&self, value: &FileValue) -> std::io::Result<()> {
        let Some(source) = &value.location else {
            return Err(invalid("value source"));
        };
        if !is_digest(&value.digest) {
            return Err(invalid("value digest"));
        }
        self.capture_file(source, value.size, &value.digest, "values", &value.digest)
    }

    #[cfg(unix)]
    fn capture_file(
        &self,
        source: &Path,
        size: u64,
        expected_digest: &str,
        directory_name: &str,
        name: &str,
    ) -> std::io::Result<()> {
        use rustix::fs::{AtFlags, Mode, OFlags, open, openat, renameat, unlinkat};
        use std::io::{Read, Write};
        let mut source = File::from(open(
            source,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        let metadata = source.metadata()?;
        if !metadata.is_file() || metadata.len() != size {
            return Err(invalid("file capture source"));
        }
        let path = self.path.join(directory_name);
        match std::fs::create_dir(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        let directory = open(
            &path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let temporary = temporary_name();
        let mut target = File::from(openat(
            &directory,
            temporary.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_bits_truncate(0o600),
        )?);
        let copied = (|| {
            let mut hasher = Sha256::new();
            let mut remaining = size;
            let mut buffer = [0u8; 64 * 1024];
            loop {
                let read = source.read(&mut buffer)?;
                if read == 0 {
                    break;
                }
                if read as u64 > remaining {
                    return Err(invalid("changed file capture source"));
                }
                remaining -= read as u64;
                hasher.update(&buffer[..read]);
                target.write_all(&buffer[..read])?;
            }
            let digest = format!("{:x}", hasher.finalize());
            if remaining != 0 || digest != expected_digest {
                return Err(invalid("changed file capture source"));
            }
            target.sync_all()?;
            target.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o444))?;
            renameat(&directory, temporary.as_str(), &directory, name)?;
            Ok(())
        })();
        if copied.is_err() {
            let _ = unlinkat(&directory, temporary.as_str(), AtFlags::empty());
        }
        copied
    }

    #[cfg(not(unix))]
    fn capture_file(
        &self,
        _source: &Path,
        _size: u64,
        _expected_digest: &str,
        _directory_name: &str,
        _name: &str,
    ) -> std::io::Result<()> {
        Err(invalid("file capture source"))
    }

    /// Removes what an earlier invocation left half placed: every file under the folder whose
    /// name is a temporary one ([`is_temporary_name`]). Waiting request files have their own
    /// writer lock and are swept separately under it. Best effort.
    pub fn sweep(&self) {
        let mut folders = vec![self.path.clone()];
        while let Some(folder) = folders.pop() {
            let Ok(entries) = std::fs::read_dir(&folder) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    if folder != self.path || entry.file_name() != crate::waiting::REQUEST_DIRECTORY
                    {
                        folders.push(entry.path());
                    }
                } else if is_temporary_name(&entry.file_name().to_string_lossy()) {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
        crate::waiting::sweep(&self.path);
    }

    /// `relative` as a path under the folder; refused when it is empty, absolute or could leave
    /// the folder.
    fn inside(&self, relative: &str) -> std::io::Result<PathBuf> {
        let mut path = self.path.clone();
        for segment in relative.split('/') {
            if matches!(segment, "" | "." | "..") || segment.contains('\\') {
                return Err(invalid(relative));
            }
            path.push(segment);
        }
        Ok(path)
    }
}

fn attempt_preview_name(digest: &str) -> Option<String> {
    is_digest(digest).then(|| format!("{digest}.png"))
}

/// The run-relative placement of a validated preview from a failed attempt.
pub fn attempt_preview_path(digest: &str) -> Option<String> {
    attempt_preview_name(digest).map(|name| format!("attempts/{name}"))
}

fn invalid(relative: &str) -> std::io::Error {
    std::io::Error::new(
        ErrorKind::InvalidInput,
        format!("{relative} is not a place inside a run folder"),
    )
}

/// Whether the open `file` is the file now at `path` (same device and inode). Where the platform
/// cannot tell, it is.
pub fn same_file(file: &File, path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (file.metadata(), std::fs::symlink_metadata(path)) {
            (Ok(held), Ok(named)) => held.dev() == named.dev() && held.ino() == named.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (file, path);
        true
    }
}

/// The most bytes one name may hold on the file systems FX writes to (`NAME_MAX`).
pub const NAME_BYTES: usize = 255;

/// A reserved name for the remains of a run undergoing removal.
pub fn is_tombstone_name(name: &str) -> bool {
    name.strip_prefix(".removing-").is_some_and(|hex| {
        hex.len() == 16
            && hex
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// A temporary name in the destination folder: `.<16 hex>.part`, hidden, never a digest, unique
/// in the process so two tasks placing at once do not share one, and short (22 bytes), so it fits
/// wherever the final name does.
pub(crate) fn temporary_name() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let seed = format!("{}:{n}:{nanos}", std::process::id());
    let digest = grida_fx_core::value::sha256_hex(seed.as_bytes());
    format!(".{}.part", &digest[..16])
}

/// Whether a name is a temporary one: `.<16 lowercase hex>.part`, or the longer
/// `.<name>.<pid>-<n>.part` earlier engines used.
pub fn is_temporary_name(name: &str) -> bool {
    let Some(inner) = name
        .strip_prefix('.')
        .and_then(|rest| rest.strip_suffix(".part"))
    else {
        return false;
    };
    let hex = |text: &str| {
        text.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    if inner.len() == 16 && hex(inner) {
        return true;
    }
    // `<name>.<pid>-<n>`.
    inner.rsplit_once('.').is_some_and(|(stem, tail)| {
        !stem.is_empty()
            && tail.split_once('-').is_some_and(|(pid, n)| {
                !pid.is_empty()
                    && !n.is_empty()
                    && pid.bytes().all(|b| b.is_ascii_digit())
                    && n.bytes().all(|b| b.is_ascii_digit())
            })
    })
}

/// A copy where a link cannot be made (another file system): read-only, like the store's bytes.
fn copy_read_only(source: &Path, target: &Path) -> std::io::Result<()> {
    std::fs::copy(source, target)?;
    let mut permissions = std::fs::metadata(target)?.permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(target, permissions)
}

/// Whether `target` already holds `source`'s bytes: the same file (a link), or the same size and
/// the same digest. The store names its files by their digest, so the source is hashed only when
/// its name is not one.
fn same_bytes(
    source: &Path,
    source_meta: &std::fs::Metadata,
    target: &Path,
    target_meta: &std::fs::Metadata,
) -> std::io::Result<bool> {
    if source_meta.len() != target_meta.len() {
        return Ok(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if source_meta.dev() == target_meta.dev() && source_meta.ino() == target_meta.ino() {
            return Ok(true);
        }
    }
    let named = source
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| is_digest(name));
    let source_digest = match named {
        Some(digest) => digest,
        None => digest_of(source)?,
    };
    Ok(digest_of(target)? == source_digest)
}

/// The file digest of a file, read as a stream.
fn digest_of(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// Makes and returns a new folder `<runs>/<workflow id>/<YYYY-MM-DD>-<n>` (module doc): the
/// smallest `n` from 1 whose name holds nothing, claimed by making the folder (never one that
/// exists), so an invocation starting at the same moment takes the next `n`.
pub fn new_folder(runs: &Path, workflow_id: &str) -> std::io::Result<PathBuf> {
    let base = runs.join(workflow_id);
    std::fs::create_dir_all(&base)?;
    let date = local_date();
    let mut n: u64 = 1;
    loop {
        let candidate = base.join(format!("{date}-{n}"));
        // Anything of that name counts, a dangling link included.
        if std::fs::symlink_metadata(&candidate).is_err() {
            match std::fs::create_dir(&candidate) {
                Ok(()) => return Ok(candidate),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        n += 1;
    }
}

/// Today's local date, `YYYY-MM-DD`.
pub fn local_date() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// Refuses a folder whose `plan.json` records another plan digest (module doc). A folder with no
/// `plan.json` passes; an unreadable one is refused with a sentence.
pub fn check_plan(path: &Path, label: &str, digest: &str) -> Result<(), FolderRefused> {
    let document = read_plan_file(path).map_err(|why| {
        FolderRefused(format!(
            "{label} holds a plan.json that cannot be read ({why}); choose a new folder"
        ))
    })?;
    match document {
        None => Ok(()),
        Some(document) if document.get("plan").and_then(Value::as_str) == Some(digest) => Ok(()),
        Some(_) => Err(FolderRefused(format!(
            "{label} holds a run of another workflow or other inputs; choose a new folder"
        ))),
    }
}

/// Refuses a folder that holds a run of the other mode (module doc). `stand_in`: whether this
/// invocation answers its paid calls with a stand-in.
pub fn check_mode(path: &Path, label: &str, stand_in: bool) -> Result<(), FolderRefused> {
    let document = read_plan_file(path).map_err(|why| {
        FolderRefused(format!(
            "{label} holds a plan.json that cannot be read ({why}); choose a new folder"
        ))
    })?;
    let Some(document) = document else {
        return Ok(());
    };
    match (is_stand_in(&document), stand_in) {
        (true, false) => Err(FolderRefused(format!(
            "{label} holds a stand-in run; resume it with --stand-in, or choose a new folder"
        ))),
        (false, true) => Err(FolderRefused(format!(
            "{label} holds a run without a stand-in; resume it without --stand-in, or choose a \
             new folder"
        ))),
        _ => Ok(()),
    }
}

/// Whether a `plan.json` document records a stand-in run: `"stand_in": true`.
pub fn holds_stand_in(plan: &Value) -> bool {
    plan.as_object().is_some_and(is_stand_in)
}

fn is_stand_in(document: &Map<String, Value>) -> bool {
    document.get("stand_in") == Some(&Value::Bool(true))
}

/// The `plan` member of a folder's `plan.json`, when it has one.
pub fn recorded_plan(path: &Path) -> Result<Option<Value>, String> {
    let document = read_plan_file(path).map_err(|why| format!("plan.json: {why}"))?;
    Ok(document.and_then(|document| document.get("plan").cloned()))
}

/// A folder's `plan.json` as a JSON object; `None` when there is none. The error is a reason
/// that names no path.
fn read_plan_file(folder: &Path) -> Result<Option<Map<String, Value>>, String> {
    let bytes = match std::fs::read(folder.join("plan.json")) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(reason(&error)),
    };
    let text = String::from_utf8(bytes).map_err(|_| "it is not UTF-8 text".to_string())?;
    match parse_json(&text) {
        Ok(Value::Object(document)) => Ok(Some(document)),
        Ok(_) => Err("it is not a JSON object".to_string()),
        Err(refused) => Err(refused.message),
    }
}

/// The `plan.json` document (module doc). `takes_file` is project-relative; empty leaves it out.
/// `stand_in` adds `"stand_in": true`.
pub fn plan_document(
    plan: &Plan,
    planner: &Planner,
    digest: &str,
    takes_file: &str,
    stand_in: bool,
) -> Value {
    let mut document = output::graph_document(plan, planner);
    let Value::Object(map) = &mut document else {
        return document;
    };
    map.insert("plan".into(), Value::from(digest));
    map.insert(
        "steps".into(),
        Value::Object(output::steps_document(&planner.workflow.workflow.steps)),
    );
    let inputs: Map<String, Value> = planner
        .inputs
        .given
        .iter()
        .map(|(name, value)| (name.clone(), value.plain().unwrap_or_else(|| value.shown())))
        .collect();
    map.insert("inputs".into(), Value::Object(inputs));
    map.insert(
        "view_origins".into(),
        Value::Array(
            planner
                .project
                .document
                .view_origins
                .iter()
                .map(|origin| Value::from(origin.as_str()))
                .collect(),
        ),
    );
    if !takes_file.is_empty() {
        map.insert("takes_file".into(), Value::from(takes_file));
    }
    if stand_in {
        map.insert("stand_in".into(), Value::Bool(true));
    }
    document
}

/// `<step>`: every character that is not a letter or digit (Unicode general category L or N),
/// `.`, `_` or `-` becomes `_`; leading and trailing `_` removed; empty becomes `step`.
pub fn safe_name(text: &str) -> String {
    let replaced: String = text
        .chars()
        .map(|c| {
            if is_letter_or_number(c) || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = replaced.trim_matches('_');
    if trimmed.is_empty() {
        "step".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Whether `c` is in Unicode general category L (letters) or N (numbers). Not
/// `char::is_alphanumeric`, which also takes the marks and symbols that are Alphabetic, such as
/// the vowel sign U+093F or the circled letter U+24B6.
fn is_letter_or_number(c: char) -> bool {
    use unicode_general_category::{GeneralCategory as G, get_general_category};
    matches!(
        get_general_category(c),
        G::UppercaseLetter
            | G::LowercaseLetter
            | G::TitlecaseLetter
            | G::ModifierLetter
            | G::OtherLetter
            | G::DecimalNumber
            | G::LetterNumber
            | G::OtherNumber
    )
}

/// A key as a path: split at `/`, `""`/`.`/`..` segments become `_`, others [`safe_name`].
pub fn keyed_path(key: &str) -> String {
    key.split('/')
        .map(|segment| match segment {
            "" | "." | ".." => "_".to_string(),
            other => safe_name(other),
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// `label` plus the first suffix spec/identity.md §4 lists for `kind` (`annotations` takes
/// `.json`), unless it already ends with it.
pub fn named(label: &str, kind: &str) -> String {
    let suffix = suffix_of_kind(kind);
    if suffix.is_empty() || label.ends_with(suffix) {
        label.to_string()
    } else {
        format!("{label}{suffix}")
    }
}

/// A step's folder name under `files/` (spec/store.md §8 "Names"): [`safe_name`] of the instance
/// path, and, when its takes are not `[1]`, `#` and the takes joined by `.` (`draw#2`,
/// `entity__ada__.draw#1.3`), so two takes of one step never share a folder. Not capped yet
/// ([`capped`] does that with the rest of the path).
pub fn step_folder(path: &str, takes: &[u32]) -> String {
    let step = safe_name(path);
    if takes == [1] {
        return step;
    }
    let takes: Vec<String> = takes.iter().map(u32::to_string).collect();
    format!("{step}#{}", takes.join("."))
}

/// The takes of an instance id (`<path>#<t1>.<t2>…`, spec/identity.md §11); `[1]` when the id
/// carries none that read as numbers.
pub fn takes_of_id(id: &str) -> Vec<u32> {
    id.rsplit_once('#')
        .and_then(|(_, takes)| {
            takes
                .split('.')
                .map(|take| take.parse::<u32>().ok())
                .collect::<Option<Vec<u32>>>()
        })
        .filter(|takes| !takes.is_empty())
        .unwrap_or_else(|| vec![1])
}

/// Where one output file of a step goes (module doc): `files/<step folder>/<port><suffix>` for a
/// port's only file, else `files/<step folder>/<port>/<label><suffix>`; capped ([`capped`]).
pub fn step_file_path(step_folder: &str, port: &str, label: Option<&str>, kind: &str) -> String {
    let label = match label {
        None => port.to_string(),
        Some(label) => format!("{port}/{label}"),
    };
    capped(
        &format!("files/{step_folder}/{}", named(&label, kind)),
        kind,
    )
}

/// A relative path with every segment cut to fit one name (spec/store.md §8 "Names"): a segment
/// longer than [`NAME_BYTES`] keeps its first bytes (whole characters), then `~` and the first 16
/// hex characters of the SHA-256 of the whole segment, then, on the last segment, the kind's
/// suffix it ended with: `~` is never part of a converted name, so a cut name cannot be another
/// one's whole name.
pub fn capped(relative: &str, kind: &str) -> String {
    let suffix = suffix_of_kind(kind);
    let segments: Vec<&str> = relative.split('/').collect();
    let last = segments.len().saturating_sub(1);
    segments
        .iter()
        .enumerate()
        .map(|(index, segment)| {
            let kept = if index == last && !suffix.is_empty() {
                suffix
            } else {
                ""
            };
            cap_segment(segment, kept)
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// One segment cut to [`NAME_BYTES`] (see [`capped`]), keeping `suffix` when it ends with it.
fn cap_segment(segment: &str, suffix: &str) -> String {
    if segment.len() <= NAME_BYTES {
        return segment.to_string();
    }
    let suffix = if segment.ends_with(suffix) {
        suffix
    } else {
        ""
    };
    let stem = &segment[..segment.len() - suffix.len()];
    let digest = grida_fx_core::value::sha256_hex(segment.as_bytes());
    let room = NAME_BYTES - 1 - 16 - suffix.len();
    let mut cut = room.min(stem.len());
    while !stem.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}~{}{suffix}", &stem[..cut], &digest[..16])
}

/// The files of a succeeded instance's outputs and where they go: `(relative path, digest)`.
/// `takes` are the instance's ([`step_folder`]).
pub fn step_files(
    path: &str,
    takes: &[u32],
    outputs: &indexmap::IndexMap<String, Val>,
) -> Vec<(String, String)> {
    let step = step_folder(path, takes);
    let mut placed = Vec::new();
    for (port, value) in outputs {
        let files = files_of(value);
        if let [(file, _)] = files.as_slice() {
            placed.push((
                step_file_path(&step, port, None, &file.kind),
                file.digest.clone(),
            ));
            continue;
        }
        for (index, (file, key)) in files.iter().enumerate() {
            let label = label_of(*key, index);
            placed.push((
                step_file_path(&step, port, Some(&label), &file.kind),
                file.digest.clone(),
            ));
        }
    }
    placed
}

/// Where a named workflow output goes. A collection keeps its label even with one file.
pub fn output_file_path(name: &str, label: Option<&str>, kind: &str) -> String {
    let name = label.map_or_else(|| name.to_string(), |label| format!("{name}/{label}"));
    capped(&format!("outputs/{}", named(&name, kind)), kind)
}

/// The files of one declared workflow output and where they go: `(relative path, digest)`.
pub fn output_files(name: &str, value: &Val) -> Vec<(String, String)> {
    if let Val::File(file) = value {
        return vec![(
            output_file_path(name, None, &file.kind),
            file.digest.clone(),
        )];
    }
    files_of(value)
        .into_iter()
        .enumerate()
        .map(|(index, (file, key))| {
            let label = label_of(key, index);
            (
                output_file_path(name, Some(&label), &file.kind),
                file.digest.clone(),
            )
        })
        .collect()
}

/// A file's label: its key as a path when it has a non-empty one, else its position from 0.
fn label_of(key: Option<&str>, index: usize) -> String {
    match key {
        Some(key) => keyed_path(key),
        None => index.to_string(),
    }
}

/// Every file a value holds, in order (store.md §8 "One file or several": a list's items, a keyed
/// collection's items in collection order, an object's members in order), each with its key: the
/// file's own, else the key of the collection item it is.
fn files_of(value: &Val) -> Vec<(&FileValue, Option<&str>)> {
    fn collect<'a>(
        value: &'a Val,
        item_key: Option<&'a str>,
        out: &mut Vec<(&'a FileValue, Option<&'a str>)>,
    ) {
        match value {
            Val::File(file) => {
                let key = file
                    .key
                    .as_deref()
                    .filter(|key| !key.is_empty())
                    .or(item_key.filter(|key| !key.is_empty()));
                out.push((file, key));
            }
            Val::List(items) => items.iter().for_each(|item| collect(item, None, out)),
            Val::Collection(collection) => collection
                .items
                .iter()
                .for_each(|(key, item)| collect(item, Some(key), out)),
            Val::Object(members) => members.values().for_each(|item| collect(item, None, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    collect(value, None, &mut out);
    out
}

/// The reason of an I/O error, without the path it was about.
fn reason(error: &std::io::Error) -> String {
    match error.kind() {
        ErrorKind::NotFound => "no such file or folder".to_string(),
        ErrorKind::PermissionDenied => "permission denied".to_string(),
        _ => error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(unix)]
    fn a_linked_run_folder_is_the_folder_it_names() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("real")).unwrap();
        std::os::unix::fs::symlink(root.path().join("real"), root.path().join("out")).unwrap();
        let locked = RunFolder::lock(&root.path().join("out"), "out").unwrap();
        drop(locked);
        RunFolder::lock_existing(&root.path().join("out"), "out").unwrap();
        assert!(root.path().join("real/run.lock").is_file());
    }

    #[test]
    fn a_lock_on_a_removed_folder_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("run");
        let first = RunFolder::lock(&path, "run").unwrap();
        // A removal renames the folder away while it holds the lock...
        std::fs::rename(&path, root.path().join(".removing-0123456789abcdef")).unwrap();
        assert!(!same_file(&first.lock, &path.join("run.lock")));
        assert_eq!(
            RunFolder::lock_existing(&path, "run").unwrap_err().0,
            "run no longer exists"
        );
        // ...and a new folder at the old place holds a new run.lock.
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("run.lock"), "").unwrap();
        assert!(!same_file(&first.lock, &path.join("run.lock")));
        drop(first);
        let again = RunFolder::lock_existing(&path, "run").unwrap();
        assert!(same_file(&again.lock, &path.join("run.lock")));
        assert_eq!(
            RunFolder::lock(&path, "run").unwrap_err().0,
            "another invocation is running run"
        );
    }

    #[test]
    fn temporary_names_are_hidden_short_and_never_a_digest() {
        let a = temporary_name();
        let b = temporary_name();
        assert!(a.starts_with('.') && a.ends_with(".part"), "{a}");
        assert_eq!(a.len(), 22);
        assert_ne!(a, b);
        assert!(!is_digest(&a));
        assert!(is_temporary_name(&a));
    }

    #[test]
    fn temporary_names_are_told_from_others() {
        assert!(is_temporary_name(".0123456789abcdef.part"));
        assert!(is_temporary_name(".blob.11366-4.part"));
        assert!(is_temporary_name(".hero.png.2-0.part"));
        for name in [
            "hero.png",
            ".0123456789ABCDEF.part",
            ".0123456789abcde.part",
            ".blob.part",
            ".blob.x-1.part",
            ".blob.1-.part",
            "0123456789abcdef.part",
            ".blob.1-2.parts",
        ] {
            assert!(!is_temporary_name(name), "{name}");
        }
    }

    #[test]
    fn digests_of_files_are_sha256() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x");
        std::fs::write(&path, b"one\ntwo\n").unwrap();
        assert_eq!(
            digest_of(&path).unwrap(),
            "c3f9c8c283a2b1f2f1896f27a01cbe3cddc0c9d93f752e4639035a0f5b36f6e8"
        );
    }
}

#[cfg(test)]
mod value_snapshot_tests {
    use super::*;
    use grida_fx_core::expand::values::ValueFileSource;

    fn file(path: &Path, bytes: &[u8]) -> FileValue {
        std::fs::write(path, bytes).unwrap();
        FileValue {
            digest: format!("{:x}", Sha256::digest(bytes)),
            kind: "image/png".into(),
            name: "reference.png".into(),
            size: bytes.len() as u64,
            key: None,
            content: None,
            location: Some(path.into()),
        }
    }
    fn candidate(file: &FileValue) -> ValueFileSource {
        ValueFileSource {
            value_id: format!("value:{}", "a".repeat(64)),
            file: file.clone(),
        }
    }

    #[test]
    fn original_input_snapshot_survives_source_edit() {
        let directory = tempfile::tempdir().unwrap();
        let folder = RunFolder::lock(&directory.path().join("run"), "run").unwrap();
        let source = directory.path().join("source.png");
        let input = file(&source, b"Original synthetic input");
        folder.capture_value_files(&[candidate(&input)]);
        let recorded = folder.path.join("values").join(&input.digest);
        assert_eq!(
            std::fs::read(&recorded).unwrap(),
            b"Original synthetic input"
        );
        std::fs::write(&source, b"Changed user file").unwrap();
        assert_eq!(
            std::fs::read(&recorded).unwrap(),
            b"Original synthetic input"
        );
        assert!(
            std::fs::metadata(recorded)
                .unwrap()
                .permissions()
                .readonly()
        );
    }

    #[test]
    fn changed_input_is_unavailable_without_publishing_a_partial_copy() {
        let directory = tempfile::tempdir().unwrap();
        let folder = RunFolder::lock(&directory.path().join("run"), "run").unwrap();
        let source = directory.path().join("source.png");
        let input = file(&source, b"Original synthetic input");
        std::fs::write(&source, b"Different same-size input").unwrap();
        folder.capture_value_files(&[candidate(&input)]);
        assert!(!folder.path.join("values").join(&input.digest).exists());
        if let Ok(entries) = std::fs::read_dir(folder.path.join("values")) {
            assert_eq!(entries.count(), 0);
        }
    }

    #[cfg(unix)]
    #[test]
    fn replaced_symlink_input_is_not_followed() {
        let directory = tempfile::tempdir().unwrap();
        let folder = RunFolder::lock(&directory.path().join("run"), "run").unwrap();
        let source = directory.path().join("source.png");
        let input = file(&source, b"Original synthetic input");
        let other = directory.path().join("other.png");
        std::fs::rename(&source, &other).unwrap();
        std::os::unix::fs::symlink(&other, &source).unwrap();
        assert!(folder.capture_value_file(&input).is_err());
        assert!(!folder.path.join("values").join(input.digest).exists());
    }
}
