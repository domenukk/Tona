//! Streaming master audio/video rendering, single-pass mixer stems, and auxiliary exporters.

use std::{
    path::{Path, PathBuf},
    time::Instant,
};

use audio_engine::{
    io::BitDepth,
    modules::loudness_finalizer::{FINALIZER_CEILING_DBTP, LoudnessFinalizer, programme_gain_db},
};
use tonalang::{
    analysis::{
        listening::session::{ListenRequest, run_listening_session},
        streaming::StreamingMeterReport,
    },
    render_output::{
        EncodedAudioFormat, EncodedAudioSink, MasterDestination, MasterSpool, MasterWriter,
        RenderOutcome,
    },
    runtime::{
        AudioRuntime, offline_render::DEFAULT_OFFLINE_CHUNK_FRAMES,
        subsystems_and_video::OfflineVideoStreamConfig,
    },
    stem_export::{
        ExportedAudioTelemetry, InstrumentsExportReport, StemCategory, TrackExportDescriptor,
        build_isolated_track_graph, classify_generator_tracks, export_mixer_stems_single_pass,
        extract_symbolic_melody_report, format_symbolic_melody_text,
    },
    types::CompiledGraph,
};

use crate::cli::{DEFAULT_VIDEO_FPS, DEFAULT_VIDEO_RESOLUTION};

const RETAINED_BYTES_PER_SAMPLE: f64 = 4.0;
const BYTES_PER_MEGABYTE: f64 = 1024.0 * 1024.0;
const STEREO_CHANNELS: usize = 2;
const CONTINUOUS_NOISE_MODULE: &str = "Noise";
const MELODY_SCORE_TXT_FILE: &str = "melody_score.txt";
const MELODY_SCORE_JSON_FILE: &str = "melody_score.json";
const INSTRUMENTS_REPORT_JSON_FILE: &str = "instruments_report.json";

/// Shared duration, sample-rate, bit-depth, and beat-window timing for exports.
#[derive(Debug, Clone, Copy)]
pub struct ExportTiming {
    pub total_secs: f32,
    pub sample_rate: f32,
    pub bit_depth: BitDepth,
    pub beat_window: Option<(f64, f64, f64)>,
}

/// Settings for one `tona-render` master render pass.
#[derive(Debug)]
pub struct RenderRequest<'a> {
    pub total_secs: f32,
    pub sample_rate: f32,
    pub bit_depth: BitDepth,
    pub out_path: &'a Path,
    pub retain_master: bool,
    pub video_file: Option<&'a Path>,
    pub video_resolution: (u32, u32),
    pub video_fps: f32,
    pub video_preset: Option<tona_video::VideoPreset>,
    pub enable_external_io: bool,
    pub beat_window: Option<(f64, f64, f64)>,
    pub target_lufs: Option<f32>,
}

fn create_encoded_sink(request: &RenderRequest<'_>) -> Result<EncodedAudioSink, String> {
    let sink = EncodedAudioSink::create_with_bit_depth(
        request.out_path,
        request.sample_rate as u32,
        request.bit_depth,
    )
    .map_err(|err| err.to_string())?;
    println!("  Codec: {}", sink.codec_description());
    Ok(sink)
}

/// Renders the master and writes it to `request.out_path` using constant-RAM streaming across
/// plain audio, beat-window chapter cuts, and GPU video exports.
///
/// With `--target-lufs`, stage 1 spools the raw master to disk and meters it, then stage 2
/// replays through [`LoudnessFinalizer`]. Memory stays constant unless `request.retain_master`
/// is enabled for `--analyze`, `--analyze-json`, or `--compare-reference`.
pub fn render_master(
    runtime: &mut AudioRuntime,
    request: &RenderRequest<'_>,
) -> Result<RenderOutcome, String> {
    EncodedAudioFormat::from_path(request.out_path)
        .ensure_enabled()
        .map_err(|err| err.to_string())?;
    if request.retain_master {
        let retained_mb =
            f64::from(request.total_secs * request.sample_rate) * 2.0 * RETAINED_BYTES_PER_SAMPLE
                / BYTES_PER_MEGABYTE;
        println!(
            "  Analysis/reference comparison keeps the master in memory (~{retained_mb:.0} MB)."
        );
    }
    let Some(target_lufs) = request.target_lufs else {
        let mut writer = MasterWriter::new(
            create_encoded_sink(request)?,
            request.sample_rate,
            request.total_secs,
            request.retain_master,
        );
        render_into(runtime, request, &mut writer)?;
        return writer.finish_outcome();
    };

    let spool = MasterSpool::create_unique_for(request.out_path).map_err(|err| {
        format!(
            "cannot create loudness spool alongside {}: {err}",
            request.out_path.display()
        )
    })?;
    println!(
        "  Loudness stage 1/2: spooling raw master to {}",
        spool.path().display()
    );
    let mut stage_one = MasterWriter::new(spool, request.sample_rate, request.total_secs, false);
    render_into(runtime, request, &mut stage_one)?;
    let (spool, raw_levels, _) = stage_one.finish()?;
    let gain_db = programme_gain_db(raw_levels.integrated_lufs, target_lufs);
    println!(
        "  Loudness stage 1/2: raw master {:.2} LUFS integrated, LRA {:.1} LU, true peak {:.2} dBTP -> static gain {gain_db:+.2} dB",
        raw_levels.integrated_lufs, raw_levels.loudness_range_lu, raw_levels.true_peak_dbtp
    );

    let mut stage_two = MasterWriter::new(
        create_encoded_sink(request)?,
        request.sample_rate,
        request.total_secs,
        request.retain_master,
    );
    let mut finalizer = LoudnessFinalizer::new(request.sample_rate, STEREO_CHANNELS, gain_db);
    spool
        .replay_through(&mut finalizer, |chunk| stage_two.push_interleaved(chunk))
        .map_err(|err| err.to_string())?;
    println!(
        "  Loudness stage 2/2: applied {:+.2} dB, deepest true-peak limiting {:.2} dB (ceiling {FINALIZER_CEILING_DBTP:.1} dBTP)",
        finalizer.gain_db(),
        finalizer.deepest_limiting_db()
    );
    stage_two.finish_outcome()
}

/// Runs the engine for `request` and streams every rendered stereo chunk directly into `writer`
/// in O(1) audio RAM across full renders, beat windows, and GPU video exports.
fn render_into<D: MasterDestination>(
    runtime: &mut AudioRuntime,
    request: &RenderRequest<'_>,
    writer: &mut MasterWriter<D>,
) -> Result<(), String> {
    if let Some(vpath) = request.video_file {
        println!(
            "GPU Video Export enabled: {} ({}x{} @ {:.1} FPS)",
            vpath.display(),
            request.video_resolution.0,
            request.video_resolution.1,
            request.video_fps
        );
        let video_frames = runtime
            .render_offline_with_video_streaming(
                OfflineVideoStreamConfig {
                    duration_secs: request.total_secs,
                    video_path: vpath,
                    resolution: request.video_resolution,
                    fps: request.video_fps,
                    preset_override: request.video_preset,
                    enable_external_io: request.enable_external_io,
                },
                |l, r| writer.push(l, r),
            )
            .map_err(|err| format!("rendering video '{}' failed: {err}", vpath.display()))?;
        println!(
            "Exported {video_frames} GPU-rendered video frames to: {}",
            vpath.display()
        );
        return Ok(());
    }

    let mut mask = audio_engine::RenderSubsystemMask::HEADLESS_AUDIO_ONLY;
    if request.enable_external_io {
        mask.insert(audio_engine::RenderSubsystemMask::EXTERNAL_SIGNAL_OUT);
    }
    runtime.set_subsystem_mask(mask);
    if let Some((start_beat, end_beat, warm_tail_beats)) = request.beat_window {
        runtime.render_offline_window_streaming(
            start_beat,
            end_beat,
            warm_tail_beats,
            DEFAULT_OFFLINE_CHUNK_FRAMES,
            |l, r| writer.push(l, r),
        )?;
        return Ok(());
    }
    runtime.render_offline_streaming(
        request.total_secs,
        DEFAULT_OFFLINE_CHUNK_FRAMES,
        |l, r| writer.push(l, r),
    )?;
    Ok(())
}

fn write_text_file(path: &Path, content: &str) -> Result<(), String> {
    std::fs::write(path, content).map_err(|e| format!("failed to write '{}': {e}", path.display()))
}

fn render_isolated_wav(
    graph: &CompiledGraph,
    active_tracks: &[String],
    out_path: &Path,
    timing: ExportTiming,
) -> Result<StreamingMeterReport, String> {
    let isolated = build_isolated_track_graph(graph, active_tracks);
    let mut runtime = AudioRuntime::new(timing.sample_rate);
    runtime.load_graph(isolated, false);
    let request = RenderRequest {
        total_secs: timing.total_secs,
        sample_rate: timing.sample_rate,
        bit_depth: timing.bit_depth,
        out_path,
        retain_master: false,
        video_file: None,
        video_resolution: DEFAULT_VIDEO_RESOLUTION,
        video_fps: DEFAULT_VIDEO_FPS,
        video_preset: None,
        enable_external_io: false,
        beat_window: timing.beat_window,
        target_lufs: None,
    };
    Ok(render_master(&mut runtime, &request)?.levels)
}

/// Exports isolated melodic audio alongside `.txt` and `.json` symbolic transcriptions.
pub fn run_export_melody(
    graph: &CompiledGraph,
    melody_path: &Path,
    solo_tracks: &[String],
    timing: ExportTiming,
) -> Result<(), String> {
    EncodedAudioFormat::from_path(melody_path)
        .ensure_enabled()
        .map_err(|err| err.to_string())?;
    if let Some(parent) = melody_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create directory '{}': {e}", parent.display()))?;
    }
    let report =
        extract_symbolic_melody_report(graph, (!solo_tracks.is_empty()).then_some(solo_tracks));
    let text_score = format_symbolic_melody_text(&report);
    let json_score = serde_json::to_string_pretty(&report)
        .map_err(|e| format!("failed to serialize melody JSON: {e}"))?;

    let txt_path = PathBuf::from(format!("{}.txt", melody_path.display()));
    let json_path = PathBuf::from(format!("{}.json", melody_path.display()));
    write_text_file(&txt_path, &text_score)?;
    write_text_file(&json_path, &json_score)?;
    if melody_path.extension().is_some() {
        let (stem_txt, stem_json) = (
            melody_path.with_extension("txt"),
            melody_path.with_extension("json"),
        );
        if stem_txt != txt_path {
            write_text_file(&stem_txt, &text_score)?;
        }
        if stem_json != json_path {
            write_text_file(&stem_json, &json_score)?;
        }
    }

    println!("\n{text_score}");
    let active_tracks: Vec<String> = if solo_tracks.is_empty() {
        report.tracks.iter().map(|t| t.track_id.clone()).collect()
    } else {
        solo_tracks.to_vec()
    };
    println!(
        "Exporting isolated melody audio (tracks: {:?}) to {}...",
        active_tracks,
        melody_path.display()
    );
    let levels = render_isolated_wav(graph, &active_tracks, melody_path, timing)?;
    println!(
        "Exported isolated melody: {} ({:.1} LUFS, peak {:.2} dBFS, crest {:.1} dB)",
        melody_path.display(),
        levels.integrated_lufs,
        levels.sample_peak_dbfs,
        levels.crest_factor_db
    );
    Ok(())
}

#[must_use]
fn build_telemetry_entry(
    name: String,
    category: &str,
    wav_path: &Path,
    note_event_count: usize,
    levels: &StreamingMeterReport,
) -> ExportedAudioTelemetry {
    ExportedAudioTelemetry {
        name,
        category: category.to_string(),
        file_path: wav_path.display().to_string(),
        note_event_count,
        integrated_lufs: levels.integrated_lufs,
        sample_peak_dbfs: levels.sample_peak_dbfs,
        true_peak_dbtp: levels.true_peak_dbtp,
        crest_factor_db: levels.crest_factor_db,
    }
}

fn render_singular_instrument_wavs(
    graph: &CompiledGraph,
    descriptors: &[TrackExportDescriptor],
    out_dir: &Path,
    timing: ExportTiming,
) -> Result<Vec<ExportedAudioTelemetry>, String> {
    let mut instruments = Vec::new();
    for desc in descriptors {
        let is_continuous = graph
            .nodes
            .get(&desc.track_id)
            .is_some_and(|n| n.module_type.eq_ignore_ascii_case(CONTINUOUS_NOISE_MODULE));
        if desc.note_event_count == 0 && !is_continuous {
            continue;
        }
        let wav_path = out_dir.join(format!("{}.wav", desc.track_id));
        let levels = render_isolated_wav(
            graph,
            std::slice::from_ref(&desc.track_id),
            &wav_path,
            timing,
        )?;
        instruments.push(build_telemetry_entry(
            desc.track_id.clone(),
            desc.category.as_str(),
            &wav_path,
            desc.note_event_count,
            &levels,
        ));
    }
    Ok(instruments)
}

/// Exports singular generator WAVs, 4 category stems, melody scores, and `instruments_report.json`.
pub fn run_export_instruments(
    graph: &CompiledGraph,
    out_dir: &Path,
    timing: ExportTiming,
) -> Result<(), String> {
    std::fs::create_dir_all(out_dir)
        .map_err(|e| format!("failed to create '{}': {e}", out_dir.display()))?;

    let melody_score = extract_symbolic_melody_report(graph, None);
    let score_txt = format_symbolic_melody_text(&melody_score);
    let score_json = serde_json::to_string_pretty(&melody_score)
        .map_err(|e| format!("failed to serialize melody score: {e}"))?;
    write_text_file(&out_dir.join(MELODY_SCORE_TXT_FILE), &score_txt)?;
    write_text_file(&out_dir.join(MELODY_SCORE_JSON_FILE), &score_json)?;
    println!("\n{score_txt}");

    let descriptors = classify_generator_tracks(graph);
    let instruments = render_singular_instrument_wavs(graph, &descriptors, out_dir, timing)?;

    let mut stems = Vec::new();
    for category in StemCategory::ALL {
        let cat_tracks: Vec<String> = descriptors
            .iter()
            .filter(|d| d.category == category)
            .map(|d| d.track_id.clone())
            .collect();
        let total_notes: usize = descriptors
            .iter()
            .filter(|d| d.category == category)
            .map(|d| d.note_event_count)
            .sum();
        let stem_name = format!("stem_{}", category.as_str());
        let wav_path = out_dir.join(format!("{stem_name}.wav"));
        let levels = render_isolated_wav(graph, &cat_tracks, &wav_path, timing)?;
        stems.push(build_telemetry_entry(
            stem_name,
            category.as_str(),
            &wav_path,
            total_notes,
            &levels,
        ));
    }

    let full_report = InstrumentsExportReport {
        bpm: graph.bpm,
        loop_length_beats: graph.loop_length_beats,
        instruments: instruments.clone(),
        stems: stems.clone(),
        melody_score,
    };
    let report_json = serde_json::to_string_pretty(&full_report)
        .map_err(|e| format!("failed to serialize {INSTRUMENTS_REPORT_JSON_FILE}: {e}"))?;
    write_text_file(&out_dir.join(INSTRUMENTS_REPORT_JSON_FILE), &report_json)?;

    println!(
        "\nExported {} singular instruments and {} functional stems to {}:",
        instruments.len(),
        stems.len(),
        out_dir.display()
    );
    for item in instruments.iter().chain(stems.iter()) {
        println!(
            "  * {:<22} [{:<6}] notes: {:>4} | {:>6.1} LUFS | peak {:>6.2} dBFS | crest {:>5.1} dB",
            item.name,
            item.category,
            item.note_event_count,
            item.integrated_lufs,
            item.sample_peak_dbfs,
            item.crest_factor_db
        );
    }
    Ok(())
}

/// Exports every active mixer channel stem in a single full-graph pass and constant O(1) RAM.
pub fn run_export_mixer_stems(
    graph: &CompiledGraph,
    out_dir: &Path,
    timing: ExportTiming,
) -> Result<(), String> {
    let exported = export_mixer_stems_single_pass(
        graph,
        out_dir,
        timing.total_secs,
        timing.sample_rate,
        timing.bit_depth,
        timing.beat_window,
    )?;
    println!(
        "Exported {} mixer channel stem(s) in a single graph pass to {}:",
        exported.len(),
        out_dir.display()
    );
    for (channel_id, wav_path, levels) in &exported {
        println!(
            "  * {:<20} -> {} ({:.1} LUFS, peak {:.2} dBFS)",
            channel_id,
            wav_path.display(),
            levels.integrated_lufs,
            levels.sample_peak_dbfs
        );
    }
    Ok(())
}

/// Generates a full listening diagnostics directory (`--listen <DIR>`).
pub fn run_listen(
    graph: &CompiledGraph,
    title: &str,
    out_dir: &Path,
    sample_rate: f32,
    beat_window: Option<(f64, f64, f64)>,
) -> Result<(), String> {
    println!("\nListening report -> {}", out_dir.display());
    let started = Instant::now();
    let outcome = run_listening_session(&ListenRequest {
        graph,
        title,
        sample_rate,
        window: beat_window,
        out_dir,
    })
    .map_err(|err| err.to_string())?;
    println!(
        "Listening report done in {:.1} s: {} sections, {} parts, {} findings.",
        started.elapsed().as_secs_f64(),
        outcome.report.sections.len(),
        outcome.report.parts.len(),
        outcome.report.findings.len()
    );
    for file in &outcome.files {
        println!("  * {}", file.display());
    }
    Ok(())
}
