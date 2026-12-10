//! Pass a fixed number of owned Unix descriptors in a single one-byte broker message.
#![allow(unsafe_code)]

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;

pub fn duplicate(fd: RawFd, minimum: RawFd) -> io::Result<OwnedFd> {
    let raw = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, minimum) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(raw) })
}

struct Message {
    control: Vec<usize>,
    byte: u8,
    bytes: libc::c_uint,
}

impl Message {
    fn new(count: usize) -> Self {
        let bytes = (count * std::mem::size_of::<RawFd>()) as libc::c_uint;
        let space = unsafe { libc::CMSG_SPACE(bytes) } as usize;
        Self {
            control: vec![0; space.div_ceil(std::mem::size_of::<usize>())],
            byte: 0,
            bytes,
        }
    }

    fn with_header<T>(
        &mut self,
        run: impl FnOnce(&mut libc::msghdr) -> io::Result<T>,
    ) -> io::Result<T> {
        let mut iov = libc::iovec {
            iov_base: (&mut self.byte as *mut u8).cast(),
            iov_len: 1,
        };
        let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
        message.msg_iov = &mut iov;
        message.msg_iovlen = 1;
        message.msg_control = self.control.as_mut_ptr().cast();
        message.msg_controllen = unsafe { libc::CMSG_SPACE(self.bytes) } as _;
        run(&mut message)
    }
}

pub fn send(socket: &UnixStream, fds: &[RawFd]) -> io::Result<()> {
    let mut message = Message::new(fds.len());
    let width = message.bytes;
    message.with_header(|message| unsafe {
        let header = libc::CMSG_FIRSTHDR(message);
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        (*header).cmsg_len = libc::CMSG_LEN(width) as _;
        std::ptr::copy_nonoverlapping(fds.as_ptr(), libc::CMSG_DATA(header).cast(), fds.len());
        retry(|| libc::sendmsg(socket.as_raw_fd(), message, 0)).map(|_| ())
    })
}

pub fn recv<const N: usize>(socket: &UnixStream) -> io::Result<Option<[OwnedFd; N]>> {
    Message::new(N).with_header(|message| unsafe {
        if retry(|| libc::recvmsg(socket.as_raw_fd(), message, 0))? == 0 {
            return Ok(None);
        }
        let header = libc::CMSG_FIRSTHDR(message);
        if header.is_null()
            || (*header).cmsg_level != libc::SOL_SOCKET
            || (*header).cmsg_type != libc::SCM_RIGHTS
        {
            return Err(io::Error::other("expected inherited FX channels"));
        }
        let bytes = ((*header).cmsg_len as usize).saturating_sub(libc::CMSG_LEN(0) as usize);
        let fds = std::slice::from_raw_parts(
            libc::CMSG_DATA(header).cast::<RawFd>(),
            bytes / std::mem::size_of::<RawFd>(),
        )
        .iter()
        .map(|&fd| OwnedFd::from_raw_fd(fd))
        .collect::<Vec<_>>();
        let fds: [OwnedFd; N] = fds
            .try_into()
            .map_err(|_| io::Error::other("incorrect number of FX channels"))?;
        if message.msg_flags & libc::MSG_CTRUNC != 0 {
            return Err(io::Error::other("incomplete FX channels"));
        }
        for fd in &fds {
            if libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) < 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(Some(fds))
    })
}

fn retry(mut syscall: impl FnMut() -> isize) -> io::Result<isize> {
    loop {
        let result = syscall();
        if result >= 0 {
            return Ok(result);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}
