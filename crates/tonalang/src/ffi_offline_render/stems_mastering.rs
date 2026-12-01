//! Tempo-map duration integration, multi-file workspace recomposition, mix-preserving
//! stem normalization, and 16/24-bit TPDF dither helpers (`M41.10`).

#[cfg(not(feature = "std"))]
extern crate std;

use alloc::{collections::BTreeMap, string::String, vec::Vec};

use audio_engine::{
    dsp::loudness_meter::LoudnessMeter,
    engine::input_capture::{WavEncodingFormat, encode_wav_bytes},
    modules::loudness_finalizer::programme_gain_db,
};
use fast_rands::{Rand as _, StdRand};

use crate::{
    lens::TonaDocumentLens,
    runtime::{
        subsystems_and_video::MasterTempoMap,
        types::{AutomationCurve, mark_superseded_automations, parse_automation_event},
    },
    types::CompiledGraph,
    workspace::{
        LaneWorkspace, TonaWorkspace, discover_tracks_from_main_imports,
        export_and_bundle::{
            AudioDitherMode, AudioExportFormat, AudioExportMasteringOptions,
            AudioNormalizationMode, StereoAudioPair, apply_audio_export_normalization,
            encode_stereo_pcm_to_flac,
        },
        join_lane_files,
    },
};

const NORMALIZE_PEAK_TARGET_DBTP: f32 = -1.0;
const NORMALIZE_STREAMING_TARGET_LUFS: f32 = -14.0;
const NORMALIZE_SILENCE_FLOOR_DB: f32 = -96.0;
const NORMALIZE_MIN_GAIN_DB: f32 = -48.0;
const NORMALIZE_MAX_GAIN_DB: f32 = 48.0;
const TPDF_DITHER_DEFAULT_SEED: u64 = 0x5649_4245_4110_3901;
const TPDF_16BIT_LSB: f32 = 1.0 / 32_768.0;
const TPDF_24BIT_LSB: f32 = 1.0 / 8_388_608.0;
const MIN_EFFECTIVE_BPM: f64 = 20.0;
const SECONDS_PER_MINUTE: f64 = 60.0;
const DEFAULT_FALLBACK_BEATS: f64 = 16.0;
const MIN_DERIVED_DURATION_SECS: f64 = 0.05;
const MAX_VIDEO_EXPORT_DURATION_SECS: f64 = 7_200.0;
const NAIVE_CONST_BPM_TOLERANCE_SECS: f64 = 0.05;

/// Recomposes a multi-file `main.tona` containing `use "tracks/..."` imports alongside
/// `workspace_files` (`tracks/*.tona`) into a single self-contained `Tona` buffer (`M41.10`).
#[must_use]
pub fn recompose_workspace_source_for_export(
    main_source: &str,
    workspace_files: &BTreeMap<String, String>,
) -> String {
    let effective_main = if main_source.trim().is_empty() {
        workspace_files
            .get("main.tona")
            .or_else(|| workspace_files.get("main.vs"))
            .map_or("", String::as_str)
    } else {
        main_source
    };
    let track_files: BTreeMap<String, String> = workspace_files
        .iter()
        .filter(|(k, v)| {
            *k != "main.tona"
                && *k != "main.vs"
                && *k != ".tona_project_meta.json"
                && *k != ".vibe_project_meta.json"
                && *k != "project_meta.json"
                && !v.trim().is_empty()
                && k.rsplit_once('.').is_some_and(|(_, ext)| {
                    ext.eq_ignore_ascii_case("tona") || ext.eq_ignore_ascii_case("vs")
                })
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if track_files.is_empty() {
        return String::from(effective_main);
    }
    let has_imports = !discover_tracks_from_main_imports(effective_main).is_empty();
    if !has_imports {
        return String::from(effective_main);
    }
    let ws = TonaWorkspace::from_bare_sources(String::from(effective_main), track_files);
    let lws = LaneWorkspace::from_tona_workspace(&ws);
    if lws.lanes.is_empty() {
        return String::from(effective_main);
    }
    join_lane_files(&lws)
}

/// Builds a [`MasterTempoMap`] from `graph` (when available) or constant `effective_bpm`.
#[must_use]
pub fn build_tempo_map_with_fallback_bpm(
    graph: Option<&CompiledGraph>,
    effective_bpm: f64,
) -> MasterTempoMap {
    let safe_bpm = if effective_bpm.is_finite() && effective_bpm > 0.0 {
        effective_bpm.max(MIN_EFFECTIVE_BPM)
    } else {
        120.0
    };
    let Some(g) = graph else {
        return MasterTempoMap::from_automations(safe_bpm, &[], 0.0);
    };
    let mut curves: Vec<AutomationCurve> =
        g.events.iter().filter_map(parse_automation_event).collect();
    mark_superseded_automations(&mut curves);
    let base = if g.bpm.is_finite() && g.bpm > 0.0 {
        g.bpm.max(MIN_EFFECTIVE_BPM)
    } else {
        safe_bpm
    };
    MasterTempoMap::from_automations(base, &curves, g.loop_length_beats)
}

/// Upper bound on tempo (BPM) across `effective_bpm` and all master `bpm` curves in `graph`.
#[must_use]
pub(super) fn max_possible_bpm_in_graph(graph: Option<&CompiledGraph>, effective_bpm: f64) -> f64 {
    let mut upper = effective_bpm.max(MIN_EFFECTIVE_BPM);
    let Some(g) = graph else {
        return upper;
    };
    if g.bpm.is_finite() && g.bpm > upper {
        upper = g.bpm;
    }
    for ev in &g.events {
        if let Some(curve) = parse_automation_event(ev)
            && curve.parameter == "bpm"
        {
            if curve.from.is_finite() {
                upper = upper.max(f64::from(curve.from));
            }
            if curve.to.is_finite() {
                upper = upper.max(f64::from(curve.to));
            }
        }
    }
    upper
}

/// Maximum `time_in_beats + duration_beats` across all events in `graph`.
#[must_use]
pub fn max_graph_event_end_beat(graph: &CompiledGraph) -> f64 {
    graph
        .events
        .iter()
        .filter_map(|ev| {
            if !ev.time_in_beats.is_finite() {
                return None;
            }
            let dur = ev
                .params
                .get(crate::types::constants::PARAM_DURATION_BEATS)
                .and_then(serde_json::Value::as_f64)
                .filter(|d| d.is_finite() && *d > 0.0)
                .unwrap_or(0.0);
            Some(ev.time_in_beats + dur)
        })
        .fold(0.0_f64, f64::max)
}

/// Computes total beat span of a song from `lens` and optional `graph`.
#[must_use]
pub fn compute_total_song_beats(lens: &TonaDocumentLens, graph: Option<&CompiledGraph>) -> f64 {
    let graph_beats = graph.map_or(0.0, |g| {
        let loop_b = if g.loop_length_beats.is_finite() && g.loop_length_beats > 0.0 {
            g.loop_length_beats
        } else {
            0.0
        };
        loop_b.max(max_graph_event_end_beat(g))
    });
    let last_sec_end = lens
        .sections
        .last()
        .map_or(0.0, |s| s.start_beat + s.duration_beats);
    let total = if graph_beats > 0.0 || last_sec_end > 0.0 {
        graph_beats.max(last_sec_end)
    } else {
        lens.sections.iter().map(|s| s.duration_beats).sum()
    };
    if total > 0.0 {
        total
    } else {
        DEFAULT_FALLBACK_BEATS
    }
}

/// Computes full-song export duration in seconds via [`MasterTempoMap::duration_secs_between`]
/// so songs with `bpm` ramps / ritardandos are never chopped early (`M41.10`).
#[must_use]
pub fn compute_tempo_map_song_duration_seconds(
    source: &str,
    graph: &CompiledGraph,
    fallback_bpm: f64,
) -> f64 {
    let lens = crate::lens::extract_document_lens(source);
    let effective_bpm = if graph.bpm.is_finite() && graph.bpm > 0.0 {
        graph.bpm
    } else if lens.bpm.is_finite() && lens.bpm > 0.0 {
        lens.bpm
    } else {
        fallback_bpm
    }
    .max(MIN_EFFECTIVE_BPM);
    let total_beats = compute_total_song_beats(&lens, Some(graph));
    let tempo_map = build_tempo_map_with_fallback_bpm(Some(graph), effective_bpm);
    tempo_map
        .duration_secs_between(0.0, total_beats)
        .clamp(MIN_DERIVED_DURATION_SECS, MAX_VIDEO_EXPORT_DURATION_SECS)
}

/// Scoped or full-song export beat-window query evaluated against [`MasterTempoMap`] (`M41.10`).
#[derive(Debug, Clone, Copy, Default)]
pub struct TempoMapWindowQuery<'a> {
    pub default_bpm: f64,
    pub explicit_duration_secs: Option<f64>,
    pub start_beat: Option<f64>,
    pub end_beat: Option<f64>,
    pub section_name: Option<&'a str>,
}

/// Resolves `(start_beat, end_beat, duration_seconds)` for scoped or full-song exports using
/// [`MasterTempoMap::duration_secs_between`] (`M41.10`).
#[must_use]
pub fn resolve_tempo_map_window_duration_seconds(
    lens: &TonaDocumentLens,
    graph: Option<&CompiledGraph>,
    query: TempoMapWindowQuery<'_>,
) -> (f64, f64, f64) {
    let base_bpm = if let Some(g) = graph
        && g.bpm.is_finite()
        && g.bpm > 0.0
    {
        g.bpm
    } else if lens.bpm.is_finite() && lens.bpm > 0.0 {
        lens.bpm
    } else {
        query.default_bpm
    };
    let effective_bpm = base_bpm.max(MIN_EFFECTIVE_BPM);

    let (sec_start, sec_end) = query
        .section_name
        .map(|raw| raw.trim().trim_start_matches('#').trim_start_matches(':'))
        .filter(|s| !s.is_empty())
        .and_then(|clean| {
            lens.sections
                .iter()
                .find(|s| s.name.trim_start_matches('#').eq_ignore_ascii_case(clean))
        })
        .map_or((None, None), |s| {
            (
                Some(s.start_beat.max(0.0)),
                Some(s.start_beat.max(0.0) + s.duration_beats.max(0.0)),
            )
        });

    let resolved_start = query
        .start_beat
        .filter(|b| b.is_finite() && *b >= 0.0)
        .or(sec_start)
        .unwrap_or(0.0)
        .max(0.0);
    let explicit_end = query
        .end_beat
        .filter(|b| b.is_finite())
        .or(sec_end)
        .filter(|&eb| eb > resolved_start);

    let total_song_beats = compute_total_song_beats(lens, graph);
    let target_end = match explicit_end {
        Some(end_beat) => end_beat,
        None if total_song_beats > resolved_start => total_song_beats,
        None => resolved_start + DEFAULT_FALLBACK_BEATS,
    };

    let tempo_map = build_tempo_map_with_fallback_bpm(graph, effective_bpm);
    let tempo_map_dur = tempo_map
        .duration_secs_between(resolved_start, target_end)
        .max(MIN_DERIVED_DURATION_SECS);
    let naive_const_dur = ((target_end - resolved_start).max(0.0)
        * (SECONDS_PER_MINUTE / effective_bpm))
        .max(MIN_DERIVED_DURATION_SECS);

    let final_dur = match query
        .explicit_duration_secs
        .filter(|d| d.is_finite() && *d > 0.0)
    {
        Some(d) => {
            if !tempo_map.is_constant()
                && (d - naive_const_dur).abs() <= NAIVE_CONST_BPM_TOLERANCE_SECS
            {
                tempo_map_dur
            } else {
                d
            }
        }
        None => tempo_map_dur,
    };
    let final_end = if explicit_end.is_some() || query.explicit_duration_secs.is_none() {
        target_end
    } else {
        tempo_map
            .beat_after_duration_secs(resolved_start, final_dur)
            .max(resolved_start)
    };
    (resolved_start, final_end, final_dur)
}

/// Computes ONE master-derived unity gain offset `(gain_db, linear_gain)` from `(master_left, master_right)`
/// so normalizing `Stems ZIP` applies an identical linear gain scalar across every stem (`M41.10`).
#[must_use]
pub fn compute_shared_master_normalization_gain(
    master_left: &[f32],
    master_right: &[f32],
    sample_rate: u32,
    mode: AudioNormalizationMode,
) -> (f32, f32) {
    let frames = master_left.len().min(master_right.len());
    if frames == 0 || mode == AudioNormalizationMode::Off {
        return (0.0, 1.0);
    }
    let true_peak_dbtp = crate::analysis::digital_artifacts::measure_true_peak_dbtp(
        &master_left[..frames],
        &master_right[..frames],
    );
    if !true_peak_dbtp.is_finite() || true_peak_dbtp <= NORMALIZE_SILENCE_FLOOR_DB {
        return (0.0, 1.0);
    }
    let ceiling_max_gain_db = NORMALIZE_PEAK_TARGET_DBTP - true_peak_dbtp;
    let gain_db = match mode {
        AudioNormalizationMode::Off => 0.0,
        AudioNormalizationMode::PeakMinus1Dbtp => {
            ceiling_max_gain_db.clamp(NORMALIZE_MIN_GAIN_DB, NORMALIZE_MAX_GAIN_DB)
        }
        AudioNormalizationMode::LufsMinus14Streaming => {
            let sr = sample_rate.max(8_000) as f32;
            let mut meter = LoudnessMeter::new(sr, 2);
            let mut energy_sum = 0.0_f64;
            for (&l, &r) in master_left[..frames].iter().zip(&master_right[..frames]) {
                meter.push_frame(&[l, r]);
                energy_sum += f64::from(l) * f64::from(l) + f64::from(r) * f64::from(r);
            }
            let measured_lufs = meter
                .integrated_lufs_f32()
                .filter(|v| v.is_finite())
                .unwrap_or_else(|| {
                    let mean_pwr = energy_sum / (frames as f64);
                    if mean_pwr <= 1e-12 {
                        NORMALIZE_SILENCE_FLOOR_DB
                    } else {
                        (-0.691 + 10.0 * libm::log10(mean_pwr)) as f32
                    }
                });
            if !measured_lufs.is_finite() || measured_lufs <= NORMALIZE_SILENCE_FLOOR_DB {
                return (0.0, 1.0);
            }
            let lufs_gain_db = programme_gain_db(measured_lufs, NORMALIZE_STREAMING_TARGET_LUFS)
                .clamp(NORMALIZE_MIN_GAIN_DB, NORMALIZE_MAX_GAIN_DB);
            lufs_gain_db
                .min(ceiling_max_gain_db)
                .clamp(NORMALIZE_MIN_GAIN_DB, NORMALIZE_MAX_GAIN_DB)
        }
    };
    let linear_gain = libm::powf(10.0, gain_db * 0.05);
    (gain_db, linear_gain)
}

/// Applies Triangular Probability Density Function (TPDF) dither scaled to 16-bit (`2^-15`) or
/// 24-bit (`2^-23`) integer PCM LSB using `fast_rands::StdRand` (`M41.10`).
pub fn apply_tpdf_dither_for_bit_depth(
    left: &mut [f32],
    right: &mut [f32],
    bit_depth: u16,
    seed: u64,
) {
    let lsb = match bit_depth {
        16 => TPDF_16BIT_LSB,
        24 => TPDF_24BIT_LSB,
        _ => return,
    };
    let mut rng = StdRand::with_seed(seed | 1);
    let mut next_tpdf = || -> f32 {
        let u1 = (rng.next() >> 40) as f32 / ((1_u64 << 24) as f32);
        let u2 = (rng.next() >> 40) as f32 / ((1_u64 << 24) as f32);
        (u1 - u2) * lsb
    };
    for sample in left.iter_mut().chain(right.iter_mut()) {
        if sample.is_finite() {
            *sample = (*sample + next_tpdf()).clamp(-1.0, 1.0);
        }
    }
}

fn encode_pcm_pair_without_mastering(
    proc_l: &[f32],
    proc_r: &[f32],
    options: AudioExportMasteringOptions,
) -> Result<Vec<u8>, String> {
    match options.format {
        AudioExportFormat::Flac => {
            encode_stereo_pcm_to_flac(proc_l, proc_r, options.sample_rate, options.bit_depth)
        }
        AudioExportFormat::Wav => {
            let fmt = match options.bit_depth {
                24 => WavEncodingFormat::Pcm24,
                32 => WavEncodingFormat::Float32,
                _ => WavEncodingFormat::Pcm16,
            };
            let interleaved: Vec<f32> = proc_l
                .iter()
                .zip(proc_r.iter())
                .flat_map(|(&l, &r)| [l, r])
                .collect();
            Ok(encode_wav_bytes(&interleaved, 2, options.sample_rate, fmt).0)
        }
    }
}

/// Applies normalization + optional `16`-bit or `24`-bit TPDF dither and encodes stereo PCM
/// into WAV (`16`/`24`/`32f` IEEE float) or lossless FLAC (`16`/`24`-bit) (`M41.10`).
///
/// # Errors
///
/// Returns an error string if the input buffer is empty or WAV/FLAC encoding fails.
pub fn encode_mastered_stereo_audio_full(
    left: &[f32],
    right: &[f32],
    options: AudioExportMasteringOptions,
) -> Result<(Vec<u8>, StereoAudioPair), String> {
    let frames = left.len().min(right.len());
    if frames == 0 {
        return Err(String::from("Cannot export empty stereo audio buffer"));
    }
    let (mut proc_l, mut proc_r) = (left[..frames].to_vec(), right[..frames].to_vec());
    let applied_db = apply_audio_export_normalization(
        &mut proc_l,
        &mut proc_r,
        options.sample_rate,
        options.normalize,
    );
    tracing::debug!(applied_db, "applied master export normalization");
    if options.dither == AudioDitherMode::Tpdf16Bit {
        apply_tpdf_dither_for_bit_depth(
            &mut proc_l,
            &mut proc_r,
            options.bit_depth,
            TPDF_DITHER_DEFAULT_SEED,
        );
    }
    let encoded = encode_pcm_pair_without_mastering(&proc_l, &proc_r, options)?;
    Ok((encoded, (proc_l, proc_r)))
}

/// Applies a shared master-derived `linear_gain` scalar + optional `16`/`24`-bit TPDF dither
/// to a single stem so all normalized stems in `Stems ZIP` preserve exact mix balance (`M41.10`).
///
/// # Errors
///
/// Returns an error string if the input buffer is empty or WAV/FLAC encoding fails.
pub fn encode_stem_with_shared_gain(
    left: &[f32],
    right: &[f32],
    linear_gain: f32,
    options: AudioExportMasteringOptions,
    dither_seed_offset: u64,
) -> Result<(Vec<u8>, StereoAudioPair), String> {
    let frames = left.len().min(right.len());
    if frames == 0 {
        return Err(String::from("Cannot export empty stem audio buffer"));
    }
    let gain = if linear_gain.is_finite() && linear_gain >= 0.0 {
        linear_gain
    } else {
        1.0
    };
    let mut proc_l = Vec::with_capacity(frames);
    let mut proc_r = Vec::with_capacity(frames);
    for i in 0..frames {
        let l = if left[i].is_finite() {
            (left[i] * gain).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let r = if right[i].is_finite() {
            (right[i] * gain).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        proc_l.push(l);
        proc_r.push(r);
    }
    if options.dither == AudioDitherMode::Tpdf16Bit {
        apply_tpdf_dither_for_bit_depth(
            &mut proc_l,
            &mut proc_r,
            options.bit_depth,
            TPDF_DITHER_DEFAULT_SEED.wrapping_add(dither_seed_offset.wrapping_mul(0x9E37_79B9)),
        );
    }
    let encoded = encode_pcm_pair_without_mastering(&proc_l, &proc_r, options)?;
    Ok((encoded, (proc_l, proc_r)))
}
