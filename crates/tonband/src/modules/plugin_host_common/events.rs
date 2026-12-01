//! Separate RT audio and non-RT control kernel event pairs and period-scaled
//! wait bounds for out-of-process plugin IPC.
//!
//! - Unix: non-blocking inherited `pipe(2)` file descriptors waited with `poll(2)`
//!   and `EINTR` retry (zero busy-spinning on the audio thread).
//! - Windows: named auto-reset Win32 events (`CreateEventW` / `OpenEventW` /
//!   `SetEvent` / `WaitForSingleObject`).
//!
//! Using two independent [`KernelEventPair`] channels ([`DualKernelEvents`])
//! guarantees control RPC traffic never collides with or falsely wakes an RT
//! audio block wait.

use core::{
    fmt,
    sync::atomic::{AtomicU32, AtomicU64, Ordering},
    time::Duration,
};
use std::time::Instant;

/// Default plugin-wait ceiling before an audio device period is configured (`100 ms`).
pub const DEFAULT_PLUGIN_WAIT_BOUND: Duration = Duration::from_millis(100);

/// Default plugin-wait ceiling in nanoseconds (`100 ms`).
const DEFAULT_PLUGIN_WAIT_BOUND_NS: u64 = 100_000_000;

/// Nanoseconds per second for exact integer period scaling.
const NANOS_PER_SECOND: u128 = 1_000_000_000;

/// Period multiplier (`2 × period`) used to compute dynamic plugin wait bounds.
const PERIOD_WAIT_MULTIPLIER: u128 = 2;

/// Current process-wide plugin-wait ceiling in nanoseconds.
///
/// Updated when the audio device opens/closes; read on the RT audio thread once
/// per out-of-process plugin block wait.
static PLUGIN_WAIT_BOUND_NS: AtomicU64 = AtomicU64::new(DEFAULT_PLUGIN_WAIT_BOUND_NS);

/// Updates the process-wide plugin-wait ceiling.
pub fn set_plugin_wait_bound(bound: Duration) {
    let clamped_ns = bound.as_nanos().min(u128::from(u64::MAX)) as u64;
    PLUGIN_WAIT_BOUND_NS.store(clamped_ns, Ordering::Release);
}

/// Restores the default no-device plugin-wait ceiling (`100 ms`).
pub fn reset_plugin_wait_bound() {
    set_plugin_wait_bound(DEFAULT_PLUGIN_WAIT_BOUND);
}

/// Returns the current process-wide plugin-wait ceiling.
#[must_use]
pub fn plugin_wait_timeout() -> Duration {
    Duration::from_nanos(PLUGIN_WAIT_BOUND_NS.load(Ordering::Acquire))
}

/// Computes the dynamic plugin-wait bound for a given audio period:
/// `min(100 ms, 2 × frames / sample_rate)`.
///
/// Falls back to [`DEFAULT_PLUGIN_WAIT_BOUND`] if `frames == 0` or `sample_rate == 0`.
#[must_use]
pub const fn plugin_wait_bound_for_period(frames: usize, sample_rate: usize) -> Duration {
    if frames == 0 || sample_rate == 0 {
        return DEFAULT_PLUGIN_WAIT_BOUND;
    }
    let two_period_ns =
        ((frames as u128) * PERIOD_WAIT_MULTIPLIER * NANOS_PER_SECOND) / (sample_rate as u128);
    let max_ns = DEFAULT_PLUGIN_WAIT_BOUND_NS as u128;
    let clamped_ns = if two_period_ns < max_ns {
        two_period_ns as u64
    } else {
        DEFAULT_PLUGIN_WAIT_BOUND_NS
    };
    Duration::from_nanos(clamped_ns)
}

/// Errors produced while creating, attaching, or signaling a [`KernelEventPair`].
#[derive(Debug)]
pub enum EventError {
    /// OS pipe creation failed (Unix).
    PipeCreationFailed(std::io::Error),
    /// Setting non-blocking or `CLOEXEC` flags failed (Unix).
    DescriptorConfigFailed(std::io::Error),
    /// Caller supplied an invalid or duplicate file descriptor.
    InvalidDescriptor {
        /// Read descriptor passed by caller.
        read_fd: i32,
        /// Write descriptor passed by caller.
        write_fd: i32,
    },
    /// Signaling failed because the endpoint is closed or not owned by this side.
    InvalidEndpoint,
    /// Peer closed its read end (`EPIPE`).
    Disconnected,
    /// OS error writing wakeup notification.
    SignalFailed(std::io::Error),
    /// OS error creating or opening a named Win32 event.
    WindowsEventFailed {
        /// Event object name.
        name: String,
        /// Underlying OS error.
        source: std::io::Error,
    },
}

impl fmt::Display for EventError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PipeCreationFailed(err) => write!(f, "failed to create IPC pipe: {err}"),
            Self::DescriptorConfigFailed(err) => {
                write!(f, "failed to configure IPC descriptor flags: {err}")
            }
            Self::InvalidDescriptor { read_fd, write_fd } => {
                write!(
                    f,
                    "invalid inherited IPC descriptors (read={read_fd}, write={write_fd})"
                )
            }
            Self::InvalidEndpoint => f.write_str("IPC event endpoint is closed or unavailable"),
            Self::Disconnected => f.write_str("IPC event peer disconnected"),
            Self::SignalFailed(err) => write!(f, "failed to signal IPC event: {err}"),
            Self::WindowsEventFailed { name, source } => {
                write!(f, "failed to create/open Win32 event '{name}': {source}")
            }
        }
    }
}

impl std::error::Error for EventError {}

/// Errors returned while waiting on a [`KernelEventPair`] or block response counter.
#[derive(Debug)]
pub enum EventWaitError {
    /// Deadline elapsed before the expected completion arrived.
    TimedOut,
    /// Peer closed the signaling pipe / event handle (`POLLHUP` / EOF).
    Disconnected,
    /// Wait attempted on an uninitialized or already-closed endpoint.
    InvalidEndpoint,
    /// Underlying OS wait failure.
    Io(std::io::Error),
}

impl fmt::Display for EventWaitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TimedOut => f.write_str("timed out waiting for plugin host response"),
            Self::Disconnected => f.write_str("plugin host event channel disconnected"),
            Self::InvalidEndpoint => f.write_str("wait attempted on closed IPC event endpoint"),
            Self::Io(err) => write!(f, "IPC event wait I/O error: {err}"),
        }
    }
}

impl std::error::Error for EventWaitError {}

/// Bidirectional kernel event signaling pair between DAW (engine) and plugin host daemon.
#[derive(Debug)]
pub struct KernelEventPair {
    imp: platform::Imp,
}

impl KernelEventPair {
    /// Allocates a new OS event pair on the DAW side.
    ///
    /// On Unix, DAW-side FDs are marked `FD_CLOEXEC` while daemon-side FDs remain
    /// inheritable across `exec`; call [`Self::close_daemon_ends`] immediately after
    /// spawning the child process.
    ///
    /// # Errors
    ///
    /// Returns [`EventError`] if pipe or Win32 event creation fails.
    pub fn new() -> Result<Self, EventError> {
        Ok(Self {
            imp: platform::Imp::new()?,
        })
    }

    /// Attaches on the daemon side to inherited Unix pipe descriptors.
    ///
    /// # Errors
    ///
    /// Returns [`EventError`] if either descriptor is negative, equal, or cannot be configured.
    #[cfg(unix)]
    pub fn from_inherited_fds(host_read_fd: i32, host_write_fd: i32) -> Result<Self, EventError> {
        Ok(Self {
            imp: platform::Imp::from_inherited_fds(host_read_fd, host_write_fd)?,
        })
    }

    /// Attaches on the daemon side to named Win32 auto-reset events.
    ///
    /// # Errors
    ///
    /// Returns [`EventError`] if either named event cannot be opened.
    #[cfg(windows)]
    pub fn from_named_events(
        daw_to_host_name: &str,
        host_to_daw_name: &str,
    ) -> Result<Self, EventError> {
        Ok(Self {
            imp: platform::Imp::from_named_events(daw_to_host_name, host_to_daw_name)?,
        })
    }

    /// Returns the inherited read FD to pass to the plugin host child process (Unix).
    #[cfg(unix)]
    #[must_use]
    pub fn daemon_read_fd(&self) -> Option<i32> {
        self.imp.daemon_read_fd()
    }

    /// Returns the inherited write FD to pass to the plugin host child process (Unix).
    #[cfg(unix)]
    #[must_use]
    pub fn daemon_write_fd(&self) -> Option<i32> {
        self.imp.daemon_write_fd()
    }

    /// Returns the DAW -> plugin host Win32 event name (Windows).
    #[cfg(windows)]
    #[must_use]
    pub fn daw_to_host_name(&self) -> &str {
        self.imp.daw_to_host_name()
    }

    /// Returns the plugin host -> DAW Win32 event name (Windows).
    #[cfg(windows)]
    #[must_use]
    pub fn host_to_daw_name(&self) -> &str {
        self.imp.host_to_daw_name()
    }

    /// Closes parent copies of daemon-side pipe ends after `Command::spawn()`.
    ///
    /// Unix only: Win32 wake events are opened by name in the daemon, so the parent holds no
    /// daemon-side handles to close.
    #[cfg(unix)]
    pub fn close_daemon_ends(&self) {
        self.imp.close_daemon_ends();
    }

    /// Wakes the plugin host daemon (DAW -> plugin host direction).
    ///
    /// # Errors
    ///
    /// Returns [`EventError::Disconnected`] if the daemon has closed its read end,
    /// or [`EventError::SignalFailed`] on OS write failure.
    pub fn signal_host(&self) -> Result<(), EventError> {
        self.imp.signal_host()
    }

    /// Waits up to `timeout` for a wakeup from the plugin host daemon (plugin host -> DAW).
    ///
    /// # Errors
    ///
    /// Returns [`EventWaitError::TimedOut`], [`EventWaitError::Disconnected`], or [`EventWaitError::Io`].
    pub fn wait_host(&self, timeout: Duration) -> Result<(), EventWaitError> {
        self.imp.wait_host(timeout)
    }

    /// Wakes the DAW audio/control caller (plugin host -> DAW direction).
    ///
    /// # Errors
    ///
    /// Returns [`EventError::Disconnected`] if the DAW has closed its read end,
    /// or [`EventError::SignalFailed`] on OS write failure.
    pub fn signal_daw(&self) -> Result<(), EventError> {
        self.imp.signal_daw()
    }

    /// Waits up to `timeout` for a wakeup from the DAW (DAW -> plugin host).
    ///
    /// # Errors
    ///
    /// Returns [`EventWaitError::TimedOut`], [`EventWaitError::Disconnected`], or [`EventWaitError::Io`].
    pub fn wait_daw(&self, timeout: Duration) -> Result<(), EventWaitError> {
        self.imp.wait_daw(timeout)
    }

    /// Blocks indefinitely until woken by the DAW (used by plugin daemon worker loops).
    ///
    /// # Errors
    ///
    /// Returns [`EventWaitError::Disconnected`] on parent exit or [`EventWaitError::Io`].
    pub fn wait_daw_forever(&self) -> Result<(), EventWaitError> {
        self.imp.wait_daw_forever()
    }
}

/// Pair of completely independent [`KernelEventPair`] channels: one dedicated to
/// real-time audio block lockstep and one dedicated to non-RT control RPCs.
#[derive(Debug)]
pub struct DualKernelEvents {
    /// Dedicated RT audio block request/response signaling channel.
    pub audio: KernelEventPair,
    /// Dedicated non-RT control RPC request/response signaling channel.
    pub control: KernelEventPair,
}

impl DualKernelEvents {
    /// Allocates both the audio and control [`KernelEventPair`] channels.
    ///
    /// # Errors
    ///
    /// Returns [`EventError`] if either kernel event pair fails to allocate.
    pub fn new() -> Result<Self, EventError> {
        let audio = KernelEventPair::new()?;
        let control = KernelEventPair::new()?;
        Ok(Self { audio, control })
    }

    /// Attaches on the daemon side to all four inherited Unix pipe FDs.
    ///
    /// # Errors
    ///
    /// Returns [`EventError`] if any descriptor is invalid or cannot be configured.
    #[cfg(unix)]
    pub fn from_inherited_fds(
        audio_read_fd: i32,
        audio_write_fd: i32,
        ctrl_read_fd: i32,
        ctrl_write_fd: i32,
    ) -> Result<Self, EventError> {
        let audio = KernelEventPair::from_inherited_fds(audio_read_fd, audio_write_fd)?;
        let control = KernelEventPair::from_inherited_fds(ctrl_read_fd, ctrl_write_fd)?;
        Ok(Self { audio, control })
    }

    /// Attaches on the daemon side to all four named Win32 auto-reset events.
    ///
    /// # Errors
    ///
    /// Returns [`EventError`] if any named event cannot be opened.
    #[cfg(windows)]
    pub fn from_named_events(
        audio_d2h: &str,
        audio_h2d: &str,
        ctrl_d2h: &str,
        ctrl_h2d: &str,
    ) -> Result<Self, EventError> {
        let audio = KernelEventPair::from_named_events(audio_d2h, audio_h2d)?;
        let control = KernelEventPair::from_named_events(ctrl_d2h, ctrl_h2d)?;
        Ok(Self { audio, control })
    }

    /// Closes parent copies of daemon-side pipe ends on both channels after `spawn()` (Unix).
    #[cfg(unix)]
    pub fn close_daemon_ends(&self) {
        self.audio.close_daemon_ends();
        self.control.close_daemon_ends();
    }

    /// Wakes both audio and control daemon worker loops (used during graceful shutdown).
    pub fn signal_all_host(&self) {
        if let Err(err) = self.audio.signal_host() {
            crate::logging::debug!("DualKernelEvents: audio shutdown signal failed: {err}");
        }
        if let Err(err) = self.control.signal_host() {
            crate::logging::debug!("DualKernelEvents: control shutdown signal failed: {err}");
        }
    }
}

/// Waits for `counter` to advance past `expected` using kernel blocking on `events`.
///
/// Callers MUST capture `expected = counter.load(Ordering::Acquire)` **before**
/// signaling the host so an early completion is retained in the event pipe and
/// never missed. Spurious wakeups that leave `counter == expected` keep waiting
/// for the remaining deadline without busy-spinning.
///
/// # Errors
///
/// Returns [`EventWaitError::TimedOut`], [`EventWaitError::Disconnected`], or
/// [`EventWaitError::Io`].
pub fn wait_block_response(
    counter: &AtomicU32,
    expected: u32,
    events: &KernelEventPair,
    timeout: Duration,
) -> Result<(), EventWaitError> {
    let start = Instant::now();
    loop {
        let remaining = timeout.saturating_sub(start.elapsed());
        match events.wait_host(remaining) {
            Ok(()) => {
                // Pair with daemon's `Release` increment published prior to `signal_daw`.
                if counter.load(Ordering::Acquire) != expected {
                    return Ok(());
                }
                if start.elapsed() >= timeout {
                    return Err(EventWaitError::TimedOut);
                }
            }
            Err(EventWaitError::TimedOut) => {
                if counter.load(Ordering::Acquire) != expected {
                    return Ok(());
                }
                return Err(EventWaitError::TimedOut);
            }
            Err(EventWaitError::Disconnected) => {
                if counter.load(Ordering::Acquire) != expected {
                    return Ok(());
                }
                return Err(EventWaitError::Disconnected);
            }
            Err(err) => return Err(err),
        }
    }
}

#[cfg(unix)]
mod platform {
    use core::{
        sync::atomic::{AtomicI32, Ordering},
        time::Duration,
    };
    use std::{io, time::Instant};

    use super::{EventError, EventWaitError};

    /// Sentinel indicating a closed or unowned file descriptor slot.
    const CLOSED_FD: i32 = -1;

    /// Single wakeup token written to signaling pipes.
    const WAKE_TOKEN: [u8; 1] = [1u8];

    /// Stack scratch buffer size for draining coalesced pipe wake tokens.
    const DRAIN_BUFFER_BYTES: usize = 64;

    /// Minimum positive `poll(2)` timeout in milliseconds to prevent sub-ms busy-spins.
    const MIN_POSITIVE_POLL_MS: u128 = 1;

    /// Blocking `poll(2)` timeout value meaning wait indefinitely.
    const POLL_INFINITE_MS: libc::c_int = -1;

    #[derive(Debug)]
    pub struct Imp {
        daw_to_host_read: AtomicI32,
        daw_to_host_write: AtomicI32,
        host_to_daw_read: AtomicI32,
        host_to_daw_write: AtomicI32,
    }

    impl Imp {
        pub fn new() -> Result<Self, EventError> {
            let (d2h_r, d2h_w) = create_pipe_pair()?;
            let (h2d_r, h2d_w) = match create_pipe_pair() {
                Ok(pair) => pair,
                Err(err) => {
                    close_fd(d2h_r);
                    close_fd(d2h_w);
                    return Err(err);
                }
            };

            let pair = Self {
                daw_to_host_read: AtomicI32::new(d2h_r),
                daw_to_host_write: AtomicI32::new(d2h_w),
                host_to_daw_read: AtomicI32::new(h2d_r),
                host_to_daw_write: AtomicI32::new(h2d_w),
            };

            // All four descriptors are non-blocking so signal/drain never stall.
            for fd in [d2h_r, d2h_w, h2d_r, h2d_w] {
                set_nonblocking(fd)?;
            }
            // DAW-owned ends must NOT leak into spawned plugin child processes.
            set_cloexec(d2h_w)?;
            set_cloexec(h2d_r)?;

            Ok(pair)
        }

        pub fn from_inherited_fds(
            host_read_fd: i32,
            host_write_fd: i32,
        ) -> Result<Self, EventError> {
            if host_read_fd < 0 || host_write_fd < 0 || host_read_fd == host_write_fd {
                return Err(EventError::InvalidDescriptor {
                    read_fd: host_read_fd,
                    write_fd: host_write_fd,
                });
            }
            set_nonblocking(host_read_fd)?;
            set_nonblocking(host_write_fd)?;
            set_cloexec(host_read_fd)?;
            set_cloexec(host_write_fd)?;
            Ok(Self {
                daw_to_host_read: AtomicI32::new(host_read_fd),
                daw_to_host_write: AtomicI32::new(CLOSED_FD),
                host_to_daw_read: AtomicI32::new(CLOSED_FD),
                host_to_daw_write: AtomicI32::new(host_write_fd),
            })
        }

        pub fn daemon_read_fd(&self) -> Option<i32> {
            let fd = self.daw_to_host_read.load(Ordering::Acquire);
            (fd >= 0).then_some(fd)
        }

        pub fn daemon_write_fd(&self) -> Option<i32> {
            let fd = self.host_to_daw_write.load(Ordering::Acquire);
            (fd >= 0).then_some(fd)
        }

        pub fn close_daemon_ends(&self) {
            close_atomic_fd(&self.daw_to_host_read);
            close_atomic_fd(&self.host_to_daw_write);
        }

        pub fn signal_host(&self) -> Result<(), EventError> {
            write_wake_byte(self.daw_to_host_write.load(Ordering::Acquire))
        }

        pub fn wait_host(&self, timeout: Duration) -> Result<(), EventWaitError> {
            poll_and_drain(self.host_to_daw_read.load(Ordering::Acquire), Some(timeout))
        }

        pub fn signal_daw(&self) -> Result<(), EventError> {
            write_wake_byte(self.host_to_daw_write.load(Ordering::Acquire))
        }

        pub fn wait_daw(&self, timeout: Duration) -> Result<(), EventWaitError> {
            poll_and_drain(self.daw_to_host_read.load(Ordering::Acquire), Some(timeout))
        }

        pub fn wait_daw_forever(&self) -> Result<(), EventWaitError> {
            poll_and_drain(self.daw_to_host_read.load(Ordering::Acquire), None)
        }
    }

    impl Drop for Imp {
        fn drop(&mut self) {
            close_atomic_fd(&self.daw_to_host_read);
            close_atomic_fd(&self.daw_to_host_write);
            close_atomic_fd(&self.host_to_daw_read);
            close_atomic_fd(&self.host_to_daw_write);
        }
    }

    fn create_pipe_pair() -> Result<(i32, i32), EventError> {
        let mut fds = [CLOSED_FD; 2];
        // SAFETY: `fds` is a valid writable 2-element `c_int` array for `pipe(2)`.
        let rc = unsafe { libc::pipe(fds.as_mut_ptr()) };
        if rc != 0 {
            return Err(EventError::PipeCreationFailed(io::Error::last_os_error()));
        }
        Ok(fds.into())
    }

    fn set_nonblocking(fd: i32) -> Result<(), EventError> {
        // SAFETY: `fd` is a valid open pipe file descriptor.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 {
            return Err(EventError::DescriptorConfigFailed(
                io::Error::last_os_error(),
            ));
        }
        // SAFETY: `fd` is a valid open pipe file descriptor and `F_SETFL` updates status flags.
        let rc = unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
        if rc < 0 {
            return Err(EventError::DescriptorConfigFailed(
                io::Error::last_os_error(),
            ));
        }
        Ok(())
    }

    fn set_cloexec(fd: i32) -> Result<(), EventError> {
        // SAFETY: `fd` is a valid open pipe file descriptor.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        if flags < 0 {
            return Err(EventError::DescriptorConfigFailed(
                io::Error::last_os_error(),
            ));
        }
        // SAFETY: `fd` is a valid open pipe file descriptor and `F_SETFD` updates descriptor flags.
        let rc = unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) };
        if rc < 0 {
            return Err(EventError::DescriptorConfigFailed(
                io::Error::last_os_error(),
            ));
        }
        Ok(())
    }

    fn close_fd(fd: i32) {
        if fd < 0 {
            return;
        }
        // SAFETY: `fd` is exclusively owned by this `KernelEventPair` and closed at most once.
        let rc = unsafe { libc::close(fd) };
        if rc != 0 {
            let err = io::Error::last_os_error();
            crate::logging::debug!("KernelEventPair: close({fd}) failed: {err}");
        }
    }

    fn close_atomic_fd(slot: &AtomicI32) {
        let fd = slot.swap(CLOSED_FD, Ordering::AcqRel);
        close_fd(fd);
    }

    fn write_wake_byte(fd: i32) -> Result<(), EventError> {
        if fd < 0 {
            return Err(EventError::InvalidEndpoint);
        }
        loop {
            // SAFETY: `WAKE_TOKEN` is a valid 1-byte buffer and `fd` is a non-blocking pipe write end.
            let n = unsafe { libc::write(fd, WAKE_TOKEN.as_ptr().cast(), WAKE_TOKEN.len()) };
            if n > 0 {
                return Ok(());
            }
            let err = io::Error::last_os_error();
            match err.kind() {
                io::ErrorKind::Interrupted => {}
                // Non-blocking pipe already full => peer already has unread wakeup bytes pending.
                io::ErrorKind::WouldBlock => return Ok(()),
                io::ErrorKind::BrokenPipe => return Err(EventError::Disconnected),
                _ => return Err(EventError::SignalFailed(err)),
            }
        }
    }

    fn poll_and_drain(fd: i32, timeout: Option<Duration>) -> Result<(), EventWaitError> {
        if fd < 0 {
            return Err(EventWaitError::InvalidEndpoint);
        }
        let start = Instant::now();
        let mut first_attempt = true;
        loop {
            let timeout_ms: libc::c_int = match timeout {
                None => POLL_INFINITE_MS,
                Some(total) => {
                    let remaining = total.saturating_sub(start.elapsed());
                    if remaining.is_zero() {
                        if !first_attempt {
                            return Err(EventWaitError::TimedOut);
                        }
                        0
                    } else {
                        let rounded = remaining.as_millis().max(MIN_POSITIVE_POLL_MS);
                        rounded.min(u128::from(i32::MAX as u32)) as libc::c_int
                    }
                }
            };
            first_attempt = false;

            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: `&raw mut pfd` points to a valid single-element `libc::pollfd`.
            let rc = unsafe { libc::poll(&raw mut pfd, 1, timeout_ms) };
            if rc < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(EventWaitError::Io(err));
            }
            if rc == 0 {
                return Err(EventWaitError::TimedOut);
            }
            if (pfd.revents & (libc::POLLERR | libc::POLLNVAL)) != 0 {
                return Err(EventWaitError::Disconnected);
            }
            if (pfd.revents & libc::POLLIN) != 0 {
                let drained = drain_pipe_nonblocking(fd)?;
                if drained > 0 {
                    return Ok(());
                }
                return Err(EventWaitError::Disconnected);
            }
            if (pfd.revents & libc::POLLHUP) != 0 {
                return Err(EventWaitError::Disconnected);
            }
        }
    }

    fn drain_pipe_nonblocking(fd: i32) -> Result<usize, EventWaitError> {
        let mut buf = [0u8; DRAIN_BUFFER_BYTES];
        let mut total_read = 0usize;
        loop {
            // SAFETY: `buf` is a valid writable stack slice and `fd` is configured `O_NONBLOCK`.
            let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n > 0 {
                total_read += n as usize;
                if (n as usize) < buf.len() {
                    break;
                }
                continue;
            }
            if n == 0 {
                break;
            }
            let err = io::Error::last_os_error();
            match err.kind() {
                io::ErrorKind::Interrupted => {}
                io::ErrorKind::WouldBlock => break,
                _ => return Err(EventWaitError::Io(err)),
            }
        }
        Ok(total_read)
    }
}

#[cfg(windows)]
mod platform {
    use core::{
        ffi::c_void,
        ptr,
        sync::atomic::{AtomicU64, Ordering},
        time::Duration,
    };
    use std::io;

    use super::{EventError, EventWaitError};

    type Handle = *mut c_void;
    type Bool = i32;

    const EVENT_MODIFY_STATE: u32 = 0x0002;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const WAIT_OBJECT_0: u32 = 0x0000_0000;
    const WAIT_TIMEOUT: u32 = 0x0000_0102;
    const WAIT_INFINITE: u32 = 0xFFFF_FFFF;

    static NEXT_WIN_EVENT_ID: AtomicU64 = AtomicU64::new(1);

    // SAFETY: Win32 `kernel32` named event synchronization FFI signatures match Microsoft SDK (`synchapi.h` / `handleapi.h`).
    unsafe extern "system" {
        fn CreateEventW(
            event_attributes: *mut c_void,
            manual_reset: Bool,
            initial_state: Bool,
            name: *const u16,
        ) -> Handle;
        fn OpenEventW(desired_access: u32, inherit_handle: Bool, name: *const u16) -> Handle;
        fn SetEvent(event: Handle) -> Bool;
        fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
        fn CloseHandle(object: Handle) -> Bool;
    }

    #[derive(Debug)]
    pub struct Imp {
        daw_to_host: Handle,
        host_to_daw: Handle,
        daw_to_host_name: String,
        host_to_daw_name: String,
    }

    // SAFETY: Win32 event handles are thread-safe kernel objects.
    unsafe impl Send for Imp {}
    // SAFETY: Win32 event handles can be signaled and waited concurrently across threads.
    unsafe impl Sync for Imp {}

    impl Imp {
        pub fn new() -> Result<Self, EventError> {
            let pid = std::process::id();
            let seq = NEXT_WIN_EVENT_ID.fetch_add(1, Ordering::Relaxed);
            let daw_to_host_name = format!("Local\\tona-evt-{pid}-{seq}-d2h");
            let host_to_daw_name = format!("Local\\tona-evt-{pid}-{seq}-h2d");
            let daw_to_host = create_named_event(&daw_to_host_name)?;
            let host_to_daw = match create_named_event(&host_to_daw_name) {
                Ok(handle) => handle,
                Err(err) => {
                    close_handle(daw_to_host);
                    return Err(err);
                }
            };
            Ok(Self {
                daw_to_host,
                host_to_daw,
                daw_to_host_name,
                host_to_daw_name,
            })
        }

        pub fn from_named_events(
            daw_to_host_name: &str,
            host_to_daw_name: &str,
        ) -> Result<Self, EventError> {
            let daw_to_host = open_named_event(daw_to_host_name)?;
            let host_to_daw = match open_named_event(host_to_daw_name) {
                Ok(handle) => handle,
                Err(err) => {
                    close_handle(daw_to_host);
                    return Err(err);
                }
            };
            Ok(Self {
                daw_to_host,
                host_to_daw,
                daw_to_host_name: daw_to_host_name.to_string(),
                host_to_daw_name: host_to_daw_name.to_string(),
            })
        }

        pub fn daw_to_host_name(&self) -> &str {
            &self.daw_to_host_name
        }

        pub fn host_to_daw_name(&self) -> &str {
            &self.host_to_daw_name
        }

        pub fn signal_host(&self) -> Result<(), EventError> {
            set_event(self.daw_to_host)
        }

        pub fn wait_host(&self, timeout: Duration) -> Result<(), EventWaitError> {
            wait_event(self.host_to_daw, Some(timeout))
        }

        pub fn signal_daw(&self) -> Result<(), EventError> {
            set_event(self.host_to_daw)
        }

        pub fn wait_daw(&self, timeout: Duration) -> Result<(), EventWaitError> {
            wait_event(self.daw_to_host, Some(timeout))
        }

        pub fn wait_daw_forever(&self) -> Result<(), EventWaitError> {
            wait_event(self.daw_to_host, None)
        }
    }

    impl Drop for Imp {
        fn drop(&mut self) {
            close_handle(self.daw_to_host);
            close_handle(self.host_to_daw);
        }
    }

    fn encode_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(core::iter::once(0)).collect()
    }

    fn create_named_event(name: &str) -> Result<Handle, EventError> {
        let wide = encode_wide(name);
        // SAFETY: `wide` is NUL-terminated UTF-16 and creates an auto-reset unsignaled event.
        let handle = unsafe { CreateEventW(ptr::null_mut(), 0, 0, wide.as_ptr()) };
        if handle.is_null() {
            return Err(EventError::WindowsEventFailed {
                name: name.to_string(),
                source: io::Error::last_os_error(),
            });
        }
        Ok(handle)
    }

    fn open_named_event(name: &str) -> Result<Handle, EventError> {
        let wide = encode_wide(name);
        // SAFETY: `wide` is NUL-terminated UTF-16 requesting synchronize + signal rights.
        let handle = unsafe { OpenEventW(EVENT_MODIFY_STATE | SYNCHRONIZE, 0, wide.as_ptr()) };
        if handle.is_null() {
            return Err(EventError::WindowsEventFailed {
                name: name.to_string(),
                source: io::Error::last_os_error(),
            });
        }
        Ok(handle)
    }

    fn set_event(handle: Handle) -> Result<(), EventError> {
        if handle.is_null() {
            return Err(EventError::InvalidEndpoint);
        }
        // SAFETY: `handle` is a live Win32 event handle owned by `Self`.
        let ok = unsafe { SetEvent(handle) };
        if ok == 0 {
            return Err(EventError::SignalFailed(io::Error::last_os_error()));
        }
        Ok(())
    }

    fn wait_event(handle: Handle, timeout: Option<Duration>) -> Result<(), EventWaitError> {
        if handle.is_null() {
            return Err(EventWaitError::InvalidEndpoint);
        }
        let ms = match timeout {
            None => WAIT_INFINITE,
            Some(dur) => {
                if dur.is_zero() {
                    0
                } else {
                    dur.as_millis().max(1).min(u128::from(WAIT_INFINITE - 1)) as u32
                }
            }
        };
        // SAFETY: `handle` is a valid Win32 event handle.
        let rc = unsafe { WaitForSingleObject(handle, ms) };
        if rc == WAIT_OBJECT_0 {
            Ok(())
        } else if rc == WAIT_TIMEOUT {
            Err(EventWaitError::TimedOut)
        } else {
            Err(EventWaitError::Io(io::Error::last_os_error()))
        }
    }

    fn close_handle(handle: Handle) {
        if handle.is_null() {
            return;
        }
        // SAFETY: `handle` is owned by `Self` and closed once on `Drop`.
        let ok = unsafe { CloseHandle(handle) };
        if ok == 0 {
            let err = io::Error::last_os_error();
            crate::logging::debug!("KernelEventPair: CloseHandle failed: {err}");
        }
    }
}
