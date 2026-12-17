//! Single process-wide OS crash-detection watchdog for out-of-process plugin hosts.
//!
//! One background thread monitors every spawned plugin-host PID and flips
//! `bypassed` + `crashed` (`Ordering::Release`) on unexpected exit, keeping
//! the RT audio path completely syscall-free.

use core::{
    fmt,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::{
    sync::{Arc, Mutex, MutexGuard, OnceLock},
    thread::{self, JoinHandle},
};

const WATCHDOG_THREAD_NAME: &str = "tona-plugin-watchdog";

static NEXT_WATCH_TOKEN: AtomicU64 = AtomicU64::new(1);
static GLOBAL_WATCHDOG: OnceLock<ProcessWatchdog> = OnceLock::new();

/// Errors returned when constructing a standalone [`ProcessWatchdog`].
#[derive(Debug)]
pub enum WatchdogError {
    PollerInitFailed(std::io::Error),
    ThreadSpawnFailed(std::io::Error),
}

impl fmt::Display for WatchdogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PollerInitFailed(err) => write!(f, "watchdog poller init failed: {err}"),
            Self::ThreadSpawnFailed(err) => write!(f, "watchdog thread spawn failed: {err}"),
        }
    }
}

impl std::error::Error for WatchdogError {}

/// Shared metadata tracked per monitored PID across all OS backends.
struct WatchedMeta {
    pid: u32,
    active: Arc<AtomicBool>,
    bypassed: Arc<AtomicBool>,
    crashed: Arc<AtomicBool>,
}

impl WatchedMeta {
    fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    fn mark_crashed(&self) {
        if self.active.swap(false, Ordering::AcqRel) {
            crate::logging::debug!("watchdog: process {} exited unexpectedly", self.pid);
            self.bypassed.store(true, Ordering::Release);
            self.crashed.store(true, Ordering::Release);
        }
    }
}

enum WatchCommand {
    Add {
        token: u64,
        meta: WatchedMeta,
        handle: platform::PreparedHandle,
    },
    Remove {
        token: u64,
    },
    Shutdown,
}

struct WatchdogCore {
    commands: Mutex<Vec<WatchCommand>>,
    wake: platform::WakeHandle,
    enabled: bool,
}

impl fmt::Debug for WatchdogCore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WatchdogCore")
            .field("enabled", &self.enabled)
            .finish_non_exhaustive()
    }
}

impl WatchdogCore {
    fn push_command(&self, cmd: WatchCommand) {
        if !self.enabled {
            return;
        }
        {
            let mut queue = lock_recover(&self.commands, "watchdog command queue");
            queue.push(cmd);
        }
        self.wake.wake();
    }

    fn drain_commands(&self) -> Vec<WatchCommand> {
        let mut queue = lock_recover(&self.commands, "watchdog command queue");
        core::mem::take(&mut *queue)
    }
}

/// RAII registration guard returned by [`ProcessWatchdog::register`].
#[derive(Debug)]
pub struct WatchdogGuard {
    core: Option<Arc<WatchdogCore>>,
    token: u64,
    pid: u32,
    active: Arc<AtomicBool>,
}

impl WatchdogGuard {
    #[must_use]
    pub const fn pid(&self) -> u32 {
        self.pid
    }
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    /// Synchronously disarms crash reporting and schedules OS handle removal.
    pub fn disarm(&mut self) {
        if self.active.swap(false, Ordering::AcqRel)
            && let Some(core) = self.core.take()
        {
            core.push_command(WatchCommand::Remove { token: self.token });
        }
    }
}

impl Drop for WatchdogGuard {
    fn drop(&mut self) {
        self.disarm();
    }
}

/// Single-thread OS process crash-detection watchdog.
#[derive(Debug)]
pub struct ProcessWatchdog {
    core: Arc<WatchdogCore>,
    thread: Option<JoinHandle<()>>,
}

impl ProcessWatchdog {
    /// Returns the lazily initialized process-wide [`ProcessWatchdog`] singleton (never panics).
    #[must_use]
    pub fn global() -> &'static Self {
        GLOBAL_WATCHDOG.get_or_init(|| match Self::start() {
            Ok(wd) => wd,
            Err(err) => {
                crate::logging::error!("ProcessWatchdog::global() init failed ({err}); degraded");
                Self::disabled()
            }
        })
    }

    /// Starts a standalone [`ProcessWatchdog`] with its own OS poller and thread.
    ///
    /// # Errors
    /// Returns [`WatchdogError`] if poller creation or thread spawn fails.
    pub fn start() -> Result<Self, WatchdogError> {
        let (poller, wake) = platform::create_poller().map_err(WatchdogError::PollerInitFailed)?;
        let core = Arc::new(WatchdogCore {
            commands: Mutex::new(Vec::new()),
            wake,
            enabled: true,
        });
        let thread_core = Arc::clone(&core);
        let handle = thread::Builder::new()
            .name(WATCHDOG_THREAD_NAME.to_string())
            .spawn(move || platform::run_watcher_loop(poller, thread_core))
            .map_err(WatchdogError::ThreadSpawnFailed)?;
        Ok(Self {
            core,
            thread: Some(handle),
        })
    }

    fn disabled() -> Self {
        Self {
            core: Arc::new(WatchdogCore {
                commands: Mutex::new(Vec::new()),
                wake: platform::WakeHandle::noop(),
                enabled: false,
            }),
            thread: None,
        }
    }

    /// Registers `pid` for crash detection and returns an RAII [`WatchdogGuard`].
    #[must_use]
    pub fn register(
        &self,
        pid: u32,
        bypassed: Arc<AtomicBool>,
        crashed: Arc<AtomicBool>,
    ) -> WatchdogGuard {
        let token = NEXT_WATCH_TOKEN.fetch_add(1, Ordering::Relaxed);
        let active = Arc::new(AtomicBool::new(true));
        let meta = WatchedMeta {
            pid,
            active: Arc::clone(&active),
            bypassed,
            crashed,
        };

        if !self.core.enabled {
            if platform::is_pid_already_dead(pid) {
                meta.mark_crashed();
            }
            return WatchdogGuard {
                core: None,
                token,
                pid,
                active,
            };
        }

        match platform::prepare_pid_handle(pid) {
            platform::PrepareOutcome::Ready(handle) => {
                self.core.push_command(WatchCommand::Add {
                    token,
                    meta,
                    handle,
                });
                WatchdogGuard {
                    core: Some(Arc::clone(&self.core)),
                    token,
                    pid,
                    active,
                }
            }
            platform::PrepareOutcome::AlreadyExited => {
                meta.mark_crashed();
                WatchdogGuard {
                    core: None,
                    token,
                    pid,
                    active,
                }
            }
        }
    }
}

impl Drop for ProcessWatchdog {
    fn drop(&mut self) {
        self.core.push_command(WatchCommand::Shutdown);
        if let Some(handle) = self.thread.take()
            && let Err(panic_payload) = handle.join()
        {
            crate::logging::warn!("ProcessWatchdog thread panicked: {panic_payload:?}");
        }
    }
}

fn lock_recover<'a, T>(mutex: &'a Mutex<T>, label: &'static str) -> MutexGuard<'a, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            crate::logging::warn!("Recovering poisoned mutex in {label}");
            poisoned.into_inner()
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use core::{
        sync::atomic::{AtomicI32, Ordering},
        time::Duration,
    };
    use std::{
        collections::HashMap,
        io,
        os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        sync::Arc,
    };

    use super::{WatchCommand, WatchdogCore, WatchedMeta};

    const CLOSED_FD: i32 = -1;
    const WAKE_EPOLL_TOKEN: u64 = 0;
    const EPOLL_BATCH_SIZE: usize = 64;
    const EPOLL_INFINITE_MS: libc::c_int = -1;
    const FALLBACK_POLL_MS: libc::c_int = 25;
    const ERROR_RETRY_SLEEP: Duration = Duration::from_millis(50);

    pub enum PreparedHandle {
        PidFd(OwnedFd),
        FallbackPoll,
    }
    pub enum PrepareOutcome {
        Ready(PreparedHandle),
        AlreadyExited,
    }

    pub struct WakeHandle {
        fd: AtomicI32,
        owns_fd: bool,
    }

    impl WakeHandle {
        pub const fn noop() -> Self {
            Self {
                fd: AtomicI32::new(CLOSED_FD),
                owns_fd: false,
            }
        }
        pub fn wake(&self) {
            let fd = self.fd.load(Ordering::Acquire);
            if fd < 0 {
                return;
            }
            let inc: u64 = 1;
            // SAFETY: Writes 8-byte increment to non-blocking `eventfd`.
            if unsafe { libc::write(fd, (&raw const inc).cast(), size_of::<u64>()) } < 0 {
                let err = io::Error::last_os_error();
                if err.kind() != io::ErrorKind::WouldBlock
                    && err.kind() != io::ErrorKind::Interrupted
                {
                    crate::logging::debug!("watchdog: eventfd wake failed: {err}");
                }
            }
        }
    }

    impl Drop for WakeHandle {
        fn drop(&mut self) {
            if self.owns_fd {
                let fd = self.fd.swap(CLOSED_FD, Ordering::AcqRel);
                if fd >= 0 {
                    // SAFETY: `WakeHandle` exclusively owns this duplicated wake fd.
                    if unsafe { libc::close(fd) } != 0 {
                        crate::logging::debug!(
                            "watchdog: close({fd}) failed: {}",
                            io::Error::last_os_error()
                        );
                    }
                }
            }
        }
    }

    pub struct Poller {
        epoll: OwnedFd,
        wake_read: OwnedFd,
    }

    pub fn create_poller() -> Result<(Poller, WakeHandle), io::Error> {
        // SAFETY: Allocates an `EPOLL_CLOEXEC` epoll descriptor.
        let epoll_raw = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) };
        if epoll_raw < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `epoll_raw >= 0` is uniquely owned.
        let epoll = unsafe { OwnedFd::from_raw_fd(epoll_raw) };
        // SAFETY: Allocates a non-blocking `CLOEXEC` eventfd.
        let efd_raw = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
        if efd_raw < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `efd_raw >= 0` is uniquely owned.
        let wake_read = unsafe { OwnedFd::from_raw_fd(efd_raw) };
        // SAFETY: Duplicates `wake_read` with `FD_CLOEXEC` for separate `WakeHandle` ownership.
        let wake_dup = unsafe { libc::fcntl(wake_read.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
        if wake_dup < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut ev = libc::epoll_event {
            events: libc::EPOLLIN as u32,
            u64: WAKE_EPOLL_TOKEN,
        };
        // SAFETY: Registers `wake_read` on `epoll`.
        if unsafe {
            libc::epoll_ctl(
                epoll.as_raw_fd(),
                libc::EPOLL_CTL_ADD,
                wake_read.as_raw_fd(),
                &raw mut ev,
            )
        } != 0
        {
            let err = io::Error::last_os_error();
            // SAFETY: Closing raw duplicated fd on init error.
            if unsafe { libc::close(wake_dup) } != 0 {
                crate::logging::debug!("watchdog: close(wake_dup) error during init cleanup");
            }
            return Err(err);
        }
        Ok((
            Poller { epoll, wake_read },
            WakeHandle {
                fd: AtomicI32::new(wake_dup),
                owns_fd: true,
            },
        ))
    }

    pub fn prepare_pid_handle(pid: u32) -> PrepareOutcome {
        if pid == 0 {
            return PrepareOutcome::AlreadyExited;
        }
        // SAFETY: `SYS_pidfd_open(pid, 0)` opens a pollable process descriptor.
        let raw_rc = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0u32) };
        if raw_rc >= 0 && (raw_rc as usize) <= (RawFd::MAX as usize) {
            let fd = (raw_rc as usize) as RawFd;
            // SAFETY: Queries descriptor flags on freshly created pidfd.
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
            if flags >= 0 {
                // SAFETY: Sets `FD_CLOEXEC` on freshly created pidfd.
                let rc = unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) };
                if rc != 0 {
                    crate::logging::debug!("watchdog: FD_CLOEXEC failed on pidfd {pid}");
                }
            }
            // SAFETY: `fd >= 0` is uniquely owned.
            return PrepareOutcome::Ready(PreparedHandle::PidFd(unsafe {
                OwnedFd::from_raw_fd(fd)
            }));
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ENOSYS) {
            return if is_pid_already_dead(pid) {
                PrepareOutcome::AlreadyExited
            } else {
                PrepareOutcome::Ready(PreparedHandle::FallbackPoll)
            };
        }
        crate::logging::warn!("watchdog: pidfd_open({pid}) failed ({err}); treating as exited");
        PrepareOutcome::AlreadyExited
    }

    pub fn is_pid_already_dead(pid: u32) -> bool {
        if pid == 0 {
            return true;
        }
        // SAFETY: Zero-initialized POD `siginfo_t` per `waitid(2)`.
        let mut siginfo: libc::siginfo_t = unsafe { core::mem::zeroed() };
        // SAFETY: `WEXITED | WNOHANG | WNOWAIT` probes direct child exit without reaping.
        let rc = unsafe {
            libc::waitid(
                libc::P_PID,
                libc::id_t::from(pid),
                &raw mut siginfo,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if rc == 0 {
            return siginfo.si_signo != 0;
        }
        if io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD) {
            // SAFETY: `kill(pid, 0)` probes liveness without sending a signal.
            let krc = unsafe { libc::kill(pid as libc::pid_t, 0) };
            return krc != 0 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        }
        false
    }

    fn drain_eventfd(fd: RawFd) {
        let mut counter: u64 = 0;
        // SAFETY: Reads 8-byte counter from non-blocking `eventfd`.
        if unsafe { libc::read(fd, (&raw mut counter).cast(), size_of::<u64>()) } < 0 {
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::WouldBlock && err.kind() != io::ErrorKind::Interrupted {
                crate::logging::debug!("watchdog: eventfd read failed: {err}");
            }
        }
    }

    fn epoll_remove(epoll_fd: RawFd, fd: RawFd) {
        // SAFETY: `epoll_fd` and `fd` are open descriptors.
        if unsafe { libc::epoll_ctl(epoll_fd, libc::EPOLL_CTL_DEL, fd, core::ptr::null_mut()) } != 0
        {
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(libc::ENOENT) && err.raw_os_error() != Some(libc::EBADF) {
                crate::logging::debug!("watchdog: epoll_ctl(DEL, {fd}) failed: {err}");
            }
        }
    }

    pub fn run_watcher_loop(poller: Poller, core: Arc<WatchdogCore>) {
        let epoll_fd = poller.epoll.as_raw_fd();
        let wake_fd = poller.wake_read.as_raw_fd();
        let mut watched: HashMap<u64, (WatchedMeta, OwnedFd)> = HashMap::new();
        let mut fallback: HashMap<u64, WatchedMeta> = HashMap::new();
        let mut events = [libc::epoll_event { events: 0, u64: 0 }; EPOLL_BATCH_SIZE];

        loop {
            for cmd in core.drain_commands() {
                match cmd {
                    WatchCommand::Shutdown => return,
                    WatchCommand::Remove { token } => {
                        if let Some((_, pidfd)) = watched.remove(&token) {
                            epoll_remove(epoll_fd, pidfd.as_raw_fd());
                        }
                        if fallback.remove(&token).is_none() {}
                    }
                    WatchCommand::Add {
                        token,
                        meta,
                        handle,
                    } => {
                        if !meta.is_active() {
                            continue;
                        }
                        match handle {
                            PreparedHandle::PidFd(pidfd) => {
                                let mut ev = libc::epoll_event {
                                    events: libc::EPOLLIN as u32,
                                    u64: token,
                                };
                                // SAFETY: Registers `pidfd` on `epoll_fd`.
                                if unsafe {
                                    libc::epoll_ctl(
                                        epoll_fd,
                                        libc::EPOLL_CTL_ADD,
                                        pidfd.as_raw_fd(),
                                        &raw mut ev,
                                    )
                                } == 0
                                {
                                    watched.insert(token, (meta, pidfd));
                                } else {
                                    crate::logging::warn!(
                                        "watchdog: epoll ADD pid {} failed: {}",
                                        meta.pid,
                                        io::Error::last_os_error()
                                    );
                                    meta.mark_crashed();
                                }
                            }
                            PreparedHandle::FallbackPoll => {
                                fallback.insert(token, meta);
                            }
                        }
                    }
                }
            }

            if !fallback.is_empty() {
                let exited: Vec<u64> = fallback
                    .iter()
                    .filter_map(|(&t, m)| {
                        (!m.is_active() || is_pid_already_dead(m.pid)).then_some(t)
                    })
                    .collect();
                for tok in exited {
                    if let Some(m) = fallback.remove(&tok) {
                        m.mark_crashed();
                    }
                }
            }

            let timeout_ms = if fallback.is_empty() {
                EPOLL_INFINITE_MS
            } else {
                FALLBACK_POLL_MS
            };
            // SAFETY: `events` is a writable stack array of `EPOLL_BATCH_SIZE` items.
            let n = unsafe {
                libc::epoll_wait(
                    epoll_fd,
                    events.as_mut_ptr(),
                    events.len() as libc::c_int,
                    timeout_ms,
                )
            };
            if n < 0 {
                let err = io::Error::last_os_error();
                if err.kind() != io::ErrorKind::Interrupted {
                    crate::logging::error!("watchdog: epoll_wait failed: {err}");
                    std::thread::sleep(ERROR_RETRY_SLEEP);
                }
                continue;
            }
            for ev in &events[..n as usize] {
                let token = ev.u64;
                if token == WAKE_EPOLL_TOKEN {
                    drain_eventfd(wake_fd);
                } else if let Some((meta, pidfd)) = watched.remove(&token) {
                    epoll_remove(epoll_fd, pidfd.as_raw_fd());
                    meta.mark_crashed();
                }
            }
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "freebsd"))]
mod platform {
    use core::{
        sync::atomic::{AtomicI32, Ordering},
        time::Duration,
    };
    use std::{
        collections::HashMap,
        io,
        os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        sync::Arc,
    };

    use super::{WatchCommand, WatchdogCore, WatchedMeta};

    const CLOSED_FD: i32 = -1;
    const KEVENT_BATCH_SIZE: usize = 64;
    const WAKE_BYTE: [u8; 1] = [1u8];
    const DRAIN_BUF_LEN: usize = 64;
    const ERROR_RETRY_SLEEP: Duration = Duration::from_millis(50);

    pub struct PreparedHandle;
    pub enum PrepareOutcome {
        Ready(PreparedHandle),
        AlreadyExited,
    }
    pub struct WakeHandle {
        fd: AtomicI32,
        owns_fd: bool,
    }

    impl WakeHandle {
        pub const fn noop() -> Self {
            Self {
                fd: AtomicI32::new(CLOSED_FD),
                owns_fd: false,
            }
        }
        pub fn wake(&self) {
            let fd = self.fd.load(Ordering::Acquire);
            if fd >= 0 {
                // SAFETY: Writes 1-byte wake token to non-blocking pipe.
                if unsafe { libc::write(fd, WAKE_BYTE.as_ptr().cast(), WAKE_BYTE.len()) } < 0 {
                    let err = io::Error::last_os_error();
                    if err.kind() != io::ErrorKind::WouldBlock
                        && err.kind() != io::ErrorKind::Interrupted
                    {
                        crate::logging::debug!("watchdog: kqueue wake write failed: {err}");
                    }
                }
            }
        }
    }

    impl Drop for WakeHandle {
        fn drop(&mut self) {
            if self.owns_fd {
                let fd = self.fd.swap(CLOSED_FD, Ordering::AcqRel);
                if fd >= 0 {
                    // SAFETY: `WakeHandle` owns the wake pipe write descriptor exclusively.
                    if unsafe { libc::close(fd) } != 0 {
                        crate::logging::debug!(
                            "watchdog: close({fd}) failed: {}",
                            io::Error::last_os_error()
                        );
                    }
                }
            }
        }
    }

    pub struct Poller {
        kq: OwnedFd,
        wake_read: OwnedFd,
    }

    fn set_nonblock_cloexec(fd: RawFd) -> Result<(), io::Error> {
        // SAFETY: Queries status flags on open pipe descriptor.
        let fl = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if fl < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: Sets `O_NONBLOCK` on open pipe descriptor.
        if unsafe { libc::fcntl(fd, libc::F_SETFL, fl | libc::O_NONBLOCK) } < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: Queries descriptor flags on open pipe descriptor.
        let fdf = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        if fdf < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: Sets `FD_CLOEXEC` on open pipe descriptor.
        if unsafe { libc::fcntl(fd, libc::F_SETFD, fdf | libc::FD_CLOEXEC) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn create_poller() -> Result<(Poller, WakeHandle), io::Error> {
        // SAFETY: Allocates kqueue descriptor.
        let kq_raw = unsafe { libc::kqueue() };
        if kq_raw < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `kq_raw >= 0` is uniquely owned.
        let kq = unsafe { OwnedFd::from_raw_fd(kq_raw) };
        // SAFETY: Queries descriptor flags on kqueue.
        let kqf = unsafe { libc::fcntl(kq.as_raw_fd(), libc::F_GETFD) };
        if kqf >= 0 {
            // SAFETY: Sets `FD_CLOEXEC` on kqueue.
            let rc = unsafe { libc::fcntl(kq.as_raw_fd(), libc::F_SETFD, kqf | libc::FD_CLOEXEC) };
            if rc != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        let mut fds = [CLOSED_FD; 2];
        // SAFETY: Creating wake pipe.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `fds[0]` is uniquely owned.
        let wake_read = unsafe { OwnedFd::from_raw_fd(fds[0]) };
        if let Err(err) =
            set_nonblock_cloexec(wake_read.as_raw_fd()).and_then(|()| set_nonblock_cloexec(fds[1]))
        {
            // SAFETY: Closing raw write fd on setup error.
            if unsafe { libc::close(fds[1]) } != 0 {
                crate::logging::debug!("watchdog: close(wake_write) failed during init cleanup");
            }
            return Err(err);
        }
        kevent_ctl(
            kq.as_raw_fd(),
            wake_read.as_raw_fd() as usize,
            libc::EVFILT_READ,
            libc::EV_ADD,
            0,
            core::ptr::null_mut(),
        )?;
        Ok((
            Poller { kq, wake_read },
            WakeHandle {
                fd: AtomicI32::new(fds[1]),
                owns_fd: true,
            },
        ))
    }

    pub fn prepare_pid_handle(pid: u32) -> PrepareOutcome {
        if pid == 0 || is_pid_already_dead(pid) {
            PrepareOutcome::AlreadyExited
        } else {
            PrepareOutcome::Ready(PreparedHandle)
        }
    }

    #[cfg(target_os = "macos")]
    pub fn is_pid_already_dead(pid: u32) -> bool {
        if pid == 0 {
            return true;
        }
        // SAFETY: macOS `libproc` `proc_pidinfo` C ABI signature matches `<libproc.h>`.
        unsafe extern "C" {
            fn proc_pidinfo(
                pid: libc::c_int,
                flavor: libc::c_int,
                arg: u64,
                buf: *mut libc::c_void,
                sz: libc::c_int,
            ) -> libc::c_int;
        }
        let mut info = [0u8; 128];
        // SAFETY: Valid writable stack buffer for `proc_pidinfo(PROC_PIDTASKINFO=4)`.
        if unsafe {
            proc_pidinfo(
                pid as libc::c_int,
                4,
                0,
                info.as_mut_ptr().cast(),
                info.len() as libc::c_int,
            )
        } <= 0
        {
            return true;
        }
        // SAFETY: `kill(pid, 0)` probes liveness without sending a signal.
        let kill_failed = unsafe { libc::kill(pid as libc::pid_t, 0) != 0 };
        kill_failed && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    }

    #[cfg(target_os = "freebsd")]
    pub fn is_pid_already_dead(pid: u32) -> bool {
        // SAFETY: `kill(pid, 0)` probes liveness without sending a signal.
        pid == 0
            || (unsafe { libc::kill(pid as libc::pid_t, 0) != 0 }
                && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH))
    }

    fn kevent_ctl(
        kq: RawFd,
        ident: usize,
        filter: i16,
        flags: u16,
        fflags: u32,
        udata: *mut libc::c_void,
    ) -> Result<(), io::Error> {
        // SAFETY: `libc::kevent` is a POD C struct.
        let mut ev: libc::kevent = unsafe { core::mem::zeroed() };
        ev.ident = ident;
        ev.filter = filter;
        ev.flags = flags;
        ev.fflags = fflags;
        ev.udata = udata;
        // SAFETY: Valid `kq` and `&raw const ev`.
        if unsafe {
            libc::kevent(
                kq,
                &raw const ev,
                1,
                core::ptr::null_mut(),
                0,
                core::ptr::null(),
            )
        } < 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn drain_pipe(fd: RawFd) {
        let mut buf = [0u8; DRAIN_BUF_LEN];
        // SAFETY: Non-blocking drain into valid stack buffer.
        while unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) } > 0 {}
    }

    pub fn run_watcher_loop(poller: Poller, core: Arc<WatchdogCore>) {
        let kq = poller.kq.as_raw_fd();
        let wake_fd = poller.wake_read.as_raw_fd();
        let mut watched: HashMap<u64, WatchedMeta> = HashMap::new();
        // SAFETY: `libc::kevent` is a POD C struct.
        let mut events: [libc::kevent; KEVENT_BATCH_SIZE] =
            [unsafe { core::mem::zeroed() }; KEVENT_BATCH_SIZE];

        loop {
            for cmd in core.drain_commands() {
                match cmd {
                    WatchCommand::Shutdown => return,
                    WatchCommand::Remove { token } => {
                        if let Some(m) = watched.remove(&token)
                            && let Err(err) = kevent_ctl(
                                kq,
                                m.pid as usize,
                                libc::EVFILT_PROC,
                                libc::EV_DELETE,
                                libc::NOTE_EXIT,
                                core::ptr::null_mut(),
                            )
                        {
                            crate::logging::debug!("watchdog: kevent EV_DELETE failed: {err}");
                        }
                    }
                    WatchCommand::Add {
                        token,
                        meta,
                        handle: PreparedHandle,
                    } => {
                        if !meta.is_active() {
                            continue;
                        }
                        let reg = kevent_ctl(
                            kq,
                            meta.pid as usize,
                            libc::EVFILT_PROC,
                            libc::EV_ADD | libc::EV_ONESHOT,
                            libc::NOTE_EXIT,
                            token as usize as *mut libc::c_void,
                        );
                        if reg.is_err() || is_pid_already_dead(meta.pid) {
                            if let Err(err) = kevent_ctl(
                                kq,
                                meta.pid as usize,
                                libc::EVFILT_PROC,
                                libc::EV_DELETE,
                                libc::NOTE_EXIT,
                                core::ptr::null_mut(),
                            ) {
                                crate::logging::debug!("watchdog: fast-exit cleanup failed: {err}");
                            }
                            meta.mark_crashed();
                        } else {
                            watched.insert(token, meta);
                        }
                    }
                }
            }
            // SAFETY: Valid `kq` and writable `events`.
            let n = unsafe {
                libc::kevent(
                    kq,
                    core::ptr::null(),
                    0,
                    events.as_mut_ptr(),
                    events.len() as libc::c_int,
                    core::ptr::null(),
                )
            };
            if n < 0 {
                let err = io::Error::last_os_error();
                if err.kind() != io::ErrorKind::Interrupted {
                    crate::logging::error!("watchdog: kevent wait failed: {err}");
                    std::thread::sleep(ERROR_RETRY_SLEEP);
                }
                continue;
            }
            for ev in &events[..n as usize] {
                if ev.filter == libc::EVFILT_READ && ev.ident == wake_fd as usize {
                    drain_pipe(wake_fd);
                } else if ev.filter == libc::EVFILT_PROC
                    && let Some(meta) = watched.remove(&(ev.udata as usize as u64))
                {
                    meta.mark_crashed();
                }
            }
        }
    }
}

#[cfg(windows)]
mod platform {
    use core::{ffi::c_void, ptr};
    use std::{collections::HashMap, io, sync::Arc};

    use super::{WatchCommand, WatchdogCore, WatchedMeta};

    type Handle = *mut c_void;
    type Bool = i32;

    const PROCESS_SYNCHRONIZE: u32 = 0x0010_0000;
    const WAIT_OBJECT_0: u32 = 0;
    const WAIT_TIMEOUT: u32 = 0x0000_0102;
    const WAIT_INFINITE: u32 = 0xFFFF_FFFF;
    const MAX_HANDLES_PER_CHUNK: usize = 63;
    const MULTI_CHUNK_ROTATE_MS: u32 = 25;

    // SAFETY: Win32 `kernel32` process/event synchronization FFI signatures match Microsoft SDK.
    unsafe extern "system" {
        fn OpenProcess(desired_access: u32, inherit_handle: Bool, process_id: u32) -> Handle;
        fn CreateEventW(
            attrs: *mut c_void,
            manual_reset: Bool,
            initial: Bool,
            name: *const u16,
        ) -> Handle;
        fn SetEvent(event: Handle) -> Bool;
        fn WaitForMultipleObjects(
            count: u32,
            handles: *const Handle,
            wait_all: Bool,
            ms: u32,
        ) -> u32;
        fn CloseHandle(object: Handle) -> Bool;
    }

    pub struct OwnedWinHandle(Handle);
    // SAFETY: Win32 kernel handles are thread-safe.
    unsafe impl Send for OwnedWinHandle {}
    // SAFETY: Win32 event handles can be signaled concurrently via `SetEvent`.
    unsafe impl Sync for OwnedWinHandle {}

    impl Drop for OwnedWinHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `OwnedWinHandle` owns the handle exclusively.
                if unsafe { CloseHandle(self.0) } == 0 {
                    crate::logging::debug!(
                        "watchdog: CloseHandle failed: {}",
                        io::Error::last_os_error()
                    );
                }
            }
        }
    }

    pub type PreparedHandle = OwnedWinHandle;
    pub enum PrepareOutcome {
        Ready(PreparedHandle),
        AlreadyExited,
    }
    pub struct WakeHandle {
        event: Arc<OwnedWinHandle>,
    }

    impl WakeHandle {
        pub fn noop() -> Self {
            Self {
                event: Arc::new(OwnedWinHandle(ptr::null_mut())),
            }
        }
        pub fn wake(&self) {
            if !self.event.0.is_null() {
                // SAFETY: Live auto-reset Win32 event handle.
                if unsafe { SetEvent(self.event.0) } == 0 {
                    crate::logging::debug!(
                        "watchdog: SetEvent failed: {}",
                        io::Error::last_os_error()
                    );
                }
            }
        }
    }

    pub struct Poller {
        wake_event: Arc<OwnedWinHandle>,
    }

    pub fn create_poller() -> Result<(Poller, WakeHandle), io::Error> {
        // SAFETY: Creates unnamed auto-reset Win32 event.
        let raw = unsafe { CreateEventW(ptr::null_mut(), 0, 0, ptr::null()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        let shared = Arc::new(OwnedWinHandle(raw));
        Ok((
            Poller {
                wake_event: Arc::clone(&shared),
            },
            WakeHandle { event: shared },
        ))
    }

    pub fn prepare_pid_handle(pid: u32) -> PrepareOutcome {
        if pid == 0 {
            return PrepareOutcome::AlreadyExited;
        }
        // SAFETY: Opens process handle with `SYNCHRONIZE` right.
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        if handle.is_null() {
            PrepareOutcome::AlreadyExited
        } else {
            PrepareOutcome::Ready(OwnedWinHandle(handle))
        }
    }

    pub fn is_pid_already_dead(pid: u32) -> bool {
        if pid == 0 {
            return true;
        }
        // SAFETY: Probes process existence/signaled state.
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        if handle.is_null() {
            return true;
        }
        let arr = [handle];
        // SAFETY: Zero-timeout poll on valid handle.
        let rc = unsafe { WaitForMultipleObjects(1, arr.as_ptr(), 0, 0) };
        // SAFETY: Closes temporary probe handle.
        if unsafe { CloseHandle(handle) } == 0 {
            crate::logging::debug!("watchdog: probe CloseHandle failed");
        }
        rc == WAIT_OBJECT_0
    }

    pub fn run_watcher_loop(poller: Poller, core: Arc<WatchdogCore>) {
        let mut watched: HashMap<u64, (WatchedMeta, OwnedWinHandle)> = HashMap::new();
        let mut cursor: usize = 0;

        loop {
            for cmd in core.drain_commands() {
                match cmd {
                    WatchCommand::Shutdown => return,
                    WatchCommand::Remove { token } => if watched.remove(&token).is_none() {},
                    WatchCommand::Add {
                        token,
                        meta,
                        handle,
                    } => {
                        if meta.is_active() {
                            watched.insert(token, (meta, handle));
                        }
                    }
                }
            }
            let tokens: Vec<u64> = watched.keys().copied().collect();
            let chunks = tokens.len().div_ceil(MAX_HANDLES_PER_CHUNK).max(1);
            cursor %= chunks;
            let start = cursor * MAX_HANDLES_PER_CHUNK;
            let slice = if tokens.is_empty() {
                &[][..]
            } else {
                &tokens[start..(start + MAX_HANDLES_PER_CHUNK).min(tokens.len())]
            };
            let mut handles = Vec::with_capacity(slice.len() + 1);
            handles.push(poller.wake_event.0);
            for &tok in slice {
                if let Some((_, h)) = watched.get(&tok) {
                    handles.push(h.0);
                }
            }
            let wait_ms = if chunks > 1 {
                MULTI_CHUNK_ROTATE_MS
            } else {
                WAIT_INFINITE
            };
            // SAFETY: `handles` holds `1..=64` live Win32 handles.
            let rc = unsafe {
                WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, wait_ms)
            };
            if rc == WAIT_TIMEOUT {
                cursor = (cursor + 1) % chunks;
                continue;
            }
            let idx = rc.saturating_sub(WAIT_OBJECT_0) as usize;
            if idx >= 1
                && idx < handles.len()
                && let Some((meta, _)) = watched.remove(&slice[idx - 1])
            {
                meta.mark_crashed();
            }
        }
    }
}

#[cfg(all(
    unix,
    not(any(target_os = "linux", target_os = "macos", target_os = "freebsd"))
))]
mod platform {
    use core::time::Duration;
    use std::{collections::HashMap, io, sync::Arc};

    use super::{WatchCommand, WatchdogCore, WatchedMeta};

    const POLL_INTERVAL: Duration = Duration::from_millis(25);
    pub struct PreparedHandle;
    pub enum PrepareOutcome {
        Ready(PreparedHandle),
        AlreadyExited,
    }
    pub struct WakeHandle;
    impl WakeHandle {
        pub const fn noop() -> Self {
            Self
        }
        pub const fn wake(&self) {}
    }
    pub struct Poller;
    pub const fn create_poller() -> Result<(Poller, WakeHandle), io::Error> {
        Ok((Poller, WakeHandle))
    }
    pub fn prepare_pid_handle(pid: u32) -> PrepareOutcome {
        if is_pid_already_dead(pid) {
            PrepareOutcome::AlreadyExited
        } else {
            PrepareOutcome::Ready(PreparedHandle)
        }
    }
    pub fn is_pid_already_dead(pid: u32) -> bool {
        // SAFETY: `kill(pid, 0)` probes liveness without sending a signal.
        pid == 0
            || (unsafe { libc::kill(pid as libc::pid_t, 0) != 0 }
                && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH))
    }
    pub fn run_watcher_loop(_poller: Poller, core: Arc<WatchdogCore>) {
        let mut watched: HashMap<u64, WatchedMeta> = HashMap::new();
        loop {
            for cmd in core.drain_commands() {
                match cmd {
                    WatchCommand::Shutdown => return,
                    WatchCommand::Remove { token } => if watched.remove(&token).is_none() {},
                    WatchCommand::Add {
                        token,
                        meta,
                        handle: PreparedHandle,
                    } => {
                        if meta.is_active() {
                            watched.insert(token, meta);
                        }
                    }
                }
            }
            let exited: Vec<u64> = watched
                .iter()
                .filter_map(|(&t, m)| (!m.is_active() || is_pid_already_dead(m.pid)).then_some(t))
                .collect();
            for tok in exited {
                if let Some(m) = watched.remove(&tok) {
                    m.mark_crashed();
                }
            }
            std::thread::sleep(POLL_INTERVAL);
        }
    }
}
