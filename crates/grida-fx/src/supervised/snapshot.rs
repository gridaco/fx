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

pub fn declares_project(root: &Path, inline: bool) -> bool {
    let path = root.join(PROJECT_FILE);
    if inline {
        path.symlink_metadata()
            .is_ok_and(|metadata| metadata.is_file() || metadata.is_symlink())
    } else {
        path.is_file()
    }
}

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

pub fn send(
    root: &Path,
    target: &mut impl Write,
    check: &dyn Fn() -> io::Result<()>,
) -> io::Result<()> {
    let mut pending = vec![(root.to_path_buf(), 0)];
    let mut count = 0;
    let mut total = 0;
    while let Some((folder, depth)) = pending.pop() {
        check()?;
        if depth > DEPTH_LIMIT {
            return Err(io::Error::other(
                "the hosted project has too many nested folders",
            ));
        }
        for entry in fs::read_dir(folder)? {
            check()?;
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
            let bytes = file_bytes(&path, check)?;
            count += 1;
            total += bytes.len();
            budget(count, total, bytes.len())?;
            write_frame(target, FILE_NAME, filename.as_bytes())?;
            write_frame(target, FILE_BYTES, &bytes)?;
        }
    }
    check()?;
    write_frame(target, END, &[])
}

/// Inline generation accepts scalar CLI inputs. Its only project files are the
/// declaration, the lock used by the planner and the declared route tables.
pub fn send_call(
    root: &Path,
    target: &mut impl Write,
    check: &dyn Fn() -> io::Result<()>,
) -> io::Result<()> {
    check()?;
    let config = optional_call_file(root, Path::new(PROJECT_FILE), check)?;
    let mut total = 0;
    let mut count = 0;
    let mut paths = BTreeSet::from([PathBuf::from(LOCK_FILE)]);
    if let Some(bytes) = config {
        let (table_files, directories) = call_route_paths(&bytes)?;
        for directory in directories {
            check()?;
            if !root.join(directory).symlink_metadata()?.is_dir() {
                return Err(invalid_route_path());
            }
        }
        paths.extend(
            table_files
                .into_iter()
                .filter(|path| path != Path::new(PROJECT_FILE)),
        );
        total = bytes.len();
        count = 1;
        write_frame(target, FILE_NAME, PROJECT_FILE.as_bytes())?;
        write_frame(target, FILE_BYTES, &bytes)?;
    }
    for path in paths {
        check()?;
        if let Some(bytes) = optional_call_file(root, &path, check)? {
            count += 1;
            total += bytes.len();
            budget(count, total, bytes.len())?;
            let filename = path.to_str().expect("validated UTF-8 project path");
            write_frame(target, FILE_NAME, filename.as_bytes())?;
            write_frame(target, FILE_BYTES, &bytes)?;
        }
    }
    check()?;
    write_frame(target, END, &[])
}

fn optional_call_file(
    root: &Path,
    relative: &Path,
    check: &dyn Fn() -> io::Result<()>,
) -> io::Result<Option<Vec<u8>>> {
    let path = root.join(relative);
    match path.symlink_metadata() {
        Ok(metadata) if metadata.is_file() && path.canonicalize()? == path => {
            file_bytes(&path, check).map(Some)
        }
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "hosted project file {} must be a regular file without links",
                relative.display()
            ),
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Keep the directories traversed by the original spelling, even if a later
/// parent component cancels them. The worker can then use the unchanged YAML.
fn call_route_paths(bytes: &[u8]) -> io::Result<(BTreeSet<PathBuf>, BTreeSet<PathBuf>)> {
    let mut files = BTreeSet::new();
    let mut directories = BTreeSet::new();
    let Ok(document) = grida_fx_core::yaml::load(bytes, PROJECT_FILE) else {
        return Ok((files, directories));
    };
    for table in document["route_tables"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|table| table.as_str())
    {
        if table.len() > NAME_LIMIT {
            return Err(invalid_route_path());
        }
        let mut path = PathBuf::new();
        let mut parts = Path::new(table).components().peekable();
        while let Some(part) = parts.next() {
            match part {
                Component::Normal(name) if name.to_str().is_some_and(|name| !excluded(name)) => {
                    path.push(name);
                    if !safe_relative(&path) {
                        return Err(invalid_route_path());
                    }
                    if parts.peek().is_some() {
                        directories.insert(path.clone());
                        budget(files.len() + directories.len(), 0, 0)?;
                    }
                }
                Component::CurDir => {}
                Component::ParentDir if path.pop() => {}
                _ => return Err(invalid_route_path()),
            }
        }
        if !safe_relative(&path) {
            return Err(invalid_route_path());
        }
        files.insert(path);
        budget(files.len() + directories.len(), 0, 0)?;
    }
    Ok((files, directories))
}

fn invalid_route_path() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "hosted route tables must use regular project-relative paths without links",
    )
}

fn file_bytes(path: &Path, check: &dyn Fn() -> io::Result<()>) -> io::Result<Vec<u8>> {
    let mut file = OpenOptions::new()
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
    let mut chunk = [0; 64 * 1024];
    loop {
        check()?;
        let read = match file.read(&mut chunk) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if read == 0 {
            return Ok(bytes);
        }
        budget(1, bytes.len() + read, bytes.len() + read)?;
        bytes.extend_from_slice(&chunk[..read]);
    }
}

pub fn receive(root: &Path, source: &mut impl Read, inline: bool) -> io::Result<TempDir> {
    let stage = tempfile::Builder::new()
        .prefix(".fx-project-")
        .tempdir_in(root)?;
    let mut total = 0;
    let mut count = 0;
    let mut allowed =
        inline.then(|| BTreeSet::from([PathBuf::from(PROJECT_FILE), PathBuf::from(LOCK_FILE)]));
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
            && let Some(paths) = allowed.as_mut()
        {
            let (table_files, directories) = call_route_paths(&bytes)?;
            paths.extend(
                table_files
                    .into_iter()
                    .filter(|path| path != Path::new(PROJECT_FILE)),
            );
            for directory in directories {
                fs::create_dir_all(stage.path().join(directory))?;
            }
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
    fn inline_snapshot_preserves_route_table_spelling_and_confines_paths() {
        let caller = tempfile::tempdir().unwrap();
        let root = caller.path().canonicalize().unwrap();
        let state = tempfile::tempdir().unwrap();
        let declaration = b"fx: project/v1\nroute_tables: [tables/../routes.yaml]\n";
        let routes = b"fx: routes/v1\nroutes: []\n";
        fs::write(root.join(PROJECT_FILE), declaration).unwrap();
        fs::write(root.join("routes.yaml"), routes).unwrap();
        fs::create_dir(root.join("tables")).unwrap();
        let mut request = Vec::new();
        send_call(&root, &mut request, &|| Ok(())).unwrap();
        let stage = receive(state.path(), &mut request.as_slice(), true).unwrap();
        assert_eq!(
            fs::read(stage.path().join(PROJECT_FILE)).unwrap(),
            declaration
        );
        assert_eq!(
            fs::read(stage.path().join("tables/../routes.yaml")).unwrap(),
            routes
        );

        fs::remove_dir(root.join("tables")).unwrap();
        std::os::unix::fs::symlink(&root, root.join("tables")).unwrap();
        assert!(send_call(&root, &mut Vec::new(), &|| Ok(())).is_err());

        for table in [
            "/workspace/routes.yaml",
            "tables/../../routes.yaml",
            ".fx/routes.yaml",
        ] {
            let declaration = format!("fx: project/v1\nroute_tables: [{table}]\n");
            assert!(call_route_paths(declaration.as_bytes()).is_err());
        }
    }

    #[test]
    fn a_dangling_project_declaration_cannot_fall_back_to_host_defaults() {
        let caller = tempfile::tempdir().unwrap();
        let root = caller.path();
        std::os::unix::fs::symlink("missing.yaml", root.join(PROJECT_FILE)).unwrap();
        assert!(declares_project(root, true));
        let error = send_call(root, &mut Vec::new(), &|| Ok(())).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("must be a regular file without links")
        );
    }

    #[test]
    fn inline_worker_rejects_undeclared_files_sent_over_the_relay() {
        let state = tempfile::tempdir().unwrap();
        let mut request = Vec::new();
        write_frame(&mut request, FILE_NAME, PROJECT_FILE.as_bytes()).unwrap();
        write_frame(&mut request, FILE_BYTES, b"fx: project/v1\n").unwrap();
        write_frame(&mut request, FILE_NAME, b"unused.bin").unwrap();
        write_frame(&mut request, FILE_BYTES, b"not an inline input").unwrap();
        write_frame(&mut request, END, &[]).unwrap();

        let error = receive(state.path(), &mut request.as_slice(), true).unwrap_err();
        assert!(error.to_string().contains("inline call cannot stage"));
        assert!(fs::read_dir(state.path()).unwrap().next().is_none());
    }
}
