//! Native per-syllable `(f0_hz, duration_sec, vowel)` RVQ conditioning and coarticulated
//! Neural-Source-Filter (NSF) harmonic-plus-noise singing engine (`model: #flm_rvq`).

use alloc::{string::String, vec, vec::Vec};
use core::f32::consts::TAU;

#[cfg(all(feature = "flm", not(target_arch = "wasm32")))]
use super::rvq_sung::resolve_active_in_process_rvq_vocoder;
use super::{
    super::{
        MAX_SYLLABLE_DURATION_SECS, MIN_SYLLABLE_DURATION_SECS, SungSyllableNote,
        SyllableVocalConditioning, SynthesizedVocal, VocalSynthConfig, VoicePreset,
        VoiceSynthConfig,
        sung_syllables::{
            effective_tract_scale,
            japanese_mora::{
                apply_sokuon_closure_envelope, is_geminate_sokuon_pair, is_japanese_romaji_phrase,
            },
            phonology::{FiveFormantTarget, resolve_named_five_formants},
            remove_dc_slice_in_place,
        },
    },
    is_external_tts_disabled,
    nsf_singer::{
        NsfNoteContext, NsfSingerState, build_nsf_syllable_plan, compute_neural_brightness_drive,
        extract_eight_band_bark_gains, render_nsf_syllable,
    },
    rvq_sung::{
        ENV_FLM_SERVE_URL, parse_http_endpoint, read_trimmed_env,
        synthesize_conditioned_via_flm_serve,
    },
};
use crate::fast_math::ext::MissingFloatExt;

const RVQ_ENCODER_SR_HZ: f32 = 16_000.0;
const RVQ_CARRIER_FUNDAMENTAL_HZ: f32 = 220.0;
const RVQ_CONDITIONING_HARMONICS: usize = 28;
const RVQ_FRAME_SAMPLES_16K: usize = 320;
const FALLBACK_RVQ_LATENT_DIM: usize = 8;
const FALLBACK_RVQ_VOCAB_SIZE: usize = 64;
const FALLBACK_RVQ_QUANTIZERS: usize = 4;
const LEGATO_GAP_SEC: f32 = 0.020;
const LEGATO_GLIDE_MAX_SEC: f32 = 0.042;
const LEGATO_GLIDE_NOTE_FRAC: f32 = 0.20;
const MIN_NOTE_DUR_SEC: f32 = 0.01;
const MIN_RVQ_COND_DUR_SEC: f32 = 0.04;
const CONCERT_A4_HZ: f32 = 440.0;
const CONCERT_A4_MIDI: f32 = 69.0;
const SEMITONES_PER_OCTAVE: f32 = 12.0;
const RVQ_SOFT_LIMIT_KNEE: f32 = 0.88;
const RVQ_SOFT_LIMIT_HEADROOM: f32 = 0.10;

#[inline]
#[must_use]
fn five_formant_spectral_gain(fh: f32, target: &FiveFormantTarget, tract_scale: f32) -> f32 {
    let mut env = 0.14_f32;
    for k in 0..target.freqs_hz.len() {
        let fc = (target.freqs_hz[k] * tract_scale).clamp(180.0, 7_400.0);
        let bw = (target.bws_hz[k] * 1.65).max(80.0);
        let d = (fh - fc) / bw;
        env += (0.85 * target.parallel_gains[k] + 0.18) * libm::expf(-0.5 * d * d);
    }
    env
}

/// Renders a full-bandwidth 5-formant 16 kHz conditioning waveform (`220 Hz..6.16 kHz`) encoding
/// the syllable's coarticulated vowel trajectory for `AudioSpeechDecoder` RVQ tokenization.
#[must_use]
fn render_formant_conditioning_16k(
    cond: &SyllableVocalConditioning<'_>,
    next_text: Option<&str>,
    is_jp: bool,
    tract_scale: f32,
) -> Vec<f32> {
    let dur = cond
        .duration_sec
        .clamp(MIN_RVQ_COND_DUR_SEC, MAX_SYLLABLE_DURATION_SECS);
    let total_16k = ((dur * RVQ_ENCODER_SR_HZ).round() as usize)
        .max(RVQ_FRAME_SAMPLES_16K)
        .div_ceil(RVQ_FRAME_SAMPLES_16K)
        * RVQ_FRAME_SAMPLES_16K;
    let plan = build_nsf_syllable_plan(cond.syllable_text, next_text, cond.vowel_hint, is_jp);
    let v_start = plan.phon.nucleus;
    let v_end = plan.phon.offglide.unwrap_or(v_start);
    let max_h = RVQ_CONDITIONING_HARMONICS
        .min((0.46 * RVQ_ENCODER_SR_HZ / RVQ_CARRIER_FUNDAMENTAL_HZ) as usize);

    let mut pcm_16k = Vec::with_capacity(total_16k);
    let inv_total = 1.0 / (total_16k.max(1) as f32);
    for s_idx in 0..total_16k {
        let u = (s_idx as f32) * inv_total;
        let cur = v_start.lerp(v_end, u);
        let t_sec = (s_idx as f32) / RVQ_ENCODER_SR_HZ;
        let mut acc = 0.0_f32;
        for h in 1..=max_h {
            let fh = RVQ_CARRIER_FUNDAMENTAL_HZ * (h as f32);
            let tilt = 1.0 / libm::sqrtf(h as f32);
            let env = five_formant_spectral_gain(fh, &cur, tract_scale) * tilt;
            acc += env * libm::sinf(TAU * fh * t_sec);
        }
        pcm_16k.push((acc * 0.16).clamp(-0.98, 0.98));
    }
    pcm_16k
}

#[must_use]
fn encode_fallback_rvq_frames_from_16k(pcm_16k: &[f32], max_frames: usize) -> Vec<Vec<u32>> {
    let mut frames = Vec::with_capacity(pcm_16k.len().div_ceil(RVQ_FRAME_SAMPLES_16K));
    for (frame_idx, chunk) in pcm_16k
        .chunks(RVQ_FRAME_SAMPLES_16K)
        .take(max_frames.max(1))
        .enumerate()
    {
        let mut feat = [0.0_f32; FALLBACK_RVQ_LATENT_DIM];
        let denom = chunk.len().max(1) as f32;
        for (h, dst) in feat.iter_mut().enumerate() {
            let fh = RVQ_CARRIER_FUNDAMENTAL_HZ * ((h * 3 + 1) as f32);
            let mut corr = 0.0_f32;
            for (s, &val) in chunk.iter().enumerate() {
                let t = ((frame_idx * RVQ_FRAME_SAMPLES_16K + s) as f32) / RVQ_ENCODER_SR_HZ;
                corr += val * libm::sinf(TAU * fh * t);
            }
            *dst = (2.0 * corr) / denom;
        }
        let mut codes = Vec::with_capacity(FALLBACK_RVQ_QUANTIZERS);
        for q_idx in 0..FALLBACK_RVQ_QUANTIZERS {
            let e_lo = feat[0].abs() + feat[1].abs();
            let e_mid = feat[2].abs() + feat[3].abs() + feat[4].abs();
            let e_hi = feat[5].abs() + feat[6].abs() + feat[7].abs();
            let raw_bucket = ((e_lo * 13.0 + e_mid * 29.0 + e_hi * 47.0) * ((q_idx + 1) as f32))
                .round() as usize;
            codes.push((raw_bucket % FALLBACK_RVQ_VOCAB_SIZE) as u32);
        }
        frames.push(codes);
    }
    frames
}

#[must_use]
fn decode_conditioned_syllable_rvq(
    cond: &SyllableVocalConditioning<'_>,
    next_text: Option<&str>,
    is_jp: bool,
    voice: VoicePreset,
    tract_scale: f32,
) -> Option<(Vec<f32>, f32)> {
    let ref_16k = render_formant_conditioning_16k(cond, next_text, is_jp, tract_scale);
    let max_tokens = ref_16k.len().div_ceil(RVQ_FRAME_SAMPLES_16K).max(1);

    #[cfg(all(feature = "flm", not(target_arch = "wasm32")))]
    let in_proc_vocoder = resolve_active_in_process_rvq_vocoder();

    #[cfg(all(feature = "flm", not(target_arch = "wasm32")))]
    let rvq_frames = if let Some(ref voc) = in_proc_vocoder {
        voc.encode_pcm_to_rvq_tokens(&ref_16k, max_tokens)
    } else {
        encode_fallback_rvq_frames_from_16k(&ref_16k, max_tokens)
    };
    #[cfg(not(all(feature = "flm", not(target_arch = "wasm32"))))]
    let rvq_frames = encode_fallback_rvq_frames_from_16k(&ref_16k, max_tokens);

    if rvq_frames.is_empty() {
        return None;
    }

    if let Some(raw_url) = read_trimmed_env(ENV_FLM_SERVE_URL)
        && let Some(endpoint) = parse_http_endpoint(&raw_url)
        && let Some(http_audio) =
            synthesize_conditioned_via_flm_serve(&endpoint, cond, voice, &rvq_frames)
    {
        return Some(http_audio);
    }

    #[cfg(all(feature = "flm", not(target_arch = "wasm32")))]
    if let Some(vocoder) = in_proc_vocoder {
        let pcm = vocoder.synthesize_rvq_tokens(&rvq_frames);
        if !pcm.is_empty() {
            return Some((pcm, vocoder.sample_rate_hz.max(8_000) as f32));
        }
    }

    None
}

#[inline]
#[must_use]
fn midi_to_hz_f32(midi: u8) -> f32 {
    CONCERT_A4_HZ
        * libm::powf(
            2.0,
            (f32::from(midi) - CONCERT_A4_MIDI) / SEMITONES_PER_OCTAVE,
        )
}

#[inline]
fn soft_limit_buffer_in_place(samples: &mut [f32]) {
    for sample in samples {
        if !sample.is_finite() {
            *sample = 0.0;
            continue;
        }
        let abs_s = sample.abs();
        if abs_s > RVQ_SOFT_LIMIT_KNEE {
            let shaped = RVQ_SOFT_LIMIT_KNEE
                + RVQ_SOFT_LIMIT_HEADROOM
                    * libm::tanhf((abs_s - RVQ_SOFT_LIMIT_KNEE) / RVQ_SOFT_LIMIT_HEADROOM);
            *sample = libm::copysignf(shaped, *sample);
        }
    }
}

/// Renders `notes` natively at their target `(f0_hz, duration_sec, vowel)` via `TechSinger` SVS,
/// `AudioSpeechDecoder` RVQ, or `flm-serve` `/v1/audio/speech` conditioned into the coarticulated NSF engine.
pub fn try_render_notes_with_ferrislm_rvq(
    config: &VoiceSynthConfig,
    notes: &[SungSyllableNote],
    sr: f32,
    (left, right): (&mut [f32], &mut [f32]),
    (slices, syllables): (&mut Vec<(f32, f32)>, &mut Vec<String>),
) -> bool {
    if notes.is_empty() || is_external_tts_disabled() {
        return false;
    }
    if super::svs::try_render_notes_with_techsinger_svs(
        config,
        notes,
        sr,
        (left, right),
        (slices, syllables),
    ) {
        return true;
    }
    let total_frames = left.len().min(right.len());
    let tract_scale = effective_tract_scale(config);
    let default_vowel = config.vowel.as_deref().unwrap_or("aah");
    let raw_tokens: Vec<&str> = notes.iter().map(|n| n.text.trim()).collect();
    let is_jp = is_japanese_romaji_phrase(&raw_tokens);

    let mut decoded_per_note: Vec<(Vec<f32>, f32)> = Vec::with_capacity(notes.len());
    let mut active_syl = String::from(default_vowel);
    let mut prev_hz_probe: Option<f32> = None;
    let mut prev_end_probe = -1.0_f32;

    for (idx, note) in notes.iter().enumerate() {
        let raw_text = note.text.trim();
        let is_melisma = raw_text == "_";
        if !is_melisma && !raw_text.is_empty() {
            active_syl = String::from(raw_text);
        }
        let next_non_mel = notes[idx + 1..]
            .iter()
            .map(|n| n.text.trim())
            .find(|&t| !t.is_empty() && t != "_");
        let target_hz = midi_to_hz_f32(note.midi_note);
        let is_legato = is_melisma
            || (prev_end_probe >= 0.0 && (note.start_sec - prev_end_probe).abs() <= LEGATO_GAP_SEC);
        let start_hz = if is_legato {
            prev_hz_probe.unwrap_or(target_hz)
        } else {
            target_hz
        };
        let glide_dur = if is_legato {
            LEGATO_GLIDE_MAX_SEC.min(note.duration_sec * LEGATO_GLIDE_NOTE_FRAC)
        } else {
            0.0
        };
        let cond = SyllableVocalConditioning {
            syllable_text: &active_syl,
            f0_hz: start_hz,
            target_end_f0_hz: target_hz,
            glide_dur_sec: glide_dur,
            duration_sec: note.duration_sec.max(MIN_NOTE_DUR_SEC),
            vowel_hint: config.vowel.as_deref(),
            velocity: note.velocity,
        };
        let Some(decoded) =
            decode_conditioned_syllable_rvq(&cond, next_non_mel, is_jp, config.voice, tract_scale)
        else {
            return false;
        };
        decoded_per_note.push(decoded);
        prev_hz_probe = Some(target_hz);
        prev_end_probe = note.start_sec + note.duration_sec;
    }

    let mut state = NsfSingerState::new(resolve_named_five_formants(default_vowel), tract_scale);
    let mut active_syllable = String::from(default_vowel);
    let mut prev_target_hz: Option<f32> = None;
    let mut prev_end_sec = -1.0_f32;
    let mut sokuon_boundaries: Vec<(usize, usize)> = Vec::new();
    let inv_total = 1.0 / (total_frames.max(1) as f32);

    for (idx, (note, (neural_pcm, neural_sr))) in
        notes.iter().zip(decoded_per_note.iter()).enumerate()
    {
        let start_frame = ((note.start_sec.max(0.0) * sr).round() as usize).min(total_frames);
        let note_frames = ((note.duration_sec.max(MIN_NOTE_DUR_SEC) * sr).round() as usize).max(1);
        let end_frame = (start_frame + note_frames).min(total_frames);
        slices.push((start_frame as f32 * inv_total, end_frame as f32 * inv_total));

        let raw_text = note.text.trim();
        let is_melisma = raw_text == "_";
        if !is_melisma && !raw_text.is_empty() {
            active_syllable = String::from(raw_text);
        }
        syllables.push(if raw_text.is_empty() {
            active_syllable.clone()
        } else {
            String::from(raw_text)
        });

        let next_note = notes.get(idx + 1);
        let next_text = next_note.map(|n| n.text.trim());
        let target_hz = midi_to_hz_f32(note.midi_note);
        let is_legato_in = is_melisma
            || (prev_end_sec >= 0.0 && (note.start_sec - prev_end_sec).abs() <= LEGATO_GAP_SEC);
        let next_is_continuous = next_note.is_some_and(|n| {
            n.text.trim() == "_"
                || (n.start_sec - (note.start_sec + note.duration_sec)).abs() <= LEGATO_GAP_SEC
        });
        let start_hz = if is_legato_in {
            prev_target_hz.unwrap_or(target_hz)
        } else {
            target_hz
        };
        let glide_dur_sec = if is_legato_in && prev_target_hz.is_some() {
            LEGATO_GLIDE_MAX_SEC.min(note.duration_sec * LEGATO_GLIDE_NOTE_FRAC)
        } else {
            0.0
        };
        let plan = build_nsf_syllable_plan(
            if config.vowel.is_some() && raw_text.is_empty() {
                default_vowel
            } else {
                &active_syllable
            },
            next_text,
            config.vowel.as_deref(),
            is_jp,
        );
        let dst_len = end_frame.saturating_sub(start_frame);
        let bark_gains = extract_eight_band_bark_gains(neural_pcm, *neural_sr, dst_len);
        let neural_brightness = compute_neural_brightness_drive(neural_pcm, *neural_sr);
        let ctx = NsfNoteContext {
            plan,
            bark_gains: &bark_gains,
            neural_brightness,
            start_frame,
            end_frame,
            start_hz,
            target_hz,
            glide_dur_sec,
            dur_sec: note.duration_sec.max(MIN_NOTE_DUR_SEC),
            velocity: note.velocity,
            is_melisma,
            is_legato_in,
            next_is_continuous,
        };
        render_nsf_syllable(config, &ctx, sr, tract_scale, &mut state, (left, right));
        if is_jp
            && let Some(nt) = next_text
            && is_geminate_sokuon_pair(raw_text, nt)
        {
            sokuon_boundaries.push((end_frame, dst_len));
        }
        prev_target_hz = Some(target_hz);
        prev_end_sec = note.start_sec + note.duration_sec;
    }
    remove_dc_slice_in_place(&mut left[..total_frames], sr);
    remove_dc_slice_in_place(&mut right[..total_frames], sr);
    for (boundary, prev_len) in sokuon_boundaries {
        apply_sokuon_closure_envelope(&mut left[..total_frames], boundary, prev_len, sr);
        apply_sokuon_closure_envelope(&mut right[..total_frames], boundary, prev_len, sr);
    }
    soft_limit_buffer_in_place(&mut left[..total_frames]);
    soft_limit_buffer_in_place(&mut right[..total_frames]);
    true
}

/// Synthesizes a single-line [`SynthesizedVocal`] at `config.base_midi` via the RVQ / NSF pipeline.
#[must_use]
pub fn try_synthesize_ferrislm_rvq_vocal(
    config: &VocalSynthConfig,
    syllables: &[String],
) -> Option<SynthesizedVocal> {
    let sr = config.sample_rate.max(8_000.0);
    let syl_dur = config
        .syllable_duration_secs
        .clamp(MIN_SYLLABLE_DURATION_SECS, MAX_SYLLABLE_DURATION_SECS);
    let count = syllables.len().max(1);
    let mut notes = Vec::with_capacity(count);
    for (idx, syl) in syllables.iter().enumerate() {
        notes.push(SungSyllableNote {
            text: syl.clone(),
            midi_note: config.base_midi,
            start_sec: (idx as f32) * syl_dur,
            duration_sec: syl_dur,
            velocity: 0.90,
        });
    }
    if notes.is_empty() {
        notes.push(SungSyllableNote {
            text: String::from("aah"),
            midi_note: config.base_midi,
            start_sec: 0.0,
            duration_sec: syl_dur,
            velocity: 0.90,
        });
    }
    let total_dur = (notes.len() as f32) * syl_dur;
    let total_frames = MissingFloatExt::ceil(total_dur * sr) as usize;
    let mut left = vec![0.0_f32; total_frames];
    let mut right = vec![0.0_f32; total_frames];
    let mut slices = Vec::with_capacity(notes.len());
    let mut out_syllables = Vec::with_capacity(notes.len());
    let voice_cfg = VoiceSynthConfig::from(config);
    if !try_render_notes_with_ferrislm_rvq(
        &voice_cfg,
        &notes,
        sr,
        (&mut left, &mut right),
        (&mut slices, &mut out_syllables),
    ) {
        return None;
    }
    let mono_pcm: Vec<f32> = left
        .iter()
        .zip(&right)
        .map(|(&l, &r)| f32::midpoint(l, r))
        .collect();
    Some(SynthesizedVocal {
        pcm: mono_pcm,
        sample_rate: sr,
        channels: 1,
        base_midi: config.base_midi,
        slices,
        syllables: out_syllables,
    })
}
