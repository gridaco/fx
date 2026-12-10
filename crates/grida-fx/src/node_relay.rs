//! Runs authored node hosts and verifies delivered files inside the confined caller.

use crate::supervised::rights;
use grida_fx_core::{Error, host::Language};
use grida_fx_providers::KeyName;
use grida_fx_runtime::engine::Cancel;
use grida_fx_runtime::host::process::{HostLauncher, HostSpec, Launcher, RelayCleanup};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

pub const LOCATOR: &str = "GRIDA_FX_NODE_RELAY";
pub const STAGE: &str = "GRIDA_FX_NODE_RELAY_STAGE";
pub const PROJECT: &str = "GRIDA_FX_NODE_RELAY_PROJECT";
pub const WORK: &str = "GRIDA_FX_NODE_RELAY_WORK";
const PROXY: &str = "host-node-proxy";
const MAX_REQUEST: usize = 32 * 1024;

#[derive(Debug, PartialEq, Eq)]
#[repr(u8)]
enum CleanupAcknowledgement {
    GroupReaped = 1,
    NotStarted = 2,
}

impl CleanupAcknowledgement {
    fn verifies(byte: u8) -> bool {
        byte == Self::GroupReaped as u8 || byte == Self::NotStarted as u8
    }
}

static RELAY: OnceLock<Launcher> = OnceLock::new();
static CONTROL: OnceLock<Arc<Mutex<UnixStream>>> = OnceLock::new();
static WORK_ROOT: OnceLock<PathBuf> = OnceLock::new();
static WORKSPACE: OnceLock<Workspace> = OnceLock::new();

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Launch {
    language: String,
    project: PathBuf,
    planning: Option<PathBuf>,
    cwd: PathBuf,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Publication {
    path: PathBuf,
    digest: String,
    size: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Request {
    Launch(Launch),
    Verify(Publication),
}

struct Broker {
    control: Arc<Mutex<UnixStream>>,
    workspace: Workspace,
    engine: PathBuf,
}

#[derive(Clone)]
struct Workspace {
    stage: PathBuf,
    project: PathBuf,
}

pub fn initialize() -> Result<(), Error> {
    let Some(locator) = std::env::var_os(LOCATOR) else {
        return Ok(());
    };
    let unavailable = || Error::usage("the FX caller relay is unavailable");
    if locator != "fd:4" {
        return Err(unavailable());
    }
    let socket = crate::attached::inherited_socket("4").map_err(|_| unavailable())?;
    socket.set_nonblocking(false).map_err(|_| unavailable())?;
    socket
        .set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(|_| unavailable())?;
    let control = Arc::new(Mutex::new(socket));
    CONTROL
        .set(Arc::clone(&control))
        .map_err(|_| unavailable())?;
    if std::env::var_os(WORK).is_none() {
        return Ok(());
    }
    let directory = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or_else(unavailable)
    };
    let workspace = Workspace {
        stage: directory(STAGE)?,
        project: directory(PROJECT)?,
    };
    let broker = Broker {
        control,
        workspace: workspace.clone(),
        engine: std::env::current_exe().map_err(|_| unavailable())?,
    };
    WORK_ROOT.set(directory(WORK)?).map_err(|_| unavailable())?;
    WORKSPACE.set(workspace).map_err(|_| unavailable())?;
    RELAY.set(Launcher::new(broker)).map_err(|_| unavailable())
}

pub fn launcher() -> Option<Launcher> {
    RELAY.get().cloned()
}

/// Confirms the publisher's file from the caller's sandbox without returning any file bytes.
pub fn verify_publication(path: PathBuf, digest: String, size: u64) -> bool {
    let Some(control) = CONTROL.get() else {
        return false;
    };
    let checked = (|| {
        let (mut verifier, acknowledgement) = UnixStream::pair()?;
        verifier.set_read_timeout(Some(Duration::from_secs(30)))?;
        {
            let mut control = control
                .lock()
                .map_err(|_| io::Error::other("caller relay closed"))?;
            // Keep the same descriptor framing as node launches. A verification needs only
            // the acknowledgement stream and releases its unused clone in the caller.
            let fd = acknowledgement.as_raw_fd();
            rights::send(&control, &[fd, fd])?;
            write_request(
                &mut control,
                &Request::Verify(Publication { path, digest, size }),
            )?;
        }
        drop(acknowledgement);
        let mut result = [0];
        verifier.read_exact(&mut result)?;
        Ok::<_, io::Error>(result == [1])
    })();
    checked.unwrap_or(false)
}

pub fn work_root() -> Option<&'static Path> {
    WORK_ROOT.get().map(PathBuf::as_path)
}

pub fn workspace_root() -> Option<&'static Path> {
    WORKSPACE.get().map(|workspace| workspace.project.as_path())
}

pub fn caller_path(path: &Path) -> Result<PathBuf, Error> {
    WORKSPACE.get().map_or_else(
        || Ok(path.to_owned()),
        |workspace| {
            if path.starts_with(&workspace.project) {
                Ok(path.to_owned())
            } else {
                mapped(path, &workspace.stage, &workspace.project).map_err(Error::usage)
            }
        },
    )
}

pub fn staged_path(path: &Path) -> Result<PathBuf, Error> {
    let workspace = WORKSPACE
        .get()
        .ok_or_else(|| Error::usage("recovery needs the original confined workflow workspace"))?;
    mapped(path, &workspace.project, &workspace.stage).map_err(Error::usage)
}

fn mapped(path: &Path, from: &Path, to: &Path) -> Result<PathBuf, String> {
    let suffix = path
        .strip_prefix(from)
        .map_err(|_| "the authored path is outside the caller's admitted workspace".to_string())?;
    if suffix.as_os_str().is_empty() {
        Ok(to.to_owned())
    } else {
        Ok(to.join(suffix))
    }
}

impl HostLauncher for Broker {
    fn project_path(&self, path: &Path) -> Result<PathBuf, String> {
        mapped(path, &self.workspace.stage, &self.workspace.project)
    }

    #[allow(unsafe_code)]
    fn command(
        &self,
        language: Language,
        project: &Path,
        planning: Option<&Path>,
        cwd: &Path,
    ) -> Result<(Command, RelayCleanup), String> {
        let request = Launch {
            language: language.name().into(),
            project: self.project_path(project)?,
            planning: planning.map(|path| self.project_path(path)).transpose()?,
            cwd: self.project_path(cwd)?,
        };
        let unavailable = |_| "the authored workflow's caller relay disconnected".to_string();
        let (proxy, caller) = UnixStream::pair().map_err(unavailable)?;
        let (verifier, acknowledgement) = UnixStream::pair().map_err(unavailable)?;
        verifier.set_nonblocking(true).map_err(unavailable)?;
        let descriptor = rights::duplicate(proxy.as_raw_fd(), 6).map_err(unavailable)?;
        let mut control = self
            .control
            .lock()
            .map_err(|_| "the authored workflow's caller relay disconnected".to_string())?;
        rights::send(&control, &[caller.as_raw_fd(), acknowledgement.as_raw_fd()])
            .map_err(unavailable)?;
        write_request(&mut control, &Request::Launch(request)).map_err(unavailable)?;
        let mut command = Command::new(&self.engine);
        command
            .arg(PROXY)
            .env_remove(LOCATOR)
            .env_remove(crate::attached::VARIABLE);
        // The one node-protocol stream is the only private descriptor the proxy inherits.
        unsafe {
            command.pre_exec(move || {
                if libc::dup2(descriptor.as_raw_fd(), 3) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let evidence = Box::pin(async move {
            match tokio::net::UnixStream::from_std(verifier) {
                Ok(mut verifier) => verifier
                    .read_u8()
                    .await
                    .is_ok_and(CleanupAcknowledgement::verifies),
                Err(_) => false,
            }
        });
        Ok((command, evidence))
    }
}

pub fn entry(args: &[OsString]) -> Option<ExitCode> {
    if args.len() != 2 || args[1] != PROXY {
        return None;
    }
    Some(ExitCode::from(if proxy().is_ok() { 0 } else { 2 }))
}

#[allow(unsafe_code)]
fn proxy() -> io::Result<()> {
    let mut output = crate::attached::inherited_socket("3")?;
    output.set_nonblocking(false)?;
    let mut input = output.try_clone()?;
    std::thread::spawn(move || {
        let mut stdin = unsafe { File::from_raw_fd(libc::STDIN_FILENO) };
        let _ = copy_stream(&mut stdin, &mut input);
        let _ = input.shutdown(Shutdown::Write);
    });
    let mut stdout = unsafe { File::from_raw_fd(libc::STDOUT_FILENO) };
    copy_stream(&mut output, &mut stdout)
}

fn copy_stream(source: &mut impl Read, destination: &mut impl Write) -> io::Result<()> {
    // The protocol needs short messages to reach the other side before either peer closes.
    // Linux's socket-to-pipe fast path in io::copy can leave a reply waiting on that close.
    let mut bytes = [0; 8192];
    loop {
        let count = source.read(&mut bytes)?;
        if count == 0 {
            return Ok(());
        }
        destination.write_all(&bytes[..count])?;
    }
}

/// Waits for trusted node launches and spawns the interpreters in this process's sandbox.
pub fn serve(mut control: UnixStream) -> io::Result<()> {
    let runtime = crate::engine::runtime().map_err(|error| io::Error::other(error.message))?;
    let cancel = Cancel::new();
    let spawning = Arc::new(Mutex::new(()));
    let mut children = Vec::new();
    let result = (|| {
        loop {
            readable(&control)?;
            let descriptors = {
                // On macOS, received descriptors are marked close-on-exec after recvmsg.
                // Do not let another node inherit the acknowledgement peer in that interval.
                let _spawning = spawning
                    .lock()
                    .map_err(|_| io::Error::other("the authored node relay is unavailable"))?;
                rights::recv(&control)?
            };
            let Some([socket, acknowledgement]) = descriptors else {
                break;
            };
            let request = match read_request(&mut control)? {
                Request::Launch(request) => request,
                Request::Verify(publication) => {
                    drop(socket);
                    let mut acknowledgement = UnixStream::from(acknowledgement);
                    std::thread::Builder::new().spawn(move || {
                        let accepted = matches_publication(&publication).unwrap_or(false);
                        let _ = acknowledgement.write_all(&[u8::from(accepted)]);
                    })?;
                    continue;
                }
            };
            let socket = UnixStream::from(socket);
            let mut acknowledgement = UnixStream::from(acknowledgement);
            let cancel = cancel.clone();
            let spawning = spawning.clone();
            children.retain(|child: &tokio::task::JoinHandle<()>| !child.is_finished());
            children.push(runtime.spawn(async move {
                if let Ok(outcome) = run_node(request, socket, cancel, &spawning).await {
                    let _ = acknowledgement.write_all(&[outcome as u8]);
                }
            }));
        }
        Ok(())
    })();
    cancel.cancel();
    runtime.block_on(async {
        for child in children {
            let _ = child.await;
        }
    });
    result
}

#[allow(unsafe_code)]
fn readable(control: &UnixStream) -> io::Result<()> {
    let mut descriptor = libc::pollfd {
        fd: control.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        if unsafe { libc::poll(&mut descriptor, 1, -1) } > 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

fn matches_publication(publication: &Publication) -> io::Result<bool> {
    use rustix::fs::{Mode, OFlags, open};
    if !publication.path.is_absolute() || !grida_fx_core::value::is_digest(&publication.digest) {
        return Ok(false);
    }
    let path = publication.path.canonicalize()?;
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = File::from(open(path, flags, Mode::empty())?);
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() != publication.size {
        return Ok(false);
    }
    let (digest, size) =
        grida_fx_runtime::store::hash_reader(&mut file.take(publication.size.saturating_add(1)))?;
    Ok(digest == publication.digest && size == publication.size)
}

fn write_request(socket: &mut UnixStream, request: &Request) -> io::Result<()> {
    let bytes = serde_json::to_vec(request)?;
    if bytes.len() > MAX_REQUEST {
        return Err(io::Error::other(
            "caller relay request exceeds its size limit",
        ));
    }
    socket.write_all(&(bytes.len() as u32).to_le_bytes())?;
    socket.write_all(&bytes)
}

fn read_request(socket: &mut UnixStream) -> io::Result<Request> {
    let mut size = [0; 4];
    socket.read_exact(&mut size)?;
    let size = u32::from_le_bytes(size) as usize;
    if size > MAX_REQUEST {
        return Err(io::Error::other(
            "caller relay request exceeds its size limit",
        ));
    }
    let mut bytes = vec![0; size];
    socket.read_exact(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
}

fn start_node(request: Launch, spawning: &Mutex<()>) -> io::Result<tokio::process::Child> {
    let language = match request.language.as_str() {
        "python" => Language::Python,
        "typescript" => Language::TypeScript,
        _ => return Err(io::Error::other("unsupported node language")),
    };
    let spec = HostSpec::locate(
        language,
        &request.project,
        request.planning.as_deref(),
        Vec::new(),
        &|name| std::env::var(name).ok(),
    )
    .map_err(io::Error::other)?;
    let program = if spec.program.is_relative() && spec.program.components().count() > 1 {
        std::path::absolute(&spec.program)?
    } else {
        spec.program
    };
    let mut command = Command::new(program);
    command
        .args(spec.args)
        .current_dir(request.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true)
        .env_remove(crate::attached::VARIABLE)
        .env_remove(LOCATOR)
        .env_remove(STAGE)
        .env_remove(PROJECT)
        .env_remove(WORK);
    for key in KeyName::ALL {
        command.env_remove(key.variable());
    }
    if language == Language::Python
        && std::env::var_os("PYTHONSAFEPATH").is_none_or(|value| value.is_empty())
    {
        command.env("PYTHONSAFEPATH", "1");
    }
    let _spawning = spawning
        .lock()
        .map_err(|_| io::Error::other("the authored node relay is unavailable"))?;
    command.spawn()
}

#[allow(unsafe_code)]
async fn run_node(
    request: Launch,
    socket: UnixStream,
    cancel: Cancel,
    spawning: &Mutex<()>,
) -> io::Result<CleanupAcknowledgement> {
    let Ok(socket) = socket
        .set_nonblocking(true)
        .and_then(|()| tokio::net::UnixStream::from_std(socket))
    else {
        return Ok(CleanupAcknowledgement::NotStarted);
    };
    let Ok(mut child) = start_node(request, spawning) else {
        // Leaving the node-protocol stream unanswered preserves the startup failure.
        return Ok(CleanupAcknowledgement::NotStarted);
    };
    let (mut receive, mut send) = socket.into_split();
    let pid = child.id();
    let mut input = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("node input unavailable"))?;
    let mut output = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("node output unavailable"))?;
    // The Node host reopens descriptor 2 during startup. Linux cannot reopen a Unix
    // socket through /proc/self/fd, so use an anonymous pipe even when the CLI's
    // own stderr came from Node's socket-backed child-process stdio.
    let mut errors = child
        .stderr
        .take()
        .ok_or_else(|| io::Error::other("node error output unavailable"))?;
    let errors = tokio::spawn(async move {
        let mut buffer = [0; 4096];
        while let Ok(count) = errors.read(&mut buffer).await {
            if count == 0 {
                break;
            }
            grida_fx_runtime::stderr::write_within(
                &String::from_utf8_lossy(&buffer[..count]),
                Duration::from_millis(100),
            );
        }
    });
    let input = async {
        tokio::io::copy(&mut receive, &mut input).await?;
        input.shutdown().await
    };
    let output = async {
        tokio::io::copy(&mut output, &mut send).await?;
        send.shutdown().await
    };
    tokio::pin!(input, output);
    let output_finished = tokio::select! {
        _ = child.wait() => false,
        _ = &mut input => false,
        _ = &mut output => true,
        () = cancel.cancelled() => false,
    };
    let group = pid
        .and_then(|pid| i32::try_from(pid).ok())
        .filter(|pid| *pid > 1)
        .ok_or_else(|| io::Error::other("the authored node host group is unavailable"))?;
    let signalled = unsafe { libc::kill(-group, libc::SIGKILL) };
    let signal_error = (signalled != 0).then(io::Error::last_os_error);
    child.wait().await?;
    if !output_finished {
        let _ = tokio::time::timeout(Duration::from_secs(1), output).await;
    }
    let _ = tokio::time::timeout(Duration::from_secs(1), errors).await;
    match signal_error {
        Some(error) if error.raw_os_error() != Some(libc::ESRCH) => Err(error),
        _ => Ok(CleanupAcknowledgement::GroupReaped),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unstartable_nodes_proxy_closes_with_explicit_cleanup_evidence() {
        let workspace = tempfile::tempdir().unwrap();
        let (mut control, relay) = UnixStream::pair().unwrap();
        let relay = std::thread::spawn(move || serve(relay));
        let (mut proxy, node) = UnixStream::pair().unwrap();
        let (mut evidence, acknowledgement) = UnixStream::pair().unwrap();
        let read_limit = Some(Duration::from_secs(3));
        proxy.set_read_timeout(read_limit).unwrap();
        evidence.set_read_timeout(read_limit).unwrap();
        rights::send(&control, &[node.as_raw_fd(), acknowledgement.as_raw_fd()]).unwrap();
        write_request(
            &mut control,
            &Request::Launch(Launch {
                language: "python".into(),
                project: workspace.path().into(),
                planning: None,
                cwd: workspace.path().join("missing-working-directory"),
            }),
        )
        .unwrap();
        drop((node, acknowledgement, control));

        let mut byte = [0];
        assert_eq!(
            proxy.read(&mut byte).unwrap(),
            0,
            "the node never answered initialize"
        );
        evidence.read_exact(&mut byte).unwrap();
        assert_eq!(byte, [CleanupAcknowledgement::NotStarted as u8]);
        relay.join().unwrap().unwrap();
    }

    #[test]
    fn protocol_reply_reaches_the_pipe_while_the_socket_is_open() {
        let (mut sender, mut receiver) = UnixStream::pair().unwrap();
        let (mut reader, mut writer) = io::pipe().unwrap();
        let relay = std::thread::spawn(move || copy_stream(&mut receiver, &mut writer));
        sender.write_all(b"initialize reply").unwrap();
        let (read, received) = std::sync::mpsc::channel();
        let reading = std::thread::spawn(move || {
            let mut reply = [0; 16];
            reader.read_exact(&mut reply).unwrap();
            let _ = read.send(reply);
        });
        let before_close = received.recv_timeout(Duration::from_secs(3));
        drop(sender);
        relay.join().unwrap().unwrap();
        reading.join().unwrap();
        assert_eq!(&before_close.unwrap(), b"initialize reply");
    }
}
