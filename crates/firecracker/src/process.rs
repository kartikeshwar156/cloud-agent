//! A Firecracker process: one we started, or one an earlier host agent started and we took over.
//!
//! A process id alone does not say which process is meant: Linux uses ids again. The id plus the
//! start time does, and a pidfd keeps pointing at the same process for as long as it is open.

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use tokio::io::unix::AsyncFd;
use tokio::io::Interest;
use tokio::process::Child;

pub enum Process {
    Child(Child),
    Adopted(Adopted),
}

impl Process {
    pub fn pid(&self) -> Option<u32> {
        match self {
            Self::Child(c) => c.id(),
            Self::Adopted(a) => Some(a.pid),
        }
    }

    pub fn has_exited(&mut self) -> bool {
        match self {
            Self::Child(c) => matches!(c.try_wait(), Ok(Some(_))),
            Self::Adopted(a) => a.has_exited(),
        }
    }

    pub async fn wait(&mut self) {
        match self {
            Self::Child(c) => {
                let _ = c.wait().await;
            }
            Self::Adopted(a) => {
                while !a.has_exited() {
                    // A short limit, so that an error of the poller can't make this hang.
                    let _ = tokio::time::timeout(Duration::from_secs(1), a.fd.readable()).await;
                }
            }
        }
    }

    /// SIGKILL, without waiting for the end.
    pub fn kill(&mut self) {
        match self {
            Self::Child(c) => {
                let _ = c.start_kill();
            }
            Self::Adopted(a) => a.kill(),
        }
    }
}

/// A process we are not the parent of. A pidfd becomes readable when the process ends.
pub struct Adopted {
    pid: u32,
    fd: AsyncFd<OwnedFd>,
}

impl Adopted {
    /// Err: it is gone, or the id belongs to another process now.
    pub fn open(pid: u32, started: u64) -> Result<Self> {
        // SAFETY: pidfd_open takes two integers and returns a new fd, or -1.
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) };
        if fd < 0 {
            return Err(io::Error::last_os_error()).with_context(|| format!("opening process {pid}"));
        }
        // SAFETY: the kernel just gave us this fd, and nobody else owns it.
        let fd = unsafe { OwnedFd::from_raw_fd(fd as i32) };
        // Compared after opening: from here on the fd can't mean another process.
        if start_time(pid) != Some(started) {
            bail!("process {pid} is not the one that was saved");
        }
        // SAFETY: the AsyncFd owns the fd, so it stays open and the same while registered.
        let fd = unsafe { AsyncFd::register_with_interest(fd, Interest::READABLE)? };
        Ok(Self { pid, fd })
    }

    fn has_exited(&self) -> bool {
        let mut p = libc::pollfd { fd: self.fd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: `p` is one valid pollfd; a timeout of 0 returns at once.
        unsafe { libc::poll(&mut p, 1, 0) > 0 }
    }

    fn kill(&self) {
        // SAFETY: a signal to a process we hold a pidfd of; the siginfo pointer may be null.
        unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                self.fd.as_raw_fd(),
                libc::SIGKILL,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            );
        }
    }
}

/// When a process started, in clock ticks since the machine booted. None: there is no such
/// process, or it has ended and only waits for its parent.
pub fn start_time(pid: u32) -> Option<u64> {
    start_time_in(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

/// The name in field 2 may hold spaces and brackets, so count from the last bracket.
fn start_time_in(stat: &str) -> Option<u64> {
    let (_, rest) = stat.rsplit_once(')')?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    if matches!(fields.first()?, &"Z" | &"X") {
        return None;
    }
    fields.get(19)?.parse().ok() // field 22
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_start_time_is_read_from_proc() {
        let stat = |state: &str| format!("42 (a) b (c) {state} 1 42 42 0 -1 4194560 1 2 3 4 5 6 7 8 20 0 3 0 987654 1 2");
        assert_eq!(start_time_in(&stat("S")), Some(987654));
        assert_eq!(start_time_in(&stat("Z")), None, "ended");
        assert!(start_time(std::process::id()).is_some());
    }

    #[tokio::test]
    async fn only_the_saved_process_is_taken_over() {
        let mut child = tokio::process::Command::new("sleep").arg("60").spawn().unwrap();
        let pid = child.id().unwrap();
        let started = start_time(pid).unwrap();
        assert!(Adopted::open(pid, started + 1).is_err(), "the id belongs to another process now");

        let mut p = Process::Adopted(Adopted::open(pid, started).unwrap());
        assert!(!p.has_exited());
        assert!(tokio::time::timeout(Duration::from_millis(100), p.wait()).await.is_err(), "still running");
        p.kill();
        tokio::time::timeout(Duration::from_secs(5), p.wait()).await.expect("notices the end");
        assert!(p.has_exited());
        child.wait().await.unwrap();
        assert!(Adopted::open(pid, started).is_err(), "gone");
    }
}
