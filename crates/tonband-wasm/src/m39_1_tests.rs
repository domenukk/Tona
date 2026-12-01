//! Live mid-clip seek, `note_off` release, multi-channel PCM downmix, and multi-clip seek tests.

use super::*;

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

fn dominant_freq(buf: &[f32], sr: f32, min_hz: usize, max_hz: usize) -> f64 {
    let mut best_f = min_hz as f64;
    let mut best_p = f64::NEG_INFINITY;
    let mut hz = min_hz;
    while hz <= max_hz {
        let f = hz as f64;
        let p = goertzel(buf, sr, f);
        if p > best_p {
            best_p = p;
            best_f = f;
        }
        hz += 10;
    }
    best_f
}

#[test]
fn test_m39_1_live_web_mid_clip_seek_renders_second_half_immediately() {
    const SR: f32 = 48_000.0;
    let mut rt = WasmAudioRuntime::new(SR);
    let total_frames = (8.0 * SR) as usize;
    let half = total_frames / 2;
    let pcm: Vec<f32> = (0..total_frames)
        .map(|i| {
            let t = i as f32 / SR;
            let freq = if i < half { 220.0 } else { 880.0 };
            (core::f32::consts::TAU * freq * t).sin() * 0.7
        })
        .collect();
    rt.register_sample_pcm("two_half.wav", &pcm, SR, 1);

    let script = "\
bpm: 120
automix: off
vox = Audio(warp: #off)
song {
    vox 1 \"two_half.wav\" dur: 4bars
}
";
    let summary = rt.load_script(script).expect("load audio clip script");
    assert!(summary.contains("\"ok\":true"));
    rt.set_playing(true);

    let mut left = vec![0.0_f32; 12_000];
    let mut right = vec![0.0_f32; 12_000];
    for chunk in 0..(12_000 / 128) {
        let s = chunk * 128;
        let rendered = rt.render_planar_block(&mut left[s..s + 128], &mut right[s..s + 128]);
        assert_eq!(rendered, 128);
    }
    let early_freq = dominant_freq(&left[2000..10_000], SR, 150, 1100);
    assert!(
        (early_freq - 220.0).abs() <= 25.0,
        "first half must render 220 Hz before seek, got {early_freq} Hz"
    );

    rt.seek_to_beat_warm(8.0, 0.0);

    let mut after_l = vec![0.0_f32; 16_384];
    let mut after_r = vec![0.0_f32; 16_384];
    for chunk in 0..(16_384 / 128) {
        let s = chunk * 128;
        let rendered = rt.render_planar_block(&mut after_l[s..s + 128], &mut after_r[s..s + 128]);
        assert_eq!(rendered, 128);
    }
    let post_win = &after_l[2048..14_000];
    assert!(
        rms(post_win) > 0.05,
        "live mid-clip seek must render audible second half, got rms={}",
        rms(post_win)
    );
    let post_freq = dominant_freq(post_win, SR, 150, 1100);
    assert!(
        (post_freq - 880.0).abs() <= 25.0,
        "live mid-clip seek to beat 8.0 must render 880 Hz immediately (not 220 Hz or silence), got {post_freq} Hz"
    );
}

#[test]
fn test_m39_1_wasm_note_off_releases_held_note_cleanly() {
    const SR: f32 = 48_000.0;
    let mut rt = WasmAudioRuntime::new(SR);
    let summary = rt
        .load_script(
            "bpm: 120\nautomix: off\nlead = PolySynth(waveform: #saw, release: 0.02, sustain: 1.0)\nlead > out\n",
        )
        .expect("load synth script");
    assert!(summary.contains("\"ok\":true"));
    rt.set_playing(false);

    assert!(rt.play_note("C4", 5.0, "lead", 0.9));
    let mut left = [0.0_f32; 128];
    let mut right = [0.0_f32; 128];
    let mut held_peak = 0.0_f32;
    for _ in 0..16 {
        assert_eq!(rt.render_planar_block(&mut left, &mut right), 128);
        for &s in &left {
            held_peak = held_peak.max(s.abs());
        }
    }
    assert!(
        held_peak > 0.02,
        "held note must be audible before note_off"
    );

    assert!(
        rt.note_off("C4", None),
        "note_off must return true for held C4 note"
    );
    assert!(
        rt.pending_note_offs.is_empty(),
        "note_off must clear matching pending_note_offs entry"
    );

    for _ in 0..56 {
        assert_eq!(rt.render_planar_block(&mut left, &mut right), 128);
    }
    let tail_rms = rms(&left);
    assert!(
        tail_rms < 0.002,
        "held note must decay to silence after note_off, got tail rms={tail_rms}"
    );
}

#[test]
fn test_m39_1_register_sample_pcm_downmixes_multichannel_without_stride_corruption() {
    const SR: f32 = 48_000.0;
    let frames = 4800usize;
    let mut quad = Vec::with_capacity(frames * 4);
    for i in 0..frames {
        let t = i as f32 / SR;
        let s = (core::f32::consts::TAU * 440.0 * t).sin() * 0.8;
        quad.extend_from_slice(&[s, s, s, s]);
    }

    let mut rt = WasmAudioRuntime::new(SR);
    rt.register_sample_pcm("quad_440.wav", &quad, SR, 4);
    let stored = rt
        .runtime
        .sample_bank
        .get("quad_440.wav")
        .expect("quad sample stored in bank");
    assert_eq!(stored.channels, 2, ">2ch input must be downmixed to stereo");
    assert_eq!(
        stored.data.len(),
        frames * 2,
        "downmixed stereo buffer must preserve exact frame count (no 2x duration stride bug)"
    );
    let left: Vec<f32> = stored
        .data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| c[0])
        .collect();
    let freq = dominant_freq(&left, SR, 200, 900);
    assert!(
        (freq - 440.0).abs() <= 20.0,
        "downmixed 4ch 440 Hz tone must keep exact 440 Hz pitch, got {freq} Hz"
    );

    let mut surround51 = Vec::with_capacity(frames * 6);
    for i in 0..frames {
        let t = i as f32 / SR;
        let s = (core::f32::consts::TAU * 660.0 * t).sin() * 0.8;
        surround51.extend_from_slice(&[s, s, s, 0.0, s, s]);
    }
    rt.register_sample_pcm("surround_660.wav", &surround51, SR, 6);
    let stored51 = rt
        .runtime
        .sample_bank
        .get("surround_660.wav")
        .expect("5.1 sample stored in bank");
    assert_eq!(stored51.channels, 2);
    assert_eq!(stored51.data.len(), frames * 2);
    let left51: Vec<f32> = stored51
        .data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| c[0])
        .collect();
    let freq51 = dominant_freq(&left51, SR, 300, 1000);
    assert!(
        (freq51 - 660.0).abs() <= 20.0,
        "downmixed 5.1 660 Hz tone must keep exact 660 Hz pitch, got {freq51} Hz"
    );
}

#[test]
fn test_m39_1_multiclip_live_seek_then_continue_updates_active_clip_meta() {
    const SR: f32 = 48_000.0;
    let mut rt = WasmAudioRuntime::new(SR);
    let frames = (2.0 * SR) as usize;
    let pcm_a: Vec<f32> = (0..frames)
        .map(|i| (core::f32::consts::TAU * 260.0 * (i as f32 / SR)).sin() * 0.7)
        .collect();
    let pcm_b: Vec<f32> = (0..frames)
        .map(|i| (core::f32::consts::TAU * 820.0 * (i as f32 / SR)).sin() * 0.7)
        .collect();
    rt.register_sample_pcm("clip_a.wav", &pcm_a, SR, 1);
    rt.register_sample_pcm("clip_b.wav", &pcm_b, SR, 1);

    let script = "\
bpm: 120
automix: off
vox = Audio(warp: #off)
song {
    vox 1 \"clip_a.wav\" dur: 1bar
    vox 2 \"clip_b.wav\" dur: 1bar
    vox 3 \"clip_a.wav\" dur: 1bar
}
";
    let summary = rt.load_script(script).expect("load multiclip script");
    assert!(summary.contains("\"ok\":true"));
    rt.set_playing(true);

    let mut buf_l = vec![0.0_f32; 12_288];
    let mut buf_r = vec![0.0_f32; 12_288];
    for c in 0..(12_288 / 128) {
        let s = c * 128;
        assert_eq!(
            rt.render_planar_block(&mut buf_l[s..s + 128], &mut buf_r[s..s + 128]),
            128
        );
    }
    let freq_a1 = dominant_freq(&buf_l[2048..10_240], SR, 150, 1100);
    assert!(
        (freq_a1 - 260.0).abs() <= 25.0,
        "initial clip A must render 260 Hz, got {freq_a1} Hz"
    );

    rt.seek_to_beat_warm(6.0, 0.0);

    let mut b_l = vec![0.0_f32; 16_384];
    let mut b_r = vec![0.0_f32; 16_384];
    for c in 0..(16_384 / 128) {
        let s = c * 128;
        assert_eq!(
            rt.render_planar_block(&mut b_l[s..s + 128], &mut b_r[s..s + 128]),
            128
        );
    }
    let freq_b = dominant_freq(&b_l[2048..14_336], SR, 150, 1100);
    assert!(
        (freq_b - 820.0).abs() <= 25.0,
        "live seek to beat 6.0 must render clip B (820 Hz), got {freq_b} Hz"
    );

    let mut step_l = [0.0_f32; 128];
    let mut step_r = [0.0_f32; 128];
    for _ in 0..512 {
        if rt.current_beat() >= 8.15 {
            break;
        }
        assert_eq!(rt.render_planar_block(&mut step_l, &mut step_r), 128);
    }
    let mut a2_l = vec![0.0_f32; 16_384];
    let mut a2_r = vec![0.0_f32; 16_384];
    for c in 0..(16_384 / 128) {
        let s = c * 128;
        assert_eq!(
            rt.render_planar_block(&mut a2_l[s..s + 128], &mut a2_r[s..s + 128]),
            128
        );
    }
    let freq_a2 = dominant_freq(&a2_l[2048..14_336], SR, 150, 1100);
    assert!(
        (freq_a2 - 260.0).abs() <= 25.0,
        "continuing playback past beat 8.0 must restore clip A (260 Hz, not stale 820 Hz), got {freq_a2} Hz"
    );
}
