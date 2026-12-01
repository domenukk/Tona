//! `ML.100b` precision and zero-allocation integration suite for `tonband-wasm` telemetry:
//! precomputed 64-bin log-EQ lookup parity, custom `[loop_start_beat, loop_start_beat + len)`
//! `O(log E + K)` active source-span binary search, silent-track EQ FFT isolation, and strict
//! `(allocs == 0, deallocs == 0)` real-time callback safety under `ThreadLocalTrackingAllocator`.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

use tonband_wasm::{
    BINARY_TELEMETRY_F32_LEN, WasmAudioRuntime,
    constants::SPECTRUM_FFT_SCRATCH_LEN,
    telemetry_ext::{
        EQ_LOG_MAX_HZ, EQ_LOG_MIN_HZ, TELEM_ACTIVE_SPAN_STRIDE, TELEM_IDX_ACTIVE_SPAN_COUNT,
        TELEM_OFFSET_ACTIVE_SPANS, TELEM_OFFSET_TRACK_EQ_SPECTRUM, TELEM_TRACK_EQ_SPECTRUM_LEN,
        build_log_eq_bin_table,
    },
};

struct ThreadLocalTrackingAllocator;

thread_local! {
    static TRACK_ALLOCS: Cell<bool> = const { Cell::new(false) };
    static ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
    static DEALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: Delegates directly to `std::alloc::System` and increments thread-local `Cell` counters
// without allocating, locking, or unwinding.
unsafe impl GlobalAlloc for ThreadLocalTrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        TRACK_ALLOCS.with(|flag| {
            if flag.get() {
                ALLOC_COUNT.with(|c| c.set(c.get().saturating_add(1)));
            }
        });
        // SAFETY: Forwarded directly to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        TRACK_ALLOCS.with(|flag| {
            if flag.get() {
                DEALLOC_COUNT.with(|c| c.set(c.get().saturating_add(1)));
            }
        });
        // SAFETY: Forwarded directly to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        TRACK_ALLOCS.with(|flag| {
            if flag.get() {
                ALLOC_COUNT.with(|c| c.set(c.get().saturating_add(1)));
            }
        });
        // SAFETY: Forwarded directly to `System::realloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: ThreadLocalTrackingAllocator = ThreadLocalTrackingAllocator;

fn measure_allocations<R>(f: impl FnOnce() -> R) -> (R, usize, usize) {
    ALLOC_COUNT.with(|c| c.set(0));
    DEALLOC_COUNT.with(|c| c.set(0));
    TRACK_ALLOCS.with(|flag| flag.set(true));
    let out = f();
    TRACK_ALLOCS.with(|flag| flag.set(false));
    let allocs = ALLOC_COUNT.with(Cell::get);
    let deallocs = DEALLOC_COUNT.with(Cell::get);
    (out, allocs, deallocs)
}

const SAMPLE_RATE_HZ: f32 = 48_000.0;
const WORKLET_QUANTUM_FRAMES: usize = 128;
const WARMUP_QUANTA: usize = 16;
const MEASURED_QUANTA: usize = 64;
const SPECTRUM_PARITY_TOL: f32 = 1.0e-6;

#[test]
fn test_ml100b_precomputed_log_eq_table_matches_exact_powf_across_sample_rates() {
    for sample_rate in [44_100.0_f32, 48_000.0, 96_000.0] {
        let spec_len = SPECTRUM_FFT_SCRATCH_LEN;
        let table = build_log_eq_bin_table(sample_rate, spec_len);
        let spectrum: Vec<f32> = (0..spec_len)
            .map(|i| ((i as f32 * 0.137).sin().abs() * 0.8) + 0.01)
            .collect();

        let nyquist = (sample_rate * 0.5).max(EQ_LOG_MIN_HZ * 2.0);
        let max_hz = EQ_LOG_MAX_HZ.min(nyquist);
        let ratio = (max_hz / EQ_LOG_MIN_HZ).max(1.01);
        let bin_hz = nyquist / (spec_len as f32);
        let inv_bins = 1.0_f32 / (TELEM_TRACK_EQ_SPECTRUM_LEN as f32);

        for (idx, entry) in table.iter().enumerate() {
            let f0 = EQ_LOG_MIN_HZ * ratio.powf((idx as f32) * inv_bins);
            let f1 = EQ_LOG_MIN_HZ * ratio.powf(((idx + 1) as f32) * inv_bins);
            let exact_b0 = (f0 / bin_hz).clamp(0.0, (spec_len - 1) as f32);
            let exact_b1 = (f1 / bin_hz).clamp(exact_b0, (spec_len - 1) as f32);
            let b0 = exact_b0.floor() as usize;
            let b1 = exact_b1.ceil() as usize;
            let ref_mag = if b0 == b1 || b1 <= b0 + 1 {
                let frac = exact_b0 - (b0 as f32);
                let v0 = spectrum[b0];
                let v1 = spectrum[(b0 + 1).min(spec_len - 1)];
                v0 + (v1 - v0) * frac
            } else {
                spectrum[b0..=b1.min(spec_len - 1)]
                    .iter()
                    .copied()
                    .fold(0.0_f32, f32::max)
            };

            let tb0 = usize::from(entry.b0);
            let got_mag = if entry.interpolate {
                let v0 = spectrum[tb0];
                let v1 = spectrum[(tb0 + 1).min(spec_len - 1)];
                v0 + (v1 - v0) * entry.frac
            } else {
                spectrum[tb0..=usize::from(entry.b1).min(spec_len - 1)]
                    .iter()
                    .copied()
                    .fold(0.0_f32, f32::max)
            };
            assert!(
                (got_mag - ref_mag).abs() <= SPECTRUM_PARITY_TOL,
                "sr={sample_rate} bin={idx}: got={got_mag} vs ref={ref_mag}"
            );
        }
    }
}

#[test]
fn test_ml100b_active_source_spans_honor_custom_mid_song_loop_and_binary_search() {
    let script = concat!(
        "bpm: 120\n",
        "lead = PolySynth(waveform: #saw, cutoff: 1800hz)\n",
        "#sec_a 1bar {\n",
        "    lead [C4 D4 E4 F4]\n",
        "}\n",
        "#sec_b 1bar {\n",
        "    lead [G4 A4 B4 C5]\n",
        "}\n",
        "song {\n",
        "    #sec_a\n",
        "    #sec_b\n",
        "}\n",
    );
    let c4_offset = script.find("C4").expect("C4 token in #sec_a");
    let c4_end = c4_offset + 2;
    let f4_end = script.find("F4").expect("F4 token in #sec_a") + 2;
    let g4_offset = script.find("G4").expect("G4 token in #sec_b");
    let g4_end = g4_offset + 2;
    let a4_offset = script.find("A4").expect("A4 token in #sec_b");
    let a4_end = a4_offset + 2;
    let c5_end = script.find("C5").expect("C5 token in #sec_b") + 2;

    let read_spans = |rt: &mut WasmAudioRuntime, probe_beat: f64| -> Vec<(usize, usize, f32)> {
        rt.seek_to_beat_warm(probe_beat, 0.0);
        assert_eq!(
            rt.render_planar_in_place(WORKLET_QUANTUM_FRAMES),
            WORKLET_QUANTUM_FRAMES
        );
        assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);
        let telem = rt.telemetry_f32_slice();
        let span_count = telem[TELEM_IDX_ACTIVE_SPAN_COUNT] as usize;
        (0..span_count)
            .map(|i| {
                let base = TELEM_OFFSET_ACTIVE_SPANS + i * TELEM_ACTIVE_SPAN_STRIDE;
                (
                    telem[base] as usize,
                    telem[base + 1] as usize,
                    telem[base + 2],
                )
            })
            .collect()
    };

    let mut rt = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
    rt.load_script_quantized(script, 0.0)
        .expect("script must compile");
    rt.set_playing(true);

    // Restrict active loop window to bar 2 (`[4.0, 8.0)`):
    // 1. Pre-loop lead-in at `cur_beat == 0.1` (captured at play-in position before `loop_start`)
    // must match `current_beat() == 0.1` linearly and highlight `C4` in `#sec_a` (never `G4`).
    rt.set_loop(4.0, 4.0);
    rt.seek_to_beat_warm(0.1, 0.0);
    assert!((rt.current_beat() - 0.1).abs() < 1.0e-6);
    assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);
    let intro_telem = rt.telemetry_f32_slice();
    let intro_count = intro_telem[TELEM_IDX_ACTIVE_SPAN_COUNT] as usize;
    let intro_spans: Vec<(usize, usize, f32)> = (0..intro_count)
        .map(|i| {
            let base = TELEM_OFFSET_ACTIVE_SPANS + i * TELEM_ACTIVE_SPAN_STRIDE;
            (
                intro_telem[base] as usize,
                intro_telem[base + 1] as usize,
                intro_telem[base + 2],
            )
        })
        .collect();
    assert!(
        intro_spans
            .iter()
            .any(|&(sb, eb, until)| sb == c4_offset && eb == c4_end && until > 0.1),
        "lead-in beat 0.1 must highlight C4 [{c4_offset}..{c4_end}): {intro_spans:?}"
    );
    assert!(
        intro_spans
            .iter()
            .all(|&(sb, eb, _)| !(sb >= g4_offset && eb <= c5_end)),
        "lead-in beat 0.1 leaked #sec_b note span before loop start: {intro_spans:?}"
    );

    // 2. Inside `[4.0, 8.0)` and after wrap (`8.1 -> 4.1`), highlight `G4` without `#sec_a` leakage.
    for probe_beat in [4.1_f64, 8.1_f64] {
        let spans = read_spans(&mut rt, probe_beat);
        assert!(
            spans
                .iter()
                .any(|&(sb, eb, until)| sb == g4_offset && eb == g4_end && until > 4.1),
            "probe_beat={probe_beat}: expected G4 [{g4_offset}..{g4_end}) in {spans:?}"
        );
        assert!(
            spans
                .iter()
                .all(|&(sb, eb, _)| !(sb >= c4_offset && eb <= f4_end)),
            "probe_beat={probe_beat}: leaked #sec_a note span into [4, 8) loop: {spans:?}"
        );
    }

    // 3. When `loop_enabled == false` while `loop_length_beats == 4.0` remains cached (`set_loop(0, 2048)`),
    // linear playback at beat `4.3` must highlight `A4` (`4.25..4.475`) instead of wrapping to `0.3` (`D4`).
    rt.set_loop(0.0, 2048.0);
    assert!(!rt.loop_enabled());
    let linear_spans = read_spans(&mut rt, 4.3);
    assert!(
        linear_spans
            .iter()
            .any(|&(sb, eb, until)| sb == a4_offset && eb == a4_end && until > 4.3),
        "linear beat 4.3 with loop disabled must highlight A4 [{a4_offset}..{a4_end}): {linear_spans:?}"
    );
    assert!(
        linear_spans
            .iter()
            .all(|&(sb, eb, _)| !(sb >= c4_offset && eb <= f4_end)),
        "linear beat 4.3 with loop disabled wrapped back into #sec_a: {linear_spans:?}"
    );
}

#[test]
fn test_ml100b_silent_selected_track_eq_fft_stays_silent_while_other_track_plays() {
    let script = concat!(
        "bpm: 120\n",
        "loud = PolySynth(waveform: #saw, cutoff: 2400hz)\n",
        "quiet = PolySynth(waveform: #sine, cutoff: 800hz)\n",
        "#a 2bars {\n",
        "    loud [C4 E4 G4 B4 C4 E4 G4 B4]\n",
        "    quiet [_ _ _ _ _ _ _ _]\n",
        "}\n",
        "song {\n",
        "    #a\n",
        "}\n",
    );
    let mut rt = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
    rt.load_script_quantized(script, 0.0)
        .expect("script must compile");
    rt.set_playing(true);

    // Select the silent `quiet` track and advance >512 samples to fill the EQ ring.
    assert!(rt.set_selected_telemetry_track("quiet"));
    for _ in 0..8 {
        rt.render_planar_in_place(WORKLET_QUANTUM_FRAMES);
    }
    rt.capture_telemetry_in_place();
    let quiet_eq_max = rt.telemetry_f32_slice()[TELEM_OFFSET_TRACK_EQ_SPECTRUM
        ..TELEM_OFFSET_TRACK_EQ_SPECTRUM + TELEM_TRACK_EQ_SPECTRUM_LEN]
        .iter()
        .copied()
        .fold(0.0_f32, f32::max);
    assert_eq!(
        quiet_eq_max, 0.0,
        "silent track EQ FFT must not leak master mix energy (got {quiet_eq_max})"
    );

    // Switch to the active `loud` track and verify its post-EQ FFT lights up cleanly.
    assert!(rt.set_selected_telemetry_track("loud"));
    for _ in 0..8 {
        rt.render_planar_in_place(WORKLET_QUANTUM_FRAMES);
    }
    rt.capture_telemetry_in_place();
    let loud_eq_max = rt.telemetry_f32_slice()[TELEM_OFFSET_TRACK_EQ_SPECTRUM
        ..TELEM_OFFSET_TRACK_EQ_SPECTRUM + TELEM_TRACK_EQ_SPECTRUM_LEN]
        .iter()
        .copied()
        .fold(0.0_f32, f32::max);
    assert!(
        loud_eq_max > 0.05,
        "active track EQ FFT must register real energy (got {loud_eq_max})"
    );
}

#[test]
fn test_ml100b_steady_state_render_and_extended_telemetry_allocate_zero_bytes() {
    let script = concat!(
        "bpm: 128\n",
        "sub = PolySynth(waveform: #saw, cutoff: 420hz).eq(low: 2db).compressor(ratio: 4)\n",
        "lead = PolySynth(waveform: #square, cutoff: 1800hz).reverb(mix: 0.2)\n",
        "lfo1 = Lfo(rate: 2hz, depth: 0.35)\n",
        "lfo1 -> lead.cutoff\n",
        "#loop 2bars {\n",
        "    sub [C2 _ C2 G1 C2 _ Eb2 F2]\n",
        "    lead [C4 Eb4 G4 Bb4 C5 Bb4 G4 Eb4]\n",
        "}\n",
        "song {\n",
        "    #loop\n",
        "}\n",
    );
    let mut rt = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
    rt.load_script_quantized(script, 0.0)
        .expect("script must compile");
    rt.set_playing(true);
    rt.set_loop(0.0, 4.0);
    assert!(rt.set_selected_telemetry_track("sub"));

    for _ in 0..WARMUP_QUANTA {
        rt.render_planar_in_place(WORKLET_QUANTUM_FRAMES);
        rt.capture_telemetry_in_place();
    }

    let ((), allocs, deallocs) = measure_allocations(|| {
        for step in 0..MEASURED_QUANTA {
            if step == MEASURED_QUANTA / 2 {
                rt.set_selected_telemetry_track("lead");
            }
            let rendered = rt.render_planar_in_place(WORKLET_QUANTUM_FRAMES);
            assert_eq!(rendered, WORKLET_QUANTUM_FRAMES);
            let len = rt.capture_telemetry_in_place();
            assert_eq!(len, BINARY_TELEMETRY_F32_LEN);
        }
    });
    assert_eq!(
        (allocs, deallocs),
        (0, 0),
        "steady-state worklet render + 768-float telemetry must perform 0 heap allocs/deallocs"
    );
}
