//! Multi-voice cluster vocal phrase rendering and post-transform (`vel`/`accent`/`humanize`)
//! finalization for lyric-sung `Voice` tracks (`SPEC.md` §5.1, §6, §14.4).

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
use audio_engine::dsp::vocal_synth::VoiceSynthModel;
use audio_engine::dsp::vocal_synth::{SungSyllableNote, VoiceSynthConfig, synthesize_sung_phrase};
use hashbrown::HashMap;

use super::lyrics::{
    DEFAULT_SUNG_PHRASE_SAMPLE_RATE_HZ, EVENT_LOAD_VOICE_PHRASE, GLIDE_ONSET_HOLD_FRAC,
    KEY_VOICE_ONSET_IDX, KEY_VOICE_PHRASE_ID, KEY_VOICE_VOICE_IDX, LyricClusterVoice,
    LyricNoteOnset, MAX_VOCAL_MIDI, MELISMA_TOKEN, MIN_VOCAL_MIDI,
};
use crate::{
    evaluator::{
        Evaluator,
        constants::{
            DEFAULT_VELOCITY, EVENT_NOTE_ON, PARAM_DECAY, PARAM_DURATION_BEATS, PARAM_NOTE,
            PARAM_SAMPLE, PARAM_SLICE_COUNT, PARAM_VELOCITY,
        },
        harmony_ssot::MIN_LYRIC_STEP_BEATS,
    },
    runtime::SampleBuffer,
};

const FNV1A_PRIME: u64 = 0x0100_0000_01b3;
const ENGINE_VELOCITY_FLOOR: f32 = 0.15;
const POLY_SOFT_LIMIT_KNEE: f32 = 0.90;
const POLY_PEAK_CEILING: f32 = 0.98;
const SECONDS_PER_MINUTE: f64 = 60.0;
const MIN_ACTIVE_PHRASE_BEATS: f64 = 0.25;
const FALLBACK_MIDI_PITCH: f64 = 60.0;
pub(super) const PARAM_VOICE_DURATION_SECS: &str = "voice_duration_secs";
/// Key on `load_voice_phrase` event storing pre-downbeat consonant pre-roll duration in seconds.
pub const PARAM_VOICE_PREROLL_SECS: &str = "voice_preroll_secs";
/// Maximum pre-downbeat consonant pre-roll (`12 * 256 / 48_000 = 0.064 s`, matching `SUBPHRASE_PREROLL_FRAMES`).
const MAX_SECTION_PREROLL_SEC: f32 = 12.0 * 256.0 / 48_000.0;
const NEGATIVE_NUDGE_TOLERANCE_BEATS: f64 = 0.75;
const PREROLL_GUARD_BEATS: f64 = 1.0e-3;
const PARAM_TARGET_NOTE: &str = "target_note";
const SUB_FLOOR_MAX_TAIL_BORROW_SEC: f32 = 0.055;
const SUB_FLOOR_MAX_TAIL_BORROW_FRAC: f32 = 0.30;
const SUB_FLOOR_PREV_CORE_GUARD_SEC: f32 = 0.060;
const SUB_FLOOR_TAIL_RELEASE_SEC: f32 = 0.024;
const SUB_FLOOR_COSINE_XFADE_SEC: f32 = 0.0035;
const GAIN_MATCH_EPS: f32 = 1.0e-5;
const VOICE_URI_PREFIX: &str = "@voice/";
const SUNG_SAMPLE_INFIX: &str = "_sung_";
const HEX_U64_DIGITS: usize = 16;
pub(super) const PARAM_VOICE_TEXT: &str = "voice_text";
pub(super) const PARAM_VOICE_PHRASE_LEGATO: &str = "voice_phrase_legato";
pub(super) const PARAM_VOICE_SYLLABLES: &str = "voice_syllables";
pub(super) const PARAM_VOICE_BASE_MIDI: &str = "voice_base_midi";
pub(super) const PARAM_REFERENCE_PITCH: &str = "reference_pitch";
/// Sentinel (`-1.0`) marking pre-pitched sung phrase buffers that bypass varispeed transposition.
pub(super) const PRE_PITCHED_SENTINEL: f64 = -1.0;
pub(super) const SUNG_DECAY_TAIL_SEC: f64 = 2.0;
pub(super) const MIN_SUNG_DECAY_SEC: f64 = 10.0;
/// Maximum concurrent worker threads spawned for multi-track and multi-section phrase synthesis.
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
const MAX_PARALLEL_PHRASE_JOBS: usize = 4;

/// Pre-lyric `Voice` node state restored when bare notes precede or replace all lyric phrases.
#[derive(Debug, Clone)]
pub struct InitialVoiceNodeState {
    pub root_id: String,
    pub sample: String,
    pub voice_text: Option<String>,
    pub phrase_legato: bool,
    pub voice_syllables: bool,
    pub slice_count: usize,
    pub base_midi: Option<f64>,
    pub duration_secs: Option<f64>,
    pub decay_secs: Option<f64>,
}

/// Stored specification of a lyric-sung `Voice` phrase so final synthesis reflects subsequent
/// `.vel(...)`, `.accent(...)`, `.dynamics(...)`, `.humanize(...)`, and `.nudge(...)` transforms.
#[derive(Debug, Clone)]
pub struct SungVoicePhraseSpec {
    pub lyric_str: String,
    pub syllables: Vec<String>,
    pub nominal_onset_beats: Vec<f64>,
    pub phrase_dur_beats: f64,
    pub bpm_at_eval: f64,
    pub initial_state: Option<InitialVoiceNodeState>,
}

struct PhraseLoadUpdate {
    load_idx: usize,
    buffer_anchor_beat: f64,
    eff_preroll_sec: f64,
    root_id: String,
    sample_name: String,
    lyric_str: String,
    active_phrase_sec: f64,
    phrase_dur_sec: f32,
    is_opening: bool,
}

#[derive(Clone, Copy)]
struct GainSegment {
    start: usize,
    end: usize,
    gain: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct PhraseDedupKey {
    voice_cfg_fp: u64,
    phrase_hash: u64,
    preroll_bits: u64,
    active_dur_bits: u64,
}

struct PendingPhraseSynthJob {
    sample_name: String,
    cfg: VoiceSynthConfig,
    lane_notes: Vec<Vec<SungSyllableNote>>,
    onsets: Vec<LyricNoteOnset>,
    sec_per_beat: f32,
    phrase_dur_sec: f32,
}

struct CollectedPhraseOnsets {
    syllables: Vec<String>,
    onsets: Vec<LyricNoteOnset>,
    first_note_beat: f64,
    last_note_end_beat: f64,
    owned_event_indices: hashbrown::HashSet<usize>,
}

#[inline]
fn insert_param(
    params: &mut HashMap<String, serde_json::Value>,
    key: &str,
    val: impl Into<serde_json::Value>,
) {
    params.insert(key.to_string(), val.into());
}

#[inline]
fn param_f64(params: &HashMap<String, serde_json::Value>, key: &str) -> Option<f64> {
    params.get(key).and_then(serde_json::Value::as_f64)
}

#[inline]
fn param_str<'a>(params: &'a HashMap<String, serde_json::Value>, key: &str) -> Option<&'a str> {
    params.get(key).and_then(serde_json::Value::as_str)
}

#[inline]
fn param_u64(params: &HashMap<String, serde_json::Value>, key: &str) -> Option<u64> {
    params.get(key).and_then(serde_json::Value::as_u64)
}

#[inline]
fn fnv_mix(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash ^= u64::from(b);
        *hash = hash.wrapping_mul(FNV1A_PRIME);
    }
}

#[inline]
#[must_use]
fn soft_limit_poly_sample(sample: f32) -> f32 {
    const HEADROOM: f32 = POLY_PEAK_CEILING - POLY_SOFT_LIMIT_KNEE;
    if !sample.is_finite() {
        return 0.0;
    }
    let abs_s = sample.abs();
    if abs_s <= POLY_SOFT_LIMIT_KNEE {
        return sample;
    }
    let compressed =
        POLY_SOFT_LIMIT_KNEE + HEADROOM * libm::tanhf((abs_s - POLY_SOFT_LIMIT_KNEE) / HEADROOM);
    libm::copysignf(compressed, sample)
}

#[inline]
fn fnv_mix_framed_str(hash: &mut u64, value: &str) {
    fnv_mix(hash, &(value.len() as u64).to_le_bytes());
    fnv_mix(hash, value.as_bytes());
}

#[must_use]
pub(super) fn hash_sung_phrase_request(
    cfg: &VoiceSynthConfig,
    syllables: &[String],
    note_onsets: &[LyricNoteOnset],
    sec_per_beat: f32,
    phrase_dur_sec: f32,
) -> u64 {
    let mut h = cfg.content_fingerprint();
    fnv_mix(&mut h, &sec_per_beat.to_bits().to_le_bytes());
    fnv_mix(&mut h, &phrase_dur_sec.to_bits().to_le_bytes());
    fnv_mix(&mut h, &(syllables.len() as u64).to_le_bytes());
    for (syl, onset) in syllables.iter().zip(note_onsets.iter()) {
        fnv_mix_framed_str(&mut h, syl);
        fnv_mix(&mut h, &onset.start_beat.to_bits().to_le_bytes());
        fnv_mix(&mut h, &onset.duration_beats.to_bits().to_le_bytes());
        fnv_mix(&mut h, &(onset.voices.len() as u32).to_le_bytes());
        for voice in &onset.voices {
            const NO_SLIDE_TAG: u8 = 0;
            const HAS_SLIDE_TAG: u8 = 1;
            fnv_mix(&mut h, &[voice.start_midi]);
            match voice.slide_target_midi {
                Some(target) => fnv_mix(&mut h, &[HAS_SLIDE_TAG, target]),
                None => fnv_mix(&mut h, &[NO_SLIDE_TAG]),
            }
            fnv_mix(&mut h, &voice.velocity.to_bits().to_le_bytes());
        }
    }
    h
}

#[must_use]
fn build_lane_sung_notes(
    syllables: &[String],
    note_onsets: &[LyricNoteOnset],
    voice_lane: usize,
    sec_per_beat: f32,
) -> Vec<SungSyllableNote> {
    let mut sung_notes = Vec::with_capacity(syllables.len() * 2);
    for (syl, onset) in syllables.iter().zip(note_onsets.iter()) {
        let Some(voice) = onset.voices.get(voice_lane) else {
            continue;
        };
        let start_sec = (onset.start_beat as f32) * sec_per_beat;
        let total_dur_sec = (onset.duration_beats as f32) * sec_per_beat;
        let velocity = (voice.velocity as f32).clamp(0.0, 1.0);
        let mk = |text, midi_note, s, duration_sec| SungSyllableNote {
            text,
            midi_note,
            start_sec: s,
            duration_sec,
            velocity,
        };
        if let Some(target_midi) = voice.slide_target_midi.filter(|&t| t != voice.start_midi) {
            let hold_sec = total_dur_sec * GLIDE_ONSET_HOLD_FRAC;
            let tail_sec =
                (total_dur_sec - hold_sec).max((MIN_LYRIC_STEP_BEATS as f32) * sec_per_beat);
            sung_notes.push(mk(syl.clone(), voice.start_midi, start_sec, hold_sec));
            sung_notes.push(mk(
                MELISMA_TOKEN.to_string(),
                target_midi,
                start_sec + hold_sec,
                tail_sec,
            ));
        } else {
            sung_notes.push(mk(syl.clone(), voice.start_midi, start_sec, total_dur_sec));
        }
    }
    sung_notes
}

#[inline]
fn push_merged_gain_segment(segments: &mut Vec<GainSegment>, start: usize, end: usize, gain: f32) {
    if end <= start {
        return;
    }
    if let Some(prev) = segments.last_mut()
        && prev.end == start
        && (prev.gain - gain).abs() <= GAIN_MATCH_EPS
    {
        prev.end = end;
    } else {
        segments.push(GainSegment { start, end, gain });
    }
}

fn scale_pcm_range(pcm: &mut [f32], ch: usize, start: usize, end: usize, gain: f32) {
    if end > start && (gain - 1.0).abs() > GAIN_MATCH_EPS {
        for s in &mut pcm[start * ch..end * ch] {
            *s *= gain;
        }
    }
}

fn apply_cosine_gain_ramp(pcm: &mut [f32], ch: usize, range: (usize, usize), gains: (f32, f32)) {
    let ramp_len = range.1.saturating_sub(range.0);
    if ramp_len == 0 {
        return;
    }
    let (inv_len, delta) = (1.0 / (ramp_len as f32), gains.1 - gains.0);
    for step in 0..ramp_len {
        let alpha =
            0.5 * (1.0 - libm::cosf(core::f32::consts::PI * ((step as f32) + 0.5) * inv_len));
        let gain = gains.0 + delta * alpha;
        let base = (range.0 + step) * ch;
        for s in &mut pcm[base..base + ch] {
            *s *= gain;
        }
    }
}

fn build_sub_floor_gain_segments(
    note_onsets: &[LyricNoteOnset],
    voice_lane: usize,
    sec_per_beat: f32,
    sample_rate: f32,
    total_frames: usize,
) -> Vec<GainSegment> {
    let mut notes: Vec<(f32, f32, f32)> = Vec::with_capacity(note_onsets.len());
    let mut has_sub_floor = false;
    for onset in note_onsets {
        let Some(voice) = onset.voices.get(voice_lane) else {
            continue;
        };
        let vel = (voice.velocity as f32).max(0.0);
        let gain = if vel < ENGINE_VELOCITY_FLOOR {
            has_sub_floor = true;
            (vel / ENGINE_VELOCITY_FLOOR).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let start_sec = ((onset.start_beat as f32) * sec_per_beat).max(0.0);
        let end_sec =
            (((onset.start_beat + onset.duration_beats) as f32) * sec_per_beat).max(start_sec);
        notes.push((start_sec, end_sec, gain));
    }
    if !has_sub_floor || notes.is_empty() {
        return Vec::new();
    }
    notes.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut eff_starts = Vec::with_capacity(notes.len());
    for idx in 0..notes.len() {
        let (start_sec, _, gain) = notes[idx];
        let prev_end_sec = if idx == 0 {
            0.0
        } else {
            notes[idx - 1].1.min(start_sec)
        };
        let gap_sec = (start_sec - prev_end_sec).max(0.0);
        let silence_lead_sec = gap_sec.min(MAX_SECTION_PREROLL_SEC);
        let tail_borrow_sec = if idx > 0 {
            let prev_dur = (notes[idx - 1].1 - notes[idx - 1].0).max(0.0);
            let spare = (prev_dur - SUB_FLOOR_PREV_CORE_GUARD_SEC).max(0.0);
            let rem = (SUB_FLOOR_MAX_TAIL_BORROW_SEC - silence_lead_sec).max(0.0);
            rem.min(prev_dur * SUB_FLOOR_MAX_TAIL_BORROW_FRAC)
                .min(spare)
        } else {
            0.0
        };
        let lead_start_sec = (start_sec - silence_lead_sec - tail_borrow_sec).max(0.0);
        let frame = if idx == 0
            && gain < 1.0 - GAIN_MATCH_EPS
            && gap_sec <= MAX_SECTION_PREROLL_SEC + 1.0e-4
        {
            0
        } else {
            (libm::roundf(lead_start_sec * sample_rate) as usize).min(total_frames)
        };
        eff_starts.push(frame);
    }

    let release_pad_frames = libm::roundf(SUB_FLOOR_TAIL_RELEASE_SEC * sample_rate) as usize;
    let mut segments = Vec::with_capacity(notes.len() * 2 + 1);
    let mut cursor = 0usize;
    for idx in 0..notes.len() {
        let seg_start = eff_starts[idx].max(cursor).min(total_frames);
        push_merged_gain_segment(&mut segments, cursor, seg_start, 1.0);
        let next_limit = eff_starts.get(idx + 1).copied().unwrap_or(total_frames);
        let raw_end = (libm::roundf(notes[idx].1 * sample_rate) as usize).min(total_frames);
        let gain = notes[idx].2;
        let seg_end = if raw_end >= next_limit {
            next_limit.max(seg_start)
        } else if gain < 1.0 - GAIN_MATCH_EPS {
            (raw_end + release_pad_frames.min(next_limit - raw_end)).max(seg_start)
        } else {
            raw_end.max(seg_start)
        };
        push_merged_gain_segment(&mut segments, seg_start, seg_end, gain);
        cursor = seg_end;
    }
    push_merged_gain_segment(&mut segments, cursor, total_frames, 1.0);
    segments
}

fn apply_sub_floor_velocity_scaling(
    pcm: &mut [f32],
    channels: usize,
    sample_rate: f32,
    note_onsets: &[LyricNoteOnset],
    voice_lane: usize,
    sec_per_beat: f32,
) {
    let ch = channels.max(1);
    let total_frames = pcm.len() / ch;
    if total_frames == 0 || sample_rate <= 1.0 {
        return;
    }
    let segments = build_sub_floor_gain_segments(
        note_onsets,
        voice_lane,
        sec_per_beat,
        sample_rate,
        total_frames,
    );
    if segments.is_empty() {
        return;
    }
    if let [only] = segments.as_slice() {
        scale_pcm_range(pcm, ch, only.start, only.end, only.gain);
        return;
    }

    let xfade_frames = (libm::roundf(SUB_FLOOR_COSINE_XFADE_SEC * sample_rate) as usize).max(2);
    let half_l = xfade_frames / 2;
    let half_r = xfade_frames - half_l;
    let boundary_count = segments.len() - 1;
    let ramps: Vec<(usize, usize)> = (0..boundary_count)
        .map(|b_idx| {
            let (prev, next) = (segments[b_idx], segments[b_idx + 1]);
            let (p_len, n_len) = (
                prev.end.saturating_sub(prev.start),
                next.end.saturating_sub(next.start),
            );
            let p_cap = if b_idx == 0 { p_len } else { p_len / 2 };
            let n_cap = if b_idx + 1 == boundary_count {
                n_len
            } else {
                n_len / 2
            };
            (prev.end - half_l.min(p_cap), next.start + half_r.min(n_cap))
        })
        .collect();

    for (seg_idx, seg) in segments.iter().enumerate() {
        let steady_start = if seg_idx == 0 {
            seg.start
        } else {
            ramps[seg_idx - 1].1
        };
        let steady_end = if seg_idx == boundary_count {
            seg.end
        } else {
            ramps[seg_idx].0
        };
        scale_pcm_range(pcm, ch, steady_start, steady_end, seg.gain);
        if let Some(&ramp) = ramps.get(seg_idx) {
            apply_cosine_gain_ramp(pcm, ch, ramp, (seg.gain, segments[seg_idx + 1].gain));
        }
    }
}

#[must_use]
fn prepare_phrase_lane_notes(
    syllables: &[String],
    note_onsets: &[LyricNoteOnset],
    sec_per_beat: f32,
) -> Vec<Vec<SungSyllableNote>> {
    let max_voices = note_onsets
        .iter()
        .map(|o| o.voices.len())
        .max()
        .unwrap_or(1)
        .max(1);
    (0..max_voices)
        .map(|lane| build_lane_sung_notes(syllables, note_onsets, lane, sec_per_beat))
        .collect()
}

#[must_use]
fn render_scaled_lane(
    job: &PendingPhraseSynthJob,
    lane: usize,
    notes: &[SungSyllableNote],
) -> (Vec<f32>, f32, usize) {
    let mut out = synthesize_sung_phrase(
        &job.cfg,
        notes,
        job.phrase_dur_sec,
        DEFAULT_SUNG_PHRASE_SAMPLE_RATE_HZ,
    );
    apply_sub_floor_velocity_scaling(
        &mut out.pcm,
        out.channels,
        out.sample_rate,
        &job.onsets,
        lane,
        job.sec_per_beat,
    );
    (out.pcm, out.sample_rate, out.channels)
}

/// Synthesizes a mono or polyphonic (`<C4 E4 G4>`) sung vocal phrase into a [`SampleBuffer`].
#[must_use]
fn synthesize_phrase_job_buffer(job: &PendingPhraseSynthJob) -> SampleBuffer {
    let (data, sample_rate, channels) = if let [single_lane] = job.lane_notes.as_slice() {
        render_scaled_lane(job, 0, single_lane)
    } else {
        let voice_scale = 1.0 / libm::sqrtf(job.lane_notes.len().max(1) as f32);
        let mut mixed_pcm: Vec<f32> = Vec::new();
        let (mut sample_rate, mut channels) = (DEFAULT_SUNG_PHRASE_SAMPLE_RATE_HZ, 2usize);
        for (lane, notes) in job
            .lane_notes
            .iter()
            .enumerate()
            .filter(|(_, n)| !n.is_empty())
        {
            let (pcm, sr, ch) = render_scaled_lane(job, lane, notes);
            (sample_rate, channels) = (sr, ch);
            if mixed_pcm.is_empty() {
                mixed_pcm = vec![0.0_f32; pcm.len()];
            }
            for (dst, &src) in mixed_pcm.iter_mut().zip(&pcm) {
                *dst += src * voice_scale;
            }
        }
        for s in &mut mixed_pcm {
            *s = soft_limit_poly_sample(*s);
        }
        (mixed_pcm, sample_rate, channels)
    };
    SampleBuffer {
        data,
        sample_rate,
        channels,
        slices: Vec::new(),
    }
}

#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
#[inline]
fn estimated_job_work(job: &PendingPhraseSynthJob) -> (bool, f32) {
    let is_neural = !matches!(job.cfg.model, VoiceSynthModel::Formant);
    let lanes = job
        .lane_notes
        .iter()
        .filter(|n| !n.is_empty())
        .count()
        .max(1);
    (is_neural, job.phrase_dur_sec.max(0.0) * (lanes as f32))
}

/// Executes deduplicated phrase synthesis jobs inline for `<= 1` job (or `wasm32`/`no_std`) and
/// across an LPT-ordered scoped thread pool otherwise, always returning results in `0..len` order.
#[must_use]
fn execute_phrase_synth_jobs(
    pending_jobs: Vec<PendingPhraseSynthJob>,
) -> Vec<(String, SampleBuffer)> {
    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    if pending_jobs.len() >= 2 {
        let hw_threads = match std::thread::available_parallelism() {
            Ok(n) => n.get(),
            Err(err) => {
                tracing::debug!("available_parallelism unavailable; running inline: {err}");
                1
            }
        };
        let worker_count = pending_jobs
            .len()
            .min(MAX_PARALLEL_PHRASE_JOBS)
            .min(hw_threads);
        if worker_count >= 2 {
            return run_phrase_jobs_scoped(pending_jobs, worker_count);
        }
    }
    pending_jobs
        .into_iter()
        .map(|job| {
            let buf = synthesize_phrase_job_buffer(&job);
            (job.sample_name, buf)
        })
        .collect()
}

#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
#[must_use]
fn run_phrase_jobs_scoped(
    pending_jobs: Vec<PendingPhraseSynthJob>,
    worker_count: usize,
) -> Vec<(String, SampleBuffer)> {
    use core::sync::atomic::{AtomicUsize, Ordering};

    let job_count = pending_jobs.len();
    let mut lpt_order: Vec<usize> = (0..job_count).collect();
    lpt_order.sort_by(|&a, &b| {
        let (na, wa) = estimated_job_work(&pending_jobs[a]);
        let (nb, wb) = estimated_job_work(&pending_jobs[b]);
        nb.cmp(&na)
            .then_with(|| wb.total_cmp(&wa))
            .then_with(|| a.cmp(&b))
    });

    let mut init_slots: Vec<Option<SampleBuffer>> = Vec::with_capacity(job_count);
    init_slots.resize_with(job_count, || None);
    let slots = std::sync::Mutex::new(init_slots);
    let next_idx = AtomicUsize::new(0);
    let (jobs_ref, order_ref, slots_ref, next_ref) = (&pending_jobs, &lpt_order, &slots, &next_idx);

    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..worker_count)
            .map(|_| {
                scope.spawn(move || {
                    while let Some(&job_idx) =
                        order_ref.get(next_ref.fetch_add(1, Ordering::Relaxed))
                    {
                        let buf = synthesize_phrase_job_buffer(&jobs_ref[job_idx]);
                        match slots_ref.lock() {
                            Ok(mut guard) => guard[job_idx] = Some(buf),
                            Err(p) => {
                                tracing::warn!("phrase synth slot mutex poisoned: {p}");
                                p.into_inner()[job_idx] = Some(buf);
                            }
                        }
                    }
                })
            })
            .collect();
        for handle in handles {
            if let Err(payload) = handle.join() {
                std::panic::resume_unwind(payload);
            }
        }
    });

    let completed = slots.into_inner().unwrap_or_else(|p| {
        tracing::warn!("phrase synth result mutex poisoned: {p}");
        p.into_inner()
    });
    pending_jobs
        .into_iter()
        .zip(completed)
        .map(|(job, slot)| {
            let buf = slot.unwrap_or_else(|| synthesize_phrase_job_buffer(&job));
            (job.sample_name, buf)
        })
        .collect()
}

#[must_use]
fn is_live_initial_voice_alias(key: &str, live_voice_keys: &hashbrown::HashSet<String>) -> bool {
    if !key.starts_with(VOICE_URI_PREFIX) || key.contains(SUNG_SAMPLE_INFIX) {
        return false;
    }
    live_voice_keys.iter().any(|live| {
        live.strip_prefix(key)
            .and_then(|rest| rest.strip_prefix('_'))
            .is_some_and(|suffix| {
                suffix.len() == HEX_U64_DIGITS && suffix.bytes().all(|b| b.is_ascii_hexdigit())
            })
    })
}

impl Evaluator {
    /// Synthesizes all scheduled lyric-sung `Voice` phrase buffers once from the final `note_on`
    /// events so section-level `.vel(...)`, `.accent(...)`, `.dynamics(...)`, `.humanize(...)`,
    /// `.nudge(...)`, arrangement clip gains, and pre-downbeat consonant pre-roll take full
    /// acoustic effect without throwaway double-synthesis, then materializes any remaining live
    /// non-sung `Voice` default samples and prunes orphaned `@voice/*` buffers.
    pub(crate) fn finalize_sung_voice_phrases(&mut self) {
        if !self.sung_voice_phrases.is_empty() {
            self.render_and_bind_sung_phrases();
        }
        self.materialize_deferred_initial_voice_samples();
        self.prune_orphaned_voice_buffers();
        self.strip_internal_voice_event_keys();
    }

    fn render_and_bind_sung_phrases(&mut self) {
        // Stage 1 (serial, deterministic): collect load updates, dead loads, restored roots, and unique jobs.
        let mut load_by_root: HashMap<String, Vec<(f64, usize, u64)>> = HashMap::new();
        for (idx, ev) in self.events.iter().enumerate() {
            if ev.event_type == EVENT_LOAD_VOICE_PHRASE
                && let Some(pid) = param_u64(&ev.params, KEY_VOICE_PHRASE_ID)
            {
                load_by_root.entry(ev.target_id.clone()).or_default().push((
                    ev.time_in_beats,
                    idx,
                    pid,
                ));
            }
        }
        for instances in load_by_root.values_mut() {
            instances.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        }
        let mut sorted_roots: Vec<String> = load_by_root.keys().cloned().collect();
        sorted_roots.sort_unstable();

        let mut updates: Vec<PhraseLoadUpdate> = Vec::new();
        let mut dead_load_indices: hashbrown::HashSet<usize> = hashbrown::HashSet::new();
        let mut restored_roots: Vec<(String, Option<InitialVoiceNodeState>)> = Vec::new();
        let mut rendered_by_key: HashMap<PhraseDedupKey, String> = HashMap::new();
        let mut pending_jobs: Vec<PendingPhraseSynthJob> = Vec::new();

        for root_id in &sorted_roots {
            let Some(instances) = load_by_root.get(root_id) else {
                continue;
            };
            let mut found_live_instance = false;
            let mut has_opening_instance = false;
            let mut root_initial: Option<InitialVoiceNodeState> = None;

            for (inst_pos, &(load_beat, load_idx, phrase_id)) in instances.iter().enumerate() {
                let Some(spec) = self.sung_voice_phrases.get(&phrase_id).cloned() else {
                    dead_load_indices.insert(load_idx);
                    continue;
                };
                if root_initial.is_none() {
                    root_initial.clone_from(&spec.initial_state);
                }
                let same_pid_loads: Vec<(usize, f64)> = instances
                    .iter()
                    .enumerate()
                    .filter_map(|(pos, &(b, _, pid))| (pid == phrase_id).then_some((pos, b)))
                    .collect();

                let Some(CollectedPhraseOnsets {
                    syllables: eff_syllables,
                    onsets: mut eff_onsets,
                    first_note_beat,
                    last_note_end_beat,
                    owned_event_indices,
                }) = self.collect_final_phrase_onsets(
                    root_id,
                    phrase_id,
                    inst_pos,
                    load_beat,
                    &same_pid_loads,
                    &spec,
                )
                else {
                    dead_load_indices.insert(load_idx);
                    continue;
                };

                let sec_per_beat = (SECONDS_PER_MINUTE / spec.bpm_at_eval.max(1.0)) as f32;
                let mut has_prior_non_phrase_note = false;
                let prev_busy_end_beat = self
                    .events
                    .iter()
                    .enumerate()
                    .filter(|&(ev_idx, ev)| {
                        !owned_event_indices.contains(&ev_idx)
                            && ev.target_id == *root_id
                            && matches!(
                                ev.event_type.as_str(),
                                EVENT_NOTE_ON | "play_chord" | "chords"
                            )
                            && ev.time_in_beats < first_note_beat - 1.0e-6
                    })
                    .map(|(_, ev)| {
                        if !ev.params.contains_key(KEY_VOICE_PHRASE_ID) {
                            has_prior_non_phrase_note = true;
                        }
                        let dur = param_f64(&ev.params, PARAM_DURATION_BEATS)
                            .unwrap_or(MIN_ACTIVE_PHRASE_BEATS)
                            .max(0.0);
                        ev.time_in_beats + dur
                    })
                    .fold(0.0_f64, f64::max);
                let silent_gap_beats =
                    (first_note_beat - prev_busy_end_beat - PREROLL_GUARD_BEATS).max(0.0);
                let preroll_sec =
                    ((silent_gap_beats as f32) * sec_per_beat).min(MAX_SECTION_PREROLL_SEC);
                let buffer_anchor_beat =
                    (first_note_beat - f64::from(preroll_sec / sec_per_beat)).max(0.0);
                let eff_preroll_beats = (first_note_beat - buffer_anchor_beat).max(0.0);
                let eff_preroll_sec = f64::from((eff_preroll_beats as f32) * sec_per_beat);
                if eff_preroll_beats > 0.0 {
                    for onset in &mut eff_onsets {
                        onset.start_beat += eff_preroll_beats;
                    }
                }

                let active_beats =
                    (last_note_end_beat - buffer_anchor_beat).max(MIN_ACTIVE_PHRASE_BEATS);
                let min_buf_beats = (spec.phrase_dur_beats
                    - (first_note_beat - load_beat).max(0.0))
                .max(MIN_ACTIVE_PHRASE_BEATS)
                    + eff_preroll_beats;
                let max_onset_end = eff_onsets
                    .iter()
                    .map(|o| o.start_beat + o.duration_beats)
                    .fold(min_buf_beats, f64::max);
                let phrase_dur_sec = (max_onset_end as f32) * sec_per_beat;
                let active_phrase_sec = f64::from((active_beats as f32) * sec_per_beat);

                let mut cfg = self
                    .voice_configs
                    .get(root_id)
                    .cloned()
                    .unwrap_or_else(|| self.reconstruct_voice_synth_config(root_id));
                cfg.text.clone_from(&spec.lyric_str);
                if !Self::is_voice_model_installed(cfg.model) {
                    continue;
                }

                let voice_cfg_fp = cfg.content_fingerprint();
                let phrase_hash = hash_sung_phrase_request(
                    &cfg,
                    &eff_syllables,
                    &eff_onsets,
                    sec_per_beat,
                    phrase_dur_sec,
                );
                let dedup_key = PhraseDedupKey {
                    voice_cfg_fp,
                    phrase_hash,
                    preroll_bits: eff_preroll_sec.to_bits(),
                    active_dur_bits: active_phrase_sec.to_bits(),
                };
                let sample_name = if let Some(existing) = rendered_by_key.get(&dedup_key) {
                    existing.clone()
                } else {
                    let offset_bits = buffer_anchor_beat.to_bits();
                    let fresh_name = format!(
                        "{VOICE_URI_PREFIX}{root_id}{SUNG_SAMPLE_INFIX}{offset_bits:016x}_{phrase_hash:016x}"
                    );
                    let lane_notes =
                        prepare_phrase_lane_notes(&eff_syllables, &eff_onsets, sec_per_beat);
                    pending_jobs.push(PendingPhraseSynthJob {
                        sample_name: fresh_name.clone(),
                        cfg,
                        lane_notes,
                        onsets: eff_onsets,
                        sec_per_beat,
                        phrase_dur_sec,
                    });
                    rendered_by_key.insert(dedup_key, fresh_name.clone());
                    fresh_name
                };

                let is_opening = !found_live_instance && !has_prior_non_phrase_note;
                has_opening_instance |= is_opening;
                found_live_instance = true;
                updates.push(PhraseLoadUpdate {
                    load_idx,
                    buffer_anchor_beat,
                    eff_preroll_sec,
                    root_id: root_id.clone(),
                    sample_name,
                    lyric_str: spec.lyric_str,
                    active_phrase_sec,
                    phrase_dur_sec,
                    is_opening,
                });
            }

            if !has_opening_instance {
                restored_roots.push((root_id.clone(), root_initial));
            }
        }

        for spec in self.sung_voice_phrases.values() {
            if let Some(ref init) = spec.initial_state
                && !load_by_root.contains_key(&init.root_id)
                && !restored_roots.iter().any(|(id, _)| id == &init.root_id)
            {
                restored_roots.push((init.root_id.clone(), Some(init.clone())));
            }
        }

        // Stage 2: synthesize deduplicated phrases in parallel (native >= 2) and insert in `0..len` order.
        for (sample_name, sample_buf) in execute_phrase_synth_jobs(pending_jobs) {
            self.sample_buffers.insert(sample_name, sample_buf);
        }

        for update in updates {
            if let Some(load_ev) = self.events.get_mut(update.load_idx) {
                load_ev.time_in_beats = update.buffer_anchor_beat;
                let ep = &mut load_ev.params;
                insert_param(ep, PARAM_SAMPLE, update.sample_name.as_str());
                insert_param(ep, PARAM_VOICE_DURATION_SECS, update.active_phrase_sec);
                insert_param(ep, PARAM_VOICE_PREROLL_SECS, update.eff_preroll_sec);
            }
            if !update.is_opening {
                continue;
            }
            let root_id = update.root_id;
            if let Some(node) = self.nodes.get_mut(&root_id) {
                let decay = (f64::from(update.phrase_dur_sec) + SUNG_DECAY_TAIL_SEC)
                    .max(MIN_SUNG_DECAY_SEC);
                let np = &mut node.params;
                insert_param(np, PARAM_SAMPLE, update.sample_name);
                insert_param(np, PARAM_VOICE_TEXT, update.lyric_str);
                insert_param(np, PARAM_VOICE_PHRASE_LEGATO, true);
                insert_param(np, PARAM_VOICE_SYLLABLES, false);
                insert_param(np, PARAM_VOICE_BASE_MIDI, PRE_PITCHED_SENTINEL);
                insert_param(np, PARAM_VOICE_DURATION_SECS, update.active_phrase_sec);
                insert_param(np, PARAM_DECAY, decay);
                insert_param(np, PARAM_SLICE_COUNT, 1);
            }
            if let Some(pl_id) = self.find_downstream_pitch_lock(&root_id)
                && let Some(pl) = self.nodes.get_mut(&pl_id)
            {
                insert_param(&mut pl.params, PARAM_REFERENCE_PITCH, PRE_PITCHED_SENTINEL);
            }
        }

        for (root_id, initial_opt) in restored_roots {
            self.restore_pre_lyric_voice_node(&root_id, initial_opt);
        }
        if !dead_load_indices.is_empty() {
            let mut idx = 0usize;
            self.events.retain(|_| {
                let keep = !dead_load_indices.contains(&idx);
                idx += 1;
                keep
            });
        }
    }

    #[must_use]
    pub(super) fn capture_initial_voice_node_state(
        &self,
        root_id: &str,
    ) -> Option<InitialVoiceNodeState> {
        if let Some(node) = self.nodes.get(root_id)
            && let Some(sample) =
                param_str(&node.params, PARAM_SAMPLE).filter(|s| !s.contains(SUNG_SAMPLE_INFIX))
        {
            let p = &node.params;
            let phrase_legato = p
                .get(PARAM_VOICE_PHRASE_LEGATO)
                .and_then(serde_json::Value::as_bool)
                == Some(true);
            let voice_syllables = p
                .get(PARAM_VOICE_SYLLABLES)
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(!phrase_legato);
            let slice_count = p
                .get(PARAM_SLICE_COUNT)
                .and_then(|v| {
                    v.as_u64()
                        .or_else(|| v.as_f64().map(|f| libm::round(f).max(1.0) as u64))
                })
                .map_or(1, |n| (n as usize).max(1));
            let base_midi = param_f64(p, PARAM_VOICE_BASE_MIDI)
                .filter(|&m| m > 0.0)
                .or_else(|| {
                    self.voice_configs
                        .get(root_id)
                        .map(|c| f64::from(c.base_midi))
                });
            return Some(InitialVoiceNodeState {
                root_id: root_id.to_string(),
                sample: sample.to_string(),
                voice_text: param_str(p, PARAM_VOICE_TEXT).map(ToString::to_string),
                phrase_legato,
                voice_syllables,
                slice_count,
                base_midi,
                duration_secs: param_f64(p, PARAM_VOICE_DURATION_SECS).filter(|&d| d > 0.0),
                decay_secs: param_f64(p, PARAM_DECAY).filter(|&d| d > 0.0),
            });
        }
        self.sung_voice_phrases.values().find_map(|s| {
            s.initial_state
                .as_ref()
                .filter(|st| st.root_id == root_id)
                .cloned()
        })
    }

    fn restore_pre_lyric_voice_node(
        &mut self,
        root_id: &str,
        initial_opt: Option<InitialVoiceNodeState>,
    ) {
        let restored_bm = initial_opt
            .as_ref()
            .and_then(|st| st.base_midi)
            .or_else(|| {
                self.voice_configs
                    .get(root_id)
                    .map(|c| f64::from(c.base_midi))
            });
        if let Some(node) = self.nodes.get_mut(root_id)
            && param_str(&node.params, PARAM_SAMPLE).is_some_and(|s| s.contains(SUNG_SAMPLE_INFIX))
        {
            let np = &mut node.params;
            if let Some(init) = initial_opt {
                insert_param(np, PARAM_SAMPLE, init.sample);
                if let Some(text) = init.voice_text {
                    insert_param(np, PARAM_VOICE_TEXT, text);
                }
                insert_param(np, PARAM_VOICE_PHRASE_LEGATO, init.phrase_legato);
                insert_param(np, PARAM_VOICE_SYLLABLES, init.voice_syllables);
                insert_param(np, PARAM_SLICE_COUNT, init.slice_count);
                for (k, v_opt) in [
                    (PARAM_VOICE_BASE_MIDI, restored_bm),
                    (PARAM_VOICE_DURATION_SECS, init.duration_secs),
                    (PARAM_DECAY, init.decay_secs),
                ] {
                    if let Some(v) = v_opt {
                        insert_param(np, k, v);
                    }
                }
            } else {
                np.remove(PARAM_SAMPLE);
            }
        }
        if let Some(bm) = restored_bm.filter(|&m| m > 0.0)
            && let Some(pl_id) = self.find_downstream_pitch_lock(root_id)
            && let Some(pl) = self.nodes.get_mut(&pl_id)
        {
            insert_param(
                &mut pl.params,
                PARAM_REFERENCE_PITCH,
                audio_engine::theory::midi_to_freq(bm),
            );
        }
    }

    fn prune_orphaned_voice_buffers(&mut self) {
        let live_voice_keys: hashbrown::HashSet<String> = self
            .nodes
            .values()
            .map(|n| &n.params)
            .chain(self.events.iter().map(|e| &e.params))
            .filter_map(|p| param_str(p, PARAM_SAMPLE))
            .filter(|s| s.starts_with(VOICE_URI_PREFIX))
            .map(ToString::to_string)
            .collect();
        self.sample_buffers.retain(|k, _| {
            !k.starts_with(VOICE_URI_PREFIX)
                || live_voice_keys.contains(k)
                || is_live_initial_voice_alias(k, &live_voice_keys)
        });
    }

    fn collect_final_phrase_onsets(
        &self,
        root_id: &str,
        phrase_id: u64,
        inst_pos: usize,
        load_beat: f64,
        same_pid_loads: &[(usize, f64)],
        spec: &SungVoicePhraseSpec,
    ) -> Option<CollectedPhraseOnsets> {
        let mut by_onset: HashMap<usize, Vec<(usize, f64, f64, LyricClusterVoice)>> =
            HashMap::new();
        let mut owned_event_indices: hashbrown::HashSet<usize> = hashbrown::HashSet::new();
        let max_span = spec.phrase_dur_beats + NEGATIVE_NUDGE_TOLERANCE_BEATS + 4.0;

        for (ev_idx, ev) in self.events.iter().enumerate() {
            if ev.event_type != EVENT_NOTE_ON
                || ev.target_id != root_id
                || param_u64(&ev.params, KEY_VOICE_PHRASE_ID) != Some(phrase_id)
            {
                continue;
            }
            let Some(onset_idx) = param_u64(&ev.params, KEY_VOICE_ONSET_IDX).map(|v| v as usize)
            else {
                continue;
            };
            let nominal_rel = spec
                .nominal_onset_beats
                .get(onset_idx)
                .copied()
                .unwrap_or(0.0);
            let best_inst = same_pid_loads.iter().copied().min_by(|&(_, b1), &(_, b2)| {
                ((ev.time_in_beats - b1) - nominal_rel)
                    .abs()
                    .total_cmp(&((ev.time_in_beats - b2) - nominal_rel).abs())
            });
            if best_inst.map(|(p, _)| p) != Some(inst_pos)
                || ((ev.time_in_beats - load_beat) - nominal_rel).abs() > max_span
            {
                continue;
            }
            owned_event_indices.insert(ev_idx);
            let ep = &ev.params;
            let voice_idx = param_u64(ep, KEY_VOICE_VOICE_IDX).map_or(0, |v| v as usize);
            let raw_midi = param_f64(ep, PARAM_NOTE).unwrap_or(FALLBACK_MIDI_PITCH);
            let start_midi = libm::round(raw_midi).clamp(MIN_VOCAL_MIDI, MAX_VOCAL_MIDI) as u8;
            let slide_target_midi = param_f64(ep, PARAM_TARGET_NOTE)
                .map(|m| libm::round(m).clamp(MIN_VOCAL_MIDI, MAX_VOCAL_MIDI) as u8)
                .filter(|&t| t != start_midi);
            let dur_beats = param_f64(ep, PARAM_DURATION_BEATS)
                .unwrap_or(MIN_ACTIVE_PHRASE_BEATS)
                .max(MIN_LYRIC_STEP_BEATS);
            let velocity = param_f64(ep, PARAM_VELOCITY).unwrap_or(DEFAULT_VELOCITY);
            let voice = LyricClusterVoice {
                start_midi,
                slide_target_midi,
                velocity,
            };
            by_onset.entry(onset_idx).or_default().push((
                voice_idx,
                ev.time_in_beats,
                dur_beats,
                voice,
            ));
        }

        if by_onset.is_empty() {
            return None;
        }
        let mut onset_indices: Vec<usize> = by_onset.keys().copied().collect();
        onset_indices.sort_unstable();
        let (mut first_note_beat, mut last_note_end_beat) = (f64::INFINITY, f64::NEG_INFINITY);
        for &(_, t, d, _) in by_onset.values().flatten() {
            first_note_beat = first_note_beat.min(t);
            last_note_end_beat = last_note_end_beat.max(t + d);
        }
        last_note_end_beat = last_note_end_beat.max(first_note_beat);

        let mut out_syllables = Vec::with_capacity(onset_indices.len());
        let mut out_onsets = Vec::with_capacity(onset_indices.len());
        for onset_idx in onset_indices {
            let (Some(syl), Some(mut entries)) =
                (spec.syllables.get(onset_idx), by_onset.remove(&onset_idx))
            else {
                continue;
            };
            entries.sort_by_key(|&(v_idx, _, _, _)| v_idx);
            let (mut min_beat, mut max_dur) = (f64::INFINITY, MIN_LYRIC_STEP_BEATS);
            for &(_, t, d, _) in &entries {
                min_beat = min_beat.min(t);
                max_dur = max_dur.max(d);
            }
            let rel_start = (min_beat - first_note_beat).max(0.0);
            out_syllables.push(syl.clone());
            out_onsets.push(LyricNoteOnset {
                voices: entries.into_iter().map(|(_, _, _, v)| v).collect(),
                start_beat: rel_start,
                nominal_start_beat: rel_start,
                duration_beats: max_dur,
            });
        }

        let is_monophonic = out_onsets.iter().all(|o| o.voices.len() <= 1);
        if is_monophonic && out_onsets.len() > 1 {
            for i in 0..out_onsets.len() - 1 {
                let next_start = out_onsets[i + 1].start_beat;
                let cur_start = out_onsets[i].start_beat;
                if next_start > cur_start && cur_start + out_onsets[i].duration_beats > next_start {
                    out_onsets[i].duration_beats =
                        (next_start - cur_start).max(MIN_LYRIC_STEP_BEATS);
                }
            }
        }

        Some(CollectedPhraseOnsets {
            syllables: out_syllables,
            onsets: out_onsets,
            first_note_beat,
            last_note_end_beat,
            owned_event_indices,
        })
    }

    fn strip_internal_voice_event_keys(&mut self) {
        for ev in &mut self.events {
            ev.params.remove(KEY_VOICE_PHRASE_ID);
            ev.params.remove(KEY_VOICE_ONSET_IDX);
            ev.params.remove(KEY_VOICE_VOICE_IDX);
            ev.params.remove(crate::evaluator::PARAM_SECTION_ORIGIN);
        }
        for node in self.nodes.values_mut() {
            node.params.remove(
                crate::evaluator::expressions::voice_and_resample::KEY_VOICE_VIBRATO_EXPLICIT,
            );
        }
    }
}
