//! Env-gated, lock-free, zero-allocation audio cycle timeline tracer.
//!
//! When the `TONBAND_CYCLE_TRACE` environment variable is set (any non-empty value
//! other than `"0"`), or when enabled at runtime via
//! [`set_tracing_enabled`], each
//! audio callback cycle records nanosecond timestamps at fixed
//! [`TracePoint`] milestones into a preallocated
//! 1,024-slot ring buffer and accumulates latency histograms across 4,096-sample
//! overwrite-oldest rings.
//!
//! When disabled, every entry point reduces to a single relaxed atomic check and
//! early return. On `no_std` targets (`not(feature = "std")`), all entry points
//! compile to zero-cost inline no-op stubs with an identical API so engine code
//! never requires `#[cfg]` clutter at call sites.

/// Environment variable name that activates cycle timeline tracing at startup.
pub const ENV_CYCLE_TRACE: &str = "TONBAND_CYCLE_TRACE";

/// Number of fixed pipeline measurement points recorded per audio cycle.
pub const TRACE_POINT_COUNT: usize = 8;

/// Number of per-cycle slots retained in the preallocated timeline ring buffer.
pub const CYCLE_RING_SLOTS: usize = 1024;

/// Number of samples retained in each overwrite-oldest latency histogram ring.
pub const HISTOGRAM_SLOTS: usize = 4096;

/// Fixed pipeline measurement points within an audio callback cycle.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub enum TracePoint {
    /// Entry to the audio callback / render block.
    CallbackStart = 0,
    /// Completion of host command queue draining.
    CmdDrainEnd = 1,
    /// Completion of topology swap / pending graph updates.
    TopologySwapEnd = 2,
    /// Completion of modulation matrix and automation evaluation.
    ModulationEnd = 3,
    /// Completion of DSP graph execution.
    DspGraphEnd = 4,
    /// Completion of parallel worker thread synchronization.
    ParallelWaitEnd = 5,
    /// Completion of master output mixdown and finalization.
    OutputMixEnd = 6,
    /// Exit from the audio callback / render block.
    CallbackEnd = 7,
}

const _: () = assert!(TracePoint::CallbackEnd as usize + 1 == TRACE_POINT_COUNT);

/// Percentile summary computed from a single latency histogram ring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HistogramSummary {
    /// Number of samples included in this summary (`0..=HISTOGRAM_SLOTS`).
    pub samples: usize,
    /// Minimum recorded duration in nanoseconds.
    pub min_ns: u64,
    /// Median (50th percentile) duration in nanoseconds.
    pub p50_ns: u64,
    /// 95th percentile duration in nanoseconds.
    pub p95_ns: u64,
    /// Maximum recorded duration in nanoseconds.
    pub max_ns: u64,
}

/// Strongly-typed snapshot of all recorded cycle-trace latency histograms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CycleTraceSnapshot {
    /// Total number of cycles started since initialization or last reset.
    pub total_cycles: u64,
    /// Total audio callback duration (`CallbackStart` -> `CallbackEnd`).
    pub total_callback: HistogramSummary,
    /// DSP graph execution duration (`ModulationEnd` -> `DspGraphEnd`).
    pub dsp_graph: HistogramSummary,
    /// Parallel worker synchronization wait (`DspGraphEnd` -> `ParallelWaitEnd`).
    pub parallel_wait: HistogramSummary,
    /// Accumulated out-of-process / native plugin wait time per cycle.
    pub plugin_wait: HistogramSummary,
}

/// Snapshot of a single slot in the per-cycle timeline ring buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CycleSlotSnapshot {
    /// Sequence number currently occupying this ring slot (`0` if never written).
    pub seq: u64,
    /// Nanosecond timestamps relative to tracer origin (`0` if unstamped).
    pub points_ns: [u64; TRACE_POINT_COUNT],
    /// Accumulated plugin wait duration for this cycle in nanoseconds.
    pub plugin_wait_ns: u64,
}

#[cfg(feature = "std")]
mod imp {
    use alloc::{boxed::Box, vec::Vec};
    use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
    use std::sync::OnceLock;

    use instant::Instant;

    use super::{
        CYCLE_RING_SLOTS, CycleSlotSnapshot, CycleTraceSnapshot, ENV_CYCLE_TRACE, HISTOGRAM_SLOTS,
        HistogramSummary, TRACE_POINT_COUNT, TracePoint,
    };

    const CYCLE_RING_MASK: usize = CYCLE_RING_SLOTS - 1;
    const HISTOGRAM_MASK: usize = HISTOGRAM_SLOTS - 1;

    const _: () = assert!(CYCLE_RING_SLOTS.is_power_of_two());
    const _: () = assert!(HISTOGRAM_SLOTS.is_power_of_two());

    /// Environment value that explicitly disables tracing.
    const ENV_DISABLED_VALUE: &str = "0";

    /// Runtime override state: defer to `TONBAND_CYCLE_TRACE` environment variable.
    const OVERRIDE_UNSET: u8 = 0;
    /// Runtime override state: force disabled.
    const OVERRIDE_DISABLED: u8 = 1;
    /// Runtime override state: force enabled.
    const OVERRIDE_ENABLED: u8 = 2;

    /// Empty-slot sentinel in histogram rings; recorded values are stored as `ns + 1`.
    const EMPTY_HIST_SENTINEL: u64 = 0;

    /// Percentile numerator for P95 calculation.
    const P95_NUMERATOR: usize = 95;
    /// Percentile denominator for percentage calculation.
    const PERCENT_DENOMINATOR: usize = 100;

    struct CycleSlot {
        seq: AtomicU64,
        points: [AtomicU64; TRACE_POINT_COUNT],
        plugin_wait_ns: AtomicU64,
        has_plugin_wait: AtomicBool,
    }

    impl CycleSlot {
        fn new() -> Self {
            Self {
                seq: AtomicU64::new(0),
                points: core::array::from_fn(|_| AtomicU64::new(0)),
                plugin_wait_ns: AtomicU64::new(0),
                has_plugin_wait: AtomicBool::new(false),
            }
        }

        fn reset_for_seq(&self, seq: u64) {
            self.seq.store(seq, Ordering::Relaxed);
            for point in &self.points {
                point.store(0, Ordering::Relaxed);
            }
            self.plugin_wait_ns.store(0, Ordering::Relaxed);
            self.has_plugin_wait.store(false, Ordering::Relaxed);
        }

        #[inline]
        fn point(&self, point: TracePoint) -> u64 {
            self.points[point as usize].load(Ordering::Relaxed)
        }

        fn snapshot(&self) -> CycleSlotSnapshot {
            let mut points_ns = [0u64; TRACE_POINT_COUNT];
            for (dst, src) in points_ns.iter_mut().zip(self.points.iter()) {
                *dst = src.load(Ordering::Relaxed);
            }
            CycleSlotSnapshot {
                seq: self.seq.load(Ordering::Relaxed),
                points_ns,
                plugin_wait_ns: self.plugin_wait_ns.load(Ordering::Relaxed),
            }
        }
    }

    struct Histogram {
        samples: Box<[AtomicU64]>,
        next: AtomicU64,
    }

    impl Histogram {
        fn new() -> Self {
            let samples: Vec<AtomicU64> = (0..HISTOGRAM_SLOTS).map(|_| AtomicU64::new(0)).collect();
            Self {
                samples: samples.into_boxed_slice(),
                next: AtomicU64::new(0),
            }
        }

        #[inline]
        fn push(&self, value_ns: u64) {
            let encoded = value_ns.saturating_add(1);
            let idx = (self.next.fetch_add(1, Ordering::Relaxed) as usize) & HISTOGRAM_MASK;
            self.samples[idx].store(encoded, Ordering::Relaxed);
        }

        fn clear(&self) {
            self.next.store(0, Ordering::Relaxed);
            for sample in &self.samples {
                sample.store(EMPTY_HIST_SENTINEL, Ordering::Relaxed);
            }
        }

        fn summarize(&self) -> HistogramSummary {
            let mut values: Vec<u64> = self
                .samples
                .iter()
                .filter_map(|slot| slot.load(Ordering::Relaxed).checked_sub(1))
                .collect();
            if values.is_empty() {
                return HistogramSummary::default();
            }
            values.sort_unstable();
            let n = values.len();
            let p50_idx = (n - 1) / 2;
            let p95_idx = ((n - 1) * P95_NUMERATOR) / PERCENT_DENOMINATOR;
            HistogramSummary {
                samples: n,
                min_ns: values[0],
                p50_ns: values[p50_idx],
                p95_ns: values[p95_idx],
                max_ns: values[n - 1],
            }
        }
    }

    struct TraceStorage {
        origin: Instant,
        slots: Box<[CycleSlot]>,
        hist_total_callback: Histogram,
        hist_dsp_graph: Histogram,
        hist_parallel_wait: Histogram,
        hist_plugin_wait: Histogram,
    }

    impl TraceStorage {
        fn new() -> Self {
            let slots: Vec<CycleSlot> = (0..CYCLE_RING_SLOTS).map(|_| CycleSlot::new()).collect();
            Self {
                origin: Instant::now(),
                slots: slots.into_boxed_slice(),
                hist_total_callback: Histogram::new(),
                hist_dsp_graph: Histogram::new(),
                hist_parallel_wait: Histogram::new(),
                hist_plugin_wait: Histogram::new(),
            }
        }

        fn clear(&self) {
            for slot in &self.slots {
                slot.reset_for_seq(0);
            }
            self.hist_total_callback.clear();
            self.hist_dsp_graph.clear();
            self.hist_parallel_wait.clear();
            self.hist_plugin_wait.clear();
        }
    }

    static ENV_ENABLED: OnceLock<bool> = OnceLock::new();
    static RUNTIME_OVERRIDE: AtomicU8 = AtomicU8::new(OVERRIDE_UNSET);
    static STORAGE: OnceLock<TraceStorage> = OnceLock::new();
    static CURRENT_SEQ: AtomicU64 = AtomicU64::new(0);

    fn read_env_flag() -> bool {
        match std::env::var(ENV_CYCLE_TRACE) {
            Ok(value) => !value.is_empty() && value != ENV_DISABLED_VALUE,
            Err(std::env::VarError::NotPresent) => false,
            Err(std::env::VarError::NotUnicode(raw)) => {
                crate::logging::warn!(
                    "Ignoring non-UTF8 {ENV_CYCLE_TRACE} environment value ({})",
                    raw.display()
                );
                false
            }
        }
    }

    #[inline]
    const fn slot_index(seq: u64) -> usize {
        (seq as usize) & CYCLE_RING_MASK
    }

    /// Returns `true` when cycle timeline tracing is currently active.
    #[must_use]
    #[inline]
    pub fn enabled() -> bool {
        match RUNTIME_OVERRIDE.load(Ordering::Relaxed) {
            OVERRIDE_ENABLED => true,
            OVERRIDE_DISABLED => false,
            _ => *ENV_ENABLED.get_or_init(read_env_flag),
        }
    }

    /// Pre-resolves `TONBAND_CYCLE_TRACE` and preallocates trace rings off the RT thread.
    pub fn prewarm() {
        let env_on = *ENV_ENABLED.get_or_init(read_env_flag);
        if env_on || RUNTIME_OVERRIDE.load(Ordering::Relaxed) == OVERRIDE_ENABLED {
            let _storage: &TraceStorage = STORAGE.get_or_init(TraceStorage::new);
        }
    }

    /// Enables or disables cycle timeline tracing at runtime.
    ///
    /// When enabling, preallocates the timeline and histogram rings immediately
    /// on the calling thread so subsequent real-time audio callbacks perform
    /// zero heap allocations.
    pub fn set_tracing_enabled(on: bool) {
        if on {
            let _storage: &TraceStorage = STORAGE.get_or_init(TraceStorage::new);
            RUNTIME_OVERRIDE.store(OVERRIDE_ENABLED, Ordering::Release);
        } else {
            RUNTIME_OVERRIDE.store(OVERRIDE_DISABLED, Ordering::Release);
        }
    }

    /// Test-friendly alias for [`set_tracing_enabled`].
    pub fn set_enabled_for_test(on: bool) {
        set_tracing_enabled(on);
    }

    /// Clears all recorded cycle slots, histogram rings, and the cycle counter.
    pub fn reset() {
        CURRENT_SEQ.store(0, Ordering::Release);
        if let Some(storage) = STORAGE.get() {
            storage.clear();
        }
    }

    /// Starts a new audio callback cycle in the timeline ring.
    ///
    /// Returns the 1-based monotonic sequence number for this cycle, or `0`
    /// when tracing is disabled.
    #[inline]
    pub fn begin_cycle() -> u64 {
        if !enabled() {
            return 0;
        }
        let storage = STORAGE.get_or_init(TraceStorage::new);
        let seq = CURRENT_SEQ.fetch_add(1, Ordering::AcqRel) + 1;
        storage.slots[slot_index(seq)].reset_for_seq(seq);
        seq
    }

    /// Records the current timestamp (nanoseconds since tracer origin) for
    /// `point` in the active cycle slot.
    ///
    /// When `point` is [`TracePoint::CallbackEnd`], updates all four latency
    /// histogram rings lock-free.
    #[inline]
    pub fn mark(point: TracePoint) {
        if !enabled() {
            return;
        }
        let Some(storage) = STORAGE.get() else {
            return;
        };
        let seq = CURRENT_SEQ.load(Ordering::Acquire);
        if seq == 0 {
            return;
        }
        let now_ns = (storage.origin.elapsed().as_nanos() as u64).max(1);
        let slot = &storage.slots[slot_index(seq)];
        slot.points[point as usize].store(now_ns, Ordering::Relaxed);
        if point == TracePoint::CallbackEnd {
            push_cycle_histograms(storage, slot);
        }
    }

    #[inline]
    fn push_cycle_histograms(storage: &TraceStorage, slot: &CycleSlot) {
        let cb_start = slot.point(TracePoint::CallbackStart);
        let cb_end = slot.point(TracePoint::CallbackEnd);
        if cb_start != 0 && cb_end >= cb_start {
            storage.hist_total_callback.push(cb_end - cb_start);
        }

        let mod_end = slot.point(TracePoint::ModulationEnd);
        let dsp_end = slot.point(TracePoint::DspGraphEnd);
        if mod_end != 0 && dsp_end >= mod_end {
            storage.hist_dsp_graph.push(dsp_end - mod_end);
        }

        let par_end = slot.point(TracePoint::ParallelWaitEnd);
        if dsp_end != 0 && par_end >= dsp_end {
            storage.hist_parallel_wait.push(par_end - dsp_end);
        }

        if slot.has_plugin_wait.load(Ordering::Relaxed) {
            storage
                .hist_plugin_wait
                .push(slot.plugin_wait_ns.load(Ordering::Relaxed));
        }
    }

    /// RAII guard that measures the enclosing scope's duration and accumulates
    /// it into the current cycle's `plugin_wait_ns` counter on `Drop`.
    #[derive(Debug)]
    pub struct PluginWaitGuard {
        start: Option<Instant>,
        seq: u64,
    }

    /// Begins timing a plugin wait region for the active cycle.
    ///
    /// Returns a zero-cost inert guard when tracing is disabled.
    #[must_use]
    #[inline]
    pub fn plugin_wait() -> PluginWaitGuard {
        if !enabled() || STORAGE.get().is_none() {
            return PluginWaitGuard {
                start: None,
                seq: 0,
            };
        }
        let seq = CURRENT_SEQ.load(Ordering::Acquire);
        if seq == 0 {
            return PluginWaitGuard {
                start: None,
                seq: 0,
            };
        }
        PluginWaitGuard {
            start: Some(Instant::now()),
            seq,
        }
    }

    impl Drop for PluginWaitGuard {
        #[inline]
        fn drop(&mut self) {
            let Some(start) = self.start else {
                return;
            };
            let Some(storage) = STORAGE.get() else {
                return;
            };
            let elapsed_ns = start.elapsed().as_nanos() as u64;
            let slot = &storage.slots[slot_index(self.seq)];
            slot.plugin_wait_ns.fetch_add(elapsed_ns, Ordering::Relaxed);
            slot.has_plugin_wait.store(true, Ordering::Relaxed);
        }
    }

    /// Computes a typed snapshot of all four latency histograms without
    /// clearing the underlying rings.
    #[must_use]
    pub fn snapshot_histograms() -> CycleTraceSnapshot {
        let Some(storage) = STORAGE.get() else {
            return CycleTraceSnapshot::default();
        };
        CycleTraceSnapshot {
            total_cycles: CURRENT_SEQ.load(Ordering::Acquire),
            total_callback: storage.hist_total_callback.summarize(),
            dsp_graph: storage.hist_dsp_graph.summarize(),
            parallel_wait: storage.hist_parallel_wait.summarize(),
            plugin_wait: storage.hist_plugin_wait.summarize(),
        }
    }

    /// Returns a snapshot of the ring slot currently holding cycle `seq`, if
    /// `seq` has not been overwritten by a newer cycle.
    #[must_use]
    pub fn slot_snapshot(seq: u64) -> Option<CycleSlotSnapshot> {
        if seq == 0 {
            return None;
        }
        let storage = STORAGE.get()?;
        let snap = storage.slots[slot_index(seq)].snapshot();
        (snap.seq == seq).then_some(snap)
    }
}

#[cfg(not(feature = "std"))]
mod imp {
    use super::{CycleSlotSnapshot, CycleTraceSnapshot, TracePoint};

    /// Zero-cost no-op plugin wait guard for `no_std` builds.
    #[derive(Debug)]
    pub struct PluginWaitGuard;

    /// Always returns `false` on `no_std` builds.
    #[must_use]
    #[inline]
    pub const fn enabled() -> bool {
        false
    }

    /// No-op on `no_std` builds.
    #[inline]
    pub const fn prewarm() {}

    /// No-op on `no_std` builds.
    #[inline]
    pub const fn set_tracing_enabled(_on: bool) {}

    /// No-op on `no_std` builds.
    #[inline]
    pub const fn set_enabled_for_test(_on: bool) {}

    /// No-op on `no_std` builds.
    #[inline]
    pub const fn reset() {}

    /// No-op on `no_std` builds; always returns `0`.
    #[must_use]
    #[inline]
    pub const fn begin_cycle() -> u64 {
        0
    }

    /// No-op on `no_std` builds.
    #[inline]
    pub const fn mark(_point: TracePoint) {}

    /// Returns a zero-cost inert guard on `no_std` builds.
    #[must_use]
    #[inline]
    pub const fn plugin_wait() -> PluginWaitGuard {
        PluginWaitGuard
    }

    /// Returns an empty snapshot on `no_std` builds.
    #[must_use]
    #[inline]
    pub const fn snapshot_histograms() -> CycleTraceSnapshot {
        CycleTraceSnapshot {
            total_cycles: 0,
            total_callback: super::HistogramSummary {
                samples: 0,
                min_ns: 0,
                p50_ns: 0,
                p95_ns: 0,
                max_ns: 0,
            },
            dsp_graph: super::HistogramSummary {
                samples: 0,
                min_ns: 0,
                p50_ns: 0,
                p95_ns: 0,
                max_ns: 0,
            },
            parallel_wait: super::HistogramSummary {
                samples: 0,
                min_ns: 0,
                p50_ns: 0,
                p95_ns: 0,
                max_ns: 0,
            },
            plugin_wait: super::HistogramSummary {
                samples: 0,
                min_ns: 0,
                p50_ns: 0,
                p95_ns: 0,
                max_ns: 0,
            },
        }
    }

    /// Always returns `None` on `no_std` builds.
    #[must_use]
    #[inline]
    pub const fn slot_snapshot(_seq: u64) -> Option<CycleSlotSnapshot> {
        None
    }
}

pub use imp::{
    PluginWaitGuard, begin_cycle, enabled, mark, plugin_wait, prewarm, reset, set_enabled_for_test,
    set_tracing_enabled, slot_snapshot, snapshot_histograms,
};

#[cfg(all(test, feature = "std"))]
mod tests {
    use std::sync::Mutex;

    use super::*;

    static TRACE_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn disabled_path_is_zero_cost_noop() {
        let _lock = TRACE_TEST_LOCK
            .lock()
            .expect("trace test mutex should not be poisoned");
        set_enabled_for_test(false);
        reset();

        assert!(!enabled());
        assert_eq!(begin_cycle(), 0);
        mark(TracePoint::CallbackStart);
        let guard = plugin_wait();
        assert!(alloc::format!("{guard:?}").contains("PluginWaitGuard"));
        drop(guard);
        mark(TracePoint::CallbackEnd);

        let snap = snapshot_histograms();
        assert_eq!(snap.total_cycles, 0);
        assert_eq!(snap.total_callback.samples, 0);
        assert_eq!(snap.plugin_wait.samples, 0);
    }

    #[test]
    fn records_all_trace_points_plugin_wait_and_histograms() {
        let _lock = TRACE_TEST_LOCK
            .lock()
            .expect("trace test mutex should not be poisoned");
        set_enabled_for_test(true);
        reset();

        let seq = begin_cycle();
        assert_eq!(seq, 1);
        mark(TracePoint::CallbackStart);
        mark(TracePoint::CmdDrainEnd);
        mark(TracePoint::TopologySwapEnd);
        mark(TracePoint::ModulationEnd);
        {
            let _wait_guard = plugin_wait();
            std::thread::sleep(std::time::Duration::from_micros(150));
        }
        mark(TracePoint::DspGraphEnd);
        mark(TracePoint::ParallelWaitEnd);
        mark(TracePoint::OutputMixEnd);
        mark(TracePoint::CallbackEnd);

        let slot = slot_snapshot(seq).expect("active cycle slot should be present");
        assert_eq!(slot.seq, 1);
        for idx in 0..TRACE_POINT_COUNT {
            assert!(
                slot.points_ns[idx] > 0,
                "TracePoint index {idx} must be stamped"
            );
            if idx > 0 {
                assert!(
                    slot.points_ns[idx] >= slot.points_ns[idx - 1],
                    "Timestamps must be monotonic at index {idx}"
                );
            }
        }
        assert!(
            slot.plugin_wait_ns >= 50_000,
            "PluginWaitGuard must record elapsed wait time, got {} ns",
            slot.plugin_wait_ns
        );

        let snap = snapshot_histograms();
        assert_eq!(snap.total_cycles, 1);
        assert_eq!(snap.total_callback.samples, 1);
        assert_eq!(snap.dsp_graph.samples, 1);
        assert_eq!(snap.parallel_wait.samples, 1);
        assert_eq!(snap.plugin_wait.samples, 1);
        assert!(snap.total_callback.max_ns >= snap.total_callback.min_ns);
        assert!(snap.plugin_wait.min_ns >= 50_000);

        set_enabled_for_test(false);
        reset();
    }

    #[test]
    fn ring_wraparound_overwrites_oldest_slots_cleanly() {
        let _lock = TRACE_TEST_LOCK
            .lock()
            .expect("trace test mutex should not be poisoned");
        set_enabled_for_test(true);
        reset();

        let total = (CYCLE_RING_SLOTS as u64) + 25;
        for _ in 0..total {
            let seq = begin_cycle();
            assert!(seq > 0);
            mark(TracePoint::CallbackStart);
            mark(TracePoint::ModulationEnd);
            mark(TracePoint::DspGraphEnd);
            mark(TracePoint::ParallelWaitEnd);
            mark(TracePoint::CallbackEnd);
        }

        // Oldest slot (seq 1) was overwritten by seq 1025.
        assert_eq!(slot_snapshot(1), None);
        let newest = slot_snapshot(total).expect("newest cycle slot must be retained");
        assert_eq!(newest.seq, total);

        let snap = snapshot_histograms();
        assert_eq!(snap.total_cycles, total);
        assert_eq!(snap.total_callback.samples, total as usize);
        assert!(snap.total_callback.min_ns <= snap.total_callback.p50_ns);
        assert!(snap.total_callback.p50_ns <= snap.total_callback.p95_ns);
        assert!(snap.total_callback.p95_ns <= snap.total_callback.max_ns);

        set_enabled_for_test(false);
        reset();
    }
}
