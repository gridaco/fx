//! Send an operator's interrupt to one trusted worker. A closed relay is only
//! the loss of an observer and never requests cancellation.

use std::io;
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::process::{Child, ExitStatus};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use tokio::signal::unix::{SignalKind, signal};

const INTERRUPT: u8 = 4;
pub(super) const START: u8 = 7;

enum Phase {
    Preparing(Option<UnixStream>),
    Cancelled,
    Forwarding(UnixStream),
    Finished,
}

pub(super) struct Relay(Arc<Mutex<Phase>>);

impl Relay {
    pub(super) fn listen() -> io::Result<Self> {
        let (ready, installed) = mpsc::sync_channel(1);
        let phase = Arc::new(Mutex::new(Phase::Preparing(None)));
        let listening = Arc::clone(&phase);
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
                    loop {
                        let kind = tokio::select! {
                            Some(()) = interrupt.recv() => 0,
                            Some(()) = terminate.recv() => 1,
                            else => break,
                        };
                        let mut phase = listening.lock().expect("relay signal state");
                        match &mut *phase {
                            Phase::Preparing(stream) => {
                                if let Some(stream) = stream {
                                    let _ = stream.shutdown(Shutdown::Both);
                                }
                                *phase = Phase::Cancelled;
                                break;
                            }
                            Phase::Forwarding(stream) => {
                                if super::write_frame(stream, INTERRUPT, &[kind]).is_err() {
                                    break;
                                }
                            }
                            Phase::Cancelled | Phase::Finished => break,
                        }
                    }
                });
            })?;
        installed.recv().map_err(io::Error::other)??;
        Ok(Self(phase))
    }

    pub(super) fn preparing(&self, stream: &UnixStream) -> io::Result<()> {
        let mut phase = self.0.lock().expect("relay signal state");
        let Phase::Preparing(control) = &mut *phase else {
            return Err(cancelled());
        };
        *control = Some(stream.try_clone()?);
        Ok(())
    }

    pub(super) fn check(&self) -> io::Result<()> {
        if self.cancelled() {
            Err(cancelled())
        } else {
            Ok(())
        }
    }

    pub(super) fn cancelled(&self) -> bool {
        matches!(
            *self.0.lock().expect("relay signal state"),
            Phase::Cancelled
        )
    }

    /// Commit the request only when preparation finished without cancellation.
    pub(super) fn start(&self, stream: &mut UnixStream) -> io::Result<()> {
        let mut phase = self.0.lock().expect("relay signal state");
        let Phase::Preparing(Some(writer)) = &*phase else {
            return Err(cancelled());
        };
        let writer = writer.try_clone()?;
        writer.set_write_timeout(Some(Duration::from_secs(2)))?;
        super::write_frame(stream, START, &[])?;
        *phase = Phase::Forwarding(writer);
        Ok(())
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        *self.0.lock().expect("relay signal state") = Phase::Finished;
    }
}

fn cancelled() -> io::Error {
    io::Error::new(
        io::ErrorKind::Interrupted,
        "hosted command interrupted before dispatch",
    )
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
