//! Post-run PPM/MP4 encoding, WAV signal-hygiene & bar-lock analysis, and release gate assertions.

use std::{io::Write, path::Path};

use tonarack::audio::decoder::decode_audio_file;

use super::*;
// Post-Run Telemetry, WAV Verification, Video Encoding & Release Gates
// =============================================================================

pub fn write_ppm(img: &image::DynamicImage, path: &Path) {
    let rgb = img.to_rgb8();
    let mut file = std::fs::File::create(path)
        .unwrap_or_else(|e| panic!("create ppm {}: {e}", path.display()));
    write!(file, "P6\n{} {}\n255\n", rgb.width(), rgb.height())
        .unwrap_or_else(|e| panic!("write ppm header {}: {e}", path.display()));
    file.write_all(rgb.as_raw())
        .unwrap_or_else(|e| panic!("write ppm body {}: {e}", path.display()));
}

pub fn encode_stress_mp4(frames_dir: &Path, wav_path: &Path, out_mp4: &Path) {
    assert!(
        wav_path
            .metadata()
            .is_ok_and(|meta| meta.len() > MIN_WAV_BYTES_FOR_MUX),
        "Expected recorded WAV at {} before muxing MP4",
        wav_path.display()
    );
    let pattern = frames_dir.join("frame_%04d.ppm");
    let mut cmd = std::process::Command::new("ffmpeg");
    cmd.args([
        "-loglevel",
        "warning",
        "-y",
        "-framerate",
        FFMPEG_FRAMERATE,
        "-i",
    ])
    .arg(&pattern)
    .arg("-i")
    .arg(wav_path)
    .args([
        "-vf",
        FFMPEG_SCALE_FILTER,
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-crf",
        FFMPEG_CRF,
        "-c:a",
        "aac",
        "-b:a",
        FFMPEG_AUDIO_BITRATE,
        "-shortest",
    ])
    .arg(out_mp4);
    let status = cmd
        .status()
        .unwrap_or_else(|e| panic!("spawn ffmpeg for {}: {e}", out_mp4.display()));
    assert!(
        status.success(),
        "ffmpeg failed muxing {}",
        out_mp4.display()
    );
    let mp4_bytes = out_mp4
        .metadata()
        .unwrap_or_else(|e| panic!("stat {}: {e}", out_mp4.display()))
        .len();
    assert!(
        mp4_bytes >= MIN_OUTPUT_MP4_BYTES,
        "Encoded MP4 {} too small ({mp4_bytes} bytes)",
        out_mp4.display()
    );
}

fn percentile(sorted: &[f64], quantile: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = (((sorted.len() - 1) as f64) * quantile).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

pub fn compute_phase_metrics(label: &'static str, samples: &[FrameSample]) -> PhaseFrameMetrics {
    let frame_count = samples.len();
    let denom = frame_count.max(1) as f64;
    let mut dts: Vec<f64> = samples.iter().map(|s| s.engine_dt_ms).collect();
    dts.sort_by(f64::total_cmp);

    let mean_ms = dts.iter().sum::<f64>() / denom;
    let max_ms = dts.last().copied().unwrap_or(0.0);
    let mut totals = AllocSnapshot::default();
    let mut max_ui_allocs_per_frame = 0u64;
    for sample in samples {
        totals.saturating_add_assign(&sample.allocs);
        max_ui_allocs_per_frame = max_ui_allocs_per_frame.max(sample.allocs.ui_allocs);
    }

    PhaseFrameMetrics {
        phase: label,
        frame_count,
        mean_ms,
        p50_ms: percentile(&dts, PCT_P50),
        p95_ms: percentile(&dts, PCT_P95),
        p99_ms: percentile(&dts, PCT_P99),
        max_ms,
        mean_fps: MS_PER_SEC / mean_ms.max(MIN_FPS_MS_FLOOR),
        min_fps: MS_PER_SEC / max_ms.max(MIN_FPS_MS_FLOOR),
        mean_ui_allocs_per_frame: totals.ui_allocs as f64 / denom,
        max_ui_allocs_per_frame,
        mean_ui_bytes_per_frame: totals.ui_bytes as f64 / denom,
        total_ui_allocs: totals.ui_allocs,
        total_ui_bytes: totals.ui_bytes,
        total_audio_allocs: totals.audio_allocs,
        total_audio_bytes: totals.audio_bytes,
        total_bg_allocs: totals.bg_allocs,
        total_bg_bytes: totals.bg_bytes,
        total_global_allocs: totals.global_allocs,
        total_global_bytes: totals.global_bytes,
        total_global_deallocs: totals.global_deallocs,
    }
}

pub fn analyze_recorded_wav(wav_path: &Path) -> AudioProfileReport {
    let decoded = decode_audio_file(wav_path)
        .unwrap_or_else(|e| panic!("decode WAV {}: {e}", wav_path.display()));
    assert_eq!(decoded.sample_rate, AUDIO_SAMPLE_RATE_HZ);
    assert_eq!(decoded.channels, AUDIO_CHANNELS);

    let ch = decoded.channels as usize;
    let sample_count = decoded.samples.len();
    let duration_secs = (sample_count / ch) as f64 / f64::from(decoded.sample_rate);
    let mut peak_abs = 0.0_f32;
    let mut clipped_samples = 0usize;
    let mut max_sample_step = 0.0_f32;
    let mut discontinuity_count = 0usize;
    let mut prev_per_ch = [0.0_f32; AUDIO_CHANNELS as usize];
    let mut has_prev = false;

    for frame in decoded.samples.chunks_exact(ch) {
        for (c, &s) in frame.iter().enumerate() {
            if !s.is_finite() || s.abs() >= CLIP_PEAK_THRESHOLD {
                clipped_samples += 1;
            }
            if s.is_finite() {
                peak_abs = peak_abs.max(s.abs());
                if has_prev {
                    let step = (s - prev_per_ch[c]).abs();
                    max_sample_step = max_sample_step.max(step);
                    if step > MAX_ALLOWED_SAMPLE_STEP {
                        discontinuity_count += 1;
                    }
                }
                prev_per_ch[c] = s;
            }
        }
        has_prev = true;
    }

    let mut beat_rms_db = Vec::new();
    let mut silent_beats = 0usize;
    let mut min_beat_rms_db = f64::INFINITY;
    for chunk in decoded
        .samples
        .as_chunks::<INTERLEAVED_SAMPLES_PER_BEAT>()
        .0
    {
        let rms = (chunk
            .iter()
            .map(|&s| f64::from(s) * f64::from(s))
            .sum::<f64>()
            / chunk.len() as f64)
            .sqrt();
        let db = DB_AMPLITUDE_SCALE * rms.max(MIN_DB_FLOOR_AMP).log10();
        if rms < MIN_AUDIBLE_BEAT_RMS {
            silent_beats += 1;
        }
        min_beat_rms_db = min_beat_rms_db.min(db);
        beat_rms_db.push(db);
    }

    AudioProfileReport {
        wav_path: wav_path.display().to_string(),
        sample_rate_hz: decoded.sample_rate,
        channels: decoded.channels,
        sample_count,
        duration_secs,
        peak_abs,
        clipped_samples,
        max_sample_step,
        discontinuity_count,
        beat_rms_db,
        silent_beats,
        min_beat_rms_db: if min_beat_rms_db.is_finite() {
            min_beat_rms_db
        } else {
            DB_AMPLITUDE_SCALE * MIN_DB_FLOOR_AMP.log10()
        },
    }
}

pub fn analyze_transport(beats: &[f64]) -> TransportProfileReport {
    let initial_beats = beats.first().copied().unwrap_or(0.0);
    let final_beats = beats.last().copied().unwrap_or(0.0);
    let total_beats_advanced = final_beats - initial_beats;
    let mut backward_jumps = 0usize;
    let mut consecutive_frozen = 0usize;
    let mut max_consecutive_frozen_frames = 0usize;

    for pair in beats.windows(2) {
        if pair[1] < pair[0] - TRANSPORT_BACKWARD_EPSILON {
            backward_jumps += 1;
        }
        if (pair[1] - pair[0]).abs() <= TRANSPORT_ADVANCE_EPSILON {
            consecutive_frozen += 1;
            max_consecutive_frozen_frames = max_consecutive_frozen_frames.max(consecutive_frozen);
        } else {
            consecutive_frozen = 0;
        }
    }

    let transport_monotonic = backward_jumps == 0
        && max_consecutive_frozen_frames <= MAX_CONSECUTIVE_FROZEN_FRAMES
        && total_beats_advanced >= MIN_TOTAL_BEATS_ADVANCED;

    TransportProfileReport {
        initial_beats,
        final_beats,
        total_beats_advanced,
        backward_jumps,
        max_consecutive_frozen_frames,
        transport_monotonic,
    }
}

pub fn print_profile_summary(report: &ReleaseStressProfileReport, profile_path: &Path) {
    println!("=== TONA RELEASE STRESS PROFILE ({}) ===", report.preset);
    println!(
        "JSON: {} | MP4: {}",
        profile_path.display(),
        report.video_path
    );
    println!(
        "Audio: {:.3}s ({} samples @ {} Hz {}ch) peak={:.4} clipped={} max_step={:.4} clicks={} beats={} silent={} min_db={:.2}",
        report.audio.duration_secs,
        report.audio.sample_count,
        report.audio.sample_rate_hz,
        report.audio.channels,
        report.audio.peak_abs,
        report.audio.clipped_samples,
        report.audio.max_sample_step,
        report.audio.discontinuity_count,
        report.audio.beat_rms_db.len(),
        report.audio.silent_beats,
        report.audio.min_beat_rms_db
    );
    println!(
        "Transport: {:.3} -> {:.3} (+{:.3} beats) backward_jumps={} max_frozen={} monotonic={}",
        report.transport.initial_beats,
        report.transport.final_beats,
        report.transport.total_beats_advanced,
        report.transport.backward_jumps,
        report.transport.max_consecutive_frozen_frames,
        report.transport.transport_monotonic
    );
    println!(
        "FontAtlasSet: keys={} bytes={}",
        report.verifications.font_atlas_keys, report.verifications.font_atlas_bytes
    );
    for m in std::iter::once(&report.overall).chain(report.phases.iter()) {
        println!(
            "PHASE {:<18} n={:>3} mean={:>6.2}ms p50={:>6.2}ms p95={:>6.2}ms p99={:>6.2}ms max={:>6.2}ms fps={:>6.1} (min {:>5.1}) ui_allocs={:>7.1}/f (max {:>6}) ui_kib={:>7.1}/f audio_allocs={} bg_allocs={}",
            m.phase,
            m.frame_count,
            m.mean_ms,
            m.p50_ms,
            m.p95_ms,
            m.p99_ms,
            m.max_ms,
            m.mean_fps,
            m.min_fps,
            m.mean_ui_allocs_per_frame,
            m.max_ui_allocs_per_frame,
            m.mean_ui_bytes_per_frame / BYTES_PER_KIB,
            m.total_audio_allocs,
            m.total_bg_allocs
        );
    }
}

pub fn assert_release_gates(report: &ReleaseStressProfileReport) {
    assert_eq!(report.overall.frame_count, TOTAL_VIDEO_FRAMES as usize);
    assert!(
        report.audio.duration_secs >= MIN_RECORDED_DURATION_SECS,
        "Recorded audio {:.3}s < {MIN_RECORDED_DURATION_SECS}s",
        report.audio.duration_secs
    );
    assert_eq!(
        report.audio.clipped_samples, 0,
        "Audio clipped (peak={:.4})",
        report.audio.peak_abs
    );
    assert!(
        report.audio.peak_abs < CLIP_PEAK_THRESHOLD,
        "Audio peak {:.4} >= {CLIP_PEAK_THRESHOLD}",
        report.audio.peak_abs
    );
    assert_eq!(
        report.audio.discontinuity_count, 0,
        "Audio step clicks detected (max_step={:.4})",
        report.audio.max_sample_step
    );
    assert!(report.audio.beat_rms_db.len() >= MIN_RECORDED_BEATS);
    assert_eq!(
        report.audio.silent_beats, 0,
        "Silent beats detected: {:?}",
        report.audio.beat_rms_db
    );
    assert!(
        report.transport.transport_monotonic,
        "Transport non-monotonic: {:?}",
        report.transport
    );

    let v = &report.verifications;
    assert!(
        v.node_added_verified
            && v.node_moved_verified
            && v.zoom_verified
            && v.pan_verified
            && v.cable_connected_verified
            && v.cable_disconnected_verified
            && v.knob_tweaked_verified
            && v.node_removed_verified,
        "Interactive stress verifications failed: {v:?}"
    );
    for m in &report.phases {
        let cap = match m.phase {
            "baseline" | "final_settled" => MAX_STEADY_STATE_UI_ALLOCS_PER_FRAME,
            "move_nodes" | "zoom_in_out" | "pan" => MAX_INTERACTIVE_UI_ALLOCS_PER_FRAME,
            _ => continue,
        };
        assert!(
            m.mean_ui_allocs_per_frame <= cap,
            "Allocator explosion in '{}': {:.1} UI allocs/frame > {cap:.1}",
            m.phase,
            m.mean_ui_allocs_per_frame
        );
    }
}

// =============================================================================
