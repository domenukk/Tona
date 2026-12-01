//! Track ML.106a end-to-end verification suite:
//! - Enriched `tonband::stem_separation` (envelope correlations, loudness-matched 10-band ISO
//!   octave MAE, sub-bar 8th-note bass/lead pitch match, active-bar lead coverage, `SxS` windows)
//! - Rust SSOT 4-device speaker translation (`tonalang::analysis::device_translation`)
//! - Rust SSOT multi-format audio decoding & mastering gate (`tonalang::analysis::file_gate`)
//! - First-class reference audio comparison (`tonalang::analysis::reference_compare`) with odd
//!   meters, offsets, auto-align, cross-sample-rate conversion, and variable-BPM `MasterTempoMap`
//! - Upgraded `tona-measure` CLI (`--analyze-audio`, `--simulate-device`, `--reference`, `--tokens`,
//!   `-d`/`-s`, `--help`, `--version`, and exact `0`/`1`/`2` exit codes)

use std::{f32::consts::TAU, fs::File, path::Path, process::Command};

use audio_engine::{
    io::{BitDepth, DitherType, FlacWriter, OggWriter, WavWriter},
    stem_separation::{
        SXS_LABEL_LOWEST_SCORING, StemCompareConfig, compare_master_buffers_by_bar,
        compare_master_buffers_by_bar_with_config,
    },
};
use tonalang::{
    analysis::{
        AudioAnalyzer, DeliveryTarget, DeviceVerdict, FileAnalysisOptions, FileQualityReport,
        FundamentalStatus, MultiDeviceTranslationReport, PlaybackDevice, ReferenceAlignMode,
        ReferenceCompareRequest, ReferenceComparisonReport, analyze_audio_file,
        compare_audio_files, compare_rendered_to_reference_file, decode_audio_file,
        evaluate_device_translation, export_simulated_device_wav, format_file_quality_report,
        format_reference_comparison_markdown, simulate_device_audio,
    },
    compile,
    runtime::AudioRuntime,
};

const SR_44K: u32 = 44_100;
const SR_48K: u32 = 48_000;
const TEST_BPM: f64 = 120.0;

fn midi_to_hz(midi: i32) -> f32 {
    440.0 * 2.0_f32.powf((midi as f32 - 69.0) / 12.0)
}

fn write_stereo_wav(path: &Path, left: &[f32], right: &[f32], sr: u32, depth: BitDepth) {
    let n = left.len().min(right.len());
    let mut interleaved = Vec::with_capacity(n * 2);
    for (&l, &r) in left[..n].iter().zip(&right[..n]) {
        interleaved.push(l);
        interleaved.push(r);
    }
    let file = File::create(path).expect("create test WAV");
    let mut writer = WavWriter::new(file, sr, 2, DitherType::None, depth).expect("init WavWriter");
    writer
        .write_samples(&interleaved)
        .expect("write WAV samples");
    writer.finalize().expect("finalize WAV");
}

fn build_riff_wav(fmt_body: &[u8], data: &[u8]) -> Vec<u8> {
    let riff_size = 4 + (8 + fmt_body.len() as u32) + (8 + data.len() as u32);
    let mut out = Vec::with_capacity((riff_size + 8) as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&(fmt_body.len() as u32).to_le_bytes());
    out.extend_from_slice(fmt_body);
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    out
}

fn write_extensible_24bit_wav(path: &Path, left: &[f32], right: &[f32], sr: u32) {
    let mut fmt = Vec::with_capacity(40);
    fmt.extend_from_slice(&0xFFFE_u16.to_le_bytes());
    fmt.extend_from_slice(&2_u16.to_le_bytes());
    fmt.extend_from_slice(&sr.to_le_bytes());
    fmt.extend_from_slice(&(sr * 6).to_le_bytes());
    fmt.extend_from_slice(&6_u16.to_le_bytes());
    fmt.extend_from_slice(&24_u16.to_le_bytes());
    fmt.extend_from_slice(&22_u16.to_le_bytes());
    fmt.extend_from_slice(&24_u16.to_le_bytes());
    fmt.extend_from_slice(&3_u32.to_le_bytes());
    fmt.extend_from_slice(&1_u32.to_le_bytes());
    fmt.extend_from_slice(&[0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71]);
    let mut data = Vec::with_capacity(left.len().min(right.len()) * 6);
    for (&l, &r) in left.iter().zip(right) {
        for s in [l, r] {
            data.extend_from_slice(
                &((s.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32).to_le_bytes()[..3],
            );
        }
    }
    std::fs::write(path, build_riff_wav(&fmt, &data)).expect("write extensible WAV");
}

fn write_float64_wav(path: &Path, left: &[f32], right: &[f32], sr: u32) {
    let mut fmt = Vec::with_capacity(16);
    fmt.extend_from_slice(&3_u16.to_le_bytes());
    fmt.extend_from_slice(&2_u16.to_le_bytes());
    fmt.extend_from_slice(&sr.to_le_bytes());
    fmt.extend_from_slice(&(sr * 16).to_le_bytes());
    fmt.extend_from_slice(&16_u16.to_le_bytes());
    fmt.extend_from_slice(&64_u16.to_le_bytes());
    let mut data = Vec::with_capacity(left.len().min(right.len()) * 16);
    for (&l, &r) in left.iter().zip(right) {
        data.extend_from_slice(&f64::from(l).to_le_bytes());
        data.extend_from_slice(&f64::from(r).to_le_bytes());
    }
    std::fs::write(path, build_riff_wav(&fmt, &data)).expect("write float64 WAV");
}

struct PhraseSynthOpts {
    sample_rate: u32,
    bpm: f64,
    beats_per_bar: f64,
    bars: usize,
    bass_semitone_shift: i32,
    bass_gain: f32,
    lead_active_bars: [bool; 4],
}

/// Independent analytical 4-stem synthesizer with dynamic per-bar envelopes and moving 8th-note
/// bass & lead lines (never invokes `AudioRuntime`, avoiding common-mode engine masking).
fn synth_multistem_phrase(opts: &PhraseSynthOpts) -> (Vec<f32>, Vec<f32>) {
    const BASS_8TH_MIDI: [i32; 8] = [33, 33, 36, 36, 33, 36, 33, 33]; // A1 & C2
    const LEAD_8TH_MIDI: [i32; 8] = [69, 72, 74, 76, 79, 76, 74, 72]; // A4..G5
    const BASS_BAR_ENV: [f32; 4] = [1.00, 0.55, 0.95, 0.50];
    const LEAD_BAR_ENV: [f32; 4] = [0.65, 0.95, 0.75, 1.00];
    const PAD_BAR_ENV: [f32; 4] = [0.70, 0.92, 0.72, 0.96];
    const DRUM_BAR_ENV: [f32; 4] = [0.60, 1.00, 0.85, 0.95];

    let sr = f64::from(opts.sample_rate);
    let bar_secs = (60.0 / opts.bpm) * opts.beats_per_bar;
    let total_samples = ((opts.bars as f64) * bar_secs * sr).round() as usize;
    let steps_per_bar = ((opts.beats_per_bar * 2.0).round() as usize).max(1);
    let mut left = Vec::with_capacity(total_samples);
    let mut right = Vec::with_capacity(total_samples);
    let mut bass_phase = 0.0_f32;
    let mut lead_phase = 0.0_f32;
    let inv_sr = 1.0 / (opts.sample_rate as f32);

    for i in 0..total_samples {
        let t = (i as f64) / sr;
        let bar_pos = t / bar_secs;
        let bar_idx = (bar_pos.floor() as usize).min(opts.bars.saturating_sub(1));
        let bar_frac = bar_pos - (bar_idx as f64);
        let step_idx =
            ((bar_frac * (steps_per_bar as f64)).floor() as usize).min(steps_per_bar - 1);
        let b_mod = bar_idx % 4;
        let bass_env = BASS_BAR_ENV[b_mod];
        let lead_env = LEAD_BAR_ENV[b_mod];
        let pad_env = PAD_BAR_ENV[b_mod];
        let drum_env = DRUM_BAR_ENV[b_mod];

        let bass_midi = BASS_8TH_MIDI[(step_idx + bar_idx * 2) % BASS_8TH_MIDI.len()]
            + opts.bass_semitone_shift;
        bass_phase = (bass_phase + TAU * midi_to_hz(bass_midi) * inv_sr).rem_euclid(TAU);
        let bass = opts.bass_gain * 0.30 * bass_env * bass_phase.sin();

        let lead_midi = LEAD_8TH_MIDI[(step_idx + bar_idx) % LEAD_8TH_MIDI.len()];
        lead_phase = (lead_phase + TAU * midi_to_hz(lead_midi) * inv_sr).rem_euclid(TAU);
        let lead = if opts.lead_active_bars[b_mod] {
            0.22 * lead_env * lead_phase.sin()
        } else {
            0.0
        };

        let tf = t as f32;
        let pad_root = if bar_idx.is_multiple_of(2) {
            246.94_f32
        } else {
            261.63_f32
        };
        let pad = 0.14
            * pad_env
            * ((TAU * pad_root * tf).sin() + 0.7 * (TAU * pad_root * 1.25 * tf).sin());
        let side = 0.06 * pad_env * (TAU * 523.25 * tf).sin();

        let beat_phase = (t % (60.0 / opts.bpm)) as f32;
        let drum = if beat_phase < 0.014 {
            0.36 * drum_env * (TAU * 2200.0 * tf).sin() * (1.0 - beat_phase / 0.014)
        } else {
            0.0
        };

        let mid = bass + lead + pad + drum;
        left.push(mid + side);
        right.push(mid - side);
    }
    (left, right)
}

#[test]
fn identical_and_gain_shifted_buffers_hit_exact_stem_metrics() {
    let base_opts = PhraseSynthOpts {
        sample_rate: SR_48K,
        bpm: TEST_BPM,
        beats_per_bar: 4.0,
        bars: 4,
        bass_semitone_shift: 0,
        bass_gain: 1.0,
        lead_active_bars: [true, true, true, true],
    };
    let (ref_l, ref_r) = synth_multistem_phrase(&base_opts);
    let cfg = StemCompareConfig::new(TEST_BPM)
        .with_beats_per_bar(4.0)
        .with_sxs_window_bars(2)
        .with_max_sxs_windows(3);
    let rep = compare_master_buffers_by_bar_with_config(
        &ref_l,
        &ref_r,
        &ref_l,
        &ref_r,
        SR_48K as f32,
        cfg,
    );
    assert_eq!(rep.bars_compared, 4);
    assert!(
        rep.overall_score_100 > 99.0,
        "score={}",
        rep.overall_score_100
    );
    assert!(
        rep.octave_spectral_mae_db < 0.05,
        "mae={}",
        rep.octave_spectral_mae_db
    );
    assert!((rep.bass_eighth_note_match - 1.0).abs() < 1e-5);
    assert!((rep.lead_eighth_note_match - 1.0).abs() < 1e-5);
    assert!((rep.lead_active_bar_coverage - 1.0).abs() < 1e-5);
    assert!((rep.drum_envelope_correlation - 1.0).abs() < 1e-4);
    assert!((rep.bass_envelope_correlation - 1.0).abs() < 1e-4);
    assert!((rep.lead_envelope_correlation - 1.0).abs() < 1e-4);
    assert!((rep.pad_envelope_correlation - 1.0).abs() < 1e-4);
    assert_eq!(rep.suggested_sxs_windows.len(), 3);
    assert!(
        rep.suggested_sxs_windows
            .iter()
            .all(|w| w.mean_score_100 > 99.0)
    );

    // Legacy 7-argument signature preserves exact compatibility.
    let legacy =
        compare_master_buffers_by_bar(&ref_l, &ref_r, &ref_l, &ref_r, SR_48K as f32, TEST_BPM, 0.0);
    assert!((legacy.overall_score_100 - rep.overall_score_100).abs() < 1e-4);

    // Pure -6 dB gain shift produces ~0.0 dB loudness-matched octave spectral MAE and 1.0 correlations.
    let quiet_l: Vec<f32> = ref_l.iter().map(|&s| s * 0.5).collect();
    let quiet_r: Vec<f32> = ref_r.iter().map(|&s| s * 0.5).collect();
    let gain_rep = compare_master_buffers_by_bar_with_config(
        &ref_l,
        &ref_r,
        &quiet_l,
        &quiet_r,
        SR_48K as f32,
        cfg,
    );
    assert!(
        gain_rep.octave_spectral_mae_db < 0.05,
        "pure gain shift must yield <0.05 dB MAE, got {}",
        gain_rep.octave_spectral_mae_db
    );
    assert!((gain_rep.bass_eighth_note_match - 1.0).abs() < 1e-5);
    assert!((gain_rep.lead_eighth_note_match - 1.0).abs() < 1e-5);
    assert!((gain_rep.bass_envelope_correlation - 1.0).abs() < 1e-4);
    assert!((gain_rep.lead_active_bar_coverage - 1.0).abs() < 1e-5);
}

#[test]
fn transposed_muted_bass_and_partial_lead_drop_targeted_metrics() {
    let base = PhraseSynthOpts {
        sample_rate: SR_44K,
        bpm: TEST_BPM,
        beats_per_bar: 4.0,
        bars: 4,
        bass_semitone_shift: 0,
        bass_gain: 1.0,
        lead_active_bars: [true, true, true, true],
    };
    let (ref_l, ref_r) = synth_multistem_phrase(&base);

    // 1. Tritone-transposed bass drops bass similarity and 8th-note match while preserving lead.
    let (tr_l, tr_r) = synth_multistem_phrase(&PhraseSynthOpts {
        bass_semitone_shift: 6,
        ..base
    });
    let tr_rep =
        compare_master_buffers_by_bar(&ref_l, &ref_r, &tr_l, &tr_r, SR_44K as f32, TEST_BPM, 0.0);
    assert!(tr_rep.mean_bass_similarity < 0.25);
    assert!(tr_rep.bass_eighth_note_match < 0.10);
    assert!(tr_rep.lead_eighth_note_match > 0.90);

    // 2. Muted bass collapses bass similarity, 8th-note match, and bass envelope correlation.
    let (mb_l, mb_r) = synth_multistem_phrase(&PhraseSynthOpts {
        bass_gain: 0.0,
        ..base
    });
    let mb_rep =
        compare_master_buffers_by_bar(&ref_l, &ref_r, &mb_l, &mb_r, SR_44K as f32, TEST_BPM, 0.0);
    assert!(mb_rep.mean_bass_similarity < 0.10);
    assert!(mb_rep.bass_eighth_note_match < 0.05);
    assert!(mb_rep.bass_envelope_correlation < 0.10);
    assert!(mb_rep.octave_spectral_mae_db > 2.0);

    // 3. Lead muted in bars 3..=4 yields 0.50 active-bar coverage and pins SxS worst window to 3..=4.
    let (pl_l, pl_r) = synth_multistem_phrase(&PhraseSynthOpts {
        lead_active_bars: [true, true, false, false],
        ..base
    });
    let pl_rep = compare_master_buffers_by_bar_with_config(
        &ref_l,
        &ref_r,
        &pl_l,
        &pl_r,
        SR_44K as f32,
        StemCompareConfig::new(TEST_BPM)
            .with_sxs_window_bars(2)
            .with_max_sxs_windows(2),
    );
    assert!(
        (pl_rep.lead_active_bar_coverage - 0.5).abs() < 0.05,
        "coverage={}",
        pl_rep.lead_active_bar_coverage
    );
    let worst = pl_rep
        .suggested_sxs_windows
        .iter()
        .find(|w| w.label == SXS_LABEL_LOWEST_SCORING)
        .expect("worst window present");
    assert_eq!((worst.start_bar, worst.end_bar), (3, 4));
}

#[test]
fn odd_meters_3_4_and_7_8_with_exact_offset_and_auto_align() {
    let dir = tempfile::tempdir().expect("tempdir");
    let offset_secs = 1.37_f64;
    let pad_samples = (offset_secs * f64::from(SR_48K)).round() as usize;

    for (label, beats_per_bar) in [("waltz_3_4", 3.0_f64), ("prog_7_8", 3.5_f64)] {
        let (cand_l, cand_r) = synth_multistem_phrase(&PhraseSynthOpts {
            sample_rate: SR_48K,
            bpm: 132.0,
            beats_per_bar,
            bars: 6,
            bass_semitone_shift: 0,
            bass_gain: 1.0,
            lead_active_bars: [true, false, true, true],
        });
        let mut ref_l = vec![0.0_f32; pad_samples];
        let mut ref_r = vec![0.0_f32; pad_samples];
        ref_l.extend_from_slice(&cand_l);
        ref_r.extend_from_slice(&cand_r);

        let ref_wav = dir.path().join(format!("{label}_ref.wav"));
        let cand_wav = dir.path().join(format!("{label}_cand.wav"));
        write_stereo_wav(&ref_wav, &ref_l, &ref_r, SR_48K, BitDepth::Float32);
        write_stereo_wav(&cand_wav, &cand_l, &cand_r, SR_48K, BitDepth::Float32);

        // Unaligned comparison fails cleanly.
        let unaligned = compare_audio_files(
            &ref_wav,
            &cand_wav,
            &ReferenceCompareRequest::new(132.0).with_beats_per_bar(beats_per_bar),
        )
        .expect("unaligned compare");
        assert!(
            unaligned.stem_comparison.overall_score_100 < 85.0,
            "{label} unaligned score unexpectedly high: {}",
            unaligned.stem_comparison.overall_score_100
        );

        // Exact offset aligns every 3/4 and 7/8 bar boundary cleanly.
        let exact = compare_audio_files(
            &ref_wav,
            &cand_wav,
            &ReferenceCompareRequest::new(132.0)
                .with_beats_per_bar(beats_per_bar)
                .with_align_mode(ReferenceAlignMode::ExactOffsetSecs(offset_secs)),
        )
        .expect("exact-offset compare");
        assert_eq!(exact.stem_comparison.bars_compared, 6, "{label}");
        assert!(
            exact.stem_comparison.overall_score_100 > 99.0,
            "{label}: {}",
            exact.stem_comparison.overall_score_100
        );
        assert!(
            exact.stem_comparison.bass_eighth_note_match > 0.99,
            "{label}"
        );

        // Auto-onset alignment recovers the 1.37s offset to within 20 ms and scores > 96.
        let auto = compare_audio_files(
            &ref_wav,
            &cand_wav,
            &ReferenceCompareRequest::new(132.0)
                .with_beats_per_bar(beats_per_bar)
                .with_align_mode(ReferenceAlignMode::AutoOnset {
                    max_search_secs: 8.0,
                }),
        )
        .expect("auto-align compare");
        assert!(
            (auto.applied_ref_offset_secs - offset_secs).abs() < 0.025,
            "{label} auto offset={} vs expected {offset_secs}",
            auto.applied_ref_offset_secs
        );
        assert!(
            auto.stem_comparison.overall_score_100 > 96.0,
            "{label}: {}",
            auto.stem_comparison.overall_score_100
        );

        let md = format_reference_comparison_markdown(&auto);
        assert!(
            md.contains("Overall Similarity Score")
                && md.contains("Suggested SxS Listening Windows")
        );
    }
}

#[test]
fn cross_sample_rate_44100_vs_48000_and_multiformat_decoding() {
    let dir = tempfile::tempdir().expect("tempdir");
    let opts_44 = PhraseSynthOpts {
        sample_rate: SR_44K,
        bpm: TEST_BPM,
        beats_per_bar: 4.0,
        bars: 4,
        bass_semitone_shift: 0,
        bass_gain: 1.0,
        lead_active_bars: [true, true, true, true],
    };
    let opts_48 = PhraseSynthOpts {
        sample_rate: SR_48K,
        ..opts_44
    };
    let (ref_l, ref_r) = synth_multistem_phrase(&opts_44);
    let (cand_l, cand_r) = synth_multistem_phrase(&opts_48);

    let ref_44_wav = dir.path().join("ref_44k.wav");
    let cand_48_wav = dir.path().join("cand_48k.wav");
    write_stereo_wav(&ref_44_wav, &ref_l, &ref_r, SR_44K, BitDepth::Pcm16);
    write_stereo_wav(&cand_48_wav, &cand_l, &cand_r, SR_48K, BitDepth::Pcm24);

    let cross = compare_audio_files(
        &ref_44_wav,
        &cand_48_wav,
        &ReferenceCompareRequest::new(TEST_BPM),
    )
    .expect("44.1k vs 48k compare");
    assert_eq!(cross.sample_rate, SR_48K);
    assert_eq!(cross.stem_comparison.bars_compared, 4);
    assert!(
        cross.stem_comparison.overall_score_100 > 96.0,
        "score={}",
        cross.stem_comparison.overall_score_100
    );
    assert!(
        cross.stem_comparison.octave_spectral_mae_db < 0.5,
        "mae={}",
        cross.stem_comparison.octave_spectral_mae_db
    );
    assert!(cross.stem_comparison.bass_eighth_note_match > 0.90);
    assert!(cross.stem_comparison.lead_eighth_note_match > 0.90);

    // Multi-format decoder coverage: WAVE_FORMAT_EXTENSIBLE 24-bit, IEEE float64 WAV, FLAC, and OGG.
    let ext_wav = dir.path().join("ext24.wav");
    let f64_wav = dir.path().join("float64.wav");
    let flac_path = dir.path().join("ref.flac");
    let ogg_path = dir.path().join("ref.ogg");
    let codec_frames = SR_44K as usize;
    let tone_l: Vec<f32> = (0..codec_frames)
        .map(|i| 0.45 * (TAU * 440.0 * (i as f32) / (SR_44K as f32)).sin())
        .collect();
    let tone_r: Vec<f32> = (0..codec_frames)
        .map(|i| 0.45 * (TAU * 554.37 * (i as f32) / (SR_44K as f32)).sin())
        .collect();
    write_extensible_24bit_wav(&ext_wav, &tone_l, &tone_r, SR_44K);
    write_float64_wav(&f64_wav, &tone_l, &tone_r, SR_44K);

    let mut inter = Vec::with_capacity(codec_frames * 2);
    for (&l, &r) in tone_l.iter().zip(&tone_r) {
        inter.extend_from_slice(&[l, r]);
    }
    let mut flac = FlacWriter::new_with_bit_depth(
        File::create(&flac_path).expect("create flac"),
        SR_44K,
        2,
        DitherType::None,
        BitDepth::Pcm16,
    )
    .expect("init flac");
    flac.write_samples(&inter).expect("write flac");
    flac.finalize().expect("finalize flac");

    let mut ogg = OggWriter::new(
        File::create(&ogg_path).expect("create ogg"),
        SR_44K,
        2,
        DitherType::None,
    )
    .expect("init ogg");
    ogg.write_samples(&inter).expect("write ogg");
    ogg.finalize().expect("finalize ogg");

    for path in [&ext_wav, &f64_wav, &flac_path, &ogg_path] {
        let dec =
            decode_audio_file(path).unwrap_or_else(|e| panic!("decode {}: {e}", path.display()));
        assert_eq!(dec.sample_rate, SR_44K, "{}", path.display());
        assert_eq!(dec.channel_count(), 2, "{}", path.display());
        assert_eq!(dec.frame_count(), codec_frames, "{}", path.display());
        assert!(
            (dec.channels[0][100] - tone_l[100]).abs() < 2e-3,
            "{}",
            path.display()
        );
    }
}

#[test]
fn variable_bpm_tempo_map_comparison_aligns_ramped_bars() {
    let dir = tempfile::tempdir().expect("tempdir");
    let script = "\
bpm: 96
root: A2
scale: #minor

kick = Drum(#kick, gain: 0.65)
bass = PolySynth(waveform: #saw, cutoff: 220hz, gain: 0.55)
lead = PolySynth(waveform: #triangle, cutoff: 4khz, gain: 0.5)

#accel 2bars {
    bpm = 96 -> 144
    kick [X _ _ _  X _ _ _]
    bass [A1 _ C2 _]
    lead [A4 C5 E5 G5]
}

#decel 2bars {
    bpm = 144 -> 108
    kick [X _ _ _  X _ _ _]
    bass [D2 _ E2 _]
    lead [E5 D5 C5 A4]
}

song {
    #accel
    #decel
}
";
    let compiled = compile(script);
    let graph = compiled
        .graph
        .unwrap_or_else(|| panic!("compile variable-BPM failed: {:?}", compiled.diagnostics));
    let tempo_map = tonalang::runtime::subsystems_and_video::MasterTempoMap::from_graph(&graph);
    assert!(
        !tempo_map.is_constant(),
        "expected active BPM automation curve"
    );
    let dur = tempo_map.duration_secs_between(0.0, graph.loop_length_beats) as f32;

    let mut rt = AudioRuntime::new(SR_48K as f32);
    rt.load_graph(graph.clone(), false);
    let (left, right) = rt.render_offline(dur);

    let ref_wav = dir.path().join("var_tempo_ref.wav");
    write_stereo_wav(&ref_wav, &left, &right, SR_48K, BitDepth::Float32);

    let req = ReferenceCompareRequest::new(graph.bpm).with_beats_per_bar(graph.beats_per_bar());
    let rep =
        compare_rendered_to_reference_file(&ref_wav, &left, &right, SR_48K, &req, Some(&graph))
            .expect("variable-BPM compare");
    assert!(rep.variable_tempo);
    assert_eq!(rep.stem_comparison.bars_compared, 4);
    assert!(rep.stem_comparison.overall_score_100 > 99.0);
    assert!(rep.lufs_delta_db.abs() < 0.05);
}

#[test]
fn device_translation_ssot_flags_sub_only_harsh_antiphase_and_roundtrips_json() {
    let n = (SR_48K as usize) * 4;
    let inv_sr = 1.0 / (SR_48K as f32);

    // 1. Pure 42 Hz sub-bass -> Deficient missing fundamental + severe drop on laptop/phone.
    let sub_only: Vec<f32> = (0..n)
        .map(|i| 0.5 * (TAU * 42.0 * (i as f32) * inv_sr).sin())
        .collect();
    let sub_rep =
        evaluate_device_translation(&sub_only, &sub_only, SR_48K as f32, DeliveryTarget::Auto);
    assert_eq!(
        sub_rep.missing_fundamental_status,
        FundamentalStatus::Deficient
    );
    assert!(
        sub_rep.missing_fundamental_ratio < 0.05,
        "ratio={}",
        sub_rep.missing_fundamental_ratio
    );
    assert!(sub_rep.translation_score < 70);

    // Adding 3rd & 4th upper-bass harmonics promotes status to Strong.
    let rich_bass: Vec<f32> = (0..n)
        .map(|i| {
            let t = (i as f32) * inv_sr;
            0.35 * (TAU * 45.0 * t).sin()
                + 0.30 * (TAU * 135.0 * t).sin()
                + 0.20 * (TAU * 225.0 * t).sin()
        })
        .collect();
    let rich_rep =
        evaluate_device_translation(&rich_bass, &rich_bass, SR_48K as f32, DeliveryTarget::Auto);
    assert_eq!(
        rich_rep.missing_fundamental_status,
        FundamentalStatus::Strong
    );

    // 2. 3.5 kHz upper-mid glare -> TinnyHarsh on Laptop & Phone.
    let harsh: Vec<f32> = (0..n)
        .map(|i| 0.45 * (TAU * 3500.0 * (i as f32) * inv_sr).sin())
        .collect();
    let harsh_rep =
        evaluate_device_translation(&harsh, &harsh, SR_48K as f32, DeliveryTarget::Auto);
    let laptop = harsh_rep
        .devices
        .iter()
        .find(|d| d.device == PlaybackDevice::Laptop)
        .expect("laptop");
    let phone = harsh_rep
        .devices
        .iter()
        .find(|d| d.device == PlaybackDevice::Phone)
        .expect("phone");
    assert_eq!(laptop.verdict, DeviceVerdict::TinnyHarsh);
    assert_eq!(phone.verdict, DeviceVerdict::TinnyHarsh);
    assert!(harsh_rep.laptop_harshness_index > 1.80);

    // 3. Out-of-phase stereo -> heavy mono compatibility loss and negative phase correlation.
    let anti_r: Vec<f32> = rich_bass.iter().map(|&s| -0.9 * s).collect();
    let phase_rep =
        evaluate_device_translation(&rich_bass, &anti_r, SR_48K as f32, DeliveryTarget::Club);
    assert!(
        phase_rep.mono_compatibility_loss_db > 15.0,
        "loss={}",
        phase_rep.mono_compatibility_loss_db
    );
    assert!(phase_rep.phase_correlation < -0.95);
    assert!(
        phase_rep
            .recommendations
            .iter()
            .any(|r| r.contains("mono summing loss"))
    );

    // 4. Exact anti-phase (L == -R) also reports huge mono cancellation loss (not 0.0 dB).
    let exact_anti: Vec<f32> = rich_bass.iter().map(|&s| -s).collect();
    let exact_anti_rep =
        evaluate_device_translation(&rich_bass, &exact_anti, SR_48K as f32, DeliveryTarget::Auto);
    assert!(exact_anti_rep.mono_compatibility_loss_db >= 60.0);
    let (mono_l, mono_r) =
        simulate_device_audio(&rich_bass, &exact_anti, SR_48K as f32, PlaybackDevice::Mono);
    assert!(mono_l.iter().chain(&mono_r).all(|&s| s.abs() < 1e-6));

    // 5. All 9 delivery targets serialize with `overall_translation_score` and round-trip cleanly.
    for target in DeliveryTarget::ALL {
        let r = evaluate_device_translation(&rich_bass, &rich_bass, SR_48K as f32, target);
        let json = serde_json::to_string(&r).expect("serialize MultiDeviceTranslationReport");
        assert!(json.contains("\"overall_translation_score\""));
        assert!(json.contains(&format!("\"target_profile\":\"{}\"", target.as_str())));
        let back: MultiDeviceTranslationReport = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, r);
    }

    // 6. AudioAnalyzer::analyze_with_target populates device_translation automatically.
    let full = AudioAnalyzer::new(SR_48K as f32).analyze_with_target(
        &rich_bass,
        &rich_bass,
        120.0,
        Some("deep_house"),
    );
    let dt = full
        .device_translation
        .expect("device_translation populated");
    assert_eq!(dt.target_profile, DeliveryTarget::DeepHouse);
}

#[test]
fn file_gate_catches_hard_defects_keeps_advisories_ok_and_passes_clean_tona_render() {
    let dir = tempfile::tempdir().expect("tempdir");
    let n = (SR_48K as usize) * 2;
    let inv_sr = 1.0 / (SR_48K as f32);
    let clean_tone = |amp: f32, hz: f32| -> Vec<f32> {
        (0..n)
            .map(|i| amp * (TAU * hz * (i as f32) * inv_sr).sin())
            .collect()
    };

    // 1. Clipped WAV -> ok == false ("clipping:")
    let clipped: Vec<f32> = clean_tone(1.4, 440.0)
        .into_iter()
        .map(|s| s.clamp(-1.0, 1.0))
        .collect();
    let clip_wav = dir.path().join("clipped.wav");
    write_stereo_wav(&clip_wav, &clipped, &clipped, SR_48K, BitDepth::Float32);
    let clip_rep =
        analyze_audio_file(&clip_wav, FileAnalysisOptions::default()).expect("analyze clipped");
    assert!(!clip_rep.ok);
    assert!(
        clip_rep.defects.iter().any(|d| d.starts_with("clipping:")),
        "{:?}",
        clip_rep.defects
    );

    // 2. DC offset WAV -> ok == false ("dc_offset:")
    let dc_sig: Vec<f32> = clean_tone(0.3, 330.0)
        .into_iter()
        .map(|s| s + 0.06)
        .collect();
    let dc_wav = dir.path().join("dc.wav");
    write_stereo_wav(&dc_wav, &dc_sig, &dc_sig, SR_48K, BitDepth::Float32);
    let dc_rep = analyze_audio_file(&dc_wav, FileAnalysisOptions::default()).expect("analyze dc");
    assert!(!dc_rep.ok);
    assert!(
        dc_rep.defects.iter().any(|d| d.starts_with("dc_offset:")),
        "{:?}",
        dc_rep.defects
    );

    // 3. Clicky discontinuity WAV -> ok == false ("clicks:" or "isolated_clicks:")
    let mut click_sig = clean_tone(0.25, 220.0);
    for k in 1..=6 {
        click_sig[k * 12_000] += 0.65;
    }
    let click_wav = dir.path().join("clicks.wav");
    write_stereo_wav(
        &click_wav,
        &click_sig,
        &click_sig,
        SR_48K,
        BitDepth::Float32,
    );
    let click_rep =
        analyze_audio_file(&click_wav, FileAnalysisOptions::default()).expect("analyze clicks");
    assert!(!click_rep.ok);
    assert!(
        click_rep
            .defects
            .iter()
            .any(|d| d.starts_with("clicks:") || d.starts_with("isolated_clicks:")),
        "{:?}",
        click_rep.defects
    );

    // 4. Advisory-only harsh tone -> advisories non-empty, defects empty, ok == true!
    let harsh_clean = clean_tone(0.35, 3500.0);
    let adv_wav = dir.path().join("advisory_only.wav");
    write_stereo_wav(
        &adv_wav,
        &harsh_clean,
        &harsh_clean,
        SR_48K,
        BitDepth::Pcm16,
    );
    let adv_rep = analyze_audio_file(
        &adv_wav,
        FileAnalysisOptions::default()
            .with_device_check(true)
            .with_target(DeliveryTarget::Streaming),
    )
    .expect("analyze advisory");
    assert!(adv_rep.ok, "defects={:?}", adv_rep.defects);
    assert_eq!(adv_rep.defects.len(), 0);
    assert!(
        adv_rep
            .advisories
            .iter()
            .any(|a| a.starts_with("device: laptop tinny / harsh"))
    );
    assert!(format_file_quality_report(&adv_rep).contains("VERDICT: OK"));

    // 5. Clean Tona song render passes ok == true and OPTIMAL across all simulated devices.
    let song_src = "\
bpm: 122
root: C3
scale: #minor

kick = Drum(#kick, punch: 0.52, gain: 0.50)
hat  = Drum(#hat_closed, brightness: 7.5khz, decay: 65ms, spread: 0.7, gain: 0.34)
bass = PolySynth(waveform: #saw, cutoff: 520hz, drive: 0.25, gain: 0.46)
pad  = PolySynth(waveform: #supersaw, unison: 0.7, detune: 0.12, cutoff: 3.2khz, gain: 0.62)
    .chorus(mode: #ensemble, mix: 0.35)
    .width(1.25)
master = MasterBus(preset: #transparent)

#groove 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    hat  [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
    bass [C2 _ G2 _  Eb2 _ F2 _]
    pad  [(C3, Eb3, G3, Bb3)/1]
}

song { #groove }
";
    let graph = compile(song_src).graph.expect("compile clean Tona song");
    let mut rt = AudioRuntime::new(SR_48K as f32);
    rt.load_graph(graph, false);
    let (sl, sr_buf) = rt.render_offline(8.0);
    let clean_wav = dir.path().join("clean_tona.wav");
    write_stereo_wav(&clean_wav, &sl, &sr_buf, SR_48K, BitDepth::Pcm24);

    let clean_rep = analyze_audio_file(
        &clean_wav,
        FileAnalysisOptions::default()
            .with_device_check(true)
            .with_target(DeliveryTarget::Auto),
    )
    .expect("analyze clean Tona render");
    assert!(clean_rep.ok, "clean Tona defects={:?}", clean_rep.defects);
    let dt = clean_rep.device_translation.expect("dt present");
    for dev in &dt.devices {
        assert_eq!(
            dev.verdict,
            DeviceVerdict::Optimal,
            "device {} not OPTIMAL: {dev:?}",
            dev.device
        );
    }

    // Export simulated phone preview and verify it decodes cleanly.
    let phone_out = dir.path().join("clean_phone.wav");
    export_simulated_device_wav(&clean_wav, PlaybackDevice::Phone, &phone_out)
        .expect("export phone simulation");
    let phone_dec = decode_audio_file(&phone_out).expect("decode phone simulation");
    assert_eq!(phone_dec.sample_rate, SR_48K);
    assert_eq!(phone_dec.frame_count(), sl.len());
}

#[test]
fn tona_measure_cli_end_to_end_roundtrip() {
    let bin = env!("CARGO_BIN_EXE_tona-measure");
    let dir = tempfile::tempdir().expect("tempdir");

    // 1. --help & --version exit 0.
    let help = Command::new(bin)
        .arg("--help")
        .output()
        .expect("run --help");
    assert_eq!(help.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&help.stdout).contains("--analyze-audio"));
    let ver = Command::new(bin)
        .arg("--version")
        .output()
        .expect("run --version");
    assert_eq!(ver.status.code(), Some(0));

    // 2. Write a clean Tona script and render its reference WAV with a 0.75s leading silence offset.
    let song_path = dir.path().join("track.tona");
    let song_src = "\
bpm: 120
root: A2
scale: #minor

kick = Drum(#kick, punch: 0.5, gain: 0.6)
bass = PolySynth(waveform: #saw, cutoff: 380hz, gain: 0.5)
lead = PolySynth(waveform: #supersaw, unison: 0.6, cutoff: 2.2khz, gain: 0.45).width(1.2)
master = MasterBus(preset: #transparent)

#main 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    bass [A1 _ C2 _  D2 _ E2 _]
    lead [A3 C4 E4 G4  E4 D4 C4 A3]
}

song { #main }
";
    std::fs::write(&song_path, song_src).expect("write track.tona");
    let graph = compile(song_src).graph.expect("compile track");
    let mut rt = AudioRuntime::new(SR_48K as f32);
    rt.load_graph(graph, false);
    let (clean_l, clean_r) = rt.render_offline(8.0);

    let clean_wav = dir.path().join("clean.wav");
    write_stereo_wav(&clean_wav, &clean_l, &clean_r, SR_48K, BitDepth::Pcm16);

    let pad = (0.75 * (SR_48K as f64)).round() as usize;
    let mut ref_l = vec![0.0_f32; pad];
    let mut ref_r = vec![0.0_f32; pad];
    ref_l.extend_from_slice(&clean_l);
    ref_r.extend_from_slice(&clean_r);
    let ref_wav = dir.path().join("ref_offset.wav");
    write_stereo_wav(&ref_wav, &ref_l, &ref_r, SR_48K, BitDepth::Pcm16);

    // 3. --analyze-audio --device-check --json exits 0 and writes valid FileQualityReport JSON.
    let qa_json = dir.path().join("qa.json");
    let qa_out = Command::new(bin)
        .args(["--analyze-audio"])
        .arg(&clean_wav)
        .args(["--device-check", "--target", "streaming", "--json"])
        .arg(&qa_json)
        .output()
        .expect("run --analyze-audio clean");
    assert_eq!(qa_out.status.code(), Some(0));
    let parsed_qa: FileQualityReport =
        serde_json::from_str(&std::fs::read_to_string(&qa_json).expect("read qa.json"))
            .expect("parse qa.json");
    assert!(parsed_qa.ok);
    assert!(parsed_qa.device_translation.is_some());
    assert!(parsed_qa.tonal_balance.is_some());

    // 4. --analyze-audio on clipped WAV exits 1; missing file exits 2.
    let bad_wav = dir.path().join("bad.wav");
    let bad_sig = vec![1.0_f32; SR_48K as usize];
    write_stereo_wav(&bad_wav, &bad_sig, &bad_sig, SR_48K, BitDepth::Float32);
    assert_eq!(
        Command::new(bin)
            .arg("--analyze-audio")
            .arg(&bad_wav)
            .status()
            .expect("bad")
            .code(),
        Some(1)
    );
    assert_eq!(
        Command::new(bin)
            .arg("--analyze-audio")
            .arg(dir.path().join("nope.wav"))
            .status()
            .expect("no")
            .code(),
        Some(2)
    );

    // 5. --simulate-device laptop -o sim.wav exits 0 and produces a decodable WAV.
    let sim_wav = dir.path().join("sim_laptop.wav");
    let sim_args = ["--simulate-device", "laptop", "-o"];
    let sim_st = Command::new(bin)
        .arg("--analyze-audio")
        .arg(&clean_wav)
        .args(sim_args)
        .arg(&sim_wav)
        .status()
        .expect("sim");
    assert_eq!(sim_st.code(), Some(0));
    assert_eq!(
        decode_audio_file(&sim_wav)
            .expect("decode sim")
            .frame_count(),
        clean_l.len()
    );

    // 6. --reference ref_offset.wav track.tona --auto-align --json cmp.json roundtrips end-to-end.
    let cmp_json = dir.path().join("cmp.json");
    let cmp_out = Command::new(bin)
        .arg("--reference")
        .arg(&ref_wav)
        .arg(&song_path)
        .args(["--auto-align", "--json"])
        .arg(&cmp_json)
        .output()
        .expect("run --reference");
    assert_eq!(cmp_out.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&cmp_out.stdout).contains("# Reference Audio Comparison Report")
    );
    let parsed_cmp: ReferenceComparisonReport =
        serde_json::from_str(&std::fs::read_to_string(&cmp_json).expect("read cmp.json"))
            .expect("parse cmp.json");
    assert_eq!(parsed_cmp.stem_comparison.bars_compared, 4);
    assert!(parsed_cmp.stem_comparison.overall_score_100 > 95.0);
    assert_eq!(parsed_cmp.stem_comparison.suggested_sxs_windows.len(), 1);

    // 7. --tokens & `<INPUT.tona> -d 2.0 -s 44100` both succeed and honor -d / -s flags.
    let tok_out = Command::new(bin)
        .arg("--tokens")
        .arg(&song_path)
        .output()
        .expect("tokens");
    assert_eq!(tok_out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&tok_out.stdout).contains("Non-trivia tokens"));
    let stem_out = Command::new(bin)
        .arg(&song_path)
        .args(["-d", "2.0", "-s", "44100"])
        .output()
        .expect("stems");
    assert_eq!(stem_out.status.code(), Some(0));
    let stem_s = String::from_utf8_lossy(&stem_out.stdout);
    assert!(
        stem_s.contains("2.0s") && stem_s.contains("44100 Hz"),
        "{stem_s}"
    );
}
