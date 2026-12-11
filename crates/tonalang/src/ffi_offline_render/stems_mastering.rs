//! Tempo-map duration integration, multi-file workspace recomposition, mix-preserving
//! stem normalization, and 16/24-bit TPDF dither helpers (`M41.10`).

#[cfg(not(feature = "std"))]
extern crate std;

use alloc::{collections::BTreeMap, string::String, vec::Vec};

use audio_engine::{
    dsp::loudness_meter::LoudnessMeter,
    engine::input_capture::{WavEncodingFormat, encode_stereo_wav_bytes_raw},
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
    let discovered = discover_tracks_from_main_imports(effective_main);
    if discovered.is_empty() {
        return String::from(effective_main);
    }
    let imported_track_files: BTreeMap<String, String> = track_files
        .into_iter()
        .filter(|(k, _)| {
            let k_stem = k
                .rsplit('/')
                .next()
                .unwrap_or(k.as_str())
                .rsplit_once('.')
                .map_or(k.as_str(), |(s, _)| s);
            discovered.iter().any(|(imp_path, track_id)| {
                let imp_stem = imp_path
                    .rsplit('/')
                    .next()
                    .unwrap_or(imp_path.as_str())
                    .rsplit_once('.')
                    .map_or(imp_path.as_str(), |(s, _)| s);
                k == imp_path
                    || k.ends_with(imp_path.as_str())
                    || k_stem == imp_stem
                    || k_stem == track_id
            })
        })
        .collect();
    if imported_track_files.is_empty() {
        return String::from(effective_main);
    }
    let ws = TonaWorkspace::from_bare_sources(String::from(effective_main), imported_track_files);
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
            Ok(encode_stereo_wav_bytes_raw(
                proc_l,
                proc_r,
                options.sample_rate,
                fmt,
            ))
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

/// Maximum simultaneous stereo `f32` PCM buffer budget (`512 MiB`) for `PreBusDry` single-pass stems.
///
/// Prevents 2 GiB `wasm32` heaps from exhausting linear memory on multi-minute 20+ track
/// arrangements (exceeding this automatically streams stems one by one).
pub const MAX_SINGLE_PASS_PREBUS_STEM_BUFFER_BYTES: usize = 512 * 1024 * 1024;

/// Stem signal tap mode for offline stems rendering (`SPEC.md` §15 / Studio Export).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StemRenderMode {
    /// Default mix-exact stems: direct top-level channels tap in Pass 0 while sub-bus-routed
    /// tracks render through their shared sub-bus & master chain one by one.
    #[default]
    PostBusIsolated,
    /// Fast single-pass pre-bus stems: taps each track's private chain tail directly inside Pass 0
    /// (`~2x` faster on bus-heavy arrangements) when total PCM fits within
    /// [`MAX_SINGLE_PASS_PREBUS_STEM_BUFFER_BYTES`].
    PreBusDry,
}

impl StemRenderMode {
    /// Parses an optional request slug (`"pre_bus"` / `"pre_bus_dry"` / `"dry"` vs default `"post_bus"`).
    #[must_use]
    pub fn from_slug(raw: Option<&str>) -> Self {
        match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("pre_bus" | "pre_bus_dry" | "prebus" | "dry") => Self::PreBusDry,
            _ => Self::PostBusIsolated,
        }
    }

    /// Canonical wire slug for telemetry and export DTOs.
    #[must_use]
    pub const fn as_slug(self) -> &'static str {
        match self {
            Self::PostBusIsolated => "post_bus",
            Self::PreBusDry => "pre_bus",
        }
    }
}

/// Resolves single-pass `MixerChannelStem` taps and per-track fallback flags for `track_ids`.
#[must_use]
pub(super) fn classify_requested_stem_channels(
    runtime: &crate::runtime::AudioRuntime,
    track_ids: &[String],
    estimated_frames: usize,
    stem_mode: StemRenderMode,
) -> (Vec<crate::stem_export::MixerChannelStem>, Vec<bool>, bool) {
    let classified = runtime
        .current_graph
        .as_ref()
        .map_or_else(Vec::new, crate::stem_export::classify_mixer_channel_stems);
    let stereo_f32_bytes_per_stem = estimated_frames.saturating_mul(8);
    let total_prebus_bytes =
        stereo_f32_bytes_per_stem.saturating_mul(track_ids.len().saturating_add(1));
    let allow_prebus_single_pass = stem_mode == StemRenderMode::PreBusDry
        && total_prebus_bytes <= MAX_SINGLE_PASS_PREBUS_STEM_BUFFER_BYTES;

    let mut channels = alloc::vec::Vec::with_capacity(track_ids.len());
    let mut is_fallback = alloc::vec![false; track_ids.len()];
    let mut any_fallback = false;
    for (idx, tid) in track_ids.iter().enumerate() {
        let norm_tid = crate::lens::normalize_track_stem_key(tid);
        let frozen_tid = alloc::format!("{}{tid}", crate::workspace::freeze::FROZEN_NODE_PREFIX);
        if allow_prebus_single_pass
            && let Some(tail_name) = crate::evaluator::bounce::resolve_track_chain_tail_name(
                runtime, tid,
            )
            .or_else(|| {
                crate::evaluator::bounce::resolve_track_chain_tail_name(runtime, &frozen_tid)
            })
        {
            channels.push(crate::stem_export::MixerChannelStem {
                channel_id: tid.clone(),
                tail_node_ids: alloc::vec![tail_name],
            });
            continue;
        }
        if let Some(matched) = classified.iter().find(|ch| {
            let stripped = ch
                .channel_id
                .strip_prefix(crate::workspace::freeze::FROZEN_NODE_PREFIX)
                .unwrap_or(&ch.channel_id);
            stripped.eq_ignore_ascii_case(tid)
                || crate::lens::normalize_track_stem_key(stripped) == norm_tid
        }) {
            channels.push(matched.clone());
        } else {
            let routed_indirectly = runtime.current_graph.as_ref().is_some_and(|g| {
                g.connections.iter().any(|c| {
                    let src = c
                        .source_id
                        .strip_prefix(crate::workspace::freeze::FROZEN_NODE_PREFIX)
                        .unwrap_or(&c.source_id);
                    !c.is_modulation
                        && c.target_param.is_none()
                        && (src.eq_ignore_ascii_case(tid)
                            || crate::lens::normalize_track_stem_key(src) == norm_tid)
                })
            });
            if routed_indirectly {
                is_fallback[idx] = true;
                any_fallback = true;
            }
            channels.push(crate::stem_export::MixerChannelStem {
                channel_id: tid.clone(),
                tail_node_ids: alloc::vec::Vec::new(),
            });
        }
    }
    (channels, is_fallback, any_fallback)
}

/// In-place variant of [`encode_stem_with_shared_gain`] that mutates caller-owned stereo buffers
/// directly so callers that discard processed PCM avoid an extra per-stem stereo allocation.
///
/// # Errors
///
/// Returns an error string if the input buffer is empty or WAV/FLAC encoding fails.
pub fn encode_stem_in_place_with_shared_gain(
    left: &mut [f32],
    right: &mut [f32],
    linear_gain: f32,
    options: AudioExportMasteringOptions,
    dither_seed_offset: u64,
) -> Result<Vec<u8>, String> {
    let frames = left.len().min(right.len());
    if frames == 0 {
        return Err(String::from("Cannot export empty stem audio buffer"));
    }
    let gain = if linear_gain.is_finite() && linear_gain >= 0.0 {
        linear_gain
    } else {
        1.0
    };
    let proc_l = &mut left[..frames];
    let proc_r = &mut right[..frames];
    for sample in proc_l.iter_mut() {
        *sample = if sample.is_finite() {
            (*sample * gain).clamp(-1.0, 1.0)
        } else {
            0.0
        };
    }
    for sample in proc_r.iter_mut() {
        *sample = if sample.is_finite() {
            (*sample * gain).clamp(-1.0, 1.0)
        } else {
            0.0
        };
    }
    if options.dither == AudioDitherMode::Tpdf16Bit {
        apply_tpdf_dither_for_bit_depth(
            proc_l,
            proc_r,
            options.bit_depth,
            TPDF_DITHER_DEFAULT_SEED.wrapping_add(dither_seed_offset.wrapping_mul(0x9E37_79B9)),
        );
    }
    encode_pcm_pair_without_mastering(proc_l, proc_r, options)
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
    let mut proc_l = left[..frames].to_vec();
    let mut proc_r = right[..frames].to_vec();
    let encoded = encode_stem_in_place_with_shared_gain(
        &mut proc_l,
        &mut proc_r,
        linear_gain,
        options,
        dither_seed_offset,
    )?;
    Ok((encoded, (proc_l, proc_r)))
}

#[cfg(test)]
mod tests {
    use audio_engine::engine::input_capture::{WavEncodingFormat, encode_wav_bytes};

    use super::*;

    #[test]
    fn test_encode_stem_in_place_matches_allocating_encoder_bit_for_bit() {
        let left = alloc::vec![0.0, 0.25, -0.75, 1.8, f32::NAN, f32::INFINITY, -0.125, 0.5];
        let right = alloc::vec![-0.5, 0.125, 0.9, -2.1, f32::NEG_INFINITY, 0.0, 0.33, -0.25];
        let opts = AudioExportMasteringOptions {
            format: AudioExportFormat::Wav,
            sample_rate: 48_000,
            bit_depth: 24,
            dither: AudioDitherMode::Tpdf16Bit,
            normalize: AudioNormalizationMode::Off,
        };

        let (expected_bytes, (expected_l, expected_r)) =
            encode_stem_with_shared_gain(&left, &right, 0.85, opts, 7)
                .expect("allocating stem encode must succeed");
        let mut in_place_l = left;
        let mut in_place_r = right;
        let actual_bytes =
            encode_stem_in_place_with_shared_gain(&mut in_place_l, &mut in_place_r, 0.85, opts, 7)
                .expect("in-place stem encode must succeed");

        assert_eq!(actual_bytes, expected_bytes);
        assert_eq!(in_place_l, expected_l);
        assert_eq!(in_place_r, expected_r);
    }

    #[test]
    fn test_encode_stereo_wav_bytes_raw_matches_encode_wav_bytes_all_formats() {
        let left = alloc::vec![-1.2, -0.5, 0.0, 0.125, 0.75, 1.0, 1.4];
        let right = alloc::vec![1.1, 0.33, -0.001, 0.0, -0.99, 0.42, -1.5];
        let interleaved: Vec<f32> = left
            .iter()
            .zip(right.iter())
            .flat_map(|(&l, &r)| [l, r])
            .collect();
        for fmt in [
            WavEncodingFormat::Pcm16,
            WavEncodingFormat::Pcm24,
            WavEncodingFormat::Float32,
        ] {
            let (expected, _sha) = encode_wav_bytes(&interleaved, 2, 48_000, fmt);
            let actual = encode_stereo_wav_bytes_raw(&left, &right, 48_000, fmt);
            assert_eq!(actual, expected, "planar raw WAV mismatch for {fmt:?}");
        }
    }

    #[test]
    fn test_isolate_stem_prunes_unreachable_sibling_nodes_keeping_sidechain() {
        let src = r#"bpm: 120
automix: off
kick = Drum(#kick, gain: 0.9)
kick_eq = Eq(low_freq: 95hz, low: 0db)
bass = PolySynth(waveform: #saw, gain: 0.35)
bass_duck = Compressor(thresh: -30db, ratio: 12, attack: 1ms, release: 80ms)
unused_pad = PolySynth(waveform: #sine, gain: 0.2)
unused_rev = Reverb(mix: 0.5)

kick > kick_eq > master
kick_eq > bass_duck.sidechain
bass > bass_duck > master
unused_pad > unused_rev > master

#loop 1bar {
    kick [x x x x]
    bass [C2:4]
    unused_pad [C4:4]
}
"#;
        let compiled = crate::evaluator::bounce::compile_source_with_sample_keys(src, None, &[]);
        let mut graph = compiled.graph.expect("graph compiles");
        assert!(graph.nodes.contains_key("unused_pad"));
        assert!(graph.nodes.contains_key("unused_rev"));

        crate::evaluator::bounce::isolate_stem_target_in_graph(
            &mut graph,
            "bass",
            &[String::from("bass")],
        );
        assert!(graph.nodes.contains_key("bass"));
        assert!(graph.nodes.contains_key("bass_duck"));
        assert!(
            graph.nodes.contains_key("kick") && graph.nodes.contains_key("kick_eq"),
            "2-hop sidechain source chain must be preserved"
        );
        let kick_muted = graph
            .nodes
            .get("kick")
            .and_then(|n| n.params.get("muted"))
            .and_then(serde_json::Value::as_bool)
            .is_some_and(|b| b);
        assert!(!kick_muted, "2-hop sidechain generator must remain unmuted");
        assert!(
            graph
                .events
                .iter()
                .any(|e| e.target_id.eq_ignore_ascii_case("kick")),
            "sidechain generator note events must survive stem isolation"
        );
        assert!(
            !graph.nodes.contains_key("unused_pad") && !graph.nodes.contains_key("unused_rev"),
            "unreachable sibling generator and FX chain must be pruned"
        );

        // Render isolated ducked bass vs bass without kick events -> sidechain must audibly reduce RMS!
        let mut no_kick_graph = graph.clone();
        no_kick_graph
            .events
            .retain(|e| !e.target_id.eq_ignore_ascii_case("kick"));

        let mut rt_ducked = crate::runtime::AudioRuntime::new(24_000.0);
        rt_ducked.load_graph(graph, false);
        let (ducked_l, _) = rt_ducked.render_offline(1.0);

        let mut rt_unducked = crate::runtime::AudioRuntime::new(24_000.0);
        rt_unducked.load_graph(no_kick_graph, false);
        let (unducked_l, _) = rt_unducked.render_offline(1.0);

        let rms = |buf: &[f32]| -> f64 {
            (buf.iter()
                .map(|&s| f64::from(s) * f64::from(s))
                .sum::<f64>()
                / buf.len() as f64)
                .sqrt()
        };
        let ducked_rms = rms(&ducked_l);
        let unducked_rms = rms(&unducked_l);
        assert!(
            ducked_rms > 0.005 && ducked_rms < unducked_rms * 0.92,
            "isolated stem must exhibit genuine sidechain ducking (ducked={ducked_rms}, unducked={unducked_rms})"
        );
    }

    #[test]
    fn test_pre_bus_dry_stem_mode_taps_sub_bus_tracks_in_single_pass() {
        let src = r#"bpm: 120
automix: off
drum_bus = Compressor(thresh: -12db, ratio: 3)
kick = Drum(#kick, gain: 0.5)
snare = Drum(#snare, gain: 0.4)
kick > drum_bus > master
snare > drum_bus
#loop 1bar {
    kick  [x _ x _]
    snare [_ x _ x]
}
"#;
        let lens = crate::lens::extract_document_lens(src);
        let sample_bank = BTreeMap::new();
        let req = super::super::OfflineRenderRequest {
            duration_seconds: Some(1.0),
            sample_rate: Some(24_000),
            bit_depth: Some(16),
            ..Default::default()
        };
        let track_ids = alloc::vec![String::from("kick"), String::from("snare")];
        let mut tracks = alloc::vec::Vec::new();
        let meta = super::super::try_stream_offline_stems_single_pass(
            src,
            &lens,
            &sample_bank,
            super::super::OfflineStemsStreamSpec {
                defaults: super::super::OfflineRenderDefaults {
                    sample_rate: 24_000.0,
                    bpm: 120.0,
                },
                request: &req,
                track_ids: &track_ids,
                stem_mode: StemRenderMode::PreBusDry,
                base_dir: None,
            },
            |chunk| {
                if let super::super::OfflineStemChunk::Track { track_id, left, .. } = chunk {
                    let peak = left.iter().fold(0.0_f32, |a, &x| a.max(x.abs()));
                    tracks.push((String::from(track_id), peak));
                }
                Ok(())
            },
        )
        .expect("pre_bus single-pass render must succeed");
        assert_eq!(meta.sample_rate, 24_000);
        assert_eq!(tracks.len(), 2);
        assert!(tracks[0].1 > 0.01 && tracks[1].1 > 0.01, "{tracks:?}");
    }
}
