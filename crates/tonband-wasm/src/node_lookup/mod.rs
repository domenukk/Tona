//! Zero-allocation node target lookup, slice audition synthesis, peak/WAV helpers,
//! and note/FX slug parsing for [`WasmAudioRuntime`] (`ML.79`).

use audio_engine::graph::NodeId;
use tonalang::runtime::PunchInFxKind;
use wasm_bindgen::prelude::*;

use crate::{
    TonbandWasmError, WasmAudioRuntime,
    constants::{
        DEFAULT_MIDI_NOTE_C4, DEFAULT_NOTE_OCTAVE, DEFAULT_PEAK_CSV_BUCKETS,
        DEFAULT_PREVIEW_SAMPLE_GAIN, GM_NOTE_CLAP, GM_NOTE_CLOSED_HAT, GM_NOTE_KICK,
        GM_NOTE_LOW_TOM, GM_NOTE_OPEN_HAT, GM_NOTE_RIDE, GM_NOTE_SNARE, MAX_ACTIVE_SLICE_VOICES,
        MAX_MIDI_NOTE_I32, MAX_PREVIEW_SAMPLE_SECS, MAX_SLICE_PITCH_SEMITONES, MAX_SLICE_REPEATS,
        MAX_WAV_DATA_BYTES, MIN_AUDITION_VELOCITY, MIN_NOTE_DURATION_FRAMES,
        MIN_NOTE_DURATION_SECS, MIN_SAMPLE_RATE_HZ, MIN_WAV_SAMPLE_RATE_HZ, NODE_MASTER_BUS_ALIAS,
        NODE_MASTER_FILTER_ALIAS, PCM16_MAX_POSITIVE, PCM16_MIN_MAGNITUDE, SEMITONES_PER_OCTAVE,
        SRC_SUFFIX, TRACK_PREFIX, WAV_FMT_CHUNK_SIZE, WAV_HEADER_BYTES, WAV_PCM_FORMAT_TAG,
        WAV_RIFF_CHUNK_OVERHEAD, WAV16_BITS_PER_SAMPLE, WAV16_BYTES_PER_SAMPLE,
    },
    param_intern::contains_ascii_case_insensitive,
    to_int,
};

const MIN_AUDITION_TAIL_FRAMES: usize = 256;
const AUDITION_TAIL_PAD_FRAMES: usize = 512;
const MAX_SLICE_FADE_FRAMES: usize = 64;
const SLICE_FADE_DIVISOR: usize = 10;
const MIN_PLAYBACK_RATE: f64 = 0.1;

/// Parameters for triggering an in-engine sample slice audition voice.
#[derive(Debug, Clone, Copy)]
pub struct SliceAuditionParams<'a> {
    pub sample_name: &'a str,
    pub slice_index: u32,
    pub slice_count: u32,
    pub start_ratio: f32,
    pub end_ratio: f32,
    pub pitch_semitones: f32,
    pub velocity: f32,
    pub repeat_count: u32,
    pub is_reversed: bool,
}

/// Pre-resolved buffer handle backing an [`AuditionSliceVoice`] with zero RT allocations (`M40.1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditionSampleSource {
    /// Entry in `WasmAudioRuntime::registered_samples` / `AudioRuntime::sample_bank`.
    BankSlot(usize),
    /// Deduplicated `Arc<Vec<f32>>` entry in `WasmAudioRuntime::shared_sample_buffers`.
    SharedBuffer(usize),
    /// Compiled graph `sample_buffers` entry indexed by `PrecomputedRuntimeLookup::graph_samples`.
    GraphSlot(usize),
}

/// Playback role distinguishing chop-studio slice triggers from one-at-a-time browser previews.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SliceVoiceKind {
    /// Polyphonic slice chop trigger from `SamplerChopStudioPanel`.
    ChopAudition,
    /// Non-mutating Sample Browser preview voice (`preview_sample`).
    BrowserPreview,
}

/// Zero-allocation `Copy` in-engine sample slice audition voice used when auditioning slices
/// from `SamplerChopStudioPanel` or previewing samples from the Sample Browser without mutating
/// live `Sampler` track parameters.
#[derive(Debug, Clone, Copy)]
pub struct AuditionSliceVoice {
    pub source: AuditionSampleSource,
    pub kind: SliceVoiceKind,
    pub slice_start: usize,
    pub sub_len: usize,
    pub pos: f64,
    pub rate: f64,
    pub repeats_left: u32,
    pub is_reversed: bool,
    pub gain: f32,
}

/// Computes comma-separated normalized peak amplitudes (`0.0000..1.0000`) across `bucket_count`
/// bins (`64` when `0`) from mono or stereo planar `f32` channels for waveform display.
#[must_use]
#[wasm_bindgen]
pub fn compute_peaks_csv_wasm(ch0: &[f32], ch1: &[f32], bucket_count: usize) -> String {
    let bins = if bucket_count == 0 {
        DEFAULT_PEAK_CSV_BUCKETS
    } else {
        bucket_count
    };
    if ch0.is_empty() {
        return String::new();
    }
    let right = if ch1.len() == ch0.len() { ch1 } else { ch0 };
    let step = (ch0.len() / bins).max(1);
    let mut parts = Vec::with_capacity(bins);
    for b in 0..bins {
        let start = b * step;
        let end = if b + 1 == bins {
            ch0.len()
        } else {
            (start + step).min(ch0.len())
        };
        let mut max_amp = 0.0_f32;
        for i in start..end {
            let a0 = if ch0[i].is_finite() {
                ch0[i].abs()
            } else {
                0.0
            };
            let a1 = if right[i].is_finite() {
                right[i].abs()
            } else {
                0.0
            };
            let amp = a0.max(a1);
            if amp > max_amp {
                max_amp = amp;
            }
        }
        parts.push(format!("{:.4}", max_amp.min(1.0)));
    }
    parts.join(",")
}

/// Encodes planar mono (`ch1` empty) or stereo (`ch1` non-empty) `f32` PCM (`-1.0..=1.0`) into a
/// 16-bit PCM RIFF/WAVE `Uint8Array`.
///
/// Consistent with [`crate::try_encode_flac`], passing a non-empty `ch1` always produces a stereo
/// stream over `ch0.len().max(ch1.len())` frames, padding any missing trailing samples with `0.0`.
#[must_use]
#[wasm_bindgen]
pub fn encode_pcm_to_wav16_wasm(ch0: &[f32], ch1: &[f32], sample_rate: u32) -> Vec<u8> {
    if ch0.is_empty() && ch1.is_empty() {
        return Vec::new();
    }
    let num_channels: u16 = if ch1.is_empty() { 1 } else { 2 };
    let raw_frames = if num_channels == 2 {
        ch0.len().max(ch1.len())
    } else {
        ch0.len()
    };
    let sr = sample_rate.max(MIN_WAV_SAMPLE_RATE_HZ);
    let bytes_per_frame = usize::from(num_channels) * WAV16_BYTES_PER_SAMPLE;
    let max_frames = (MAX_WAV_DATA_BYTES as usize) / bytes_per_frame;
    let num_frames = raw_frames.min(max_frames);
    let data_bytes_usize = num_frames * bytes_per_frame;
    let data_bytes = match u32::try_from(data_bytes_usize) {
        Ok(val) => val,
        Err(_overflow) => MAX_WAV_DATA_BYTES,
    };
    let byte_rate = sr.saturating_mul(u32::from(num_channels) * (WAV16_BYTES_PER_SAMPLE as u32));
    let block_align = num_channels * (WAV16_BYTES_PER_SAMPLE as u16);

    let mut out = Vec::with_capacity(WAV_HEADER_BYTES + data_bytes_usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(WAV_RIFF_CHUNK_OVERHEAD.saturating_add(data_bytes)).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&WAV_FMT_CHUNK_SIZE.to_le_bytes());
    out.extend_from_slice(&WAV_PCM_FORMAT_TAG.to_le_bytes());
    out.extend_from_slice(&num_channels.to_le_bytes());
    out.extend_from_slice(&sr.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&WAV16_BITS_PER_SAMPLE.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..num_frames {
        let s0 = ch0.get(i).copied().unwrap_or(0.0);
        let q0 = to_int(s0, PCM16_MAX_POSITIVE, PCM16_MIN_MAGNITUDE) as i16;
        out.extend_from_slice(&q0.to_le_bytes());
        if num_channels == 2 {
            let s1 = ch1.get(i).copied().unwrap_or(0.0);
            let q1 = to_int(s1, PCM16_MAX_POSITIVE, PCM16_MIN_MAGNITUDE) as i16;
            out.extend_from_slice(&q1.to_le_bytes());
        }
    }
    out
}

impl WasmAudioRuntime {
    pub(crate) fn resolve_return_alias_name<'a>(&self, requested_name: &'a str) -> &'a str {
        if requested_name.eq_ignore_ascii_case("return_a")
            || requested_name.eq_ignore_ascii_case("return_1")
        {
            if self
                .lookup
                .nodes
                .iter()
                .any(|n| n.name.eq_ignore_ascii_case("send_1"))
            {
                return "send_1";
            }
            if self
                .lookup
                .nodes
                .iter()
                .any(|n| n.name.eq_ignore_ascii_case("send_0"))
            {
                return "send_0";
            }
            return "send_1";
        }
        if requested_name.eq_ignore_ascii_case("return_b")
            || requested_name.eq_ignore_ascii_case("return_2")
        {
            if self
                .lookup
                .nodes
                .iter()
                .any(|n| n.name.eq_ignore_ascii_case("send_2"))
            {
                return "send_2";
            }
            if self
                .lookup
                .nodes
                .iter()
                .any(|n| n.name.eq_ignore_ascii_case("send_1"))
            {
                return "send_1";
            }
            return "send_2";
        }
        requested_name
    }

    pub(crate) fn resolve_node_slot_index(&self, requested_name: &str) -> Option<usize> {
        if let Some(fx_node_id) = self.resolve_fx_slot_node_id(requested_name)
            && let Some(pos) = self
                .lookup
                .nodes
                .iter()
                .position(|n| n.node_id == fx_node_id)
        {
            return Some(pos);
        }
        let resolved_name = self.resolve_return_alias_name(requested_name);
        if let Some(exact_idx) = self
            .lookup
            .nodes
            .iter()
            .position(|n| n.name == resolved_name)
        {
            return Some(exact_idx);
        }
        if resolved_name == NODE_MASTER_BUS_ALIAS {
            let target = self.lookup.master_node_id?;
            return self.lookup.nodes.iter().position(|n| n.node_id == target);
        }
        if resolved_name == NODE_MASTER_FILTER_ALIAS {
            let target = self
                .lookup
                .master_filter_node_id
                .or(self.lookup.master_node_id)?;
            return self.lookup.nodes.iter().position(|n| n.node_id == target);
        }
        let stripped = resolved_name
            .strip_prefix(TRACK_PREFIX)
            .unwrap_or(resolved_name);
        if let Some(pos) = self.lookup.nodes.iter().position(|n| {
            n.name == stripped
                || n.name.eq_ignore_ascii_case(resolved_name)
                || n.name.eq_ignore_ascii_case(stripped)
        }) {
            return Some(pos);
        }
        if let Some(base_track) = stripped.strip_suffix(SRC_SUFFIX)
            && !base_track.is_empty()
            && let Some(base_idx) = self
                .lookup
                .nodes
                .iter()
                .position(|n| n.name == base_track || n.name.eq_ignore_ascii_case(base_track))
        {
            if self.lookup.nodes[base_idx].is_generator {
                return Some(base_idx);
            }
            if let Some(gen_idx) = self.lookup.nodes[base_idx].generator_fallback_idx {
                return Some(gen_idx);
            }
            return Some(base_idx);
        }
        None
    }

    #[must_use]
    pub(crate) fn find_exact_generator_node_id(&self, name: &str) -> Option<NodeId> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return None;
        }
        let no_prefix = trimmed.strip_prefix(TRACK_PREFIX).unwrap_or(trimmed);
        let stripped = no_prefix.strip_suffix(SRC_SUFFIX).unwrap_or(no_prefix);
        let slot = self
            .lookup
            .nodes
            .iter()
            .find(|n| n.name == trimmed || n.name == stripped)
            .or_else(|| {
                self.lookup.nodes.iter().find(|n| {
                    n.name.eq_ignore_ascii_case(trimmed) || n.name.eq_ignore_ascii_case(stripped)
                })
            })?;
        if slot.is_generator {
            Some(slot.node_id)
        } else {
            slot.generator_fallback_idx
                .map(|gi| self.lookup.nodes[gi].node_id)
        }
    }

    #[must_use]
    pub(crate) fn find_synth_node_id(&self, waveform: &str) -> Option<NodeId> {
        let trimmed = waveform.trim();
        if let Some(exact_id) = self.find_exact_generator_node_id(trimmed) {
            return Some(exact_id);
        }
        let prefers_sub = contains_ascii_case_insensitive(trimmed, "sine")
            || contains_ascii_case_insensitive(trimmed, "sub");
        if prefers_sub {
            self.lookup
                .default_sub_synth_id
                .or(self.lookup.default_lead_synth_id)
                .or(self.lookup.default_any_melodic_id)
        } else {
            self.lookup
                .default_lead_synth_id
                .or(self.lookup.default_sub_synth_id)
                .or(self.lookup.default_any_melodic_id)
        }
    }

    #[must_use]
    pub(crate) fn find_drum_target_id(&self, drum_type: &str) -> Option<(NodeId, u8)> {
        let midi_note = if contains_ascii_case_insensitive(drum_type, "snare")
            || contains_ascii_case_insensitive(drum_type, "sd")
        {
            GM_NOTE_SNARE
        } else if contains_ascii_case_insensitive(drum_type, "clap")
            || contains_ascii_case_insensitive(drum_type, "cp")
        {
            GM_NOTE_CLAP
        } else if contains_ascii_case_insensitive(drum_type, "open")
            || contains_ascii_case_insensitive(drum_type, "oh")
        {
            GM_NOTE_OPEN_HAT
        } else if contains_ascii_case_insensitive(drum_type, "hat")
            || contains_ascii_case_insensitive(drum_type, "hh")
            || contains_ascii_case_insensitive(drum_type, "ch")
        {
            GM_NOTE_CLOSED_HAT
        } else if contains_ascii_case_insensitive(drum_type, "ride")
            || contains_ascii_case_insensitive(drum_type, "cymbal")
        {
            GM_NOTE_RIDE
        } else if contains_ascii_case_insensitive(drum_type, "perc")
            || contains_ascii_case_insensitive(drum_type, "tom")
        {
            GM_NOTE_LOW_TOM
        } else {
            GM_NOTE_KICK
        };

        if let Some(slot) = self
            .lookup
            .nodes
            .iter()
            .find(|n| n.name == drum_type || n.name.eq_ignore_ascii_case(drum_type))
        {
            if slot.is_drum || slot.is_sampler {
                return Some((slot.node_id, midi_note));
            }
            if let Some(gi) = slot.generator_fallback_idx
                && (self.lookup.nodes[gi].is_drum || self.lookup.nodes[gi].is_sampler)
            {
                return Some((self.lookup.nodes[gi].node_id, midi_note));
            }
        }

        for &(gm, maybe_id) in &self.lookup.drum_targets {
            if gm == midi_note {
                return maybe_id.map(|id| (id, midi_note));
            }
        }
        None
    }

    #[must_use]
    pub(crate) fn find_sampler_node_id(&self, sample_name: &str) -> Option<NodeId> {
        let trimmed = sample_name.trim();
        if trimmed.is_empty() {
            return None;
        }
        let req_clean = trimmed.trim_start_matches('@');
        let req_base = req_clean.rsplit(['/', '\\']).next().unwrap_or(req_clean);

        if let Some(slot) = self
            .lookup
            .nodes
            .iter()
            .find(|n| n.is_sampler && n.name == trimmed)
        {
            return Some(slot.node_id);
        }

        for slot in &self.lookup.nodes {
            if !slot.is_sampler {
                continue;
            }
            if slot.name.eq_ignore_ascii_case(trimmed) {
                return Some(slot.node_id);
            }
            let configured_matches = !slot.sample_path.is_empty()
                && (slot.sample_path.eq_ignore_ascii_case(req_clean)
                    || (!req_base.is_empty()
                        && slot.sample_basename.eq_ignore_ascii_case(req_base)));
            if configured_matches
                && (slot.has_graph_sample || self.resolve_audition_sample_source(trimmed).is_some())
            {
                return Some(slot.node_id);
            }
        }
        None
    }

    #[must_use]
    pub(crate) fn resolve_audition_sample_source(
        &self,
        sample_name: &str,
    ) -> Option<AuditionSampleSource> {
        let trimmed = sample_name.trim();
        if trimmed.is_empty() {
            return None;
        }
        let clean = trimmed.trim_start_matches('@');
        let base = clean.rsplit(['/', '\\']).next().unwrap_or(clean);
        if let Some(slot) = self.alias_sample_slots.iter().find(|slot| {
            slot.key.eq_ignore_ascii_case(trimmed) || slot.key.eq_ignore_ascii_case(clean)
        }) {
            return Some(AuditionSampleSource::SharedBuffer(slot.shared_idx));
        }
        if let Some(idx) = self.registered_samples.iter().position(|slot| {
            slot.key.eq_ignore_ascii_case(trimmed) || slot.key.eq_ignore_ascii_case(clean)
        }) {
            return Some(AuditionSampleSource::BankSlot(idx));
        }
        if let Some(idx) = self.lookup.graph_samples.iter().position(|slot| {
            slot.key.eq_ignore_ascii_case(trimmed) || slot.key.eq_ignore_ascii_case(clean)
        }) {
            return Some(AuditionSampleSource::GraphSlot(idx));
        }
        if !base.is_empty() {
            if let Some(slot) = self
                .alias_sample_slots
                .iter()
                .find(|slot| slot.basename.eq_ignore_ascii_case(base))
            {
                return Some(AuditionSampleSource::SharedBuffer(slot.shared_idx));
            }
            if let Some(idx) = self
                .registered_samples
                .iter()
                .position(|slot| slot.basename.eq_ignore_ascii_case(base))
            {
                return Some(AuditionSampleSource::BankSlot(idx));
            }
            if let Some(idx) = self
                .lookup
                .graph_samples
                .iter()
                .position(|slot| slot.basename.eq_ignore_ascii_case(base))
            {
                return Some(AuditionSampleSource::GraphSlot(idx));
            }
        }
        None
    }

    fn resolve_audition_source_meta(
        &self,
        source: AuditionSampleSource,
    ) -> Option<(usize, usize, f32)> {
        match source {
            AuditionSampleSource::SharedBuffer(shared_idx) => {
                let (_, entry) = self.shared_sample_buffers.get(shared_idx)?;
                Some((entry.pcm.len(), entry.channels, entry.sample_rate))
            }
            AuditionSampleSource::BankSlot(sample_slot_idx) => {
                let key_str = self.registered_samples.get(sample_slot_idx)?.key.as_str();
                let sample_buf = self.runtime.sample_bank.get(key_str)?;
                Some((
                    sample_buf.data.len(),
                    sample_buf.channels,
                    sample_buf.sample_rate,
                ))
            }
            AuditionSampleSource::GraphSlot(graph_slot_idx) => {
                let key_str = self.lookup.graph_samples.get(graph_slot_idx)?.key.as_str();
                let sample_buf = self
                    .runtime
                    .current_graph
                    .as_ref()?
                    .sample_buffers
                    .get(key_str)?;
                Some((
                    sample_buf.data.len(),
                    sample_buf.channels,
                    sample_buf.sample_rate,
                ))
            }
        }
    }

    pub(crate) fn enqueue_preview_sample_voice(
        &mut self,
        sample_name: &str,
        max_duration_sec: f32,
    ) -> bool {
        if !max_duration_sec.is_finite() || max_duration_sec <= 0.0 {
            return false;
        }
        let Some(source) = self.resolve_audition_sample_source(sample_name) else {
            return false;
        };
        let Some((pcm_len, raw_channels, raw_sr)) = self.resolve_audition_source_meta(source)
        else {
            return false;
        };
        let ch = raw_channels.max(1);
        let sample_frames = pcm_len / ch;
        if sample_frames == 0 {
            return false;
        }
        let clamped_sec = max_duration_sec.clamp(MIN_NOTE_DURATION_SECS, MAX_PREVIEW_SAMPLE_SECS);
        let src_sr = f64::from(raw_sr.max(MIN_SAMPLE_RATE_HZ));
        let dst_sr = f64::from(self.sample_rate.max(MIN_SAMPLE_RATE_HZ));
        let rate = src_sr / dst_sr;
        let max_src_frames = ((f64::from(clamped_sec) * src_sr).round() as usize).max(1);
        let sub_len = sample_frames.min(max_src_frames);

        let mut idx = 0;
        while idx < self.active_slice_voices.len() {
            if self.active_slice_voices[idx].kind == SliceVoiceKind::BrowserPreview {
                self.active_slice_voices.swap_remove(idx);
            } else {
                idx += 1;
            }
        }
        if self.active_slice_voices.len() >= MAX_ACTIVE_SLICE_VOICES {
            self.active_slice_voices.remove(0);
        }
        self.active_slice_voices.push(AuditionSliceVoice {
            source,
            kind: SliceVoiceKind::BrowserPreview,
            slice_start: 0,
            sub_len,
            pos: 0.0,
            rate,
            repeats_left: 1,
            is_reversed: false,
            gain: DEFAULT_PREVIEW_SAMPLE_GAIN,
        });
        let total_frames = (((sub_len as f64) / rate.max(MIN_PLAYBACK_RATE)).ceil() as usize)
            .max(MIN_AUDITION_TAIL_FRAMES);
        self.audition_frames_remaining = self
            .audition_frames_remaining
            .max(total_frames + AUDITION_TAIL_PAD_FRAMES);
        true
    }

    pub(crate) fn enqueue_slice_audition_voice(&mut self, params: SliceAuditionParams<'_>) -> bool {
        let Some(source) = self.resolve_audition_sample_source(params.sample_name) else {
            return false;
        };
        let Some((pcm_len, raw_channels, raw_sr)) = self.resolve_audition_source_meta(source)
        else {
            return false;
        };
        let ch = raw_channels.max(1);
        let sample_frames = pcm_len / ch;
        if sample_frames == 0 {
            return false;
        }
        if !params.velocity.is_finite() {
            return false;
        }
        let src_sr = f64::from(raw_sr.max(MIN_SAMPLE_RATE_HZ));
        let dst_sr = f64::from(self.sample_rate.max(MIN_SAMPLE_RATE_HZ));
        let safe_start = if params.start_ratio.is_finite() {
            params.start_ratio.clamp(0.0, 0.99)
        } else {
            0.0
        };
        let min_end = (safe_start + 0.01).min(1.0);
        let safe_end = if params.end_ratio.is_finite() {
            params.end_ratio.clamp(min_end, 1.0)
        } else {
            1.0
        };
        let clamped_start = f64::from(safe_start);
        let clamped_end = f64::from(safe_end);
        let count = params.slice_count.max(1) as usize;
        let idx = (params.slice_index as usize) % count;
        let trim_start = (clamped_start * (sample_frames as f64)).floor() as usize;
        let trim_span =
            (((clamped_end - clamped_start) * (sample_frames as f64)).floor() as usize).max(1);
        let slice_start = trim_start + (idx * trim_span) / count;
        let slice_end = (trim_start + ((idx + 1) * trim_span) / count).min(sample_frames);
        let slice_len = slice_end.saturating_sub(slice_start).max(1);
        let pitch_clamped = if params.pitch_semitones.is_finite() {
            f64::from(
                params
                    .pitch_semitones
                    .clamp(-MAX_SLICE_PITCH_SEMITONES, MAX_SLICE_PITCH_SEMITONES),
            )
        } else {
            0.0
        };
        let rate = (src_sr / dst_sr) * (pitch_clamped / SEMITONES_PER_OCTAVE).exp2();
        let repeats = params.repeat_count.clamp(1, MAX_SLICE_REPEATS);
        let sub_len = (slice_len / (repeats as usize)).max(MIN_NOTE_DURATION_FRAMES);
        if self.active_slice_voices.len() >= MAX_ACTIVE_SLICE_VOICES {
            self.active_slice_voices.remove(0);
        }
        self.active_slice_voices.push(AuditionSliceVoice {
            source,
            kind: SliceVoiceKind::ChopAudition,
            slice_start,
            sub_len,
            pos: 0.0,
            rate,
            repeats_left: repeats,
            is_reversed: params.is_reversed,
            gain: params.velocity.clamp(MIN_AUDITION_VELOCITY, 1.0),
        });
        let total_frames = (((sub_len * (repeats as usize)) as f64 / rate.max(MIN_PLAYBACK_RATE))
            .ceil() as usize)
            .max(MIN_AUDITION_TAIL_FRAMES);
        self.audition_frames_remaining = self
            .audition_frames_remaining
            .max(total_frames + AUDITION_TAIL_PAD_FRAMES);
        true
    }

    pub(crate) fn mix_active_slice_voices(&mut self, left_out: &mut [f32], right_out: &mut [f32]) {
        if self.active_slice_voices.is_empty() {
            return;
        }
        let frames = left_out.len().min(right_out.len());
        let mut v_idx = 0;
        while v_idx < self.active_slice_voices.len() {
            let mut done = false;
            let source = self.active_slice_voices[v_idx].source;
            let resolved_pcm: Option<(&[f32], usize)> = match source {
                AuditionSampleSource::SharedBuffer(shared_idx) => self
                    .shared_sample_buffers
                    .get(shared_idx)
                    .map(|(_, entry)| (entry.pcm.as_slice(), entry.channels.max(1))),
                AuditionSampleSource::BankSlot(slot_idx) => self
                    .registered_samples
                    .get(slot_idx)
                    .and_then(|s| self.runtime.sample_bank.get(s.key.as_str()))
                    .map(|buf| (buf.data.as_slice(), buf.channels.max(1))),
                AuditionSampleSource::GraphSlot(slot_idx) => self
                    .lookup
                    .graph_samples
                    .get(slot_idx)
                    .and_then(|s| {
                        self.runtime
                            .current_graph
                            .as_ref()?
                            .sample_buffers
                            .get(s.key.as_str())
                    })
                    .map(|buf| (buf.data.as_slice(), buf.channels.max(1))),
            };
            let voice = &mut self.active_slice_voices[v_idx];
            if let Some((pcm, ch)) = resolved_pcm {
                let fade_frames =
                    (voice.sub_len / SLICE_FADE_DIVISOR).clamp(1, MAX_SLICE_FADE_FRAMES);
                for i in 0..frames {
                    let idx_offset = voice.pos.floor() as usize;
                    if idx_offset >= voice.sub_len {
                        voice.repeats_left = voice.repeats_left.saturating_sub(1);
                        if voice.repeats_left == 0 {
                            done = true;
                            break;
                        }
                        voice.pos = 0.0;
                    }
                    let rel_idx = (voice.pos.floor() as usize).min(voice.sub_len.saturating_sub(1));
                    let frame_idx = if voice.is_reversed {
                        voice.slice_start + voice.sub_len.saturating_sub(1 + rel_idx)
                    } else {
                        voice.slice_start + rel_idx
                    };
                    let rem = voice.sub_len.saturating_sub(rel_idx);
                    let env = if fade_frames > 1 && rem < fade_frames {
                        (rem as f32) / (fade_frames as f32)
                    } else {
                        1.0
                    };
                    let base = frame_idx * ch;
                    let s_l = pcm.get(base).copied().unwrap_or(0.0);
                    let s_r = pcm.get(base + (ch - 1).min(1)).copied().unwrap_or(s_l);
                    left_out[i] = (left_out[i] + s_l * voice.gain * env).clamp(-1.0, 1.0);
                    right_out[i] = (right_out[i] + s_r * voice.gain * env).clamp(-1.0, 1.0);
                    voice.pos += voice.rate;
                }
            } else {
                done = true;
            }
            if done {
                self.active_slice_voices.swap_remove(v_idx);
            } else {
                v_idx += 1;
            }
        }
    }
}

/// Parses a pitch name such as `"C4"`, `"Eb2"`, or `"F#5"` into a 7-bit MIDI note (`0..=127`).
#[must_use]
pub fn parse_note_name_to_midi(note_name: &str) -> u8 {
    let trimmed = note_name.trim();
    if trimmed.is_empty() {
        return DEFAULT_MIDI_NOTE_C4;
    }
    if trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return match trimmed.parse::<i32>() {
            Ok(midi) => midi.clamp(0, MAX_MIDI_NOTE_I32) as u8,
            Err(_parse_err) => DEFAULT_MIDI_NOTE_C4,
        };
    }
    let bytes = trimmed.as_bytes();
    let base = match bytes[0].to_ascii_uppercase() {
        b'C' => 0_i32,
        b'D' => 2_i32,
        b'E' => 4_i32,
        b'F' => 5_i32,
        b'G' => 7_i32,
        b'A' => 9_i32,
        b'B' => 11_i32,
        _ => return DEFAULT_MIDI_NOTE_C4,
    };
    let mut idx = 1;
    let mut accidental = 0_i32;
    if idx < bytes.len() {
        if bytes[idx] == b'#' {
            accidental = 1;
            idx += 1;
        } else if bytes[idx] == b'b' {
            accidental = -1;
            idx += 1;
        }
    }
    let octave = match trimmed[idx..].parse::<i32>() {
        Ok(oct) => oct,
        Err(_parse_err) => DEFAULT_NOTE_OCTAVE,
    };
    ((octave + 1) * (SEMITONES_PER_OCTAVE as i32) + base + accidental).clamp(0, MAX_MIDI_NOTE_I32)
        as u8
}

/// Parses a momentary punch-in FX slug into a typed [`PunchInFxKind`] with zero heap allocations
/// on valid slugs.
///
/// # Errors
///
/// Returns [`TonbandWasmError::InvalidPunchInSlug`] if `slug` is not recognized.
pub fn try_parse_punch_in_fx_slug(slug: &str) -> Result<PunchInFxKind, TonbandWasmError> {
    let clean = slug.trim().trim_start_matches('#');
    if clean.eq_ignore_ascii_case("stutter16")
        || clean.eq_ignore_ascii_case("stutter_16")
        || clean.eq_ignore_ascii_case("stutter")
    {
        Ok(PunchInFxKind::Stutter16)
    } else if clean.eq_ignore_ascii_case("stutter32") || clean.eq_ignore_ascii_case("stutter_32") {
        Ok(PunchInFxKind::Stutter32)
    } else if clean.eq_ignore_ascii_case("tape_stop") || clean.eq_ignore_ascii_case("tapestop") {
        Ok(PunchInFxKind::TapeStop)
    } else if clean.eq_ignore_ascii_case("spin_up") || clean.eq_ignore_ascii_case("spinup") {
        Ok(PunchInFxKind::SpinUp)
    } else if clean.eq_ignore_ascii_case("dj_filter_lp")
        || clean.eq_ignore_ascii_case("djfilterlp")
        || clean.eq_ignore_ascii_case("lpf")
    {
        Ok(PunchInFxKind::DjFilterLp)
    } else if clean.eq_ignore_ascii_case("dj_filter_hp")
        || clean.eq_ignore_ascii_case("djfilterhp")
        || clean.eq_ignore_ascii_case("hpf")
    {
        Ok(PunchInFxKind::DjFilterHp)
    } else if clean.eq_ignore_ascii_case("space_wash")
        || clean.eq_ignore_ascii_case("spacewash")
        || clean.eq_ignore_ascii_case("wash")
    {
        Ok(PunchInFxKind::SpaceWash)
    } else if clean.eq_ignore_ascii_case("freeze") {
        Ok(PunchInFxKind::Freeze)
    } else if clean.eq_ignore_ascii_case("bit_crush")
        || clean.eq_ignore_ascii_case("bitcrush")
        || clean.eq_ignore_ascii_case("crush")
    {
        Ok(PunchInFxKind::BitCrush)
    } else if clean.eq_ignore_ascii_case("rhythmic_gate")
        || clean.eq_ignore_ascii_case("rhythmicgate")
        || clean.eq_ignore_ascii_case("gate")
    {
        Ok(PunchInFxKind::RhythmicGate)
    } else if clean.eq_ignore_ascii_case("sub_drop") || clean.eq_ignore_ascii_case("subdrop") {
        Ok(PunchInFxKind::SubDrop)
    } else {
        Err(TonbandWasmError::InvalidPunchInSlug(String::from(clean)))
    }
}

/// Parses a momentary punch-in FX slug into a [`PunchInFxKind`].
///
/// # Errors
///
/// Returns an error string if `slug` does not match a known [`PunchInFxKind`] variant.
pub fn parse_punch_in_fx_slug(slug: &str) -> Result<PunchInFxKind, String> {
    try_parse_punch_in_fx_slug(slug).map_err(|err| err.to_string())
}

impl WasmAudioRuntime {
    #[must_use]
    pub(crate) fn resolve_canonical_alias_key(&self, raw_path: &str) -> Option<(&str, usize)> {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() || self.alias_sample_slots.is_empty() {
            return None;
        }
        let clean = trimmed.trim_start_matches('@');
        if let Some(slot) = self
            .alias_sample_slots
            .iter()
            .find(|s| s.key.eq_ignore_ascii_case(trimmed) || s.key.eq_ignore_ascii_case(clean))
        {
            return self
                .shared_sample_buffers
                .get(slot.shared_idx)
                .map(|(_, e)| (e.canonical_key.as_str(), slot.shared_idx));
        }
        let base = clean.rsplit(['/', '\\']).next().unwrap_or(clean);
        if base.is_empty() {
            return None;
        }
        let slot = self
            .alias_sample_slots
            .iter()
            .find(|s| s.basename.eq_ignore_ascii_case(base))?;
        self.shared_sample_buffers
            .get(slot.shared_idx)
            .map(|(_, e)| (e.canonical_key.as_str(), slot.shared_idx))
    }

    pub(crate) fn canonicalize_graph_sample_aliases(
        &self,
        graph: &mut tonalang::types::CompiledGraph,
    ) -> (bool, Vec<(String, String)>) {
        if self.alias_sample_slots.is_empty() {
            return (false, Vec::new());
        }
        let mut changed = false;
        let mut orig_node_samples = Vec::new();
        for (node_name, node_cfg) in &mut graph.nodes {
            for param_key in crate::constants::SAMPLE_PARAM_KEYS {
                let Some(val) = node_cfg.params.get_mut(param_key) else {
                    continue;
                };
                let Some(cur) = val.as_str() else {
                    continue;
                };
                if let Some((canon, _)) = self.resolve_canonical_alias_key(cur) {
                    if orig_node_samples.iter().all(|(n, _)| n != node_name) {
                        orig_node_samples
                            .push((node_name.clone(), String::from(cur.trim_start_matches('@'))));
                    }
                    if cur != canon {
                        *val = serde_json::Value::String(String::from(canon));
                        changed = true;
                    }
                }
            }
        }
        for ev in &mut graph.events {
            if let Some(val) = ev.params.get_mut("sample")
                && let Some(cur) = val.as_str()
                && let Some((canon, _)) = self.resolve_canonical_alias_key(cur)
                && cur != canon
            {
                *val = serde_json::Value::String(String::from(canon));
                changed = true;
            }
        }
        (changed, orig_node_samples)
    }

    pub(crate) fn restore_aliased_lookup_node_paths(&mut self, orig_nodes: &[(String, String)]) {
        for (node_name, orig_path) in orig_nodes {
            if let Some(slot) = self.lookup.nodes.iter_mut().find(|n| &n.name == node_name) {
                let base = orig_path.rsplit(['/', '\\']).next().unwrap_or(orig_path);
                slot.sample_path.clone_from(orig_path);
                slot.sample_basename = String::from(base);
                slot.has_graph_sample = true;
            }
        }
    }

    pub(crate) fn sync_shared_sample_aliases_to_graph(&mut self) {
        use audio_engine::{commands::AudioCommand, graph::GraphMessage};

        use crate::constants::{AUTO_QUANTIZE_MIN_BEAT, SEEK_NOOP_EPSILON_BEATS};

        if self.alias_sample_slots.is_empty() {
            return;
        }
        let existing_orig: Vec<(String, String)> = self
            .lookup
            .nodes
            .iter()
            .filter(|n| !n.sample_path.is_empty())
            .map(|n| (n.name.clone(), n.sample_path.clone()))
            .collect();
        let mut graph_mutated = false;
        let mut orig_from_graph = Vec::new();
        if let Some(mut graph) = self.runtime.current_graph.take() {
            let (changed, orig) = self.canonicalize_graph_sample_aliases(&mut graph);
            graph_mutated = changed;
            orig_from_graph = orig;
            self.runtime.current_graph = Some(graph);
        }
        let canon_keys: Vec<(String, String)> = self
            .alias_sample_slots
            .iter()
            .filter_map(|s| {
                self.shared_sample_buffers
                    .get(s.shared_idx)
                    .map(|(_, e)| (s.key.clone(), e.canonical_key.clone()))
            })
            .collect();
        let rewrite_events = |events: &mut [tonalang::types::ScheduledEvent]| -> bool {
            let mut mutated = false;
            for ev in events {
                let Some(val) = ev.params.get_mut("sample") else {
                    continue;
                };
                let Some(cur) = val.as_str() else {
                    continue;
                };
                let clean = cur.trim().trim_start_matches('@');
                let base = clean.rsplit(['/', '\\']).next().unwrap_or(clean);
                let found = canon_keys
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(cur) || k.eq_ignore_ascii_case(clean))
                    .or_else(|| {
                        canon_keys.iter().find(|(k, _)| {
                            !base.is_empty()
                                && k.rsplit(['/', '\\'])
                                    .next()
                                    .unwrap_or(k)
                                    .eq_ignore_ascii_case(base)
                        })
                    });
                if let Some((_, canon)) = found
                    && cur != canon
                {
                    *val = serde_json::Value::String(canon.clone());
                    mutated = true;
                }
            }
            mutated
        };
        let mut ev_mutated = rewrite_events(&mut self.runtime.sorted_events);
        if let Some((_, ref mut pending_evs, _)) = self.runtime.pending_quantized_events {
            ev_mutated |= rewrite_events(pending_evs);
        }

        if (graph_mutated || ev_mutated)
            && (!self.runtime.is_running || self.runtime.current_beat <= AUTO_QUANTIZE_MIN_BEAT)
            && let Some(reloaded_graph) = self.runtime.current_graph.clone()
        {
            let was_running = self.runtime.is_running;
            let saved_beat = self.runtime.current_beat;
            let saved_bpm = self.runtime.bpm;
            let soloed: Vec<String> = self
                .lookup
                .tracks
                .iter()
                .filter(|t| t.is_soloed)
                .map(|t| t.name.clone())
                .collect();
            let src = self.last_loaded_script.clone();
            self.runtime.load_graph(reloaded_graph, false);
            self.set_bpm(saved_bpm);
            if was_running {
                self.runtime.play();
            }
            if saved_beat > SEEK_NOOP_EPSILON_BEATS {
                self.runtime.seek_to_beat_warm(saved_beat, 0.0);
            }
            self.rebuild_precomputed_lookup(&src);
            self.restore_aliased_lookup_node_paths(&orig_from_graph);
            self.restore_aliased_lookup_node_paths(&existing_orig);
            self.install_track_polarity_nodes(&src);
            for t in &mut self.lookup.tracks {
                if soloed.iter().any(|s| s == &t.name) {
                    t.is_soloed = true;
                }
            }
            if !soloed.is_empty() {
                self.sync_solo_gains_to_graph();
            }
            return;
        }

        let sender = self.runtime.context.command_sender();
        let node_targets: Vec<(usize, NodeId, bool, usize)> = self
            .lookup
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(i, slot)| {
                let (_, shared_idx) = self.resolve_canonical_alias_key(&slot.sample_path)?;
                Some((i, slot.node_id, slot.is_sampler, shared_idx))
            })
            .collect();
        for (slot_i, node_id, is_sampler, shared_idx) in node_targets {
            let Some((_, entry)) = self.shared_sample_buffers.get(shared_idx) else {
                continue;
            };
            self.lookup.nodes[slot_i].has_graph_sample = true;
            let cmd = if is_sampler {
                AudioCommand::SendNodeMessage(
                    node_id,
                    GraphMessage::LoadSample {
                        note: 60,
                        data: std::sync::Arc::clone(&entry.pcm),
                        sample_rate: Some(entry.sample_rate),
                        channels: Some(entry.channels),
                        note_range: Some((0, 127)),
                        velocity_range: None,
                        base_bpm: None,
                        layer: 0,
                    },
                )
            } else {
                AudioCommand::LoadSample {
                    node_id,
                    note: 60,
                    data: std::sync::Arc::clone(&entry.pcm),
                    sample_rate: Some(entry.sample_rate),
                    channels: Some(entry.channels),
                    base_bpm: None,
                    layer: 0,
                }
            };
            if let Err(err) = sender.send(cmd) {
                audio_engine::logging::debug!("sync_shared_sample_aliases_to_graph full: {err:?}");
            }
        }
    }
}

#[cfg(test)]
mod tests;
