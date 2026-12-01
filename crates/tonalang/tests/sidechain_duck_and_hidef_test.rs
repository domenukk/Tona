//! Gate R regression tests for `.duck(...)` sidechain range/ballistics, `PolySynth` 2× nonlinear
//! filter oversampling activation at moderate drive, and 24-bit lossless FLAC / WAV Hi-Def export.

use audio_engine::io::{
    BitDepth, Cursor, DitherType, ExportFormat, ExportOptions, FlacWriter, WavReader,
};
use tonalang::{compile, runtime::AudioRuntime};

const SAMPLE_RATE_HZ: f32 = 48_000.0;
const RENDER_DURATION_SECS: f32 = 2.0;
const CARRIER_FREQ_HZ: f64 = 440.0;
const RMS_WINDOW_SAMPLES: usize = 480; // 10 ms @ 48 kHz
const MIN_EXPECTED_DUCK_DB: f64 = 2.8;
const MAX_EXPECTED_DUCK_DB: f64 = 9.0;
const MAX_ALLOWED_IMD_SPLATTER_DBC: f64 = -52.0;
const SINE_TEST_F0_HZ: f64 = 4_978.031_7; // D#8 (MIDI 111)
const FOLDED_9TH_ALIAS_HZ: f64 = 3_197.714_7; // |48_000 - 9 * 4_978.0317| Hz (below f0, zero true harmonics!)
const MAX_ALLOWED_LADDER24_SUB_F0_ALIAS_DBC: f64 = -72.0;
const FLAC_STREAMINFO_OFFSET: usize = 8;
const EXPECTED_HIDEF_BITS_PER_SAMPLE: u8 = 24;
const MAX_PCM24_QUANTIZATION_ERR: f32 = 2.0e-6;

/// Computes single-bin DFT power at `freq_hz` with a Hann window over `slice`.
fn hann_dft_bin_power(slice: &[f32], sample_rate: f64, freq_hz: f64) -> f64 {
    let n = slice.len();
    if n < 2 {
        return 0.0;
    }
    let denom = (n - 1) as f64;
    let mut re = 0.0_f64;
    let mut im = 0.0_f64;
    for (i, &s) in slice.iter().enumerate() {
        let w = 0.5 * (1.0 - (core::f64::consts::TAU * (i as f64) / denom).cos());
        let phase = core::f64::consts::TAU * freq_hz * (i as f64) / sample_rate;
        let x = f64::from(s) * w;
        re += x * phase.cos();
        im -= x * phase.sin();
    }
    (re * re + im * im) / ((n as f64) * (n as f64))
}

#[test]
fn test_duck_caps_hot_kick_gain_reduction_and_suppresses_imd_splatter() {
    // Hot +14 dBFS kick sidechain trigger (via `.amp(gain: 8db)` + `+4 dB` EQ) ducking a pure
    // 440 Hz sine carrier at `amount: 0.58, release: 64ms`. Without smooth `range` capping,
    // 2.5 ms lookahead, soft knee, and hybrid RMS/peak detection, overshoot drives gain reduction
    // > 18 dB and 110 Hz zero-crossing chatter splatters > -45 dBc IMD above 600 Hz.
    let script = r#"
bpm: 120
mastering: #raw

kick = Drum(#kick, pitch: 0.36, punch: 1, decay: 205ms, tone: 0.6, gain: 6db)
    .hpf(34hz)
    .eq(low: 2.8db, low_freq: 64hz, peak1_freq: 120hz, peak1_gain: 4db, peak1_q: 0.8, mid: -3db, mid_freq: 320hz, high: 3.4db, high_freq: 2.6khz)
    .amp(gain: 6db)
mute_kick = Amplifier(gain: 0)
kick -> mute_kick -> out

lead = Sine(gain: -12db, attack: 5ms, decay: 4s, sustain: 1.0, release: 50ms)
lead -> out

kick.duck(lead, amount: 0.58, release: 64ms)

#main 4bars {
    lead [A4:4bars]
    kick [_ _ _ _  X@1 _ _ _  _ _ _ _  X@1 _ _ _]
}
"#;

    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Unexpected compile errors: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");
    let mut runtime = AudioRuntime::new(SAMPLE_RATE_HZ);
    runtime.load_graph(graph, false);
    let (left, _right) = runtime.render_offline(RENDER_DURATION_SECS);

    let sr = SAMPLE_RATE_HZ as usize;
    let steady_slice = &left[(sr * 15 / 100)..(sr * 45 / 100)];
    let steady_rms = (steady_slice
        .iter()
        .map(|&x| f64::from(x) * f64::from(x))
        .sum::<f64>()
        / (steady_slice.len() as f64))
        .sqrt();
    assert!(
        steady_rms > 0.02,
        "Expected steady 440 Hz sine before kick hit, got rms={steady_rms}"
    );

    let duck_region = &left[(sr * 50 / 100)..(sr * 90 / 100)];
    let mut min_rms = steady_rms;
    for win in duck_region.windows(RMS_WINDOW_SAMPLES).step_by(48) {
        let rms = (win
            .iter()
            .map(|&x| f64::from(x) * f64::from(x))
            .sum::<f64>()
            / (win.len() as f64))
            .sqrt();
        if rms < min_rms {
            min_rms = rms;
        }
    }
    let max_duck_db = 20.0 * (steady_rms / min_rms.max(1.0e-9)).log10();
    let imd_slice = &left[(sr * 48 / 100)..(sr * 88 / 100)];
    let carrier_power = hann_dft_bin_power(imd_slice, f64::from(SAMPLE_RATE_HZ), CARRIER_FREQ_HZ);
    let mut splatter_power = 0.0_f64;
    let bin_hz = f64::from(SAMPLE_RATE_HZ) / (imd_slice.len() as f64);
    let step_hz = bin_hz * 2.0;
    let num_steps = ((6_000.0 - 600.0) / step_hz) as usize;
    for step_idx in 0..=num_steps {
        let freq = 600.0 + (step_idx as f64) * step_hz;
        splatter_power += hann_dft_bin_power(imd_slice, f64::from(SAMPLE_RATE_HZ), freq);
    }
    let splatter_dbc = 10.0 * ((splatter_power * 2.0) / carrier_power.max(1.0e-18)).log10();
    println!(
        "sidechain_probe: max_duck_db={max_duck_db:.2} dB, splatter_dbc={splatter_dbc:.2} dBc"
    );
    assert!(
        (MIN_EXPECTED_DUCK_DB..=MAX_EXPECTED_DUCK_DB).contains(&max_duck_db),
        "Expected `amount: 0.58` ducking depth within [{MIN_EXPECTED_DUCK_DB}, {MAX_EXPECTED_DUCK_DB}] dB even on a +14 dBFS kick, got {max_duck_db:.2} dB"
    );
    assert!(
        splatter_dbc < MAX_ALLOWED_IMD_SPLATTER_DBC,
        "Expected sidechain ducking >600 Hz IMD splatter < {MAX_ALLOWED_IMD_SPLATTER_DBC:.1} dBc, got {splatter_dbc:.2} dBc"
    );
}

#[test]
fn test_polysynth_ladder24_moderate_drive_suppresses_inharmonic_aliasing() {
    // Pure band-limited Sine at D#8 (4,978.03 Hz) has ZERO oscillator harmonics above f0, so any
    // energy below f0 (specifically `|48000 - 9*f0| = 3,197.7 Hz`) comes strictly from nonlinear
    // `#ladder24` + voice waveshaper aliasing. `drive: 0.52, res: 0.55` puts the effective drive
    // above `LADDER_OVERSAMPLE_DRIVE_MIN`, so the voice steps at 2x.
    let script = r#"
bpm: 120
mastering: #raw

lead = PolySynth(voices: 2, waveform: #sine, filter_type: #ladder24, cutoff: 9khz, res: 0.55, drive: 0.52, unison: 0, detune: 0, spread: 0, lfo_depth: 0, vibrato_depth: 0, attack: 5ms, decay: 2s, sustain: 1.0, release: 50ms, keyboard_pan: 0, gain: 0db)
lead -> out

#main 2bars {
    lead [D#8:2bars]
}
"#;
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Unexpected compile errors: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");
    let mut runtime = AudioRuntime::new(SAMPLE_RATE_HZ);
    runtime.load_graph(graph, false);
    let (left, _right) = runtime.render_offline(1.2);
    let slice = &left[12_000..44_768];
    let f0_power = hann_dft_bin_power(slice, f64::from(SAMPLE_RATE_HZ), SINE_TEST_F0_HZ);
    assert!(
        f0_power > 1.0e-5,
        "Expected strong D#8 fundamental, got {f0_power}"
    );
    let alias_9th_power = hann_dft_bin_power(slice, f64::from(SAMPLE_RATE_HZ), FOLDED_9TH_ALIAS_HZ);
    let alias_dbc = 10.0 * (alias_9th_power.max(1.0e-24) / f0_power).log10();
    println!("ladder24_moderate_drive_alias_dbc={alias_dbc:.2} dBc");
    assert!(
        alias_dbc < MAX_ALLOWED_LADDER24_SUB_F0_ALIAS_DBC,
        "Expected moderate-drive #ladder24 folded 9th-harmonic alias at 3.20 kHz < {MAX_ALLOWED_LADDER24_SUB_F0_ALIAS_DBC:.1} dBc via 2x oversampling, got {alias_dbc:.2} dBc"
    );
}

#[test]
fn test_offline_export_flac_honors_24bit_pcm_depth() {
    let frames = 8_192_usize;
    let mut input = Vec::with_capacity(frames * 2);
    let amp = 0.000_25_f32;
    for i in 0..frames {
        let s = amp * (core::f32::consts::TAU * 440.0 * (i as f32) / SAMPLE_RATE_HZ).sin();
        input.push(s);
        input.push(-s);
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let flac_path = dir.path().join("probe_24bit.flac");
    let mut sink = tonalang::render_output::EncodedAudioSink::create_with_bit_depth(
        &flac_path,
        SAMPLE_RATE_HZ as u32,
        BitDepth::Pcm24,
    )
    .expect("create 24-bit flac sink");
    let left: Vec<f32> = input.iter().step_by(2).copied().collect();
    let right: Vec<f32> = input.iter().skip(1).step_by(2).copied().collect();
    sink.write_stereo(&left, &right).expect("write stereo");
    sink.finalize().expect("finalize");
    let sink_flac_bytes = std::fs::read(&flac_path).expect("read sink flac");
    let sink_bps = (((sink_flac_bytes[FLAC_STREAMINFO_OFFSET + 12] & 0x01) << 4)
        | (sink_flac_bytes[FLAC_STREAMINFO_OFFSET + 13] >> 4))
        + 1;
    assert_eq!(sink_bps, EXPECTED_HIDEF_BITS_PER_SAMPLE);

    let mut ctx = audio_engine::offline_renderer::OfflineRenderContext::new(48_000.0, 2);
    let rendered_flac_path = dir.path().join("offline_24bit.flac");
    ctx.render_to_file(
        rendered_flac_path.to_str().expect("utf8"),
        0.1,
        ExportOptions {
            format: ExportFormat::Flac,
            bit_depth: BitDepth::Pcm24,
            dither_type: DitherType::None,
            sample_rate: Some(48_000),
            ..ExportOptions::default()
        },
    )
    .expect("offline render 24-bit flac");
    let flac_bytes = std::fs::read(&rendered_flac_path).expect("read rendered flac");
    assert_eq!(&flac_bytes[0..4], b"fLaC");
    let b20 = flac_bytes[FLAC_STREAMINFO_OFFSET + 12];
    let b21 = flac_bytes[FLAC_STREAMINFO_OFFSET + 13];
    let bits_per_sample = (((b20 & 0x01) << 4) | (b21 >> 4)) + 1;
    assert_eq!(
        bits_per_sample, EXPECTED_HIDEF_BITS_PER_SAMPLE,
        "Expected ExportOptions(BitDepth::Pcm24) FLAC STREAMINFO bits_per_sample == 24, got {bits_per_sample}"
    );

    // Encode a low-level -72 dBFS stereo sine in 24-bit lossless FLAC (short 4800-frame buffer < 64 KB
    // also exercises `WavReader::from_bytes` `fLaC` magic-byte hint!) and verify 24-bit precision (< 2e-6 err).
    let short_input = &input[..(4_800 * 2)];
    let mut flac_check = FlacWriter::new_with_bit_depth(
        Cursor::new(Vec::new()),
        48_000,
        2,
        DitherType::None,
        BitDepth::Pcm24,
    )
    .expect("init 24-bit flac");
    flac_check
        .write_samples(short_input)
        .expect("write samples");
    flac_check.finalize().expect("finalize");
    let encoded_vec = flac_check.into_inner().expect("inner cursor").into_inner();
    let decoded = WavReader::from_bytes(&encoded_vec).expect("decode 24-bit flac");
    assert_eq!(decoded.sample_rate, 48_000);
    assert_eq!(decoded.read_samples().len(), short_input.len());
    let max_err = short_input
        .iter()
        .zip(decoded.read_samples())
        .fold(0.0_f32, |acc, (&a, b)| acc.max((a - b).abs()));
    assert!(
        max_err < MAX_PCM24_QUANTIZATION_ERR,
        "Decoded 24-bit FLAC round-trip error too large: {max_err} (expected < {MAX_PCM24_QUANTIZATION_ERR})"
    );
}
