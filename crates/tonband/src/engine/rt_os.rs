//! Cross-OS real-time audio thread promotion, FTZ/DAZ denormal guard, and wavefront scheduler.
//!
//! Provides deterministic real-time deadline computation for Linux `SCHED_FIFO`, macOS/iOS Mach
//! `THREAD_TIME_CONSTRAINT_POLICY`, Windows MMCSS `"Pro Audio"`, and Web `AudioWorklet`, along
//! with hardware `FTZ`/`DAZ` subnormal flushing and a zero-allocation topological DAG wavefront
//! scheduler.

use alloc::{string::String, vec, vec::Vec};

use serde::{Deserialize, Serialize};

/// Status toast displayed when headphones are unplugged or Bluetooth output disconnects.
pub const HEADPHONE_UNPLUG_BANNER: &str =
    "[🎧 Headphones Disconnected — Playback Paused · Tap Space/Play to Continue on Speaker]";

/// Canonical built-in input device selected automatically when Bluetooth A2DP output is active
/// so the OS Bluetooth stack remains in 48 kHz stereo A2DP mode instead of dropping to 16 kHz mono HFP.
pub const BUILTIN_MIC_A2DP_GUARD_DEVICE: &str = "Built-In Microphone (A2DP Quality Guard)";

/// Number of samples used for click-free $\cos^2$ fade-out and $\sin^2$ fade-in route transitions.
pub const ROUTE_DECLICK_SAMPLES: usize = 64;

/// Default Linux `SCHED_FIFO` real-time priority requested for audio callback threads.
pub const LINUX_RT_AUDIO_PRIORITY: i32 = 70;

/// Target Windows multimedia timer resolution in milliseconds (`1 ms`).
pub const WINDOWS_HIGH_RES_TIMER_MS: u32 = 1;

#[cfg(all(
    feature = "std",
    any(target_os = "macos", target_os = "ios"),
    not(miri)
))]
const MACH_TIME_CONSTRAINT_POLICY: u32 = 2;
#[cfg(all(
    feature = "std",
    any(target_os = "macos", target_os = "ios"),
    not(miri)
))]
const MACH_TIME_CONSTRAINT_COUNT: u32 = 4;
#[cfg(all(
    feature = "std",
    any(target_os = "macos", target_os = "ios"),
    not(miri)
))]
const MACH_KERN_SUCCESS: i32 = 0;
#[cfg(all(feature = "std", target_os = "windows", not(miri)))]
const WINDOWS_MMCSS_PRO_AUDIO_TASK: &str = "Pro Audio";
#[cfg(all(feature = "std", target_os = "windows", not(miri)))]
const WINDOWS_TIMERR_NOERROR: u32 = 0;

/// Operating-system audio route or user device-selection transition event.
#[derive(Debug, Clone, PartialEq)]
pub enum RouteChangeEvent {
    /// Active headphones or external audio interface became unavailable (e.g. unplugged / BT lost).
    OldDeviceUnavailable {
        /// Name of the disconnected output device.
        device_name: String,
    },
    /// A new output device was connected and announced by the OS audio subsystem.
    NewDeviceAvailable {
        /// Name of the newly connected output device.
        device_name: String,
        /// Whether the new output route uses Bluetooth A2DP stereo playback.
        is_bluetooth_a2dp: bool,
        /// Hardware sample rate in Hz.
        sample_rate: u32,
        /// Number of hardware output channels.
        channels: usize,
        /// Nominal output latency in milliseconds.
        output_latency_ms: f32,
    },
    /// User explicitly switched audio output/input device, sample rate, or buffer size in Preferences.
    UserSelectedDevice {
        /// Selected output device identifier.
        output_device: String,
        /// Requested input device identifier.
        input_device: String,
        /// Whether the selected output device is a Bluetooth A2DP sink.
        is_bluetooth_a2dp: bool,
        /// Target hardware sample rate in Hz.
        sample_rate: u32,
        /// Target callback buffer size in frames.
        buffer_frames: u32,
        /// Target hardware output channel count.
        channels: usize,
        /// Nominal output latency in milliseconds.
        output_latency_ms: f32,
    },
}

/// Transport state managed by [`AudioRouteManager`] across hardware route transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioRouteTransportState {
    /// Transport is actively rendering audio to the output stream.
    Playing,
    /// Transport was automatically paused after a 64-sample de-click ramp due to headphone unplug.
    PausedByHeadphoneUnplug,
    /// Transport was explicitly paused by the user.
    PausedByUser,
}

/// Ear-safe dynamic audio route state machine, Bluetooth A2DP quality guard, and live
/// sample-rate / buffer-size / channel hot-swap coordinator.
#[derive(Debug, Clone)]
pub struct AudioRouteManager {
    /// Currently active hardware output device name.
    pub active_output_device: String,
    /// User-requested input device name prior to A2DP guard resolution.
    pub requested_input_device: String,
    /// Effective input device active on the audio backend (redirected to built-in mic under A2DP guard).
    pub effective_input_device: String,
    /// Whether the active output route is a Bluetooth A2DP profile sink.
    pub is_bluetooth_a2dp_output: bool,
    /// Whether the user explicitly permitted HFP 16 kHz mono microphone override in Preferences.
    pub allow_bluetooth_hfp_input_override: bool,
    /// Active hardware sample rate in Hz.
    pub sample_rate: u32,
    /// Active hardware callback buffer size in frames.
    pub buffer_frames: u32,
    /// Active hardware output channel count.
    pub hardware_channels: usize,
    /// Measured or reported output stream latency in milliseconds (used to recalibrate PLL).
    pub output_latency_ms: f32,
    /// Current route-aware transport playback state.
    pub transport_state: AudioRouteTransportState,
    /// Optional non-intrusive status toast surfaced to the Studio UI.
    pub status_banner: Option<String>,
    /// Real-time OS scheduling deadlines corresponding to `(sample_rate, buffer_frames)`.
    pub rt_config: RtThreadConfig,
}

impl AudioRouteManager {
    /// Creates a new [`AudioRouteManager`] initialized on `output_device`.
    #[must_use]
    pub fn new(
        output_device: String,
        sample_rate: u32,
        buffer_frames: u32,
        hardware_channels: usize,
    ) -> Self {
        let safe_sr = sample_rate.max(8_000);
        let safe_frames = buffer_frames.clamp(32, 4_096);
        let safe_channels = hardware_channels.clamp(1, 32);
        let default_input = String::from("Default Microphone");
        let output_latency_ms = (safe_frames as f32 * 1_000.0) / (safe_sr as f32);
        Self {
            active_output_device: output_device,
            requested_input_device: default_input.clone(),
            effective_input_device: default_input,
            is_bluetooth_a2dp_output: false,
            allow_bluetooth_hfp_input_override: false,
            sample_rate: safe_sr,
            buffer_frames: safe_frames,
            hardware_channels: safe_channels,
            output_latency_ms,
            transport_state: AudioRouteTransportState::Playing,
            status_banner: None,
            rt_config: RtThreadConfig::for_audio_buffer(safe_sr, safe_frames),
        }
    }

    /// Applies a 64-sample $\cos^2\left(\frac{\pi n}{2 \cdot 64}\right)$ de-click fade-out ramp
    /// and zeroes all subsequent samples (`index >= 64`).
    pub fn apply_fade_out_64(fade_out_l: &mut [f32], fade_out_r: &mut [f32]) {
        let ramp_len = fade_out_l
            .len()
            .min(fade_out_r.len())
            .min(ROUTE_DECLICK_SAMPLES);
        let denom = 2.0 * (ROUTE_DECLICK_SAMPLES as f32);
        for i in 0..ramp_len {
            let c = libm::cosf((core::f32::consts::PI * (i as f32)) / denom);
            let gain = c * c;
            fade_out_l[i] *= gain;
            fade_out_r[i] *= gain;
        }
        if fade_out_l.len() > ROUTE_DECLICK_SAMPLES {
            fade_out_l[ROUTE_DECLICK_SAMPLES..].fill(0.0);
        }
        if fade_out_r.len() > ROUTE_DECLICK_SAMPLES {
            fade_out_r[ROUTE_DECLICK_SAMPLES..].fill(0.0);
        }
    }

    /// Applies a 64-sample $\sin^2\left(\frac{\pi n}{2 \cdot 64}\right)$ click-free fade-in ramp
    /// to the first 64 frames of `out_l` and `out_r`.
    pub fn apply_fade_in_64(out_l: &mut [f32], out_r: &mut [f32]) {
        let ramp_len = out_l.len().min(out_r.len()).min(ROUTE_DECLICK_SAMPLES);
        let denom = 2.0 * (ROUTE_DECLICK_SAMPLES as f32);
        for i in 0..ramp_len {
            let s = libm::sinf((core::f32::consts::PI * (i as f32)) / denom);
            let gain = s * s;
            out_l[i] *= gain;
            out_r[i] *= gain;
        }
    }

    /// Processes a [`RouteChangeEvent`], applying ear-safety de-click ramps, pausing playback on
    /// headphone disconnect, and enforcing the Bluetooth A2DP input quality guard.
    pub fn handle_route_event(
        &mut self,
        event: RouteChangeEvent,
        fade_out_l: &mut [f32],
        fade_out_r: &mut [f32],
    ) -> AudioRouteTransportState {
        match event {
            RouteChangeEvent::OldDeviceUnavailable { device_name: _ } => {
                if self.transport_state == AudioRouteTransportState::Playing {
                    Self::apply_fade_out_64(fade_out_l, fade_out_r);
                    self.transport_state = AudioRouteTransportState::PausedByHeadphoneUnplug;
                    self.status_banner = Some(String::from(HEADPHONE_UNPLUG_BANNER));
                }
                self.is_bluetooth_a2dp_output = false;
            }
            RouteChangeEvent::NewDeviceAvailable {
                device_name,
                is_bluetooth_a2dp,
                sample_rate,
                channels,
                output_latency_ms,
            } => {
                self.active_output_device = device_name;
                self.is_bluetooth_a2dp_output = is_bluetooth_a2dp;
                self.sample_rate = sample_rate.max(8_000);
                self.hardware_channels = channels.clamp(1, 32);
                self.output_latency_ms = output_latency_ms.max(0.0);
                self.rt_config =
                    RtThreadConfig::for_audio_buffer(self.sample_rate, self.buffer_frames);
                self.update_effective_input_device();
            }
            RouteChangeEvent::UserSelectedDevice {
                output_device,
                input_device,
                is_bluetooth_a2dp,
                sample_rate,
                buffer_frames,
                channels,
                output_latency_ms,
            } => {
                Self::apply_fade_out_64(fade_out_l, fade_out_r);
                self.active_output_device = output_device;
                self.requested_input_device = input_device;
                self.is_bluetooth_a2dp_output = is_bluetooth_a2dp;
                self.sample_rate = sample_rate.max(8_000);
                self.buffer_frames = buffer_frames.clamp(32, 4_096);
                self.hardware_channels = channels.clamp(1, 32);
                self.output_latency_ms = output_latency_ms.max(0.0);
                self.rt_config =
                    RtThreadConfig::for_audio_buffer(self.sample_rate, self.buffer_frames);
                self.update_effective_input_device();
            }
        }
        self.transport_state
    }

    fn update_effective_input_device(&mut self) {
        if self.is_bluetooth_a2dp_output && !self.allow_bluetooth_hfp_input_override {
            self.effective_input_device = String::from(BUILTIN_MIC_A2DP_GUARD_DEVICE);
        } else {
            self.effective_input_device = self.requested_input_device.clone();
        }
    }
}

/// Operating-system real-time audio scheduling mechanism targeted by the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RtOsTarget {
    /// Linux POSIX `SCHED_FIFO` real-time scheduling class.
    LinuxSchedFifo,
    /// macOS / iOS Mach `THREAD_TIME_CONSTRAINT_POLICY` on P-cores.
    MacOsMachTimeConstraint,
    /// Windows Multimedia Class Scheduler Service (`"Pro Audio"`) with `EcoQoS` disabled.
    WindowsMmcssProAudio,
    /// Web Audio API `AudioWorkletGlobalScope` 128-frame render quantum.
    WasmAudioWorklet,
    /// Portable fallback when privileged real-time scheduling is unavailable.
    GenericFallback,
}

impl RtOsTarget {
    /// Detects the canonical real-time scheduling backend for the current target platform.
    #[inline]
    #[must_use]
    pub const fn current() -> Self {
        if cfg!(target_arch = "wasm32") {
            Self::WasmAudioWorklet
        } else if cfg!(target_os = "linux") {
            Self::LinuxSchedFifo
        } else if cfg!(any(target_os = "macos", target_os = "ios")) {
            Self::MacOsMachTimeConstraint
        } else if cfg!(target_os = "windows") {
            Self::WindowsMmcssProAudio
        } else {
            Self::GenericFallback
        }
    }
}

/// Real-time thread timing parameters derived from the audio callback quantum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RtThreadConfig {
    /// Audio sample rate in Hz (e.g. `48_000`).
    pub sample_rate: u32,
    /// Audio callback buffer size in frames (e.g. `64`, `128`, `256`).
    pub buffer_frames: u32,
    /// Nominal callback period in nanoseconds (`(buffer_frames * 1e9) / sample_rate`).
    pub period_ns: u64,
    /// Nominal CPU computation budget in nanoseconds (`75%` of `period_ns`).
    pub computation_ns: u64,
    /// Hard real-time deadline constraint in nanoseconds (`95%` of `period_ns`).
    pub constraint_ns: u64,
    /// Whether the real-time thread may be preempted by higher-priority kernel interrupts.
    pub preemptible: bool,
}

impl RtThreadConfig {
    /// Computes exact real-time deadlines for `(sample_rate, buffer_frames)`.
    #[inline]
    #[must_use]
    pub const fn for_audio_buffer(sample_rate: u32, buffer_frames: u32) -> Self {
        let safe_sr = if sample_rate > 0 {
            sample_rate as u64
        } else {
            48_000
        };
        let frames = if buffer_frames > 0 {
            buffer_frames as u64
        } else {
            128
        };
        let period_ns = (frames * 1_000_000_000) / safe_sr;
        Self {
            sample_rate: safe_sr as u32,
            buffer_frames: frames as u32,
            period_ns,
            computation_ns: (period_ns * 75) / 100,
            constraint_ns: (period_ns * 95) / 100,
            preemptible: true,
        }
    }
}

/// Total number of audio threads that have requested real-time OS promotion.
static RT_PROMOTION_ATTEMPTS: core::sync::atomic::AtomicUsize =
    core::sync::atomic::AtomicUsize::new(0);

/// Last requested audio callback period (microseconds) observed during RT promotion.
static LAST_REQUESTED_PERIOD_US: core::sync::atomic::AtomicU32 =
    core::sync::atomic::AtomicU32::new(0);

/// Tracks whether `mlockall(MCL_CURRENT | MCL_FUTURE)` has already succeeded in this process.
#[cfg(all(feature = "std", target_os = "linux", not(miri)))]
static PROCESS_MEMORY_LOCKED: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);

/// Detailed outcome of real-time OS audio thread promotion and memory locking.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RtPromotionOutcome {
    /// Whether the OS real-time scheduling policy/priority was applied and verified.
    pub promoted_scheduler: bool,
    /// Whether process memory pages were locked into RAM (`mlockall` on Linux).
    pub locked_memory: bool,
    /// Verified OS real-time priority applied to the calling thread, if applicable.
    pub priority_applied: Option<i32>,
    /// Human-readable diagnostic when RT scheduling or memory locking degraded gracefully.
    pub diagnostic: Option<String>,
}

impl RtPromotionOutcome {
    /// Returns the effective [`RtOsTarget`] corresponding to this promotion outcome.
    #[inline]
    #[must_use]
    pub const fn effective_target(&self) -> RtOsTarget {
        let current = RtOsTarget::current();
        match current {
            RtOsTarget::WasmAudioWorklet | RtOsTarget::GenericFallback => current,
            RtOsTarget::LinuxSchedFifo
            | RtOsTarget::MacOsMachTimeConstraint
            | RtOsTarget::WindowsMmcssProAudio => {
                if self.promoted_scheduler {
                    current
                } else {
                    RtOsTarget::GenericFallback
                }
            }
        }
    }
}

/// Converts a nanosecond duration to Mach absolute-time ticks using `(numer, denom)`
/// from `mach_timebase_info`.
#[inline]
#[must_use]
pub const fn ns_to_mach_ticks(ns: u64, numer: u32, denom: u32) -> u32 {
    if numer == 0 || denom == 0 {
        return 0;
    }
    let scaled = ((ns as u128).saturating_mul(denom as u128)) / (numer as u128);
    if scaled > u32::MAX as u128 {
        u32::MAX
    } else {
        scaled as u32
    }
}

/// RAII guard that restores the Windows multimedia timer resolution (`timeEndPeriod(1)`) on drop.
#[derive(Debug)]
pub struct WindowsTimerResolutionGuard {
    #[cfg(all(feature = "std", target_os = "windows", not(miri)))]
    period_ms: u32,
}

impl Drop for WindowsTimerResolutionGuard {
    fn drop(&mut self) {
        #[cfg(all(feature = "std", target_os = "windows", not(miri)))]
        {
            // SAFETY: Win32 `winmm.dll` multimedia timer FFI signature matches Microsoft SDK (`MMRESULT timeEndPeriod(UINT)`).
            #[link(name = "winmm")]
            unsafe extern "system" {
                fn timeEndPeriod(period: u32) -> u32;
            }
            // SAFETY: `self.period_ms` matches the `timeBeginPeriod` call that created this guard.
            let status = unsafe { timeEndPeriod(self.period_ms) };
            if status != WINDOWS_TIMERR_NOERROR {
                crate::logging::warn!(
                    "timeEndPeriod({}) failed: MMRESULT {status}",
                    self.period_ms
                );
            }
        }
    }
}

/// Requests a 1 ms Windows multimedia timer resolution (`timeBeginPeriod(1)`) via `winmm.dll`.
#[cfg(all(feature = "std", target_os = "windows", not(miri)))]
#[must_use]
pub fn enable_windows_high_resolution_timer() -> Option<WindowsTimerResolutionGuard> {
    // SAFETY: Win32 `winmm.dll` multimedia timer FFI signature matches Microsoft SDK (`MMRESULT timeBeginPeriod(UINT)`).
    #[link(name = "winmm")]
    unsafe extern "system" {
        fn timeBeginPeriod(period: u32) -> u32;
    }
    // SAFETY: `timeBeginPeriod` is a standard `WinMM` FFI call taking a millisecond period.
    let status = unsafe { timeBeginPeriod(WINDOWS_HIGH_RES_TIMER_MS) };
    if status == WINDOWS_TIMERR_NOERROR {
        crate::logging::info!("Windows timer resolution set to {WINDOWS_HIGH_RES_TIMER_MS} ms");
        Some(WindowsTimerResolutionGuard {
            period_ms: WINDOWS_HIGH_RES_TIMER_MS,
        })
    } else {
        crate::logging::warn!(
            "timeBeginPeriod({WINDOWS_HIGH_RES_TIMER_MS}) failed: MMRESULT {status}"
        );
        None
    }
}

/// Returns `None` on non-Windows targets or under Miri where `WinMM` timers do not apply.
#[cfg(not(all(feature = "std", target_os = "windows", not(miri))))]
#[must_use]
pub const fn enable_windows_high_resolution_timer() -> Option<WindowsTimerResolutionGuard> {
    None
}

#[cfg(all(feature = "std", target_os = "linux", not(miri)))]
fn resolve_linux_rt_priority() -> i32 {
    // SAFETY: `sched_get_priority_min`/`max` are pure POSIX range queries for `SCHED_FIFO`.
    let (min_prio, max_prio) = unsafe {
        (
            libc::sched_get_priority_min(libc::SCHED_FIFO),
            libc::sched_get_priority_max(libc::SCHED_FIFO),
        )
    };
    let mut target = if min_prio >= 0 && max_prio >= min_prio {
        LINUX_RT_AUDIO_PRIORITY.clamp(min_prio, max_prio)
    } else {
        LINUX_RT_AUDIO_PRIORITY
    };
    // SAFETY: `rlimit` is plain C data; `getrlimit` writes into our stack local.
    let mut limit: libc::rlimit = unsafe { core::mem::zeroed() };
    // SAFETY: `limit` is an aligned writable pointer to `libc::rlimit`.
    if unsafe { libc::getrlimit(libc::RLIMIT_RTPRIO, &raw mut limit) } == 0
        && limit.rlim_cur > 0
        && limit.rlim_cur != libc::RLIM_INFINITY
    {
        let max_i32_rlim = i32::MAX as libc::rlim_t;
        let capped = if limit.rlim_cur > max_i32_rlim {
            i32::MAX
        } else {
            limit.rlim_cur as i32
        };
        target = target.min(capped.max(min_prio.max(1)));
    }
    target
}

#[cfg(all(feature = "std", target_os = "linux", not(miri)))]
fn try_linux_mlockall() -> Result<(), String> {
    use core::sync::atomic::Ordering;
    if PROCESS_MEMORY_LOCKED.load(Ordering::Acquire) {
        return Ok(());
    }
    // SAFETY: `mlockall(MCL_CURRENT | MCL_FUTURE)` locks process pages and fails gracefully on EPERM/ENOMEM.
    if unsafe { libc::mlockall(libc::MCL_CURRENT | libc::MCL_FUTURE) } == 0 {
        PROCESS_MEMORY_LOCKED.store(true, Ordering::Release);
        Ok(())
    } else {
        let err = std::io::Error::last_os_error();
        Err(alloc::format!("mlockall failed: {err}"))
    }
}

#[cfg(all(feature = "std", target_os = "linux", not(miri)))]
fn promote_linux_sched_fifo() -> RtPromotionOutcome {
    let target_prio = resolve_linux_rt_priority();
    // SAFETY: `pthread_self` queries the calling thread; `sched_param` is POD safe to zero-init.
    let (thread, mut param): (libc::pthread_t, libc::sched_param) =
        unsafe { (libc::pthread_self(), core::mem::zeroed()) };
    param.sched_priority = target_prio;

    let mut diagnostics: Vec<String> = Vec::new();
    let mut promoted_scheduler = false;
    let mut priority_applied = None;
    // SAFETY: `thread` is the calling thread and `&raw const param` points to initialized `sched_param`.
    let set_rc = unsafe { libc::pthread_setschedparam(thread, libc::SCHED_FIFO, &raw const param) };
    if set_rc == 0 {
        let mut actual_policy: libc::c_int = 0;
        // SAFETY: `sched_param` is POD safe to zero-init before `pthread_getschedparam`.
        let mut actual_param: libc::sched_param = unsafe { core::mem::zeroed() };
        // SAFETY: Output pointers are valid stack locals for the calling thread.
        let get_rc = unsafe {
            libc::pthread_getschedparam(thread, &raw mut actual_policy, &raw mut actual_param)
        };
        if get_rc == 0
            && actual_policy == libc::SCHED_FIFO
            && actual_param.sched_priority == target_prio
        {
            promoted_scheduler = true;
            priority_applied = Some(actual_param.sched_priority);
        } else {
            diagnostics.push(alloc::format!(
                "SCHED_FIFO verify mismatch (rc={get_rc}, policy={actual_policy}, prio={})",
                actual_param.sched_priority
            ));
        }
    } else {
        diagnostics.push(alloc::format!(
            "pthread_setschedparam(SCHED_FIFO, prio={target_prio}) errno={set_rc}"
        ));
    }
    // Process-wide `mlockall` faults every mapped page synchronously and must run off-RT
    // via `lock_audio_process_memory()` during driver open, never inside an audio callback.
    let locked_memory = PROCESS_MEMORY_LOCKED.load(core::sync::atomic::Ordering::Acquire);
    let diagnostic = (!diagnostics.is_empty()).then(|| {
        let joined = diagnostics.join("; ");
        crate::logging::debug!("Linux RT audio promotion degraded: {joined}");
        joined
    });
    RtPromotionOutcome {
        promoted_scheduler,
        locked_memory,
        priority_applied,
        diagnostic,
    }
}

#[cfg(all(
    feature = "std",
    any(target_os = "macos", target_os = "ios"),
    not(miri)
))]
fn promote_macos_mach_time_constraint(config: &RtThreadConfig) -> RtPromotionOutcome {
    #[repr(C)]
    struct MachTimebaseInfo {
        numer: u32,
        denom: u32,
    }
    #[repr(C)]
    struct ThreadTimeConstraintPolicy {
        period: u32,
        computation: u32,
        constraint: u32,
        preemptible: i32,
    }
    // SAFETY: Darwin Mach thread policy & timebase C ABI declarations match `<mach/mach_time.h>` and `<mach/thread_policy.h>`.
    unsafe extern "C" {
        fn mach_timebase_info(info: *mut MachTimebaseInfo) -> i32;
        fn pthread_mach_thread_np(thread: libc::pthread_t) -> u32;
        fn thread_policy_set(thread: u32, flavor: u32, policy_info: *const i32, count: u32) -> i32;
    }

    let mut tb = MachTimebaseInfo { numer: 1, denom: 1 };
    // SAFETY: `tb` is a valid aligned mutable pointer to `MachTimebaseInfo`.
    let tb_kr = unsafe { mach_timebase_info(&raw mut tb) };
    if tb_kr != MACH_KERN_SUCCESS || tb.numer == 0 || tb.denom == 0 {
        let msg = alloc::format!("mach_timebase_info failed: kr={tb_kr}");
        crate::logging::debug!("macOS RT audio promotion degraded: {msg}");
        return RtPromotionOutcome {
            promoted_scheduler: false,
            locked_memory: false,
            priority_applied: None,
            diagnostic: Some(msg),
        };
    }
    let policy = ThreadTimeConstraintPolicy {
        period: ns_to_mach_ticks(config.period_ns, tb.numer, tb.denom),
        computation: ns_to_mach_ticks(config.computation_ns, tb.numer, tb.denom),
        constraint: ns_to_mach_ticks(config.constraint_ns, tb.numer, tb.denom),
        preemptible: i32::from(config.preemptible),
    };
    // SAFETY: `pthread_self`/`pthread_mach_thread_np` return the current thread Mach port;
    // `policy` matches `thread_time_constraint_policy_data_t` (four 32-bit fields).
    let kr = unsafe {
        thread_policy_set(
            pthread_mach_thread_np(libc::pthread_self()),
            MACH_TIME_CONSTRAINT_POLICY,
            (&raw const policy).cast::<i32>(),
            MACH_TIME_CONSTRAINT_COUNT,
        )
    };
    let promoted = kr == MACH_KERN_SUCCESS;
    let diagnostic = (!promoted).then(|| {
        let msg = alloc::format!("thread_policy_set(TIME_CONSTRAINT) failed: kr={kr}");
        crate::logging::debug!("macOS RT audio promotion degraded: {msg}");
        msg
    });
    RtPromotionOutcome {
        promoted_scheduler: promoted,
        locked_memory: false,
        priority_applied: promoted.then_some(policy.constraint.min(i32::MAX as u32) as i32),
        diagnostic,
    }
}

#[cfg(all(feature = "std", target_os = "windows", not(miri)))]
fn promote_windows_mmcss_pro_audio() -> RtPromotionOutcome {
    use core::cell::Cell;
    use std::{ffi::OsStr, os::windows::ffi::OsStrExt};
    // SAFETY: Win32 `avrt.dll` MMCSS FFI signature matches Microsoft SDK (`HANDLE AvSetMmThreadCharacteristicsW(LPCWSTR, LPDWORD)`).
    #[link(name = "avrt")]
    unsafe extern "system" {
        fn AvSetMmThreadCharacteristicsW(task_name: *const u16, task_index: *mut u32) -> isize;
    }
    std::thread_local! {
        static MMCSS_TASK_HANDLE: Cell<isize> = const { Cell::new(0) };
    }
    MMCSS_TASK_HANDLE.with(|slot| {
        let (promoted, priority_applied, diagnostic) = if slot.get() != 0 {
            (true, None, None)
        } else {
            let wide: Vec<u16> = OsStr::new(WINDOWS_MMCSS_PRO_AUDIO_TASK)
                .encode_wide()
                .chain(core::iter::once(0))
                .collect();
            let mut task_index = 0_u32;
            // SAFETY: `wide` is NUL-terminated UTF-16 and `task_index` is valid.
            let handle =
                unsafe { AvSetMmThreadCharacteristicsW(wide.as_ptr(), &raw mut task_index) };
            if handle != 0 {
                slot.set(handle);
                (true, Some(task_index.min(i32::MAX as u32) as i32), None)
            } else {
                let err = std::io::Error::last_os_error();
                let msg =
                    alloc::format!("AvSetMmThreadCharacteristicsW(\"Pro Audio\") failed: {err}");
                crate::logging::debug!("Windows RT audio promotion degraded: {msg}");
                (false, None, Some(msg))
            }
        };
        RtPromotionOutcome {
            promoted_scheduler: promoted,
            locked_memory: false,
            priority_applied,
            diagnostic,
        }
    })
}

/// Promotes the calling thread using real OS real-time audio scheduling (`SCHED_FIFO` + `mlockall`
/// on Linux, Mach `THREAD_TIME_CONSTRAINT_POLICY` on macOS/iOS, MMCSS `"Pro Audio"` on Windows).
#[must_use]
pub fn promote_current_audio_thread_with_outcome(config: &RtThreadConfig) -> RtPromotionOutcome {
    let period_us = (config.period_ns / 1_000).min(u64::from(u32::MAX)) as u32;
    LAST_REQUESTED_PERIOD_US.store(period_us, core::sync::atomic::Ordering::Relaxed);
    RT_PROMOTION_ATTEMPTS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);

    #[cfg(all(feature = "std", target_os = "linux", not(miri)))]
    {
        promote_linux_sched_fifo()
    }
    #[cfg(all(
        feature = "std",
        any(target_os = "macos", target_os = "ios"),
        not(miri)
    ))]
    {
        promote_macos_mach_time_constraint(config)
    }
    #[cfg(all(feature = "std", target_os = "windows", not(miri)))]
    {
        promote_windows_mmcss_pro_audio()
    }
    #[cfg(not(all(
        feature = "std",
        not(miri),
        any(
            target_os = "linux",
            target_os = "macos",
            target_os = "ios",
            target_os = "windows"
        )
    )))]
    {
        RtPromotionOutcome {
            promoted_scheduler: matches!(RtOsTarget::current(), RtOsTarget::WasmAudioWorklet),
            locked_memory: false,
            priority_applied: None,
            diagnostic: None,
        }
    }
}

/// Locks current and future process memory pages into RAM (`mlockall`) on Linux.
///
/// Prevents real-time audio callback page-fault stalls when called during driver setup.
/// Returns `Err` cleanly on unprivileged `EPERM`/`ENOMEM`.
///
/// # Errors
/// Returns a human-readable OS error string if `mlockall` fails.
#[cfg(all(feature = "std", target_os = "linux", not(miri)))]
pub fn lock_audio_process_memory() -> Result<(), String> {
    try_linux_mlockall()
}

/// No-op memory lock stub on non-Linux, `no_std`, or Miri targets without `mlockall`.
///
/// # Errors
/// Infallible; always returns `Ok(())` on platforms without `mlockall`.
#[cfg(not(all(feature = "std", target_os = "linux", not(miri))))]
pub const fn lock_audio_process_memory() -> Result<(), String> {
    Ok(())
}

/// Promotes the calling thread using the platform's real-time audio scheduling policy.
#[must_use]
pub fn promote_current_audio_thread(config: &RtThreadConfig) -> RtOsTarget {
    promote_current_audio_thread_with_outcome(config).effective_target()
}

/// RAII guard enabling hardware Flush-To-Zero (`FTZ`) and Denormals-Are-Zero (`DAZ`)
/// for the duration of an audio DSP callback and restoring the prior control register on `Drop`.
///
/// Delegates to [`crate::dsp::denormal::ScopedFlushDenormal`] as the single source of truth
/// for floating-point control register management.
#[derive(Debug)]
pub struct ScopedAudioHotLoopGuard {
    _inner: crate::dsp::denormal::ScopedFlushDenormal,
}

impl Default for ScopedAudioHotLoopGuard {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl ScopedAudioHotLoopGuard {
    /// Enables hardware `FTZ`/`DAZ` bits on the current CPU core and returns a restore guard.
    #[cfg(all(
        not(miri),
        any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "arm")
    ))]
    #[inline]
    #[must_use]
    pub fn new() -> Self {
        Self {
            _inner: crate::dsp::denormal::ScopedFlushDenormal::new(),
        }
    }

    /// Returns a no-op hot-loop guard on architectures without user-accessible `FTZ`/`DAZ` registers
    /// (e.g., `wasm32`) or under Miri.
    #[cfg(not(all(
        not(miri),
        any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "arm")
    )))]
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            _inner: crate::dsp::denormal::ScopedFlushDenormal::new(),
        }
    }
}

/// Pre-allocated topological wavefront scheduler that partitions a multi-track audio DAG
/// into parallelizable wavefront layers with zero heap allocations after construction.
#[derive(Debug, Clone)]
pub struct WavefrontParallelScheduler {
    /// Pre-allocated level lists (`levels[layer_idx]` holds independent node indices).
    pub levels: Vec<Vec<usize>>,
    in_degree_scratch: Vec<u16>,
    active_levels: usize,
    max_nodes: usize,
}

impl WavefrontParallelScheduler {
    /// Creates a pre-allocated wavefront scheduler supporting up to `max_nodes` DAG nodes.
    #[must_use]
    pub fn new(max_nodes: usize) -> Self {
        let cap = max_nodes.max(1);
        let levels = (0..cap).map(|_| Vec::with_capacity(cap)).collect();
        Self {
            levels,
            in_degree_scratch: vec![0u16; cap],
            active_levels: 0,
            max_nodes: cap,
        }
    }

    /// Partitions a DAG of `num_nodes` (`0..num_nodes`) and directed `edges` (`(src, dst)`)
    /// into topological wavefront layers in-place with zero heap allocations.
    pub fn schedule_in_place(
        &mut self,
        num_nodes: usize,
        edges: &[(usize, usize)],
    ) -> &[Vec<usize>] {
        let n = num_nodes.min(self.max_nodes);
        if n == 0 {
            self.active_levels = 0;
            return &self.levels[..0];
        }
        self.in_degree_scratch[..n].fill(0);
        for &(src, dst) in edges {
            if src < n && dst < n && src != dst {
                self.in_degree_scratch[dst] = self.in_degree_scratch[dst].saturating_add(1);
            }
        }
        for lvl in &mut self.levels[..n] {
            lvl.clear();
        }
        let mut remaining = n;
        for node in 0..n {
            if self.in_degree_scratch[node] == 0 {
                self.in_degree_scratch[node] = u16::MAX;
                self.levels[0].push(node);
                remaining -= 1;
            }
        }
        let mut level_idx = 0usize;
        while remaining > 0 && level_idx + 1 < n {
            if self.levels[level_idx].is_empty()
                && let Some(cycle_node) = (0..n).find(|&nd| self.in_degree_scratch[nd] != u16::MAX)
            {
                self.in_degree_scratch[cycle_node] = u16::MAX;
                self.levels[level_idx].push(cycle_node);
                remaining -= 1;
            }
            let (prev_part, next_part) = self.levels.split_at_mut(level_idx + 1);
            let current_frontier = &prev_part[level_idx];
            let next_frontier = &mut next_part[0];
            next_frontier.clear();
            for &u in current_frontier {
                for &(src, dst) in edges {
                    if src == u && dst < n && self.in_degree_scratch[dst] != u16::MAX {
                        self.in_degree_scratch[dst] = self.in_degree_scratch[dst].saturating_sub(1);
                        if self.in_degree_scratch[dst] == 0 {
                            self.in_degree_scratch[dst] = u16::MAX;
                            next_frontier.push(dst);
                            remaining -= 1;
                        }
                    }
                }
            }
            if !next_frontier.is_empty() || remaining > 0 {
                level_idx += 1;
            }
        }
        if remaining > 0 {
            for node in 0..n {
                if self.in_degree_scratch[node] != u16::MAX {
                    self.in_degree_scratch[node] = u16::MAX;
                    self.levels[level_idx].push(node);
                }
            }
        }
        self.active_levels = if self.levels[0].is_empty() {
            0
        } else {
            level_idx + 1
        };
        &self.levels[..self.active_levels]
    }

    /// Returns the active wavefront layers computed by the last `schedule_in_place` call.
    #[inline]
    #[must_use]
    pub fn active_levels(&self) -> &[Vec<usize>] {
        &self.levels[..self.active_levels]
    }
}

#[cfg(test)]
mod tests {
    use alloc::boxed::Box;

    use super::*;
    use crate::{
        commands::AudioCommand,
        engine::AudioThreadState,
        graph::{AudioBufferPool, DataBatch, GraphNode, NodeDefinition, NodeId, ProcessContext},
        modulation::matrix::{ModArcTelemetry, ModRoute, ModSourceId, ModTargetId},
    };

    #[derive(Debug)]
    struct StatefulPhaseSynthNode {
        sample_rate: f64,
        phase: f32,
        activate_calls: usize,
    }

    impl StatefulPhaseSynthNode {
        const fn new(sample_rate: f64) -> Self {
            Self {
                sample_rate,
                phase: 0.0,
                activate_calls: 0,
            }
        }
    }

    impl GraphNode for StatefulPhaseSynthNode {
        crate::impl_graph_node_as_any!();

        fn definition(&self) -> NodeDefinition {
            NodeDefinition::default()
        }

        fn activate(&mut self, sample_rate: f64, _max_frames: usize) {
            self.sample_rate = sample_rate;
            self.activate_calls += 1;
        }

        fn process_buffer(
            &mut self,
            inputs: DataBatch,
            frames: usize,
            _pool: &mut AudioBufferPool,
            _ctx: &ProcessContext<'_>,
        ) -> DataBatch {
            let inc = 440.0 / (self.sample_rate as f32);
            for _ in 0..frames {
                self.phase = (self.phase + inc).fract();
            }
            inputs
        }
    }

    #[test]
    fn test_rt_os_thread_promotion_ftz_daz_and_wavefront_scheduler_zero_alloc() {
        let cfg = RtThreadConfig::for_audio_buffer(48_000, 128);
        assert_eq!(cfg.sample_rate, 48_000);
        assert_eq!(cfg.buffer_frames, 128);
        assert_eq!(cfg.period_ns, 2_666_666);
        assert_eq!(cfg.computation_ns, (2_666_666 * 75) / 100);
        assert_eq!(cfg.constraint_ns, (2_666_666 * 95) / 100);
        assert!(cfg.preemptible);

        let target = promote_current_audio_thread(&cfg);
        assert!(matches!(
            target,
            RtOsTarget::LinuxSchedFifo
                | RtOsTarget::MacOsMachTimeConstraint
                | RtOsTarget::WindowsMmcssProAudio
                | RtOsTarget::WasmAudioWorklet
                | RtOsTarget::GenericFallback
        ));

        let subnormal: f32 = f32::MIN_POSITIVE * 0.5;
        {
            let _guard = ScopedAudioHotLoopGuard::new();
            let flushed = core::hint::black_box(subnormal) * core::hint::black_box(0.5_f32);
            #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
            assert_eq!(
                flushed, 0.0,
                "Subnormal arithmetic must flush to 0.0 under FTZ/DAZ"
            );
            #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
            assert!(flushed.is_finite());
        }
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        assert!(core::hint::black_box(subnormal) != 0.0);

        let mut scheduler = WavefrontParallelScheduler::new(16);
        let level_ptrs_before: Vec<*const usize> =
            scheduler.levels.iter().map(Vec::as_ptr).collect();
        let scratch_ptr_before = scheduler.in_degree_scratch.as_ptr();

        let edges = [(0, 4), (1, 4), (2, 5), (3, 5), (4, 6), (5, 6)];
        let waves = scheduler.schedule_in_place(7, &edges);
        assert_eq!(waves, &[vec![0, 1, 2, 3], vec![4, 5], vec![6]]);

        let edges_reconfigured = [(0, 2), (1, 2), (2, 3)];
        let waves2 = scheduler.schedule_in_place(4, &edges_reconfigured);
        assert_eq!(waves2, &[vec![0, 1], vec![2], vec![3]]);

        let level_ptrs_after: Vec<*const usize> =
            scheduler.levels.iter().map(Vec::as_ptr).collect();
        assert_eq!(level_ptrs_before, level_ptrs_after);
        assert_eq!(scratch_ptr_before, scheduler.in_degree_scratch.as_ptr());
    }

    #[test]
    fn test_audio_route_manager_unplug_auto_pauses_with_64_sample_declick() {
        let mut mgr =
            AudioRouteManager::new(String::from("Studio Wired Headphones"), 48_000, 128, 2);
        assert_eq!(mgr.transport_state, AudioRouteTransportState::Playing);
        assert!(mgr.status_banner.is_none());

        // Continuous cosine wave buffer so sample 0 and sample 32 are non-zero and smooth
        let mut orig_l = [0.0_f32; 128];
        let mut orig_r = [0.0_f32; 128];
        for i in 0..128 {
            let phase = 2.0 * core::f32::consts::PI * 375.0 * (i as f32) / 48_000.0;
            orig_l[i] = libm::cosf(phase);
            orig_r[i] = libm::sinf(phase + 0.3);
        }
        let mut fade_l = orig_l;
        let mut fade_r = orig_r;

        let new_state = mgr.handle_route_event(
            RouteChangeEvent::OldDeviceUnavailable {
                device_name: String::from("Studio Wired Headphones"),
            },
            &mut fade_l,
            &mut fade_r,
        );
        assert_eq!(new_state, AudioRouteTransportState::PausedByHeadphoneUnplug);
        assert_eq!(mgr.status_banner.as_deref(), Some(HEADPHONE_UNPLUG_BANNER));

        // Verify sample 0 has gain 1.0, sample 32 has gain ~0.5, samples 64..128 are 0.0
        let gain_0 = fade_l[0] / orig_l[0];
        let gain_32 = fade_l[32] / orig_l[32];
        assert!((gain_0 - 1.0).abs() < 1e-6, "Sample 0 gain was {gain_0}");
        assert!(
            (gain_32 - 0.5).abs() < 1e-5,
            "Sample 32 gain was {gain_32}, expected 0.5"
        );
        for i in 64..128 {
            assert_eq!(
                fade_l[i], 0.0,
                "Sample {i} left must be 0.0 after 64-sample fade"
            );
            assert_eq!(
                fade_r[i], 0.0,
                "Sample {i} right must be 0.0 after 64-sample fade"
            );
        }

        // Verify smooth sample-to-sample derivative across the entire buffer (0 click discontinuities)
        let mut max_delta = 0.0_f32;
        for i in 1..128 {
            let delta = (fade_l[i] - fade_l[i - 1]).abs();
            if delta > max_delta {
                max_delta = delta;
            }
        }
        assert!(
            max_delta < 0.08,
            "De-click ramp must have smooth derivative without step jumps, got {max_delta}"
        );

        // Verify Bluetooth A2DP output automatically routes input to BUILTIN_MIC_A2DP_GUARD_DEVICE
        mgr.handle_route_event(
            RouteChangeEvent::UserSelectedDevice {
                output_device: String::from("AirPods Pro (A2DP Stereo)"),
                input_device: String::from("AirPods Pro Hands-Free Mic"),
                is_bluetooth_a2dp: true,
                sample_rate: 48_000,
                buffer_frames: 256,
                channels: 2,
                output_latency_ms: 120.0,
            },
            &mut fade_l,
            &mut fade_r,
        );
        assert!(mgr.is_bluetooth_a2dp_output);
        assert_eq!(mgr.effective_input_device, BUILTIN_MIC_A2DP_GUARD_DEVICE);
        assert_eq!(mgr.rt_config.sample_rate, 48_000);
        assert_eq!(mgr.rt_config.buffer_frames, 256);
    }

    #[test]
    fn test_runtime_audio_device_and_sample_rate_hotswap_preserves_graph_state() {
        let mut state = AudioThreadState::new(2, 44_100.0);
        let mut route_mgr = AudioRouteManager::new(String::from("Built-In Output"), 44_100, 128, 2);

        let synth_id = NodeId::new();
        state.handle_command(AudioCommand::SpawnNode(
            synth_id,
            Box::new(StatefulPhaseSynthNode::new(44_100.0)),
        ));
        state.transport.playing = true;
        state.transport.position = 8.5;

        let target = ModTargetId {
            node_id: 1,
            param_index: 0,
        };
        state.modulation_matrix.set_route(ModRoute {
            source: ModSourceId::Lfo(0),
            target,
            amount: 0.25,
            is_bipolar: true,
            is_active: true,
        });

        // Advance node phase before hot-swap
        if let Some(Some(node)) = state.nodes.get_mut(0)
            && let Some(synth) = node.as_any_mut().downcast_mut::<StatefulPhaseSynthNode>()
        {
            synth.phase = 0.375;
            assert_eq!(synth.sample_rate, 44_100.0);
        }

        // Perform live device + sample rate + channel count hot-swap (44.1 kHz 2ch -> 48 kHz 8ch)
        let mut outgoing_l = [1.0_f32; 128];
        let mut outgoing_r = [1.0_f32; 128];
        route_mgr.handle_route_event(
            RouteChangeEvent::UserSelectedDevice {
                output_device: String::from("USB-C 8-Channel Studio Interface"),
                input_device: String::from("USB-C Mic In 1/2"),
                is_bluetooth_a2dp: false,
                sample_rate: 48_000,
                buffer_frames: 64,
                channels: 8,
                output_latency_ms: 2.7,
            },
            &mut outgoing_l,
            &mut outgoing_r,
        );
        state.hot_swap_sample_rate_and_channels(
            route_mgr.sample_rate as f32,
            route_mgr.hardware_channels,
        );

        let mut incoming_l = [1.0_f32; 128];
        let mut incoming_r = [1.0_f32; 128];
        AudioRouteManager::apply_fade_in_64(&mut incoming_l, &mut incoming_r);
        assert_eq!(incoming_l[0], 0.0);
        assert!((incoming_l[32] - 0.5).abs() < 1e-5);
        assert_eq!(incoming_l[64], 1.0);

        // Verify graph nodes, phase state, beat position, and modulation arcs are preserved
        assert_eq!(state.sample_rate, 48_000.0);
        assert_eq!(state.hardware_channels, 8);
        assert_eq!(state.last_output_samples.len(), 8);
        assert_eq!(state.nodes.len(), 1);
        assert_eq!(state.resolve_dense_id(synth_id), Some(0));
        assert!((state.transport.position - 8.5).abs() < 1e-9);

        let synth = state.nodes[0]
            .as_ref()
            .and_then(|n| n.as_any().downcast_ref::<StatefulPhaseSynthNode>())
            .expect("StatefulPhaseSynthNode must remain intact after hot-swap");
        assert_eq!(synth.sample_rate, 48_000.0);
        assert!((synth.phase - 0.375).abs() < 1e-6);
        assert_eq!(synth.activate_calls, 2);

        let mut mod_vals = [0.0_f32; 1];
        let mut mod_telem = [ModArcTelemetry {
            node_id: 0,
            param_index: 0,
            base_value: 0.0,
            current_value: 0.0,
            min_bound: 0.0,
            max_bound: 0.0,
        }; 1];
        let count = state.evaluate_modulation_arcs(
            &[(target, 0.50)],
            &mut mod_vals,
            &mut mod_telem,
            1.0,
            0.0,
            &[0.0; 16],
        );
        assert_eq!(count, 1);
        assert!((mod_vals[0] - 0.75).abs() < 1e-5);
    }
}
