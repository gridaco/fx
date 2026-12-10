//! Send an operator's interrupt to one trusted worker. A closed relay is only
//! the loss of an observer and never requests cancellation.

use std::io;
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::process::{Child, ExitStatus};
use std::sync::mpsc;
use std::time::Duration;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::oneshot;

const INTERRUPT: u8 = 4;

pub(super) struct Relay(oneshot::Sender<UnixStream>);

impl Relay {
    pub(super) fn listen() -> io::Result<Self> {
        let (ready, installed) = mpsc::sync_channel(1);
        let (attach, channel) = oneshot::channel();
        std::thread::Builder::new()
            .name("grida-fx-relay-signals".into())
            .spawn(move || {
                let listeners = || -> io::Result<_> {
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()?;
                    let (interrupt, terminate) = {
                        let _entered = runtime.enter();
                        (
                            signal(SignalKind::interrupt())?,
                            signal(SignalKind::terminate())?,
                        )
                    };
                    Ok((runtime, interrupt, terminate))
                };
                let (runtime, mut interrupt, mut terminate) = match listeners() {
                    Ok(listeners) => listeners,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                if ready.send(Ok(())).is_err() {
                    return;
                }
                runtime.block_on(async move {
                    // Do not interleave signal frames with the initial request or project data.
                    let Ok(mut stream) = channel.await else {
                        return;
                    };
                    loop {
                        let kind = tokio::select! {
                            Some(()) = interrupt.recv() => 0,
                            Some(()) = terminate.recv() => 1,
                            else => break,
                        };
                        if super::write_frame(&mut stream, INTERRUPT, &[kind]).is_err() {
                            break;
                        }
                    }
                });
            })?;
        installed.recv().map_err(io::Error::other)??;
        Ok(Self(attach))
    }

    /// Enable forwarding after the request and its snapshot have been sent.
    pub(super) fn forward(self, stream: &UnixStream) -> io::Result<()> {
        let writer = stream.try_clone()?;
        writer.set_write_timeout(Some(Duration::from_secs(2)))?;
        self.0
            .send(writer)
            .map_err(|_| io::Error::other("cannot listen for operator interrupts"))
    }
}

pub(super) fn wait(child: &mut Child, control: UnixStream) -> io::Result<ExitStatus> {
    let reader = control.try_clone()?;
    std::thread::scope(|scope| {
        let (send, receive) = mpsc::sync_channel(8);
        scope.spawn(move || read_signals(reader, send));
        let status = wait_for_child(child, &receive);
        let _ = control.shutdown(Shutdown::Read);
        drop(receive);
        status
    })
}

fn read_signals(mut stream: UnixStream, send: mpsc::SyncSender<i32>) {
    while let Ok((INTERRUPT, data)) = super::read_frame(&mut stream, 1) {
        let signal = match data.as_slice() {
            [0] => libc::SIGINT,
            [1] => libc::SIGTERM,
            _ => return,
        };
        if send.send(signal).is_err() {
            return;
        }
    }
}

#[allow(unsafe_code)]
fn wait_for_child(child: &mut Child, signals: &mpsc::Receiver<i32>) -> io::Result<ExitStatus> {
    let pid = i32::try_from(child.id()).map_err(io::Error::other)?;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        match signals.recv_timeout(Duration::from_millis(25)) {
            Ok(signal) => {
                // This thread alone reaps the worker, so its PID cannot have been reassigned.
                unsafe { libc::kill(pid, signal) };
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return child.wait(),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}
