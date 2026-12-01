//! Sampler audio node implementation.
//!
//! The core `SamplerNode` processes MIDI input to trigger sample
//! playback with polyphonic voice management and disk streaming.

use alloc::{boxed::Box, collections::VecDeque, sync::Arc, vec::Vec};

use audio_engine_macros::audio_node;

pub mod clip_engine;
mod controls;
pub mod handlers;
pub mod process;
pub mod voice;

/// Re-export `VOICE_QUEUE_CAPACITY` from constants.
pub use crate::modules::sampler::constants::VOICE_QUEUE_CAPACITY;
pub use crate::modules::sampler::state::{SamplerState, SamplerVoice};
use crate::{
    dsp::ParameterSmoother,
    fast_math::FastMathExt,
    graph::{GraphMessage, LoopMode, ProcessContext},
    modules::sampler::{
        backend::DiskStreamerBackend,
        types::{SampleData, SampleZone, StorageWrapper},
    },
};

/// The number of MIDI notes.
pub const NUM_MIDI_NOTES: usize = 128;
/// Default polyphony when constructing `SamplerNode::default()`.
const DEFAULT_SAMPLER_VOICES: usize = 16;
/// Sub-block chunk size for per-sample filter/envelope modulation.
const CHUNK_SCRATCH_LEN: usize = 128;
/// Per-sample smoothing time constant (seconds) for output volume and pan controls.
pub(crate) const OUTPUT_PARAM_SMOOTH_TIME_S: f32 = 0.005;
/// Initial deterministic PRNG seed for random round-robin voice selection.
pub(crate) const INITIAL_VOICE_RNG_STATE: u32 = 0xA3C5_9AC3;
/// Number of independent round-robin articulation groups.
pub(crate) const NUM_RR_GROUPS: usize = 8;

/// Heap-allocated per-block scratch buffers keeping `size_of::<SamplerNode>() <= 1,024` bytes.
#[derive(Debug)]
pub struct SamplerScratchBuffers {
    pub env_vals: Vec<f32>,
    pub vocoder_in: Vec<f32>,
    pub vocoder_out: Vec<f32>,
    pub p_offs: Vec<f32>,
    pub c_vals: Vec<f32>,
    pub r_vals: Vec<f32>,
    pub ks: Vec<f32>,
    pub gs: Vec<f32>,
    pub a1s: Vec<f32>,
    pub a2s: Vec<f32>,
    pub a3s: Vec<f32>,
    pub ladder_factors: Vec<f32>,
    pub midi_sort_scratch: Vec<crate::events::TimedMidiEvent>,
    /// Deferred MIP-map retirement buffer preventing RT `Arc<MipMappedSampleBuffer>` deallocation.
    pub retired_mip_maps: Vec<Arc<crate::dsp::sinc_interp::MipMappedSampleBuffer>>,
    pub volume_smoother: ParameterSmoother,
    pub pan_smoother: ParameterSmoother,
    pub smoother_initialized: bool,
    pub params_snapped: bool,
    pub external_midi_triggered: bool,
    pub node_activated: bool,
    pub clip_staging_channel: u8,
    pub pending_clip_envs: [clip_engine::VoiceClipEnvelope; clip_engine::NUM_MIDI_CHANNELS],
    /// Tracks whether an explicit non-full-span sustain loop (`loop_start` / `loop_end`) was configured.
    pub explicit_loop_configured: bool,
    /// Per-MIDI-note flag preserving explicit zone sustain loops when playback trim (`offset`/`end`) changes.
    pub note_has_explicit_loop: [bool; NUM_MIDI_NOTES],
}

impl SamplerScratchBuffers {
    fn new_compact() -> Self {
        let default_alpha = process::compute_smoother_alpha_f32(
            OUTPUT_PARAM_SMOOTH_TIME_S,
            crate::constants::DEFAULT_SAMPLE_RATE,
        );
        Self {
            env_vals: alloc::vec![0.0; CHUNK_SCRATCH_LEN],
            vocoder_in: Vec::new(),
            vocoder_out: Vec::new(),
            p_offs: alloc::vec![0.0; CHUNK_SCRATCH_LEN],
            c_vals: alloc::vec![0.0; CHUNK_SCRATCH_LEN],
            r_vals: alloc::vec![0.0; CHUNK_SCRATCH_LEN],
            ks: alloc::vec![0.0; CHUNK_SCRATCH_LEN],
            gs: alloc::vec![0.0; CHUNK_SCRATCH_LEN],
            a1s: alloc::vec![0.0; CHUNK_SCRATCH_LEN],
            a2s: alloc::vec![0.0; CHUNK_SCRATCH_LEN],
            a3s: alloc::vec![0.0; CHUNK_SCRATCH_LEN],
            ladder_factors: alloc::vec![0.0; CHUNK_SCRATCH_LEN],
            midi_sort_scratch: Vec::with_capacity(
                crate::dsp::sub_block_slicer::MAX_EVENTS_PER_BLOCK,
            ),
            retired_mip_maps: Vec::with_capacity(EMBEDDED_PREALLOC_ZONES),
            volume_smoother: ParameterSmoother::new(1.0, default_alpha),
            pan_smoother: ParameterSmoother::new(0.0, default_alpha),
            smoother_initialized: false,
            params_snapped: false,
            external_midi_triggered: false,
            node_activated: false,
            clip_staging_channel: 0,
            pending_clip_envs: [clip_engine::VoiceClipEnvelope::inactive();
                clip_engine::NUM_MIDI_CHANNELS],
            explicit_loop_configured: false,
            note_has_explicit_loop: [false; NUM_MIDI_NOTES],
        }
    }
}

/// Minimum pre-allocated zone and articulation capacity on bare-metal embedded targets (`16` pads × `2` layers A/B).
pub const EMBEDDED_PREALLOC_ZONES: usize = 32;
/// Pre-allocated SPSC garbage-collection queue capacity on embedded configurations.
pub const EMBEDDED_GARBAGE_QUEUE_CAPACITY: usize = 32;
/// Pre-allocated SPSC garbage-collection queue capacity on host configurations.
pub const HOST_GARBAGE_QUEUE_CAPACITY: usize = 1024;
const EMBEDDED_VOICE_POOL_HEADROOM: usize = 2;
const HOST_VOICE_POOL_HEADROOM: usize = 8;
const VOICE_POOL_HEADROOM: usize = if cfg!(any(
    target_os = "none",
    all(feature = "embedded-dsp", not(test))
)) {
    EMBEDDED_VOICE_POOL_HEADROOM
} else {
    HOST_VOICE_POOL_HEADROOM
};
const EMBEDDED_STATUS_UPDATES_CAPACITY: usize = 16;
const HOST_STATUS_UPDATES_CAPACITY: usize = 64;
const STATUS_UPDATES_CAPACITY: usize = if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
    EMBEDDED_STATUS_UPDATES_CAPACITY
} else {
    HOST_STATUS_UPDATES_CAPACITY
};

/// Controls whether [`SamplerNode`] precomputes octave-decimated RAM MIP-maps when loading samples.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MipMapPolicy {
    /// Build 4-level octave MIP-map pyramids (`1.875x` extra RAM) on sample load (host default).
    BuildPyramid = 0,
    /// Skip MIP-map allocation (`0 B` extra PSRAM, zero RT heap allocation) and resample directly
    /// from source PCM via [`crate::dsp::sinc_interp::sinc_interp_bandlimited_strided`] (embedded default).
    ZeroAllocDirect = 1,
}

impl MipMapPolicy {
    /// Returns the platform-default MIP-map policy (`ZeroAllocDirect` on `target_os = "none"`,
    /// `BuildPyramid` on host targets).
    #[must_use]
    pub const fn platform_default() -> Self {
        if cfg!(target_os = "none") {
            Self::ZeroAllocDirect
        } else {
            Self::BuildPyramid
        }
    }
}

impl Default for MipMapPolicy {
    fn default() -> Self {
        Self::platform_default()
    }
}

/// Controls whether [`LoopMode::Reverse`] loops backward indefinitely or stops cleanly at `l_start`.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReversePlayMode {
    /// Wrap at `l_start` back to `l_end` (classic reverse loop, default).
    #[default]
    Loop = 0,
    /// Play backward once from `eff_end - from_offset` to `eff_start` and stop cleanly.
    OneShot = 1,
}

/// A heavyweight sampler node for advanced loop and instrument manipulation.
#[audio_node]
#[node(
    name = "Sampler",
    doc = "docs/modules/sampler.md",
    leading = "source",
    manual_state,
    source,
    manual_default
)]
#[derive(Debug)]
#[inputs(
    midi(Midi, required, doc = "MIDI Input"),
    pitch(Control, doc = "VPO Pitch Offset"),
    cutoff(Control, doc = "Filter Cutoff (0.0 - 1.0)"),
    res(Control, doc = "Filter Res (0.0 - 1.0)"),
    record_in(Audio, doc = "Audio Input for Recording"),
    volume(
        Audio,
        Control,
        min = 0.0,
        max = 4.0,
        default = 1.0,
        doc = "Volume Envelope"
    ),
    speed(Control, min = 0.1, max = 4.0, default = 1.0, doc = "Playback Speed"),
    pan(
        Audio,
        Control,
        min = -1.0,
        max = 1.0,
        default = 0.0,
        doc = "Stereo Pan"
    )
)]
#[outputs(out(Audio, required, doc = "Audio Output"))]
pub struct SamplerNode {
    /// The `record_in`.
    pub record_in: alloc::vec::Vec<f32>,
    /// The `command_tx`.
    pub command_tx: Option<
        crate::modules::sampler::types::SyncProducer<crate::modules::sampler::StreamCommand>,
    >,
    /// The `voice_rxs`.
    pub voice_rxs: alloc::vec::Vec<Option<crate::modules::sampler::types::SyncConsumer<i16>>>,
    /// The `record_tx`.
    pub record_tx: Option<crate::modules::sampler::types::SyncProducer<i16>>,
    /// The `recording_active`.
    pub recording_active: bool,
    /// The `tuning_table`.
    pub tuning_table: Option<Arc<crate::tuning::Tuning>>,
    /// The `garbage_tx`.
    pub garbage_tx: Option<crate::modules::sampler::types::SyncProducer<SampleData>>,
    /// The `garbage_rx`.
    pub garbage_rx: Option<crate::modules::sampler::types::SyncConsumer<SampleData>>,

    /// Collection of multisample zones.
    pub zones: Vec<SampleZone>,
    /// Voice pool.
    pub voices: Vec<SamplerVoice>,
    /// Shadow crossfade release pool for stolen voices (prevents click on voice stealing).
    pub stolen_fadeout_voices: Box<[Option<SamplerVoice>; 4]>,
    /// Sample counter for voice stealing.
    pub current_time: i64,
    /// Maximum polyphony.
    pub max_voices: usize,
    /// Cached engine sample rate.
    pub engine_sample_rate: f32,
    /// The `use_thread` flag.
    pub use_thread: bool,
    /// The `backend`.
    pub backend: Option<Box<DiskStreamerBackend>>,

    /// Modulation state.
    pub state: Box<SamplerState>,
    /// The `pitch_smoother`.
    pub pitch_smoother: ParameterSmoother,
    /// The `cutoff_smoother`.
    pub cutoff_smoother: ParameterSmoother,
    /// The `res_smoother`.
    pub res_smoother: ParameterSmoother,
    /// The `storage`.
    pub storage: StorageWrapper,
    /// The `last_triggered_voice_idx`.
    pub last_triggered_voice_idx: Option<usize>,
    /// The `layer_mix`.
    pub layer_mix: Box<[f32; NUM_MIDI_NOTES]>,
    /// The `layer_b_pitch`.
    pub layer_b_pitch: Box<[f32; NUM_MIDI_NOTES]>,
    /// The `layer_b_start`.
    pub layer_b_start: Box<[f32; NUM_MIDI_NOTES]>,
    /// The `layer_b_cutoff`.
    pub layer_b_cutoff: Box<[f32; NUM_MIDI_NOTES]>,
    /// The `layer_b_resonance`.
    pub layer_b_resonance: Box<[f32; NUM_MIDI_NOTES]>,
    /// Custom attack for next triggered note.
    pub next_attack: Option<f32>,
    /// Custom release for next triggered note.
    pub next_release: Option<f32>,
    /// Custom offset for next triggered note (normalized 0.0 - 1.0).
    pub next_offset: Option<f32>,
    /// MIDI CC 71 resonance override preserved across blocks until `resonance` parameter changes.
    pub midi_res_override: Option<f32>,
    /// Last observed `self.resonance` parameter value for override invalidation.
    pub last_res_param: f32,
    /// MIDI CC 74 cutoff override (normalized `0.0..=1.0`) preserved across blocks until `cutoff` parameter changes.
    pub midi_cutoff_override: Option<f32>,
    /// Last observed `self.cutoff` parameter value for override invalidation.
    pub last_cutoff_param: f32,
    /// MIDI CC 65 portamento switch (`Some(true)` = enabled, `Some(false)` = disabled).
    pub portamento_switch: Option<bool>,
    /// MIDI CC 5 portamento glide time in seconds (`0.0..=5.0`).
    pub portamento_time: f32,
    /// Last triggered MIDI note for portamento pitch slide.
    pub last_triggered_note: Option<u8>,
    /// The `status_updates`.
    pub status_updates: VecDeque<crate::status::StatusUpdate>,
    /// Last reported disk-stream stall state (edge-detects `StreamStall`).
    pub stream_stalled: bool,
    /// The `pitch_idx`.
    pub pitch_idx: Option<usize>,
    /// The `cutoff_idx`.
    pub cutoff_idx: Option<usize>,
    pub res_idx: Option<usize>,
    pub params_resolved: bool,
    pub scratch: Box<SamplerScratchBuffers>,
    pub linear_interpolation: bool,
    /// Optional per-zone articulation metadata (round-robin, velocity crossfade, MIP-map).
    pub zone_articulations: Vec<crate::modules::sampler::types::SampleZoneArticulation>,
    /// Policy controlling whether octave MIP-map pyramids are allocated on sample load.
    pub mip_map_policy: MipMapPolicy,
    /// Controls whether [`LoopMode::Reverse`] wraps or plays backward once.
    pub reverse_play_mode: ReversePlayMode,
    /// Round-robin selection mode across RR groups.
    pub round_robin_mode: crate::modules::drum_machine::sample_articulation::RoundRobinMode,
    /// Round-robin cycle counter per RR group (groups 0..8).
    pub rr_counter: [u8; 8],
    /// Last selected round-robin index per RR group (groups 0..8).
    pub last_rr_idx: [u8; 8],
    /// Deterministic PRNG state for random round-robin selection.
    pub voice_rng_state: u32,
    /// Multi-target velocity expression matrix.
    pub velocity_matrix: crate::dsp::velocity_matrix::VelocityMatrix,

    // Flattened parameters
    #[parameter(label = "Attack", min = 0.0, max = 5.0, default = 0.005)]
    pub attack: f32,
    #[parameter(label = "Decay", min = 0.0, max = 5.0, default = 0.1)]
    pub decay: f32,
    #[parameter(label = "Sustain", min = 0.0, max = 1.0, default = 1.0)]
    pub sustain: f32,
    #[parameter(label = "Release", min = 0.0, max = 10.0, default = 0.5)]
    pub release: f32,
    #[parameter(label = "Filter Attack", min = 0.001, max = 5.0, default = 0.005)]
    pub filter_attack: f32,
    #[parameter(label = "Filter Decay", min = 0.001, max = 5.0, default = 0.2)]
    pub filter_decay: f32,
    #[parameter(label = "Filter Sustain", min = 0.0, max = 1.0, default = 0.0)]
    pub filter_sustain: f32,
    #[parameter(label = "Filter Release", min = 0.001, max = 10.0, default = 0.25)]
    pub filter_release: f32,
    #[parameter(label = "Filter Env Amount", min = -60.0, max = 60.0, default = 0.0)]
    pub filter_env_amount: f32,
    #[parameter(label = "Filter Keytrack", min = 0.0, max = 1.0, default = 0.0)]
    pub filter_keytrack: f32,
    #[parameter(label = "Cutoff", min = 0.0, max = 1.0, default = 1.0)]
    pub cutoff: f32,
    #[parameter(label = "Resonance", min = 0.0, max = 1.0, default = 0.0)]
    pub resonance: f32,
    #[parameter(label = "Filter Type", min = 0.0, max = 5.0, default = 0.0)]
    pub filter_type: f32,
    #[parameter(label = "Drive", min = 0.0, max = 5.0, default = 0.0)]
    pub drive: f32,
    #[parameter(label = "Pitch Offset", min = -24.0, max = 24.0, default = 0.0)]
    pub pitch_offset: f32,
    #[parameter(label = "Pitch Cents", min = -50.0, max = 50.0, default = 0.0)]
    pub pitch_cents: f32,
    #[parameter(label = "Time Stretch", min = 0.0, max = 1.0, default = 0.0)]
    pub time_stretch: f32,
    #[parameter(label = "BPM Sync", min = 0.0, max = 1.0, default = 0.0)]
    pub bpm_sync: f32,
    #[parameter(label = "Speed", min = 0.1, max = 4.0, default = 1.0)]
    pub speed: f32,
    #[parameter(label = "Grain Size", min = 0.0, max = 1.0, default = 0.0)]
    pub grain_size: f32,
    #[parameter(label = "Volume", min = 0.0, max = 4.0, default = 1.0)]
    pub volume: f32,
    #[parameter(label = "Sample Start", min = 0.0, max = 1.0, default = 0.0)]
    pub sample_start: f32,
    #[parameter(label = "Sample End", min = 0.0, max = 1.0, default = 1.0)]
    pub sample_end: f32,
    #[parameter(label = "Loop Start", min = 0.0, max = 1.0, default = 0.0)]
    pub loop_start: f32,
    #[parameter(label = "Loop End", min = 0.0, max = 1.0, default = 1.0)]
    pub loop_end: f32,
    #[parameter(label = "Warp Speed", min = 0.1, max = 4.0, default = 1.0)]
    pub warp_speed: f32,
    #[parameter(label = "Vel Curve", min = -1.0, max = 1.0, default = 0.0)]
    pub vel_curve: f32,
    #[parameter(label = "Vel To Amp", min = 0.0, max = 1.0, default = 1.0)]
    pub vel_to_amp: f32,
    #[parameter(label = "Vel To Cutoff", min = -60.0, max = 60.0, default = 12.0)]
    pub vel_to_cutoff: f32,
    #[parameter(label = "Vel To Cutoff St", min = -60.0, max = 60.0, default = 12.0)]
    pub vel_to_cutoff_st: f32,
    #[parameter(label = "Vel To Filter Env", min = -1.0, max = 1.0, default = 0.5)]
    pub vel_to_filter_env: f32,
    #[parameter(label = "Vel To Attack", min = -1.0, max = 1.0, default = -0.3)]
    pub vel_to_attack: f32,
    #[parameter(label = "Vel To Sample Offset", min = 0.0, max = 0.5, default = 0.0)]
    pub vel_to_sample_offset: f32,
    #[parameter(label = "Release Vel To Release", min = -1.0, max = 1.0, default = -0.25)]
    pub release_vel_to_release: f32,
    #[parameter(label = "Round Robin Mode", min = 0.0, max = 2.0, default = 0.0)]
    pub rr_mode: f32,
    #[parameter(label = "Pan", min = -1.0, max = 1.0, default = 0.0)]
    pub pan: f32,
}

impl Default for SamplerNode {
    fn default() -> Self {
        Self::new(DEFAULT_SAMPLER_VOICES)
    }
}

impl SamplerNode {
    /// Minimum pre-allocated zone capacity on embedded targets (`16` pads × `2` layers).
    pub const EMBEDDED_PREALLOC_ZONES: usize = EMBEDDED_PREALLOC_ZONES;

    /// Default initial zone and articulation capacity for the current compilation target.
    #[must_use]
    pub const fn default_zone_capacity() -> usize {
        if cfg!(target_os = "none") || cfg!(not(feature = "std")) {
            EMBEDDED_PREALLOC_ZONES
        } else {
            NUM_MIDI_NOTES
        }
    }

    #[must_use]
    pub fn new(max_voices: usize) -> Self {
        let garbage_cap = if cfg!(target_os = "none") || cfg!(not(feature = "std")) {
            EMBEDDED_GARBAGE_QUEUE_CAPACITY
        } else {
            HOST_GARBAGE_QUEUE_CAPACITY
        };
        Self::with_capacities_and_policy(
            max_voices,
            VOICE_POOL_HEADROOM,
            Self::default_zone_capacity(),
            garbage_cap,
            STATUS_UPDATES_CAPACITY,
            MipMapPolicy::platform_default(),
        )
    }

    /// Constructs a [`SamplerNode`] configured with embedded zero-allocation / zero-MIP-map budgets
    /// (`EMBEDDED_PREALLOC_ZONES` pre-reserved zones/articulations and [`MipMapPolicy::ZeroAllocDirect`]).
    #[must_use]
    pub fn new_embedded(max_voices: usize) -> Self {
        Self::with_capacities_and_policy(
            max_voices,
            EMBEDDED_VOICE_POOL_HEADROOM,
            EMBEDDED_PREALLOC_ZONES,
            EMBEDDED_GARBAGE_QUEUE_CAPACITY,
            EMBEDDED_STATUS_UPDATES_CAPACITY,
            MipMapPolicy::ZeroAllocDirect,
        )
    }

    fn with_capacities_and_policy(
        max_voices: usize,
        voice_pool_headroom: usize,
        zone_capacity: usize,
        garbage_capacity: usize,
        status_updates_capacity: usize,
        mip_map_policy: MipMapPolicy,
    ) -> Self {
        let pool_size = max_voices + voice_pool_headroom;
        let mut voices = Vec::with_capacity(pool_size);
        for _ in 0..pool_size {
            voices.push(SamplerVoice::new_ram_slot());
        }
        let (tx, rx) = rtrb::RingBuffer::new(garbage_capacity);
        let (garbage_tx, garbage_rx) = (
            Some(crate::modules::sampler::types::SyncProducer(tx)),
            Some(crate::modules::sampler::types::SyncConsumer(rx)),
        );
        let mut state = Box::new(SamplerState::default());
        state
            .slices
            .reserve_exact(crate::commands::MAX_ZERO_ALLOC_SLICE_REGIONS);
        state
            .slice_gains
            .reserve_exact(crate::commands::MAX_ZERO_ALLOC_SLICE_REGIONS);
        Self {
            zones: Vec::with_capacity(zone_capacity),
            voices,
            stolen_fadeout_voices: Box::new(core::array::from_fn(|_| {
                Some(SamplerVoice::new_fadeout_slot())
            })),
            current_time: 0,
            max_voices,
            engine_sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            state,
            pitch_smoother: ParameterSmoother::new(0.0, 0.005),
            cutoff_smoother: ParameterSmoother::new(1.0, 0.005),
            res_smoother: ParameterSmoother::new(0.0, 0.005),
            garbage_tx,
            garbage_rx,
            record_in: alloc::vec::Vec::new(),
            command_tx: None,
            voice_rxs: alloc::vec::Vec::new(),
            record_tx: None,
            recording_active: false,
            storage: StorageWrapper(None),
            last_triggered_voice_idx: None,
            next_attack: None,
            next_release: None,
            next_offset: None,
            midi_res_override: None,
            last_res_param: 0.0,
            midi_cutoff_override: None,
            last_cutoff_param: 1.0,
            portamento_switch: None,
            portamento_time: 0.0,
            last_triggered_note: None,
            status_updates: VecDeque::with_capacity(status_updates_capacity),
            stream_stalled: false,
            pitch_idx: None,
            cutoff_idx: None,
            res_idx: None,
            params_resolved: false,
            tuning_table: None,
            layer_mix: Box::new([0.0; NUM_MIDI_NOTES]),
            layer_b_pitch: Box::new([0.0; NUM_MIDI_NOTES]),
            layer_b_start: Box::new([0.0; NUM_MIDI_NOTES]),
            layer_b_cutoff: Box::new([1.0; NUM_MIDI_NOTES]),
            layer_b_resonance: Box::new([0.0; NUM_MIDI_NOTES]),
            #[cfg(feature = "std")]
            use_thread: true,
            #[cfg(not(feature = "std"))]
            use_thread: false,
            backend: None,
            scratch: Box::new(SamplerScratchBuffers::new_compact()),
            linear_interpolation: false,
            zone_articulations: Vec::with_capacity(zone_capacity),
            mip_map_policy,
            reverse_play_mode: ReversePlayMode::Loop,
            round_robin_mode:
                crate::modules::drum_machine::sample_articulation::RoundRobinMode::Cycle,
            rr_counter: [0; NUM_RR_GROUPS],
            last_rr_idx: [u8::MAX; NUM_RR_GROUPS],
            voice_rng_state: INITIAL_VOICE_RNG_STATE,
            velocity_matrix: crate::dsp::velocity_matrix::VelocityMatrix {
                vel_curve: 0.0,
                vel_to_amp: 1.0,
                vel_to_cutoff_st: 12.0,
                vel_to_filter_env: 0.5,
                vel_to_attack: -0.3,
                vel_to_sample_offset: 0.0,
                release_vel_to_release: -0.25,
            },
            attack: 0.005,
            decay: 0.1,
            sustain: 1.0,
            release: 0.5,
            filter_attack: 0.005,
            filter_decay: 0.2,
            filter_sustain: 0.0,
            filter_release: 0.25,
            filter_env_amount: 0.0,
            filter_keytrack: 0.0,
            cutoff: 1.0,
            resonance: 0.0,
            filter_type: 0.0,
            drive: 0.0,
            pitch_offset: 0.0,
            pitch_cents: 0.0,
            time_stretch: 0.0,
            grain_size: 0.0,
            bpm_sync: 0.0,
            speed: 1.0,
            volume: 1.0,
            sample_start: 0.0,
            sample_end: 1.0,
            loop_start: 0.0,
            loop_end: 1.0,
            warp_speed: 1.0,
            vel_curve: 0.0,
            vel_to_amp: 1.0,
            vel_to_cutoff: 12.0,
            vel_to_cutoff_st: 12.0,
            vel_to_filter_env: 0.5,
            vel_to_attack: -0.3,
            vel_to_sample_offset: 0.0,
            release_vel_to_release: -0.25,
            rr_mode: 0.0,
            pan: 0.0,
        }
    }

    /// Pre-allocates time-stretch, zone/articulation, and per-block scratch buffers ahead of real-time processing.
    pub fn activate_impl(&mut self, sample_rate: f64, max_frames: usize) {
        self.scratch.node_activated = true;
        let sr_f32 = crate::fast_math::f64_to_f32_soft_free(sample_rate);
        if sr_f32.is_finite() && sr_f32 > 0.0 {
            self.engine_sample_rate = sr_f32;
            process::update_smoother_time_constant_f32(
                &mut self.scratch.volume_smoother,
                OUTPUT_PARAM_SMOOTH_TIME_S,
                sr_f32,
            );
            process::update_smoother_time_constant_f32(
                &mut self.scratch.pan_smoother,
                OUTPUT_PARAM_SMOOTH_TIME_S,
                sr_f32,
            );
        }
        #[cfg(feature = "std")]
        let target_frames = if self.mip_map_policy == MipMapPolicy::ZeroAllocDirect {
            max_frames.max(512)
        } else {
            max_frames.max(8192)
        };
        #[cfg(not(feature = "std"))]
        let target_frames = max_frames.max(512);

        if self.scratch.env_vals.len() < target_frames {
            self.scratch.env_vals.resize(target_frames, 0.0);
        }
        if self.mip_map_policy != MipMapPolicy::ZeroAllocDirect {
            let min_vocoder_in = (max_frames.max(CHUNK_SCRATCH_LEN) * 32).max(target_frames * 4);
            if self.scratch.vocoder_in.len() < min_vocoder_in {
                self.scratch.vocoder_in.resize(min_vocoder_in, 0.0);
            }
            if self.scratch.vocoder_out.len() < target_frames {
                self.scratch.vocoder_out.resize(target_frames, 0.0);
            }
        }
        let min_cap = if self.mip_map_policy == MipMapPolicy::ZeroAllocDirect
            || cfg!(target_os = "none")
            || cfg!(not(feature = "std"))
        {
            EMBEDDED_PREALLOC_ZONES
        } else {
            NUM_MIDI_NOTES
        };
        self.ensure_zone_capacity(min_cap);
        #[cfg(feature = "time-stretch")]
        if self.mip_map_policy != MipMapPolicy::ZeroAllocDirect {
            for v in &mut self.voices {
                v.ensure_time_stretch_buffers();
            }
        }
    }

    pub const fn set_round_robin_mode(
        &mut self,
        mode: crate::modules::drum_machine::sample_articulation::RoundRobinMode,
    ) {
        self.round_robin_mode = mode;
        self.rr_mode = mode as u8 as f32;
    }

    pub const fn set_velocity_matrix(
        &mut self,
        matrix: crate::dsp::velocity_matrix::VelocityMatrix,
    ) {
        self.velocity_matrix = matrix;
        self.vel_curve = matrix.vel_curve;
        self.vel_to_amp = matrix.vel_to_amp;
        self.vel_to_cutoff = matrix.vel_to_cutoff_st;
        self.vel_to_cutoff_st = matrix.vel_to_cutoff_st;
        self.vel_to_filter_env = matrix.vel_to_filter_env;
        self.vel_to_attack = matrix.vel_to_attack;
        self.vel_to_sample_offset = matrix.vel_to_sample_offset;
        self.release_vel_to_release = matrix.release_vel_to_release;
    }
    pub fn get_filter_type(&self) -> crate::dsp::FilterType {
        match self.filter_type.fast_round() as usize {
            1 => crate::dsp::FilterType::Highpass,
            2 => crate::dsp::FilterType::Bandpass,
            3 => crate::dsp::FilterType::Notch,
            4 => crate::dsp::FilterType::Ladder,
            5 => crate::dsp::FilterType::Allpass,
            _ => crate::dsp::FilterType::Lowpass,
        }
    }

    pub fn active_voices_impl(&self) -> u32 {
        self.voices.iter().filter(|v| v.playing && !v.dying).count() as u32
    }

    pub fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        #[cfg(any(feature = "std", test))]
        let can_drain_retired = !crate::safety::is_in_real_time_context();
        #[cfg(not(any(feature = "std", test)))]
        let can_drain_retired = true;
        if can_drain_retired && !self.scratch.retired_mip_maps.is_empty() {
            self.scratch.retired_mip_maps.clear();
        }
        if let Some(rx) = self.garbage_rx.as_mut() {
            while let Ok(item) = rx.0.pop() {
                match item {
                    SampleData::Ram(arc) => {
                        return Some(crate::status::StatusUpdate::GarbageCollection {
                            buffer: arc,
                        });
                    }
                    SampleData::Disk(_) => {}
                }
            }
        }
        if let Some(update) = self.status_updates.pop_front() {
            return Some(update);
        }
        None
    }

    pub fn handle_midi_event_impl(&mut self, event: crate::events::TimedMidiEvent) {
        self.scratch.external_midi_triggered = true;
        self.sync_initial_smoothers_before_midi();
        self.handle_midi_events_block(core::slice::from_ref(&event));
    }

    pub fn handle_message_impl(&mut self, message: GraphMessage) {
        match message {
            GraphMessage::HardStop => self.handle_hard_stop(),
            GraphMessage::KillLowestPriorityVoice => self.handle_kill_lowest_priority_voice(),
            GraphMessage::LoadStreamingSample { note, info } if note < 128 => {
                self.handle_load_streaming_sample(note, info);
            }
            GraphMessage::SetStorage(storage) => self.handle_set_storage(&storage),
            GraphMessage::TriggerPad(pad) => {
                self.scratch.external_midi_triggered = true;
                self.handle_trigger_pad(pad);
            }
            GraphMessage::LoadScl { data } => self.handle_load_scl(&data),
            GraphMessage::LoadKbm { data } => self.handle_load_kbm(&data),
            GraphMessage::LoadSample {
                note,
                data,
                sample_rate,
                channels,
                note_range,
                velocity_range,
                base_bpm,
                layer,
            } => {
                self.handle_load_sample(handlers::LoadSampleParams {
                    note,
                    data,
                    sample_rate,
                    channels,
                    note_range,
                    velocity_range,
                    base_bpm,
                    layer,
                });
            }
            GraphMessage::MidiEvent(events) => self.handle_midi_event_block(events),
            GraphMessage::SingleMidiEvent(event) => self.handle_single_midi_event(event),
            GraphMessage::StartRecording { sample_index } => {
                self.handle_start_recording(sample_index);
            }
            GraphMessage::StopRecording { trim } => self.handle_stop_recording(trim),
            GraphMessage::SetLayerBPitch { note, pitch } => {
                self.handle_set_layer_b_pitch(note, pitch);
            }
            GraphMessage::SetLayerBStart { note, start } => {
                self.handle_set_layer_b_start(note, start);
            }
            GraphMessage::SetLayerBCutoff { note, cutoff } => {
                self.handle_set_layer_b_cutoff(note, cutoff);
            }
            GraphMessage::SetLayerBResonance { note, resonance } => {
                self.handle_set_layer_b_resonance(note, resonance);
            }
            GraphMessage::SetLayerMix { note, mix } => self.handle_set_layer_mix(note, mix),
            GraphMessage::SetSlices { slices } => self.handle_set_slices(slices),
            GraphMessage::SetSliceGains { gains } => self.handle_set_slice_gains(gains),
            GraphMessage::SetLoopMode(mode) => self.handle_set_loop_mode(mode),
            GraphMessage::SetSampleBounds {
                note,
                loop_start,
                loop_end,
            } => self.handle_set_sample_bounds(note, loop_start, loop_end),
            GraphMessage::DropMarker => self.handle_drop_marker(),
            GraphMessage::Normalize { note } => self.handle_normalize(note),
            GraphMessage::RenderVoiceToSample { note } => self.handle_render_voice(note),
            GraphMessage::ClearSlices => self.handle_clear_slices(),
            GraphMessage::ClearSample { note } => self.handle_clear_sample(note),
            #[cfg(feature = "super-nodes")]
            GraphMessage::LoadSampleZones { zones } => self.handle_load_sample_zones(zones),
            #[cfg(feature = "super-nodes")]
            GraphMessage::LoadSampleZonesWithArticulations {
                zones,
                articulations,
            } => self.handle_load_sample_zones_with_articulations(zones, articulations),
            GraphMessage::SetZoneRange { note, note_range } => {
                self.handle_set_zone_range(note, note_range);
            }
            GraphMessage::TriggerNote { note, velocity } => {
                self.scratch.external_midi_triggered = true;
                self.handle_trigger_note(note, velocity);
            }
            GraphMessage::ReleaseNote { note } => self.handle_release_note(note),
            GraphMessage::ToggleReverse(pad) => self.handle_toggle_reverse(pad),
            GraphMessage::SetBypass(_) => {}
            GraphMessage::Custom(payload) => {
                if let Some(state) = payload
                    .as_any()
                    .downcast_ref::<crate::modules::sampler::SamplerState>()
                {
                    self.apply_state(state);
                } else {
                    crate::logging::debug!(
                        "[SamplerNode] Ignoring unknown custom message: {payload:?}"
                    );
                }
            }
            message => {
                crate::logging::error!("[SamplerNode] Ignoring unexpected message: {message:?}");
            }
        }
    }

    pub fn apply_state(&mut self, state: &crate::modules::sampler::SamplerState) {
        for idx in 0..Self::PARAM_COUNT as u32 {
            if let Some(val) = crate::data_model::NodeState::get_parameter_fast(state, idx) {
                self.set_parameter_fast(idx, val);
            }
        }
        self.midi_cutoff_override = None;
        self.last_cutoff_param = self.cutoff;
        self.midi_res_override = None;
        self.last_res_param = self.resonance;
        self.handle_set_loop_mode(state.loop_mode);
        (*self.state).clone_from(state);
    }

    /// Safely retires `SampleData` without deallocating on the real-time thread
    /// and without leaking memory.
    ///
    /// - `SampleData::Disk(_)` is `Copy` metadata with no heap allocation.
    /// - `SampleData::Ram(arc)` with `Arc::strong_count(&arc) > 1` still has another
    ///   live owner (such as `self.zones` or another active voice); dropping `arc`
    ///   in-place only decrements the atomic reference count in O(1) without calling
    ///   `dealloc` or occupying a slot in `garbage_tx`.
    /// - `SampleData::Ram(arc)` with `Arc::strong_count(&arc) == 1` is the final
    ///   reference to an unloaded/replaced sample buffer and is pushed to `garbage_tx`
    ///   for deferred deallocation off the real-time hot path. If `garbage_tx` is full,
    ///   the oldest retired entry is popped from `garbage_rx` so memory is freed rather
    ///   than leaked.
    pub(crate) fn retire_sample_data(
        garbage_tx: &mut Option<crate::modules::sampler::types::SyncProducer<SampleData>>,
        garbage_rx: &mut Option<crate::modules::sampler::types::SyncConsumer<SampleData>>,
        data: SampleData,
    ) {
        match data {
            SampleData::Disk(_) => {}
            SampleData::Ram(arc) => {
                if alloc::sync::Arc::strong_count(&arc) > 1 {
                    drop(arc);
                    return;
                }
                if let Some(tx) = garbage_tx.as_mut()
                    && let Err(rtrb::PushError::Full(rejected)) = tx.0.push(SampleData::Ram(arc))
                {
                    if let Some(rx) = garbage_rx.as_mut() {
                        let _oldest = rx.0.pop();
                    }
                    if let Err(rtrb::PushError::Full(still_full)) = tx.0.push(rejected) {
                        crate::logging::warn!(
                            "SamplerNode: garbage_tx full after eviction, dropping SampleData (size={})",
                            still_full.len()
                        );
                    }
                }
            }
        }
    }

    fn handle_kill_lowest_priority_voice(&mut self) {
        if let Some((i, _)) = self
            .voices
            .iter()
            .enumerate()
            .filter(|(_, v)| v.playing)
            .min_by_key(|(_, v)| {
                let state_score = match v.env.state {
                    crate::dsp::EnvelopeState::Idle => 0,
                    crate::dsp::EnvelopeState::Release => 10,
                    crate::dsp::EnvelopeState::Sustain => 100,
                    crate::dsp::EnvelopeState::Decay => 200,
                    crate::dsp::EnvelopeState::Attack => 1000,
                };
                let level_score = (v.env.current_level * 100.0) as i32;
                let age = (self.current_time - v.start_time) as i32;
                state_score + level_score - age
            })
        {
            self.voices[i].dying = true;
            self.voices[i].env.state = crate::dsp::EnvelopeState::Release;
            self.voices[i].env.release_coef =
                crate::fast_math::fast_exp(-1.0 / (0.005 * self.engine_sample_rate));
        }
    }

    fn handle_load_scl(&mut self, data: &[u8]) {
        crate::modules::tuning_helpers::apply_load_scl(&mut self.tuning_table, data);
    }

    fn handle_load_kbm(&mut self, data: &[u8]) {
        crate::modules::tuning_helpers::apply_load_kbm(&mut self.tuning_table, data);
    }

    fn handle_midi_event_block(&mut self, events: Vec<crate::events::TimedMidiEvent>) {
        use crate::buffer_pool::Poolable;
        self.scratch.external_midi_triggered = true;
        self.sync_initial_smoothers_before_midi();
        self.handle_midi_events_block(&events);
        crate::events::TimedMidiEvent::return_to_global(events);
    }

    fn handle_single_midi_event(&mut self, event: crate::events::TimedMidiEvent) {
        self.scratch.external_midi_triggered = true;
        self.sync_initial_smoothers_before_midi();
        self.handle_midi_events_block(core::slice::from_ref(&event));
    }

    fn handle_start_recording(&mut self, sample_index: usize) {
        self.recording_active = true;
        if let Some(tx) = self.command_tx.as_mut()
            && let Err(e) =
                tx.0.push(crate::modules::sampler::StreamCommand::StartRecording { sample_index })
        {
            crate::logging::warn!("SamplerNode: command_tx full, dropping StartRecording: {e:?}");
        }
    }

    fn handle_stop_recording(&mut self, trim: u32) {
        self.recording_active = false;
        if let Some(tx) = self.command_tx.as_mut()
            && let Err(e) =
                tx.0.push(crate::modules::sampler::StreamCommand::StopRecording {
                    sample_rate: self.engine_sample_rate as u32,
                    trim_frames: trim,
                })
        {
            crate::logging::warn!("SamplerNode: command_tx full, dropping StopRecording: {e:?}");
        }
    }

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    /// Ensures both `zones` and `zone_articulations` have capacity for at least `min_capacity` entries
    /// without reallocating when sufficient capacity is already reserved.
    pub fn ensure_zone_capacity(&mut self, min_capacity: usize) {
        if self.zones.capacity() < min_capacity {
            self.zones
                .reserve(min_capacity.saturating_sub(self.zones.len()));
        }
        if self.zone_articulations.capacity() < min_capacity {
            self.zone_articulations
                .reserve(min_capacity.saturating_sub(self.zone_articulations.len()));
        }
    }

    /// Returns a non-zero tail while any voices are still sounding,
    /// allowing release envelopes to complete naturally.
    pub fn tail_samples_impl(&self) -> u32 {
        let active = self.active_voices_impl();
        if active > 0 {
            // Allow release time plus a safety margin
            let release_samples = (self.release * self.engine_sample_rate) as u32;
            release_samples.max(self.engine_sample_rate as u32) // at least 1 second for safety
        } else {
            0
        }
    }

    /// Resets all internal DSP state (voices, smoothers, round-robin counters, PRNG seed)
    /// without allocating on the real-time thread or changing loaded samples/parameters.
    pub fn reset_impl(&mut self) {
        self.reset_voices_and_articulation_state();
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) -> bool {
        const MIN_POLYPHONY_VOICES: usize = 1;
        const LEGATO_THRESHOLD: f32 = 0.5;
        const MIN_FINITE_VOICES_F32: f32 = 1.0;
        const MAX_MIDI_NOTE_F32: f32 = 127.0;

        if let Some(v) = value.as_control().filter(|v| v.is_finite()) {
            if let Some(idx) = Self::parameter_index(name) {
                if idx == Self::PARAM_IDX_CUTOFF {
                    self.midi_cutoff_override = None;
                    self.last_cutoff_param = v;
                } else if idx == Self::PARAM_IDX_RESONANCE {
                    self.midi_res_override = None;
                    self.last_res_param = v;
                } else if idx == Self::PARAM_IDX_LOOP_START || idx == Self::PARAM_IDX_LOOP_END {
                    self.on_loop_bound_param_updated(idx, v);
                } else if idx == Self::PARAM_IDX_SAMPLE_START || idx == Self::PARAM_IDX_SAMPLE_END {
                    self.on_sample_trim_param_updated(idx, v);
                }
                crate::data_model::NodeState::set_parameter_fast(&mut *self.state, idx, v);
                return true;
            }
            match name {
                "pitch" | "pitch_shift" | "transpose" | "pitch_semitones" => {
                    self.pitch_offset = v;
                    self.state.pitch_offset = v;
                    return true;
                }
                "res" => {
                    self.resonance = v;
                    self.state.resonance = v;
                    self.midi_res_override = None;
                    self.last_res_param = v;
                    return true;
                }
                "round_robin" => {
                    self.rr_mode = v;
                    self.state.rr_mode = v;
                    return true;
                }
                "voices" | "polyphony" | "max_voices" => {
                    if v.is_finite() && !self.voices.is_empty() {
                        let pool_len = self.voices.len();
                        let clamped =
                            crate::fast_math::round_f32(v.max(MIN_FINITE_VOICES_F32)) as usize;
                        let cap = clamped.clamp(MIN_POLYPHONY_VOICES, pool_len);
                        self.max_voices = cap;
                        for excess in &mut self.voices[cap..] {
                            if excess.playing && !excess.dying {
                                excess.dying = true;
                                excess.env.force_release_fast(self.engine_sample_rate);
                            }
                        }
                    }
                    return true;
                }
                "legato" => {
                    if v.is_finite() {
                        self.state.legato = v >= LEGATO_THRESHOLD;
                    }
                    return true;
                }
                "reverse_one_shot" => {
                    self.reverse_play_mode = if v >= LEGATO_THRESHOLD {
                        ReversePlayMode::OneShot
                    } else {
                        ReversePlayMode::Loop
                    };
                    return true;
                }
                "slice_root_note" => {
                    if v < 0.0 {
                        self.state.slice_root_note = None;
                    } else if v <= MAX_MIDI_NOTE_F32 {
                        self.state.slice_root_note = Some(crate::fast_math::round_f32(v) as u8);
                    }
                    return true;
                }
                other => {
                    if self.scratch.apply_clip_control_param(other, v) {
                        return true;
                    }
                }
            }
        }
        false
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<crate::graph::DataValue> {
        const LEGATO_ON_F32: f32 = 1.0;
        const LEGATO_OFF_F32: f32 = 0.0;
        const SLICE_ROOT_NOTE_NONE_F32: f32 = -1.0;

        match name {
            "pitch" | "pitch_shift" | "transpose" | "pitch_semitones" => {
                Some(crate::graph::DataValue::Control(self.pitch_offset))
            }
            "res" => Some(crate::graph::DataValue::Control(self.resonance)),
            "round_robin" => Some(crate::graph::DataValue::Control(self.rr_mode)),
            "voices" | "polyphony" | "max_voices" => {
                Some(crate::graph::DataValue::Control(self.max_voices as f32))
            }
            "legato" => Some(crate::graph::DataValue::Control(if self.state.legato {
                LEGATO_ON_F32
            } else {
                LEGATO_OFF_F32
            })),
            "reverse_one_shot" => Some(crate::graph::DataValue::Control(
                if self.reverse_play_mode == ReversePlayMode::OneShot {
                    LEGATO_ON_F32
                } else {
                    LEGATO_OFF_F32
                },
            )),
            "slice_root_note" => Some(crate::graph::DataValue::Control(
                self.state
                    .slice_root_note
                    .map_or(SLICE_ROOT_NOTE_NONE_F32, f32::from),
            )),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_streaming_and_slices;
#[cfg(test)]
mod voice_tests;
