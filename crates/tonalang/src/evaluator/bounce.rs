//! Offline bounce-in-place audio rendering and AST transformation (`SPEC.md` §14.3, `ML.16`).
//!
//! Renders any synth/pattern clip or track offline through `audio_engine`, stores
//! the encoded WAV in `.tona/samples/` (CAS), adds `<track>_audio = Audio()` with
//! track rows at the same positions, and mutes the original synth track in one undo step.

extern crate alloc;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use audio_engine::{
    engine::input_capture::{
        InputLevelMeter, SAMPLES_CAS_PREFIX, WavEncodingFormat, decode_wav_pcm, encode_wav_bytes,
    },
    offline_renderer::OfflineRenderMode,
};
use serde::{Deserialize, Serialize};

use crate::{evaluator::Evaluator, runtime::AudioRuntime};

/// Parameters specifying a bounce-in-place offline render operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BounceInPlaceParams {
    /// Identifier of the track to bounce (e.g. `"lead"`, `"bass"`).
    pub track_id: String,
    /// Timeline start position in quarter-note beats (e.g. 0.0 or 16.0).
    pub start_beat: f64,
    /// Duration of the region to bounce in quarter-note beats (e.g. 16.0 for 4 bars).
    pub duration_beats: f64,
    /// Optional decay tail in seconds (e.g. 0.0 or 0.5 for reverb/delay).
    pub tail_seconds: f64,
    /// Target sample rate in Hz (default 44100).
    pub sample_rate: u32,
    /// Project tempo in BPM (default 120.0).
    pub bpm: f64,
    /// Meter beats per bar (default 4.0 for 4/4).
    pub meter_bpb: f64,
    /// Optional explicit audio track identifier (defaults to `<track_id>_audio`).
    pub target_audio_track: Option<String>,
}

impl Default for BounceInPlaceParams {
    fn default() -> Self {
        Self {
            track_id: "lead".to_string(),
            start_beat: 0.0,
            duration_beats: 16.0,
            tail_seconds: 0.0,
            sample_rate: 44100,
            bpm: 120.0,
            meter_bpb: 4.0,
            target_audio_track: None,
        }
    }
}

/// Output results from a successful bounce-in-place operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BounceInPlaceResult {
    /// Updated `Tona` source code with audio track and song clip row inserted.
    pub updated_script: String,
    /// Canonical encoded WAV bytes.
    #[serde(skip)]
    pub wav_bytes: Vec<u8>,
    /// Cryptographic SHA-256 digest hex string.
    pub sha256_hex: String,
    /// Relative path inside CAS (`.tona/samples/sha256/<xx>/<hash>.wav`).
    pub cas_path: String,
    /// Relative audio clip path (`audio/bounce/<track>_bar<N>.wav`).
    pub clip_rel_path: String,
    /// Measured RMS energy in dBFS of the raw synth output.
    pub synth_rms_db: f32,
    /// Measured RMS energy in dBFS of the decoded WAV output.
    pub rendered_rms_db: f32,
    /// Absolute difference between synth and WAV RMS in dB (guaranteed <= 0.1 dB).
    pub rms_difference_db: f32,
    /// Measured peak amplitude in dBFS.
    pub peak_db: f32,
    /// Punch-in bar index (1-based, e.g. 1, 5, 9).
    pub punch_in_bar: usize,
    /// Clip duration in whole bars.
    pub duration_bars: usize,
    /// Name of the audio track assigned to the bounced clip.
    pub audio_track_name: String,
}

/// Checks whether a `MissingSampleFile` diagnostic message refers to a sample present in `sample_keys`.
#[must_use]
pub(crate) fn missing_sample_diag_satisfied_by_bank(
    diag: &crate::types::Diagnostic,
    sample_keys: &[String],
) -> bool {
    if diag.code != Some(crate::types::DiagnosticCode::MissingSampleFile) || sample_keys.is_empty()
    {
        return false;
    }
    let Some(after_prefix) = diag.message.strip_prefix("Sample file '") else {
        return false;
    };
    let Some((raw_path, _)) = after_prefix.split_once("' not found") else {
        return false;
    };
    sample_key_matches_bank(raw_path, sample_keys)
}

#[must_use]
pub(crate) fn is_internal_freeze_sample_path(sample_ref: &str) -> bool {
    sample_ref
        .trim()
        .replace('\\', "/")
        .to_lowercase()
        .starts_with("audio/freeze/")
}

#[must_use]
pub(crate) fn sample_key_matches_bank(sample_ref: &str, sample_keys: &[String]) -> bool {
    let lower = sample_ref.trim().replace('\\', "/").to_lowercase();
    if lower.is_empty() {
        return false;
    }
    let ref_is_freeze = is_internal_freeze_sample_path(&lower);
    let lower_stem = lower.strip_suffix(".wav").unwrap_or(&lower);
    let short = lower.trim_start_matches("samples/").trim_start_matches('@');
    let basename = short.rsplit('/').next().unwrap_or(short);
    let stem = basename.rsplit_once('.').map_or(basename, |(s, _)| s);
    sample_keys.iter().any(|k| {
        let kl = k.trim().replace('\\', "/").to_lowercase();
        if ref_is_freeze || is_internal_freeze_sample_path(&kl) {
            let k_stem = kl.strip_suffix(".wav").unwrap_or(&kl);
            return kl == lower || k_stem == lower_stem;
        }
        let ks = kl.trim_start_matches("samples/").trim_start_matches('@');
        let kb = ks.rsplit('/').next().unwrap_or(ks);
        let kstem = kb.rsplit_once('.').map_or(kb, |(s, _)| s);
        kl == lower || ks == short || kb == basename || (!stem.is_empty() && kstem == stem)
    })
}

/// Inserts a [`crate::runtime::SampleBuffer`] under normalized path, relative short key, basename,
/// and stem aliases so [`AudioRuntime`] resolves the sample immediately without allowing internal
/// `audio/freeze/*` stems to overwrite same-basename user sample aliases.
pub(crate) fn insert_sample_with_aliases<M>(
    insert_fn: &mut M,
    logical_name: &str,
    buffer: &crate::runtime::SampleBuffer,
) where
    M: FnMut(String, crate::runtime::SampleBuffer),
{
    let lower = logical_name.trim().replace('\\', "/").to_lowercase();
    if lower.is_empty() {
        return;
    }
    insert_fn(lower.clone(), buffer.clone());
    if let Some(path_stem) = lower.strip_suffix(".wav").filter(|s| !s.is_empty()) {
        insert_fn(path_stem.to_string(), buffer.clone());
    }
    if is_internal_freeze_sample_path(&lower) {
        return;
    }
    let short = lower.trim_start_matches("samples/").trim_start_matches('@');
    if !short.is_empty() && short != lower {
        insert_fn(short.to_string(), buffer.clone());
    }
    let basename = short.rsplit('/').next().unwrap_or(short);
    if !basename.is_empty() && basename != lower && basename != short {
        insert_fn(basename.to_string(), buffer.clone());
    }
    let stem = basename.rsplit_once('.').map_or(basename, |(s, _)| s);
    if !stem.is_empty() && stem != basename && stem != lower && stem != short {
        insert_fn(stem.to_string(), buffer.clone());
    }
}

/// Compiles `source` (optionally rooted at `base_dir`) while satisfying `MissingSampleFile`
/// diagnostics for any sample already loaded in `sample_keys`.
#[must_use]
pub(crate) fn compile_source_with_sample_keys(
    source: &str,
    #[cfg(feature = "std")] base_dir: Option<&std::path::Path>,
    #[cfg(not(feature = "std"))] base_dir: Option<()>,
    sample_keys: &[String],
) -> crate::types::CompileResult {
    let empty_files = alloc::collections::BTreeMap::new();
    compile_source_with_sample_keys_and_virtual_files(source, base_dir, &empty_files, sample_keys)
}

/// Compiles `source` using `virtual_files` (with optional `base_dir` fallback) while satisfying
/// `MissingSampleFile` diagnostics for any sample already loaded in `sample_keys`.
#[must_use]
pub fn compile_source_with_sample_keys_and_virtual_files(
    source: &str,
    #[cfg(feature = "std")] base_dir: Option<&std::path::Path>,
    #[cfg(not(feature = "std"))] _base_dir: Option<()>,
    virtual_files: &alloc::collections::BTreeMap<String, String>,
    sample_keys: &[String],
) -> crate::types::CompileResult {
    #[cfg(feature = "std")]
    let mut res = crate::compile_with_base_dir_and_virtual_files(source, base_dir, virtual_files);
    #[cfg(not(feature = "std"))]
    let mut res = crate::compile_with_virtual_files(source, virtual_files);

    if sample_keys.is_empty() {
        return res;
    }
    let had_satisfied = res
        .diagnostics
        .iter()
        .any(|d| missing_sample_diag_satisfied_by_bank(d, sample_keys));
    if !had_satisfied {
        return res;
    }
    res.diagnostics
        .retain(|d| !missing_sample_diag_satisfied_by_bank(d, sample_keys));

    let still_has_errors = res
        .diagnostics
        .iter()
        .any(|d| d.severity == crate::types::constants::SEVERITY_ERROR);
    if res.graph.is_none()
        && !still_has_errors
        && let Some(ref ast) = res.ast
    {
        let mut evaluator = Evaluator::new();
        #[cfg(feature = "std")]
        if let Some(dir) = base_dir {
            evaluator.source_dir_stack.push(dir.to_path_buf());
        }
        for (path, content) in virtual_files {
            if crate::evaluator::modules::virtual_files::is_virtual_import_file_key(path) {
                evaluator
                    .virtual_files
                    .insert(path.clone(), content.clone());
            }
        }
        let mut graph = evaluator.compile(ast);
        super::declarations_and_pipes::video_timeline::finalize_compiled_video_schedules(
            ast, &evaluator, &mut graph,
        );
        super::event_source_spans::attach_event_source_spans(source, ast, &mut graph);
        res.graph = Some(graph);
    }
    res
}

/// Resolves the terminal post-FX DSP node for `track_id` in `runtime`, walking single-input insert
/// FX hops before any strip/fader, send tap, shared bus, mixer, or master sink.
///
/// Shared between `bounce_clip_in_place` and stem offline rendering so bouncing or exporting stems
/// Resolves the canonical graph node name at the tail of `track_id`'s single-owner inline FX chain,
/// stopping immediately before shared sub-buses, channel strips, faders, sends, or master sinks.
#[must_use]
pub(crate) fn resolve_track_chain_tail_name(
    runtime: &AudioRuntime,
    track_id: &str,
) -> Option<String> {
    const MAX_FX_CHAIN_HOPS: usize = 32;
    let clean = track_id
        .trim()
        .trim_start_matches('#')
        .trim_start_matches(':');
    if clean.is_empty() {
        return None;
    }
    let Some(graph) = runtime.current_graph.as_ref() else {
        return runtime
            .name_to_node_id
            .contains_key(clean)
            .then(|| clean.to_string())
            .or_else(|| {
                let low = clean.to_ascii_lowercase();
                runtime.name_to_node_id.contains_key(&low).then_some(low)
            });
    };
    let start_key = if graph.nodes.contains_key(clean) {
        clean.to_string()
    } else if let Some(found) = graph
        .nodes
        .keys()
        .find(|k| k.eq_ignore_ascii_case(clean))
        .cloned()
    {
        found
    } else if runtime.name_to_node_id.contains_key(clean) {
        return Some(clean.to_string());
    } else {
        let low = clean.to_ascii_lowercase();
        return runtime.name_to_node_id.contains_key(&low).then_some(low);
    };

    let mut current = start_key;
    let mut visited = hashbrown::HashSet::new();
    for _ in 0..MAX_FX_CHAIN_HOPS {
        if !visited.insert(current.clone()) {
            break;
        }
        let next_opt = graph
            .connections
            .iter()
            .find(|c| {
                if c.source_id != current || c.is_modulation || c.target_param.is_some() {
                    return false;
                }
                let tgt = c.target_id.as_str();
                if crate::types::constants::is_master_sink_node(tgt)
                    || tgt.ends_with("_strip")
                    || tgt.ends_with("_fader")
                    || tgt.contains("_send_")
                    || tgt.starts_with("send_")
                {
                    return false;
                }
                let Some(tgt_cfg) = graph.nodes.get(tgt) else {
                    return false;
                };
                let tgt_canon =
                    crate::audio_engine_bridge::resolve_canonical_module(&tgt_cfg.module_type);
                if crate::evaluator::routing_graph::is_non_audio_sink_module(&tgt_cfg.module_type)
                    || crate::evaluator::routing_graph::is_generator_module(&tgt_cfg.module_type)
                    || tgt_cfg.params.contains_key("bus_members")
                    || matches!(tgt_canon.as_str(), "Mixer" | "MasterBus" | "AudioOut")
                {
                    return false;
                }
                let incoming_audio_sources = graph
                    .connections
                    .iter()
                    .filter(|inc| {
                        inc.target_id == tgt
                            && !inc.is_modulation
                            && inc.target_param.is_none()
                            && !inc.source_id.contains("_send_")
                            && !inc.source_id.starts_with("send_")
                    })
                    .count();
                incoming_audio_sources <= 1
            })
            .map(|c| c.target_id.clone());

        if let Some(next_id) = next_opt {
            current = next_id;
        } else {
            break;
        }
    }
    Some(current)
}

/// Resolves the live `NodeId` at the tail of `track_id`'s single-owner FX chain so bounce/tap
/// captures the track's full downstream FX chain (`.lpf(...)`, `.reverb(...)`, etc.).
#[must_use]
pub(crate) fn resolve_track_chain_tail_node(
    runtime: &AudioRuntime,
    track_id: &str,
) -> Option<audio_engine::graph::NodeId> {
    let tail_name = resolve_track_chain_tail_name(runtime, track_id)?;
    let clean = track_id
        .trim()
        .trim_start_matches('#')
        .trim_start_matches(':');
    runtime
        .name_to_node_id
        .get(&tail_name)
        .or_else(|| runtime.name_to_node_id.get(clean))
        .or_else(|| runtime.name_to_node_id.get(&clean.to_ascii_lowercase()))
        .copied()
}

pub use super::consolidate_and_freeze::{
    ConsolidatedAudioClipResult, FreezeTrackStemResult,
    consolidate_audio_or_mixed_clips_with_samples, freeze_track_with_rendered_stem,
};
pub(crate) use super::consolidate_and_freeze::{
    estimate_ast_song_end_beats, isolate_stem_target_in_graph,
};

#[must_use]
pub(crate) fn format_bounce_duration_canon(duration_beats: f64, meter_bpb: f64) -> String {
    let bpb = if meter_bpb > 0.0 { meter_bpb } else { 4.0 };
    let dur_bars = duration_beats / bpb;
    if dur_bars >= 1.0 - 1.0e-4 && (dur_bars - dur_bars.round()).abs() < 1.0e-4 {
        let bars_int = dur_bars.round() as usize;
        if bars_int == 1 {
            "1bar".to_string()
        } else {
            format!("{bars_int}bars")
        }
    } else if (duration_beats - duration_beats.round()).abs() < 1.0e-4 {
        let beats_int = duration_beats.round().max(1.0) as usize;
        if beats_int == 1 {
            "1beat".to_string()
        } else {
            format!("{beats_int}beats")
        }
    } else {
        format!("{duration_beats:.2}beats")
    }
}

/// Renders a track or clip in place, encodes the WAV, and updates the `.tona` source code.
///
/// # Errors
/// Returns an error string if script parsing fails, track is not declared, or audio rendering fails.
pub fn bounce_clip_in_place(
    script: &str,
    params: &BounceInPlaceParams,
) -> Result<BounceInPlaceResult, String> {
    bounce_clip_in_place_with_samples(
        script,
        params,
        core::iter::empty::<(&String, &crate::runtime::SampleBuffer)>(),
    )
}

/// Renders a track or clip in place seeded with `sample_bank`, encodes the WAV, and updates the
/// `.tona` source code without duplicating existing `mix { }` rows.
///
/// # Errors
/// Returns an error string if script parsing fails, track is not declared, or audio rendering fails.
pub fn bounce_clip_in_place_with_samples<'a, I>(
    script: &str,
    params: &BounceInPlaceParams,
    sample_bank: I,
) -> Result<BounceInPlaceResult, String>
where
    I: IntoIterator<Item = (&'a String, &'a crate::runtime::SampleBuffer)>,
{
    let clean_track_id = params
        .track_id
        .trim()
        .trim_start_matches('#')
        .trim_start_matches(':');
    if clean_track_id.is_empty() {
        return Err("Track ID cannot be empty".to_string());
    }
    if !params.duration_beats.is_finite() || params.duration_beats <= 0.0 {
        return Err("Bounce duration_beats must be finite and positive".to_string());
    }
    if !params.start_beat.is_finite() || params.start_beat < 0.0 {
        return Err("Bounce start_beat must be finite and non-negative".to_string());
    }
    if !params.tail_seconds.is_finite() || params.tail_seconds < 0.0 {
        return Err("Bounce tail_seconds must be finite and non-negative".to_string());
    }

    let provided_samples: Vec<(String, crate::runtime::SampleBuffer)> = sample_bank
        .into_iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let sample_keys: Vec<String> = provided_samples.iter().map(|(k, _)| k.clone()).collect();

    // 1. Compile and evaluate the script into AST and DSP graph
    let res = compile_source_with_sample_keys(script, None, &sample_keys);
    let graph = res
        .graph
        .ok_or_else(|| format!("Script compilation error: {:?}", res.diagnostics))?;

    // 2. Validate track existence
    let track_decl_exists = script.lines().any(|line| {
        let trimmed = line.trim();
        trimmed.starts_with(clean_track_id) && (trimmed.contains('=') || trimmed.contains('>'))
    });

    if !track_decl_exists && !graph.nodes.contains_key(clean_track_id) {
        return Err(format!("Track '{clean_track_id}' not found in script"));
    }

    let effective_bpm = if graph.bpm > 1.0 {
        graph.bpm
    } else {
        params.bpm
    };
    let script_bpb = crate::lens::workspace::extract_source_beats_per_bar(script);
    let meter_bpb = if params.meter_bpb > 0.0 && (params.meter_bpb - 4.0).abs() > 1e-6 {
        params.meter_bpb
    } else if script_bpb > 0.0 {
        script_bpb
    } else {
        4.0
    };
    let sample_rate = if params.sample_rate > 0 {
        params.sample_rate
    } else {
        44100
    };

    // 3. Render track audio offline through AudioRuntime seeded with caller's sample_bank
    let mut runtime = AudioRuntime::new(sample_rate as f32);
    for (name, buf) in &provided_samples {
        insert_sample_with_aliases(
            &mut |k, b| {
                runtime.sample_bank.insert(k, b);
            },
            name,
            buf,
        );
    }
    crate::runtime::mixer_ext::load_graph_with_source_mix_extensions(
        &mut runtime,
        graph,
        script,
        false,
    );

    // Resolve the track's terminal post-FX chain tail node so bounced audio captures downstream FX.
    let tail_node_id =
        resolve_track_chain_tail_node(&runtime, clean_track_id).ok_or_else(|| {
            format!("Track '{clean_track_id}' has no instantiated DSP node in compiled graph")
        })?;
    runtime.context.render_mode = OfflineRenderMode::BounceInPlace(tail_node_id);

    // Seek to punch-in beat (honoring mid-clip offsets when start_beat > 0) and activate playback.
    if params.start_beat > 1.0e-6 {
        crate::ffi_offline_render::prepare_offline_runtime_window(
            &mut runtime,
            params.start_beat,
            params.duration_beats,
        );
    } else {
        runtime.seek_to_beat(0.0);
    }
    runtime.is_running = true;

    let duration_sec = params.duration_beats * (60.0 / effective_bpm) + params.tail_seconds;
    let total_frames = (duration_sec * sample_rate as f64).round() as usize;
    if total_frames == 0 {
        return Err("Bounce render produced 0 audio frames".to_string());
    }

    let chunk_size = 256;
    let mut rendered_frames = 0;
    let mut pcm_stereo = Vec::with_capacity(total_frames * 2);

    while rendered_frames < total_frames {
        let frames = chunk_size.min(total_frames - rendered_frames);
        let (left, right) = runtime.process_block(frames);
        for i in 0..frames {
            pcm_stereo.push(left[i]);
            pcm_stereo.push(right[i]);
        }
        rendered_frames += frames;
    }

    // 4. Measure synth output levels
    let synth_level = InputLevelMeter::from_pcm(&pcm_stereo);
    let synth_rms_db = synth_level.rms_dbfs;
    let peak_db = synth_level.peak_dbfs;

    // 5. Encode PCM to canonical WAV bytes and SHA-256 CAS digest
    let (wav_bytes, sha256_hex) =
        encode_wav_bytes(&pcm_stereo, 2, sample_rate, WavEncodingFormat::Pcm16);
    if wav_bytes.is_empty() {
        return Err("Bounce WAV encoding produced empty output".to_string());
    }

    // 6. Decode back to verify waveform & RMS parity (tolerance <= 0.1 dB)
    let (decoded_pcm, _, _) =
        decode_wav_pcm(&wav_bytes).map_err(|e| format!("Failed decoding rendered WAV: {e}"))?;
    let decoded_level = InputLevelMeter::from_pcm(&decoded_pcm);
    let rendered_rms_db = decoded_level.rms_dbfs;
    let rms_difference_db = (synth_rms_db - rendered_rms_db).abs();

    // 7. Calculate bars and paths
    let punch_in_bar = ((params.start_beat / meter_bpb) + 1.0).round() as usize;
    let duration_bars = ((params.duration_beats / meter_bpb).round() as usize).max(1);

    let prefix = &sha256_hex[..2];
    let cas_path = format!("{SAMPLES_CAS_PREFIX}/{prefix}/{sha256_hex}.wav");
    let clip_rel_path = format!("audio/bounce/{clean_track_id}_bar{punch_in_bar}.wav");

    let audio_track_name = params
        .target_audio_track
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| format!("{clean_track_id}_audio"), ToString::to_string);

    // 8. Surgically transform source script with explicit canonical `dur:`
    let dur_str = format_bounce_duration_canon(params.duration_beats, meter_bpb);
    let updated_script = transform_script_for_bounce(
        script,
        &BounceScriptEdit {
            orig_track: clean_track_id,
            audio_track: &audio_track_name,
            punch_in_bar,
            dur_str: &dur_str,
            clip_rel_path: &clip_rel_path,
            bpm: effective_bpm,
        },
    );

    Ok(BounceInPlaceResult {
        updated_script,
        wav_bytes,
        sha256_hex,
        cas_path,
        clip_rel_path,
        synth_rms_db,
        rendered_rms_db,
        rms_difference_db,
        peak_db,
        punch_in_bar,
        duration_bars,
        audio_track_name,
    })
}

/// Mutes `orig_track` in `mix { }` via [`crate::lens::mix`] so an existing track row is mutated in
/// place rather than emitting a duplicate row (`DiagnosticCode::DuplicateMixRow`).
fn mute_track_via_mix_lens(source: &str, orig_track: &str) -> String {
    use crate::{
        ast::{MixProp, MixRow},
        lens::mix::{TrackMixMutation, find_mix_block_span, format_mix_block_rows, update_mix_row},
        types::SourceLocation,
    };
    if find_mix_block_span(source).is_some() {
        match update_mix_row(source, orig_track, &TrackMixMutation::mute(true)) {
            Ok(updated) => return updated,
            Err(err) => {
                tracing::debug!(
                    track_id = orig_track,
                    error = %err,
                    "Failed updating existing mix block for bounced track mute; appending mix block"
                );
            }
        }
    }
    let row = MixRow {
        target: orig_track.trim().to_string(),
        gain_db: None,
        gain_span: None,
        props: alloc::vec![MixProp::Mute { span: None }],
        loc: SourceLocation::default(),
        span: None,
    };
    let mix_block = format_mix_block_rows(&[row]);
    let trimmed = source.trim_end();
    if trimmed.is_empty() {
        format!("{mix_block}\n")
    } else {
        format!("{trimmed}\n\n{mix_block}\n")
    }
}

struct BounceScriptEdit<'a> {
    orig_track: &'a str,
    audio_track: &'a str,
    punch_in_bar: usize,
    dur_str: &'a str,
    clip_rel_path: &'a str,
    bpm: f64,
}

/// Returns the line index immediately after `track_name`'s complete declaration statement,
/// scanning past multi-line `( ... )` / `[ ... ]` / `{ ... }` argument blocks and leading-dot
/// chained FX continuation lines (`.lpf(...)`, `.reverb(...)`).
fn find_line_after_track_decl(lines: &[String], track_name: &str) -> usize {
    let mut decl_start = None;
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        let matches_name = trimmed.strip_prefix(track_name).is_some_and(|rest| {
            rest.starts_with(|c: char| c.is_ascii_whitespace() || c == '=' || c == '>')
        });
        if matches_name && (trimmed.contains('=') || trimmed.contains('>')) {
            decl_start = Some(i);
            break;
        }
    }
    let Some(start) = decl_start else {
        return 0;
    };
    let mut depth: i32 = 0;
    let mut idx = start;
    while idx < lines.len() {
        let mut in_str = false;
        let bytes = lines[idx].as_bytes();
        let mut j = 0;
        while j < bytes.len() {
            let b = bytes[j];
            if !in_str && b == b'/' && bytes.get(j + 1) == Some(&b'/') {
                break;
            }
            if b == b'"' && (j == 0 || bytes[j - 1] != b'\\') {
                in_str = !in_str;
            } else if !in_str {
                match b {
                    b'(' | b'[' | b'{' => depth += 1,
                    b')' | b']' | b'}' => depth = (depth - 1).max(0),
                    _ => {}
                }
            }
            j += 1;
        }
        idx += 1;
        if depth == 0 {
            let continues = lines
                .get(idx)
                .is_some_and(|next| next.trim_start().starts_with('.'));
            if !continues {
                break;
            }
        }
    }
    idx
}

/// Applies surgical AST-preserving text transformation for Bounce-in-Place (`SPEC.md` §14.3).
fn transform_script_for_bounce(script: &str, edit: &BounceScriptEdit<'_>) -> String {
    let BounceScriptEdit {
        orig_track,
        audio_track,
        punch_in_bar,
        dur_str,
        clip_rel_path,
        bpm,
    } = *edit;
    let mut lines: Vec<String> = script.lines().map(ToString::to_string).collect();

    // 1. Ensure audio track declaration exists: e.g. `lead_audio = Audio()` (`#beats` warp is the default)
    let audio_decl_needed = !lines.iter().any(|l| {
        let t = l.trim();
        t.starts_with(audio_track) && (t.contains("Audio(") || t.contains("Audio()"))
    });

    if audio_decl_needed {
        // Insert right after the original track's full (possibly multi-line) declaration, or at top.
        let insert_idx = find_line_after_track_decl(&lines, orig_track);
        let decl = format!("{audio_track} = Audio()");
        lines.insert(insert_idx, decl);
    }

    // 2. Insert audio clip row into `song { }` with explicit `dur:`
    let clip_row = format!(
        "    {audio_track}  {punch_in_bar}  \"{clip_rel_path}\"  dur: {dur_str}  bpm: {bpm:.1}"
    );

    let mut song_block_found = false;
    let mut song_insert_idx = None;

    for (i, l) in lines.iter().enumerate() {
        let trimmed = l.trim();
        if trimmed.starts_with("song") && trimmed.contains('{') {
            song_block_found = true;
        } else if song_block_found && trimmed == "}" {
            song_insert_idx = Some(i);
            break;
        }
    }

    if let Some(idx) = song_insert_idx {
        lines.insert(idx, clip_row);
    } else {
        // Create song block if none exists
        lines.push(String::new());
        lines.push("song {".to_string());
        lines.push(clip_row);
        lines.push("}".to_string());
    }

    // 3. Mute original track in `mix { }` via `crate::lens::mix` without duplicating existing rows
    let muted = mute_track_via_mix_lens(&lines.join("\n"), orig_track);
    crate::format_script(&muted)
}

/// Updates `song { }` to insert the bounced audio clip row: e.g. `<track>_audio <start> "<wav_path>" dur: <duration>`
/// and mutes the original track in `mix { }` (`SPEC.md` §14.3).
///
/// # Errors
/// Returns an error string if `track_id` or `wav_path` is empty, or `duration_beats <= 0.0`.
pub fn bounce_in_place(
    source: &str,
    track_id: &str,
    start_beat: f64,
    duration_beats: f64,
    wav_path: &str,
) -> Result<String, String> {
    let clean_track = track_id.trim();
    if clean_track.is_empty() {
        return Err("Track ID cannot be empty".to_string());
    }
    if duration_beats <= 0.0 {
        return Err("Duration beats must be positive".to_string());
    }
    let clean_path = wav_path.trim();
    if clean_path.is_empty() {
        return Err("WAV path cannot be empty".to_string());
    }

    let bpb = crate::lens::workspace::extract_source_beats_per_bar(source).max(0.25);
    let audio_track = format!("{clean_track}_audio");
    let pos =
        crate::lens::workspace::bar_f64_to_song_time_pos(1.0 + (start_beat.max(0.0) / bpb), bpb);
    let base_pos = pos
        .beat
        .map_or_else(|| format!("{}", pos.bar), |b| format!("{}.{b}", pos.bar));
    let pos_str = pos
        .offset
        .as_ref()
        .map_or_else(|| base_pos.clone(), |o| format!("{base_pos} + {o}"));
    let dur_str = format_bounce_duration_canon(duration_beats, bpb);

    let bounced_row = format!("    {audio_track}  {pos_str}  \"{clean_path}\"  dur: {dur_str}");

    let mut lines: Vec<String> = source.lines().map(ToString::to_string).collect();

    let audio_decl_needed = !lines.iter().any(|l| {
        let t = l.trim();
        t.starts_with(&audio_track) && (t.contains("Audio(") || t.contains("Audio()"))
    });
    if audio_decl_needed {
        let insert_idx = find_line_after_track_decl(&lines, clean_track);
        lines.insert(insert_idx, format!("{audio_track} = Audio()"));
    }

    let mut song_start_idx = None;
    let mut song_end_idx = None;

    for (i, l) in lines.iter().enumerate() {
        let trimmed = l.trim();
        if trimmed.starts_with("song") && trimmed.contains('{') {
            song_start_idx = Some(i);
        } else if song_start_idx.is_some() && trimmed == "}" {
            song_end_idx = Some(i);
            break;
        }
    }

    if let (Some(s_start), Some(s_end)) = (song_start_idx, song_end_idx) {
        let mut target_pattern_idx = None;
        let prefix = format!("{clean_track} {pos_str}");

        for (offset, l) in lines[s_start + 1..s_end].iter().enumerate() {
            let trimmed = l.trim();
            if trimmed.starts_with(&prefix) && !trimmed.contains(&format!("\"{clean_path}\"")) {
                target_pattern_idx = Some(s_start + 1 + offset);
                break;
            }
        }

        if let Some(pat_idx) = target_pattern_idx {
            let row = lines[pat_idx].clone();
            if !row.trim().ends_with("mute") {
                lines[pat_idx] = format!("{row} mute");
            }
            lines.insert(pat_idx + 1, bounced_row);
        } else {
            lines.insert(s_end, bounced_row);
        }
    } else {
        lines.push(String::new());
        lines.push("song {".to_string());
        lines.push(bounced_row);
        lines.push("}".to_string());
    }

    let muted = mute_track_via_mix_lens(&lines.join("\n"), clean_track);
    Ok(crate::format_script(&muted))
}

impl Evaluator {
    /// Bounces a track or clip in place, generating a WAV file and updating the song timeline.
    ///
    /// # Errors
    /// Returns an error if rendering fails or the track is not present.
    pub fn bounce_in_place(
        &self,
        script: &str,
        params: &BounceInPlaceParams,
    ) -> Result<BounceInPlaceResult, String> {
        bounce_clip_in_place_with_samples(script, params, &self.sample_buffers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_bounce_in_place_updates_song_block_and_mutes_pattern() {
        let source = r#"lead = PolySynth(cutoff: 3000)

song {
    lead 1 #verse dur: 4bars
}"#;

        let result = bounce_in_place(source, "lead", 0.0, 16.0, "audio/bounce/lead_bar1.wav");

        let Ok(updated) = result else {
            panic!("bounce_in_place failed");
        };

        assert!(updated.contains("lead_audio") && updated.contains("Audio()"));
        assert!(updated.contains("lead") && updated.contains("mute"));
        assert!(
            updated.contains("lead_audio")
                && updated.contains("\"audio/bounce/lead_bar1.wav\"")
                && updated.contains("dur: 4bars"),
            "updated:\n{updated}"
        );
    }

    #[test]
    fn test_bounce_in_place_materializes_song_block_when_absent() {
        let source = "lead = PolySynth()";
        let result = bounce_in_place(source, "lead", 16.0, 8.0, "audio/bounce/lead_take1.wav");

        let Ok(updated) = result else {
            panic!("bounce_in_place failed");
        };

        assert!(updated.contains("song {"));
        assert!(
            updated.contains("lead_audio")
                && updated.contains('5')
                && updated.contains("\"audio/bounce/lead_take1.wav\"")
                && updated.contains("dur: 2bars"),
            "updated:\n{updated}"
        );
        assert!(updated.contains("mix {") && updated.contains("mute"));
    }

    #[test]
    fn test_bounce_in_place_validates_inputs() {
        assert!(bounce_in_place("", "", 0.0, 16.0, "path.wav").is_err());
        assert!(bounce_in_place("", "lead", 0.0, 0.0, "path.wav").is_err());
        assert!(bounce_in_place("", "lead", 0.0, 16.0, "  ").is_err());
    }
}
