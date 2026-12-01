//! Continuous phrase-level `WORLD` (`CheapTrick` + `D4C`) harmonic-plus-noise singing engine
//! for `model: #flm` and `model: #pocket_tts`.

mod formant;
mod psola;
mod tau_warp;
mod world_vocoder;
mod wsola_phrase;

use alloc::{string::String, vec::Vec};

use formant::psola_formant_scale_from_config;
pub(in crate::dsp::vocal_synth) use psola::remove_dc_in_place as remove_dc_slice_in_place;
use psola::{mix_rendered_phrase_stereo, render_klatt_syllable_fallback};
#[cfg(test)]
use wsola_phrase::render_continuous_phrase_wsola;
use wsola_phrase::{WsolaPhraseOptions, render_continuous_phrase_wsola_with_options};

#[cfg(feature = "std")]
use super::super::VocalSynthConfig;
use super::{
    SungSyllableNote, VoiceSynthConfig, effective_tract_scale,
    japanese_mora::{
        apply_sokuon_closure_envelope, is_geminate_sokuon_pair, is_japanese_romaji_phrase,
    },
    parse_lyric_syllables,
};
#[cfg(feature = "std")]
use super::{
    japanese_mora::normalize_lyric_line_for_tts, slice_speech_for_syllables,
    trim_speech_active_window,
};

/// Maximum documented `Voice(vibrato:)` depth in semitones (`SPEC.md` §14.4: `0..2` semitones).
pub const MAX_VIBRATO_DEPTH_SEMITONES: f32 = 2.0;

const MIN_TRACT_SCALE: f32 = 0.25;
const MAX_TRACT_SCALE: f32 = 4.0;
const DEFAULT_TRACT_SCALE: f32 = 1.0;
const MIN_NOTE_DURATION_SEC: f32 = 0.01;
const PHRASE_REST_BREAK_SEC: f32 = 0.025;
const CONCERT_A4_HZ: f32 = 440.0;
const CONCERT_A4_MIDI: f32 = 69.0;
const SEMITONES_PER_OCTAVE: f32 = 12.0;
const MAX_LEGATO_GLIDE_SEC: f32 = 0.076;
const LEGATO_GLIDE_DUR_FRAC: f32 = 0.36;
const MIN_NOTE_VELOCITY: f32 = 0.15;
const MAX_NOTE_VELOCITY: f32 = 1.0;
const DEFAULT_NOTE_VELOCITY: f32 = 0.85;
const MIN_WSOLA_PHRASE_SAMPLES: usize = 64;
const MIN_SAMPLE_RATE_HZ: f32 = 8_000.0;
const DEFAULT_SAMPLE_RATE_HZ: f32 = 24_000.0;
const MAX_VOICE_BREATHINESS: f32 = 1.0;
const MELISMA_CORE_START_FRAC: f32 = 0.22;
const MELISMA_CORE_END_FRAC: f32 = 0.82;
const MIN_MELISMA_CORE_SAMPLES: usize = 96;

#[inline]
#[must_use]
pub(super) const fn sanitize_vibrato_st(raw: f32) -> f32 {
    if raw.is_finite() {
        raw.clamp(0.0, MAX_VIBRATO_DEPTH_SEMITONES)
    } else {
        0.0
    }
}

#[inline]
#[must_use]
pub(super) const fn sanitize_tract_scale(raw: f32) -> f32 {
    if raw.is_finite() && raw > 0.0 {
        raw.clamp(MIN_TRACT_SCALE, MAX_TRACT_SCALE)
    } else {
        DEFAULT_TRACT_SCALE
    }
}

#[inline]
#[must_use]
const fn sanitize_sample_rate(sr: f32) -> f32 {
    if sr.is_finite() && sr > 0.0 {
        sr.max(MIN_SAMPLE_RATE_HZ)
    } else {
        DEFAULT_SAMPLE_RATE_HZ
    }
}

#[inline]
#[must_use]
const fn sanitize_note_span_sec(note: &SungSyllableNote) -> (f32, f32) {
    let safe_start = if note.start_sec.is_finite() {
        note.start_sec.max(0.0)
    } else {
        0.0
    };
    let safe_dur = if note.duration_sec.is_finite() {
        note.duration_sec.max(MIN_NOTE_DURATION_SEC)
    } else {
        MIN_NOTE_DURATION_SEC
    };
    (safe_start, safe_dur)
}

#[inline]
#[must_use]
fn sec_to_clamped_frame(sec: f32, sr: f32, total_frames: usize) -> usize {
    let raw = libm::roundf(sec * sr);
    if !raw.is_finite() || raw <= 0.0 {
        0
    } else if raw >= total_frames as f32 {
        total_frames
    } else {
        (raw as usize).min(total_frames)
    }
}

#[inline]
#[must_use]
const fn sanitize_note_velocity(vel: f32) -> f32 {
    if vel.is_finite() {
        vel.clamp(MIN_NOTE_VELOCITY, MAX_NOTE_VELOCITY)
    } else {
        DEFAULT_NOTE_VELOCITY
    }
}

/// Strips intra-word syllable hyphens (`mid-night` -> `midnight`) and standalone `_` melisma
/// continuation tokens (`sa _ _` -> `sa`) before feeding lyric lines to spoken neural TTS.
#[cfg(test)]
#[must_use]
pub(super) fn sanitize_lyric_text_for_tts(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for word in raw.split_whitespace() {
        let stripped: String = word.chars().filter(|&c| c != '-').collect();
        let trimmed = stripped.trim_matches('_');
        if trimmed.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(trimmed);
    }
    out
}

#[cfg(feature = "std")]
fn slice_line_speech(
    config: &VoiceSynthConfig,
    text: &str,
    syllables: &[&str],
    sr: f32,
) -> Option<Vec<Vec<f32>>> {
    let normalized = normalize_lyric_line_for_tts(text);
    if normalized.is_empty() {
        return None;
    }
    let mut cfg = VocalSynthConfig::from(config);
    cfg.text = normalized;
    cfg.sample_rate = sr;
    let speech = super::super::neural_models::synthesize_ferrislm_cached(&cfg, sr)?;
    let trimmed = trim_speech_active_window(&speech, sr);
    let n = trimmed.len();
    Some(
        slice_speech_for_syllables(&trimmed, sr, syllables)
            .into_iter()
            .map(|(s, e)| {
                if s < e && e <= n {
                    trimmed[s..e].to_vec()
                } else {
                    Vec::new()
                }
            })
            .collect(),
    )
}

#[cfg(feature = "std")]
pub fn try_prepare_ferrislm_syllable_slices(
    config: &VoiceSynthConfig,
    notes: &[SungSyllableNote],
    sr: f32,
) -> Option<Vec<Vec<f32>>> {
    if config.model == super::super::VoiceSynthModel::FerrisLmRvq {
        return None;
    }
    let non_melisma: Vec<&str> = notes
        .iter()
        .map(|n| n.text.trim())
        .filter(|&t| t != "_" && !t.is_empty())
        .collect();
    if non_melisma.is_empty() {
        return None;
    }
    let lyric_lines: Vec<&str> = config
        .text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let mut non_melisma_slices: Vec<Vec<f32>> = Vec::with_capacity(non_melisma.len());

    if lyric_lines.len() > 1 {
        let line_syls: Vec<Vec<String>> = lyric_lines
            .iter()
            .map(|l| {
                parse_lyric_syllables(l)
                    .into_iter()
                    .filter(|t| t != "_" && !t.is_empty())
                    .collect()
            })
            .collect();
        let total_line_syls: usize = line_syls.iter().map(Vec::len).sum();
        if total_line_syls == non_melisma.len() {
            for (line, syls) in lyric_lines.iter().zip(&line_syls) {
                if !syls.is_empty() {
                    let syl_refs: Vec<&str> = syls.iter().map(String::as_str).collect();
                    non_melisma_slices.extend(slice_line_speech(config, line, &syl_refs, sr)?);
                }
            }
        }
    }
    if non_melisma_slices.len() != non_melisma.len() {
        let joined;
        let raw_phrase = if config.text.trim().is_empty() {
            joined = join_syllables_for_tts(&non_melisma);
            joined.as_str()
        } else {
            config.text.as_str()
        };
        non_melisma_slices = slice_line_speech(config, raw_phrase, &non_melisma, sr)?;
    }
    if non_melisma_slices.iter().all(Vec::is_empty) {
        return None;
    }

    let (mut per_note_slices, mut non_mel_idx, mut last_slice) =
        (Vec::with_capacity(notes.len()), 0_usize, Vec::new());
    for note in notes {
        let trimmed_text = note.text.trim();
        if trimmed_text == "_" || trimmed_text.is_empty() {
            per_note_slices.push(last_slice.clone());
        } else {
            let slice = non_melisma_slices
                .get_mut(non_mel_idx)
                .map_or_else(Vec::new, core::mem::take);
            non_mel_idx += 1;
            last_slice.clone_from(&slice);
            per_note_slices.push(slice);
        }
    }
    Some(per_note_slices)
}

#[cfg(feature = "std")]
fn join_syllables_for_tts(syllables: &[&str]) -> String {
    let mut out = String::new();
    for &syl in syllables {
        if !out.is_empty()
            && !matches!(
                syl.to_ascii_lowercase().as_str(),
                "ing" | "ed" | "er" | "est" | "ly" | "tion" | "ness" | "ment" | "ful" | "less"
            )
        {
            out.push(' ');
        }
        out.push_str(syl);
    }
    out
}

#[derive(Clone, Copy)]
pub(super) struct PhraseNoteTarget {
    pub d0: usize,
    pub d1: usize,
    pub start_hz: f32,
    pub target_hz: f32,
    pub glide_dur_sec: f32,
    pub velocity: f32,
}

fn populate_note_slices_and_syllables(
    config: &VoiceSynthConfig,
    notes: &[SungSyllableNote],
    sr: f32,
    total_frames: usize,
    slices: &mut Vec<(f32, f32)>,
    syllables: &mut Vec<String>,
) {
    let denom = total_frames.max(1) as f32;
    let mut active_syllable = String::from(config.vowel.as_deref().unwrap_or("aah"));
    for note in notes {
        let safe_start = if note.start_sec.is_finite() {
            note.start_sec.max(0.0)
        } else {
            0.0
        };
        let safe_dur = if note.duration_sec.is_finite() {
            note.duration_sec.max(MIN_NOTE_DURATION_SEC)
        } else {
            MIN_NOTE_DURATION_SEC
        };
        let start_frame = (libm::roundf(safe_start * sr) as usize).min(total_frames);
        let dst_frames = (libm::roundf(safe_dur * sr) as usize).max(1);
        slices.push((
            start_frame as f32 / denom,
            (start_frame + dst_frames).min(total_frames) as f32 / denom,
        ));
        let raw_text = note.text.trim();
        if raw_text != "_" && !raw_text.is_empty() {
            active_syllable = String::from(raw_text);
        }
        syllables.push(if raw_text.is_empty() {
            active_syllable.clone()
        } else {
            String::from(raw_text)
        });
    }
}

#[must_use]
fn partition_contiguous_phrase_runs(
    config: &VoiceSynthConfig,
    notes: &[SungSyllableNote],
) -> Vec<core::ops::Range<usize>> {
    let line_syl_counts: Vec<usize> = config
        .text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| {
            parse_lyric_syllables(l)
                .into_iter()
                .filter(|t| t != "_" && !t.is_empty())
                .count()
        })
        .filter(|&c| c > 0)
        .collect();

    let mut runs: Vec<core::ops::Range<usize>> = Vec::new();
    let mut run_start = 0_usize;
    let mut line_idx = 0_usize;
    let mut syl_in_line = 0_usize;
    for (idx, note) in notes.iter().enumerate() {
        if idx > run_start {
            let (prev_s, prev_d) = sanitize_note_span_sec(&notes[idx - 1]);
            let (cur_s, _) = sanitize_note_span_sec(note);
            let prev_end = prev_s + prev_d;
            let has_rest =
                !prev_end.is_finite() || (cur_s - prev_end).abs() > PHRASE_REST_BREAK_SEC;
            let line_done = line_syl_counts
                .get(line_idx)
                .is_some_and(|&cap| syl_in_line >= cap && note.text.trim() != "_");
            if has_rest || line_done {
                runs.push(run_start..idx);
                run_start = idx;
                if line_done {
                    line_idx += 1;
                    syl_in_line = 0;
                }
            }
        }
        if note.text.trim() != "_" && !note.text.trim().is_empty() {
            syl_in_line += 1;
        }
    }
    if run_start < notes.len() {
        runs.push(run_start..notes.len());
    }
    runs
}

struct PhraseRunInputs {
    phrase_src: Vec<f32>,
    syl_spans: Vec<(usize, usize, usize, usize)>,
    note_targets: Vec<PhraseNoteTarget>,
}

#[must_use]
fn build_phrase_run_inputs(
    notes: &[SungSyllableNote],
    raw_slices: &[Vec<f32>],
    run: core::ops::Range<usize>,
    phrase_start: usize,
    phrase_frames: usize,
    sr: f32,
) -> PhraseRunInputs {
    let mut phrase_src: Vec<f32> = Vec::new();
    let mut syl_spans: Vec<(usize, usize, usize, usize)> = Vec::with_capacity(run.len());
    let mut note_targets: Vec<PhraseNoteTarget> = Vec::with_capacity(run.len());
    let mut prev_hz: Option<f32> = None;

    for idx in run {
        let note = &notes[idx];
        let safe_start = if note.start_sec.is_finite() {
            note.start_sec.max(0.0)
        } else {
            0.0
        };
        let safe_dur = if note.duration_sec.is_finite() {
            note.duration_sec.max(MIN_NOTE_DURATION_SEC)
        } else {
            MIN_NOTE_DURATION_SEC
        };
        let n_start = (libm::roundf(safe_start * sr) as usize)
            .saturating_sub(phrase_start)
            .min(phrase_frames);
        let n_dur = (libm::roundf(safe_dur * sr) as usize).max(1);
        let n_end = (n_start + n_dur).min(phrase_frames).max(n_start + 1);
        let target_hz = CONCERT_A4_HZ
            * libm::powf(
                2.0,
                (f32::from(note.midi_note) - CONCERT_A4_MIDI) / SEMITONES_PER_OCTAVE,
            );
        let start_hz = prev_hz.unwrap_or(target_hz);
        let glide_dur_sec = if prev_hz.is_some() {
            MAX_LEGATO_GLIDE_SEC.min(safe_dur * LEGATO_GLIDE_DUR_FRAC)
        } else {
            0.0
        };
        note_targets.push(PhraseNoteTarget {
            d0: n_start,
            d1: n_end,
            start_hz,
            target_hz,
            glide_dur_sec,
            velocity: sanitize_note_velocity(note.velocity),
        });
        prev_hz = Some(target_hz);

        let trimmed_note = note.text.trim();
        let is_melisma = trimmed_note == "_" || trimmed_note.is_empty();
        let slice = raw_slices.get(idx).map_or(&[][..], Vec::as_slice);
        if is_melisma && let Some(last_span) = syl_spans.last_mut() {
            last_span.3 = n_end;
        } else {
            let src_sub = if is_melisma && slice.len() >= MIN_MELISMA_CORE_SAMPLES {
                let c0 = (slice.len() as f32 * MELISMA_CORE_START_FRAC) as usize;
                let c1 = ((slice.len() as f32 * MELISMA_CORE_END_FRAC) as usize)
                    .max(c0 + MIN_WSOLA_PHRASE_SAMPLES)
                    .min(slice.len());
                &slice[c0..c1]
            } else {
                slice
            };
            let s0 = phrase_src.len();
            phrase_src.extend_from_slice(src_sub);
            let s1 = phrase_src.len();
            syl_spans.push((s0, s1, n_start, n_end));
        }
    }
    PhraseRunInputs {
        phrase_src,
        syl_spans,
        note_targets,
    }
}

pub fn render_notes_with_ferrislm_td_psola(
    config: &VoiceSynthConfig,
    notes: &[SungSyllableNote],
    raw_slices: &[Vec<f32>],
    sr: f32,
    (left, right): (&mut [f32], &mut [f32]),
    (slices, syllables): (&mut Vec<(f32, f32)>, &mut Vec<String>),
) {
    let sr = sanitize_sample_rate(sr);
    let total_frames = left.len().min(right.len());
    let tract_scale = sanitize_tract_scale(effective_tract_scale(config));
    let psola_formant_scale = psola_formant_scale_from_config(config);
    let vibrato_st = sanitize_vibrato_st(config.vibrato_depth);

    populate_note_slices_and_syllables(config, notes, sr, total_frames, slices, syllables);
    let runs = partition_contiguous_phrase_runs(config, notes);

    for run in runs {
        let mut min_start_sec = f32::INFINITY;
        let mut max_end_sec = 0.0_f32;
        for note in &notes[run.clone()] {
            let (note_s, note_d) = sanitize_note_span_sec(note);
            let note_e = note_s + note_d;
            min_start_sec = min_start_sec.min(note_s);
            if note_e.is_finite() {
                max_end_sec = max_end_sec.max(note_e);
            } else {
                max_end_sec = total_frames as f32 / sr;
            }
        }
        if !min_start_sec.is_finite() {
            continue;
        }
        let phrase_start = sec_to_clamped_frame(min_start_sec, sr, total_frames);
        let phrase_end = sec_to_clamped_frame(max_end_sec, sr, total_frames);
        let phrase_frames = phrase_end.saturating_sub(phrase_start);
        if phrase_frames == 0 {
            continue;
        }
        let all_melisma = notes[run.clone()].iter().all(|n| {
            let t = n.text.trim();
            t == "_" || t.is_empty()
        });

        let PhraseRunInputs {
            phrase_src,
            syl_spans,
            note_targets,
        } = build_phrase_run_inputs(
            notes,
            raw_slices,
            run.clone(),
            phrase_start,
            phrase_frames,
            sr,
        );

        if phrase_src.len() >= MIN_WSOLA_PHRASE_SAMPLES {
            let raw_breath = config.breathiness_override.unwrap_or(config.breathiness);
            let breathiness = if raw_breath.is_finite() {
                raw_breath.clamp(0.0, MAX_VOICE_BREATHINESS)
            } else {
                0.0
            };
            let mut rendered = render_continuous_phrase_wsola_with_options(
                &phrase_src,
                &syl_spans,
                &note_targets,
                phrase_frames,
                WsolaPhraseOptions {
                    sr,
                    vibrato_st,
                    formant_scale: psola_formant_scale,
                    breathiness,
                    is_melisma_only: all_melisma,
                },
            );
            apply_phrase_run_sokuon_closures(notes, run, &note_targets, sr, &mut rendered);
            mix_rendered_phrase_stereo(&rendered, phrase_start, left, right);
        } else {
            for (idx, nt) in run.zip(note_targets.iter()) {
                let note = &notes[idx];
                let rendered_note = td_psola_single_pass_syllable(&TdPsolaSyllableParams {
                    src_slice: raw_slices.get(idx).map_or(&[][..], Vec::as_slice),
                    syllable_text: note.text.trim(),
                    is_melisma: note.text.trim() == "_",
                    dst_frames: nt.d1.saturating_sub(nt.d0),
                    sr,
                    start_hz: nt.start_hz,
                    target_hz: nt.target_hz,
                    glide_dur_sec: nt.glide_dur_sec,
                    vibrato_st,
                    tract_scale,
                    velocity_gain: nt.velocity,
                });
                mix_rendered_phrase_stereo(&rendered_note, phrase_start + nt.d0, left, right);
            }
        }
    }
}

fn apply_phrase_run_sokuon_closures(
    notes: &[SungSyllableNote],
    run: core::ops::Range<usize>,
    note_targets: &[PhraseNoteTarget],
    sr: f32,
    rendered: &mut [f32],
) {
    let run_tokens: Vec<&str> = notes[run].iter().map(|n| n.text.trim()).collect();
    if run_tokens.len() < 2 || !is_japanese_romaji_phrase(&run_tokens) {
        return;
    }
    for local_idx in 0..(run_tokens.len() - 1) {
        if is_geminate_sokuon_pair(run_tokens[local_idx], run_tokens[local_idx + 1])
            && let (Some(prev_nt), Some(next_nt)) =
                (note_targets.get(local_idx), note_targets.get(local_idx + 1))
        {
            apply_sokuon_closure_envelope(
                rendered,
                next_nt.d0,
                prev_nt.d1.saturating_sub(prev_nt.d0),
                sr,
            );
        }
    }
}

pub struct TdPsolaSyllableParams<'a> {
    pub src_slice: &'a [f32],
    pub syllable_text: &'a str,
    pub is_melisma: bool,
    pub dst_frames: usize,
    pub sr: f32,
    pub start_hz: f32,
    pub target_hz: f32,
    pub glide_dur_sec: f32,
    pub vibrato_st: f32,
    pub tract_scale: f32,
    pub velocity_gain: f32,
}

/// Renders a single syllable or melisma note via [`render_continuous_phrase_wsola_with_options`]
/// (or Klatt formant fallback when `src_slice.len() < 64`).
#[must_use]
pub fn td_psola_single_pass_syllable(p: &TdPsolaSyllableParams<'_>) -> Vec<f32> {
    if p.dst_frames == 0 {
        return Vec::new();
    }
    let sr = sanitize_sample_rate(p.sr);
    let vibrato_st = sanitize_vibrato_st(p.vibrato_st);
    let tract_scale = sanitize_tract_scale(p.tract_scale);
    let velocity_gain = sanitize_note_velocity(p.velocity_gain);
    let target_hz = if p.target_hz.is_finite() && p.target_hz > 0.0 {
        p.target_hz
    } else {
        CONCERT_A4_HZ
    };
    let start_hz = if p.start_hz.is_finite() && p.start_hz > 0.0 {
        p.start_hz
    } else {
        target_hz
    };
    let glide_dur_sec = if p.glide_dur_sec.is_finite() {
        p.glide_dur_sec.max(0.0)
    } else {
        0.0
    };
    if p.src_slice.len() >= MIN_WSOLA_PHRASE_SAMPLES {
        let syl_spans = [(0_usize, p.src_slice.len(), 0_usize, p.dst_frames)];
        let note_targets = [PhraseNoteTarget {
            d0: 0,
            d1: p.dst_frames,
            start_hz,
            target_hz,
            glide_dur_sec,
            velocity: velocity_gain,
        }];
        return render_continuous_phrase_wsola_with_options(
            p.src_slice,
            &syl_spans,
            &note_targets,
            p.dst_frames,
            WsolaPhraseOptions {
                sr,
                vibrato_st,
                formant_scale: tract_scale,
                breathiness: 0.0,
                is_melisma_only: p.is_melisma,
            },
        );
    }
    render_klatt_syllable_fallback(&TdPsolaSyllableParams {
        src_slice: p.src_slice,
        syllable_text: p.syllable_text,
        is_melisma: p.is_melisma,
        dst_frames: p.dst_frames,
        sr,
        start_hz,
        target_hz,
        glide_dur_sec,
        vibrato_st,
        tract_scale,
        velocity_gain,
    })
}

#[cfg(test)]
mod naturalness_tests;
#[cfg(test)]
mod tests;
