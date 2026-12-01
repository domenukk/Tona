//! Integration verification suite for `M1.6` (`AudioTelemetryAnalyzer` / `RealtimeTelemetry`)
//! and `M1.7` (`SampleTransportClock`, `MetronomeClickGenerator`, and pre-roll count-in).

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    f32::consts::TAU,
};

use tonband::{
    AudioTelemetryAnalyzer, METRONOME_BEAT_FREQ_HZ, METRONOME_DOWNBEAT_FREQ_HZ,
    MetronomeClickGenerator, SampleTransportClock, TELEMETRY_FFT_SIZE, TELEMETRY_SILENCE_FLOOR_DB,
    TELEMETRY_SPECTRUM_BINS, TrackAudioSlice, compute_buffer_budget_ns, compute_cpu_load_percent,
    frequency_to_spectrum_bin,
};

std::thread_local! {
    static RT_GUARD_DEPTH: Cell<u32> = const { Cell::new(0) };
}

struct RtAuditAllocator;

// SAFETY: Delegates directly to `std::alloc::System` after checking thread-local real-time guard depth.
unsafe impl GlobalAlloc for RtAuditAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if RT_GUARD_DEPTH.with(Cell::get) > 0 && !std::thread::panicking() {
            RT_GUARD_DEPTH.with(|c| c.set(0));
            panic!("Heap allocation detected inside real-time audio hot path!");
        }
        // SAFETY: Forwards valid `layout` to the system allocator.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if RT_GUARD_DEPTH.with(Cell::get) > 0 && !std::thread::panicking() {
            RT_GUARD_DEPTH.with(|c| c.set(0));
            panic!("Heap deallocation detected inside real-time audio hot path!");
        }
        // SAFETY: Forwards valid `ptr` and `layout` to the system allocator.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static RT_AUDIT_ALLOCATOR: RtAuditAllocator = RtAuditAllocator;

struct RealTimeGuard;

impl RealTimeGuard {
    fn new() -> Self {
        RT_GUARD_DEPTH.with(|c| c.set(c.get().saturating_add(1)));
        Self
    }
}

impl Drop for RealTimeGuard {
    fn drop(&mut self) {
        RT_GUARD_DEPTH.with(|c| c.set(c.get().saturating_sub(1)));
    }
}

const SAMPLE_RATE: f32 = 48_000.0;

fn generate_sine_wave(freq_hz: f32, amplitude: f32, sample_rate: f32, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|n| amplitude * ((TAU * freq_hz * (n as f32)) / sample_rate).sin())
        .collect()
}

/// Estimates the dominant frequency in Hz of a sinusoidal segment by measuring mean zero-crossing period.
fn estimate_zero_crossing_freq_hz(samples: &[f32], sample_rate: f32) -> f32 {
    let mut crossings = Vec::new();
    for i in 1..samples.len() {
        let prev = samples[i - 1];
        let curr = samples[i];
        // Rising zero crossing
        if prev <= 0.0 && curr > 0.0 {
            let frac = if (curr - prev).abs() > 1.0e-9 {
                (-prev) / (curr - prev)
            } else {
                0.0
            };
            crossings.push((i - 1) as f32 + frac);
        }
    }
    assert!(
        crossings.len() >= 4,
        "Expected at least 4 rising zero crossings to estimate frequency, got {}",
        crossings.len()
    );
    let first = crossings[0];
    let last = crossings[crossings.len() - 1];
    let periods = (crossings.len() - 1) as f32;
    let avg_period_samples = (last - first) / periods;
    sample_rate / avg_period_samples
}

#[test]
fn test_m1_6_1khz_sine_peak_rms_lufs_and_64_bin_spectrum_and_mute_drop() {
    let mut analyzer = AudioTelemetryAnalyzer::new(SAMPLE_RATE, 4);

    // Full-scale (0.0 dBFS peak, -3.0103 dBFS RMS) 1000 Hz sine on Track 0 and Master,
    // and -6.0206 dBFS (amplitude 0.5, -9.0309 dBFS RMS) 1000 Hz sine on Track 1.
    let sine_1khz_full = generate_sine_wave(1000.0, 1.0, SAMPLE_RATE, TELEMETRY_FFT_SIZE);
    let sine_1khz_half = generate_sine_wave(1000.0, 0.5, SAMPLE_RATE, TELEMETRY_FFT_SIZE);
    let silent_buf = vec![0.0_f32; TELEMETRY_FFT_SIZE];

    let tracks = [
        TrackAudioSlice::mono(&sine_1khz_full),
        TrackAudioSlice::mono(&sine_1khz_half),
    ];

    let budget_ns = compute_buffer_budget_ns(TELEMETRY_FFT_SIZE, SAMPLE_RATE);
    let process_ns = budget_ns / 4; // 25.0% expected CPU load

    // Verify zero heap allocations inside `analyze_block_with_budget`
    let frame = {
        let _rt_guard = RealTimeGuard::new();
        analyzer.analyze_block_with_budget(
            &tracks,
            &sine_1khz_full,
            &sine_1khz_full,
            process_ns,
            budget_ns,
        )
    }
    .clone();

    // 1. Verify analytical Peak and RMS within ±0.5 dB
    let expected_full_peak_db = 0.0_f32;
    let expected_full_rms_db = -3.0103_f32;
    let expected_half_peak_db = -6.0206_f32;
    let expected_half_rms_db = -9.0309_f32;

    let track0 = frame.track_meter(0).expect("track 0 meter present");
    assert!(
        (track0.peak_db - expected_full_peak_db).abs() <= 0.5,
        "Track 0 peak_db {} not within ±0.5 dB of {}",
        track0.peak_db,
        expected_full_peak_db
    );
    assert!(
        (track0.rms_db - expected_full_rms_db).abs() <= 0.5,
        "Track 0 rms_db {} not within ±0.5 dB of {}",
        track0.rms_db,
        expected_full_rms_db
    );

    let track1 = frame.track_meter(1).expect("track 1 meter present");
    assert!(
        (track1.peak_db - expected_half_peak_db).abs() <= 0.5,
        "Track 1 peak_db {} not within ±0.5 dB of {}",
        track1.peak_db,
        expected_half_peak_db
    );
    assert!(
        (track1.rms_db - expected_half_rms_db).abs() <= 0.5,
        "Track 1 rms_db {} not within ±0.5 dB of {}",
        track1.rms_db,
        expected_half_rms_db
    );

    assert!(
        (frame.peak_db - expected_full_peak_db).abs() <= 0.5,
        "Master peak_db {} not within ±0.5 dB of {}",
        frame.peak_db,
        expected_full_peak_db
    );
    assert!(
        (frame.rms_db - expected_full_rms_db).abs() <= 0.5,
        "Master rms_db {} not within ±0.5 dB of {}",
        frame.rms_db,
        expected_full_rms_db
    );

    // 2. Verify K-weighted short-term LUFS is active and within BS.1770 stereo full-scale 1 kHz range (~0.0 LUFS)
    assert!(
        frame.short_term_lufs > -2.0 && frame.short_term_lufs < 2.0,
        "Expected stereo full-scale 1 kHz short_term_lufs near 0.0 LUFS, got {}",
        frame.short_term_lufs
    );

    // 3. Verify 64-bin log-spaced (20 Hz..20 kHz) Hann-windowed FFT spectrum peaks at the 1000 Hz bin
    //    above all non-adjacent bins by > 20 dB.
    let target_bin = frequency_to_spectrum_bin(1000.0);
    let (dominant_bin, dominant_db) = frame.dominant_spectrum_bin();
    assert_eq!(
        dominant_bin, target_bin,
        "Dominant spectrum bin {dominant_bin} did not match 1000 Hz bin {target_bin}"
    );
    let target_bin_db = frame.spectrum_db[target_bin];
    assert!(
        (target_bin_db - dominant_db).abs() < 1.0e-4,
        "Target bin dB {target_bin_db} should equal dominant bin dB {dominant_db}"
    );

    for (bin_idx, &bin_db) in frame.spectrum_db.iter().enumerate() {
        if bin_idx.abs_diff(target_bin) > 1 {
            let separation_db = target_bin_db - bin_db;
            assert!(
                separation_db > 20.0,
                "1000 Hz bin {target_bin} ({target_bin_db:.2} dBFS) must exceed non-adjacent bin {bin_idx} ({bin_db:.2} dBFS) by > 20 dB (got {separation_db:.2} dB)"
            );
        }
    }

    // 4. Verify CPU load percentage calculation
    let expected_cpu = compute_cpu_load_percent(process_ns, budget_ns);
    assert!(
        (frame.cpu_load_percent - 25.0).abs() < 0.01
            && (frame.cpu_load_percent - expected_cpu).abs() < 1.0e-5,
        "Expected CPU load ~25.0%, got {}",
        frame.cpu_load_percent
    );

    // 5. Mute Track 0 and verify its track meter drops to <= -96.0 dBFS within 2 frames
    let muted_tracks = [
        TrackAudioSlice::mono(&silent_buf[..512]),
        TrackAudioSlice::mono(&sine_1khz_half[..512]),
    ];
    for frame_num in 1..=2 {
        let muted_frame = {
            let _rt_guard = RealTimeGuard::new();
            analyzer.analyze_block(
                &muted_tracks,
                &sine_1khz_half[..512],
                &sine_1khz_half[..512],
                500_000,
            )
        };
        let muted_t0 = muted_frame.track_meter(0).expect("track 0 meter present");
        assert!(
            muted_t0.peak_db <= -96.0 && muted_t0.rms_db <= -96.0,
            "Frame {frame_num}: Muted track 0 meter did not drop to <= -96.0 dBFS (peak={}, rms={})",
            muted_t0.peak_db,
            muted_t0.rms_db
        );
        assert_eq!(muted_t0.peak_db, TELEMETRY_SILENCE_FLOOR_DB);
    }
    assert_eq!(frame.spectrum_db.len(), TELEMETRY_SPECTRUM_BINS);
}

#[test]
fn test_m1_7_sample_transport_clock_4_4_and_7_8_at_120_bpm() {
    // 1. Test 4/4 meter at 120 BPM, 48 kHz (1 quarter beat = 24,000 samples, 1 sixteenth = 6,000 samples)
    let mut clock_4_4 = SampleTransportClock::new(SAMPLE_RATE, 120.0, 4, 4);

    let snap0 = clock_4_4.snapshot();
    assert_eq!(snap0.bar_beat_sixteenth, (1, 1, 1));
    assert_eq!(snap0.format_bar_beat_sixteenth(), "1.1.1");
    assert_eq!(snap0.format_mm_ss_ms(), "00:00.000");
    assert!((snap0.current_beat - 0.0).abs() < 1.0e-9);

    // Advance 1 sixteenth note (6,000 samples = 125 ms = 0.25 beats) -> 1.1.2
    let snap_16th = clock_4_4.advance_samples(6_000);
    assert_eq!(snap_16th.bar_beat_sixteenth, (1, 1, 2));
    assert_eq!(snap_16th.format_mm_ss_ms(), "00:00.125");
    assert!((snap_16th.current_beat - 0.25).abs() < 1.0e-9);

    // Seek to Beat 2 (24,000 samples = 500 ms = 1.0 beat) -> 1.2.1
    let snap_beat2 = clock_4_4.seek_sample(24_000);
    assert_eq!(snap_beat2.bar_beat_sixteenth, (1, 2, 1));
    assert_eq!(snap_beat2.format_mm_ss_ms(), "00:00.500");
    assert!((snap_beat2.current_beat - 1.0).abs() < 1.0e-9);

    // Seek to Bar 2, Beat 1 (96,000 samples = 2000 ms = 4.0 beats) -> 2.1.1
    let snap_bar2 = clock_4_4.seek_sample(96_000);
    assert_eq!(snap_bar2.bar_beat_sixteenth, (2, 1, 1));
    assert_eq!(snap_bar2.format_mm_ss_ms(), "00:02.000");

    // Seek to Bar 11, Beat 4, Sixteenth 2 (43.25 beats = 1,038,000 samples = 21.625 s) -> 11.4.2
    let snap_11_4_2 = clock_4_4.seek_sample(1_038_000);
    assert_eq!(snap_11_4_2.bar_beat_sixteenth, (11, 4, 2));
    assert_eq!(snap_11_4_2.format_bar_beat_sixteenth(), "11.4.2");
    assert_eq!(snap_11_4_2.format_mm_ss_ms(), "00:21.625");

    // 2. Test 7/8 meter at 120 BPM, 48 kHz:
    //    Each 8th-note beat is 0.5 quarter notes = 12,000 samples (250 ms).
    //    Each bar has 7 eighth-note beats = 3.5 quarter notes = 84,000 samples (1,750 ms).
    let mut clock_7_8 = SampleTransportClock::new(SAMPLE_RATE, 120.0, 7, 8);
    assert_eq!(
        clock_7_8.evaluate_at_sample(0).bar_beat_sixteenth,
        (1, 1, 1)
    );
    assert_eq!(
        clock_7_8.evaluate_at_sample(6_000).bar_beat_sixteenth,
        (1, 1, 2)
    );
    assert_eq!(
        clock_7_8.evaluate_at_sample(12_000).bar_beat_sixteenth,
        (1, 2, 1)
    );
    assert_eq!(
        clock_7_8.evaluate_at_sample(72_000).bar_beat_sixteenth,
        (1, 7, 1)
    );
    assert_eq!(
        clock_7_8.evaluate_at_sample(78_000).bar_beat_sixteenth,
        (1, 7, 2)
    );
    let bar2_7_8 = clock_7_8.seek_sample(84_000);
    assert_eq!(bar2_7_8.bar_beat_sixteenth, (2, 1, 1));
    assert_eq!(bar2_7_8.format_bar_beat_sixteenth(), "2.1.1");
    assert_eq!(bar2_7_8.format_mm_ss_ms(), "00:01.750");
    assert!((bar2_7_8.current_beat - 3.5).abs() < 1.0e-9);
}

#[test]
fn test_m1_7_metronome_sample_accurate_boundaries_frequencies_and_2_bar_count_in() {
    // 1. Verify sample-accurate click boundaries at 0, 24000, 48000, 72000 (48 kHz, 120 BPM, 4/4)
    let mut metro = MetronomeClickGenerator::new(SAMPLE_RATE, 120.0);
    let total_samples = 96_000; // 1 full bar of 4/4 at 120 BPM (4 beats * 24,000 samples)
    let mut pcm = vec![0.0_f32; total_samples];

    // Render in real-time 512-sample blocks under RealTimeGuard to prove zero allocations
    let mut triggered_events = Vec::new();
    let block_size = 512;
    let mut cursor = 0;
    while cursor < total_samples {
        let end = (cursor + block_size).min(total_samples);
        {
            let _rt_guard = RealTimeGuard::new();
            metro.render_block(cursor as u64, &mut pcm[cursor..end]);
        }
        triggered_events.extend_from_slice(metro.last_block_events());
        cursor = end;
    }

    assert_eq!(
        triggered_events.len(),
        4,
        "Expected exactly 4 click events in 1 bar of 4/4"
    );
    let expected_boundaries = [0_u64, 24_000, 48_000, 72_000];
    for (idx, (&expected_pos, ev)) in expected_boundaries
        .iter()
        .zip(triggered_events.iter())
        .enumerate()
    {
        assert_eq!(
            ev.sample_pos,
            expected_pos,
            "Beat {} click event sample_pos mismatch",
            idx + 1
        );
        assert_eq!(ev.is_downbeat, idx == 0);
        assert_eq!(ev.bar, 1);
        assert_eq!(ev.beat, (idx as u32) + 1);

        // Exact sample boundary must have non-zero immediate attack
        let boundary_idx = expected_pos as usize;
        assert!(
            pcm[boundary_idx].abs() > 0.5,
            "Expected strong click attack at exact sample {boundary_idx}, got {}",
            pcm[boundary_idx]
        );
        if boundary_idx > 0 {
            assert_eq!(
                pcm[boundary_idx - 1],
                0.0,
                "Sample immediately preceding beat boundary ({}) must be silent (0.0)",
                boundary_idx - 1
            );
        }
    }

    // Verify downbeat is accented (higher peak amplitude than normal beat clicks)
    assert!(
        pcm[0].abs() > pcm[24_000].abs(),
        "Downbeat click peak {} should exceed normal beat click peak {}",
        pcm[0].abs(),
        pcm[24_000].abs()
    );

    // Verify synthesized carrier frequencies:
    // Downbeat (after 2 ms pitch-drop transient settles, samples 120..1200) -> 1200 Hz
    let downbeat_freq = estimate_zero_crossing_freq_hz(&pcm[120..1200], SAMPLE_RATE);
    assert!(
        (downbeat_freq - METRONOME_DOWNBEAT_FREQ_HZ).abs() < 15.0,
        "Expected downbeat carrier ~1200 Hz, measured {downbeat_freq:.2} Hz"
    );

    // Normal beats at 24000, 48000, 72000 -> 800 Hz
    for &beat_start in &[24_000_usize, 48_000, 72_000] {
        let beat_freq =
            estimate_zero_crossing_freq_hz(&pcm[beat_start + 48..beat_start + 1200], SAMPLE_RATE);
        assert!(
            (beat_freq - METRONOME_BEAT_FREQ_HZ).abs() < 15.0,
            "Expected beat carrier ~800 Hz at sample {beat_start}, measured {beat_freq:.2} Hz"
        );
    }

    // 2. Verify 2-bar count-in pre-roll (8 beats = 192,000 samples before song Bar 1, Beat 1)
    let mut count_in_metro = MetronomeClickGenerator::new(SAMPLE_RATE, 120.0);
    assert!(count_in_metro.set_count_in_bars(2));
    assert_eq!(count_in_metro.count_in_bars(), 2);
    assert_eq!(count_in_metro.count_in_beats(), 8);
    assert_eq!(count_in_metro.count_in_duration_samples(), 192_000);

    // During count-in (samples 0..192_000), `is_in_count_in` is true and `song_clock_snapshot` is None
    assert!(count_in_metro.is_in_count_in(0));
    assert!(count_in_metro.is_in_count_in(96_000));
    assert!(count_in_metro.is_in_count_in(191_999));
    assert_eq!(count_in_metro.song_sample_pos(0), -192_000);
    assert_eq!(count_in_metro.song_clock_snapshot(96_000), None);

    // At sample 192,000, count-in finishes and song starts at Bar 1, Beat 1 (sample 0)
    assert!(!count_in_metro.is_in_count_in(192_000));
    assert_eq!(count_in_metro.song_sample_pos(192_000), 0);
    let song_start_snap = count_in_metro
        .song_clock_snapshot(192_000)
        .expect("song started after 2-bar count-in");
    assert_eq!(song_start_snap.bar_beat_sixteenth, (1, 1, 1));
    assert_eq!(song_start_snap.sample_pos, 0);

    // Verify click events at count-in bar 1 (0), count-in bar 2 (96_000), and song bar 1 (192_000)
    let mut click_buf = [0.0_f32; 64];
    count_in_metro.render_block(0, &mut click_buf);
    let ev_ci1 = count_in_metro.last_block_events()[0];
    assert!(ev_ci1.is_count_in && ev_ci1.is_downbeat && ev_ci1.bar == 1 && ev_ci1.beat == 1);

    count_in_metro.render_block(96_000, &mut click_buf);
    let ev_ci2 = count_in_metro.last_block_events()[0];
    assert!(ev_ci2.is_count_in && ev_ci2.is_downbeat && ev_ci2.bar == 2 && ev_ci2.beat == 1);

    count_in_metro.render_block(192_000, &mut click_buf);
    let ev_song1 = count_in_metro.last_block_events()[0];
    assert!(
        !ev_song1.is_count_in && ev_song1.is_downbeat && ev_song1.bar == 1 && ev_song1.beat == 1
    );
}

#[test]
fn test_m1_6_streaming_512_sample_blocks_and_serde_roundtrip() {
    let mut analyzer = AudioTelemetryAnalyzer::new(SAMPLE_RATE, 2);
    let total_samples = 4096;
    let sine_1khz = generate_sine_wave(1000.0, 0.8, SAMPLE_RATE, total_samples);
    let target_bin = frequency_to_spectrum_bin(1000.0);

    // Stream in 512-sample real-time callback blocks under RealTimeGuard
    for chunk in sine_1khz.as_chunks::<512>().0 {
        let tracks = [TrackAudioSlice::stereo(chunk, chunk)];
        let _rt_guard = RealTimeGuard::new();
        let frame = analyzer.analyze_block(&tracks, chunk, chunk, 1_200_000);
        let (dom_bin, dom_db) = frame.dominant_spectrum_bin();
        assert_eq!(dom_bin, target_bin);
        for (idx, &db) in frame.spectrum_db.iter().enumerate() {
            if idx.abs_diff(target_bin) > 1 {
                assert!(
                    dom_db - db > 20.0,
                    "Streaming 512-sample block: bin {target_bin} ({dom_db:.2} dB) must exceed non-adjacent bin {idx} ({db:.2} dB) by > 20 dB"
                );
            }
        }
    }

    // Verify JSON serialization round-trip of RealtimeTelemetryFrame (including 64-bin spectrum)
    let latest = analyzer.latest_frame().clone();
    let json = serde_json::to_string(&latest).expect("serialize RealtimeTelemetryFrame");
    let decoded: tonband::RealtimeTelemetry =
        serde_json::from_str(&json).expect("deserialize RealtimeTelemetryFrame");
    assert_eq!(decoded, latest);
}

#[test]
fn test_m1_7_metronome_pitch_drop_gain_db_enable_toggle_and_count_in_variants() {
    let mut metro = MetronomeClickGenerator::new(SAMPLE_RATE, 120.0);
    let mut click_0db = vec![0.0_f32; 2048];
    metro.render_block(0, &mut click_0db);

    // Verify fast pitch-drop transient on bar downbeat:
    // First cycle period (samples 0..60) has higher instantaneous frequency than steady tail (samples 200..1200)
    let early_freq = estimate_zero_crossing_freq_hz(&click_0db[0..220], SAMPLE_RATE);
    let steady_freq = estimate_zero_crossing_freq_hz(&click_0db[200..1200], SAMPLE_RATE);
    assert!(
        early_freq > steady_freq + 10.0,
        "Downbeat click should exhibit initial pitch-drop transient (early={early_freq:.2} Hz, steady={steady_freq:.2} Hz)"
    );

    // Verify independent gain_db (-6.0206 dB scales amplitude by ~0.5)
    metro.set_gain_db(-6.0206);
    let mut click_minus_6db = vec![0.0_f32; 2048];
    metro.render_block(0, &mut click_minus_6db);
    let ratio = click_minus_6db[0] / click_0db[0];
    assert!(
        (ratio - 0.5).abs() < 0.01,
        "Expected -6.02 dB gain ratio ~0.5, got {ratio}"
    );

    // Verify Click toggle (`enabled = false`) produces complete silence
    metro.set_enabled(false);
    let mut muted_click = vec![1.0_f32; 512];
    let events = {
        let _rt_guard = RealTimeGuard::new();
        metro.render_block(0, &mut muted_click)
    };
    assert_eq!(events, 0);
    assert!(muted_click.iter().all(|&s| s == 0.0));

    // Verify 0, 1, 2, and 4 bar count-in sample durations at 120 BPM, 48 kHz, 4/4 (96,000 samples/bar)
    for &(bars, expected_samples) in &[(0_u8, 0_u64), (1, 96_000), (2, 192_000), (4, 384_000)] {
        assert!(metro.set_count_in_bars(bars));
        assert_eq!(metro.count_in_duration_samples(), expected_samples);
    }

    // Verify stereo mixing (`mix_into_stereo`) under RealTimeGuard
    metro.set_enabled(true);
    metro.set_gain_db(0.0);
    metro.set_count_in_bars(0);
    let mut left = vec![0.1_f32; 512];
    let mut right = vec![-0.1_f32; 512];
    let stereo_events = {
        let _rt_guard = RealTimeGuard::new();
        metro.mix_into_stereo(0, &mut left, &mut right)
    };
    assert_eq!(stereo_events, 1);
    assert!((left[0] - 1.1).abs() < 1.0e-5);
    assert!((right[0] - 0.9).abs() < 1.0e-5);
}

#[test]
#[should_panic(expected = "Heap allocation detected inside real-time audio hot path!")]
fn test_rt_audit_allocator_catches_heap_allocation_in_rt_guard() {
    let _rt_guard = RealTimeGuard::new();
    let v = vec![1.0_f32];
    std::hint::black_box(v);
}
