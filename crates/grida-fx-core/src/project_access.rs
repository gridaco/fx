//! The readable project snapshot of an engine supervised by an application.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static SNAPSHOT: OnceLock<(PathBuf, Option<PathBuf>)> = OnceLock::new();

/// Restrict authored project reads once, before evaluating project input.
pub fn restrict(snapshot: PathBuf, caller_root: Option<PathBuf>) -> io::Result<()> {
    let root = snapshot.canonicalize()?;
    SNAPSHOT
        .set((root, caller_root))
        .map_err(|_| io::Error::other("hosted project scope was already configured"))
}

pub(crate) fn path(path: &Path) -> io::Result<PathBuf> {
    let Some((root, caller)) = SNAPSHOT.get() else {
        return Ok(path.to_path_buf());
    };
    let path = if path.starts_with(root) {
        path.to_path_buf()
    } else if let Some(relative) = caller
        .as_ref()
        .and_then(|caller| path.strip_prefix(caller).ok())
    {
        root.join(relative)
    } else if path.is_relative() {
        std::path::absolute(path)?
    } else {
        return Err(outside());
    };
    let resolved = path.canonicalize()?;
    if !resolved.starts_with(root) {
        return Err(outside());
    }
    Ok(resolved)
}

fn outside() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "file is outside the caller's hosted project",
    )
}
