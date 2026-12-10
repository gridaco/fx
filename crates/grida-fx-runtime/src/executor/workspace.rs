//! File-descriptor reads below a caller-writable node scratch directory.

use std::fs::File;
use std::io;
use std::path::{Component, Path};

#[cfg(unix)]
pub(super) fn open_dir(path: &Path) -> io::Result<std::os::fd::OwnedFd> {
    use rustix::fs::{Mode, OFlags, open, openat};
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut parts = path.components();
    if parts.next() != Some(Component::RootDir) {
        return Err(io::Error::other(
            "a node scratch directory needs an absolute path",
        ));
    }
    let mut folder = open("/", flags, Mode::empty())?;
    for part in parts {
        let Component::Normal(part) = part else {
            return Err(io::Error::other("an invalid node scratch directory"));
        };
        folder = openat(folder, part, flags, Mode::empty())?;
    }
    Ok(folder)
}

#[cfg(unix)]
pub(super) fn create_run(root: &Path, name: &str) -> io::Result<()> {
    use rustix::fs::{Mode, mkdirat};
    if !name
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        || name.is_empty()
    {
        return Err(io::Error::other("an invalid node scratch name"));
    }
    mkdirat(open_dir(root)?, name, Mode::RUSR | Mode::WUSR | Mode::XUSR)?;
    Ok(())
}

#[cfg(not(unix))]
pub(super) fn create_run(_: &Path, _: &str) -> io::Result<()> {
    Err(io::Error::other("confined node scratch is unavailable"))
}

#[cfg(unix)]
pub(super) fn open_work(root: &Path, relative: &str) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags, openat};
    let mut dir = open_dir(root)?;
    let mut components = Path::new(relative).components().peekable();
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    while let Some(component) = components.next() {
        let Component::Normal(name) = component else {
            if component == Component::CurDir {
                continue;
            }
            return Err(io::Error::other("an invalid confined node work path"));
        };
        if components.peek().is_none() {
            let file = File::from(openat(dir, name, flags, Mode::empty())?);
            if file.metadata()?.is_file() {
                return Ok(file);
            }
            break;
        }
        dir = openat(dir, name, flags | OFlags::DIRECTORY, Mode::empty())?;
    }
    Err(io::Error::other(
        "a confined node output needs a regular work file",
    ))
}

#[cfg(not(unix))]
pub(super) fn open_work(_: &Path, _: &str) -> io::Result<File> {
    Err(io::Error::other("confined node scratch is unavailable"))
}
