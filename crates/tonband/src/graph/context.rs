use alloc::sync::Arc;

use spin::Mutex;

use crate::{
    data_model::{ParameterId, storage::Storage},
    graph::{AudioBuffer, Transport},
};

/// Maximum number of automatable parameters per node.
/// Determines the size of the stack-allocated parameter slice arrays.
pub const MAX_NODE_PARAMS: usize = 32;

/// A wrapper for shared storage that implements `Debug`.
#[derive(Clone)]
pub struct DebugStorage(pub Arc<Mutex<dyn Storage>>);

impl core::fmt::Debug for DebugStorage {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Storage")
    }
}

/// Configuration for visualizer data reduction and scaling.
#[derive(Debug, Clone, Copy)]
pub struct VisualizerConfig {
    /// Whether visualization data should be sent.
    pub enabled: bool,
    /// Downsample factor (1 = full rate, 4 = reduced rate).
    pub downsample_factor: usize,
}

impl Default for VisualizerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            downsample_factor: 1,
        }
    }
}

/// Bitmask of active rendering and I/O subsystems.
#[repr(transparent)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct RenderSubsystemMask(pub u8);

impl RenderSubsystemMask {
    /// Empty mask (all subsystems disabled).
    pub const EMPTY: Self = Self(0);
    /// Master PCM audio output (`MasterBusNode`, hardware audio outputs, WAV/FLAC/OGG writers).
    pub const AUDIO_OUT: Self = Self(1 << 0);
    /// GPU video and visualization frame extraction (`VideoOutNode`).
    pub const VIDEO_OUT: Self = Self(1 << 1);
    /// External hardware, network, and IPC signal sinks (`OscOut`, `DmxOut`, `MidiOut`, `CvOut`, `ShmOut`, `NetDsp`).
    pub const EXTERNAL_SIGNAL_OUT: Self = Self(1 << 2);
    /// Real-time UI metering and scope ring buffers (`VisualizerNode`, `LufsMeterNode`, `SpectrumAnalyzerNode`).
    pub const UI_TELEMETRY: Self = Self(1 << 3);

    /// Default for headless audio-only bounce (`tona-render --output track.wav`).
    pub const HEADLESS_AUDIO_ONLY: Self = Self::AUDIO_OUT;
    /// Default for offline audio + video bounce (`tona-render --output track.wav --video track.mp4`).
    pub const OFFLINE_AUDIO_VIDEO: Self = Self(Self::AUDIO_OUT.0 | Self::VIDEO_OUT.0);
    /// Default for live interactive DAW / TUI / GUI session.
    pub const LIVE_ALL: Self = Self(
        Self::AUDIO_OUT.0 | Self::VIDEO_OUT.0 | Self::EXTERNAL_SIGNAL_OUT.0 | Self::UI_TELEMETRY.0,
    );

    /// Returns an empty mask.
    #[inline]
    #[must_use]
    pub const fn empty() -> Self {
        Self::EMPTY
    }

    /// Returns true if all bits in `other` are set in `self`.
    #[inline]
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Returns true if any bit in `other` is set in `self`.
    #[inline]
    #[must_use]
    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }

    /// Returns the bitwise union of `self` and `other`.
    #[inline]
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Inserts all bits from `other` into `self`.
    #[inline]
    pub const fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    /// Removes all bits in `other` from `self`.
    #[inline]
    pub const fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }
}

impl Default for RenderSubsystemMask {
    fn default() -> Self {
        Self::LIVE_ALL
    }
}

impl core::ops::BitOr for RenderSubsystemMask {
    type Output = Self;
    #[inline]
    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl core::ops::BitOrAssign for RenderSubsystemMask {
    #[inline]
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl core::ops::BitAnd for RenderSubsystemMask {
    type Output = Self;
    #[inline]
    fn bitand(self, rhs: Self) -> Self::Output {
        Self(self.0 & rhs.0)
    }
}

impl core::ops::Not for RenderSubsystemMask {
    type Output = Self;
    #[inline]
    fn not(self) -> Self::Output {
        Self(!self.0)
    }
}

/// The precision of the audio processing pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProcessingPrecision {
    #[default]
    F32,
    F64,
}

/// Context passed to `process_buffer`.
#[derive(Debug, Clone, Copy)]
pub struct ProcessContext<'a> {
    /// Sample rate of the audio context.
    pub sample_rate: f64,
    /// Transport state (borrowed — no Arc refcount bump per node).
    pub transport: &'a Transport,
    /// Delta time since last frame (seconds).
    pub delta_time: f32,
    /// Number of output channels (e.g. 2 for stereo).
    pub channels: usize,
    /// Current node ID being processed.
    pub node_id: crate::graph::NodeId,
    /// Precision to use for processing
    pub precision: ProcessingPrecision,
    /// Queue for sending status updates to UI.
    pub status_queue: Option<&'a crate::queues::StatusQueue>,
    /// Queue for sending IPC status updates to UI (zero-allocation).
    pub ipc_status_queue: Option<&'a crossbeam_queue::ArrayQueue<crate::commands::IpcStatus>>,
    /// Whether the engine is currently in auto-bypass mode (CPU budget exceeded).
    pub auto_bypass_active: bool,
    /// Visualizer configuration.
    pub visualizer_config: VisualizerConfig,
    /// Active rendering and I/O subsystem bitmask.
    pub subsystem_mask: RenderSubsystemMask,

    /// Optional start time for CPU budget tracking (used in tests and standalone modes).
    #[cfg(any(feature = "std", target_arch = "wasm32"))]
    pub budget_start_time: Option<instant::Instant>,
    #[cfg(not(any(feature = "std", target_arch = "wasm32")))]
    pub budget_start_time: Option<()>,

    /// CPU budget in microseconds.
    pub budget_micros: u64,
    /// Temporary access to hardware audio input.
    pub hardware_input: Option<&'a AudioBuffer>,
    /// Whether to enforce real-time safety checks (budget, auto-bypass).
    pub realtime_safety_checks: bool,
    /// **PRIMARY (new)**: Per-sample automation data indexed by node-local parameter index.
    /// `param_slices[local_idx]` is `Some(slice)` when the parameter is automated.
    /// Direct array index → O(1) access. Used by `#[audio_node]` macro-generated code.
    pub param_slices: &'a [Option<&'a [f32]>; MAX_NODE_PARAMS],

    /// **COMPAT (legacy)**: Same data in `(global_registry_idx, slice)` format.
    /// Used by handwritten nodes pending migration to `#[audio_node]`.
    /// Will be removed once all nodes use the macro.
    pub parameters: &'a [(usize, &'a [f32])],
    /// **COMPAT (legacy)**: Global parameter ID registry for `get_parameter_index`.
    pub parameter_registry: &'a [ParameterId],
    /// The active take ID for the track containing this node, if applicable.
    pub active_take: Option<usize>,
}

/// Empty param slices constant used by Default / constructor.
pub static EMPTY_PARAM_SLICES: [Option<&[f32]>; MAX_NODE_PARAMS] = [None; MAX_NODE_PARAMS];

/// Static empty transport used by Default.
static DEFAULT_TRANSPORT: spin::LazyLock<Transport> = spin::LazyLock::new(Transport::default);

impl Default for ProcessContext<'_> {
    fn default() -> Self {
        Self {
            sample_rate: f64::from(crate::constants::DEFAULT_SAMPLE_RATE),
            transport: &DEFAULT_TRANSPORT,
            delta_time: 0.0,
            channels: 2,
            node_id: crate::graph::NodeId::default(),
            precision: ProcessingPrecision::F32,
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            realtime_safety_checks: true,

            budget_start_time: None,
            budget_micros: 0,
            hardware_input: None,
            param_slices: &EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: VisualizerConfig::default(),
            subsystem_mask: RenderSubsystemMask::LIVE_ALL,
            active_take: None,
        }
    }
}

impl<'a> ProcessContext<'a> {
    #[must_use]
    pub fn new(sample_rate: f32, channels: usize, budget_micros: u64) -> Self {
        Self {
            sample_rate: crate::fast_math::f32_to_f64_soft_free(sample_rate),
            transport: &DEFAULT_TRANSPORT,
            delta_time: 1.0 / sample_rate,
            channels,
            node_id: crate::graph::NodeId::default(),
            precision: ProcessingPrecision::F32,
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,

            budget_start_time: None,
            budget_micros,
            hardware_input: None,
            realtime_safety_checks: true,
            param_slices: &EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: VisualizerConfig::default(),
            subsystem_mask: RenderSubsystemMask::LIVE_ALL,
            active_take: None,
        }
    }

    /// Returns true if the CPU budget has been exceeded.
    #[cfg(any(feature = "std", target_arch = "wasm32"))]
    #[must_use]
    pub fn budget_exceeded(&self) -> bool {
        self.budget_exceeded_with_headroom(0.0)
    }

    /// Returns true if the CPU budget has been exceeded.
    #[cfg(not(any(feature = "std", target_arch = "wasm32")))]
    #[must_use]
    pub const fn budget_exceeded(&self) -> bool {
        self.budget_exceeded_with_headroom(0.0)
    }

    /// Returns true if the CPU budget has been exceeded, with a given headroom (0.0 to 1.0).
    /// For example, 0.05 means return true if less than 5% of the budget remains.
    #[cfg(any(feature = "std", target_arch = "wasm32"))]
    #[must_use]
    pub fn budget_exceeded_with_headroom(&self, headroom: f32) -> bool {
        if !self.realtime_safety_checks {
            return false;
        }
        if self.auto_bypass_active {
            return true;
        }
        if let Some(start) = self.budget_start_time
            && self.budget_micros > 0
        {
            let elapsed = start.elapsed().as_micros() as u64;
            let limit = (self.budget_micros as f64 * (1.0 - f64::from(headroom))) as u64;
            return elapsed > limit;
        }
        false
    }

    /// Returns true if the CPU budget has been exceeded, with a given headroom (0.0 to 1.0).
    /// For example, 0.05 means return true if less than 5% of the budget remains.
    #[cfg(not(any(feature = "std", target_arch = "wasm32")))]
    #[must_use]
    pub const fn budget_exceeded_with_headroom(&self, headroom: f32) -> bool {
        _ = headroom;
        if !self.realtime_safety_checks {
            return false;
        }
        self.auto_bypass_active
    }

    // ── NEW API: O(1) parameter access by node-local index ──

    /// O(1) parameter evaluation by node-local index.
    /// Returns the automation/modulation value at the given sample frame,
    /// or `default` if the parameter is not currently automated.
    #[inline(always)]
    #[must_use]
    pub fn param(&self, local_idx: u32, frame: usize, default: f32) -> f32 {
        match self.param_slices.get(local_idx as usize) {
            Some(Some(buf)) => {
                if buf.is_empty() {
                    default
                } else if buf.len() == 1 {
                    buf[0]
                } else if frame < buf.len() {
                    buf[frame]
                } else {
                    buf[frame % buf.len()]
                }
            }
            _ => default,
        }
    }

    /// O(1) parameter slice access by node-local index.
    #[inline(always)]
    #[must_use]
    pub fn param_slice(&self, local_idx: u32) -> Option<&'a [f32]> {
        self.param_slices.get(local_idx as usize).copied().flatten()
    }

    /// Sums all automation sources for a given local parameter index into the output buffer.
    pub fn sum_param_into(&self, local_idx: u32, output: &mut [f32]) {
        if let Some(Some(buf)) = self.param_slices.get(local_idx as usize) {
            for (o, &v) in output.iter_mut().zip(buf.iter()) {
                *o += v;
            }
        }
    }

    // ── COMPAT API: for handwritten nodes pending migration ──

    /// **Compat**: Resolve a `ParameterId` to a global registry index.
    /// Handwritten nodes cache this result. Will be removed when all nodes use `#[audio_node]`.
    #[must_use]
    pub fn get_parameter_index(&self, id: &ParameterId) -> Option<usize> {
        self.parameter_registry.iter().position(|p| p == id)
    }

    /// **Compat**: Get parameter value by global registry index.
    #[must_use]
    pub fn get_parameter_by_idx(&self, idx: usize, frame: usize) -> Option<f32> {
        self.get_parameter_slice_by_idx(idx).and_then(|buf| {
            if buf.is_empty() {
                None
            } else if buf.len() == 1 {
                Some(buf[0])
            } else {
                Some(buf[frame % buf.len()])
            }
        })
    }

    /// **Compat**: Evaluate parameter by global registry index with fallback.
    #[must_use]
    pub fn evaluate_param_by_idx(&self, idx: usize, frame: usize, default_val: f32) -> f32 {
        self.get_parameter_by_idx(idx, frame).unwrap_or(default_val)
    }

    /// **Compat**: Get parameter slice by global registry index. O(n) linear scan.
    #[must_use]
    pub fn get_parameter_slice_by_idx(&self, idx: usize) -> Option<&'a [f32]> {
        self.parameters
            .iter()
            .find(|(p_idx, _)| *p_idx == idx)
            .map(|(_, buf)| *buf)
    }

    /// **Compat**: Get parameter slice by `ParameterId`. O(n) registry scan + O(n) linear scan.
    #[must_use]
    pub fn get_parameter_slice(&self, id: &ParameterId) -> Option<&'a [f32]> {
        let idx = self.parameter_registry.iter().position(|p| p == id)?;
        self.get_parameter_slice_by_idx(idx)
    }

    /// **Compat**: Get parameter value by `ParameterId`.
    #[must_use]
    pub fn get_parameter(&self, id: &ParameterId, frame: usize) -> Option<f32> {
        self.get_parameter_slice(id).and_then(|buf| {
            if buf.is_empty() {
                None
            } else if buf.len() == 1 {
                Some(buf[0])
            } else {
                buf.get(frame).copied()
            }
        })
    }

    /// **Compat**: Evaluate parameter by `ParameterId` with fallback.
    #[must_use]
    pub fn evaluate_param(&self, id: &ParameterId, frame: usize, default_val: f32) -> f32 {
        self.get_parameter(id, frame).unwrap_or(default_val)
    }

    /// **Compat**: Sums all parameter slices for the given global index into the output buffer.
    pub fn sum_parameter_slices(&self, idx: usize, output: &mut [f32]) {
        for (p_idx, buf) in self.parameters {
            if *p_idx == idx {
                for (o, &v) in output.iter_mut().zip(buf.iter()) {
                    *o += v;
                }
            }
        }
    }
}

#[cfg(test)]
mod extended_tests {
    use super::*;

    const TEST_SAMPLE_RATE: f32 = 48000.0;
    const TEST_CHANNELS: usize = 2;
    const TEST_BUDGET_MICROS: u64 = 5000;

    #[test]
    fn test_default_context_has_sane_defaults() {
        let ctx = ProcessContext::default();
        assert!(ctx.sample_rate > 0.0);
        assert_eq!(ctx.channels, 2);
        assert!(!ctx.auto_bypass_active);
        assert!(ctx.realtime_safety_checks);
        assert!(ctx.hardware_input.is_none());
        assert!(ctx.status_queue.is_none());
        assert_eq!(ctx.parameters.len(), 0);
        assert_eq!(ctx.parameter_registry.len(), 0);
        assert!(ctx.active_take.is_none());
    }

    #[test]
    fn test_new_sets_sample_rate_and_channels() {
        let ctx = ProcessContext::new(TEST_SAMPLE_RATE, TEST_CHANNELS, TEST_BUDGET_MICROS);
        assert!((ctx.sample_rate - f64::from(TEST_SAMPLE_RATE)).abs() < 0.01);
        assert_eq!(ctx.channels, TEST_CHANNELS);
        assert_eq!(ctx.budget_micros, TEST_BUDGET_MICROS);
    }

    #[test]
    fn test_new_computes_delta_time() {
        let ctx = ProcessContext::new(TEST_SAMPLE_RATE, TEST_CHANNELS, TEST_BUDGET_MICROS);
        let expected_dt = 1.0 / TEST_SAMPLE_RATE;
        assert!((ctx.delta_time - expected_dt).abs() < 1e-6);
    }

    // --- param() ---

    #[test]
    fn test_param_returns_default_when_no_automation() {
        let ctx = ProcessContext::default();
        let val = ctx.param(0, 0, 42.0);
        assert_eq!(val, 42.0);
    }

    #[test]
    fn test_param_returns_automated_value() {
        let auto_data: &[f32] = &[1.0, 2.0, 3.0, 4.0];
        let mut slices = EMPTY_PARAM_SLICES;
        slices[0] = Some(auto_data);

        let ctx = ProcessContext {
            param_slices: &slices,
            ..ProcessContext::default()
        };

        assert_eq!(ctx.param(0, 0, 0.0), 1.0);
        assert_eq!(ctx.param(0, 2, 0.0), 3.0);
    }

    #[test]
    fn test_param_single_sample_automation_returns_same_for_all_frames() {
        let auto_data: &[f32] = &[7.0];
        let mut slices = EMPTY_PARAM_SLICES;
        slices[0] = Some(auto_data);

        let ctx = ProcessContext {
            param_slices: &slices,
            ..ProcessContext::default()
        };

        assert_eq!(ctx.param(0, 0, 0.0), 7.0);
        assert_eq!(ctx.param(0, 100, 0.0), 7.0);
    }

    #[test]
    fn test_param_out_of_range_index_returns_default() {
        let ctx = ProcessContext::default();
        let val = ctx.param(MAX_NODE_PARAMS as u32 + 1, 0, 99.0);
        assert_eq!(val, 99.0);
    }

    // --- param_slice() ---

    #[test]
    fn test_param_slice_returns_none_when_not_automated() {
        let ctx = ProcessContext::default();
        assert!(ctx.param_slice(0).is_none());
    }

    #[test]
    fn test_param_slice_returns_data_when_automated() {
        let auto_data: &[f32] = &[1.0, 2.0];
        let mut slices = EMPTY_PARAM_SLICES;
        slices[1] = Some(auto_data);

        let ctx = ProcessContext {
            param_slices: &slices,
            ..ProcessContext::default()
        };

        assert!(ctx.param_slice(0).is_none());
        let slice = ctx.param_slice(1);
        assert!(slice.is_some());
        assert_eq!(slice.unwrap(), &[1.0, 2.0]);
    }

    // --- sum_param_into() ---

    #[test]
    fn test_sum_param_into_adds_to_output() {
        let auto_data: &[f32] = &[1.0, 2.0, 3.0];
        let mut slices = EMPTY_PARAM_SLICES;
        slices[0] = Some(auto_data);

        let ctx = ProcessContext {
            param_slices: &slices,
            ..ProcessContext::default()
        };

        let mut output = [10.0f32; 3];
        ctx.sum_param_into(0, &mut output);
        assert_eq!(output, [11.0, 12.0, 13.0]);
    }

    #[test]
    fn test_sum_param_into_noop_when_not_automated() {
        let ctx = ProcessContext::default();
        let mut output = [5.0f32; 4];
        ctx.sum_param_into(0, &mut output);
        assert_eq!(output, [5.0; 4]); // Unchanged
    }

    // --- budget_exceeded ---

    #[test]
    fn test_budget_exceeded_false_when_no_budget() {
        let ctx = ProcessContext::default();
        assert!(!ctx.budget_exceeded());
    }

    #[test]
    fn test_budget_exceeded_true_when_auto_bypass_active() {
        let ctx = ProcessContext {
            auto_bypass_active: true,
            ..ProcessContext::default()
        };
        assert!(ctx.budget_exceeded());
    }

    #[test]
    fn test_budget_exceeded_with_headroom_true_when_auto_bypass() {
        let ctx = ProcessContext {
            auto_bypass_active: true,
            ..ProcessContext::default()
        };
        assert!(ctx.budget_exceeded_with_headroom(0.5));
    }

    // --- Compat API: get_parameter_index ---

    #[test]
    fn test_get_parameter_index_empty_registry() {
        let ctx = ProcessContext::default();
        let id = ParameterId::Standard(crate::data_model::StandardParameter::Cutoff);
        assert!(ctx.get_parameter_index(&id).is_none());
    }

    #[test]
    fn test_get_parameter_index_found() {
        let reg = [ParameterId::Standard(
            crate::data_model::StandardParameter::Cutoff,
        )];
        let ctx = ProcessContext {
            parameter_registry: &reg,
            ..ProcessContext::default()
        };

        let id = ParameterId::Standard(crate::data_model::StandardParameter::Cutoff);
        assert_eq!(ctx.get_parameter_index(&id), Some(0));
    }

    // --- Compat API: get_parameter_by_idx / evaluate_param_by_idx ---

    #[test]
    fn test_get_parameter_by_idx_returns_none_when_not_present() {
        let ctx = ProcessContext::default();
        assert!(ctx.get_parameter_by_idx(0, 0).is_none());
    }

    #[test]
    fn test_get_parameter_by_idx_returns_value() {
        let buf: &[f32] = &[10.0, 20.0, 30.0];
        let params: [(usize, &[f32]); 1] = [(0, buf)];
        let ctx = ProcessContext {
            parameters: &params,
            ..ProcessContext::default()
        };

        assert_eq!(ctx.get_parameter_by_idx(0, 0), Some(10.0));
        assert_eq!(ctx.get_parameter_by_idx(0, 1), Some(20.0));
        assert_eq!(ctx.get_parameter_by_idx(0, 2), Some(30.0));
    }

    #[test]
    fn test_evaluate_param_by_idx_uses_default_when_missing() {
        let ctx = ProcessContext::default();
        assert_eq!(ctx.evaluate_param_by_idx(99, 0, 42.0), 42.0);
    }

    #[test]
    fn test_get_parameter_slice_by_idx_not_found() {
        let ctx = ProcessContext::default();
        assert!(ctx.get_parameter_slice_by_idx(0).is_none());
    }

    #[test]
    fn test_get_parameter_slice_by_idx_found() {
        let buf: &[f32] = &[5.0, 6.0];
        let params: [(usize, &[f32]); 1] = [(3, buf)];
        let ctx = ProcessContext {
            parameters: &params,
            ..ProcessContext::default()
        };

        assert!(ctx.get_parameter_slice_by_idx(0).is_none());
        let slice = ctx.get_parameter_slice_by_idx(3);
        assert!(slice.is_some());
        assert_eq!(slice.unwrap(), &[5.0, 6.0]);
    }

    // --- sum_parameter_slices ---

    #[test]
    fn test_sum_parameter_slices_adds_matching_params() {
        let buf1: &[f32] = &[1.0, 2.0];
        let buf2: &[f32] = &[10.0, 20.0];
        let params: [(usize, &[f32]); 2] = [(0, buf1), (0, buf2)];
        let ctx = ProcessContext {
            parameters: &params,
            ..ProcessContext::default()
        };

        let mut output = [0.0f32; 2];
        ctx.sum_parameter_slices(0, &mut output);
        assert_eq!(output, [11.0, 22.0]);
    }

    // --- VisualizerConfig ---

    #[test]
    fn test_visualizer_config_defaults() {
        let cfg = VisualizerConfig::default();
        assert!(cfg.enabled);
        assert_eq!(cfg.downsample_factor, 1);
    }

    // --- ProcessingPrecision ---

    #[test]
    fn test_processing_precision_default_is_f32() {
        assert_eq!(ProcessingPrecision::default(), ProcessingPrecision::F32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_context() {
        let ctx = ProcessContext::default();
        assert_eq!(ctx.channels, 2);
        assert_eq!(ctx.delta_time, 0.0);
        assert!(!ctx.auto_bypass_active);
        assert!(ctx.realtime_safety_checks);
        assert_eq!(ctx.parameters.len(), 0);
        assert_eq!(ctx.parameter_registry.len(), 0);
    }

    #[test]
    fn test_new_context() {
        let ctx = ProcessContext::new(48000.0, 2, 1000);
        assert_eq!(ctx.sample_rate, 48000.0);
        assert_eq!(ctx.channels, 2);
        assert_eq!(ctx.budget_micros, 1000);
        let expected_dt = 1.0 / 48000.0;
        assert!((ctx.delta_time - expected_dt).abs() < 1e-10);
    }

    // ── O(1) param API ──

    #[test]
    fn test_param_returns_default_when_not_automated() {
        let ctx = ProcessContext::default();
        assert_eq!(ctx.param(0, 0, 42.0), 42.0);
        assert_eq!(ctx.param(5, 10, -1.0), -1.0);
    }

    #[test]
    fn test_param_returns_automated_value() {
        let data = [0.5f32, 0.6, 0.7, 0.8];
        let mut slices: [Option<&[f32]>; MAX_NODE_PARAMS] = [None; MAX_NODE_PARAMS];
        slices[2] = Some(&data);
        let ctx = ProcessContext {
            param_slices: &slices,
            ..ProcessContext::default()
        };
        assert_eq!(ctx.param(2, 0, 0.0), 0.5);
        assert_eq!(ctx.param(2, 1, 0.0), 0.6);
        assert_eq!(ctx.param(2, 3, 0.0), 0.8);
    }

    #[test]
    fn test_param_single_value_broadcast() {
        let data = [0.42f32];
        let mut slices: [Option<&[f32]>; MAX_NODE_PARAMS] = [None; MAX_NODE_PARAMS];
        slices[0] = Some(&data);
        let ctx = ProcessContext {
            param_slices: &slices,
            ..ProcessContext::default()
        };
        // Single-element slice should broadcast to any frame
        assert_eq!(ctx.param(0, 0, 0.0), 0.42);
        assert_eq!(ctx.param(0, 999, 0.0), 0.42);
    }

    #[test]
    fn test_param_out_of_range_returns_default() {
        let ctx = ProcessContext::default();
        // Index beyond MAX_NODE_PARAMS
        assert_eq!(ctx.param(MAX_NODE_PARAMS as u32 + 1, 0, 99.0), 99.0);
    }

    #[test]
    fn test_param_slice_none_when_not_set() {
        let ctx = ProcessContext::default();
        assert!(ctx.param_slice(0).is_none());
    }

    #[test]
    fn test_param_slice_returns_data() {
        let data = [1.0f32, 2.0, 3.0];
        let mut slices: [Option<&[f32]>; MAX_NODE_PARAMS] = [None; MAX_NODE_PARAMS];
        slices[1] = Some(&data);
        let ctx = ProcessContext {
            param_slices: &slices,
            ..ProcessContext::default()
        };
        let slice = ctx.param_slice(1).unwrap();
        assert_eq!(slice, &[1.0, 2.0, 3.0]);
    }

    #[test]
    fn test_sum_param_into() {
        let data = [1.0f32, 2.0, 3.0];
        let mut slices: [Option<&[f32]>; MAX_NODE_PARAMS] = [None; MAX_NODE_PARAMS];
        slices[0] = Some(&data);
        let ctx = ProcessContext {
            param_slices: &slices,
            ..ProcessContext::default()
        };
        let mut output = [10.0f32, 20.0, 30.0];
        ctx.sum_param_into(0, &mut output);
        assert_eq!(output, [11.0, 22.0, 33.0]);
    }

    // ── Compat API ──

    #[test]
    fn test_get_parameter_index() {
        let ids = [
            crate::data_model::ParameterId::Custom(alloc::string::String::from("volume").into()),
            crate::data_model::ParameterId::Custom(alloc::string::String::from("pan").into()),
        ];
        let ctx = ProcessContext {
            parameter_registry: &ids,
            ..ProcessContext::default()
        };
        assert_eq!(ctx.get_parameter_index(&ids[0]), Some(0));
        assert_eq!(ctx.get_parameter_index(&ids[1]), Some(1));
        let unknown =
            crate::data_model::ParameterId::Custom(alloc::string::String::from("nope").into());
        assert_eq!(ctx.get_parameter_index(&unknown), None);
    }

    #[test]
    fn test_get_parameter_by_idx() {
        let data = [0.5f32, 0.6, 0.7];
        let params: [(usize, &[f32]); 1] = [(42, &data)];
        let ctx = ProcessContext {
            parameters: &params,
            ..ProcessContext::default()
        };
        assert_eq!(ctx.get_parameter_by_idx(42, 0), Some(0.5));
        assert_eq!(ctx.get_parameter_by_idx(42, 2), Some(0.7));
        assert_eq!(ctx.get_parameter_by_idx(99, 0), None);
    }

    #[test]
    fn test_evaluate_param_by_idx_default() {
        let ctx = ProcessContext::default();
        assert_eq!(ctx.evaluate_param_by_idx(0, 0, 999.0), 999.0);
    }

    // ── Budget ──

    #[test]
    fn test_budget_exceeded_auto_bypass() {
        let ctx = ProcessContext {
            auto_bypass_active: true,
            ..ProcessContext::default()
        };
        assert!(ctx.budget_exceeded());
    }

    #[test]
    fn test_budget_not_exceeded_default() {
        let ctx = ProcessContext::default();
        assert!(!ctx.budget_exceeded());
    }

    // ── VisualizerConfig ──

    #[test]
    fn test_visualizer_config_default() {
        let cfg = VisualizerConfig::default();
        assert!(cfg.enabled);
        assert_eq!(cfg.downsample_factor, 1);
    }

    // ── ProcessingPrecision ──

    #[test]
    fn test_processing_precision_default() {
        let p = ProcessingPrecision::default();
        assert_eq!(p, ProcessingPrecision::F32);
    }
}
