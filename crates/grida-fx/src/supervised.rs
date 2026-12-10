//! Forward ordinary commands to a launcher-owned engine without sharing its authority.

pub(crate) mod rights;
mod signals;
mod snapshot;

use crate::invoker::{self, Invoker};
use grida_fx_core::Error;
use grida_fx_providers::{live::Network, transport::NETWORK_VARIABLE};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const BROKER: &str = "broker:3";
const RELAY: &str = "relay:";
const MAX_REQUEST: usize = 256 * 1024;
const MAX_WORKERS: usize = 32;
const HANDOFF_READY: u8 = 0;
const HANDOFF_TIMEOUT: Duration = Duration::from_secs(15);
const STATE: &str = "GRIDA_FX_HOST_STATE";
pub const PROJECT_CWD: &str = "GRIDA_FX_PROJECT_CWD";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Invocation {
    invoker: String,
    cwd: PathBuf,
    args: Vec<String>,
    project: Option<PathBuf>,
    scratch: Option<PathBuf>,
    offline: bool,
}

pub fn entry(args: &[OsString]) -> Option<ExitCode> {
    let command = args.get(1).and_then(|arg| arg.to_str());
    let locator = std::env::var(crate::attached::VARIABLE).ok();
    let result = match (command, locator.as_deref()) {
        (Some("host-broker"), _) if args.len() == 2 => broker(),
        (Some("host-supervise"), _) if args.len() == 2 => {
            fd_three().and_then(|stream| supervise(stream, None))
        }
        (_, Some(value))
            if (value == BROKER || value.starts_with(RELAY))
                && crate::cli::caller_discovery(args) =>
        {
            if let Some((locator, _)) = crate::attached::startup_locator() {
                crate::attached::close_caller_descriptor(&locator);
            }
            return None;
        }
        (_, Some(BROKER)) => relay(args, None),
        (_, Some(value)) if value.starts_with(RELAY) => relay(args, value.strip_prefix(RELAY)),
        _ => return None,
    };
    Some(match result {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            let invoker = Invoker::from_value(std::env::var_os(invoker::VARIABLE))
                .unwrap_or(Invoker::Standalone);
            eprintln!("{}: {}", invoker.command(), error.message);
            ExitCode::from(2)
        }
    })
}

fn transport(error: io::Error) -> Error {
    Error::usage(format!(
        "the requested FX host attachment is unavailable or disconnected ({error})"
    ))
}

fn fd_three() -> Result<UnixStream, Error> {
    let stream = crate::attached::inherited_socket("3").map_err(transport)?;
    stream.set_nonblocking(false).map_err(transport)?;
    Ok(stream)
}

fn relay(args: &[OsString], path: Option<&str>) -> Result<u8, Error> {
    let invoker = Invoker::from_value(std::env::var_os(invoker::VARIABLE)).map_err(Error::usage)?;
    let _ = crate::attached::startup_locator();
    let signals = signals::Relay::listen().map_err(transport)?;
    let result = relay_command(args, path, invoker, &signals);
    if signals.cancelled() {
        eprintln!(
            "{}: interrupted before the hosted worker started",
            invoker.command()
        );
        return Ok(130);
    }
    result
}

fn relay_command(
    args: &[OsString],
    path: Option<&str>,
    invoker: Invoker,
    signals: &signals::Relay,
) -> Result<u8, Error> {
    signals.check().map_err(transport)?;
    let cwd = std::env::current_dir().map_err(transport)?;
    let verb = args.get(1).and_then(|value| value.to_str()).unwrap_or("");
    let project = needs_project(verb).then(|| {
        cwd.ancestors()
            .find(|path| snapshot::declares_project(path, verb == "call"))
            .unwrap_or(&cwd)
            .to_owned()
    });
    let scratch = project
        .as_deref()
        .filter(|_| authored(verb))
        .map(snapshot::scratch)
        .transpose()
        .map_err(transport)?;
    let request = Invocation {
        invoker: invoker.name().to_owned(),
        cwd,
        project,
        scratch: scratch.as_ref().map(|scratch| scratch.path().to_owned()),
        offline: Network::from_env(&crate::engine::process_env) == Network::Off,
        args: args[1..]
            .iter()
            .map(|value| {
                value
                    .to_str()
                    .map(str::to_owned)
                    .ok_or_else(|| Error::usage("a hosted command needs UTF-8 arguments"))
            })
            .collect::<Result<_, _>>()?,
    };
    let encoded = serde_json::to_vec(&request)
        .map_err(|_| Error::usage("cannot encode the hosted command"))?;
    if encoded.len() > MAX_REQUEST {
        return Err(Error::usage("the hosted command exceeds its request limit"));
    }
    let (nodes, nodes_for_worker) = UnixStream::pair().map_err(transport)?;
    let (mut stream, broker_transfer) = if let Some(path) = path {
        let stream = UnixStream::connect(path).map_err(transport)?;
        rights::send(&stream, &[nodes_for_worker.as_raw_fd()]).map_err(transport)?;
        (stream, None)
    } else {
        let broker = fd_three()?;
        let (calls, calls_for_worker) = UnixStream::pair().map_err(transport)?;
        rights::send(
            &broker,
            &[calls_for_worker.as_raw_fd(), nodes_for_worker.as_raw_fd()],
        )
        .map_err(transport)?;
        (calls, Some((broker, calls_for_worker)))
    };
    signals.preparing(&stream).map_err(transport)?;
    // Keep the sender's copies until the supervisor confirms receipt. On macOS
    // a launcher may already have closed its copy of the broker connection.
    stream
        .set_read_timeout(Some(HANDOFF_TIMEOUT))
        .map_err(transport)?;
    if let Some(code) = receive_handoff(&mut stream)? {
        return Ok(code);
    }
    stream.set_read_timeout(None).map_err(transport)?;
    drop(broker_transfer);
    drop(nodes_for_worker);
    let relay = std::thread::spawn(move || crate::node_relay::serve(nodes));
    write_frame(&mut stream, 0, &encoded).map_err(transport)?;
    if let Some(project) = &request.project {
        let sent = if verb == "call" {
            snapshot::send_call(project, &mut stream, &|| signals.check())
        } else {
            snapshot::send(project, &mut stream, &|| signals.check())
        };
        sent.map_err(|error| Error::input(format!("cannot prepare the hosted project: {error}")))?;
    }
    signals.start(&mut stream).map_err(transport)?;
    let outcome = loop {
        let (tag, data) = read_frame(&mut stream, MAX_REQUEST).map_err(transport)?;
        match tag {
            1 => write_output(io::stdout().lock(), &data)?,
            2 => write_output(io::stderr().lock(), &data)?,
            3 if data.len() == 1 => break data[0],
            _ => return Err(Error::usage("invalid FX host response")),
        }
    };
    let _ = relay.join();
    Ok(outcome)
}

fn receive_handoff(stream: &mut UnixStream) -> Result<Option<u8>, Error> {
    let (tag, data) = read_frame(stream, MAX_REQUEST).map_err(transport)?;
    match tag {
        HANDOFF_READY if data.is_empty() => Ok(None),
        2 => {
            write_output(io::stderr().lock(), &data)?;
            match read_frame(stream, 1).map_err(transport)? {
                (3, data) if data.len() == 1 => Ok(Some(data[0])),
                _ => Err(Error::usage("invalid FX host handoff refusal")),
            }
        }
        _ => Err(Error::usage("invalid FX host handoff")),
    }
}

fn write_output(mut output: impl Write, data: &[u8]) -> Result<(), Error> {
    output
        .write_all(data)
        .and_then(|()| output.flush())
        .map_err(transport)
}

fn broker() -> Result<u8, Error> {
    let stream = fd_three()?;
    let active = Arc::new(AtomicUsize::new(0));
    let end = loop {
        let [command, nodes] = match rights::recv(&stream) {
            Ok(Some(pair)) => pair,
            Ok(None) => break Ok(0),
            Err(error) => break Err(transport(error)),
        };
        let command = UnixStream::from(command);
        if active.fetch_add(1, Ordering::AcqRel) >= MAX_WORKERS {
            active.fetch_sub(1, Ordering::AcqRel);
            refusal(command, "too many active FX commands");
            continue;
        }
        let active = Arc::clone(&active);
        std::thread::spawn(move || {
            let _ = supervise(command, Some(nodes));
            active.fetch_sub(1, Ordering::AcqRel);
        });
    };
    // Even if the shell's broker channel fails, each active invocation still owns its stream.
    while active.load(Ordering::Acquire) != 0 {
        std::thread::sleep(Duration::from_millis(20));
    }
    end
}

fn supervise(mut stream: UnixStream, nodes: Option<OwnedFd>) -> Result<u8, Error> {
    stream
        .set_read_timeout(Some(HANDOFF_TIMEOUT))
        .map_err(transport)?;
    let nodes = match nodes {
        Some(nodes) => nodes,
        None => {
            let Some([nodes]) = rights::recv(&stream).map_err(transport)? else {
                return Ok(0);
            };
            nodes
        }
    };
    write_frame(&mut stream, HANDOFF_READY, &[]).map_err(transport)?;
    let (tag, bytes) = read_frame(&mut stream, MAX_REQUEST).map_err(transport)?;
    let request = match serde_json::from_slice::<Invocation>(&bytes) {
        Ok(request) if tag == 0 => request,
        _ => {
            refusal(stream, "invalid hosted command");
            return Ok(2);
        }
    };
    if !authorized_invocation(&request) {
        refusal(
            stream,
            "this command is unavailable through an FX host attachment",
        );
        return Ok(2);
    }
    let state = std::env::var_os(STATE)
        .map(PathBuf::from)
        .ok_or_else(|| Error::usage("the launcher did not configure private FX state"))?;
    let stage = match request.project.as_deref() {
        Some(project) if !project.starts_with(&state) && !state.starts_with(project) => {
            let inline = (request.args[0] == "call").then_some(project);
            match snapshot::receive(&state, &mut stream, inline) {
                Ok(stage) => Some(stage),
                Err(_) => {
                    refusal(
                        stream,
                        "the caller did not supply a complete hosted project",
                    );
                    return Ok(2);
                }
            }
        }
        Some(_) => {
            refusal(stream, "the hosted project overlaps private FX state");
            return Ok(2);
        }
        None => None,
    };
    if !matches!(read_frame(&mut stream, 0), Ok((signals::START, _))) {
        return Ok(2);
    }
    stream.set_read_timeout(None).map_err(transport)?;
    let cwd = if let (Some(project), Some(stage)) = (&request.project, &stage) {
        let cwd = stage.path().join(
            request
                .cwd
                .strip_prefix(project)
                .expect("validated workspace"),
        );
        std::fs::create_dir_all(&cwd)
            .map_err(|error| Error::io("hosted working directory", &error))?;
        cwd
    } else {
        state
    };
    let mut command = Command::new(std::env::current_exe().map_err(transport)?);
    command
        .args(&request.args)
        .current_dir(cwd)
        .env(invoker::VARIABLE, &request.invoker)
        .env(PROJECT_CWD, &request.cwd)
        .env(crate::node_relay::LOCATOR, "fd:4")
        .env_remove(crate::node_relay::WORK)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    restrict_network(&mut command, request.offline);
    if let (Some(project), Some(stage)) = (&request.project, &stage) {
        command
            .env(crate::node_relay::STAGE, stage.path())
            .env(crate::node_relay::PROJECT, project);
        if let Some(scratch) = &request.scratch {
            command.env(crate::node_relay::WORK, scratch);
        }
    }
    let nodes = rights::duplicate(nodes.as_raw_fd(), 10).map_err(transport)?;
    #[allow(unsafe_code)]
    unsafe {
        command.pre_exec(move || {
            if libc::dup2(nodes.as_raw_fd(), 4) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(_) => {
            refusal(stream, "cannot start the trusted FX engine");
            return Ok(2);
        }
    };
    drop(command);
    let control = stream.try_clone().map_err(transport)?;
    let stream = Arc::new(Mutex::new(stream));
    let status = std::thread::scope(|scope| {
        let stdout = child.stdout.take().expect("worker stdout pipe");
        let stderr = child.stderr.take().expect("worker stderr pipe");
        scope.spawn(|| relay_output(stdout, &stream, 1));
        scope.spawn(|| relay_output(stderr, &stream, 2));
        signals::wait(&mut child, control)
    })
    .map_err(transport)?;
    let code = status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .unwrap_or(130);
    let _ = write_frame(&mut *stream.lock().expect("worker output"), 3, &[code]);
    Ok(code)
}

fn authorized_invocation(request: &Invocation) -> bool {
    let Some(verb) = request.args.first().map(String::as_str) else {
        return false;
    };
    if !matches!(
        verb,
        "nodes" | "call" | "plan" | "run" | "resume" | "expand" | "price" | "identity" | "inspect"
    ) {
        return false;
    }
    if Invoker::from_value(Some(request.invoker.clone().into())).is_err()
        || !absolute_without_parents(&request.cwd)
    {
        return false;
    }
    match (&request.project, &request.scratch) {
        (Some(root), Some(scratch)) if authored(verb) => {
            absolute_without_parents(root)
                && request.cwd.starts_with(root)
                && snapshot::check_scratch(root, scratch)
        }
        (Some(root), None) if verb == "call" => {
            absolute_without_parents(root) && request.cwd.starts_with(root)
        }
        (None, None) => !needs_project(verb),
        _ => false,
    }
}

fn absolute_without_parents(path: &Path) -> bool {
    path.is_absolute() && !path.components().any(|part| part == Component::ParentDir)
}

fn restrict_network(command: &mut Command, offline: bool) {
    if offline {
        command.env(NETWORK_VARIABLE, "off");
    }
}

fn authored(verb: &str) -> bool {
    matches!(
        verb,
        "plan" | "run" | "resume" | "expand" | "price" | "identity"
    )
}

fn needs_project(verb: &str) -> bool {
    authored(verb) || verb == "call"
}

pub fn caller_cwd() -> Option<PathBuf> {
    std::env::var_os(PROJECT_CWD).map(PathBuf::from)
}

fn refusal(mut stream: UnixStream, message: &str) {
    let _ = write_frame(&mut stream, 2, format!("{message}\n").as_bytes());
    let _ = write_frame(&mut stream, 3, &[2]);
}

fn relay_output(mut reader: impl Read, stream: &Mutex<UnixStream>, tag: u8) {
    let mut buffer = [0; 8192];
    while let Ok(size) = reader.read(&mut buffer) {
        if size == 0 {
            break;
        }
        // A disconnected caller no longer observes output. This does not undo admission.
        let _ = write_frame(
            &mut *stream.lock().expect("worker output"),
            tag,
            &buffer[..size],
        );
    }
}

pub(crate) fn write_frame(output: &mut impl Write, tag: u8, data: &[u8]) -> io::Result<()> {
    let size = u32::try_from(data.len()).map_err(io::Error::other)?;
    let mut header = [tag; 5];
    header[1..].copy_from_slice(&size.to_be_bytes());
    output.write_all(&header)?;
    output.write_all(data)
}

pub(crate) fn read_frame(input: &mut impl Read, limit: usize) -> io::Result<(u8, Vec<u8>)> {
    let mut header = [0; 5];
    input.read_exact(&mut header)?;
    let size = u32::from_be_bytes(header[1..].try_into().expect("four byte frame size")) as usize;
    if size > limit {
        return Err(io::Error::other("host frame exceeds limit"));
    }
    let mut data = vec![0; size];
    input.read_exact(&mut data)?;
    Ok((header[0], data))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relayed_offline_flag_only_narrows_the_supervisors_transport_policy() {
        for (host, caller, expected) in [
            ("on", "on", "on"),
            ("on", " OFF ", "off"),
            ("off", "on", "off"),
            ("off", "off", "off"),
        ] {
            let mut command = Command::new("grida-fx");
            command.env(NETWORK_VARIABLE, host);
            let network = Network::from_env(&|_| Some(caller.to_owned()));
            restrict_network(&mut command, network == Network::Off);
            let network = command
                .get_envs()
                .find(|(name, _)| *name == NETWORK_VARIABLE)
                .and_then(|(_, value)| value)
                .and_then(|value| value.to_str());
            assert_eq!(network, Some(expected));
        }
    }
}
