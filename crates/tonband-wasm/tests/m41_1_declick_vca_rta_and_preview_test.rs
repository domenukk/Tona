//! `M41.1` Gate R integration and zero-allocation verification suite for `tonband-wasm`:
//! 1. Stop/Pause `96`-sample (`~2 ms` @ `48 kHz`) cosine de-click ramp + `CC 123` / `HardStop`
//!    voice cleanup with `(allocs, deallocs) == (0, 0)` on the RT path.
//! 2. Click-free post-FX `<track>_strip` VCA Mute/Solo preserving generator un-bypassed state
//!    and downstream `Reverb` / `Delay` tails.
//! 3. Zero-drop multi-block Master & Per-Track peak/RMS accumulation across 6-block telemetry
//!    strides with `~300 ms / 20 dB` exponential ballistic release.
//! 4. Persistent `2048`-point (`Fft2048`, `23.4 Hz` bin) stereo-midpoint Track EQ RTA and
//!    unattenuated Master Spectrum (eliminating the `-12.04 dB` `.fill(0.0)` wipe).
//! 5. BS.1770-4 Integrated LUFS strict `is_running` gating and rewind / `reset_loudness_meter` reset.
//! 6. Non-mutating `preview_sample` (`start = 0.0, end = 1.0`, `<= 4.0 s`) and track-scoped `note_off`.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

use tonband_wasm::{
    BINARY_TELEMETRY_F32_LEN, STOP_DECLICK_SAMPLES, WasmAudioRuntime,
    constants::{
        BINARY_TELEMETRY_SPECTRUM_LEN, TELEM_IDX_PEAK_L, TELEM_IDX_RMS, TELEM_OFFSET_SPECTRUM,
    },
    telemetry_ext::{
        EQ_FFT_RING_LEN, EQ_FFT_SPEC_LEN, LUFS_SILENCE_FLOOR, TELEM_IDX_INTEGRATED_LUFS,
        TELEM_OFFSET_TRACK_EQ_SPECTRUM, TELEM_OFFSET_TRACK_PEAKS, TELEM_TRACK_EQ_SPECTRUM_LEN,
        TELEM_TRACK_PEAK_STRIDE, TelemetryManifestDto,
    },
};

struct M411TrackingAllocator;

thread_local! {
    static TRACK_STATE: Cell<(bool, usize, usize)> = const { Cell::new((false, 0, 0)) };
}

// SAFETY: Forwards all heap operations directly to `std::alloc::System` while counting thread-local calls.
unsafe impl GlobalAlloc for M411TrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _tracked = TRACK_STATE.try_with(|c| {
            let (on, a, d) = c.get();
            if on {
                c.set((true, a.saturating_add(1), d));
            }
        });
        // SAFETY: Forwards exact `layout` invariant to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let _tracked = TRACK_STATE.try_with(|c| {
            let (on, a, d) = c.get();
            if on {
                c.set((true, a, d.saturating_add(1)));
            }
        });
        // SAFETY: Forwards exact `(ptr, layout)` invariants to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _tracked = TRACK_STATE.try_with(|c| {
            let (on, a, d) = c.get();
            if on {
                c.set((true, a.saturating_add(1), d.saturating_add(1)));
            }
        });
        // SAFETY: Forwards exact `(ptr, layout, new_size)` invariants to `System::realloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: M411TrackingAllocator = M411TrackingAllocator;

fn measure_allocs<R>(f: impl FnOnce() -> R) -> (R, usize, usize) {
    TRACK_STATE.with(|c| c.set((true, 0, 0)));
    let res = f();
    let (_, allocs, deallocs) = TRACK_STATE.with(|c| {
        let snap = c.get();
        c.set((false, 0, 0));
        snap
    });
    (res, allocs, deallocs)
}

const SR: f32 = 48_000.0;
const QUANTUM: usize = 128;

fn goertzel_power(samples: &[f32], sample_rate: f32, freq_hz: f64) -> f64 {
    let coeff = 2.0 * (core::f64::consts::TAU * freq_hz / f64::from(sample_rate)).cos();
    let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
    for &x in samples {
        let s0 = f64::from(x) + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    (s1 * s1 + s2 * s2 - coeff * s1 * s2) / (samples.len().max(1) as f64)
}

#[test]
fn test_m41_1_stop_declick_cosine_tail_cc123_hardstop_and_zero_rt_allocs() {
    assert_eq!(STOP_DECLICK_SAMPLES, 96);
    let mut rt = WasmAudioRuntime::new(SR);
    let clip_pcm: Vec<f32> = (0..48_000)
        .map(|i| (core::f32::consts::TAU * 330.0 * (i as f32 / SR)).sin() * 0.55)
        .collect();
    assert!(rt.register_sample_pcm("sustained_tone.wav", &clip_pcm, SR, 1));

    let script = "\
bpm: 120
automix: off
lead = PolySynth(waveform: #saw, cutoff: 4200hz, attack: 0.002, sustain: 1.0, release: 0.4, gain: 0.65)
bed = Audio(warp: #off)
mix {
    lead 0db
    bed  0db
    master 0db
}
#hold 2bars {
    lead [<C4 E4 G4>:8]
}
song {
    #hold
    bed 1 \"sustained_tone.wav\" dur: 2bars
}
";
    let _summary = rt.load_script_quantized(script, 0.0).expect("load script");
    rt.set_playing(true);

    // Advance until instantaneous output right at block end is well away from zero (> 0.20)
    let mut prev_l = 0.0_f32;
    let mut prev_r = 0.0_f32;
    for _ in 0..64 {
        assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
        let l = rt.planar_left_slice(QUANTUM);
        let r = rt.planar_right_slice(QUANTUM);
        prev_l = l[QUANTUM - 1];
        prev_r = r[QUANTUM - 1];
        if prev_l.abs().max(prev_r.abs()) > 0.22 {
            break;
        }
    }
    let pre_stop_mag = prev_l.abs().max(prev_r.abs());
    assert!(
        pre_stop_mag > 0.20,
        "expected active pre-stop instantaneous sample > 0.20, got {pre_stop_mag}"
    );

    // Execute Stop + 2 render blocks + telemetry capture under strict 0-allocation tracking
    let ((blk1_l, blk1_r, blk2_peak), allocs, deallocs) = measure_allocs(|| {
        rt.set_playing(false);
        assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
        let mut b1_l = [0.0_f32; QUANTUM];
        let mut b1_r = [0.0_f32; QUANTUM];
        b1_l.copy_from_slice(rt.planar_left_slice(QUANTUM));
        b1_r.copy_from_slice(rt.planar_right_slice(QUANTUM));

        assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
        let b2_l = rt.planar_left_slice(QUANTUM);
        let b2_r = rt.planar_right_slice(QUANTUM);
        let mut b2_max = 0.0_f32;
        for i in 0..QUANTUM {
            b2_max = b2_max.max(b2_l[i].abs()).max(b2_r[i].abs());
        }
        assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);
        (b1_l, b1_r, b2_max)
    });

    assert_eq!(
        (allocs, deallocs),
        (0, 0),
        "set_playing(false) + stop de-click render + CC123/HardStop must perform (0, 0) RT allocs"
    );

    // 1. Sample 0..96 renders the smooth cosine fade-out (non-zero, zero hard step at sample 0)
    let tail_energy: f32 = blk1_l[..STOP_DECLICK_SAMPLES]
        .iter()
        .map(|s| s * s)
        .sum::<f32>();
    assert!(
        tail_energy > 1.0e-3,
        "96-sample stop de-click ramp must render non-zero fade tail, got energy={tail_energy}"
    );
    let mut max_step = 0.0_f32;
    let mut cur_prev_l = prev_l;
    let mut cur_prev_r = prev_r;
    for i in 0..QUANTUM {
        let step = (blk1_l[i] - cur_prev_l)
            .abs()
            .max((blk1_r[i] - cur_prev_r).abs());
        max_step = max_step.max(step);
        cur_prev_l = blk1_l[i];
        cur_prev_r = blk1_r[i];
    }
    assert!(
        max_step < 0.16,
        "stop de-click cosine ramp must eliminate hard-step clicks (pre_stop={pre_stop_mag}, max_step={max_step})"
    );

    // 2. Post-fade samples [96..128] and subsequent block 2 are strictly 0.0 (CC 123 + HardStop)
    for i in STOP_DECLICK_SAMPLES..QUANTUM {
        assert_eq!(
            blk1_l[i], 0.0,
            "post-declick sample {i} must be 0.0, got {}",
            blk1_l[i]
        );
        assert_eq!(blk1_r[i], 0.0);
    }
    assert_eq!(
        blk2_peak, 0.0,
        "second block after stop must be strictly 0.0"
    );
}

#[test]
fn test_m41_1_post_fx_vca_mute_solo_eliminates_bypass_clicks_and_preserves_reverb_tails() {
    let mut rt = WasmAudioRuntime::new(SR);
    let script = "\
bpm: 120
automix: off
lead = PolySynth(waveform: #saw, cutoff: 3400hz, attack: 0.003, sustain: 0.9, release: 0.15, gain: 0.6)
bass = PolySynth(waveform: #sine, cutoff: 400hz, attack: 0.005, sustain: 0.9, gain: 0.5)
space = Reverb(mode: #hall, decay: 2.6s, mix: 0.75)
lead -> space
mix {
    lead   0db
    bass   0db
    master 0db
}
#a 2bars {
    lead [<C4 G4 B4>:8]
    bass [C2:8]
}
song {
    #a
}
";
    let _summary = rt
        .load_script_quantized(script, 0.0)
        .expect("load VCA script");
    rt.set_playing(true);

    let mut left = [0.0_f32; QUANTUM];
    let mut right = [0.0_f32; QUANTUM];
    // Build reverberant energy in downstream `space` for ~0.4 s
    for _ in 0..150 {
        assert_eq!(rt.render_planar_block(&mut left, &mut right), QUANTUM);
    }
    let mut prev_l = left[QUANTUM - 1];
    let mut prev_r = right[QUANTUM - 1];

    // Silence `bass` first, let settle, then mute `lead` and verify:
    // (a) zero 1-sample bypass jump across mute, and
    // (b) downstream `space` reverb tail continues ringing naturally after `lead_strip`'s 5 ms ramp!
    assert!(rt.set_node_parameter("bass", "muted", 1.0));
    for _ in 0..12 {
        assert_eq!(rt.render_planar_block(&mut left, &mut right), QUANTUM);
        prev_l = left[QUANTUM - 1];
        prev_r = right[QUANTUM - 1];
    }

    assert!(rt.set_node_parameter("lead", "muted", 1.0));
    let mut max_mute_step = 0.0_f32;
    for _ in 0..8 {
        assert_eq!(rt.render_planar_block(&mut left, &mut right), QUANTUM);
        for i in 0..QUANTUM {
            let step = (left[i] - prev_l).abs().max((right[i] - prev_r).abs());
            max_mute_step = max_mute_step.max(step);
            prev_l = left[i];
            prev_r = right[i];
        }
    }
    assert!(
        max_mute_step < 0.16,
        "post-FX strip VCA mute must ramp click-free without SetNodeBypass jump, got {max_mute_step}"
    );

    // 8 blocks = 1024 frames (~21 ms > 4x 5ms VCA time constant): dry `lead_strip` is ~0,
    // while downstream `space` Hall Reverb tail must still ring audibly!
    let mut reverb_tail_sq = 0.0_f64;
    for _ in 0..16 {
        assert_eq!(rt.render_planar_block(&mut left, &mut right), QUANTUM);
        for i in 0..QUANTUM {
            reverb_tail_sq += f64::from(left[i] * left[i] + right[i] * right[i]);
        }
    }
    let tail_rms = (reverb_tail_sq / (16.0 * (QUANTUM as f64) * 2.0)).sqrt();
    assert!(
        tail_rms > 1.0e-3,
        "downstream Reverb tail must ring out naturally after muting `lead_strip`, got rms={tail_rms}"
    );

    // Also verify `set_track_solo("bass", true)` unmutes `bass` cleanly via strip VCA with 0 RT allocs
    assert!(rt.set_node_parameter("bass", "muted", 0.0));
    let (solo_ok, allocs, deallocs) = measure_allocs(|| rt.set_track_solo("bass", true));
    assert!(solo_ok);
    assert_eq!((allocs, deallocs), (0, 0));
}

#[test]
fn test_m41_1_multi_block_peak_rms_capture_and_300ms_ballistic_release() {
    let mut rt = WasmAudioRuntime::new(SR);
    // Warm up past Audio clip's 240-sample fade-in during blocks 0..2 (frames 0..256),
    // then place a 0.84 burst ONLY inside frames 272..352 (block 1 of the next 6-block window),
    // with blocks 2..6 (frames 384..1024) and beyond strictly 0.0!
    let mut burst_pcm = vec![0.0_f32; 48_000];
    for (i, sample) in burst_pcm.iter_mut().enumerate().take(352).skip(272) {
        *sample = if i % 2 == 0 { 0.84 } else { -0.84 };
    }
    assert!(rt.register_sample_pcm("transient_hit.wav", &burst_pcm, SR, 1));

    let script = "\
bpm: 120
automix: off
snare_clip = Audio(warp: #off)
mix {
    snare_clip 0db
    master     0db
}
song {
    snare_clip 1 \"transient_hit.wav\" dur: 1bar
}
";
    let _summary = rt
        .load_script_quantized(script, 0.0)
        .expect("load transient script");
    let manifest: TelemetryManifestDto =
        serde_json::from_str(&rt.telemetry_manifest_json()).expect("manifest JSON");
    let snare_idx = manifest
        .track_ids
        .iter()
        .position(|t| t == "snare_clip")
        .expect("snare_clip track meter");
    let snare_base = TELEM_OFFSET_TRACK_PEAKS + snare_idx * TELEM_TRACK_PEAK_STRIDE;

    rt.set_playing(true);
    // Drain the 2-block (256-sample) silent clip fade-in window first
    for _ in 0..2 {
        assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
    }
    assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);

    // Render 6 blocks (frames 256..1024: block 1 has 0.84 burst, blocks 2..6 are 100% silent!)
    for _ in 0..6 {
        assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
    }
    assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);
    let t0 = rt.telemetry_f32_slice();
    let initial_master_peak = t0[TELEM_IDX_PEAK_L];
    let initial_rms = t0[TELEM_IDX_RMS];
    let initial_track_peak = t0[snare_base];

    assert!(
        initial_master_peak > 0.70,
        "multi-block accumulator must capture block-1 transient even when blocks 2..6 are 0.0, got {initial_master_peak}"
    );
    assert!(
        initial_track_peak > 0.48,
        "per-track multi-block accumulator must capture block-1 transient, got {initial_track_peak}"
    );
    assert!(
        initial_rms > 0.12,
        "multi-block RMS must integrate block-1 energy, got {initial_rms}"
    );

    // Render 18 more silent 6-block windows (18 * 768 = 13,824 frames = 288 ms ~ 300 ms):
    // ballistic release (~20 dB = 0.1x per 300 ms) must decay smoothly to ~0.106 * initial!
    let mut prev_peak = initial_master_peak;
    for _ in 0..18 {
        for _ in 0..6 {
            assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
        }
        assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);
        let cur_peak = rt.telemetry_f32_slice()[TELEM_IDX_PEAK_L];
        assert!(
            cur_peak < prev_peak,
            "ballistic release must decay monotonically ({cur_peak} vs {prev_peak})"
        );
        prev_peak = cur_peak;
    }
    let ratio_288ms = prev_peak / initial_master_peak;
    assert!(
        (0.08..=0.14).contains(&ratio_288ms),
        "expected ~20 dB (0.106x) decay after 288 ms, got ratio={ratio_288ms} (peak={prev_peak})"
    );
}

#[test]
fn test_m41_1_persistent_2048_bin_stereo_eq_rta_sub_bass_resolution_and_unattenuated_level() {
    assert_eq!(EQ_FFT_RING_LEN, 2_048);
    assert_eq!(EQ_FFT_SPEC_LEN, 1_024);

    let mut rt = WasmAudioRuntime::new(SR);
    let frames = 24_000usize;
    let sub50_pcm: Vec<f32> = (0..frames)
        .map(|i| (core::f32::consts::TAU * 50.0 * (i as f32 / SR)).sin() * 0.6)
        .collect();
    let bass140_pcm: Vec<f32> = (0..frames)
        .map(|i| (core::f32::consts::TAU * 140.0 * (i as f32 / SR)).sin() * 0.6)
        .collect();
    assert!(rt.register_sample_pcm("sub50.wav", &sub50_pcm, SR, 1));
    assert!(rt.register_sample_pcm("bass140.wav", &bass140_pcm, SR, 1));

    // Pan `sub50` hard-right (`pan: 1.0`, so L == 0.0, R > 0.0) to prove stereo midpoint 0.5*(L+R)!
    let script = "\
bpm: 120
automix: off
sub50 = Audio(warp: #off)
bass140 = Audio(warp: #off)
mix {
    sub50   0db  pan: 1.0
    bass140 0db  pan: -1.0
    master  0db
}
song {
    sub50   1 \"sub50.wav\"   dur: 1bar
    bass140 1 \"bass140.wav\" dur: 1bar
}
";
    let _summary = rt
        .load_script_quantized(script, 0.0)
        .expect("load RTA script");
    rt.set_playing(true);

    // 1. Measure `sub50` (hard-right 50 Hz): must light up Track EQ RTA strongly without -12 dB wipe!
    assert!(rt.set_selected_telemetry_track("sub50"));
    for _ in 0..20 {
        assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
    }
    assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);
    let telem_sub = rt.telemetry_f32_slice();
    let master_spec_max = telem_sub
        [TELEM_OFFSET_SPECTRUM..TELEM_OFFSET_SPECTRUM + BINARY_TELEMETRY_SPECTRUM_LEN]
        .iter()
        .copied()
        .fold(0.0_f32, f32::max);
    assert!(
        master_spec_max > 0.70,
        "unattenuated Master Spectrum on -4.4 dBFS tones must exceed 0.70 (without -12.04 dB wipe), got {master_spec_max}"
    );

    let sub_bins = &telem_sub[TELEM_OFFSET_TRACK_EQ_SPECTRUM
        ..TELEM_OFFSET_TRACK_EQ_SPECTRUM + TELEM_TRACK_EQ_SPECTRUM_LEN];
    let (sub_peak_bin, sub_peak_val) = sub_bins
        .iter()
        .copied()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .expect("64 bins");
    assert!(
        sub_peak_val > 0.70,
        "hard-right 50 Hz track must register strong stereo-midpoint EQ RTA > 0.70, got {sub_peak_val} at bin {sub_peak_bin}"
    );

    // 2. Switch to `bass140` (hard-left 140 Hz): peak bin must resolve cleanly above `sub50`!
    assert!(rt.set_selected_telemetry_track("bass140"));
    for _ in 0..20 {
        assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
    }
    assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);
    let bass_bins = &rt.telemetry_f32_slice()[TELEM_OFFSET_TRACK_EQ_SPECTRUM
        ..TELEM_OFFSET_TRACK_EQ_SPECTRUM + TELEM_TRACK_EQ_SPECTRUM_LEN];
    let (bass_peak_bin, bass_peak_val) = bass_bins
        .iter()
        .copied()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .expect("64 bins");
    assert!(bass_peak_val > 0.70, "140 Hz EQ RTA peak={bass_peak_val}");
    assert!(
        bass_peak_bin >= sub_peak_bin + 6,
        "2048-point FFT (23.4 Hz bins) must separate 50 Hz (bin {sub_peak_bin}) and 140 Hz (bin {bass_peak_bin}) by >= 6 log bins"
    );
    assert!(
        bass_bins[sub_peak_bin] < bass_peak_val - 0.25,
        "140 Hz spectrum must roll off sharply at 50 Hz bin {sub_peak_bin} (got {} vs peak {bass_peak_val})",
        bass_bins[sub_peak_bin]
    );
}

#[test]
fn test_m41_1_lufs_strict_playback_gate_and_rewind_or_explicit_reset() {
    let mut rt = WasmAudioRuntime::new(SR);
    let script = "\
bpm: 120
automix: off
lead = PolySynth(waveform: #saw, cutoff: 3000hz, sustain: 0.9, gain: 0.55)
mix {
    lead   0db
    master 0db
}
#a 2bars {
    lead [<C4 E4 G4>:8]
}
song {
    #a
}
";
    let _summary = rt
        .load_script_quantized(script, 0.0)
        .expect("load LUFS script");

    // 1. Stopped calibration tone & audition notes MUST NOT integrate into BS.1770-4 song LUFS!
    rt.set_playing(false);
    rt.set_calibration_test_tone(true, 1_000.0, -6.0);
    assert!(rt.play_note("C4", 1.0, "lead", 0.95));
    for _ in 0..400 {
        assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
    }
    assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);
    assert_eq!(
        rt.telemetry_f32_slice()[TELEM_IDX_INTEGRATED_LUFS],
        LUFS_SILENCE_FLOOR,
        "stopped audition / test tone must never pollute BS.1770-4 integrated LUFS"
    );
    rt.set_calibration_test_tone(false, 1_000.0, -12.0);

    // 2. Active playback integrates real BS.1770-4 loudness
    rt.set_playing(true);
    for _ in 0..400 {
        assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
    }
    assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);
    let active_lufs = rt.telemetry_f32_slice()[TELEM_IDX_INTEGRATED_LUFS];
    assert!(
        active_lufs > -30.0,
        "active playback must populate integrated LUFS > -30, got {active_lufs}"
    );

    // 3. Rewinding via `seek_to_beat_warm(0.0, 0.0)` auto-resets integrated LUFS to -70.0
    rt.seek_to_beat_warm(0.0, 0.0);
    assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);
    assert_eq!(
        rt.telemetry_f32_slice()[TELEM_IDX_INTEGRATED_LUFS],
        LUFS_SILENCE_FLOOR,
        "rewinding to beat 0.0 must auto-reset integrated LUFS"
    );

    // 4. Explicit `reset_loudness_meter()` also resets integrated LUFS with (0, 0) allocs
    for _ in 0..400 {
        assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
    }
    assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);
    assert!(rt.telemetry_f32_slice()[TELEM_IDX_INTEGRATED_LUFS] > -30.0);

    let ((), allocs, deallocs) = measure_allocs(|| rt.reset_loudness_meter());
    assert_eq!((allocs, deallocs), (0, 0));
    assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);
    assert_eq!(
        rt.telemetry_f32_slice()[TELEM_IDX_INTEGRATED_LUFS],
        LUFS_SILENCE_FLOOR
    );

    // 5. Cross-track seam: `set_node_parameter("master", "reset_loudness_meter", 1.0)` & `"__vibe_loudness__"`
    for _ in 0..400 {
        assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
    }
    assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);
    assert!(rt.telemetry_f32_slice()[TELEM_IDX_INTEGRATED_LUFS] > -30.0);
    let (handled_master, m_allocs, m_deallocs) =
        measure_allocs(|| rt.set_node_parameter("master", "reset_loudness_meter", 1.0));
    assert!(handled_master);
    assert_eq!((m_allocs, m_deallocs), (0, 0));
    assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);
    assert_eq!(
        rt.telemetry_f32_slice()[TELEM_IDX_INTEGRATED_LUFS],
        LUFS_SILENCE_FLOOR
    );
    assert!(rt.set_node_parameter("__vibe_loudness__", "reset_loudness_meter", 1.0));
}

#[test]
fn test_m41_1_non_mutating_preview_sample_and_track_scoped_note_off() {
    let mut rt = WasmAudioRuntime::new(SR);
    let short_pcm: Vec<f32> = (0..24_000)
        .map(|i| (core::f32::consts::TAU * 440.0 * (i as f32 / SR)).sin() * 0.7)
        .collect();
    // 5.5 s sample to verify 4.0 s cap
    let long_pcm: Vec<f32> = (0..(5.5 * SR) as usize)
        .map(|i| (core::f32::consts::TAU * 660.0 * (i as f32 / SR)).sin() * 0.7)
        .collect();
    assert!(rt.register_sample_pcm("drum_break_120bpm.wav", &short_pcm, SR, 1));
    assert!(rt.register_sample_pcm("loop_a.wav", &short_pcm, SR, 1));
    assert!(rt.register_sample_pcm("long_stem.wav", &long_pcm, SR, 1));

    let script = "\
bpm: 120
automix: off
brk = Sample(\"drum_break_120bpm.wav\", cutoff: 1100hz, res: 0.65, pitch: -5, start: 0.25, end: 0.5).slice(16)
lead = PolySynth(waveform: #saw, cutoff: 8000hz, attack: 0.002, sustain: 1.0, release: 0.01, gain: 0.5)
pad  = PolySynth(waveform: #sine, cutoff: 2000hz, attack: 0.002, sustain: 1.0, release: 0.01, gain: 0.5)
mix {
    brk    0db
    lead   0db
    pad    0db
    master 0db
}
#a 1bar {
    lead [_ _ _ _]
}
song {
    #a
}
";
    let _summary = rt
        .load_script_quantized(script, 0.0)
        .expect("load preview/note_off script");
    rt.set_playing(false);

    // Measure `brk` Sampler live output BEFORE `preview_sample("drum_break_120bpm.wav", 4.0)`
    assert!(rt.play_note("C2", 0.25, "brk", 0.9));
    let mut brk_before = Vec::with_capacity(512);
    for _ in 0..4 {
        assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
        brk_before.extend_from_slice(rt.planar_left_slice(QUANTUM));
    }
    rt.set_playing(true);
    rt.set_playing(false);
    assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
    assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);

    // 1. `preview_sample` on both the SAME sample ("drum_break_120bpm.wav") and uploaded "loop_a.wav"
    //    plays audibly with (0, 0) RT allocs and ZERO `brk` Sampler mutation!
    assert!(rt.preview_sample("drum_break_120bpm.wav", 4.0));
    assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
    let (ok_prev, p_allocs, p_deallocs) = measure_allocs(|| rt.preview_sample("loop_a.wav", 4.0));
    assert!(ok_prev);
    assert_eq!((p_allocs, p_deallocs), (0, 0));

    assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
    let prev_peak = rt
        .planar_left_slice(QUANTUM)
        .iter()
        .copied()
        .fold(0.0_f32, |a, s| a.max(s.abs()));
    assert!(
        prev_peak > 0.2,
        "preview_sample must render audible preview voice, got {prev_peak}"
    );

    // Triggering a third preview (`long_stem.wav`, 10.0s -> capped to 4.0s) replaces the prior preview cleanly
    assert!(rt.preview_sample("long_stem.wav", 10.0));
    let mut win_660 = Vec::with_capacity(4_096);
    for _ in 0..32 {
        assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
        win_660.extend_from_slice(rt.planar_left_slice(QUANTUM));
    }
    let p660 = goertzel_power(&win_660, SR, 660.0);
    let p440 = goertzel_power(&win_660, SR, 440.0);
    assert!(
        p660 > p440 * 20.0,
        "new preview_sample must replace prior preview voice cleanly (p660={p660}, p440={p440})"
    );
    assert!(!rt.preview_sample("long_stem.wav", f32::NAN));
    assert!(!rt.preview_sample("missing_nonexistent.wav", 2.0));

    // Stop preview cleanly and verify `brk` renders identically (proving ZERO cutoff/res/pitch/start/end mutation!)
    rt.set_playing(true);
    rt.set_playing(false);
    assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
    assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);

    assert!(rt.play_note("C2", 0.25, "brk", 0.9));
    let mut brk_after = Vec::with_capacity(512);
    for _ in 0..4 {
        assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
        brk_after.extend_from_slice(rt.planar_left_slice(QUANTUM));
    }
    let max_brk_diff = brk_before
        .iter()
        .zip(&brk_after)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_brk_diff < 1.0e-3,
        "preview_sample must not mutate live `brk` Sampler DSP params (max diff={max_brk_diff})"
    );
    rt.set_playing(true);
    rt.set_playing(false);
    assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
    assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);

    // 2. Scoped `note_off`: hold C4 (261.63 Hz) on BOTH `lead` (#saw, rich harmonics @ 785/1046 Hz)
    //    and `pad` (#sine, fundamental only), then release ONLY `lead`!
    assert!(rt.play_note("C4", 5.0, "lead", 0.9));
    assert!(rt.play_note("C4", 5.0, "pad", 0.9));
    let mut both_buf = Vec::with_capacity(2_048);
    for _ in 0..16 {
        assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
        both_buf.extend_from_slice(rt.planar_left_slice(QUANTUM));
    }
    let harm_before = goertzel_power(&both_buf, SR, 1046.5);
    assert!(
        harm_before > 1.0e-4,
        "saw lead 4th harmonic must be audible before scoped note_off, got {harm_before}"
    );

    let (released, no_allocs, no_deallocs) = measure_allocs(|| rt.note_off_scoped("C4", "lead"));
    assert!(released);
    assert_eq!((no_allocs, no_deallocs), (0, 0));

    // Advance 32 blocks (~85 ms >> lead's 10 ms release) and inspect spectrum:
    // `lead`'s 1046.5 Hz saw harmonic must decay > 50x while `pad`'s 261.63 Hz sine stays strong!
    for _ in 0..24 {
        assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
    }
    let mut after_buf = Vec::with_capacity(2_048);
    for _ in 0..16 {
        assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
        after_buf.extend_from_slice(rt.planar_left_slice(QUANTUM));
    }
    let harm_after = goertzel_power(&after_buf, SR, 1046.5);
    let fund_after = goertzel_power(&after_buf, SR, 261.63);
    assert!(
        harm_after < harm_before * 0.02,
        "scoped note_off('C4', 'lead') must silence lead saw harmonics (before={harm_before}, after={harm_after})"
    );
    assert!(
        fund_after > 1.0e-3,
        "scoped note_off('C4', 'lead') must NOT kill unrelated `pad` holding C4 (fund_after={fund_after})"
    );
}
