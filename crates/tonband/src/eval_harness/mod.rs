//! Systematic DSP Module & Polyphonic Instrument Evaluation Harness.
//!
//! Provides deterministic signal generators, spectral/temporal/stereo analyzers,
//! automated module sweepers across [`crate::modules::ModuleRegistry`], specialized
//! topology evaluators (`ZdfFilterNode`, `CompressorNode`, `ReverbNode`, `WarpNode`),
//! and polyphonic instrument evaluators (`PolySynthNode`, `SynthNode`, `FmSynthNode`,
//! `WavetableNode`, `SamplerNode`, etc.).

use alloc::{string::String, vec::Vec};

pub mod instrument_evaluators;
pub mod module_evaluators;
pub mod signal_probes;

pub use instrument_evaluators::{
    PolySynthArticulationReport, evaluate_instrument_node, evaluate_polysynth_articulation_matrix,
};
pub use module_evaluators::{
    DynamicsEvalMetrics, FilterEvalMetrics, ReverbEvalMetrics, WarpEvalMetrics,
    evaluate_all_registered_modules, evaluate_compressor_response, evaluate_filter_topology,
    evaluate_module_by_name, evaluate_module_node, evaluate_reverb_response, evaluate_warp_mode,
};
pub use signal_probes::{
    analyze_buffer, analyze_interleaved_slice, generate_bandlimited_saw, generate_impulse,
    generate_log_sine_sweep, generate_sine, goertzel_mag_db, measure_max_discontinuity,
    measure_stereo_correlation, spectral_centroid_hz,
};

/// Objective acoustic and numerical metrics computed over an audio buffer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SignalMetrics {
    /// Root-mean-square level in dBFS (`-160.0` floor).
    pub rms_db: f32,
    /// Sample peak level in dBFS (`-160.0` floor).
    pub peak_db: f32,
    /// Crest factor (`peak_db - rms_db`) in dB.
    pub crest_factor_db: f32,
    /// Mean DC offset across all samples.
    pub dc_offset: f32,
    /// Maximum sample-to-sample first derivative (`|x[n] - x[n-1]|`).
    pub max_discontinuity: f32,
    /// Spectral centroid in Hz estimated via zero-crossing / first-difference energy ratio,
    /// or DFT bin weighting.
    pub spectral_centroid_hz: f32,
    /// Pearson correlation coefficient between Left and Right channels (`[-1.0, 1.0]`).
    pub stereo_correlation: f32,
    /// Whether every sample in the buffer is finite (`!is_nan() && !is_infinite()`).
    pub is_finite: bool,
    /// Count of NaN or Infinite samples encountered.
    pub nan_or_inf_count: usize,
}

impl Default for SignalMetrics {
    fn default() -> Self {
        Self {
            rms_db: -160.0,
            peak_db: -160.0,
            crest_factor_db: 0.0,
            dc_offset: 0.0,
            max_discontinuity: 0.0,
            spectral_centroid_hz: 0.0,
            stereo_correlation: 1.0,
            is_finite: true,
            nan_or_inf_count: 0,
        }
    }
}

/// Comprehensive evaluation report for a single DSP [`crate::graph::GraphNode`] module.
#[derive(Debug, Clone)]
pub struct ModuleEvalReport {
    /// Canonical module name.
    pub module_name: String,
    /// Module category (e.g. `"filter"`, `"dynamics"`, `"synth"`).
    pub category: String,
    /// Metrics measured when excited by a unit impulse + 440 Hz test signal.
    pub excitation_metrics: SignalMetrics,
    /// Metrics measured during continuous parameter automation sweeps across all control ports.
    pub param_sweep_metrics: SignalMetrics,
    /// RMS level (in dBFS) after `reset()` followed by 4 blocks of silence input.
    pub silence_after_reset_rms_db: f32,
    /// Reported Plugin Delay Compensation (PDC) latency in samples.
    pub latency_samples: u32,
    /// Number of modulatable parameters swept without NaN/Inf or clicks.
    pub swept_parameter_count: usize,
    /// True if all numerical, DC, peak headroom, and reset hygiene invariants passed.
    pub passed_all_invariants: bool,
    /// Detailed descriptions of any invariant violations.
    pub failures: Vec<String>,
}

/// Comprehensive evaluation report for a MIDI-driven instrument [`crate::graph::GraphNode`].
#[derive(Debug, Clone)]
pub struct InstrumentEvalReport {
    /// Canonical instrument name.
    pub instrument_name: String,
    /// RMS level (dBFS) for a soft note (`velocity = 0.20`).
    pub low_vel_rms_db: f32,
    /// RMS level (dBFS) for a hard note (`velocity = 0.98`).
    pub high_vel_rms_db: f32,
    /// Dynamic range (`high_vel_rms_db - low_vel_rms_db`) in dB.
    pub velocity_dynamic_range_db: f32,
    /// Spectral centroid (Hz) for a soft note (`velocity = 0.20`).
    pub low_vel_centroid_hz: f32,
    /// Spectral centroid (Hz) for a hard note (`velocity = 0.98`).
    pub high_vel_centroid_hz: f32,
    /// RMS level (dBFS) when playing a 4-note chord (`[60, 64, 67, 71]`).
    pub chord_polyphony_rms_db: f32,
    /// Peak level (dBFS) during 4-note polyphonic chord playback.
    pub chord_polyphony_peak_db: f32,
    /// Spectral centroid delta (Hz) induced by MPE per-note CC74 slide + pressure.
    pub mpe_slide_centroid_delta_hz: f32,
    /// RMS level (dBFS) in the release tail after `NoteOff`.
    pub release_tail_rms_db: f32,
    /// True if all finite, dynamic, polyphonic headroom, and release decay invariants passed.
    pub passed_all_invariants: bool,
    /// Detailed descriptions of any invariant violations.
    pub failures: Vec<String>,
}
