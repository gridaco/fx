//! A confined caller streams the project files it can read to the trusted engine.

use super::{read_frame, write_frame};
use grida_fx_core::docs::{lock::LOCK_FILE, project::PROJECT_FILE};
use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};
use tempfile::TempDir;

const FILE_LIMIT: usize = 32 * 1024 * 1024;
const PROJECT_LIMIT: usize = 128 * 1024 * 1024;
const FILE_COUNT: usize = 4096;
const DEPTH_LIMIT: usize = 40;
const NAME_LIMIT: usize = 4096;
const FILE_NAME: u8 = 4;
const FILE_BYTES: u8 = 5;
const END: u8 = 6;
const SCRATCH: &str = ".fx-node-";

pub fn scratch(root: &Path) -> io::Result<TempDir> {
    tempfile::Builder::new().prefix(SCRATCH).tempdir_in(root)
}

pub fn check_scratch(project: &Path, scratch: &Path) -> bool {
    scratch.parent() == Some(project)
        && scratch
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(SCRATCH))
        && scratch.canonicalize().ok().as_deref() == Some(scratch)
        && scratch.is_dir()
}

pub fn send(root: &Path, target: &mut impl Write) -> io::Result<()> {
    let mut pending = vec![(root.to_path_buf(), 0)];
    let mut count = 0;
    let mut total = 0;
    while let Some((folder, depth)) = pending.pop() {
        if depth > DEPTH_LIMIT {
            return Err(io::Error::other(
                "the hosted project has too many nested folders",
            ));
        }
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let Some(name) = entry
                .file_name()
                .into_string()
                .ok()
                .filter(|name| !excluded(name))
            else {
                continue;
            };
            let path = entry.path();
            let kind = entry.file_type()?;
            if kind.is_dir() {
                pending.push((path, depth + 1));
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let relative = path.strip_prefix(root).map_err(io::Error::other)?;
            let filename = relative
                .to_str()
                .ok_or_else(|| io::Error::other("project paths must be UTF-8"))?;
            if !safe_relative(relative) {
                return Err(io::Error::other(format!("invalid project filename {name}")));
            }
            let bytes = file_bytes(&path)?;
            count += 1;
            total += bytes.len();
            budget(count, total, bytes.len())?;
            write_frame(target, FILE_NAME, filename.as_bytes())?;
            write_frame(target, FILE_BYTES, &bytes)?;
        }
    }
    write_frame(target, END, &[])
}

/// Inline generation accepts scalar CLI inputs. Its only project files are the
/// declaration, the lock used by the planner and the declared route tables.
pub fn send_call(root: &Path, target: &mut impl Write) -> io::Result<()> {
    let config = optional_call_file(root, Path::new(PROJECT_FILE))?;
    let mut total = 0;
    let mut count = 0;
    let mut paths = BTreeSet::from([PathBuf::from(LOCK_FILE)]);
    if let Some(bytes) = config {
        paths.extend(call_route_paths(root, &bytes));
        total = bytes.len();
        count = 1;
        write_frame(target, FILE_NAME, PROJECT_FILE.as_bytes())?;
        write_frame(target, FILE_BYTES, &bytes)?;
    }
    for path in paths {
        if let Some(bytes) = optional_call_file(root, &path)? {
            count += 1;
            total += bytes.len();
            budget(count, total, bytes.len())?;
            let filename = path.to_str().expect("validated UTF-8 project path");
            write_frame(target, FILE_NAME, filename.as_bytes())?;
            write_frame(target, FILE_BYTES, &bytes)?;
        }
    }
    write_frame(target, END, &[])
}

fn optional_call_file(root: &Path, relative: &Path) -> io::Result<Option<Vec<u8>>> {
    let path = root.join(relative);
    match path.canonicalize() {
        Ok(canonical) if canonical == path && path.is_file() => file_bytes(&path).map(Some),
        Ok(_) => Ok(None),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn call_route_paths(root: &Path, bytes: &[u8]) -> BTreeSet<PathBuf> {
    let Ok(document) = grida_fx_core::yaml::load(bytes, PROJECT_FILE) else {
        return BTreeSet::new();
    };
    document["route_tables"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|table| {
            let path = Path::new(table.as_str()?);
            let relative = if path.is_absolute() {
                path.strip_prefix(root).ok()?
            } else {
                path
            };
            let path: PathBuf = relative
                .components()
                .filter(|part| *part != Component::CurDir)
                .collect();
            (safe_relative(&path) && path != Path::new(PROJECT_FILE)).then_some(path)
        })
        .collect()
}

fn file_bytes(path: &Path) -> io::Result<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::other(
            "a project file changed during preparation",
        ));
    }
    if metadata.len() > FILE_LIMIT as u64 {
        return Err(io::Error::other(
            "a project file exceeds the hosted input limit",
        ));
    }
    let mut bytes = Vec::new();
    file.take(FILE_LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    budget(1, bytes.len(), bytes.len())?;
    Ok(bytes)
}

pub fn receive(root: &Path, source: &mut impl Read, inline: Option<&Path>) -> io::Result<TempDir> {
    let stage = tempfile::Builder::new()
        .prefix(".fx-project-")
        .tempdir_in(root)?;
    let mut total = 0;
    let mut count = 0;
    let mut allowed =
        inline.map(|_| BTreeSet::from([PathBuf::from(PROJECT_FILE), PathBuf::from(LOCK_FILE)]));
    loop {
        let (tag, name) = read_frame(source, NAME_LIMIT)?;
        if tag == END && name.is_empty() {
            break;
        }
        let relative = PathBuf::from(String::from_utf8(name).map_err(io::Error::other)?);
        if tag != FILE_NAME || !safe_relative(&relative) {
            return Err(io::Error::other("invalid hosted project snapshot"));
        }
        if allowed
            .as_mut()
            .is_some_and(|paths| !paths.remove(&relative))
        {
            return Err(io::Error::other(
                "an inline call cannot stage this project file",
            ));
        }
        let (tag, bytes) = read_frame(source, FILE_LIMIT)?;
        if tag != FILE_BYTES {
            return Err(io::Error::other("invalid hosted project file"));
        }
        if relative == Path::new(PROJECT_FILE)
            && let Some((root, paths)) = inline.zip(allowed.as_mut())
        {
            paths.extend(call_route_paths(root, &bytes));
        }
        count += 1;
        total += bytes.len();
        budget(count, total, bytes.len())?;
        let destination = stage.path().join(relative);
        fs::create_dir_all(destination.parent().expect("stage parent"))?;
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)?
            .write_all(&bytes)?;
    }
    // Prevent looking for a project declaration above the private snapshot.
    let project = stage.path().join(PROJECT_FILE);
    if !project.exists() {
        File::create(project)?.write_all(b"fx: project/v1\n")?;
    }
    Ok(stage)
}

fn budget(files: usize, total: usize, file: usize) -> io::Result<()> {
    if files > FILE_COUNT || total > PROJECT_LIMIT || file > FILE_LIMIT {
        return Err(io::Error::other(
            "the hosted project exceeds its snapshot limit",
        ));
    }
    Ok(())
}

fn excluded(name: &str) -> bool {
    matches!(
        name,
        ".git" | ".fx" | "node_modules" | "__pycache__" | ".venv"
    ) || name.starts_with(".env")
        || name.starts_with(SCRATCH)
}

fn safe_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.components().count() <= DEPTH_LIMIT
        && path.components().all(|part| {
            matches!(part, Component::Normal(name) if name.to_str().is_some_and(|name| !excluded(name)))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_worker_rejects_undeclared_files_sent_over_the_relay() {
        let state = tempfile::tempdir().unwrap();
        let mut request = Vec::new();
        write_frame(&mut request, FILE_NAME, PROJECT_FILE.as_bytes()).unwrap();
        write_frame(&mut request, FILE_BYTES, b"fx: project/v1\n").unwrap();
        write_frame(&mut request, FILE_NAME, b"unused.bin").unwrap();
        write_frame(&mut request, FILE_BYTES, b"not an inline input").unwrap();
        write_frame(&mut request, END, &[]).unwrap();

        let error = receive(
            state.path(),
            &mut request.as_slice(),
            Some(Path::new("/workspace")),
        )
        .unwrap_err();
        assert!(error.to_string().contains("inline call cannot stage"));
        assert!(fs::read_dir(state.path()).unwrap().next().is_none());
    }
}
