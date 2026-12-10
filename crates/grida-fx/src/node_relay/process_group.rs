//! Confirm that a caller-owned group has no process that can still execute.

use rustix::io::Errno;
use rustix::process::{Pid, Signal, kill_process_group, test_kill_process_group};
use std::io;
use std::time::Duration;
use tokio::process::Child;
use tokio::time::{Instant, sleep, timeout_at};

const GRACE: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(20);

enum State {
    Absent,
    TerminatedOnly,
    Unconfirmed,
}

pub(super) async fn end(child: &mut Child, pid: Option<u32>) -> io::Result<()> {
    let group = pid
        .and_then(|pid| i32::try_from(pid).ok())
        .filter(|pid| *pid > 1)
        .and_then(Pid::from_raw)
        .ok_or_else(|| io::Error::other("the authored node host group is unavailable"))?;
    match kill_process_group(group, Signal::KILL) {
        // Some kernels say EPERM when a group has only zombies. The later
        // observation still has to prove that no member can execute.
        Ok(()) | Err(Errno::SRCH | Errno::PERM) => {}
        Err(error) => return Err(error.into()),
    }
    let deadline = Instant::now() + GRACE;
    timeout_at(deadline, child.wait())
        .await
        .map_err(|_| io::Error::other("the authored node host did not exit"))??;
    confirm(deadline, || group_state(group, deadline)).await
}

async fn confirm(
    deadline: Instant,
    mut observe: impl FnMut() -> io::Result<State>,
) -> io::Result<()> {
    let mut previously_terminated = false;
    while Instant::now() < deadline {
        // The kernel can keep a killed group discoverable until the descendants' new parents
        // collect their exit statuses. Check twice so a single walk racing exit cannot certify it.
        match observe()? {
            State::Absent => return Ok(()),
            State::TerminatedOnly if previously_terminated => return Ok(()),
            State::TerminatedOnly => previously_terminated = true,
            State::Unconfirmed => previously_terminated = false,
        }
        sleep(POLL).await;
    }
    Err(io::Error::other(
        "the authored node host group did not exit",
    ))
}

fn group_state(group: Pid, deadline: Instant) -> io::Result<State> {
    match test_kill_process_group(group) {
        Err(Errno::SRCH) => Ok(State::Absent),
        Ok(()) | Err(Errno::PERM) => {
            if only_terminated_members(group, deadline)? {
                Ok(State::TerminatedOnly)
            } else {
                Ok(State::Unconfirmed)
            }
        }
        Err(error) => Err(error.into()),
    }
}

#[cfg(target_os = "linux")]
fn only_terminated_members(group: Pid, deadline: Instant) -> io::Result<bool> {
    use std::{fs, path::Path};

    let unavailable = || io::Error::other("authored group membership in /proc is unavailable");
    if fs::read_link("/proc/self")? != Path::new(&std::process::id().to_string()) {
        return Err(unavailable());
    }
    let mountinfo = fs::read_to_string("/proc/self/mountinfo")?;
    let mut visible = false;
    for (mount, filesystem) in mountinfo.lines().filter_map(|line| line.split_once(" - ")) {
        if mount.split_ascii_whitespace().nth(4) != Some("/proc") {
            continue;
        }
        let mut fields = filesystem.split_ascii_whitespace();
        if fields.next() != Some("proc") {
            return Err(unavailable());
        }
        let options = fields.nth(1).ok_or_else(unavailable)?;
        if options.split(',').any(|option| {
            option.starts_with("hidepid=") && !matches!(option, "hidepid=0" | "hidepid=off")
        }) {
            return Err(unavailable());
        }
        visible = true;
    }
    if !visible {
        return Err(unavailable());
    }

    let mut found = false;
    for entry in fs::read_dir("/proc")? {
        if Instant::now() >= deadline {
            return Ok(false);
        }
        let entry = entry?;
        let name = entry.file_name();
        if name.is_empty() || !name.as_encoded_bytes().iter().all(u8::is_ascii_digit) {
            continue;
        }
        let stat = match fs::read(entry.path().join("stat")) {
            Ok(stat) => stat,
            Err(error)
                if error.kind() == io::ErrorKind::NotFound
                    || error.raw_os_error() == Some(libc::ESRCH) =>
            {
                continue;
            }
            Err(error) => return Err(error),
        };
        let (member_group, terminated) = linux_stat(&stat).ok_or_else(unavailable)?;
        if member_group == group.as_raw_pid() {
            if !terminated {
                return Ok(false);
            }
            found = true;
        }
    }
    Ok(found)
}

#[cfg(target_os = "linux")]
fn linux_stat(stat: &[u8]) -> Option<(i32, bool)> {
    // comm may contain spaces, parentheses or bytes that are not UTF-8.
    let end_of_comm = stat.iter().rposition(|&byte| byte == b')')?;
    let mut fields = std::str::from_utf8(stat.get(end_of_comm + 1..)?)
        .ok()?
        .split_ascii_whitespace();
    let state = fields.next()?;
    let group = fields.nth(1)?.parse().ok()?;
    let threads: u32 = fields.nth(14)?.parse().ok()?;
    // A multithreaded process can report a zombie leader while other threads are still alive.
    Some((group, matches!(state, "Z" | "X") && threads == 1))
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn only_terminated_members(group: Pid, deadline: Instant) -> io::Result<bool> {
    use rustix::process::test_kill_process;
    use std::mem::size_of;

    // <sys/proc_info.h> exposes this selector for proc_listpids.
    const PROC_PGRP_ONLY: u32 = 2;
    // XNU libproc's BSD info lookup searches retained zombies when arg is nonzero.
    const INCLUDE_ZOMBIES: u64 = 1;
    let group_id = group.as_raw_pid() as u32;
    let listed = unsafe { libc::proc_listpids(PROC_PGRP_ONLY, group_id, std::ptr::null_mut(), 0) };
    let pid_size = size_of::<libc::pid_t>();
    let Ok(listed) = usize::try_from(listed) else {
        return Err(io::Error::last_os_error());
    };
    let mut members = vec![0; listed / pid_size + 16];
    let capacity = i32::try_from(members.len() * pid_size).map_err(io::Error::other)?;
    let listed = unsafe {
        libc::proc_listpids(
            PROC_PGRP_ONLY,
            group_id,
            members.as_mut_ptr().cast(),
            capacity,
        )
    };
    if listed <= 0 || listed >= capacity || !(listed as usize).is_multiple_of(pid_size) {
        return Ok(false);
    }

    let mut found = false;
    for &pid in &members[..listed as usize / pid_size] {
        if Instant::now() >= deadline {
            return Ok(false);
        }
        let Some(pid) = Pid::from_raw(pid) else {
            continue;
        };
        let mut info = std::mem::MaybeUninit::<libc::proc_bsdshortinfo>::zeroed();
        let size = size_of::<libc::proc_bsdshortinfo>() as i32;
        let read = unsafe {
            libc::proc_pidinfo(
                pid.as_raw_pid(),
                libc::PROC_PIDT_SHORTBSDINFO,
                INCLUDE_ZOMBIES,
                info.as_mut_ptr().cast(),
                size,
            )
        };
        if read != size {
            if test_kill_process(pid) == Err(Errno::SRCH) {
                continue;
            }
            return Ok(false);
        }
        let info = unsafe { info.assume_init() };
        if info.pbsi_pgid == group_id {
            if info.pbsi_status != libc::SZOMB {
                return Ok(false);
            }
            found = true;
        }
    }
    Ok(found)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn only_terminated_members(_group: Pid, _deadline: Instant) -> io::Result<bool> {
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn confirmation_requires_evidence_after_an_observed_live_member() {
        let states = [
            State::TerminatedOnly,
            State::Unconfirmed,
            State::TerminatedOnly,
            State::TerminatedOnly,
        ];
        let mut observations = 0;
        let mut states = states.into_iter();
        confirm(Instant::now() + GRACE, || {
            observations += 1;
            Ok(states.next().unwrap())
        })
        .await
        .unwrap();
        assert_eq!(observations, 4);
    }

    #[tokio::test]
    async fn unavailable_or_overdue_evidence_leaves_cleanup_unverified() {
        let error = confirm(Instant::now() + GRACE, || {
            Err(io::ErrorKind::PermissionDenied.into())
        })
        .await
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        let error = confirm(Instant::now() + POLL, || Ok(State::Unconfirmed))
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "the authored node host group did not exit"
        );
    }

    #[tokio::test]
    async fn kernel_observation_distinguishes_a_live_group_from_a_terminal_zombie() {
        use std::process::Stdio;

        let mut child = tokio::process::Command::new("/bin/sh")
            .args(["-c", "read ignored"])
            .process_group(0)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = child.id().unwrap();
        let group = Pid::from_raw(i32::try_from(pid).unwrap()).unwrap();
        let deadline = Instant::now() + GRACE;
        assert!(matches!(
            group_state(group, deadline).unwrap(),
            State::Unconfirmed
        ));
        // Closing stdin ends the shell, but keeping its Child without waiting leaves it a zombie.
        drop(child.stdin.take());
        confirm(deadline, || group_state(group, deadline))
            .await
            .unwrap();
        assert!(child.wait().await.unwrap().code().is_some());
    }

    #[tokio::test]
    async fn a_living_descendant_keeps_the_group_unconfirmed_after_its_leader_exits() {
        use std::process::Stdio;
        use tokio::io::{AsyncBufReadExt, BufReader};

        let mut leader = tokio::process::Command::new("/bin/sh")
            .args([
                "-c",
                "sleep 300 </dev/null >/dev/null 2>&1 & printf '%s\n' \"$!\"",
            ])
            .process_group(0)
            .kill_on_drop(true)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = leader.id().unwrap();
        let group = Pid::from_raw(i32::try_from(pid).unwrap()).unwrap();
        let mut descendant = String::new();
        let mut output = BufReader::new(leader.stdout.take().unwrap());
        output.read_line(&mut descendant).await.unwrap();
        let status = leader.wait().await.unwrap();
        let before = group_state(group, Instant::now() + GRACE);
        let ended = end(&mut leader, Some(pid)).await;

        assert!(status.success());
        assert_ne!(descendant.trim().parse::<u32>().unwrap(), pid);
        assert!(matches!(before.unwrap(), State::Unconfirmed));
        ended.unwrap();
        assert!(matches!(
            group_state(group, Instant::now() + GRACE).unwrap(),
            State::Absent | State::TerminatedOnly
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_stat_requires_every_thread_to_be_terminal() {
        // Fields 6 through 19 follow pgrp. Include a closing parenthesis within comm.
        assert_eq!(
            linux_stat(b"123 (tricky ) command) Z 12 34 0 0 0 0 0 0 0 0 0 0 0 0 0 0 1"),
            Some((34, true))
        );
        assert_eq!(
            linux_stat(b"123 (command) Z 12 34 0 0 0 0 0 0 0 0 0 0 0 0 0 0 2"),
            Some((34, false))
        );
        assert_eq!(
            linux_stat(b"123 (command) D 12 34 0 0 0 0 0 0 0 0 0 0 0 0 0 0 1"),
            Some((34, false))
        );
        assert_eq!(linux_stat(b"123 (command) Z 12 34"), None);
    }
}
