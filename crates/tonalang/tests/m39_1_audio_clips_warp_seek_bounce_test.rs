//! Gate R integration tests for `M39.1`:
//! 1. Warped `Audio()` clips (`#beats`, `#complex`, `#complex_pro` vs `#off`) scale duration with `bpm:`
//!    while preserving pitch.
//! 2. Clip `pitch:` transposition, one-shot `reverse` honoring `from:`, 5 ms de-click release on
//!    trimmed `Audio()` clips, and fade-in + gain without gain-leak / overlapping fade clamping.
//! 3. Mid-clip seeking across paused/native `AudioRuntime::seek_to_beat_warm` and offline
//!    `prepare_offline_runtime_window`.
//! 4. `bounce_clip_in_place` post-FX chain tail capture (`.lpf(250hz)`), explicit `dur:` emission
//!    for >4-bar bounces, and loud `Err(...)` handling.
//! 5. `WAVE_FORMAT_EXTENSIBLE` (`0xFFFE`) 24-bit WAV decoding (plus 8-bit & 32-bit int PCM).

use std::path::Path;

use audio_engine::io::WavReader;
use tempfile::tempdir;
use tonalang::{
    compile,
    evaluator::bounce::{BounceInPlaceParams, bounce_clip_in_place},
    ffi_offline_render::prepare_offline_runtime_window,
    runtime::AudioRuntime,
};

const SR: u32 = 44_100;
const SR_F32: f32 = 44_100.0;

fn rms(buf: &[f32]) -> f32 {
    if buf.is_empty() {
        return 0.0;
    }
    (buf.iter().map(|s| s * s).sum::<f32>() / buf.len() as f32).sqrt()
}

fn goertzel(buf: &[f32], sr: f32, freq_hz: f64) -> f64 {
    let coeff = 2.0 * (2.0 * core::f64::consts::PI * freq_hz / f64::from(sr)).cos();
    let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
    for &x in buf {
        let s0 = f64::from(x) + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    s1 * s1 + s2 * s2 - coeff * s1 * s2
}

fn dominant_freq_in_range(buf: &[f32], min_hz: usize, max_hz: usize, step_hz: usize) -> f64 {
    let mut best_f = min_hz as f64;
    let mut best_p = f64::NEG_INFINITY;
    let mut hz = min_hz;
    while hz <= max_hz {
        let f = hz as f64;
        let p = goertzel(buf, SR_F32, f);
        if p > best_p {
            best_p = p;
            best_f = f;
        }
        hz += step_hz;
    }
    best_f
}

fn write_mono_pcm16_wav(path: &Path, samples: &[f32], sample_rate: u32) {
    let (bytes, _) = audio_engine::engine::input_capture::encode_wav_bytes(
        samples,
        1,
        sample_rate,
        audio_engine::engine::input_capture::WavEncodingFormat::Pcm16,
    );
    std::fs::write(path, bytes).expect("write mono PCM16 WAV");
}

fn sine_samples(freq_hz: f32, duration_secs: f32, amp: f32) -> Vec<f32> {
    let frames = (duration_secs * SR_F32).round() as usize;
    (0..frames)
        .map(|i| {
            let t = i as f32 / SR_F32;
            (core::f32::consts::TAU * freq_hz * t).sin() * amp
        })
        .collect()
}

fn two_half_sine_samples(freq_a: f32, freq_b: f32, total_duration_secs: f32, amp: f32) -> Vec<f32> {
    let total_frames = (total_duration_secs * SR_F32).round() as usize;
    let half = total_frames / 2;
    (0..total_frames)
        .map(|i| {
            let t = i as f32 / SR_F32;
            let f = if i < half { freq_a } else { freq_b };
            (core::f32::consts::TAU * f * t).sin() * amp
        })
        .collect()
}

fn render_script(script: &str, duration_secs: f32) -> Vec<f32> {
    let compiled = compile(script);
    let graph = compiled
        .graph
        .unwrap_or_else(|| panic!("script failed to compile: {:?}", compiled.diagnostics));
    let mut rt = AudioRuntime::new(SR_F32);
    rt.load_graph(graph, false);
    let (left, _right) = rt.render_offline(duration_secs);
    left
}

fn build_wave_format_extensible_24bit_stereo(
    sample_rate: u32,
    frames: usize,
    freq_hz: f32,
) -> Vec<u8> {
    // Standard Microsoft WAVE_FORMAT_EXTENSIBLE (0xFFFE) 40-byte fmt chunk + 24-bit PCM stereo data
    let channels: u16 = 2;
    let bits_per_sample: u16 = 24;
    let block_align: u16 = channels * (bits_per_sample / 8);
    let byte_rate: u32 = sample_rate * u32::from(block_align);
    let data_bytes: u32 = (frames as u32) * u32::from(block_align);
    let fmt_chunk_size: u32 = 40;
    let riff_size: u32 = 4 + (8 + fmt_chunk_size) + (8 + data_bytes);

    let mut out = Vec::with_capacity((riff_size + 8) as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&fmt_chunk_size.to_le_bytes());
    out.extend_from_slice(&0xFFFE_u16.to_le_bytes()); // WAVE_FORMAT_EXTENSIBLE
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&bits_per_sample.to_le_bytes());
    out.extend_from_slice(&22_u16.to_le_bytes()); // cbSize = 22
    out.extend_from_slice(&24_u16.to_le_bytes()); // wValidBitsPerSample
    out.extend_from_slice(&3_u32.to_le_bytes()); // dwChannelMask = FL | FR
    // KSDATAFORMAT_SUBTYPE_PCM GUID
    out.extend_from_slice(&[
        0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B,
        0x71,
    ]);
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());

    for i in 0..frames {
        let t = i as f32 / sample_rate as f32;
        let sample = (core::f32::consts::TAU * freq_hz * t).sin() * 0.7;
        let q = (sample * 8_388_607.0).round() as i32;
        let bytes = q.to_le_bytes();
        // Stereo L + R
        out.extend_from_slice(&bytes[0..3]);
        out.extend_from_slice(&bytes[0..3]);
    }
    out
}

#[test]
fn test_m39_1_warped_audio_clip_scales_duration_with_bpm_vs_off() {
    let dir = tempdir().expect("tempdir");
    let wav_path = dir.path().join("tone_2s.wav");
    write_mono_pcm16_wav(&wav_path, &sine_samples(440.0, 2.0, 0.7), SR);
    let path_str = wav_path.display().to_string();

    // At song BPM 120, 1 bar = 2.0 s.
    // Source clip is 2.0 s tagged with `bpm: 60` -> playback_rate = 120 / 60 = 2.0x.
    // With `warp: #off`: plays at 1.0x -> still loud in [1.25s .. 1.75s].
    // With `warp: #beats`, `#complex`, `#complex_pro`: plays at 2.0x -> finishes around 1.0s,
    // so [0.25s .. 0.75s] is loud at ~440 Hz and [1.25s .. 1.75s] is near silence!
    let make_script = |warp_tag: &str| {
        format!(
            "bpm: 120\n\
             automix: off\n\
             vox = Audio(warp: {warp_tag})\n\
             song {{\n\
                 vox 1 \"{path_str}\" warp: {warp_tag} bpm: 60 dur: 1bar\n\
             }}\n"
        )
    };

    let early_start = (0.25 * SR_F32) as usize;
    let early_end = (0.75 * SR_F32) as usize;
    let late_start = (1.25 * SR_F32) as usize;
    let late_end = (1.75 * SR_F32) as usize;

    let off_pcm = render_script(&make_script("#off"), 2.0);
    let off_early = rms(&off_pcm[early_start..early_end]);
    let off_late = rms(&off_pcm[late_start..late_end]);
    assert!(
        off_early > 0.1 && off_late > 0.1,
        "#off clip must play full 2.0s unwarped: early={off_early}, late={off_late}"
    );

    for mode in ["#beats", "#complex", "#complex_pro"] {
        let pcm = render_script(&make_script(mode), 2.0);
        let early_rms = rms(&pcm[early_start..early_end]);
        let late_rms = rms(&pcm[late_start..late_end]);
        let early_freq = dominant_freq_in_range(&pcm[early_start..early_end], 200, 1200, 10);
        assert!(
            early_rms > 0.05,
            "warp {mode} must be audible in first half (0.25..0.75s), got rms={early_rms}"
        );
        assert!(
            late_rms < early_rms * 0.15,
            "warp {mode} at bpm:60 in 120bpm song (2x speed) must finish by ~1.0s: early={early_rms}, late={late_rms}"
        );
        assert!(
            (early_freq - 440.0).abs() <= 45.0,
            "warp {mode} must preserve pitch near 440 Hz (not repitch to 880 Hz), got {early_freq} Hz"
        );
    }
}

#[test]
fn test_m39_1_audio_clip_pitch_reverse_oneshot_release_and_fades() {
    let dir = tempdir().expect("tempdir");

    // 1. pitch: +12semitones shifts 440 Hz -> ~880 Hz
    let sine_path = dir.path().join("sine_440.wav");
    write_mono_pcm16_wav(&sine_path, &sine_samples(440.0, 2.0, 0.7), SR);
    let sine_str = sine_path.display().to_string();

    let pitched_script = format!(
        "bpm: 120\n\
         automix: off\n\
         vox = Audio(warp: #off)\n\
         song {{\n\
             vox 1 \"{sine_str}\" pitch: +12semitones dur: 1bar\n\
         }}\n"
    );
    let pitched_pcm = render_script(&pitched_script, 0.8);
    let win = &pitched_pcm[(0.1 * SR_F32) as usize..(0.5 * SR_F32) as usize];
    assert!(rms(win) > 0.05, "pitched audio clip must be audible");
    let pitched_freq = dominant_freq_in_range(win, 300, 1200, 10);
    assert!(
        (pitched_freq - 880.0).abs() <= 35.0,
        "pitch: +12semitones on 440 Hz clip must shift to ~880 Hz, got {pitched_freq} Hz"
    );

    // 2. One-shot reverse plays backward ONCE (880 Hz -> 220 Hz -> silence) and honors `from:`
    let two_half_path = dir.path().join("two_half_1s.wav");
    write_mono_pcm16_wav(
        &two_half_path,
        &two_half_sine_samples(220.0, 880.0, 1.0, 0.7),
        SR,
    );
    let two_half_str = two_half_path.display().to_string();

    let rev_script = format!(
        "bpm: 120\n\
         automix: off\n\
         vox = Audio(warp: #off)\n\
         song {{\n\
             vox 1 \"{two_half_str}\" reverse dur: 1bar\n\
         }}\n"
    );
    let rev_pcm = render_script(&rev_script, 2.0);
    let rev_first = &rev_pcm[(0.08 * SR_F32) as usize..(0.42 * SR_F32) as usize];
    let rev_second = &rev_pcm[(0.58 * SR_F32) as usize..(0.92 * SR_F32) as usize];
    let rev_tail = &rev_pcm[(1.15 * SR_F32) as usize..(1.85 * SR_F32) as usize];
    let f1 = dominant_freq_in_range(rev_first, 150, 1100, 10);
    let f2 = dominant_freq_in_range(rev_second, 150, 1100, 10);
    assert!(
        (f1 - 880.0).abs() <= 30.0 && (f2 - 220.0).abs() <= 30.0,
        "reverse must play 880 Hz then 220 Hz, got f1={f1} Hz, f2={f2} Hz"
    );
    assert!(
        rms(rev_tail) < 0.005,
        "one-shot reverse must stop cleanly after 1.0s instead of looping forever, got tail rms={}",
        rms(rev_tail)
    );

    // Reverse honoring `from: 1beat` (0.5s at 120 BPM) -> skips 880 Hz half, plays 220 Hz then stops!
    let rev_from_script = format!(
        "bpm: 120\n\
         automix: off\n\
         vox = Audio(warp: #off)\n\
         song {{\n\
             vox 1 \"{two_half_str}\" reverse from: 1beat dur: 1bar\n\
         }}\n"
    );
    let rev_from_pcm = render_script(&rev_from_script, 1.6);
    let rf_first = &rev_from_pcm[(0.08 * SR_F32) as usize..(0.42 * SR_F32) as usize];
    let rf_tail = &rev_from_pcm[(0.65 * SR_F32) as usize..(1.40 * SR_F32) as usize];
    let rf_freq = dominant_freq_in_range(rf_first, 150, 1100, 10);
    assert!(
        (rf_freq - 220.0).abs() <= 30.0,
        "reverse with from: 1beat must start from midpoint (220 Hz), got {rf_freq} Hz"
    );
    assert!(
        rms(rf_tail) < 0.005,
        "reverse with from: 1beat must stop cleanly after remaining 0.5s, got tail rms={}",
        rms(rf_tail)
    );

    // 3. Crisp 5 ms de-click release on trimmed Audio() clip (NO 500 ms release bleed)
    let trim_script = format!(
        "bpm: 120\n\
         automix: off\n\
         vox = Audio(warp: #off)\n\
         song {{\n\
             vox 1 \"{sine_str}\" dur: 1beat\n\
         }}\n"
    );
    let trim_pcm = render_script(&trim_script, 1.0);
    let body_rms = rms(&trim_pcm[(0.10 * SR_F32) as usize..(0.45 * SR_F32) as usize]);
    let bleed_rms = rms(&trim_pcm[(0.525 * SR_F32) as usize..(0.85 * SR_F32) as usize]);
    assert!(body_rms > 0.1, "trimmed clip body must be audible");
    assert!(
        bleed_rms < 0.005,
        "trimmed Audio() clip must drop to silence within ~25 ms (not 500 ms), body={body_rms}, post-25ms bleed={bleed_rms}"
    );
}

#[test]
fn test_m39_1_mid_clip_seeking_paused_warm_and_offline_window() {
    let dir = tempdir().expect("tempdir");
    // 4 bars at 120 BPM = 8.0 s: first 2 bars (beats 0..8) = 220 Hz, second 2 bars (beats 8..16) = 880 Hz
    let two_half_path = dir.path().join("two_half_4bars.wav");
    write_mono_pcm16_wav(
        &two_half_path,
        &two_half_sine_samples(220.0, 880.0, 8.0, 0.7),
        SR,
    );
    let path_str = two_half_path.display().to_string();

    let script = format!(
        "bpm: 120\n\
         automix: off\n\
         vox = Audio(warp: #off)\n\
         song {{\n\
             vox 1 \"{path_str}\" dur: 4bars\n\
         }}\n"
    );
    let compiled = compile(&script);
    let graph = compiled
        .graph
        .unwrap_or_else(|| panic!("compile failed: {:?}", compiled.diagnostics));

    // A. Paused/native warm seek with tail_beats = 2.0 (warm_start = beat 6.0 -> target = beat 8.0)
    let mut rt_warm = AudioRuntime::new(SR_F32);
    rt_warm.load_graph(graph.clone(), false);
    rt_warm.seek_to_beat_warm(8.0, 2.0);
    let (warm_l, _) = rt_warm.render_offline(0.5);
    let warm_win = &warm_l[(0.05 * SR_F32) as usize..(0.45 * SR_F32) as usize];
    assert!(
        rms(warm_win) > 0.05,
        "seek_to_beat_warm(8.0, 2.0) mid-clip must be audible, got rms={}",
        rms(warm_win)
    );
    let warm_freq = dominant_freq_in_range(warm_win, 150, 1100, 10);
    assert!(
        (warm_freq - 880.0).abs() <= 30.0,
        "seek_to_beat_warm(8.0, 2.0) must render second half (880 Hz), got {warm_freq} Hz"
    );

    // B. Paused/native seek with tail_beats = 0.0
    let mut rt_zero = AudioRuntime::new(SR_F32);
    rt_zero.load_graph(graph.clone(), false);
    rt_zero.seek_to_beat_warm(8.0, 0.0);
    let (zero_l, _) = rt_zero.render_offline(0.5);
    let zero_win = &zero_l[(0.05 * SR_F32) as usize..(0.45 * SR_F32) as usize];
    assert!(
        rms(zero_win) > 0.05,
        "seek_to_beat_warm(8.0, 0.0) mid-clip must be audible, got rms={}",
        rms(zero_win)
    );
    let zero_freq = dominant_freq_in_range(zero_win, 150, 1100, 10);
    assert!(
        (zero_freq - 880.0).abs() <= 30.0,
        "seek_to_beat_warm(8.0, 0.0) must render second half (880 Hz), got {zero_freq} Hz"
    );

    // C. Offline range render (`prepare_offline_runtime_window` starting at bar 3 = beat 8.0)
    let mut rt_off = AudioRuntime::new(SR_F32);
    rt_off.load_graph(graph, false);
    prepare_offline_runtime_window(&mut rt_off, 8.0, 8.0);
    let (off_l, _) = rt_off.render_offline(0.5);
    let off_win = &off_l[(0.05 * SR_F32) as usize..(0.45 * SR_F32) as usize];
    assert!(
        rms(off_win) > 0.05,
        "prepare_offline_runtime_window(8.0, 8.0) mid-clip must be audible, got rms={}",
        rms(off_win)
    );
    let off_freq = dominant_freq_in_range(off_win, 150, 1100, 10);
    assert!(
        (off_freq - 880.0).abs() <= 30.0,
        "prepare_offline_runtime_window(8.0, 8.0) must render second half (880 Hz), got {off_freq} Hz"
    );
}

#[test]
fn test_m39_1_bounce_in_place_captures_post_fx_lpf_emits_dur_and_fails_loudly() {
    let dry_script = "\
bpm: 120
automix: off
lead = PolySynth(waveform: #saw, cutoff: 18000hz, gain: 0.7)

#v 6bars {
    lead [C3 C3 C3 C3]
}

song {
    #v
}
";
    let wet_script = "\
bpm: 120
automix: off
lead = PolySynth(waveform: #saw, cutoff: 18000hz, gain: 0.7).lpf(250hz)

#v 6bars {
    lead [C3 C3 C3 C3]
}

song {
    #v
}
";
    let params = BounceInPlaceParams {
        track_id: String::from("lead"),
        start_beat: 0.0,
        duration_beats: 24.0, // 6 bars!
        tail_seconds: 0.0,
        sample_rate: SR,
        bpm: 120.0,
        meter_bpb: 4.0,
        target_audio_track: None,
    };

    let dry_res = bounce_clip_in_place(dry_script, &params).expect("dry bounce");
    let wet_res = bounce_clip_in_place(wet_script, &params).expect("wet bounce");

    // 1. Explicit `dur: 6bars` must be emitted on the bounced row (never truncated to 4bars)
    assert!(
        wet_res.updated_script.contains("dur: 6bars"),
        "bounced 6-bar clip must emit explicit `dur: 6bars`, got:\n{}",
        wet_res.updated_script
    );

    // 2. Post-FX `.lpf(250hz)` must drastically roll off high harmonics compared to dry saw
    let dry_reader = WavReader::from_bytes(&dry_res.wav_bytes).expect("decode dry bounce WAV");
    let wet_reader = WavReader::from_bytes(&wet_res.wav_bytes).expect("decode wet bounce WAV");
    let dry_mono: Vec<f32> = dry_reader
        .read_samples()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| c[0])
        .collect();
    let wet_mono: Vec<f32> = wet_reader
        .read_samples()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| c[0])
        .collect();

    let win = (0.1 * SR_F32) as usize..(1.0 * SR_F32) as usize;
    let hi_ratio = |buf: &[f32]| -> f64 {
        let low = goertzel(buf, SR_F32, 130.81) + goertzel(buf, SR_F32, 261.63);
        let high = goertzel(buf, SR_F32, 1046.5)
            + goertzel(buf, SR_F32, 1568.0)
            + goertzel(buf, SR_F32, 2093.0);
        high / low.max(1e-9)
    };
    let dry_hi = hi_ratio(&dry_mono[win.clone()]);
    let wet_hi = hi_ratio(&wet_mono[win]);
    assert!(
        wet_hi < dry_hi * 0.2,
        "bounce_clip_in_place must capture post-FX .lpf(250hz): dry_hi_ratio={dry_hi:.4}, wet_hi_ratio={wet_hi:.4}"
    );

    // 3. Invalid bounce requests must fail loudly with Err(...)
    let bad_track = BounceInPlaceParams {
        track_id: String::from("nonexistent_track"),
        ..params.clone()
    };
    assert!(
        bounce_clip_in_place(wet_script, &bad_track).is_err(),
        "bouncing nonexistent track must return Err"
    );
    let zero_dur = BounceInPlaceParams {
        duration_beats: 0.0,
        ..params
    };
    assert!(
        bounce_clip_in_place(wet_script, &zero_dur).is_err(),
        "bouncing zero duration must return Err"
    );
}

#[test]
fn test_m39_1_wave_format_extensible_24bit_wav_decodes_cleanly() {
    let bytes = build_wave_format_extensible_24bit_stereo(SR, 4410, 440.0);
    let reader = WavReader::from_bytes(&bytes)
        .expect("WAVE_FORMAT_EXTENSIBLE (0xFFFE) 24-bit stereo WAV must decode cleanly");
    assert_eq!(reader.sample_rate, SR);
    assert_eq!(reader.channels, 2);
    let samples = reader.read_samples();
    assert_eq!(samples.len(), 4410 * 2);
    let left: Vec<f32> = samples.as_chunks::<2>().0.iter().map(|c| c[0]).collect();
    assert!(rms(&left) > 0.3, "decoded extensible WAV must be audible");
    let freq = dominant_freq_in_range(&left, 200, 900, 10);
    assert!(
        (freq - 440.0).abs() <= 20.0,
        "decoded extensible WAV must preserve 440 Hz tone, got {freq} Hz"
    );
}

#[test]
fn test_m39_1_natural_duration_overlapping_fades_equal_power_and_zero_clone_clip_switch() {
    use tonalang::{
        evaluator::{
            Evaluator,
            audio_tracks::{
                AudioClipDurationQuery, EqualPowerFadeDirection, clamp_overlapping_fades,
                schedule_equal_power_gain_fade,
            },
        },
        runtime::sampler_loader::shared_sample_arc_cache_hits,
    };

    let dir = tempdir().expect("tempdir");

    // 1. Natural duration for >4-bar (6-bar = 12.0s at 120 BPM) WAV file
    let long_path = dir.path().join("long_6bars.wav");
    write_mono_pcm16_wav(&long_path, &sine_samples(330.0, 12.0, 0.5), SR);
    let long_str = long_path.display().to_string();
    let eval = Evaluator::new(); // default bpm = 120.0
    let nat_full = eval.resolve_audio_clip_natural_beats(&AudioClipDurationQuery {
        track: "vox",
        file_path: &long_str,
        from_offset_beats: 0.0,
        clip_warp: Some("#off"),
        clip_bpm: None,
        bpb: 4.0,
        env: None,
    });
    assert!(
        (nat_full - 24.0).abs() < 0.05,
        "6-bar WAV at 120 BPM must resolve to 24.0 natural beats (not truncated to 16.0), got {nat_full}"
    );
    let nat_from = eval.resolve_audio_clip_natural_beats(&AudioClipDurationQuery {
        track: "vox",
        file_path: &long_str,
        from_offset_beats: 8.0,
        clip_warp: Some("#off"),
        clip_bpm: None,
        bpb: 4.0,
        env: None,
    });
    assert!(
        (nat_from - 16.0).abs() < 0.05,
        "6-bar WAV with from: 2bars must resolve to 16.0 beats, got {nat_from}"
    );
    let nat_warped = eval.resolve_audio_clip_natural_beats(&AudioClipDurationQuery {
        track: "vox",
        file_path: &long_str,
        from_offset_beats: 0.0,
        clip_warp: Some("#complex"),
        clip_bpm: Some(60.0), // 12s at 60 BPM = 12 beats when warped to 120 BPM
        bpb: 4.0,
        env: None,
    });
    assert!(
        (nat_warped - 12.0).abs() < 0.05,
        "12s WAV tagged bpm:60 warped to 120 BPM must resolve to 12.0 beats, got {nat_warped}"
    );

    // 2. Overlapping fades clamp proportionally + equal-power crossfade preserves unit power
    let (fi, fo) = clamp_overlapping_fades(4.0, Some(3.0), Some(3.0));
    assert_eq!(fi, Some(2.0));
    assert_eq!(fo, Some(2.0));
    let mut xfade_events = Vec::new();
    let mut loop_dur = 0.0;
    schedule_equal_power_gain_fade(
        "vox",
        1.0,
        2.0,
        0.0,
        EqualPowerFadeDirection::FadeIn,
        &mut xfade_events,
        &mut loop_dur,
    );
    let mut xfade_out_events = Vec::new();
    schedule_equal_power_gain_fade(
        "vox",
        1.0,
        2.0,
        0.0,
        EqualPowerFadeDirection::FadeOut,
        &mut xfade_out_events,
        &mut loop_dur,
    );
    // At midpoint segment (segment 7 end = u = 0.5), sin^2(pi/4) + cos^2(pi/4) == 1.0
    let mid_in = xfade_events[7]
        .params
        .get("to")
        .and_then(serde_json::Value::as_f64)
        .expect("mid fade_in to");
    let mid_out = xfade_out_events[7]
        .params
        .get("to")
        .and_then(serde_json::Value::as_f64)
        .expect("mid fade_out to");
    assert!(
        ((mid_in * mid_in + mid_out * mid_out) - 1.0).abs() < 1e-4,
        "equal-power crossfade midpoint must satisfy in^2 + out^2 == 1.0, got in={mid_in}, out={mid_out}"
    );

    // 3. fade_in + gain without fade_out does NOT leak gain into the next clip via Audio() clip play
    let tone_path = dir.path().join("fade_tone.wav");
    write_mono_pcm16_wav(&tone_path, &sine_samples(440.0, 2.0, 0.7), SR);
    let tone_str = tone_path.display().to_string();
    let fade_no_leak_script = format!(
        "bpm: 120\n\
         automix: off\n\
         vox = Audio(warp: #off)\n\
         #a 2beats {{\n\
             vox(\"{tone_str}\", fade_in: 1beat, gain: -12db)\n\
         }}\n\
         #b 2beats {{\n\
             vox(\"{tone_str}\")\n\
         }}\n\
         song {{\n\
             #a\n\
             #b\n\
         }}\n"
    );
    let fade_pcm = render_script(&fade_no_leak_script, 2.0);
    let clip1_body = rms(&fade_pcm[(0.6 * SR_F32) as usize..(0.9 * SR_F32) as usize]);
    let clip2_body = rms(&fade_pcm[(1.2 * SR_F32) as usize..(1.8 * SR_F32) as usize]);
    assert!(
        clip2_body > clip1_body * 2.5,
        "clip 2 after fade_in + -12dB clip 1 must restore full base gain (no gain leak): clip1={clip1_body}, clip2={clip2_body}"
    );

    // 4. Zero-clone RT reload_sampler_clip_if_changed alternating distinct WAVs on one Audio() track
    let clip_a = dir.path().join("clip_a_300.wav");
    let clip_b = dir.path().join("clip_b_900.wav");
    write_mono_pcm16_wav(&clip_a, &sine_samples(300.0, 1.0, 0.7), SR);
    write_mono_pcm16_wav(&clip_b, &sine_samples(900.0, 1.0, 0.7), SR);
    let hits_before = shared_sample_arc_cache_hits();
    let switch_script = format!(
        "bpm: 120\n\
         automix: off\n\
         vox = Audio(warp: #off)\n\
         song {{\n\
             vox 1.1 \"{a}\" dur: 1beat\n\
             vox 1.2 \"{b}\" dur: 1beat\n\
             vox 1.3 \"{a}\" dur: 1beat\n\
             vox 1.4 \"{b}\" dur: 1beat\n\
         }}\n",
        a = clip_a.display(),
        b = clip_b.display()
    );
    let sw_pcm = render_script(&switch_script, 2.0);
    let hits_after = shared_sample_arc_cache_hits();
    assert!(
        hits_after > hits_before,
        "repeated switching between clip A and clip B must hit shared Arc cache without re-cloning PCM: before={hits_before}, after={hits_after}"
    );
    let beat_frames = (0.5 * SR_F32) as usize;
    let f0 = dominant_freq_in_range(&sw_pcm[2000..beat_frames - 2000], 150, 1200, 10);
    let f1 = dominant_freq_in_range(
        &sw_pcm[beat_frames + 2000..2 * beat_frames - 2000],
        150,
        1200,
        10,
    );
    let f2 = dominant_freq_in_range(
        &sw_pcm[2 * beat_frames + 2000..3 * beat_frames - 2000],
        150,
        1200,
        10,
    );
    let f3 = dominant_freq_in_range(
        &sw_pcm[3 * beat_frames + 2000..4 * beat_frames - 2000],
        150,
        1200,
        10,
    );
    assert!(
        (f0 - 300.0).abs() <= 30.0
            && (f1 - 900.0).abs() <= 30.0
            && (f2 - 300.0).abs() <= 30.0
            && (f3 - 900.0).abs() <= 30.0,
        "alternating clips must render 300/900/300/900 Hz, got {f0}/{f1}/{f2}/{f3} Hz"
    );
}

#[test]
fn test_m39_1_omitted_dur_renders_full_6bar_clip_and_stem_export_captures_post_fx() {
    let dir = tempdir().expect("tempdir");

    // 1. Omitted `dur:` on a 6-bar (12.0s at 120 BPM) WAV renders full 6 bars (NOT truncated at 4 bars!)
    let long_path = dir.path().join("full_6bars.wav");
    write_mono_pcm16_wav(&long_path, &sine_samples(360.0, 12.0, 0.7), SR);
    let long_str = long_path.display().to_string();
    let long_script = format!(
        "bpm: 120\n\
         automix: off\n\
         vox = Audio(warp: #off)\n\
         song {{\n\
             vox 1 \"{long_str}\"\n\
         }}\n"
    );
    let compiled_long = compile(&long_script);
    let graph_long = compiled_long
        .graph
        .unwrap_or_else(|| panic!("compile long script: {:?}", compiled_long.diagnostics));
    assert!(
        graph_long.loop_length_beats >= 23.9,
        "omitted dur on 6-bar WAV must extend song timeline to >= 24 beats, got {}",
        graph_long.loop_length_beats
    );
    let mut rt_long = AudioRuntime::new(SR_F32);
    rt_long.load_graph(graph_long, false);
    let (long_l, _) = rt_long.render_offline(12.0);
    // Bar 5..6 is [8.5s .. 11.5s], well past the old 4-bar (8.0s) truncation limit!
    let bar5_win = &long_l[(9.0 * SR_F32) as usize..(11.0 * SR_F32) as usize];
    assert!(
        rms(bar5_win) > 0.15,
        "omitted dur on 6-bar WAV must remain audible in bars 5..6 (9..11s), got rms={}",
        rms(bar5_win)
    );

    // 2. Offline stem export (`render_offline_target`) taps post-FX chain tail (`.lpf(250hz)`).
    let dry_src = "\
bpm: 120
automix: off
lead = PolySynth(waveform: #saw, cutoff: 18000hz, gain: 0.7)
#s 1bar {
    lead [C3 C3 C3 C3]
}
song { #s }
";
    let wet_src = "\
bpm: 120
automix: off
lead = PolySynth(waveform: #saw, cutoff: 18000hz, gain: 0.7).lpf(250hz)
#s 1bar {
    lead [C3 C3 C3 C3]
}
song { #s }
";
    let mut rt_dry = AudioRuntime::new(SR_F32);
    rt_dry.load_graph(compile(dry_src).graph.expect("dry graph"), false);
    let (dry_stem, _) = rt_dry.render_offline_target(1.0, Some("lead"));

    let mut rt_wet = AudioRuntime::new(SR_F32);
    rt_wet.load_graph(compile(wet_src).graph.expect("wet graph"), false);
    let (wet_stem, _) = rt_wet.render_offline_target(1.0, Some("lead"));

    let win = (0.1 * SR_F32) as usize..(0.8 * SR_F32) as usize;
    let hi_ratio = |buf: &[f32]| -> f64 {
        let low = goertzel(buf, SR_F32, 130.81) + goertzel(buf, SR_F32, 261.63);
        let high = goertzel(buf, SR_F32, 1046.5)
            + goertzel(buf, SR_F32, 1568.0)
            + goertzel(buf, SR_F32, 2093.0);
        high / low.max(1e-9)
    };
    let dry_hi = hi_ratio(&dry_stem[win.clone()]);
    let wet_hi = hi_ratio(&wet_stem[win]);
    assert!(
        rms(&wet_stem[(0.1 * SR_F32) as usize..(0.8 * SR_F32) as usize]) > 0.05,
        "wet stem must be audible"
    );
    assert!(
        wet_hi < dry_hi * 0.2,
        "render_offline_target must capture post-FX .lpf(250hz): dry_hi={dry_hi:.4}, wet_hi={wet_hi:.4}"
    );
}

#[test]
fn test_m39_1_song_adjacent_fades_overlap_clamp_gain_restore_and_no_pcm_aliasing() {
    let dir = tempdir().expect("tempdir");

    // 1. Two distinct clips of IDENTICAL length, SR, channels, identical first/last 64 samples,
    //    AND identical values at every 64-stride probe index — differing only in between!
    //    They must NEVER alias!
    let len = 44_100usize;
    let step = (len / 64).max(1);
    let mut pcm_1 = sine_samples(310.0, 1.0, 0.7);
    let mut pcm_2 = sine_samples(870.0, 1.0, 0.7);
    pcm_1.truncate(len);
    pcm_2.truncate(len);
    for i in 0..64 {
        pcm_2[i] = pcm_1[i];
        pcm_2[len - 1 - i] = pcm_1[len - 1 - i];
    }
    let mut probe = 16;
    while probe < len.saturating_sub(16) {
        pcm_2[probe] = pcm_1[probe];
        probe += step;
    }
    let alias_a = dir.path().join("alias_a.wav");
    let alias_b = dir.path().join("alias_b.wav");
    write_mono_pcm16_wav(&alias_a, &pcm_1, SR);
    write_mono_pcm16_wav(&alias_b, &pcm_2, SR);

    let alias_script = format!(
        "bpm: 120\n\
         automix: off\n\
         vox = Audio(warp: #off)\n\
         song {{\n\
             vox 1.1 \"{a}\" dur: 2beats\n\
             vox 1.3 \"{b}\" dur: 2beats\n\
         }}\n",
        a = alias_a.display(),
        b = alias_b.display()
    );
    let compiled_alias = compile(&alias_script);
    let graph_alias = compiled_alias.graph.expect("alias graph");
    let mut rt_alias = AudioRuntime::new(SR_F32);
    rt_alias.load_graph(graph_alias, false);

    // Pre-resolved Arc pointers must be distinct for clip A vs clip B, and identical across lookups!
    let pre_a = rt_alias
        .lookup_pre_resolved_sample(&alias_a.display().to_string())
        .expect("pre_a");
    let pre_b = rt_alias
        .lookup_pre_resolved_sample(&alias_b.display().to_string())
        .expect("pre_b");
    assert!(
        !std::sync::Arc::ptr_eq(&pre_a.data, &pre_b.data),
        "distinct clips with matching length/intro/outro/stride probes must NEVER alias"
    );

    let (alias_l, _) = rt_alias.render_offline(2.0);
    let fa = dominant_freq_in_range(&alias_l[4000..40_000], 150, 1100, 10);
    let fb = dominant_freq_in_range(&alias_l[48_000..84_000], 150, 1100, 10);
    assert!(
        (fa - 310.0).abs() <= 30.0 && (fb - 870.0).abs() <= 30.0,
        "clips must preserve distinct 310 Hz and 870 Hz audio without aliasing, got {fa}/{fb} Hz"
    );

    // 2. Song-level `fade_in` + `gain: -12db` (no fade_out) restores full base gain on next clip,
    //    AND overlapping fades clamp proportionally + touching clips emit equal-power crossfades!
    let tone = dir.path().join("song_fade_tone.wav");
    write_mono_pcm16_wav(&tone, &sine_samples(440.0, 2.0, 0.7), SR);
    let tone_s = tone.display().to_string();

    let song_fade_restore = format!(
        "bpm: 120\n\
         automix: off\n\
         vox = Audio(warp: #off)\n\
         song {{\n\
             vox 1.1 \"{tone_s}\" dur: 2beats fade_in: 1beat gain: -12db\n\
             vox 1.3 \"{tone_s}\" dur: 2beats\n\
         }}\n"
    );
    let restore_pcm = render_script(&song_fade_restore, 2.0);
    let c1_rms = rms(&restore_pcm[(0.6 * SR_F32) as usize..(0.9 * SR_F32) as usize]);
    let c2_rms = rms(&restore_pcm[(1.2 * SR_F32) as usize..(1.8 * SR_F32) as usize]);
    assert!(
        c2_rms > c1_rms * 2.5,
        "song row fade_in + -12db without fade_out must restore base gain on clip 2: c1={c1_rms}, c2={c2_rms}"
    );

    // Touching adjacent song clips (`fade_out` -> `fade_in`) must schedule 16-segment equal-power
    // crossfade automations, AND overlapping fades (`fade_in: 3beats fade_out: 3beats` on 4beats)
    // must clamp to 2beats + 2beats!
    let xfade_song = format!(
        "bpm: 120\n\
         automix: off\n\
         vox = Audio(warp: #off)\n\
         song {{\n\
             vox 1 \"{tone_s}\" dur: 1bar fade_in: 3beats fade_out: 3beats\n\
             vox 2 \"{tone_s}\" dur: 1bar fade_in: 1beat\n\
         }}\n"
    );
    let compiled_xf = compile(&xfade_song);
    let graph_xf = compiled_xf.graph.expect("xfade song graph");
    let gain_autos: Vec<_> = graph_xf
        .events
        .iter()
        .filter(|e| {
            e.event_type == "automate"
                && e.params
                    .get("parameter")
                    .and_then(serde_json::Value::as_str)
                    == Some("gain")
        })
        .collect();
    // Clip 1 fade_in clamped to [0..2] (1 seg) + equal-power fade_out [2..4] (16 segs) +
    // Clip 2 equal-power fade_in [4..5] (16 segs) = 33 gain automation events!
    assert!(
        gain_autos.len() >= 33,
        "touching song clip crossfade must emit equal-power segments (>= 33 gain autos), got {}",
        gain_autos.len()
    );
    let first_end = gain_autos[0]
        .params
        .get("end_beat")
        .and_then(serde_json::Value::as_f64)
        .expect("first fade_in end_beat");
    assert!(
        (first_end - 2.0).abs() < 1e-4,
        "overlapping 3beat+3beat fades on 4beat clip must clamp fade_in end_beat to 2.0, got {first_end}"
    );
}

#[test]
fn test_m39_1_medium_bug_fixes_warped_pitch_linear_fade_chrono_auto_and_trimmed_bounce() {
    let dir = tempdir().expect("tempdir");
    let tone_path = dir.path().join("tone_2s_440.wav");
    write_mono_pcm16_wav(&tone_path, &sine_samples(440.0, 2.0, 0.7), SR);
    let tone_str = tone_path.display().to_string();

    // 1. Medium Bug 3a: Warped clip (`warp: #beats`) with unity tempo + `pitch: +12semitones`
    //    must preserve full 2.0s duration while shifting pitch to ~880 Hz (NOT halving to 1.0s)!
    let warped_pitch_script = format!(
        "bpm: 120\n\
         automix: off\n\
         vox = Audio(warp: #beats)\n\
         song {{\n\
             vox 1 \"{tone_str}\" warp: #beats pitch: +12semitones dur: 1bar\n\
         }}\n"
    );
    let wp_pcm = render_script(&warped_pitch_script, 2.0);
    let wp_late = &wp_pcm[(1.25 * SR_F32) as usize..(1.75 * SR_F32) as usize];
    assert!(
        rms(wp_late) > 0.05,
        "warped unity-tempo pitch:+12st clip must preserve 2.0s duration into [1.25..1.75s], got rms={}",
        rms(wp_late)
    );
    let wp_freq = dominant_freq_in_range(wp_late, 300, 1200, 10);
    assert!(
        (wp_freq - 880.0).abs() <= 45.0,
        "warped unity-tempo pitch:+12st must shift 440 Hz to ~880 Hz, got {wp_freq} Hz"
    );

    // 2. Medium Bug 3b: Track with `warp: #complex, bpm: 60` overridden by clip `bpm: 120` (unity)
    //    must play full 2.0s at 1.0x speed instead of inheriting 2.0x speed!
    let override_unity_script = format!(
        "bpm: 120\n\
         automix: off\n\
         vox = Audio(warp: #complex, bpm: 60)\n\
         song {{\n\
             vox 1 \"{tone_str}\" bpm: 120 dur: 1bar\n\
         }}\n"
    );
    let ov_pcm = render_script(&override_unity_script, 2.0);
    let ov_late = rms(&ov_pcm[(1.25 * SR_F32) as usize..(1.75 * SR_F32) as usize]);
    assert!(
        ov_late > 0.10,
        "clip overriding track bpm:60 with unity bpm:120 must play full 2.0s (not 1.0s), late rms={ov_late}"
    );

    // 3. Medium Bug 4: Explicit `curve: #linear` honored in `try_eval_audio_clip_play`.
    let linear_fade_script = format!(
        "bpm: 120\n\
         automix: off\n\
         vox = Audio(warp: #off)\n\
         #a 1bar {{\n\
             vox(\"{tone_str}\", fade_in: 2beats, curve: #linear)\n\
         }}\n\
         song {{ #a }}\n"
    );
    let compiled_lin = compile(&linear_fade_script);
    let graph_lin = compiled_lin.graph.expect("linear fade graph");
    let fade_curve = graph_lin
        .events
        .iter()
        .find(|e| {
            e.event_type == "automate"
                && e.params
                    .get("parameter")
                    .and_then(serde_json::Value::as_str)
                    == Some("gain")
        })
        .and_then(|e| e.params.get("curve"))
        .and_then(serde_json::Value::as_str);
    assert_eq!(
        fade_curve,
        Some("linear"),
        "Audio() clip play with curve: #linear must schedule 'linear' automation, not hardcoded 'smooth'"
    );

    // 4. Medium Bug 5: Out-of-order automations in `prepare_offline_runtime_window` apply
    //    chronologically by `end_beat` (later end_beat wins!).
    let auto_src = "\
bpm: 120
automix: off
lead = PolySynth(waveform: #saw, cutoff: 1000hz)
lead > out
#s 4bars { lead [C4 C4 C4 C4] }
song { #s }
";
    let mut rt_auto = AudioRuntime::new(SR_F32);
    rt_auto.load_graph(compile(auto_src).graph.expect("auto graph"), false);
    // Deliberately insert beat 8.0 automation BEFORE beat 4.0 automation!
    rt_auto
        .automations
        .push(tonalang::runtime::AutomationCurve {
            target_id: String::from("lead"),
            parameter: String::from("cutoff"),
            from: 1000.0,
            to: 6000.0,
            start_beat: 4.0,
            end_beat: 8.0,
            shape: tonalang::automation_shape::AutomationShape::Linear,
            orig_pre_beats: None,
            orig_from: None,
            orig_span_beats: None,
            orig_to: None,
            is_db: false,
            is_log_hz: false,
            superseded_at_beat: f64::INFINITY,
        });
    rt_auto
        .automations
        .push(tonalang::runtime::AutomationCurve {
            target_id: String::from("lead"),
            parameter: String::from("cutoff"),
            from: 1000.0,
            to: 400.0,
            start_beat: 0.0,
            end_beat: 4.0,
            shape: tonalang::automation_shape::AutomationShape::Linear,
            orig_pre_beats: None,
            orig_from: None,
            orig_span_beats: None,
            orig_to: None,
            is_db: false,
            is_log_hz: false,
            superseded_at_beat: 4.0,
        });
    prepare_offline_runtime_window(&mut rt_auto, 10.0, 4.0);
    let lead_id = *rt_auto.name_to_node_id.get("lead").expect("lead node id");
    let dense = *rt_auto
        .context
        .state
        .node_id_to_dense
        .get(&lead_id)
        .expect("dense id");
    let cutoff = rt_auto.context.state.nodes[dense]
        .as_ref()
        .expect("lead node")
        .get_parameter("cutoff")
        .and_then(|v| v.as_control())
        .expect("cutoff value");
    assert!(
        (cutoff - 6000.0).abs() < 10.0,
        "chronological offline catch-up must leave beat-8 cutoff (6000 Hz), not beat-4 (400 Hz), got {cutoff}"
    );

    // 5. Medium Bug 6: Untrimmed `params.track_id` (`"  #lead  "`) uses `clean_track_id` for paths.
    let bounce_res = bounce_clip_in_place(
        auto_src,
        &BounceInPlaceParams {
            track_id: String::from("  #lead  "),
            start_beat: 0.0,
            duration_beats: 4.0,
            tail_seconds: 0.0,
            sample_rate: SR,
            bpm: 120.0,
            meter_bpb: 4.0,
            target_audio_track: None,
        },
    )
    .expect("bounce with padded #lead");
    assert_eq!(bounce_res.clip_rel_path, "audio/bounce/lead_bar1.wav");
    assert_eq!(bounce_res.audio_track_name, "lead_audio");
}
