mod algorithms;
mod operators;
mod params_and_midi;
pub mod presets;
#[cfg(feature = "simd")]
mod simd_voices;
mod stereo;

use alloc::{vec, vec::Vec};

pub use algorithms::{
    DEFAULT_CARRIER_INPUTS, FM_ALGORITHMS, FM_CARRIERS, FM_DEPTH_UNITY_KNEE, FmAlgorithm,
    FmLfoDest, FmLfoShape, calculate_modulation_matrix, compute_all_operators_substep,
    map_fm_depth_to_phase_cycles, process_single_op,
};
use audio_engine_macros::audio_node;
pub use operators::{FmSynthOperator, FmSynthVoice};
use operators::{FmVoiceParams, INITIAL_VOICE_BUFFER_FRAMES};
pub use presets::{
    FM_FACTORY_PRESETS, FM_PRESET_PARAM_COUNT, FmFactoryPreset, FmOperatorPreset, FmPresetCategory,
};

use crate::{
    graph::{AudioBufferPool, ProcessContext},
    modules::voice_manager::VoiceManager,
};

/// Longest operator decay/release segment (seconds, time to -60 dB): long enough for a
/// sustain-pedal vibraphone or a tubular bell ring-out. Mirrors the `#[inputs]` maxima.
const MAX_OP_ENVELOPE_SECONDS: f32 = 20.0;
/// Maximum pitch LFO vibrato excursion in semitones at `lfo_depth = 1.0`.
const LFO_PITCH_SEMITONES: f32 = 1.0;
/// Maximum amplitude LFO tremolo depth at `lfo_depth = 1.0`.
const LFO_AMP_DEPTH: f32 = 0.5;
/// Maximum filter LFO cutoff excursion in semitones at `lfo_depth = 1.0`.
const LFO_FILTER_SEMITONES: f32 = 24.0;
/// Semitone clamp range for the `pitch` parameter.
const MAX_PITCH_OFFSET_SEMITONES: f32 = 24.0;
/// Maximum portamento glide time in seconds.
const MAX_FM_GLIDE_SECONDS: f32 = 5.0;
/// Default master filter cutoff in Hz.
const DEFAULT_FM_CUTOFF_HZ: f32 = 20_000.0;
/// Default master filter resonance.
const DEFAULT_FM_RESONANCE: f32 = 0.0;
/// Minimum `cross_mod_depth` threshold above which cross-voice modulation buffers are active.
pub(super) const CROSS_MOD_ACTIVE_EPSILON: f32 = 1.0e-6;
/// Minimum operator `level` threshold above which an FM operator is evaluated.
pub(super) const OP_LEVEL_ACTIVE_EPSILON: f32 = 1.0e-7;

/// 4-Operator `FmSynth` Synth Node.
#[derive(Debug)]
#[audio_node]
#[node(name = "FM", doc = "docs/modules/fm.md", source)]
#[inputs(
    midi(Midi, required, doc = "MIDI Input"),
    cutoff(
        Audio,
        Control,
        min = 20.0,
        max = 20000.0,
        default = 20000.0,
        unit = "Hz",
        doc = "Master Cutoff"
    ),
    resonance(
        Audio,
        Control,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        doc = "Master Resonance"
    ),
    op1_ratio(Control, min = 0.0, max = 32.0, default = 1.0, doc = "Op 1 Ratio"),
    op1_level(Control, min = 0.0, max = 1.0, default = 0.8, doc = "Op 1 Level"),
    op1_attack(Control, min = 0.001, max = 2.0, default = 0.01, doc = "Op 1 Attack"),
    op1_decay(Control, min = 0.001, max = 20.0, default = 0.2, doc = "Op 1 Decay"),
    op1_sustain(Control, min = 0.0, max = 1.0, default = 0.5, doc = "Op 1 Sustain"),
    op1_release(Control, min = 0.001, max = 20.0, default = 0.3, doc = "Op 1 Release"),
    op2_ratio(Control, min = 0.0, max = 32.0, default = 2.0, doc = "Op 2 Ratio"),
    op2_level(Control, min = 0.0, max = 1.0, default = 0.42, doc = "Op 2 Level"),
    op2_attack(Control, min = 0.001, max = 2.0, default = 0.01, doc = "Op 2 Attack"),
    op2_decay(Control, min = 0.001, max = 20.0, default = 0.35, doc = "Op 2 Decay"),
    op2_sustain(Control, min = 0.0, max = 1.0, default = 0.15, doc = "Op 2 Sustain"),
    op2_release(Control, min = 0.001, max = 20.0, default = 0.3, doc = "Op 2 Release"),
    op3_ratio(Control, min = 0.0, max = 32.0, default = 3.0, doc = "Op 3 Ratio"),
    op3_level(Control, min = 0.0, max = 1.0, default = 0.18, doc = "Op 3 Level"),
    op3_attack(Control, min = 0.001, max = 2.0, default = 0.01, doc = "Op 3 Attack"),
    op3_decay(Control, min = 0.001, max = 20.0, default = 0.25, doc = "Op 3 Decay"),
    op3_sustain(Control, min = 0.0, max = 1.0, default = 0.10, doc = "Op 3 Sustain"),
    op3_release(Control, min = 0.001, max = 20.0, default = 0.3, doc = "Op 3 Release"),
    op4_ratio(Control, min = 0.0, max = 32.0, default = 4.0, doc = "Op 4 Ratio"),
    op4_level(Control, min = 0.0, max = 1.0, default = 0.0, doc = "Op 4 Level"),
    op4_attack(Control, min = 0.001, max = 2.0, default = 0.01, doc = "Op 4 Attack"),
    op4_decay(Control, min = 0.001, max = 20.0, default = 0.2, doc = "Op 4 Decay"),
    op4_sustain(Control, min = 0.0, max = 1.0, default = 0.5, doc = "Op 4 Sustain"),
    op4_release(Control, min = 0.001, max = 20.0, default = 0.3, doc = "Op 4 Release"),
    algo(
        Control,
        enum_type = FmAlgorithm,
        default = 0.0,
        doc = "Algorithm"
    ),
    lfo_rate(Control, min = 0.1, max = 20.0, default = 3.0, doc = "LFO Rate"),
    lfo_depth(Control, min = 0.0, max = 1.0, default = 0.0, doc = "LFO Depth"),
    lfo_shape(
        Control,
        enum_type = FmLfoShape,
        default = 3.0,
        doc = "LFO Waveform (0=Saw 1=Sq 2=Tri 3=Sin)"
    ),
    lfo_dest(
        Control,
        enum_type = FmLfoDest,
        default = 0.0,
        doc = "LFO Destination (0=Pitch 1=Amp 2=Filter)"
    ),
    lfo_sync(
        Control,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        integer,
        doc = "LFO Sync to Transport"
    ),
    fm_depth(Control, min = 0.0, max = 10.0, default = 1.0, doc = "FM Depth"),
    cross_mod_depth(
        Control,
        min = 0.0,
        max = 10.0,
        default = 0.0,
        doc = "Cross Voice Mod Depth"
    ),
    carrier_1(Control, min = 0.0, max = 1.0, default = 1.0, integer, doc = "Carrier 1"),
    carrier_2(Control, min = 0.0, max = 1.0, default = 0.0, integer, doc = "Carrier 2"),
    carrier_3(Control, min = 0.0, max = 1.0, default = 0.0, integer, doc = "Carrier 3"),
    carrier_4(Control, min = 0.0, max = 1.0, default = 0.0, integer, doc = "Carrier 4"),
    mod_env_amount(Control, min = 0.0, max = 1.0, default = 0.0, doc = "Mod Env Amount"),
    m0_0(Control, min = 0.0, max = 10.0, default = 0.0, doc = "Mod 0->0"),
    m0_1(Control, min = 0.0, max = 10.0, default = 0.0, doc = "Mod 0->1"),
    m0_2(Control, min = 0.0, max = 10.0, default = 0.0, doc = "Mod 0->2"),
    m0_3(Control, min = 0.0, max = 10.0, default = 0.0, doc = "Mod 0->3"),
    m1_0(Control, min = 0.0, max = 10.0, default = 0.0, doc = "Mod 1->0"),
    m1_1(Control, min = 0.0, max = 10.0, default = 0.0, doc = "Mod 1->1"),
    m1_2(Control, min = 0.0, max = 10.0, default = 0.0, doc = "Mod 1->2"),
    m1_3(Control, min = 0.0, max = 10.0, default = 0.0, doc = "Mod 1->3"),
    m2_0(Control, min = 0.0, max = 10.0, default = 0.0, doc = "Mod 2->0"),
    m2_1(Control, min = 0.0, max = 10.0, default = 0.0, doc = "Mod 2->1"),
    m2_2(Control, min = 0.0, max = 10.0, default = 0.0, doc = "Mod 2->2"),
    m2_3(Control, min = 0.0, max = 10.0, default = 0.0, doc = "Mod 2->3"),
    m3_0(Control, min = 0.0, max = 10.0, default = 0.0, doc = "Mod 3->0"),
    m3_1(Control, min = 0.0, max = 10.0, default = 0.0, doc = "Mod 3->1"),
    m3_2(Control, min = 0.0, max = 10.0, default = 0.0, doc = "Mod 3->2"),
    m3_3(Control, min = 0.0, max = 10.0, default = 0.0, doc = "Mod 3->3"),
    feedback(
        Control,
        min = 0.0,
        max = 10.0,
        default = 0.0,
        doc = "FM Operator Feedback / Self-Modulation"
    )
)]
#[outputs(out(Audio, required, doc = "Audio Output"))]
pub struct FmSynthNode {
    #[parameter(label = "Gain", min = 0.0, max = 16.0, default = 1.0)]
    pub gain: f32,
    pub cutoff: f32,
    pub resonance: f32,
    pub feedback: f32,
    pub op1_ratio: f32,
    pub op1_level: f32,
    pub op1_attack: f32,
    pub op1_decay: f32,
    pub op1_sustain: f32,
    pub op1_release: f32,
    pub op2_ratio: f32,
    pub op2_level: f32,
    pub op2_attack: f32,
    pub op2_decay: f32,
    pub op2_sustain: f32,
    pub op2_release: f32,
    pub op3_ratio: f32,
    pub op3_level: f32,
    pub op3_attack: f32,
    pub op3_decay: f32,
    pub op3_sustain: f32,
    pub op3_release: f32,
    pub op4_ratio: f32,
    pub op4_level: f32,
    pub op4_attack: f32,
    pub op4_decay: f32,
    pub op4_sustain: f32,
    pub op4_release: f32,
    pub algo: f32,
    pub lfo_rate: f32,
    pub lfo_depth: f32,
    pub lfo_shape: f32,
    pub lfo_dest: f32,
    pub lfo_sync: f32,
    pub fm_depth: f32,
    pub cross_mod_depth: f32,
    pub carrier_1: f32,
    pub carrier_2: f32,
    pub carrier_3: f32,
    pub carrier_4: f32,
    pub m0_0: f32,
    pub m0_1: f32,
    pub m0_2: f32,
    pub m0_3: f32,
    pub m1_0: f32,
    pub m1_1: f32,
    pub m1_2: f32,
    pub m1_3: f32,
    pub m2_0: f32,
    pub m2_1: f32,
    pub m2_2: f32,
    pub m2_3: f32,
    pub m3_0: f32,
    pub m3_1: f32,
    pub m3_2: f32,
    pub m3_3: f32,

    /// Voice manager handling allocation, stealing, and MIDI dispatch.
    pub voice_mgr: VoiceManager<FmSynthVoice>,
    pub prev_voice_buffers: Vec<Vec<[f32; 4]>>,
    pub next_voice_buffers: Vec<Vec<[f32; 4]>>,
    pub matrix: [[f32; 4]; 4],
    pub carriers: [bool; 4],
    pub carrier_gains: [f32; 4],
    pub carrier_explicit: [bool; 4],
    pub lfo_phase: f32,
    pub mod_env_amount: f32,
    #[parameter(label = "Pitch Offset", min = -48.0, max = 48.0, default = 0.0, unit = "st")]
    pub pitch: f32,
    #[parameter(label = "Glide", min = 0.0, max = 10.0, default = 0.0, unit = "s")]
    pub glide: f32,
    pub last_note_freq: f32,
    pub cutoff_smoother: crate::dsp::ParameterSmoother,
    pub resonance_smoother: crate::dsp::ParameterSmoother,
    pub gain_smoother: crate::dsp::ParameterSmoother,
    pub fm_depth_smoother: crate::dsp::ParameterSmoother,
    pub feedback_smoother: crate::dsp::ParameterSmoother,
    pub last_smoother_sr: f32,
    pub smoothers_initialized: bool,
    pub sample_rate: f32,
    pub woke_by_message: bool,
    pub prev_cross_mod_active: bool,
    pub velocity_matrix: crate::dsp::velocity_matrix::VelocityMatrix,
    pub legato: bool,
    pub lfo_rate_explicit: bool,
    pub lfo_depth_explicit: bool,
    #[parameter(label = "Stereo Spread", min = 0.0, max = 1.0, default = 0.3)]
    pub stereo_spread: f32,
    pub stereo_widener: stereo::FmStereoWidener,
    pub tuning_table: Option<alloc::sync::Arc<crate::tuning::Tuning>>,
    pub(super) channel_timbre: [Option<f32>; 16],
    last_input_cutoff: f32,
}

/// Extra pre-allocated voice slots reserved for click-free voice-steal crossfades.
pub const STEAL_HEADROOM_VOICES: usize = if cfg!(any(target_os = "none", feature = "embedded-dsp"))
{
    2
} else {
    4
};
/// Maximum logical polyphony supported by `FmSynthNode`.
pub const MAX_FM_VOICES: usize = if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
    4
} else {
    32
};
/// Sub-slice frame granularity when `fm_depth` or `feedback` smoothers are actively slewing.
const FM_MOD_SUBSLICE_FRAMES: usize = 8;

impl FmSynthNode {
    #[must_use]
    pub fn new(max_voices: usize) -> Self {
        let max_voices = max_voices.clamp(1, MAX_FM_VOICES);
        let initial_pool = max_voices + STEAL_HEADROOM_VOICES;
        let max_pool = if cfg!(any(
            target_os = "none",
            all(feature = "embedded-dsp", not(test))
        )) {
            initial_pool
        } else {
            MAX_FM_VOICES + STEAL_HEADROOM_VOICES
        };
        let mut voice_mgr = VoiceManager::with_max_voices(initial_pool, max_voices);
        if voice_mgr.voices.capacity() < max_pool {
            voice_mgr
                .voices
                .reserve_exact(max_pool - voice_mgr.voices.len());
        }

        let mut node = Self {
            gain: 1.0,
            cutoff: 20000.0,
            resonance: 0.0,
            feedback: 0.0,
            op1_ratio: 1.0,
            op1_level: 0.8,
            op1_attack: 0.01,
            op1_decay: 0.2,
            op1_sustain: 0.5,
            op1_release: 0.3,
            op2_ratio: 2.0,
            op2_level: 0.42,
            op2_attack: 0.01,
            op2_decay: 0.35,
            op2_sustain: 0.15,
            op2_release: 0.3,
            op3_ratio: 3.0,
            op3_level: 0.18,
            op3_attack: 0.01,
            op3_decay: 0.25,
            op3_sustain: 0.10,
            op3_release: 0.3,
            op4_ratio: 4.0,
            op4_level: 0.0,
            op4_attack: 0.01,
            op4_decay: 0.2,
            op4_sustain: 0.5,
            op4_release: 0.3,
            algo: 0.0,
            lfo_rate: 3.0,
            lfo_depth: 0.0,
            lfo_shape: 3.0,
            lfo_dest: 0.0,
            lfo_sync: 0.0,
            fm_depth: 1.0,
            cross_mod_depth: 0.0,
            carrier_1: 1.0,
            carrier_2: 0.0,
            carrier_3: 0.0,
            carrier_4: 0.0,
            m0_0: 0.0,
            m0_1: 0.0,
            m0_2: 0.0,
            m0_3: 0.0,
            m1_0: 0.0,
            m1_1: 0.0,
            m1_2: 0.0,
            m1_3: 0.0,
            m2_0: 0.0,
            m2_1: 0.0,
            m2_2: 0.0,
            m2_3: 0.0,
            m3_0: 0.0,
            m3_1: 0.0,
            m3_2: 0.0,
            m3_3: 0.0,

            prev_voice_buffers: (0..max_pool)
                .map(|_| vec![[0.0; 4]; INITIAL_VOICE_BUFFER_FRAMES])
                .collect(),
            next_voice_buffers: (0..max_pool)
                .map(|_| vec![[0.0; 4]; INITIAL_VOICE_BUFFER_FRAMES])
                .collect(),
            voice_mgr,
            matrix: [[0.0; 4]; 4],
            carriers: [true, false, false, false],
            carrier_gains: [1.0, 0.0, 0.0, 0.0],
            carrier_explicit: [false; 4],
            lfo_phase: 0.0,
            mod_env_amount: 0.0,
            pitch: 0.0,
            glide: 0.0,
            last_note_freq: 0.0,
            cutoff_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_FM_CUTOFF_HZ,
                operators::FM_FILTER_SMOOTHER_TIME_SEC,
                crate::constants::DEFAULT_SAMPLE_RATE,
            ),
            resonance_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_FM_RESONANCE,
                operators::FM_FILTER_SMOOTHER_TIME_SEC,
                crate::constants::DEFAULT_SAMPLE_RATE,
            ),
            gain_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                1.0,
                operators::FM_FILTER_SMOOTHER_TIME_SEC,
                crate::constants::DEFAULT_SAMPLE_RATE,
            ),
            fm_depth_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                1.0,
                operators::FM_FILTER_SMOOTHER_TIME_SEC,
                crate::constants::DEFAULT_SAMPLE_RATE,
            ),
            feedback_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                0.0,
                operators::FM_FILTER_SMOOTHER_TIME_SEC,
                crate::constants::DEFAULT_SAMPLE_RATE,
            ),
            last_smoother_sr: crate::constants::DEFAULT_SAMPLE_RATE,
            smoothers_initialized: false,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            woke_by_message: false,
            prev_cross_mod_active: false,
            velocity_matrix: crate::dsp::velocity_matrix::VelocityMatrix::default_synth(),
            legato: false,
            lfo_rate_explicit: false,
            lfo_depth_explicit: false,
            stereo_spread: stereo::DEFAULT_FM_STEREO_SPREAD,
            stereo_widener: stereo::FmStereoWidener::default(),
            tuning_table: None,
            channel_timbre: [None; 16],
            last_input_cutoff: DEFAULT_FM_CUTOFF_HZ,
        };
        node.update_modulation_matrix();
        node
    }

    /// Pre-size the per-voice scratch buffers to the host's maximum block size
    /// so the `resize` guards in `process()` never trigger a real-time heap
    /// allocation, even when the host uses a block size larger than
    /// `INITIAL_VOICE_BUFFER_FRAMES`.
    pub fn activate_impl(&mut self, sample_rate: f64, max_frames: usize) {
        let sr_f32 = crate::fast_math::positive_f64_to_f32(sample_rate);
        if sr_f32 > 0.0 {
            self.sample_rate = sr_f32;
        }
        let frames = max_frames.max(INITIAL_VOICE_BUFFER_FRAMES);
        let max_pool = if cfg!(any(
            target_os = "none",
            all(feature = "embedded-dsp", not(test))
        )) {
            self.voice_mgr.voices.len()
        } else {
            (MAX_FM_VOICES + STEAL_HEADROOM_VOICES).max(self.voice_mgr.voices.len())
        };
        if self.voice_mgr.voices.capacity() < max_pool {
            self.voice_mgr
                .voices
                .reserve_exact(max_pool - self.voice_mgr.voices.len());
        }
        if self.prev_voice_buffers.len() < max_pool {
            self.prev_voice_buffers
                .resize_with(max_pool, || vec![[0.0; 4]; frames]);
        }
        if self.next_voice_buffers.len() < max_pool {
            self.next_voice_buffers
                .resize_with(max_pool, || vec![[0.0; 4]; frames]);
        }
        for buf in &mut self.prev_voice_buffers {
            if buf.len() < frames {
                buf.resize(frames, [0.0; 4]);
            }
        }
        for buf in &mut self.next_voice_buffers {
            if buf.len() < frames {
                buf.resize(frames, [0.0; 4]);
            }
        }
    }

    /// Read all input parameters and update internal state.
    fn read_inputs(&mut self, inputs: &FmSynthNodeInputs) {
        if inputs.cutoff.is_constant() {
            let next_cutoff = inputs.cutoff.base();
            if (next_cutoff - self.last_input_cutoff).abs() > 1.0e-3 {
                self.last_input_cutoff = next_cutoff;
                self.channel_timbre = [None; 16];
                for voice in &mut self.voice_mgr.voices {
                    voice.timbre = 0.0;
                    voice.timbre_active = false;
                }
            }
            self.cutoff = next_cutoff;
        }
        if inputs.resonance.is_constant() {
            self.resonance = inputs.resonance.base();
        }
        self.op1_ratio = inputs.op1_ratio.base();
        self.op1_level = inputs.op1_level.base();
        self.op1_attack = inputs.op1_attack.base();
        self.op1_decay = inputs.op1_decay.base();
        self.op1_sustain = inputs.op1_sustain.base();
        self.op1_release = inputs.op1_release.base();
        self.op2_ratio = inputs.op2_ratio.base();
        self.op2_level = inputs.op2_level.base();
        self.op2_attack = inputs.op2_attack.base();
        self.op2_decay = inputs.op2_decay.base();
        self.op2_sustain = inputs.op2_sustain.base();
        self.op2_release = inputs.op2_release.base();
        self.op3_ratio = inputs.op3_ratio.base();
        self.op3_level = inputs.op3_level.base();
        self.op3_attack = inputs.op3_attack.base();
        self.op3_decay = inputs.op3_decay.base();
        self.op3_sustain = inputs.op3_sustain.base();
        self.op3_release = inputs.op3_release.base();
        self.op4_ratio = inputs.op4_ratio.base();
        self.op4_level = inputs.op4_level.base();
        self.op4_attack = inputs.op4_attack.base();
        self.op4_decay = inputs.op4_decay.base();
        self.op4_sustain = inputs.op4_sustain.base();
        self.op4_release = inputs.op4_release.base();
        self.algo = inputs.algo.base();
        self.lfo_rate = inputs.lfo_rate.base();
        self.lfo_depth = inputs.lfo_depth.base();
        self.lfo_shape = inputs.lfo_shape.base();
        self.lfo_dest = inputs.lfo_dest.base();
        self.lfo_sync = inputs.lfo_sync.base();
        self.fm_depth = inputs.fm_depth.base();
        self.cross_mod_depth = inputs.cross_mod_depth.base();
        self.carrier_1 = inputs.carrier_1.base();
        self.carrier_2 = inputs.carrier_2.base();
        self.carrier_3 = inputs.carrier_3.base();
        self.carrier_4 = inputs.carrier_4.base();
        self.mod_env_amount = inputs.mod_env_amount.base();

        let (carrier_gains, carriers) = algorithms::resolve_continuous_carrier_gains(
            self.algo_enum() as usize,
            [
                self.carrier_1,
                self.carrier_2,
                self.carrier_3,
                self.carrier_4,
            ],
            self.carrier_explicit,
        );
        self.carrier_gains = carrier_gains;
        self.carriers = carriers;
        self.m0_0 = inputs.m0_0.base();
        self.m0_1 = inputs.m0_1.base();
        self.m0_2 = inputs.m0_2.base();
        self.m0_3 = inputs.m0_3.base();
        self.m1_0 = inputs.m1_0.base();
        self.m1_1 = inputs.m1_1.base();
        self.m1_2 = inputs.m1_2.base();
        self.m1_3 = inputs.m1_3.base();
        self.m2_0 = inputs.m2_0.base();
        self.m2_1 = inputs.m2_1.base();
        self.m2_2 = inputs.m2_2.base();
        self.m2_3 = inputs.m2_3.base();
        self.m3_0 = inputs.m3_0.base();
        self.m3_1 = inputs.m3_1.base();
        self.m3_2 = inputs.m3_2.base();
        self.m3_3 = inputs.m3_3.base();
        self.feedback = inputs.feedback.base();
    }

    /// Update the 4×4 modulation matrix and carrier mask from the selected algorithm plus manual offsets.
    fn update_modulation_matrix(&mut self) {
        self.update_modulation_matrix_for_feedback(self.feedback);
    }

    fn update_modulation_matrix_for_feedback(&mut self, eff_feedback: f32) {
        let algo_idx = self.algo_enum() as usize;
        let offsets = [
            [self.m0_0, self.m0_1, self.m0_2, self.m0_3],
            [self.m1_0, self.m1_1, self.m1_2, self.m1_3],
            [self.m2_0, self.m2_1, self.m2_2, self.m2_3],
            [self.m3_0, self.m3_1, self.m3_2, self.m3_3],
        ];
        let (carrier_gains, active_carriers) = algorithms::resolve_continuous_carrier_gains(
            algo_idx,
            [
                self.carrier_1,
                self.carrier_2,
                self.carrier_3,
                self.carrier_4,
            ],
            self.carrier_explicit,
        );
        if let Some((mut matrix, _)) =
            calculate_modulation_matrix(algo_idx, eff_feedback, &offsets, active_carriers)
        {
            if eff_feedback != 0.0 && self.op4_level <= 0.0 {
                matrix[3][3] -= eff_feedback;
                let active_top_op = if self.op3_level > 0.0 {
                    2
                } else {
                    usize::from(self.op2_level > 0.0)
                };
                matrix[active_top_op][active_top_op] += eff_feedback;
            }
            self.matrix = matrix;
            self.carrier_gains = carrier_gains;
            self.carriers = active_carriers;
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: FmSynthNodeInputs,
        outputs: &mut FmSynthNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let sample_rate = crate::fast_math::positive_f64_to_f32(context.sample_rate).max(1.0);
        self.sample_rate = sample_rate;

        self.read_inputs(&inputs);
        self.voice_mgr.ingest_midi(inputs.midi, pool);
        let frames_u32 = frames as u32;
        if !self.voice_mgr.midi_scratch.is_empty() {
            let mut in_block_write = 0usize;
            for read_idx in 0..self.voice_mgr.midi_scratch.len() {
                let mut ev = self.voice_mgr.midi_scratch[read_idx];
                if ev.timing < frames_u32 {
                    self.voice_mgr.midi_scratch[in_block_write] = ev;
                    in_block_write += 1;
                } else {
                    ev.timing -= frames_u32;
                    crate::dsp::sub_block_slicer::push_vec_clamped_preserving_releases(
                        &mut self.voice_mgr.pending_midi,
                        ev,
                    );
                }
            }
            self.voice_mgr.midi_scratch.truncate(in_block_write);
        }
        self.woke_by_message = !self.voice_mgr.pending_midi.is_empty();

        let transport_pos = context.transport.position_samples;
        let is_playing = context.transport.playing;
        let any_active = self
            .voice_mgr
            .voices
            .iter()
            .any(|v| v.operators.iter().any(|op| !op.env.is_idle()));

        if !any_active && self.voice_mgr.midi_scratch.is_empty() {
            for v in &mut self.voice_mgr.voices {
                v.active = false;
            }
            self.stereo_widener.reset();
            self.cutoff_smoother.set_immediate(self.cutoff);
            self.resonance_smoother.set_immediate(self.resonance);
            self.gain_smoother.set_immediate(self.gain);
            self.fm_depth_smoother.set_immediate(self.fm_depth);
            self.feedback_smoother.set_immediate(self.feedback);
            self.update_lfo_phase(frames, sample_rate, transport_pos, is_playing);
            let silent_buf = pool.get_audio_buffer_zeroed(frames, context.channels);
            outputs.set_out(silent_buf, pool);
            return;
        }

        let out_buf = self.render_active_fm_block(
            (&inputs.cutoff, &inputs.resonance),
            frames,
            pool,
            context,
            (sample_rate, !any_active),
        );
        outputs.set_out(out_buf, pool);
    }

    #[inline(never)]
    fn render_active_fm_block(
        &mut self,
        (in_cutoff, in_resonance): (&crate::graph::Param<'_>, &crate::graph::Param<'_>),
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
        (sample_rate, snap_smoothers): (f32, bool),
    ) -> crate::graph::AudioBuffer {
        self.update_modulation_matrix();
        let transport_pos = context.transport.position_samples;
        let is_playing = context.transport.playing;

        let mut out_buf = pool.get_audio_buffer(frames, context.channels);
        let raw_out = out_buf.as_raw_mut();
        raw_out.fill(0.0);

        let mut lfo_buf = pool.get_audio_buffer(frames, 1);
        let lfo_raw = lfo_buf.as_raw_mut();
        self.compute_lfo_buffer(lfo_raw, frames, sample_rate, transport_pos, is_playing);

        let mut cutoff_buf = pool.get_audio_buffer(frames, 1);
        let mut res_buf = pool.get_audio_buffer(frames, 1);
        self.init_filter_and_gain_smoothers(sample_rate, snap_smoothers);

        let cross_mod_active = self.cross_mod_depth > CROSS_MOD_ACTIVE_EPSILON;
        let num_voices = if cross_mod_active {
            self.voice_mgr
                .voices
                .len()
                .min(self.prev_voice_buffers.len())
                .min(self.next_voice_buffers.len())
        } else {
            self.voice_mgr.voices.len()
        };
        if cross_mod_active {
            if !self.prev_cross_mod_active {
                for buf in self.prev_voice_buffers.iter_mut().take(num_voices) {
                    let copy_len = frames.min(buf.len());
                    buf[..copy_len].fill([0.0; 4]);
                }
            }
            for buf in self.next_voice_buffers.iter_mut().take(num_voices) {
                let copy_len = frames.min(buf.len());
                buf[..copy_len].fill([0.0; 4]);
            }
        }

        if self.voice_mgr.midi_scratch.is_empty() {
            if frames > 0 {
                let filter_varying = self.prepare_smoothed_filter_curves_slice(
                    in_cutoff,
                    in_resonance,
                    cutoff_buf.as_raw_mut(),
                    res_buf.as_raw_mut(),
                    0,
                    frames,
                );
                self.render_smoothed_slice_voices(FmSliceRenderArgs {
                    start_frame: 0,
                    end_frame: frames,
                    num_voices,
                    cross_mod_active,
                    eff_fm_depth: self.fm_depth_smoother.current,
                    sample_rate,
                    channels: context.channels,
                    lfo_raw,
                    cutoff_curve: cutoff_buf.as_raw(),
                    res_curve: res_buf.as_raw(),
                    filter_varying,
                    raw_out,
                });
            }
        } else {
            let mut midi_events = core::mem::take(&mut self.voice_mgr.midi_scratch);
            crate::dsp::sub_block_slicer::sort_midi_events_in_place(&mut midi_events, frames);
            for slice in crate::dsp::sub_block_slicer::SubBlockSlicer::new(&midi_events, frames) {
                for ev in slice.events_at_start {
                    self.process_midi_event(ev.event, sample_rate);
                }
                if !slice.is_empty() {
                    let filter_varying = self.prepare_smoothed_filter_curves_slice(
                        in_cutoff,
                        in_resonance,
                        cutoff_buf.as_raw_mut(),
                        res_buf.as_raw_mut(),
                        slice.start_frame,
                        slice.end_frame,
                    );
                    self.render_smoothed_slice_voices(FmSliceRenderArgs {
                        start_frame: slice.start_frame,
                        end_frame: slice.end_frame,
                        num_voices,
                        cross_mod_active,
                        eff_fm_depth: self.fm_depth_smoother.current,
                        sample_rate,
                        channels: context.channels,
                        lfo_raw,
                        cutoff_curve: cutoff_buf.as_raw(),
                        res_curve: res_buf.as_raw(),
                        filter_varying,
                        raw_out,
                    });
                }
            }
            midi_events.clear();
            self.voice_mgr.midi_scratch = midi_events;
        }
        if cross_mod_active {
            core::mem::swap(&mut self.prev_voice_buffers, &mut self.next_voice_buffers);
        }
        self.prev_cross_mod_active = cross_mod_active;

        self.update_lfo_phase(frames, sample_rate, transport_pos, is_playing);
        let out_channels = out_buf.channels().max(1);
        self.apply_master_gain_smoother(out_buf.as_raw_mut(), frames, out_channels);

        if out_channels == 2 && self.stereo_spread > 0.0 {
            self.stereo_widener.process_stereo_in_place(
                out_buf.as_raw_mut(),
                frames,
                self.stereo_spread,
                sample_rate,
            );
        }

        pool.return_audio_buffer(res_buf);
        pool.return_audio_buffer(cutoff_buf);
        pool.return_audio_buffer(lfo_buf);
        out_buf
    }

    fn apply_master_gain_smoother(&mut self, raw: &mut [f32], frames: usize, channels: usize) {
        if self.gain_smoother.is_settled() {
            let g = self.gain_smoother.current;
            if (g - 1.0).abs() > f32::EPSILON {
                for s in raw.iter_mut().take(frames * channels) {
                    *s *= g;
                }
            }
        } else {
            for frame_slice in raw.chunks_exact_mut(channels).take(frames) {
                let g = self.gain_smoother.process();
                for s in frame_slice {
                    *s *= g;
                }
            }
        }
    }

    fn render_smoothed_slice_voices(&mut self, mut slice_args: FmSliceRenderArgs<'_>) {
        if self.fm_depth_smoother.is_settled() && self.feedback_smoother.is_settled() {
            self.update_modulation_matrix_for_feedback(self.feedback_smoother.current);
            slice_args.eff_fm_depth = self.fm_depth_smoother.current;
            self.render_slice_voices(slice_args);
            return;
        }
        let mut cur = slice_args.start_frame;
        while cur < slice_args.end_frame {
            let next = (cur + FM_MOD_SUBSLICE_FRAMES).min(slice_args.end_frame);
            let span = (next - cur).max(1);
            let (mut depth_sum, mut fb_sum) = (0.0_f32, 0.0_f32);
            for _ in 0..span {
                depth_sum += self.fm_depth_smoother.process();
                fb_sum += self.feedback_smoother.process();
            }
            let inv_span = 1.0 / (span as f32);
            let eff_fb = fb_sum * inv_span;
            let eff_depth = depth_sum * inv_span;
            self.update_modulation_matrix_for_feedback(eff_fb);
            self.render_slice_voices(FmSliceRenderArgs {
                start_frame: cur,
                end_frame: next,
                eff_fm_depth: eff_depth,
                raw_out: &mut *slice_args.raw_out,
                ..slice_args
            });
            cur = next;
        }
    }

    #[cfg(feature = "simd")]
    fn render_slice_no_cross_mod(&mut self, slice_args: FmSliceRenderArgs<'_>) {
        const MIN_SIMD_BATCH_VOICES: usize = 2;
        let sample_rate = slice_args.sample_rate;
        let matrix = self.matrix;
        let carriers = self.carriers;
        let carrier_gains = self.carrier_gains;
        let lfo_dest = self.lfo_dest_enum();
        let (ratios, levels, adsrs) = self.collect_operator_params();

        let mut active_indices = [0_usize; MAX_FM_VOICES + STEAL_HEADROOM_VOICES];
        let mut active_count = 0_usize;
        for (voice_idx, voice) in self
            .voice_mgr
            .voices
            .iter_mut()
            .enumerate()
            .take(slice_args.num_voices)
        {
            if voice.operators.iter().all(|op| op.env.is_idle()) {
                voice.active = false;
                continue;
            }
            Self::update_voice_params_static(voice, sample_rate, &ratios, &levels, &adsrs);
            if active_count < active_indices.len() {
                active_indices[active_count] = voice_idx;
                active_count += 1;
            }
        }
        if active_count == 0 {
            return;
        }
        if active_count >= MIN_SIMD_BATCH_VOICES {
            let mut simd_args = simd_voices::FmSimdSliceArgs {
                matrix: &matrix,
                carriers,
                carrier_gains,
                fm_depth: slice_args.eff_fm_depth,
                mod_env_amount: self.mod_env_amount,
                glide: self.glide,
                master_cutoff: self.cutoff,
                master_resonance: self.resonance,
                pitch_offset: self.pitch,
                sample_rate,
                start_frame: slice_args.start_frame,
                end_frame: slice_args.end_frame,
                lfo_raw: slice_args.lfo_raw,
                cutoff_curve: slice_args.cutoff_curve,
                res_curve: slice_args.res_curve,
                filter_varying: slice_args.filter_varying,
                lfo_dest,
                channels: slice_args.channels,
                raw_out: slice_args.raw_out,
                tuning_table: self.tuning_table.as_deref(),
            };
            for batch in active_indices[..active_count].chunks(simd_voices::SIMD_VOICE_LANES) {
                Self::process_voice_batch_simd(&mut self.voice_mgr.voices, batch, &mut simd_args);
            }
            return;
        }

        let voice_idx = active_indices[0];
        let voice = &mut self.voice_mgr.voices[voice_idx];
        let mut empty_op_buf: [[f32; 4]; 0] = [];
        let mut v_params = FmVoiceParams {
            matrix: &matrix,
            fm_depth: slice_args.eff_fm_depth,
            carriers,
            carrier_gains,
            glide: self.glide,
            start_frame: slice_args.start_frame,
            end_frame: slice_args.end_frame,
            sample_rate,
            lfo_raw: slice_args.lfo_raw,
            cutoff_curve: slice_args.cutoff_curve,
            res_curve: slice_args.res_curve,
            filter_varying: slice_args.filter_varying,
            channels: slice_args.channels,
            raw_out: slice_args.raw_out,
            master_cutoff: self.cutoff,
            master_resonance: self.resonance,
            prev_voice_buffers: &self.prev_voice_buffers,
            voice_op_buffer: &mut empty_op_buf,
            cross_mod_depth: self.cross_mod_depth,
            lfo_dest,
            mod_env_amount: self.mod_env_amount,
            voice_idx,
            pitch_offset: self.pitch,
            tuning_table: self.tuning_table.as_deref(),
        };
        Self::process_voice(voice, &mut v_params);
        if voice.operators.iter().all(|op| op.env.is_idle()) {
            voice.active = false;
        }
    }

    #[inline(never)]
    fn render_slice_voices(&mut self, slice_args: FmSliceRenderArgs<'_>) {
        #[cfg(feature = "simd")]
        if !slice_args.cross_mod_active {
            self.render_slice_no_cross_mod(slice_args);
            return;
        }

        let start_frame = slice_args.start_frame;
        let end_frame = slice_args.end_frame;
        let num_voices = slice_args.num_voices;
        let cross_mod_active = slice_args.cross_mod_active;
        let sample_rate = slice_args.sample_rate;
        let channels = slice_args.channels;
        let lfo_raw = slice_args.lfo_raw;
        let cutoff_curve = slice_args.cutoff_curve;
        let res_curve = slice_args.res_curve;
        let filter_varying = slice_args.filter_varying;
        let raw_out = slice_args.raw_out;
        let matrix = self.matrix;
        let carriers = self.carriers;
        let carrier_gains = self.carrier_gains;
        let lfo_dest = self.lfo_dest_enum();
        let (ratios, levels, adsrs) = self.collect_operator_params();

        let mut empty_op_buf: [[f32; 4]; 0] = [];
        for (voice_idx, voice) in self
            .voice_mgr
            .voices
            .iter_mut()
            .enumerate()
            .take(num_voices)
        {
            if voice.operators.iter().all(|op| op.env.is_idle()) {
                voice.active = false;
                continue;
            }
            Self::update_voice_params_static(voice, sample_rate, &ratios, &levels, &adsrs);

            let voice_op_buffer: &mut [[f32; 4]] = if cross_mod_active {
                &mut self.next_voice_buffers[voice_idx]
            } else {
                &mut empty_op_buf
            };
            let mut v_params = FmVoiceParams {
                matrix: &matrix,
                fm_depth: slice_args.eff_fm_depth,
                carriers,
                carrier_gains,
                glide: self.glide,
                start_frame,
                end_frame,
                sample_rate,
                lfo_raw,
                cutoff_curve,
                res_curve,
                filter_varying,
                channels,
                raw_out,
                master_cutoff: self.cutoff,
                master_resonance: self.resonance,
                prev_voice_buffers: &self.prev_voice_buffers,
                voice_op_buffer,
                cross_mod_depth: self.cross_mod_depth,
                lfo_dest,
                mod_env_amount: self.mod_env_amount,
                voice_idx,
                pitch_offset: self.pitch,
                tuning_table: self.tuning_table.as_deref(),
            };

            Self::process_voice(voice, &mut v_params);
            if voice.operators.iter().all(|op| op.env.is_idle()) {
                voice.active = false;
            }
        }
    }
}

struct FmSliceRenderArgs<'a> {
    start_frame: usize,
    end_frame: usize,
    num_voices: usize,
    cross_mod_active: bool,
    eff_fm_depth: f32,
    sample_rate: f32,
    channels: usize,
    lfo_raw: &'a [f32],
    cutoff_curve: &'a [f32],
    res_curve: &'a [f32],
    filter_varying: bool,
    raw_out: &'a mut [f32],
}

#[cfg(test)]
mod tests;
