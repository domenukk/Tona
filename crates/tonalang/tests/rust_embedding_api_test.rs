//! Integration tests for `tonalang::prelude::*`, `render_script`, pure-Rust WAV16/FLAC16
//! encoders, and `AudioRuntime` real-time embedding helpers.
//!
//! Designed to run under both default features and pure permissive mode
//! (`--no-default-features --features std,all_modules`).

use audio_engine::io::WavReader;
use tonalang::prelude::*;

const SAMPLE_RATE_48K: f32 = 48_000.0;
const SAMPLE_RATE_48K_U32: u32 = 48_000;
const WAV_HEADER_BYTES: usize = 44;
const STEREO_CHANNELS: u16 = 2;
const PCM16_BYTES_PER_SAMPLE: usize = 2;
const SENTINEL_SAMPLE: f32 = 42.25;

const TWO_BAR_SONG: &str = r#"
bpm: 120
root: C3
scale: #minor

lead = PolySynth(waveform: #saw, cutoff: 1.8khz, res: 0.30, decay: 260ms, sustain: 0.55)
kick = Drum(#kick, punch: 0.85)

#phrase 2bars {
    kick [X _ _ _  X _ _ _]
    lead [C4 Eb4 G4 Bb4  G4 Eb4 C4 G3]
}

song {
    #phrase
}
"#;

const HOT_RELOAD_SONG: &str = r#"
bpm: 132
root: D3
scale: #dorian

lead = PolySynth(waveform: #triangle, cutoff: 2.4khz, res: 0.25)
bass = PolySynth(voices: 1, waveform: #saw, cutoff: 320hz)

#phrase 2bars {
    bass [D2 D2 F2 G2  A2 G2 F2 D2]
    lead [D4 F4 A4 C5  D5 C5 A4 F4]
}

song {
    #phrase
}
"#;

#[test]
fn prelude_exports_and_explicit_vs_auto_duration_render() {
    // Verify prelude compiler & formatter helpers are directly callable.
    let formatted = format_script(TWO_BAR_SONG);
    assert_eq!(formatted, format_script(&formatted));
    let ast = parse_script(&formatted).expect("parse formatted script");
    assert_ne!(ast.body.len(), 0);
    let compiled: CompileResult = compile(&formatted);
    assert_eq!(compiled.diagnostics.len(), 0);
    assert_eq!(DiagnosticCode::RemovedSpelling.as_str(), "RemovedSpelling");

    // Also verify crate-root re-exports.
    let explicit: tonalang::RenderedAudio =
        tonalang::render_script(&formatted, SAMPLE_RATE_48K, Some(0.5))
            .expect("explicit 0.5s render must succeed");
    assert_eq!(explicit.sample_rate, SAMPLE_RATE_48K_U32);
    assert_eq!(explicit.channels, STEREO_CHANNELS);
    assert_eq!(explicit.bpm, 120.0);
    assert_eq!(explicit.frames(), 24_000);
    assert_eq!(explicit.samples.len(), 48_000);
    assert!((explicit.duration_secs - 0.5).abs() < 1.0e-6);
    assert_eq!(explicit.warnings, [] as [Diagnostic; 0]);
    assert!(explicit.samples.iter().all(|s| s.is_finite()));
    assert!(
        explicit.peak_amplitude() > 1.0e-2 && explicit.rms_amplitude() > 1.0e-3,
        "expected audible output (peak={}, rms={})",
        explicit.peak_amplitude(),
        explicit.rms_amplitude()
    );
    assert!(explicit.peak_amplitude() >= explicit.rms_amplitude());

    // `None` duration computes the natural 2-bar (8-beat) song length at 120 BPM = 4.0 seconds.
    let natural =
        render_script(&formatted, SAMPLE_RATE_48K, None).expect("auto-duration render must work");
    assert_eq!(natural.bpm, 120.0);
    assert!(
        (natural.duration_secs - 4.0).abs() < 1.0e-4,
        "2 bars at 120 BPM must auto-render 4.0s, got {}s",
        natural.duration_secs
    );
    assert_eq!(natural.frames(), 192_000);
    assert_eq!(natural.samples.len(), 384_000);
    assert!(natural.peak_amplitude() > 1.0e-2);
}

#[test]
fn wav16_and_flac16_encoding_are_valid_and_decodable_without_native_codecs() {
    let audio =
        render_script(TWO_BAR_SONG, SAMPLE_RATE_48K, Some(0.4)).expect("render 0.4s stereo clip");
    let expected_data_bytes = audio.samples.len() * PCM16_BYTES_PER_SAMPLE;
    let expected_wav_bytes = WAV_HEADER_BYTES + expected_data_bytes;

    let wav = audio.to_wav16_bytes().expect("encode PCM16 WAV");
    assert_eq!(wav.len(), expected_wav_bytes);
    assert_eq!(&wav[0..4], b"RIFF");
    let riff_size = u32::from_le_bytes([wav[4], wav[5], wav[6], wav[7]]);
    assert_eq!(riff_size as usize, expected_wav_bytes - 8);
    assert_eq!(&wav[8..12], b"WAVE");
    assert_eq!(&wav[12..16], b"fmt ");
    assert_eq!(u32::from_le_bytes([wav[16], wav[17], wav[18], wav[19]]), 16);
    assert_eq!(u16::from_le_bytes([wav[20], wav[21]]), 1); // PCM format
    assert_eq!(u16::from_le_bytes([wav[22], wav[23]]), STEREO_CHANNELS);
    assert_eq!(
        u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]),
        SAMPLE_RATE_48K_U32
    );
    assert_eq!(u16::from_le_bytes([wav[34], wav[35]]), 16); // 16 bits per sample
    assert_eq!(&wav[36..40], b"data");
    assert_eq!(
        u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]) as usize,
        expected_data_bytes
    );

    // Round-trip decode WAV and verify sample count + audible finite audio.
    let decoded_wav = WavReader::from_bytes(&wav).expect("parse encoded WAV16");
    assert_eq!(decoded_wav.sample_rate, SAMPLE_RATE_48K_U32);
    assert_eq!(decoded_wav.channels, STEREO_CHANNELS);
    let wav_samples = decoded_wav.read_samples();
    assert_eq!(wav_samples.len(), audio.samples.len());
    assert!(wav_samples.iter().all(|s| s.is_finite()));
    assert!(wav_samples.iter().any(|s| s.abs() > 1.0e-2));

    // Convenience one-liner matches `.to_wav16_bytes()` container layout.
    let one_liner_wav =
        render_script_wav16(TWO_BAR_SONG, SAMPLE_RATE_48K, Some(0.4)).expect("render_script_wav16");
    assert_eq!(one_liner_wav.len(), wav.len());
    assert_eq!(&one_liner_wav[..WAV_HEADER_BYTES], &wav[..WAV_HEADER_BYTES]);

    // FLAC16 encoding produces valid `fLaC` magic, STREAMINFO metadata, and decodable audio frames.
    let flac = audio.to_flac16_bytes().expect("encode lossless FLAC16");
    assert!(
        flac.len() > 64,
        "FLAC stream must contain header + audio frames"
    );
    assert_eq!(&flac[0..4], b"fLaC");
    // STREAMINFO block type (lower 7 bits of byte 4 == 0) and 34-byte length.
    assert_eq!(flac[4] & 0x7F, 0);
    assert_eq!(&flac[5..8], &[0, 0, 34]);
    // Bits-per-sample stored as (bps - 1) across byte 20 bit 0 and byte 21 top 4 bits.
    let flac_bps = (((flac[20] & 0x01) << 4) | (flac[21] >> 4)) + 1;
    assert_eq!(flac_bps, 16);

    let decoded_flac = WavReader::from_bytes(&flac).expect("decode encoded FLAC16");
    assert_eq!(decoded_flac.sample_rate, SAMPLE_RATE_48K_U32);
    assert_eq!(decoded_flac.channels, STEREO_CHANNELS);
    let flac_samples = decoded_flac.read_samples();
    assert_eq!(flac_samples.len(), audio.samples.len());
    assert!(flac_samples.iter().all(|s| s.is_finite()));
    assert!(flac_samples.iter().any(|s| s.abs() > 1.0e-2));

    let one_liner_flac = render_script_flac16(TWO_BAR_SONG, SAMPLE_RATE_48K, Some(0.4))
        .expect("render_script_flac16");
    assert_eq!(&one_liner_flac[0..4], b"fLaC");
    assert!(one_liner_flac.len() > 64);

    // Malformed RenderedAudio metadata returns `ScriptError::Encode` instead of panicking.
    let mut bad_audio = audio;
    bad_audio.samples.push(0.0); // odd sample count for 2 channels
    assert!(matches!(
        bad_audio.to_wav16_bytes(),
        Err(ScriptError::Encode { .. })
    ));
    assert!(matches!(
        bad_audio.to_flac16_bytes(),
        Err(ScriptError::Encode { .. })
    ));
}

#[test]
fn script_error_reports_compile_line_col_and_invalid_config() {
    // Deliberate diagnostic error: `solo` inside compositional `mix {}` block on line 4.
    let broken_script = concat!(
        "bpm: 120\n",
        "lead = PolySynth(waveform: #saw)\n",
        "mix {\n",
        "    lead 0db solo\n",
        "}\n",
    );
    let compile_err = render_script(broken_script, SAMPLE_RATE_48K, Some(0.25))
        .expect_err("invalid script must fail with ScriptError::Compile");
    let dyn_err: &dyn core::error::Error = &compile_err;
    let rendered_msg = dyn_err.to_string();

    let diagnostics: &[Diagnostic] = compile_err.diagnostics();
    assert_ne!(diagnostics.len(), 0, "expected non-empty diagnostics");
    let first = &diagnostics[0];
    assert!(first.line >= 1 && first.column >= 1);
    let expected_loc = format!("{}:{}:", first.line, first.column);
    assert!(
        rendered_msg.contains(&expected_loc),
        "expected '{expected_loc}' in formatted error '{rendered_msg}'"
    );

    // Also reject raw lexical syntax errors with line:col formatting.
    let lex_err = render_script(
        r#"bpm: 120
lead = "unterminated"#,
        SAMPLE_RATE_48K,
        Some(0.2),
    )
    .expect_err("unterminated string must fail");
    assert!(matches!(lex_err, ScriptError::Compile { .. }));
    assert!(lex_err.to_string().contains(':'));

    // Reject invalid sample rates (NaN, infinity, 0.0, negative, too low, too high).
    for bad_sr in [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        0.0_f32,
        -1.0_f32,
        100.0_f32,
        500_000.0_f32,
    ] {
        let err = render_script(TWO_BAR_SONG, bad_sr, Some(0.2))
            .expect_err("invalid sample rate must return InvalidConfig");
        assert!(
            matches!(err, ScriptError::InvalidConfig { .. }),
            "expected InvalidConfig for sample_rate={bad_sr}, got {err:?}"
        );
        assert_eq!(err.diagnostics(), []);

        let rt_err = AudioRuntime::from_script(TWO_BAR_SONG, bad_sr)
            .expect_err("from_script must reject invalid sample rate");
        assert!(matches!(rt_err, ScriptError::InvalidConfig { .. }));
    }

    // Reject invalid durations (NaN, infinity, 0.0, negative, sub-sample 1e-9).
    for bad_dur in [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        0.0_f64,
        -1.0_f64,
        1.0e-9_f64,
    ] {
        let err = render_script(TWO_BAR_SONG, SAMPLE_RATE_48K, Some(bad_dur))
            .expect_err("invalid duration must return InvalidConfig");
        assert!(
            matches!(err, ScriptError::InvalidConfig { .. }),
            "expected InvalidConfig for duration={bad_dur}, got {err:?}"
        );
    }
}

#[test]
fn audio_runtime_from_script_callbacks_and_resilient_hot_reload() {
    let mut rt_planar =
        AudioRuntime::from_script(TWO_BAR_SONG, SAMPLE_RATE_48K).expect("from_script planar");
    let mut rt_interleaved =
        AudioRuntime::from_script(TWO_BAR_SONG, SAMPLE_RATE_48K).expect("from_script interleaved");
    assert!(rt_planar.is_running);
    assert_eq!(rt_planar.bpm, 120.0);

    // Odd-length interleaved buffer renders N frames, matches planar output, and zeros trailing f32.
    let mut left = [SENTINEL_SAMPLE; 300];
    let mut right = [SENTINEL_SAMPLE; 256];
    let mut interleaved = [SENTINEL_SAMPLE; 513]; // 256 stereo frames + 1 odd sample

    let planar_frames = rt_planar.render_planar_into(&mut left, &mut right);
    let inter_frames = rt_interleaved.render_interleaved_into(&mut interleaved);
    assert_eq!(planar_frames, 256);
    assert_eq!(inter_frames, 256);
    assert_eq!(interleaved[512], 0.0);

    let mut max_abs = 0.0_f32;
    for i in 0..256 {
        assert_eq!(interleaved[i * 2].to_bits(), left[i].to_bits());
        assert_eq!(interleaved[i * 2 + 1].to_bits(), right[i].to_bits());
        max_abs = max_abs.max(left[i].abs()).max(right[i].abs());
    }

    // Advance several callbacks to build sustained amplitude.
    let mut callback = [0.0_f32; 1_024]; // 512 stereo frames
    for _ in 0..8 {
        assert_eq!(rt_interleaved.render_interleaved_into(&mut callback), 512);
        for &s in &callback {
            assert!(s.is_finite());
            max_abs = max_abs.max(s.abs());
        }
    }
    assert!(
        max_abs > 1.0e-2,
        "expected audible real-time callback audio"
    );

    // Failed hot-reload returns `Err(ScriptError::Compile)` while keeping playback uninterrupted!
    let beat_before_err = rt_interleaved.current_beat();
    let reload_err = rt_interleaved
        .hot_reload_script(
            r#"bpm: 120
mix { lead 0db solo }
"#,
        )
        .expect_err("invalid hot-reload script must fail");
    assert!(matches!(reload_err, ScriptError::Compile { .. }));
    assert!(rt_interleaved.is_running);
    assert_eq!(rt_interleaved.bpm, 120.0);
    assert_eq!(rt_interleaved.current_beat(), beat_before_err);

    let mut post_err_peak = 0.0_f32;
    for _ in 0..8 {
        assert_eq!(rt_interleaved.render_interleaved_into(&mut callback), 512);
        for &s in &callback {
            assert!(s.is_finite());
            post_err_peak = post_err_peak.max(s.abs());
        }
    }
    assert!(
        post_err_peak > 1.0e-3,
        "playback must continue uninterrupted after failed hot_reload_script (peak={post_err_peak})"
    );

    // Valid hot-reload updates tempo and transitions cleanly at the next bar boundary.
    let warnings = rt_interleaved
        .hot_reload_script(HOT_RELOAD_SONG)
        .expect("valid hot_reload_script must succeed");
    assert_eq!(warnings, [] as [Diagnostic; 0]);
    assert_eq!(rt_interleaved.bpm, 132.0);

    let mut post_reload_peak = 0.0_f32;
    for _ in 0..16 {
        assert_eq!(rt_interleaved.render_interleaved_into(&mut callback), 512);
        for &s in &callback {
            assert!(s.is_finite());
            post_reload_peak = post_reload_peak.max(s.abs());
        }
    }
    assert!(
        post_reload_peak > 1.0e-2,
        "hot-reloaded composition must render audible audio (peak={post_reload_peak})"
    );

    // Pausing writes clean silence without advancing the beat cursor.
    rt_interleaved.pause();
    let paused_beat = rt_interleaved.current_beat();
    callback.fill(SENTINEL_SAMPLE);
    assert_eq!(rt_interleaved.render_interleaved_into(&mut callback), 512);
    assert!(callback.iter().all(|&s| s == 0.0));
    assert_eq!(rt_interleaved.current_beat(), paused_beat);
}

#[test]
fn bpm_bounds_entry_beat_and_flac_96khz_ceiling_are_enforced() {
    // Extreme high and low BPM values clamp cleanly into 20.0..=999.0.
    let extreme_hi_src = r#"bpm: 50000
lead = PolySynth(waveform: #saw)
#a 1bar { lead [C4 E4 G4 C5] }
song { #a }
"#;
    let hi_audio = render_script(extreme_hi_src, SAMPLE_RATE_48K, None)
        .expect("extreme high BPM must clamp to 999.0 and render natural duration");
    assert_eq!(hi_audio.bpm, 999.0);
    assert!(hi_audio.duration_secs.is_finite() && hi_audio.duration_secs > 0.2);
    assert!(hi_audio.samples.iter().all(|s| s.is_finite()));

    let extreme_lo_src = r#"bpm: 2
lead = PolySynth(waveform: #saw)
#a 1bar { lead [C4] }
song { #a }
"#;
    let lo_audio = render_script(extreme_lo_src, SAMPLE_RATE_48K, Some(0.1))
        .expect("extreme low BPM must clamp to 20.0");
    assert_eq!(lo_audio.bpm, 20.0);

    // Non-zero song entry offset still computes finite positive duration.
    let offset_src = r#"bpm: 120
lead = PolySynth(waveform: #saw)
#intro 1bar { lead [C4] }
#main 1bar { lead [G4] }
song {
    #intro
    #main
}
"#;
    let offset_audio = render_script(offset_src, SAMPLE_RATE_48K, None).expect("render 2-bar song");
    assert!((offset_audio.duration_secs - 4.0).abs() < 1.0e-4);

    // FLAC succeeds at 96_000 Hz and rejects > 96_000 Hz cleanly without panicking.
    let flac_96k = render_script_flac16(TWO_BAR_SONG, 96_000.0, Some(0.1))
        .expect("96 kHz FLAC16 must succeed");
    assert_eq!(&flac_96k[..4], b"fLaC");
    let dec_96k = WavReader::from_bytes(&flac_96k).expect("decode 96 kHz FLAC16");
    assert_eq!(dec_96k.sample_rate, 96_000);
    assert_eq!(dec_96k.read_samples().len(), 9_600 * 2);

    for too_high_sr in [96_001.0_f32, 192_000.0_f32] {
        let flac_err = render_script_flac16(TWO_BAR_SONG, too_high_sr, Some(0.05))
            .expect_err("render_script_flac16 must reject sample_rate > 96_000 Hz");
        assert!(matches!(flac_err, ScriptError::InvalidConfig { .. }));

        let pcm_high = render_script(TWO_BAR_SONG, too_high_sr, Some(0.05))
            .expect("PCM/WAV render still supports up to 192 kHz");
        assert!(pcm_high.to_wav16_bytes().is_ok());
        assert!(matches!(
            pcm_high.to_flac16_bytes(),
            Err(ScriptError::Encode { .. })
        ));
    }
}
