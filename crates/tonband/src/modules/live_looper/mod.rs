use alloc::{boxed::Box, vec::Vec};

use audio_engine_macros::audio_node;

pub(crate) mod embedded_slabs;
mod layers;
mod state;

pub use embedded_slabs::EMBEDDED_LOOPER_SAMPLES;
use embedded_slabs::EmbeddedLooperSlabs;
use state::{
    DEFAULT_DECAY, DEFAULT_FEEDBACK, DEFAULT_HIGH_CUT, DEFAULT_LOW_CUT, DEFAULT_MIX,
    DEFAULT_OVERDUB, DEFAULT_QUANTIZE, DEFAULT_REVERSE, DEFAULT_SPEED, TRIGGER_THRESHOLD,
};
pub use state::{LiveLooperCommand, LiveLooperState};

use crate::{
    constants::DEFAULT_SAMPLE_RATE,
    fast_math::ext::FastMathExt,
    graph::{AudioBufferPool, ProcessContext},
};

const MAX_LAYERS: usize = crate::status::LOOPER_MAX_LAYERS;
/// Maximum independent overdub layers (`7` overdubs + `1` base lane = `MAX_LAYERS` mute/UI lanes).
pub(super) const MAX_OVERDUB_LAYERS: usize = MAX_LAYERS - 1;
const MAX_OVERDUB_CHANNELS: usize = 8;
/// Whether this build uses the PSRAM-bounded embedded 2-layer `i16` overdub pool (`0` RT allocations).
pub(super) const IS_EMBEDDED_LOOPER: bool = cfg!(any(
    target_os = "none",
    all(feature = "embedded-dsp", not(test))
));
/// Number of independent undoable PSRAM overdub layers pre-allocated on embedded targets (`>= 2`).
pub const EMBEDDED_UNDO_LAYERS: usize = 2;
const DEFAULT_CAPACITY_STD: usize = 48000 * 2 * 10;
const MIN_STD_SAMPLE_RATE_HZ: f32 = 8_000.0;
const STD_BUFFER_CHANNELS_X_SECS: f32 = 2.0 * 10.0;

const FALLBACK_LOOPER_BPM: f32 = 120.0;
const QUANTIZE_THRESHOLD_8BARS: f32 = 3.5;
const QUANTIZE_THRESHOLD_4BARS: f32 = 2.5;
const QUANTIZE_THRESHOLD_2BARS: f32 = 1.5;
const QUANTIZE_THRESHOLD_ACTIVE: f32 = 0.5;
const BARS_8: u32 = 8;
const BARS_4: u32 = 4;
const BARS_2: u32 = 2;
const BARS_1: u32 = 1;
/// Sub-frame epsilon (`~0.93e-9` frames in Q31.32) matching the previous `1e-9` varispeed guard.
const VARISPEED_BOUNDARY_EPS_Q32: i64 = 4;

/// `LiveLooperNode` struct.
#[derive(Debug)]
#[audio_node]
#[node(name = "LiveLooper", doc = "docs/modules/live_looper.md", manual_state)]
#[inputs(
    r#in(Audio, required, doc = "Audio input."),
    record(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Gate to record (1.0 = recording)."
    ),
    play(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Gate to play (1.0 = playing)."
    ),
    overdub(
        Control,
        Audio,
        default = 1.0,
        min = 0.0,
        max = 1.0,
        doc = "Overdub level (0.0 - 1.0)."
    ),
    reverse(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Reverse playback (0.0 or 1.0)."
    ),
    mix(
        Control,
        Audio,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        doc = "Dry/Wet mix (0.0 - 1.0)."
    ),
    decay(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Decay"),
    feedback(Control, default = 1.0, min = 0.0, max = 1.0, doc = "Feedback"),
    speed(Control, default = 1.0, min = 0.5, max = 2.0, doc = "Speed"),
    quantize(Control, default = 0.0, min = 0.0, max = 4.0, doc = "Quantize"),
    low_cut(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Low-cut filter (high-pass), 0 = off, 1 = max"
    ),
    high_cut(
        Control,
        default = 1.0,
        min = 0.0,
        max = 1.0,
        doc = "High-cut filter (low-pass), 0 = muted, 1 = off"
    ),
    source(Control, default = 16.0, min = 0.0, max = 19.0, doc = "Input source")
)]
#[outputs(out(Audio, required, doc = "Looper output mixed with input."))]
pub struct LiveLooperNode {
    pub base_buffer: Vec<f32>,
    pub layers: Vec<Vec<f32>>, // exactly 8 pre-allocated layers
    pub layer_mutes: [bool; MAX_LAYERS],
    pub oldest_layer_idx: usize,
    pub active_layers: usize,
    pub write_cursor: usize,
    pub read_cursor: f32,
    pub loop_length: usize,
    pub sample_rate: f32,
    pub is_recording: bool,
    pub is_playing: bool,
    pub record: f32,
    pub play: f32,
    pub mix: f32,
    pub overdub: f32,
    pub decay: f32,
    pub feedback: f32,
    pub speed: f32,
    pub reverse: f32,
    pub source: f32,
    pub redo_buffer: Vec<f32>,

    pub(super) last_record_trigger: f32,
    pub(super) last_play_trigger: f32,

    pub quantize: f32, // 0 = None, 1 = 1 Bar, 2 = 2 Bars, 3 = 4 Bars
    pub low_cut: f32,
    pub high_cut: f32,
    /// One-pole high-pass filter state per channel (low-cut).
    pub(super) hp_state: [f32; 2],
    /// One-pole low-pass filter state per channel (high-cut).
    pub(super) lp_state: [f32; 2],
    /// Previous input for the high-pass filter per channel.
    pub(super) hp_prev_input: [f32; 2],
    pub pending_record: bool,
    pub pending_stop: bool,
    pub sync_offset: Option<usize>,
    pub last_playing: bool,
    pub merging_oldest_layer: bool,
    pub(super) last_overdub_frame: usize,
    pub(super) last_overdub_input: [f32; MAX_OVERDUB_CHANNELS],
    pub(super) has_last_overdub_input: bool,
    /// Mixed loop waiting to be reported for a pad slot export.
    pub(crate) pending_export: Option<(usize, Vec<f32>)>,
    /// Polls left until the next per-layer peak report.
    pub(crate) layers_status_countdown: u32,
    /// True when overdub layers, mutes, or clear state changed and need a `LooperLayers` report.
    pub(crate) layers_dirty: bool,
    /// Pre-allocated lock-free waveform and layer-peak status slice pools.
    pub(crate) status_pools: crate::status::LooperStatusPools,
    /// Project tempo (BPM) captured when `loop_length` was established (`0.0` = unset).
    pub recorded_bpm: f32,
    /// `true` iff `redo_buffer` holds an active undone overdub layer ready for a single `RedoLayer`.
    pub(crate) has_redo: bool,
    /// Packed `UNDO_*_BIT` flags tracking multi-pass overdub layer boundaries (`0` extra `bool` fields).
    pub(crate) undo_layer_flags: u8,
    /// Dedicated PSRAM-bounded `i16` slabs populated only on embedded (`new_embedded_pool` / `IS_EMBEDDED_LOOPER`).
    pub(crate) embedded_slabs: Option<Box<EmbeddedLooperSlabs>>,
}

impl LiveLooperNode {
    /// Embedded (`target_os = "none"`) primary loop capacity in interleaved stereo samples.
    pub const EMBEDDED_BASE_CAPACITY: usize = EMBEDDED_LOOPER_SAMPLES;

    /// Total interleaved stereo sample capacity of this looper (`embedded_slabs` or `base_buffer`).
    #[inline]
    #[must_use]
    pub fn sample_capacity(&self) -> usize {
        match self.embedded_slabs {
            Some(ref slabs) => slabs.base.len(),
            None => self.base_buffer.len(),
        }
    }

    /// Upper-bound interleaved `f32` export buffer length for a given engine sample rate.
    #[inline]
    #[must_use]
    pub const fn max_export_samples_for_rate(sample_rate_hz: u32) -> usize {
        if IS_EMBEDDED_LOOPER {
            EMBEDDED_LOOPER_SAMPLES
        } else {
            let sr = if sample_rate_hz >= 8_000 {
                sample_rate_hz as usize
            } else {
                48_000
            };
            sr.saturating_mul(20)
        }
    }

    #[inline]
    fn std_capacity_for_rate(sr: f32) -> usize {
        if sr.is_finite() && sr >= MIN_STD_SAMPLE_RATE_HZ {
            (sr * STD_BUFFER_CHANNELS_X_SECS) as usize
        } else {
            DEFAULT_CAPACITY_STD
        }
    }

    fn alloc_std_buffer_exact(buf: &mut Vec<f32>, cap: usize) {
        if buf.is_empty() && cap > 0 {
            buf.reserve_exact(cap);
            buf.resize(cap, 0.0);
        }
    }

    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = crate::fast_math::sample_rate_f32(sample_rate);
        if sr.is_finite() && sr > 1.0 {
            self.sample_rate = sr;
        }
        // Preserve recorded audio on sample-rate hot-swap (e.g. 44.1 <-> 48 kHz) without double-allocating PSRAM.
        if self.loop_length > 0 {
            return;
        }
        if IS_EMBEDDED_LOOPER || self.embedded_slabs.is_some() {
            self.base_buffer = Vec::new();
            self.layers = Vec::new();
            self.redo_buffer = Vec::new();
            match self.embedded_slabs {
                Some(ref mut slabs) => slabs.activate_or_clear(),
                None => self.embedded_slabs = Some(Box::new(EmbeddedLooperSlabs::new())),
            }
            self.has_redo = false;
            self.undo_layer_flags = 0;
            return;
        }

        let std_cap = Self::std_capacity_for_rate(sr);
        if self.base_buffer.len() == std_cap {
            self.base_buffer.fill(0.0);
        } else {
            // Free existing allocation BEFORE allocating replacement to avoid 2x transient PSRAM peak.
            self.base_buffer = Vec::new();
            self.base_buffer.resize(std_cap, 0.0);
        }

        if self.layers.len() != MAX_LAYERS {
            self.layers = Vec::new();
            self.layers.resize_with(MAX_LAYERS, Vec::new);
        }
        for layer in &mut self.layers {
            if layer.len() == std_cap {
                layer.fill(0.0);
            } else {
                layer.clear();
                layer.shrink_to_fit();
                if std_cap > 0 {
                    layer.resize(std_cap, 0.0);
                }
            }
        }

        if self.redo_buffer.len() == std_cap {
            self.redo_buffer.fill(0.0);
        } else {
            self.redo_buffer = Vec::new();
            if std_cap > 0 {
                self.redo_buffer.resize(std_cap, 0.0);
            }
        }
        self.has_redo = false;
        self.undo_layer_flags = 0;
    }

    #[must_use]
    pub fn new() -> Self {
        Self::new_with_pool(IS_EMBEDDED_LOOPER)
    }

    /// Constructs a `LiveLooperNode` backed by the fixed 2-layer PSRAM-bounded `i16` overdub pool
    /// (`EMBEDDED_UNDO_LAYERS = 2`, `0` heap allocations during overdub layer rotation).
    #[must_use]
    pub fn new_embedded_pool() -> Self {
        Self::new_with_pool(true)
    }

    #[must_use]
    fn new_with_pool(embedded_pool: bool) -> Self {
        let (base_buffer, layers, redo_buffer, embedded_slabs) = if embedded_pool {
            (
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Some(Box::new(EmbeddedLooperSlabs::new())),
            )
        } else {
            // Defer 38.4 MiB (10 x 960k f32) heap allocation to `activate_impl` so UI/metadata
            // `default()` calls incur zero multi-megabyte transient allocations.
            (
                Vec::new(),
                (0..MAX_LAYERS).map(|_| Vec::new()).collect(),
                Vec::new(),
                None,
            )
        };

        Self {
            base_buffer,
            layers,
            layer_mutes: [false; MAX_LAYERS],
            oldest_layer_idx: 0,
            active_layers: 1,
            write_cursor: 0,
            read_cursor: 0.0,
            loop_length: 0,
            sample_rate: DEFAULT_SAMPLE_RATE,
            is_recording: false,
            is_playing: false,
            record: DEFAULT_QUANTIZE,
            play: DEFAULT_QUANTIZE,
            mix: DEFAULT_MIX,
            overdub: DEFAULT_OVERDUB,
            decay: DEFAULT_DECAY,
            feedback: DEFAULT_FEEDBACK,
            speed: DEFAULT_SPEED,
            reverse: DEFAULT_REVERSE,
            source: 16.0,
            redo_buffer,
            last_record_trigger: DEFAULT_QUANTIZE,
            last_play_trigger: DEFAULT_QUANTIZE,
            quantize: DEFAULT_QUANTIZE,
            low_cut: DEFAULT_LOW_CUT,
            high_cut: DEFAULT_HIGH_CUT,
            hp_state: [0.0; 2],
            lp_state: [0.0; 2],
            hp_prev_input: [0.0; 2],
            pending_record: false,
            pending_stop: false,
            sync_offset: None,
            last_playing: false,
            merging_oldest_layer: false,
            last_overdub_frame: usize::MAX,
            last_overdub_input: [0.0; MAX_OVERDUB_CHANNELS],
            has_last_overdub_input: false,
            pending_export: None,
            layers_status_countdown: super::live_looper_mix::LAYER_STATUS_INTERVAL_POLLS,
            layers_dirty: false,
            status_pools: crate::status::LooperStatusPools::new(),
            recorded_bpm: 0.0,
            has_redo: false,
            undo_layer_flags: 0,
            embedded_slabs,
        }
    }

    #[inline]
    fn capture_recorded_bpm(&mut self, context: &ProcessContext<'_>) {
        self.recorded_bpm = if context.transport.bpm.is_finite() && context.transport.bpm > 1.0 {
            context.transport.bpm
        } else {
            120.0
        };
    }

    #[inline]
    #[must_use]
    fn transport_bpm_scale(&self, context: &ProcessContext<'_>) -> f32 {
        if context.transport.playing
            && self.quantize > QUANTIZE_THRESHOLD_ACTIVE
            && self.recorded_bpm > 1.0
            && context.transport.bpm.is_finite()
            && context.transport.bpm > 1.0
        {
            context.transport.bpm / self.recorded_bpm
        } else {
            1.0
        }
    }

    fn calculate_sync_offset(&self, context: &ProcessContext<'_>) -> usize {
        let sr = crate::fast_math::sample_rate_f32(context.sample_rate);
        let bpm = if context.transport.bpm.is_finite() && context.transport.bpm > 0.0 {
            context.transport.bpm
        } else {
            FALLBACK_LOOPER_BPM
        };
        let samples_per_beat_q64 = crate::fast_math::samples_per_beat_q64(sr, bpm);
        let (time_sig_num, _) = context
            .transport
            .get_time_signature(context.transport.position);
        let bars = if self.quantize > QUANTIZE_THRESHOLD_8BARS {
            BARS_8
        } else if self.quantize > QUANTIZE_THRESHOLD_4BARS {
            BARS_4
        } else if self.quantize > QUANTIZE_THRESHOLD_2BARS {
            BARS_2
        } else {
            BARS_1
        };
        let spb_q64 = samples_per_beat_q64
            .saturating_mul(i128::from(time_sig_num.max(1)))
            .saturating_mul(i128::from(bars))
            .max(1);
        let current_pos_q64 =
            i128::from(context.transport.position_samples) << crate::fast_math::Q64_SHIFT;
        let rem_q64 = current_pos_q64.rem_euclid(spb_q64);
        let delta_q64 = spb_q64 - rem_q64;
        (delta_q64 >> crate::fast_math::Q64_SHIFT) as usize
    }
    fn update_triggers(
        &mut self,
        record_input: f32,
        play_input: f32,
        context: &ProcessContext<'_>,
        channels: usize,
        buf_len: usize,
    ) {
        let is_recording_now = record_input > TRIGGER_THRESHOLD;
        let is_playing_now = play_input > TRIGGER_THRESHOLD;

        if is_recording_now && self.last_record_trigger <= TRIGGER_THRESHOLD {
            if self.quantize < QUANTIZE_THRESHOLD_ACTIVE {
                if self.loop_length > 0 && self.top_layer_written() {
                    self.advance_overdub_layer();
                }
                self.is_recording = true;
                if self.loop_length == 0 {
                    self.write_cursor = 0;
                } else {
                    self.write_cursor = ((self.read_cursor as usize) * channels) % buf_len;
                }
            } else {
                self.pending_record = true;
                self.pending_stop = false;
                if context.transport.playing {
                    self.sync_offset = Some(self.calculate_sync_offset(context));
                } else {
                    self.sync_offset = Some(0);
                }
            }
        } else if !is_recording_now && self.last_record_trigger > TRIGGER_THRESHOLD {
            if self.quantize < QUANTIZE_THRESHOLD_ACTIVE {
                self.is_recording = false;
                if self.loop_length == 0 {
                    self.loop_length = self.write_cursor / channels;
                    if self.loop_length > 0 {
                        self.capture_recorded_bpm(context);
                        self.is_playing = true;
                    }
                }
                if self.loop_length > 0 {
                    self.layers_dirty = true;
                }
            } else {
                if self.is_recording {
                    self.pending_stop = true;
                }
                self.pending_record = false;
                if context.transport.playing {
                    self.sync_offset = Some(self.calculate_sync_offset(context));
                } else {
                    self.sync_offset = Some(0);
                }
            }
        }

        if is_playing_now && self.last_play_trigger <= TRIGGER_THRESHOLD {
            self.is_playing = true;
        } else if !is_playing_now && self.last_play_trigger > TRIGGER_THRESHOLD {
            self.is_playing = false;
        }

        self.last_record_trigger = record_input;
        self.last_play_trigger = play_input;
    }

    fn sync_transport_read_cursor(&mut self, context: &ProcessContext<'_>, reverse_input: bool) {
        if context.transport.playing
            && self.is_playing
            && self.loop_length > 0
            && self.quantize > QUANTIZE_THRESHOLD_ACTIVE
        {
            let speed_abs = if self.speed.is_finite() {
                self.speed.abs().clamp(0.0, 8.0)
            } else {
                1.0
            };
            let eff_step_q64 = if self.recorded_bpm > 1.0
                && context.transport.bpm.is_finite()
                && context.transport.bpm > 1.0
            {
                crate::fast_math::ratio_f32_to_q64_soft_free(
                    1,
                    speed_abs,
                    context.transport.bpm,
                    1,
                    self.recorded_bpm,
                )
            } else {
                crate::fast_math::ratio_f32_to_q64_soft_free(1, speed_abs, 1.0, 1, 1.0)
            };
            let loop_len_q32 = (self.loop_length as i128) << crate::fast_math::Q32_SHIFT;
            let scaled_q32 = i128::from(context.transport.position_samples)
                .saturating_mul(eff_step_q64 >> crate::fast_math::Q32_SHIFT);
            let wrapped_q32 = scaled_q32.rem_euclid(loop_len_q32) as u64;
            let forward_cursor = crate::fast_math::u64_q32_32_to_f32_soft_free(wrapped_q32);
            let len_f = self.loop_length as f32;
            let mut new_cursor = if reverse_input {
                len_f - 1.0 - forward_cursor
            } else {
                forward_cursor
            };
            if new_cursor < 0.0 {
                new_cursor += len_f;
            }
            if new_cursor >= len_f {
                new_cursor = 0.0;
            }
            self.read_cursor = new_cursor;
        }
        self.last_playing = context.transport.playing;
    }

    fn handle_sync_offset(
        &mut self,
        context: &ProcessContext<'_>,
        channels: usize,
        buf_len: usize,
    ) {
        if let Some(mut offset) = self.sync_offset {
            if context.transport.playing && offset > 0 {
                offset -= 1;
                self.sync_offset = Some(offset);
            }

            if offset == 0 || !context.transport.playing {
                self.sync_offset = None;
                if self.pending_record {
                    if self.loop_length > 0 && self.top_layer_written() {
                        self.advance_overdub_layer();
                    }
                    self.is_recording = true;
                    self.pending_record = false;
                    if self.loop_length == 0 {
                        self.write_cursor = 0;
                    } else {
                        self.write_cursor = ((self.read_cursor as usize) * channels) % buf_len;
                    }
                } else if self.pending_stop {
                    self.is_recording = false;
                    self.pending_stop = false;
                    if self.loop_length == 0 {
                        self.loop_length = self.write_cursor / channels;
                        if self.loop_length > 0 {
                            self.capture_recorded_bpm(context);
                            self.is_playing = true;
                        }
                    }
                    if self.loop_length > 0 {
                        self.layers_dirty = true;
                    }
                }
            }
        }
    }

    #[inline]
    pub(super) const fn clean_finite(v: f32) -> f32 {
        if v.is_finite() { v } else { 0.0 }
    }

    #[inline]
    const fn clean_unit(v: f32) -> f32 {
        if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    fn attenuate_and_merge_loop_frame(
        &mut self,
        frame_pos: usize,
        channels: usize,
        buf_len: usize,
        retention: f32,
    ) {
        let clean_ret = Self::clean_unit(retention);
        let scale = if (clean_ret - 1.0).abs() > 1e-6 {
            clean_ret
        } else {
            1.0
        };
        if let Some(ref mut slabs) = self.embedded_slabs {
            slabs.attenuate_frame(frame_pos, channels, buf_len, scale);
            return;
        }
        let merge_phys = (self.oldest_layer_idx + MAX_LAYERS - 1) % MAX_LAYERS;
        for ch in 0..channels {
            let write_idx = (frame_pos * channels + ch) % buf_len;
            self.base_buffer[write_idx] = Self::clean_finite(self.base_buffer[write_idx]) * scale;
            for layer in &mut self.layers {
                if write_idx < layer.len() {
                    layer[write_idx] = Self::clean_finite(layer[write_idx]) * scale;
                }
            }
            if self.merging_oldest_layer && write_idx < self.layers[merge_phys].len() {
                self.base_buffer[write_idx] +=
                    Self::clean_finite(self.layers[merge_phys][write_idx]);
                self.layers[merge_phys][write_idx] = 0.0;
            }
        }
    }

    fn accumulate_loop_frame(
        &mut self,
        frame_pos: usize,
        channels: usize,
        buf_len: usize,
        samples: &[f32],
        gain: f32,
    ) {
        let clean_gain = Self::clean_unit(gain);
        if clean_gain > 0.0 {
            self.has_redo = false;
            if self.seam_wrap_pending() && self.top_layer_written() {
                self.advance_overdub_layer();
            }
        }
        if let Some(ref mut slabs) = self.embedded_slabs {
            if slabs.accumulate_frame(frame_pos, channels, buf_len, samples, clean_gain) {
                self.set_top_layer_written(true);
            }
            return;
        }
        let phys_idx = (self.oldest_layer_idx + self.active_layers.saturating_sub(1)) % MAX_LAYERS;
        for (ch, &s) in samples.iter().enumerate().take(channels) {
            let delta = Self::clean_finite(s) * clean_gain;
            if !delta.is_finite() {
                continue;
            }
            let write_idx = (frame_pos * channels + ch) % buf_len;
            if write_idx < self.layers[phys_idx].len() {
                self.layers[phys_idx][write_idx] =
                    Self::clean_finite(self.layers[phys_idx][write_idx]) + delta;
                if delta.abs() > 0.0 {
                    self.set_top_layer_written(true);
                }
            } else {
                self.base_buffer[write_idx] =
                    Self::clean_finite(self.base_buffer[write_idx]) + delta;
            }
        }
    }

    fn write_fast_varispeed_frame(
        &mut self,
        in_frame: &[f32],
        (channels, buf_len, loop_len): (usize, usize, usize),
        (speed_abs, is_rev, retention, clean_overdub): (f32, bool, f32, f32),
    ) {
        let safe_cursor = Self::clean_finite(self.read_cursor).max(0.0);
        let c0_q32 = crate::fast_math::f32_to_i64_q32_32_soft_free(safe_cursor);
        let speed_q32 = crate::fast_math::f32_to_i64_q32_32_soft_free(speed_abs);
        let loop_len_i64 = loop_len as i64;
        let capped_ch = channels.min(MAX_OVERDUB_CHANNELS);
        let mut prev_in = [0.0_f32; MAX_OVERDUB_CHANNELS];
        for ch in 0..capped_ch {
            let raw = if self.has_last_overdub_input {
                self.last_overdub_input[ch]
            } else {
                in_frame[ch]
            };
            prev_in[ch] = Self::clean_finite(raw);
        }
        let mut interp = [0.0_f32; MAX_OVERDUB_CHANNELS];

        let (target_end, anchor, steps, first_batch) = if is_rev {
            let end_unwrapped =
                crate::fast_math::q32_ceil_int(c0_q32 - speed_q32 + VARISPEED_BOUNDARY_EPS_Q32);
            let end_f = end_unwrapped.rem_euclid(loop_len_i64) as usize;
            if self.last_overdub_frame == usize::MAX {
                let first =
                    crate::fast_math::q32_floor_int(c0_q32).rem_euclid(loop_len_i64) as usize;
                let cnt = ((first + loop_len - end_f) % loop_len) + 1;
                (end_f, (first + 1) % loop_len, cnt, true)
            } else {
                let cnt = (self.last_overdub_frame + loop_len - end_f) % loop_len;
                (end_f, self.last_overdub_frame, cnt, false)
            }
        } else {
            let end_unwrapped =
                crate::fast_math::q32_floor_int(c0_q32 + speed_q32 - VARISPEED_BOUNDARY_EPS_Q32);
            let end_f = end_unwrapped.rem_euclid(loop_len_i64) as usize;
            if self.last_overdub_frame == usize::MAX {
                let first =
                    crate::fast_math::q32_floor_int(c0_q32).rem_euclid(loop_len_i64) as usize;
                let cnt = ((end_f + loop_len - first) % loop_len) + 1;
                (end_f, (first + loop_len - 1) % loop_len, cnt, true)
            } else {
                let cnt = (end_f + loop_len - self.last_overdub_frame) % loop_len;
                (end_f, self.last_overdub_frame, cnt, false)
            }
        };
        for step_idx in 1..=steps {
            let (f, wrapped_seam) = if is_rev {
                let pf = (anchor + loop_len - ((step_idx - 1) % loop_len)) % loop_len;
                let cf = (anchor + loop_len - (step_idx % loop_len)) % loop_len;
                (cf, pf == 0 && cf == loop_len - 1)
            } else {
                let pf = (anchor + step_idx - 1) % loop_len;
                let cf = (anchor + step_idx) % loop_len;
                (cf, pf == loop_len - 1 && cf == 0)
            };
            if (!first_batch || step_idx > 1) && wrapped_seam {
                self.set_seam_wrap_pending(true);
            }
            let t = (step_idx as f32) / (steps as f32);
            for ch in 0..capped_ch {
                interp[ch] = prev_in[ch] + t * (Self::clean_finite(in_frame[ch]) - prev_in[ch]);
            }
            self.attenuate_and_merge_loop_frame(f, capped_ch, buf_len, retention);
            self.accumulate_loop_frame(f, capped_ch, buf_len, &interp[..capped_ch], clean_overdub);
        }
        if steps > 0 {
            self.last_overdub_frame = target_end;
            self.write_cursor = (target_end * channels) % buf_len;
        }
    }

    fn write_frame(
        &mut self,
        in_frame: &[f32],
        channels: usize,
        buf_len: usize,
        current_overdub: f32,
    ) {
        if self.loop_length == 0 {
            let max_frames = buf_len / channels.max(1);
            if max_frames == 0 {
                return;
            }
            let write_cap = max_frames * channels;
            if self.write_cursor + channels <= write_cap {
                if let Some(ref mut slabs) = self.embedded_slabs {
                    for (ch, &s) in in_frame.iter().enumerate().take(channels) {
                        slabs.write_base_sample(self.write_cursor + ch, Self::clean_finite(s));
                    }
                } else {
                    for (ch, &s) in in_frame.iter().enumerate().take(channels) {
                        self.base_buffer[self.write_cursor + ch] = Self::clean_finite(s);
                    }
                }
                self.write_cursor += channels;
            }
            if self.write_cursor >= write_cap {
                self.loop_length = max_frames;
                self.is_recording = false;
                self.is_playing = true;
                self.write_cursor = 0;
                self.read_cursor = 0.0;
                self.layers_dirty = true;
            }
            return;
        }

        let loop_len = self.loop_length;
        let is_rev = self.reverse.is_finite() && self.reverse > TRIGGER_THRESHOLD;
        let speed_abs = if self.speed.is_finite() {
            self.speed.abs().clamp(0.0, 8.0)
        } else {
            1.0
        };
        let is_varispeed = self.is_playing && ((speed_abs - 1.0).abs() > 1e-4 || is_rev);
        let clean_overdub = Self::clean_unit(current_overdub);
        let retention = (1.0 - Self::clean_unit(self.decay)) * Self::clean_unit(self.feedback);

        if !is_varispeed {
            let frame_pos = (self.write_cursor / channels.max(1)) % loop_len;
            self.attenuate_and_merge_loop_frame(frame_pos, channels, buf_len, retention);
            self.accumulate_loop_frame(frame_pos, channels, buf_len, in_frame, clean_overdub);
            self.last_overdub_frame = frame_pos;
            let wrap_len = loop_len * channels;
            self.write_cursor += channels;
            if self.write_cursor >= wrap_len {
                self.write_cursor = 0;
                self.set_seam_wrap_pending(true);
            } else if self.write_cursor >= buf_len.saturating_sub(channels) {
                self.write_cursor = 0;
            }
        } else if speed_abs <= 1.0 {
            let safe_cursor = Self::clean_finite(self.read_cursor).max(0.0);
            let frame_pos = (safe_cursor as usize) % loop_len;
            if self.last_overdub_frame != frame_pos {
                let wrapped = self.last_overdub_frame != usize::MAX
                    && ((!is_rev && frame_pos < self.last_overdub_frame)
                        || (is_rev && frame_pos > self.last_overdub_frame));
                if wrapped {
                    self.set_seam_wrap_pending(true);
                }
                self.attenuate_and_merge_loop_frame(frame_pos, channels, buf_len, retention);
                self.last_overdub_frame = frame_pos;
            }
            let overdub_gain = clean_overdub * speed_abs.clamp(0.25, 1.0);
            self.accumulate_loop_frame(frame_pos, channels, buf_len, in_frame, overdub_gain);
            self.write_cursor = (frame_pos * channels) % buf_len;
        } else {
            self.write_fast_varispeed_frame(
                in_frame,
                (channels, buf_len, loop_len),
                (speed_abs, is_rev, retention, clean_overdub),
            );
        }

        for (ch, &s) in in_frame
            .iter()
            .enumerate()
            .take(channels.min(MAX_OVERDUB_CHANNELS))
        {
            self.last_overdub_input[ch] = Self::clean_finite(s);
        }
        self.has_last_overdub_input = true;
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        if let Some(v) = value.as_control().filter(|v| v.is_finite()) {
            match name {
                "record" | "record_param" => {
                    self.record = v;
                }
                _ => {}
            }
        }
    }

    pub(super) fn read_sample_at(
        &self,
        cursor: f32,
        ch: usize,
        channels: usize,
        buf_len: usize,
    ) -> f32 {
        let frac = cursor - cursor.fast_floor();
        let idx0 = ((cursor as usize) * channels + ch) % buf_len;
        let idx1 = if self.loop_length > 0 {
            (((cursor as usize + 1) % self.loop_length) * channels + ch) % buf_len
        } else {
            (idx0 + channels) % buf_len
        };

        if let Some(ref slabs) = self.embedded_slabs {
            let (s0, s1) = slabs.read_sample_pair(idx0, idx1, self.layer_mutes);
            let out = s0 + frac * (s1 - s0);
            return if out.is_finite() { out } else { 0.0 };
        }

        let (mut s0, mut s1) = if self.merging_oldest_layer || !self.layer_mutes[0] {
            (self.base_buffer[idx0], self.base_buffer[idx1])
        } else {
            (0.0, 0.0)
        };
        if self.merging_oldest_layer {
            let merge_phys = (self.oldest_layer_idx + MAX_LAYERS - 1) % MAX_LAYERS;
            let merge_layer = &self.layers[merge_phys];
            if idx0 < merge_layer.len() && idx1 < merge_layer.len() {
                s0 += merge_layer[idx0];
                s1 += merge_layer[idx1];
            }
        }
        for i in 0..self.active_layers.min(MAX_OVERDUB_LAYERS) {
            let phys_idx = (self.oldest_layer_idx + i) % MAX_LAYERS;
            let layer = &self.layers[phys_idx];
            let mute_idx = i + 1;
            let muted = self.layer_mutes[mute_idx];
            if !muted && idx0 < layer.len() && idx1 < layer.len() {
                s0 += layer[idx0];
                s1 += layer[idx1];
            }
        }
        let out = s0 + frac * (s1 - s0);
        if out.is_finite() { out } else { 0.0 }
    }

    pub(super) fn read_sample(&self, ch: usize, channels: usize, buf_len: usize) -> f32 {
        self.read_sample_at(self.read_cursor, ch, channels, buf_len)
    }

    fn advance_read_cursor_scaled(&mut self, reverse_input: bool, tempo_scale: f32) {
        if self.loop_length == 0 {
            self.read_cursor = 0.0;
            return;
        }
        let base_speed = if self.speed.is_finite() {
            (self.speed * tempo_scale).clamp(-16.0, 16.0)
        } else {
            1.0
        };
        let speed = if reverse_input {
            -base_speed
        } else {
            base_speed
        };
        if !self.read_cursor.is_finite() {
            self.read_cursor = 0.0;
        }
        self.read_cursor += speed;

        let len_f = self.loop_length as f32;
        if self.read_cursor >= len_f {
            self.read_cursor -= len_f * crate::fast_math::floor_f32(self.read_cursor / len_f);
        } else if self.read_cursor < 0.0 {
            self.read_cursor +=
                len_f * (crate::fast_math::floor_f32((-self.read_cursor) / len_f) + 1.0);
            if self.read_cursor >= len_f {
                self.read_cursor = 0.0;
            }
        }
    }

    fn ensure_std_buffers_allocated(&mut self) {
        if self.embedded_slabs.is_some() {
            return;
        }
        let target_cap = Self::std_capacity_for_rate(self.sample_rate);
        Self::alloc_std_buffer_exact(&mut self.base_buffer, target_cap);
        if self.layers.len() < MAX_LAYERS {
            self.layers.resize_with(MAX_LAYERS, Vec::new);
        }
        for layer in &mut self.layers {
            Self::alloc_std_buffer_exact(layer, target_cap);
        }
        Self::alloc_std_buffer_exact(&mut self.redo_buffer, target_cap);
    }

    pub(crate) fn process(
        &mut self,
        inputs: LiveLooperNodeInputs,
        outputs: &mut LiveLooperNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        self.ensure_std_buffers_allocated();
        self.sample_rate = crate::fast_math::f64_to_f32_soft_free(context.sample_rate);
        let channels = context.channels;
        let buf_len = self.sample_capacity();

        self.mix = inputs.mix.base();
        self.overdub = inputs.overdub.base();
        self.decay = inputs.decay.base();
        self.feedback = inputs.feedback.base();
        self.speed = inputs.speed.base();
        self.reverse = inputs.reverse.base();
        self.quantize = inputs.quantize.base();
        self.low_cut = inputs.low_cut.base();
        self.high_cut = inputs.high_cut.base();
        self.source = inputs.source.base();
        self.record = inputs.record.base();
        self.play = inputs.play.base();

        let mut out_buf = pool.get_audio_buffer_zeroed(frames, channels);
        let proc_frames = frames.min(out_buf.frames());
        let audio_buf = if let Some(mut buf) = inputs.r#in {
            buf.sanitize_non_finite();
            buf.bake_gain();
            if buf.channels() != channels || buf.frames() != proc_frames {
                if buf.buffer.capacity() >= proc_frames * channels {
                    buf.ensure_size(proc_frames, channels);
                    buf
                } else {
                    let mut upmixed = pool.get_audio_buffer_zeroed(proc_frames, channels);
                    let in_ch = buf.channels();
                    if in_ch > 0 && channels > 0 {
                        let (raw_in, dst) = (buf.as_raw(), upmixed.as_raw_mut());
                        for f in 0..proc_frames.min(raw_in.len() / in_ch) {
                            for ch in 0..channels {
                                let src_ch = if in_ch == 1 { 0 } else { ch.min(in_ch - 1) };
                                dst[f * channels + ch] = raw_in[f * in_ch + src_ch];
                            }
                        }
                    }
                    pool.return_audio_buffer(buf);
                    upmixed
                }
            } else {
                buf
            }
        } else {
            pool.get_audio_buffer_zeroed(proc_frames, channels)
        };

        let reverse_active = self.reverse.is_finite() && self.reverse > TRIGGER_THRESHOLD;
        let overdub_mod = inputs.overdub.as_option_slice();
        let mix_mod = inputs.mix.as_option_slice();

        if self.loop_length == 0 {
            self.recorded_bpm = 0.0;
        }
        self.update_triggers(self.record, self.play, context, channels, buf_len);
        if !self.is_recording {
            self.last_overdub_frame = usize::MAX;
            self.has_last_overdub_input = false;
        }
        self.sync_transport_read_cursor(context, reverse_active);
        let tempo_scale = self.transport_bpm_scale(context);

        let (hp_alpha, lp_alpha) = self.compute_filter_alphas();
        let base_mix = if self.mix.is_finite() {
            self.mix.clamp(0.0, 1.0)
        } else {
            DEFAULT_MIX
        };
        let base_od = if self.overdub.is_finite() {
            self.overdub.clamp(0.0, 1.0)
        } else {
            DEFAULT_OVERDUB
        };

        for i in 0..proc_frames {
            self.handle_sync_offset(context, channels, buf_len);
            if !self.is_recording {
                self.last_overdub_frame = usize::MAX;
                self.has_last_overdub_input = false;
            }

            let mod_mix = mix_mod
                .and_then(|raw| raw.get(i).copied())
                .filter(|v| v.is_finite())
                .unwrap_or(0.0);
            let current_mix = (base_mix + mod_mix).clamp(0.0, 1.0);

            let mod_od = overdub_mod
                .and_then(|raw| raw.get(i).copied())
                .filter(|v| v.is_finite())
                .unwrap_or(0.0);
            let current_overdub = (base_od + mod_od).clamp(0.0, 1.0);

            let capped_ch = channels.min(MAX_OVERDUB_CHANNELS);
            let base_idx = i * channels;
            if base_idx + capped_ch > audio_buf.as_raw().len() {
                break;
            }
            let mut in_samples = [0.0_f32; MAX_OVERDUB_CHANNELS];
            let mut loop_samples = [0.0_f32; MAX_OVERDUB_CHANNELS];
            for ch in 0..capped_ch {
                let raw_in = audio_buf.as_raw()[base_idx + ch];
                in_samples[ch] = if raw_in.is_finite() { raw_in } else { 0.0 };
                if self.is_playing && self.loop_length > 0 && buf_len > 0 {
                    let raw_loop = self.read_playback_sample(ch, channels, buf_len, reverse_active);
                    loop_samples[ch] = if raw_loop.is_finite() { raw_loop } else { 0.0 };
                }
            }

            let auto_closed_at_capacity = if self.is_recording && buf_len > 0 && channels > 0 {
                let was_empty = self.loop_length == 0;
                self.write_frame(&in_samples[..capped_ch], channels, buf_len, current_overdub);
                if was_empty && self.loop_length > 0 {
                    self.capture_recorded_bpm(context);
                    true
                } else {
                    false
                }
            } else {
                false
            };

            for ch in 0..capped_ch {
                let idx = base_idx + ch;
                let mixed = in_samples[ch] * (1.0 - current_mix) + loop_samples[ch] * current_mix;
                out_buf.as_raw_mut()[idx] =
                    self.filter_looper_channel(ch, mixed, hp_alpha, lp_alpha);
            }

            if !auto_closed_at_capacity && self.is_playing && self.loop_length > 0 {
                self.advance_read_cursor_scaled(reverse_active, tempo_scale);
            }
        }

        pool.return_audio_buffer(audio_buf);
        outputs.set_out(out_buf, pool);
    }

    /// Downsample the looper's combined audio buffer into a fixed-size
    /// waveform snapshot for the UI.  Uses peak-absolute-value per chunk
    /// so transients are preserved even at high compression ratios.
    pub fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        use crate::status::LOOPER_WAVEFORM_CACHE_LEN;

        if let Some(status) = self.take_priority_status() {
            return Some(status);
        }
        if self.loop_length == 0 {
            return None;
        }

        let total_samples = self.loop_length * super::live_looper_mix::LOOPER_CHANNELS;
        let chunk_size = total_samples / LOOPER_WAVEFORM_CACHE_LEN;
        if chunk_size == 0 {
            return None;
        }
        let mut samples = self.status_pools.waveform.try_checkout()?;
        samples.fill(0.0);

        let cap = self.sample_capacity();
        let valid_len = LOOPER_WAVEFORM_CACHE_LEN.min(total_samples / chunk_size);
        let stride = (chunk_size / 32).max(1);
        for (bin, sample_out) in samples.iter_mut().enumerate().take(valid_len) {
            let start = bin * chunk_size;
            let end = start + chunk_size;
            let mut peak: f32 = 0.0;
            for idx in (start..end).step_by(stride) {
                if idx >= cap {
                    break;
                }
                peak = peak.max(self.mixed_sample(idx).abs());
            }
            *sample_out = peak;
        }

        let playhead = if self.is_playing || self.is_recording {
            let raw_pos = if self.read_cursor.is_finite() {
                self.read_cursor / (self.loop_length as f32)
            } else {
                0.0
            };
            Some(raw_pos.clamp(0.0, 1.0))
        } else {
            None
        };

        Some(crate::status::StatusUpdate::LooperWaveform {
            samples,
            len: valid_len,
            playhead,
        })
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        (self.is_playing
            || self.is_recording
            || self.pending_record
            || self.pending_stop
            || self.record > TRIGGER_THRESHOLD
            || self.play > TRIGGER_THRESHOLD) as u32
    }

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }
}

impl Default for LiveLooperNode {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
