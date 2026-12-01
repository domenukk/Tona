//! `M39.5` Gate R verification suite for `tonband_wasm`:
//! 1. Zero steady-state heap allocations in `render_planar_in_place` + `capture_telemetry_in_place`
//!    for the expanded 768-float binary telemetry buffer.
//! 2. True ITU-R BS.1770-4 K-weighted LUFS (Momentary 400 ms, Short-Term 3 s, Integrated gated)
//!    including K-weighting frequency selectivity (50 Hz vs 1 kHz).
//! 3. True stereo Pearson phase correlation (`+1.0` mono, `-1.0` anti-phase, `~0.0` decorrelated),
//!    never hardcoded `1.0`.
//! 4. Per-track & return (`send_1`/`send_2`) L/R peaks, per-slot compressor GR dB, live modulation
//!    arcs, log-scale per-track post-EQ FFT, and `active_source_spans`.
//! 5. Solo-safe return buses, live `<track>_fx_<n>` duplicate-FX targeting, and live `limiter_ceiling`.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

use tonband_wasm::{
    BINARY_TELEMETRY_F32_LEN, WasmAudioRuntime,
    telemetry_ext::{
        LUFS_SILENCE_FLOOR, TELEM_ACTIVE_SPAN_STRIDE, TELEM_IDX_ACTIVE_SPAN_COUNT,
        TELEM_IDX_COMP_GR_COUNT, TELEM_IDX_INTEGRATED_LUFS, TELEM_IDX_MOD_ARC_COUNT,
        TELEM_IDX_MOMENTARY_LUFS, TELEM_IDX_PHASE_CORRELATION, TELEM_IDX_SHORT_TERM_LUFS,
        TELEM_IDX_TRACK_METER_COUNT, TELEM_OFFSET_ACTIVE_SPANS, TELEM_OFFSET_COMP_GR,
        TELEM_OFFSET_TRACK_EQ_SPECTRUM, TELEM_OFFSET_TRACK_PEAKS, TELEM_TRACK_EQ_SPECTRUM_LEN,
        TELEM_TRACK_PEAK_STRIDE, TelemetryManifestDto,
    },
};

struct M395TrackingAllocator;

thread_local! {
    static TRACK_STATE: Cell<(bool, u64, u64)> = const { Cell::new((false, 0, 0)) };
}

// SAFETY: Delegates directly to `std::alloc::System` while tracking thread-local allocation counts.
unsafe impl GlobalAlloc for M395TrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ignored = TRACK_STATE.try_with(|cell| {
            let (enabled, allocs, deallocs) = cell.get();
            if enabled {
                cell.set((true, allocs + 1, deallocs));
            }
        });
        // SAFETY: Forwards exact `layout` invariant to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let _ignored = TRACK_STATE.try_with(|cell| {
            let (enabled, allocs, deallocs) = cell.get();
            if enabled {
                cell.set((true, allocs, deallocs + 1));
            }
        });
        // SAFETY: Forwards exact `(ptr, layout)` invariants to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ignored = TRACK_STATE.try_with(|cell| {
            let (enabled, allocs, deallocs) = cell.get();
            if enabled {
                cell.set((true, allocs + 1, deallocs + 1));
            }
        });
        // SAFETY: Forwards exact `(ptr, layout, new_size)` invariants to `System::realloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: M395TrackingAllocator = M395TrackingAllocator;

fn measure_allocs<F: FnOnce() -> R, R>(f: F) -> (R, u64, u64) {
    TRACK_STATE.with(|c| c.set((true, 0, 0)));
    let res = f();
    let (_, allocs, deallocs) = TRACK_STATE.with(|c| {
        let snap = c.get();
        c.set((false, 0, 0));
        snap
    });
    (res, allocs, deallocs)
}

const SAMPLE_RATE: f32 = 48_000.0;
const QUANTUM: usize = 128;

#[test]
fn test_m39_5_binary_telemetry_zero_allocs_tracks_returns_gr_mod_eq_fft_and_spans() {
    let mut rt = WasmAudioRuntime::new(SAMPLE_RATE);
    let script = "\
bpm: 120
automix: off
send_1 = Reverb(room: 0.85, mix: 1.0)
send_2 = Delay(time: 0.25, feedback: 0.45, mix: 1.0)
lead = PolySynth(waveform: #saw, cutoff: 1800hz).eq(low_freq: 120hz, low_gain: 3db).compress(thresh: -24db, ratio: 6)
bass = PolySynth(waveform: #saw, cutoff: 600hz)
Lfo(rate: 2hz) * 0.4 -> lead.cutoff
mix {
    lead  0db  send_1: -6db
    bass  -3db send_2: -9db
    send_1 0db
    send_2 0db
    master 0db
}
#main 2bars {
    lead [C4:8]
    bass [C2:8]
}
";
    let summary = rt.load_script(script).expect("script must compile");
    assert!(summary.contains("\"ok\":true"));

    let manifest_json = rt.telemetry_manifest_json();
    let manifest: TelemetryManifestDto =
        serde_json::from_str(&manifest_json).expect("valid telemetry manifest JSON");
    assert!(
        manifest.track_ids.iter().any(|t| t == "lead"),
        "manifest must list lead: {:?}",
        manifest.track_ids
    );
    assert!(
        manifest.track_ids.iter().any(|t| t == "send_1"),
        "manifest must list send_1 return bus: {:?}",
        manifest.track_ids
    );
    assert!(
        !manifest.compressor_slots.is_empty(),
        "manifest must discover compressor/limiter slots"
    );
    assert!(
        !manifest.mod_routes.is_empty(),
        "manifest must discover LFO modulation routes"
    );
    assert!(rt.set_selected_telemetry_track("lead"));

    rt.set_playing(true);
    // Warm up > 0.5 s so K-weighted momentary LUFS, EQ FFT ring, and compressor GR engage
    for _ in 0..220 {
        assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
    }
    assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);

    // Steady-state zero-allocation Gate R assertion over 64 audio quanta + telemetry captures
    let ((), allocs, deallocs) = measure_allocs(|| {
        for q in 0..64 {
            assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
            if q % 6 == 0 {
                assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);
            }
        }
    });
    assert_eq!(
        allocs, 0,
        "RT render + binary telemetry must allocate 0 bytes"
    );
    assert_eq!(
        deallocs, 0,
        "RT render + binary telemetry must deallocate 0 bytes"
    );

    let telem = rt.telemetry_f32_slice();
    assert_eq!(telem.len(), BINARY_TELEMETRY_F32_LEN);
    assert!(
        telem[TELEM_IDX_MOMENTARY_LUFS] > LUFS_SILENCE_FLOOR + 1.0,
        "momentary LUFS must rise above silence floor after >400ms, got {}",
        telem[TELEM_IDX_MOMENTARY_LUFS]
    );
    assert!(
        telem[TELEM_IDX_INTEGRATED_LUFS] > LUFS_SILENCE_FLOOR + 1.0,
        "integrated LUFS must rise above silence floor, got {}",
        telem[TELEM_IDX_INTEGRATED_LUFS]
    );
    let track_count = telem[TELEM_IDX_TRACK_METER_COUNT] as usize;
    assert_eq!(track_count, manifest.track_ids.len());
    let lead_idx = manifest
        .track_ids
        .iter()
        .position(|t| t == "lead")
        .expect("lead slot");
    let lead_base = TELEM_OFFSET_TRACK_PEAKS + lead_idx * TELEM_TRACK_PEAK_STRIDE;
    assert!(
        telem[lead_base].max(telem[lead_base + 1]) > 0.001,
        "lead per-track meter must show live signal, got L={} R={}",
        telem[lead_base],
        telem[lead_base + 1]
    );
    let comp_count = telem[TELEM_IDX_COMP_GR_COUNT] as usize;
    assert!(comp_count >= 1, "expected compressor slot count >= 1");
    let any_comp_gr = (0..comp_count).any(|i| telem[TELEM_OFFSET_COMP_GR + i] > 0.0);
    assert!(
        any_comp_gr,
        "compressor/limiter GR dB must register compression on loud saw signal"
    );
    assert!(
        telem[TELEM_IDX_MOD_ARC_COUNT] >= 1.0,
        "expected >= 1 active modulation arc"
    );
    let eq_bins = &telem[TELEM_OFFSET_TRACK_EQ_SPECTRUM
        ..TELEM_OFFSET_TRACK_EQ_SPECTRUM + TELEM_TRACK_EQ_SPECTRUM_LEN];
    assert!(
        eq_bins.iter().any(|&v| v > 0.05),
        "log-scale per-track EQ FFT must show active energy"
    );
    let span_count = telem[TELEM_IDX_ACTIVE_SPAN_COUNT] as usize;
    assert!(
        span_count >= 1,
        "active_source_spans must report active note spans while playing"
    );
    let sb = telem[TELEM_OFFSET_ACTIVE_SPANS];
    let eb = telem[TELEM_OFFSET_ACTIVE_SPANS + 1];
    assert!(
        eb > sb,
        "active source span must have end_byte ({eb}) > start_byte ({sb})"
    );
    assert_eq!(TELEM_ACTIVE_SPAN_STRIDE, 3);
}

#[test]
fn test_m39_5_bs1770_k_weighting_and_real_phase_correlation() {
    // 1. K-weighting must read lower LUFS at 50 Hz than at 1000 Hz for identical amplitude
    let measure_sine_lufs = |freq_hz: f32| -> (f32, f32, f32) {
        let mut rt = WasmAudioRuntime::new(SAMPLE_RATE);
        let script = "bpm: 120\nautomix: off\nlead = PolySynth(waveform: #sine)\n";
        let _ok = rt.load_script(script).expect("load");
        rt.set_playing(true);
        rt.set_calibration_test_tone(true, freq_hz, -12.0);
        // Render 3.2 seconds so Momentary (400 ms), Short-Term (3 s), and Integrated all populate
        let total_blocks = ((3.2 * SAMPLE_RATE) as usize) / QUANTUM;
        let mut left = [0.0_f32; QUANTUM];
        let mut right = [0.0_f32; QUANTUM];
        for _ in 0..total_blocks {
            assert_eq!(rt.render_planar_block(&mut left, &mut right), QUANTUM);
        }
        assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);
        let t = rt.telemetry_f32_slice();
        (
            t[TELEM_IDX_MOMENTARY_LUFS],
            t[TELEM_IDX_SHORT_TERM_LUFS],
            t[TELEM_IDX_INTEGRATED_LUFS],
        )
    };

    let (m_50, s_50, i_50) = measure_sine_lufs(50.0);
    let (m_1k, s_1k, i_1k) = measure_sine_lufs(1_000.0);
    assert!(
        m_1k - m_50 > 1.5,
        "BS.1770-4 K-weighting must attenuate 50 Hz vs 1 kHz (m_50={m_50}, m_1k={m_1k})"
    );
    assert!(
        s_50 > LUFS_SILENCE_FLOOR + 1.0 && s_1k > LUFS_SILENCE_FLOOR + 1.0,
        "3s short-term LUFS must populate after 3.2 s (s_50={s_50}, s_1k={s_1k})"
    );
    assert!(
        i_1k - i_50 > 1.5,
        "integrated K-weighted LUFS must reflect K-weighting (i_50={i_50}, i_1k={i_1k})"
    );

    // 2. Real stereo phase correlation: anti-phase L = -R must read ~ -1.0 (never hardcoded 1.0)
    let mut rt = WasmAudioRuntime::new(SAMPLE_RATE);
    let frames = 24_000usize;
    let mut anti_phase = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let s = (core::f32::consts::TAU * 440.0 * (i as f32 / SAMPLE_RATE)).sin() * 0.6;
        anti_phase.push(s);
        anti_phase.push(-s);
    }
    rt.register_sample_pcm("antiphase.wav", &anti_phase, SAMPLE_RATE, 2);
    let script = "\
bpm: 120
automix: off
vox = Audio(warp: #off)
song {
    vox 1 \"antiphase.wav\" dur: 1bar
}
";
    let _ok = rt.load_script(script).expect("load anti-phase");
    rt.set_playing(true);
    let mut l = [0.0_f32; QUANTUM];
    let mut r = [0.0_f32; QUANTUM];
    for _ in 0..16 {
        assert_eq!(rt.render_planar_block(&mut l, &mut r), QUANTUM);
    }
    assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);
    let corr = rt.telemetry_f32_slice()[TELEM_IDX_PHASE_CORRELATION];
    assert!(
        corr < -0.9,
        "anti-phase stereo audio must report phase_correlation near -1.0, got {corr}"
    );
}

#[test]
fn test_m39_5_solo_safe_returns_fx_slot_targeting_and_live_limiter_ceiling() {
    let mut rt = WasmAudioRuntime::new(SAMPLE_RATE);
    let script = "\
bpm: 120
automix: off
send_1 = Reverb(room: 0.85, mix: 1.0)
lead = PolySynth(waveform: #saw).delay(time: 0.25, mix: 0.4).delay(time: 0.5, mix: 0.2)
bass = PolySynth(waveform: #saw)
mix {
    lead   0db  send_1: -6db
    bass   0db
    send_1 0db
    master 0db
}
#main 2bars {
    lead [C4 E4 G4 B4]
    bass [C2 _ G2 _]
}
";
    let _ok = rt.load_script(script).expect("load script");

    // 1. Live duplicate-FX slot-index targeting (<track>_fx_1 vs <track>_fx_2)
    assert!(
        rt.set_node_parameter("lead_fx_1", "mix", 0.75),
        "lead_fx_1 must resolve to first delay slot"
    );
    assert!(
        rt.set_node_parameter("lead_fx_2", "bypass", 1.0),
        "lead_fx_2 must resolve to second delay slot bypass"
    );
    assert!(
        !rt.set_node_parameter("lead_fx_9", "mix", 0.5),
        "out-of-range FX slot must return false"
    );

    // 2. Live master limiter_ceiling update must succeed
    assert!(
        rt.set_node_parameter("master", "limiter_ceiling", -3.0),
        "master limiter_ceiling must update live MasterBus/Limiter"
    );
    assert!(
        rt.set_node_parameter("master", "ceiling_db", -1.5),
        "master ceiling_db alias must also update live MasterBus/Limiter"
    );

    // 3. Return A alias resolves cleanly to send_1
    assert!(
        rt.set_node_parameter("return_a", "gain_db", -3.0),
        "return_a alias must resolve to send_1"
    );

    // 4. Soloing lead keeps send_1 return bus solo-safe (audible!)
    assert!(rt.set_track_solo("lead", true));
    rt.set_playing(true);
    for _ in 0..40 {
        assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
    }
    assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);
    let manifest: TelemetryManifestDto =
        serde_json::from_str(&rt.telemetry_manifest_json()).expect("manifest JSON");
    let send1_idx = manifest
        .track_ids
        .iter()
        .position(|t| t == "send_1")
        .expect("send_1 in manifest");
    let send1_base = TELEM_OFFSET_TRACK_PEAKS + send1_idx * TELEM_TRACK_PEAK_STRIDE;
    let telem = rt.telemetry_f32_slice();
    assert!(
        telem[send1_base].max(telem[send1_base + 1]) > 1.0e-4,
        "solo-safe send_1 return bus must remain audible when soloing lead"
    );
}

#[test]
fn test_m39_5_per_track_phase_invert_in_multitrack_mix_and_pre_fader_send_at_minus_60db() {
    // 1. Per-track polarity inversion (`Ø`) in a 2-track mix:
    //    Two identical mono sine tracks summed to master must cancel to ~0 when ONLY track `a` is inverted!
    let frames = 24_000usize;
    let mut sine_pcm = Vec::with_capacity(frames);
    for i in 0..frames {
        sine_pcm.push((core::f32::consts::TAU * 220.0 * (i as f32 / SAMPLE_RATE)).sin() * 0.4);
    }
    let two_track_script = "\
bpm: 120
automix: off
a = Audio(warp: #off)
b = Audio(warp: #off)
mix {
    a 0db
    b 0db
    master 0db
}
song {
    a 1 \"sine220.wav\" dur: 1bar
    b 1 \"sine220.wav\" dur: 1bar
}
";
    let measure_peak = |invert_a: bool| -> f32 {
        let mut rt = WasmAudioRuntime::new(SAMPLE_RATE);
        rt.register_sample_pcm("sine220.wav", &sine_pcm, SAMPLE_RATE, 1);
        let _ok = rt.load_script(two_track_script).expect("load 2-track mix");
        if invert_a {
            assert!(
                rt.set_node_parameter("a", "invert_phase", 1.0),
                "a.invert_phase must succeed"
            );
        }
        rt.set_playing(true);
        let mut l = [0.0_f32; QUANTUM];
        let mut r = [0.0_f32; QUANTUM];
        let mut peak = 0.0_f32;
        for blk in 0..24 {
            assert_eq!(rt.render_planar_block(&mut l, &mut r), QUANTUM);
            if blk >= 6 {
                for i in 0..QUANTUM {
                    peak = peak.max(l[i].abs()).max(r[i].abs());
                }
            }
        }
        peak
    };

    let normal_peak = measure_peak(false);
    let cancelled_peak = measure_peak(true);
    assert!(
        normal_peak > 0.3,
        "2-track constructive sum must be loud, got {normal_peak}"
    );
    assert!(
        cancelled_peak < 1.0e-3,
        "inverting track `a` in a 2-track identical mix must genuinely cancel `a + b`, got {cancelled_peak} (vs normal {normal_peak})"
    );

    // 2. Pre-fader send remains audible when track fader is pulled all the way down to -60 dB (`effective == 0.0`)
    let mut rt = WasmAudioRuntime::new(SAMPLE_RATE);
    rt.register_sample_pcm("sine220.wav", &sine_pcm, SAMPLE_RATE, 1);
    let send_script = "\
bpm: 120
automix: off
send_1 = Reverb(room: 0.75, mix: 1.0)
a = Audio(warp: #off)
mix {
    a      0db  send_1: 0db
    send_1 0db
    master 0db
}
song {
    a 1 \"sine220.wav\" dur: 2bars
}
";
    let _ok = rt.load_script(send_script).expect("load pre-fader script");
    assert!(rt.set_node_parameter(
        "a",
        tona_studio_protocol::params::SendBusSlot::SendA.pre_fader_param(),
        1.0,
    ));
    assert!(rt.set_node_parameter("a", "gain_db", -60.0));
    rt.set_playing(true);
    let mut l = [0.0_f32; QUANTUM];
    let mut r = [0.0_f32; QUANTUM];
    let mut master_pre_peak = 0.0_f32;
    for blk in 0..48 {
        assert_eq!(rt.render_planar_block(&mut l, &mut r), QUANTUM);
        if blk >= 12 {
            for i in 0..QUANTUM {
                master_pre_peak = master_pre_peak.max(l[i].abs()).max(r[i].abs());
            }
        }
    }
    assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);
    let manifest: TelemetryManifestDto =
        serde_json::from_str(&rt.telemetry_manifest_json()).expect("manifest JSON");
    let a_idx = manifest
        .track_ids
        .iter()
        .position(|t| t == "a")
        .expect("a in manifest");
    let send1_idx = manifest
        .track_ids
        .iter()
        .position(|t| t == "send_1")
        .expect("send_1 in manifest");
    let telem = rt.telemetry_f32_slice();
    let a_peak = telem[TELEM_OFFSET_TRACK_PEAKS + a_idx * TELEM_TRACK_PEAK_STRIDE]
        .max(telem[TELEM_OFFSET_TRACK_PEAKS + a_idx * TELEM_TRACK_PEAK_STRIDE + 1]);
    let send1_peak = telem[TELEM_OFFSET_TRACK_PEAKS + send1_idx * TELEM_TRACK_PEAK_STRIDE]
        .max(telem[TELEM_OFFSET_TRACK_PEAKS + send1_idx * TELEM_TRACK_PEAK_STRIDE + 1]);

    assert!(
        a_peak < 1.0e-4,
        "track `a` post-fader strip output at -60 dB must be silent, got {a_peak}"
    );
    assert!(
        send1_peak > 1.0e-3 && master_pre_peak > 1.0e-3,
        "pre-fader send_1 must output real audible signal at -60 dB fader (send1_peak={send1_peak}, master_pre_peak={master_pre_peak})"
    );
}
