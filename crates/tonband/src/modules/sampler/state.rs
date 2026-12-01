use alloc::vec::Vec;

use serde::{Deserialize, Serialize};

use super::types::{SampleZone, WarpGrain};
use crate::dsp::{LiteEnvelope, LiteLadder, LiteSvf};
#[cfg(feature = "time-stretch")]
use crate::dsp::{microfft_wrapper::Fft2048, time_stretch::ElastiqueStretch};

/// A single voice for the `Sampler`.
#[derive(Debug)]
pub struct SamplerVoice {
    /// The `stream_idx`.
    pub stream_idx: Option<usize>,
    /// The `cache_write_pos`.
    pub cache_write_pos: u64,
    /// Earliest interleaved sample offset seeded for the active disk stream (for `start_frame > 0`).
    pub cache_origin_pos: u64,
    /// The `rolling_cache`.
    pub rolling_cache: alloc::vec::Vec<f32>,
    /// Active zone for this voice.
    pub zone: Option<SampleZone>,
    /// Current sample position (mirrored from `pos_q32` for public API/UI visibility).
    pub pos: f64,
    /// Authoritative Q31.32 fixed-point sample playhead (`1.0 == 1 << 32`, zero soft-float).
    pub(crate) pos_q32: i64,
    /// Last `pos.to_bits()` written by [`Self::set_pos_q32`] (detects external `pos` writes).
    pub(crate) synced_pos_bits: u64,
    /// Whether the voice is actively playing.
    pub playing: bool,
    /// Triggered MIDI note.
    pub note: u8,
    /// Triggered MIDI channel (supports MPE / round-robin ratchet `NoteOff` matching).
    pub channel: u8,
    /// Active SFZ `off_by` choke group for this voice (`None` = not choked).
    pub off_by: Option<u32>,
    /// Triggered velocity.
    pub velocity: f32,
    /// Amplitude envelope.
    pub env: LiteEnvelope,
    /// Custom attack time (override global parameter).
    pub attack: Option<f32>,
    /// Custom release time (override global parameter).
    pub release: Option<f32>,
    /// The `decay`.
    pub decay: Option<f32>,
    /// The `sustain`.
    pub sustain: Option<f32>,
    /// Per-voice filters (stereo).
    pub filters: [LiteSvf; 2],
    /// Per-voice ladder filters (stereo).
    pub ladder_filters: [LiteLadder; 2],
    /// When the voice was triggered (for voice stealing).
    pub start_time: i64,
    /// Active slice range if slicing is enabled.
    pub slice_range: Option<(u32, u32)>,
    /// True when triggered by a live melodic MIDI note (`>= 36 + slices.len()`) that
    /// steps through slices while pitching relative to `C4 = 60`.
    pub is_melodic_slice: bool,
    /// Whether ping-pong looping is currently reversing.
    pub ping_pong_reverse: bool,
    /// Warp grains for this voice.
    pub grains: [WarpGrain; 8],
    /// Samples until next grain spawn.
    pub next_grain_samples: f32,
    /// Optional Phase Vocoders (one per channel).
    #[cfg(feature = "time-stretch")]
    pub vocoders: Vec<ElastiqueStretch<Fft2048>>,
    /// The `vocoder_in_buf`.
    #[cfg(feature = "time-stretch")]
    pub vocoder_in_buf: Vec<f32>,
    /// The `vocoder_out_buf`.
    #[cfg(feature = "time-stretch")]
    pub vocoder_out_buf: Vec<f32>,
    /// The `block_buf`.
    pub block_buf: alloc::vec::Vec<f32>,
    /// The `block_start`.
    pub block_start: u32,
    /// The `block_valid`.
    pub block_valid: bool,
    /// The `byte_buf`.
    pub byte_buf: alloc::vec::Vec<u8>,
    /// The `layer_gain`.
    pub layer_gain: f32,
    /// The `smooth_layer_b_pitch`.
    pub smooth_layer_b_pitch: f32,
    pub delay: usize,
    /// The `slice_gain`.
    pub slice_gain: f32,
    /// Whether the voice is dying (fading out due to stealing).
    pub dying: bool,
    /// Independent per-voice 6-stage DAHDSR filter envelope.
    pub filter_env: crate::dsp::envelope_dahdsr::DahdsrEnvelope,
    /// Evaluated velocity modulation matrix output for this voice.
    pub vel_mod: crate::dsp::velocity_matrix::EvaluatedVelocityMod,
    /// Whether `vel_mod` was populated via `setup_single_voice` (if false, raw `velocity` is used).
    pub vel_mod_active: bool,
    /// Equal-power velocity crossfade weight in `[0.0, 1.0]`.
    pub xfade_weight: f32,
    /// Pending intra-block sample-accurate `NoteOff` release countdown (`None` if not scheduled).
    pub release_delay: Option<usize>,
    /// Remaining semitone pitch glide offset decaying toward `0.0` when portamento (`CC 5` / `CC 65`) is active.
    pub glide_note_offset: f32,
    /// Optional pre-filtered bandlimited MIP-map pyramid for alias-free upward pitch shifting.
    pub mip_map: Option<alloc::sync::Arc<crate::dsp::sinc_interp::MipMappedSampleBuffer>>,
    /// Zero-alloc per-voice clip gain, overlapping crossfade curves, and piecewise warp markers (`M40.2`).
    pub clip_env: super::node::clip_engine::VoiceClipEnvelope,
}

impl Clone for SamplerVoice {
    fn clone(&self) -> Self {
        Self {
            stream_idx: self.stream_idx,
            cache_write_pos: self.cache_write_pos,
            cache_origin_pos: self.cache_origin_pos,
            rolling_cache: self.rolling_cache.clone(),
            zone: self.zone.clone(),
            pos: self.pos,
            pos_q32: self.pos_q32,
            synced_pos_bits: self.synced_pos_bits,
            playing: self.playing,
            note: self.note,
            channel: self.channel,
            off_by: self.off_by,
            velocity: self.velocity,
            env: self.env.clone(),
            attack: self.attack,
            release: self.release,
            decay: self.decay,
            sustain: self.sustain,
            filters: self.filters.clone(),
            ladder_filters: self.ladder_filters.clone(),
            start_time: self.start_time,
            slice_range: self.slice_range,
            is_melodic_slice: self.is_melodic_slice,
            ping_pong_reverse: self.ping_pong_reverse,
            grains: self.grains.clone(),
            next_grain_samples: self.next_grain_samples,
            #[cfg(feature = "time-stretch")]
            vocoders: self.vocoders.clone(),
            #[cfg(feature = "time-stretch")]
            vocoder_in_buf: self.vocoder_in_buf.clone(),
            #[cfg(feature = "time-stretch")]
            vocoder_out_buf: self.vocoder_out_buf.clone(),
            block_buf: self.block_buf.clone(),
            block_start: self.block_start,
            block_valid: self.block_valid,
            byte_buf: self.byte_buf.clone(),
            layer_gain: self.layer_gain,
            smooth_layer_b_pitch: self.smooth_layer_b_pitch,
            delay: self.delay,
            slice_gain: self.slice_gain,
            dying: self.dying,
            filter_env: self.filter_env.clone(),
            vel_mod: self.vel_mod,
            vel_mod_active: self.vel_mod_active,
            xfade_weight: self.xfade_weight,
            release_delay: self.release_delay,
            glide_note_offset: self.glide_note_offset,
            mip_map: self.mip_map.clone(),
            clip_env: self.clip_env,
        }
    }
}

impl SamplerVoice {
    /// Reads the authoritative Q31.32 sample playhead, resyncing from `self.pos` if an external
    /// caller modified `self.pos` directly since the last [`Self::set_pos_q32`] call (`0` soft-float).
    #[inline]
    #[must_use]
    pub const fn pos_q32(&self) -> i64 {
        if self.pos.to_bits() == self.synced_pos_bits {
            self.pos_q32
        } else {
            crate::fast_math::f64_to_i64_q32_32_soft_free(self.pos)
        }
    }

    /// Updates the authoritative Q31.32 sample playhead and mirrors it into `self.pos` without
    /// invoking software double-precision routines.
    #[inline]
    pub const fn set_pos_q32(&mut self, pos_q32: i64) {
        self.pos_q32 = pos_q32;
        let mirrored = crate::fast_math::i64_q32_32_to_f64_soft_free(pos_q32);
        self.pos = mirrored;
        self.synced_pos_bits = mirrored.to_bits();
    }

    /// Whether this disk-streamed voice has played past the audio streamed
    /// into its rolling cache, i.e. it is rendering silence while waiting for
    /// storage (SD read latency stall).
    #[must_use]
    pub fn is_stream_starved(&self) -> bool {
        if !self.playing || self.stream_idx.is_none() || self.rolling_cache.is_empty() {
            return false;
        }
        let Some(zone) = &self.zone else {
            return false;
        };
        let channels = u64::from(zone.channels.max(1));
        let head_frame = (self.pos_q32() >> crate::fast_math::Q32_SHIFT).max(0) as u64;
        head_frame.saturating_mul(channels) >= self.cache_write_pos
    }

    /// Creates a zero-heap-allocation voice slot for in-memory RAM playback.
    ///
    /// Disk-streaming rolling caches and phase-vocoder time-stretch buffers are
    /// allocated lazily on [`Self::ensure_streaming_buffers`] / [`Self::ensure_time_stretch_buffers`].
    #[must_use]
    pub fn new_ram_slot() -> Self {
        Self::new_fadeout_slot()
    }

    /// Allocates the disk-streaming rolling cache and block decode buffers if not yet sized.
    pub fn ensure_streaming_buffers(&mut self) {
        if self.rolling_cache.len() < super::constants::VOICE_QUEUE_CAPACITY {
            self.rolling_cache
                .resize(super::constants::VOICE_QUEUE_CAPACITY, 0.0);
        }
        if self.block_buf.len() < super::constants::DISK_STREAM_BLOCK_SIZE {
            self.block_buf
                .resize(super::constants::DISK_STREAM_BLOCK_SIZE, 0.0);
        }
        let byte_cap = super::constants::DISK_STREAM_BLOCK_SIZE * 2;
        if self.byte_buf.len() < byte_cap {
            self.byte_buf.resize(byte_cap, 0);
        }
    }

    /// Allocates per-channel `ElastiqueStretch` vocoders and scratch buffers if not yet sized.
    #[cfg(feature = "time-stretch")]
    pub fn ensure_time_stretch_buffers(&mut self) {
        if self.vocoders.len() < super::constants::VOCODER_CHANNELS {
            self.vocoders
                .resize_with(super::constants::VOCODER_CHANNELS, || {
                    ElastiqueStretch::<Fft2048>::new(super::constants::VOCODER_WINDOW_SIZE)
                });
        }
        if self.vocoder_in_buf.len() < super::constants::VOCODER_WINDOW_SIZE {
            self.vocoder_in_buf
                .resize(super::constants::VOCODER_WINDOW_SIZE, 0.0);
        }
        if self.vocoder_out_buf.len() < super::constants::VOCODER_WINDOW_SIZE {
            self.vocoder_out_buf
                .resize(super::constants::VOCODER_WINDOW_SIZE, 0.0);
        }
    }

    /// Creates a lightweight pre-allocated voice slot for `stolen_fadeout_voices`.
    ///
    /// Stolen fadeout voices only render a brief (~5 ms) release crossfade via
    /// `process_regular_voice` and never run phase-vocoder time-stretching or
    /// disk streaming, so they do not need 2 MB rolling caches or FFT vocoders.
    #[must_use]
    pub fn new_fadeout_slot() -> Self {
        Self {
            stream_idx: None,
            cache_write_pos: 0,
            cache_origin_pos: 0,
            rolling_cache: Vec::new(),
            zone: None,
            pos: 0.0,
            pos_q32: 0,
            synced_pos_bits: 0.0_f64.to_bits(),
            playing: false,
            note: 0,
            channel: 0,
            off_by: None,
            velocity: 0.0,
            env: LiteEnvelope::default(),
            attack: None,
            release: None,
            decay: None,
            sustain: None,
            filters: [LiteSvf::default(), LiteSvf::default()],
            ladder_filters: [LiteLadder::default(), LiteLadder::default()],
            start_time: 0,
            slice_range: None,
            is_melodic_slice: false,
            ping_pong_reverse: false,
            grains: [
                WarpGrain::default(),
                WarpGrain::default(),
                WarpGrain::default(),
                WarpGrain::default(),
                WarpGrain::default(),
                WarpGrain::default(),
                WarpGrain::default(),
                WarpGrain::default(),
            ],
            next_grain_samples: 0.0,
            #[cfg(feature = "time-stretch")]
            vocoders: Vec::new(),
            #[cfg(feature = "time-stretch")]
            vocoder_in_buf: Vec::new(),
            #[cfg(feature = "time-stretch")]
            vocoder_out_buf: Vec::new(),
            block_buf: Vec::new(),
            block_start: 0,
            block_valid: false,
            byte_buf: Vec::new(),
            layer_gain: 1.0,
            smooth_layer_b_pitch: 0.0,
            delay: 0,
            slice_gain: 1.0,
            dying: false,
            filter_env: crate::dsp::envelope_dahdsr::DahdsrEnvelope::default(),
            vel_mod: crate::dsp::velocity_matrix::EvaluatedVelocityMod::default(),
            vel_mod_active: false,
            xfade_weight: 1.0,
            release_delay: None,
            glide_note_offset: 0.0,
            mip_map: None,
            clip_env: super::node::clip_engine::VoiceClipEnvelope::inactive(),
        }
    }

    /// Copies the active playback state from `src` into `self` in-place without
    /// any heap allocations or deallocations (real-time safe).
    ///
    /// Note: Caller must ensure `self.zone` has already been taken and sent to
    /// `garbage_tx` before calling this method so no `Arc` is dropped on the RT thread.
    pub fn copy_voice_state_from(&mut self, src: &Self) {
        self.stream_idx = None;
        self.cache_write_pos = 0;
        self.cache_origin_pos = 0;
        self.zone.clone_from(&src.zone);
        self.pos = src.pos;
        self.pos_q32 = src.pos_q32;
        self.synced_pos_bits = src.synced_pos_bits;
        self.playing = src.playing;
        self.note = src.note;
        self.channel = src.channel;
        self.off_by = src.off_by;
        self.velocity = src.velocity;
        self.env.clone_from(&src.env);
        self.attack = src.attack;
        self.release = src.release;
        self.decay = src.decay;
        self.sustain = src.sustain;
        self.filters.clone_from(&src.filters);
        self.ladder_filters.clone_from(&src.ladder_filters);
        self.start_time = src.start_time;
        self.slice_range = src.slice_range;
        self.is_melodic_slice = src.is_melodic_slice;
        self.ping_pong_reverse = src.ping_pong_reverse;
        self.grains.clone_from(&src.grains);
        self.next_grain_samples = src.next_grain_samples;
        self.block_start = src.block_start;
        self.block_valid = false;
        self.layer_gain = src.layer_gain;
        self.smooth_layer_b_pitch = src.smooth_layer_b_pitch;
        self.delay = src.delay;
        self.slice_gain = src.slice_gain;
        self.clip_env = src.clip_env;
        self.dying = src.dying;
        self.filter_env.clone_from(&src.filter_env);
        self.vel_mod = src.vel_mod;
        self.vel_mod_active = src.vel_mod_active;
        self.xfade_weight = src.xfade_weight;
        self.release_delay = src.release_delay;
        self.glide_note_offset = src.glide_note_offset;
        self.mip_map.clone_from(&src.mip_map);
    }
}

impl Default for SamplerVoice {
    fn default() -> Self {
        Self {
            stream_idx: None,
            cache_write_pos: 0,
            cache_origin_pos: 0,
            rolling_cache: alloc::vec![0.0; super::constants::VOICE_QUEUE_CAPACITY],
            zone: None,
            pos: 0.0,
            pos_q32: 0,
            synced_pos_bits: 0.0_f64.to_bits(),
            playing: false,
            note: 0,
            channel: 0,
            off_by: None,
            velocity: 0.0,
            env: LiteEnvelope::default(),
            attack: None,
            release: None,
            decay: None,
            sustain: None,
            filters: [LiteSvf::default(), LiteSvf::default()],
            ladder_filters: [LiteLadder::default(), LiteLadder::default()],
            start_time: 0,
            slice_range: None,
            is_melodic_slice: false,
            ping_pong_reverse: false,
            grains: [
                WarpGrain::default(),
                WarpGrain::default(),
                WarpGrain::default(),
                WarpGrain::default(),
                WarpGrain::default(),
                WarpGrain::default(),
                WarpGrain::default(),
                WarpGrain::default(),
            ],
            next_grain_samples: 0.0,
            #[cfg(feature = "time-stretch")]
            vocoders: {
                let mut v = Vec::with_capacity(super::constants::VOCODER_CHANNELS);
                for _ in 0..super::constants::VOCODER_CHANNELS {
                    v.push(ElastiqueStretch::<Fft2048>::new(
                        super::constants::VOCODER_WINDOW_SIZE,
                    ));
                }
                v
            },
            #[cfg(feature = "time-stretch")]
            vocoder_in_buf: alloc::vec![0.0; super::constants::VOCODER_WINDOW_SIZE],
            #[cfg(feature = "time-stretch")]
            vocoder_out_buf: alloc::vec![0.0; super::constants::VOCODER_WINDOW_SIZE],
            block_buf: alloc::vec![0.0; super::constants::DISK_STREAM_BLOCK_SIZE],
            block_start: 0,
            block_valid: false,
            byte_buf: alloc::vec![0; super::constants::DISK_STREAM_BLOCK_SIZE * 2],
            layer_gain: 1.0,
            smooth_layer_b_pitch: 0.0,
            delay: 0,
            slice_gain: 1.0,
            dying: false,
            filter_env: crate::dsp::envelope_dahdsr::DahdsrEnvelope::default(),
            vel_mod: crate::dsp::velocity_matrix::EvaluatedVelocityMod::default(),
            vel_mod_active: false,
            xfade_weight: 1.0,
            release_delay: None,
            glide_note_offset: 0.0,
            mip_map: None,
            clip_env: super::node::clip_engine::VoiceClipEnvelope::inactive(),
        }
    }
}

/// Persistent state for the `SamplerNode`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SamplerState {
    pub volume: f32,
    pub pan: f32,
    pub speed: f32,
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    pub filter_attack: f32,
    pub filter_decay: f32,
    pub filter_sustain: f32,
    pub filter_release: f32,
    pub filter_env_amount: f32,
    pub filter_keytrack: f32,
    pub cutoff: f32,
    pub resonance: f32,
    pub filter_type: f32,
    pub drive: f32,
    pub pitch_offset: f32,
    pub pitch_cents: f32,
    pub time_stretch: f32,
    pub bpm_sync: f32,
    pub grain_size: f32,
    pub sample_start: f32,
    pub sample_end: f32,
    pub loop_start: f32,
    pub loop_end: f32,
    pub warp_speed: f32,
    pub vel_curve: f32,
    pub vel_to_amp: f32,
    pub vel_to_cutoff: f32,
    pub vel_to_cutoff_st: f32,
    pub vel_to_filter_env: f32,
    pub vel_to_attack: f32,
    pub vel_to_sample_offset: f32,
    pub release_vel_to_release: f32,
    pub rr_mode: f32,
    pub legato: bool,
    pub loop_mode: crate::graph::LoopMode,
    pub slices: Vec<(u32, u32)>,
    /// The `slice_gains`.
    pub slice_gains: Vec<f32>,
    /// Optional target zone `root_note` for `SlicePlayer` slicing (`None` = first loaded zone).
    pub slice_root_note: Option<u8>,
}

const PARAM_IDX_LEGATO_EXT: u32 = 10_000;
const PARAM_IDX_SLICE_ROOT_NOTE_EXT: u32 = 10_001;
const LEGATO_THRESHOLD: f32 = 0.5;
const LEGATO_ON_F32: f32 = 1.0;
const LEGATO_OFF_F32: f32 = 0.0;
const SLICE_ROOT_NOTE_NONE_F32: f32 = -1.0;
const MAX_MIDI_NOTE_F32: f32 = 127.0;

impl Default for SamplerState {
    fn default() -> Self {
        Self {
            volume: 1.0,
            pan: 0.0,
            speed: 1.0,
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
            bpm_sync: 0.0,
            grain_size: 0.0,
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
            legato: false,
            loop_mode: crate::graph::LoopMode::Off,
            slices: Vec::new(),
            slice_gains: Vec::new(),
            slice_root_note: None,
        }
    }
}

crate::impl_node_state!(SamplerState, "SamplerState", {
    fn parameter_index(&self, name: &str) -> Option<u32> {
        if let Some(idx) = super::SamplerNode::parameter_index(name) {
            return Some(idx);
        }
        match name {
            "pitch" | "pitch_shift" | "transpose" | "pitch_semitones" => {
                Some(super::SamplerNode::PARAM_IDX_PITCH_OFFSET)
            }
            "res" => Some(super::SamplerNode::PARAM_IDX_RESONANCE),
            "round_robin" => Some(super::SamplerNode::PARAM_IDX_RR_MODE),
            "legato" => Some(PARAM_IDX_LEGATO_EXT),
            "slice_root_note" => Some(PARAM_IDX_SLICE_ROOT_NOTE_EXT),
            _ => None,
        }
    }

    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        match idx {
            super::SamplerNode::PARAM_IDX_VOLUME => self.volume = value,
            super::SamplerNode::PARAM_IDX_PAN => self.pan = value.clamp(-1.0, 1.0),
            super::SamplerNode::PARAM_IDX_SPEED => self.speed = value,
            super::SamplerNode::PARAM_IDX_ATTACK => self.attack = value,
            super::SamplerNode::PARAM_IDX_DECAY => self.decay = value,
            super::SamplerNode::PARAM_IDX_SUSTAIN => self.sustain = value,
            super::SamplerNode::PARAM_IDX_RELEASE => self.release = value,
            super::SamplerNode::PARAM_IDX_FILTER_ATTACK => self.filter_attack = value,
            super::SamplerNode::PARAM_IDX_FILTER_DECAY => self.filter_decay = value,
            super::SamplerNode::PARAM_IDX_FILTER_SUSTAIN => self.filter_sustain = value,
            super::SamplerNode::PARAM_IDX_FILTER_RELEASE => self.filter_release = value,
            super::SamplerNode::PARAM_IDX_FILTER_ENV_AMOUNT => self.filter_env_amount = value,
            super::SamplerNode::PARAM_IDX_FILTER_KEYTRACK => self.filter_keytrack = value,
            super::SamplerNode::PARAM_IDX_CUTOFF => self.cutoff = value,
            super::SamplerNode::PARAM_IDX_RESONANCE => self.resonance = value,
            super::SamplerNode::PARAM_IDX_FILTER_TYPE => self.filter_type = value,
            super::SamplerNode::PARAM_IDX_DRIVE => self.drive = value,
            super::SamplerNode::PARAM_IDX_PITCH_OFFSET => self.pitch_offset = value,
            super::SamplerNode::PARAM_IDX_PITCH_CENTS => self.pitch_cents = value,
            super::SamplerNode::PARAM_IDX_TIME_STRETCH => self.time_stretch = value,
            super::SamplerNode::PARAM_IDX_BPM_SYNC => self.bpm_sync = value,
            super::SamplerNode::PARAM_IDX_GRAIN_SIZE => self.grain_size = value,
            super::SamplerNode::PARAM_IDX_SAMPLE_START => self.sample_start = value,
            super::SamplerNode::PARAM_IDX_SAMPLE_END => self.sample_end = value,
            super::SamplerNode::PARAM_IDX_LOOP_START => self.loop_start = value,
            super::SamplerNode::PARAM_IDX_LOOP_END => self.loop_end = value,
            super::SamplerNode::PARAM_IDX_WARP_SPEED => self.warp_speed = value,
            super::SamplerNode::PARAM_IDX_VEL_CURVE => self.vel_curve = value,
            super::SamplerNode::PARAM_IDX_VEL_TO_AMP => self.vel_to_amp = value,
            super::SamplerNode::PARAM_IDX_VEL_TO_CUTOFF => self.vel_to_cutoff = value,
            super::SamplerNode::PARAM_IDX_VEL_TO_CUTOFF_ST => self.vel_to_cutoff_st = value,
            super::SamplerNode::PARAM_IDX_VEL_TO_FILTER_ENV => self.vel_to_filter_env = value,
            super::SamplerNode::PARAM_IDX_VEL_TO_ATTACK => self.vel_to_attack = value,
            super::SamplerNode::PARAM_IDX_VEL_TO_SAMPLE_OFFSET => self.vel_to_sample_offset = value,
            super::SamplerNode::PARAM_IDX_RELEASE_VEL_TO_RELEASE => {
                self.release_vel_to_release = value;
            }
            super::SamplerNode::PARAM_IDX_RR_MODE => self.rr_mode = value,
            PARAM_IDX_LEGATO_EXT => self.legato = value >= LEGATO_THRESHOLD,
            PARAM_IDX_SLICE_ROOT_NOTE_EXT => {
                if value.is_finite() && (0.0..=MAX_MIDI_NOTE_F32).contains(&value) {
                    self.slice_root_note = Some(libm::roundf(value) as u8);
                } else if value < 0.0 {
                    self.slice_root_note = None;
                }
            }
            _ => {}
        }
    }

    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        match idx {
            super::SamplerNode::PARAM_IDX_VOLUME => Some(self.volume),
            super::SamplerNode::PARAM_IDX_PAN => Some(self.pan),
            super::SamplerNode::PARAM_IDX_SPEED => Some(self.speed),
            super::SamplerNode::PARAM_IDX_ATTACK => Some(self.attack),
            super::SamplerNode::PARAM_IDX_DECAY => Some(self.decay),
            super::SamplerNode::PARAM_IDX_SUSTAIN => Some(self.sustain),
            super::SamplerNode::PARAM_IDX_RELEASE => Some(self.release),
            super::SamplerNode::PARAM_IDX_FILTER_ATTACK => Some(self.filter_attack),
            super::SamplerNode::PARAM_IDX_FILTER_DECAY => Some(self.filter_decay),
            super::SamplerNode::PARAM_IDX_FILTER_SUSTAIN => Some(self.filter_sustain),
            super::SamplerNode::PARAM_IDX_FILTER_RELEASE => Some(self.filter_release),
            super::SamplerNode::PARAM_IDX_FILTER_ENV_AMOUNT => Some(self.filter_env_amount),
            super::SamplerNode::PARAM_IDX_FILTER_KEYTRACK => Some(self.filter_keytrack),
            super::SamplerNode::PARAM_IDX_CUTOFF => Some(self.cutoff),
            super::SamplerNode::PARAM_IDX_RESONANCE => Some(self.resonance),
            super::SamplerNode::PARAM_IDX_FILTER_TYPE => Some(self.filter_type),
            super::SamplerNode::PARAM_IDX_DRIVE => Some(self.drive),
            super::SamplerNode::PARAM_IDX_PITCH_OFFSET => Some(self.pitch_offset),
            super::SamplerNode::PARAM_IDX_PITCH_CENTS => Some(self.pitch_cents),
            super::SamplerNode::PARAM_IDX_TIME_STRETCH => Some(self.time_stretch),
            super::SamplerNode::PARAM_IDX_BPM_SYNC => Some(self.bpm_sync),
            super::SamplerNode::PARAM_IDX_GRAIN_SIZE => Some(self.grain_size),
            super::SamplerNode::PARAM_IDX_SAMPLE_START => Some(self.sample_start),
            super::SamplerNode::PARAM_IDX_SAMPLE_END => Some(self.sample_end),
            super::SamplerNode::PARAM_IDX_LOOP_START => Some(self.loop_start),
            super::SamplerNode::PARAM_IDX_LOOP_END => Some(self.loop_end),
            super::SamplerNode::PARAM_IDX_WARP_SPEED => Some(self.warp_speed),
            super::SamplerNode::PARAM_IDX_VEL_CURVE => Some(self.vel_curve),
            super::SamplerNode::PARAM_IDX_VEL_TO_AMP => Some(self.vel_to_amp),
            super::SamplerNode::PARAM_IDX_VEL_TO_CUTOFF => Some(self.vel_to_cutoff),
            super::SamplerNode::PARAM_IDX_VEL_TO_CUTOFF_ST => Some(self.vel_to_cutoff_st),
            super::SamplerNode::PARAM_IDX_VEL_TO_FILTER_ENV => Some(self.vel_to_filter_env),
            super::SamplerNode::PARAM_IDX_VEL_TO_ATTACK => Some(self.vel_to_attack),
            super::SamplerNode::PARAM_IDX_VEL_TO_SAMPLE_OFFSET => Some(self.vel_to_sample_offset),
            super::SamplerNode::PARAM_IDX_RELEASE_VEL_TO_RELEASE => {
                Some(self.release_vel_to_release)
            }
            super::SamplerNode::PARAM_IDX_RR_MODE => Some(self.rr_mode),
            PARAM_IDX_LEGATO_EXT => Some(if self.legato {
                LEGATO_ON_F32
            } else {
                LEGATO_OFF_F32
            }),
            PARAM_IDX_SLICE_ROOT_NOTE_EXT => Some(
                self.slice_root_note
                    .map_or(SLICE_ROOT_NOTE_NONE_F32, f32::from),
            ),
            _ => None,
        }
    }
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sampler_voice_default_state() {
        let voice = SamplerVoice::default();
        assert!(!voice.playing);
        assert!(!voice.dying);
        assert!(!voice.ping_pong_reverse);
        assert!(voice.zone.is_none());
        assert!(voice.stream_idx.is_none());
        assert_eq!(voice.pos, 0.0);
        assert_eq!(voice.velocity, 0.0);
        assert_eq!(voice.layer_gain, 1.0);
        assert_eq!(voice.slice_gain, 1.0);
    }

    #[test]
    fn test_sampler_voice_rolling_cache_capacity() {
        let voice = SamplerVoice::default();
        assert_eq!(
            voice.rolling_cache.len(),
            super::super::constants::VOICE_QUEUE_CAPACITY
        );
    }

    #[test]
    fn test_sampler_voice_block_buf_capacity() {
        let voice = SamplerVoice::default();
        assert_eq!(
            voice.block_buf.len(),
            super::super::constants::DISK_STREAM_BLOCK_SIZE
        );
    }

    #[test]
    fn test_sampler_state_default() {
        let state = SamplerState::default();
        assert_eq!(state.slices.len(), 0);
        assert_eq!(state.slice_gains.len(), 0);
    }

    /// A playing disk-streamed stereo voice with `cached_frames` frames in its
    /// rolling cache, positioned at frame `pos`.
    fn streaming_voice(cached_frames: u64, pos: f64) -> SamplerVoice {
        const STEREO: u32 = 2;
        let mut voice = SamplerVoice::default();
        voice.playing = true;
        voice.stream_idx = Some(0);
        voice.zone = Some(SampleZone {
            channels: STEREO,
            ..SampleZone::default()
        });
        voice.cache_write_pos = cached_frames * u64::from(STEREO);
        voice.pos = pos;
        voice
    }

    #[test]
    fn test_stream_starved_only_when_head_passes_cache() {
        const CACHED_FRAMES: u64 = 64;
        assert!(!streaming_voice(CACHED_FRAMES, 10.0).is_stream_starved());
        assert!(streaming_voice(CACHED_FRAMES, 64.0).is_stream_starved());
        assert!(streaming_voice(CACHED_FRAMES, 100.5).is_stream_starved());
    }

    #[test]
    fn test_stream_starved_ignores_ram_and_idle_voices() {
        let mut ram_voice = streaming_voice(0, 10.0);
        ram_voice.stream_idx = None;
        assert!(!ram_voice.is_stream_starved());

        let mut idle_voice = streaming_voice(0, 10.0);
        idle_voice.playing = false;
        assert!(!idle_voice.is_stream_starved());
    }

    #[test]
    fn test_sampler_voice_envelope_idle() {
        let voice = SamplerVoice::default();
        assert!(voice.env.is_idle());
    }

    #[cfg(feature = "std")]
    #[test]
    fn test_sampler_voice_copy_state_zero_rt_alloc() {
        let mut src = SamplerVoice::default();
        src.playing = true;
        src.note = 64;
        src.velocity = 0.85;
        src.pos = 128.5;
        let mut dst = SamplerVoice::new_fadeout_slot();

        let _guard = crate::safety::RealTimeGuard::new();
        dst.copy_voice_state_from(&src);
        assert!(dst.playing);
        assert_eq!(dst.note, 64);
        assert!((dst.velocity - 0.85).abs() < f32::EPSILON);
        assert!((dst.pos - 128.5).abs() < f64::EPSILON);
        assert_eq!(dst.rolling_cache.len(), 0);
    }
}
