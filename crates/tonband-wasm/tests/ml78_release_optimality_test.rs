//! Comprehensive `ML.78` release-optimality and `Gate R` verification suite:
//! 1. `encode_flac` / `try_encode_flac` panic-safety across invalid bit depths (`0`, `1`, `12`,
//!    `32`, `64`, `99`, `u32::MAX`) and valid `8`/`16`/`24`-bit `STREAMINFO` verification.
//! 2. Thread-local `TrackingAllocator` proof of **0 steady-state heap allocations and 0
//!    deallocations** across `WasmModularGraph::render_planar_in_place`, `note_on`, `note_off`,
//!    `control_change`, `pitch_bend`, `set_node_parameter_fast`, AND
//!    `WasmAudioRuntime::render_planar_in_place` + `capture_telemetry_in_place`.
//! 3. Full `EmbeddedModularGraph` / `WasmModularGraph` parity (`disconnect_nodes`,
//!    `get_node_parameter`, `active_voice_count`, `load_sample_pcm` on `Sampler` surviving
//!    `reset()`, `connect_modulation` / `disconnect_modulation` with `Lfo -> ZdfFilter.cutoff`,
//!    `list_available_modules_json` / `module_descriptor_json`).
//! 4. `starter_patch.tona` studio mastering & zero-allocation spectrum sanity gate
//!    (`True Peak <= -0.5 dBFS`, non-silent stereo RMS, `0` `NaN`/`Inf`, `spectrum_bins` in
//!    `[0.0, 1.0]` with `< 0.05` on silence).

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    f64::consts::PI,
    fs,
    path::{Path, PathBuf},
};

use audio_engine::embedded_graph::EmbeddedModularGraph;
use tonalang::{compile_file, runtime::AudioRuntime};
use tonband_wasm::{
    BINARY_TELEMETRY_F32_LEN, MAX_WORKLET_PLANAR_FRAMES, TonbandWasmError, WasmAudioEngine,
    WasmAudioRuntime, WasmModularGraph, WasmModuleDescriptor, WasmModuleSummary,
    constants::{
        BINARY_TELEMETRY_SPECTRUM_LEN, TELEM_IDX_BPM, TELEM_IDX_PEAK_L, TELEM_IDX_PEAK_R,
        TELEM_IDX_RMS, TELEM_OFFSET_SPECTRUM,
    },
    encode_flac, list_available_modules_json, module_descriptor_json, try_encode_flac,
    try_parse_punch_in_fx_slug, try_render_tona_script_offline_wav16,
    try_scrub_tona_value_in_source, wasm_linear_memory,
};

struct ThreadLocalTrackingAllocator;

thread_local! {
    static ALLOC_STATE: Cell<(bool, u64, u64)> = const { Cell::new((false, 0, 0)) };
}

// SAFETY: Delegates all allocation and deallocation operations directly to `std::alloc::System`
// while incrementing thread-local counters via `const` TLS `Cell` without heap allocation.
unsafe impl GlobalAlloc for ThreadLocalTrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _recorded = ALLOC_STATE.try_with(|cell| {
            let (enabled, allocs, deallocs) = cell.get();
            if enabled {
                cell.set((true, allocs + 1, deallocs));
            }
        });
        // SAFETY: Forwards exact `layout` invariant from caller to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let _recorded = ALLOC_STATE.try_with(|cell| {
            let (enabled, allocs, deallocs) = cell.get();
            if enabled {
                cell.set((true, allocs, deallocs + 1));
            }
        });
        // SAFETY: Forwards exact `(ptr, layout)` invariants from caller to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _recorded = ALLOC_STATE.try_with(|cell| {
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
static GLOBAL_TRACKING_ALLOC: ThreadLocalTrackingAllocator = ThreadLocalTrackingAllocator;

fn measure_thread_allocations<F: FnOnce() -> R, R>(f: F) -> (R, u64, u64) {
    ALLOC_STATE.with(|cell| cell.set((true, 0, 0)));
    let out = f();
    let (_, allocs, deallocs) = ALLOC_STATE.with(|cell| {
        let snap = cell.get();
        cell.set((false, 0, 0));
        snap
    });
    (out, allocs, deallocs)
}

const SAMPLE_RATE_HZ: f32 = 48_000.0;
const BLOCK_FRAMES: usize = 128;
const STARTER_PATCH_REL_PATH: &str = "examples/web_embedding/tona_live_embed/starter_patch.tona";

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root above crates/tonband-wasm")
        .to_path_buf()
}

fn stereo_rms_and_sample_peak(left: &[f32], right: &[f32]) -> (f32, f32) {
    let n = left.len().min(right.len());
    assert!(n > 0, "expected non-empty stereo slices");
    let mut sum_sq = 0.0_f64;
    let mut peak = 0.0_f32;
    for i in 0..n {
        let l = left[i];
        let r = right[i];
        assert!(
            l.is_finite() && r.is_finite(),
            "non-finite sample at frame {i}: ({l}, {r})"
        );
        peak = peak.max(l.abs()).max(r.abs());
        sum_sq += f64::midpoint(f64::from(l) * f64::from(l), f64::from(r) * f64::from(r));
    }
    (((sum_sq / (n as f64)).sqrt()) as f32, peak)
}

/// Computes 4x Catmull-Rom / Hermite inter-sample true peak across a mono channel.
fn compute_4x_true_peak(samples: &[f32]) -> f32 {
    let mut max_tp = 0.0_f32;
    for &s in samples {
        max_tp = max_tp.max(s.abs());
    }
    if samples.len() < 4 {
        return max_tp;
    }
    for w in samples.windows(4) {
        let y0 = w[0];
        let y1 = w[1];
        let y2 = w[2];
        let y3 = w[3];
        let c0 = y1;
        let c1 = 0.5 * (y2 - y0);
        let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
        let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
        for phase in [0.25_f32, 0.50_f32, 0.75_f32] {
            let interp = ((c3 * phase + c2) * phase + c1) * phase + c0;
            max_tp = max_tp.max(interp.abs());
        }
    }
    max_tp
}

/// Computes the Hann-windowed DFT spectral centroid in Hz over `samples`.
fn spectral_centroid_hz(samples: &[f32], sample_rate_hz: f32) -> f64 {
    let n = samples.len().min(1_024);
    assert!(n >= 256, "need at least 256 samples for spectral centroid");
    let mut windowed = vec![0.0_f64; n];
    for (i, &s) in samples.iter().take(n).enumerate() {
        let w = 0.5 * (1.0 - ((2.0 * PI * (i as f64)) / ((n - 1) as f64)).cos());
        windowed[i] = f64::from(s) * w;
    }
    let top_bin = (n / 2).min(256);
    let mut weighted = 0.0_f64;
    let mut total_mag = 0.0_f64;
    for bin in 1..=top_bin {
        let omega = (2.0 * PI * (bin as f64)) / (n as f64);
        let mut re = 0.0_f64;
        let mut im = 0.0_f64;
        for (t, &x) in windowed.iter().enumerate() {
            let angle = omega * (t as f64);
            re += x * angle.cos();
            im -= x * angle.sin();
        }
        let mag = re.hypot(im);
        let freq = (bin as f64) * f64::from(sample_rate_hz) / (n as f64);
        weighted += freq * mag;
        total_mag += mag;
    }
    assert!(total_mag > 1e-9, "expected non-zero spectral energy");
    weighted / total_mag
}

fn count_positive_zero_crossings(samples: &[f32]) -> usize {
    samples
        .windows(2)
        .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
        .count()
}

#[test]
fn test_encode_flac_panic_safety_and_valid_bit_depth_headers() {
    let frames = 512usize;
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    for i in 0..frames {
        let phase = (i as f32) / SAMPLE_RATE_HZ;
        left.push((2.0 * core::f32::consts::PI * 440.0 * phase).sin() * 0.75);
        right.push((2.0 * core::f32::consts::PI * 660.0 * phase).sin() * 0.65);
    }

    // 1. Every invalid bits_per_sample must return Err / empty Vec without panicking.
    for invalid_bps in [0_u32, 1, 7, 12, 32, 64, 65, 99, u32::MAX] {
        let err = try_encode_flac(&left, &right, 48_000, invalid_bps)
            .expect_err("invalid FLAC bit depth must fail");
        assert_eq!(err, TonbandWasmError::InvalidFlacBitDepth(invalid_bps));
        let fallback = encode_flac(&left, &right, 48_000, invalid_bps);
        assert!(
            fallback.is_empty(),
            "encode_flac must return empty Vec on invalid bits_per_sample={invalid_bps}"
        );
    }

    // 2. Invalid sample rates must also fail cleanly without panicking.
    for invalid_sr in [0_u32, 700_000, u32::MAX] {
        let err = try_encode_flac(&left, &right, invalid_sr, 16)
            .expect_err("invalid FLAC sample rate must fail");
        assert_eq!(err, TonbandWasmError::InvalidSampleRateHz(invalid_sr));
        assert_eq!(encode_flac(&left, &right, invalid_sr, 16), Vec::<u8>::new());
    }

    // 3. Valid 8-bit, 16-bit, and 24-bit FLAC streams must encode valid STREAMINFO headers.
    for valid_bps in [8_u32, 16, 24] {
        let flac = try_encode_flac(&left, &right, 48_000, valid_bps)
            .expect("valid FLAC bit depth must succeed");
        assert!(
            flac.len() > 42,
            "expected complete FLAC stream for {valid_bps}-bit"
        );
        assert_eq!(&flac[0..4], b"fLaC");
        assert_eq!(flac[4] & 0x7F, 0, "first metadata block must be STREAMINFO");
        let packed = u64::from_be_bytes([
            flac[18], flac[19], flac[20], flac[21], flac[22], flac[23], flac[24], flac[25],
        ]);
        let sr = (packed >> 44) as u32;
        let channels = (((packed >> 41) & 0x07) as u32) + 1;
        let encoded_bps = (((packed >> 36) & 0x1F) as u32) + 1;
        let total_samples = packed & 0x000F_FFFF_FFFF;
        assert_eq!(sr, 48_000);
        assert_eq!(channels, 2);
        assert_eq!(encoded_bps, valid_bps);
        assert_eq!(total_samples, frames as u64);
    }

    // 4. Verify crate error enum variants across fallible helpers.
    assert!(matches!(
        try_parse_punch_in_fx_slug("not_a_real_fx"),
        Err(TonbandWasmError::InvalidPunchInSlug(_))
    ));
    assert!(matches!(
        try_render_tona_script_offline_wav16("bpm: 120\n", -1.0, 48_000.0),
        Err(TonbandWasmError::InvalidRenderConfig(_))
    ));
    assert!(matches!(
        try_render_tona_script_offline_wav16(
            r#"bpm: 120
bad = (
"#,
            0.5,
            48_000.0
        ),
        Err(TonbandWasmError::ScriptCompile(_))
    ));
    assert!(matches!(
        try_scrub_tona_value_in_source("bpm: 120\n", 2, 100, "140"),
        Err(TonbandWasmError::InvalidSourceSpan(_))
    ));
}

#[test]
fn test_zero_steady_state_heap_allocations_modular_graph_and_runtime() {
    let linear_mem = wasm_linear_memory();
    assert_eq!(
        core::mem::size_of_val(&linear_mem),
        core::mem::size_of::<wasm_bindgen::JsValue>()
    );

    // Part A: WasmModularGraph zero-allocation steady-state DSP, MIDI, CC, PitchBend, and fast params.
    let mut graph = WasmModularGraph::new(SAMPLE_RATE_HZ);
    assert_eq!(graph.max_planar_frames(), MAX_WORKLET_PLANAR_FRAMES);
    assert_eq!(graph.spawn_node(1, "PolySynth"), Ok(true));
    assert_eq!(graph.spawn_node(2, "ZdfFilter"), Ok(true));
    assert_eq!(graph.spawn_node(3, "MasterBus"), Ok(true));
    assert_eq!(graph.connect_nodes(1, "out", 2, "in"), Ok(true));
    assert_eq!(graph.connect_nodes(2, "out", 3, "in"), Ok(true));
    assert!(graph.set_master_output(3));

    let cutoff_idx = graph.resolve_param_index(2, "cutoff");
    let res_idx = graph.resolve_param_index(2, "resonance");
    assert!(cutoff_idx >= 0 && res_idx >= 0);
    let cutoff_u32 = cutoff_idx as u32;
    let res_u32 = res_idx as u32;

    // Warm one block so node smoothers and pooled MIDI buffers reach steady state.
    assert!(graph.note_on(1, 0, 60, 0.85, 0));
    assert_eq!(graph.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);

    let left_ptr_initial = graph.planar_left_ptr();
    let right_ptr_initial = graph.planar_right_ptr();
    assert!(!left_ptr_initial.is_null() && !right_ptr_initial.is_null());

    let (graph_peak, graph_allocs, graph_deallocs) = measure_thread_allocations(|| {
        let mut max_peak = 0.0_f32;
        for step in 0..64_u32 {
            let fc = 400.0 + (step as f32) * 55.0;
            assert!(graph.set_node_parameter_fast(2, cutoff_u32, fc));
            assert!(graph.set_node_parameter_fast(2, res_u32, 0.30));
            if step % 8 == 0 {
                let note = 60 + ((step / 8) as u8 % 7);
                assert!(graph.note_on(1, 0, note, 0.82, 4));
                assert!(graph.control_change(1, 0, 1, 0.35, 8));
                assert!(graph.pitch_bend(1, 0, 0.12, 12));
            } else if step % 8 == 6 {
                let note = 60 + ((step / 8) as u8 % 7);
                assert!(graph.note_off(1, 0, note, 16));
            }
            let n = graph.render_planar_in_place(BLOCK_FRAMES);
            assert_eq!(n, BLOCK_FRAMES);
            // SAFETY: `planar_left_ptr` holds `MAX_WORKLET_PLANAR_FRAMES` valid initialized `f32`s.
            let l_slice = unsafe { core::slice::from_raw_parts(graph.planar_left_ptr(), n) };
            for &s in l_slice {
                max_peak = max_peak.max(s.abs());
            }
        }
        max_peak
    });

    assert_eq!(
        (graph_allocs, graph_deallocs),
        (0, 0),
        "WasmModularGraph steady-state hot path must perform 0 heap allocations and 0 deallocations, got allocs={graph_allocs}, deallocs={graph_deallocs}"
    );
    assert!(
        graph_peak > 0.02,
        "expected audible synth output, got {graph_peak}"
    );
    assert_eq!(graph.planar_left_ptr(), left_ptr_initial);
    assert_eq!(graph.planar_right_ptr(), right_ptr_initial);

    // Part B: WasmAudioRuntime zero-allocation render_planar_in_place + pending note-offs + binary telemetry.
    let mut rt = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
    let sustained_patch = concat!(
        "bpm: 120\n",
        "lead = PolySynth(waveform: #saw, cutoff: 2.2khz, res: 0.30, sustain: 0.85)\n",
        "#hold 2bars {\n",
        "    lead [C4:8]\n",
        "}\n",
        "song {\n",
        "    #hold\n",
        "}\n",
    );
    let summary = rt
        .load_script_quantized(sustained_patch, 0.0)
        .expect("load sustained patch");
    assert!(summary.contains("\"ok\":true"));

    // Queue an audition note so `advance_pending_note_offs` expires inside the measured window!
    assert!(rt.play_note("G4", 0.03, "saw", 0.80));
    // Render 2 warm-up blocks so the initial beat-0.0 note-on has fired and smoothers are active.
    assert_eq!(rt.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);
    assert_eq!(rt.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);
    assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);

    let rt_left_ptr = rt.planar_left_ptr();
    let rt_telem_ptr = rt.telemetry_f32_ptr();
    assert_eq!(rt.telemetry_f32_len(), BINARY_TELEMETRY_F32_LEN);

    let (rt_rms_max, rt_allocs, rt_deallocs) = measure_thread_allocations(|| {
        let mut max_rms = 0.0_f32;
        for step in 0..48_usize {
            let block_len = if step == 24 { 1_024 } else { BLOCK_FRAMES };
            let written = rt.render_planar_in_place(block_len);
            assert_eq!(written, block_len);
            if step % 4 == 0 {
                let telem_len = rt.capture_telemetry_in_place();
                assert_eq!(telem_len, BINARY_TELEMETRY_F32_LEN);
                // SAFETY: `telemetry_f32_ptr` points to `BINARY_TELEMETRY_F32_LEN` valid `f32`s.
                let telem =
                    unsafe { core::slice::from_raw_parts(rt.telemetry_f32_ptr(), telem_len) };
                max_rms = max_rms.max(telem[TELEM_IDX_RMS]);
            }
        }
        max_rms
    });

    assert_eq!(
        (rt_allocs, rt_deallocs),
        (0, 0),
        "WasmAudioRuntime::render_planar_in_place + advance_pending_note_offs + capture_telemetry_in_place must perform 0 heap allocations and 0 deallocations, got allocs={rt_allocs}, deallocs={rt_deallocs}"
    );
    assert!(
        rt_rms_max > 0.01,
        "expected audible runtime telemetry RMS, got {rt_rms_max}"
    );
    assert_eq!(rt.planar_left_ptr(), rt_left_ptr);
    assert_eq!(rt.telemetry_f32_ptr(), rt_telem_ptr);
}

#[test]
fn test_embedded_modular_graph_full_sdk_parity_disconnect_sampler_reset_and_modulation() {
    const DISCONNECT_LOOKAHEAD_FLUSH_BLOCKS: usize = 8;
    // 8 + 120 = 128 total blocks (~341 ms at 48 kHz, >8 time constants of MasterBus's 3.8 Hz DC blocker).
    const DISCONNECT_DC_TAIL_BLOCKS: usize = 120;
    const POST_FLUSH_MAX_RMS: f32 = 1e-2;
    const POST_RINGDOWN_MAX_RMS: f32 = 1e-4;

    // 1. Module catalog & descriptor discovery (strongly-typed structs).
    let modules_json = list_available_modules_json().expect("list modules JSON");
    let summaries: Vec<WasmModuleSummary> =
        serde_json::from_str(&modules_json).expect("deserialize WasmModuleSummary list");
    assert!(
        summaries.len() >= 50,
        "expected >= 50 registered modules, got {}",
        summaries.len()
    );
    assert!(
        summaries
            .iter()
            .any(|m| m.name == "PolySynth" && m.is_generator)
    );
    assert!(
        summaries
            .iter()
            .any(|m| m.name == "ZdfFilter" && !m.is_generator)
    );

    let zdf_json = module_descriptor_json("zdf_filter").expect("zdf_filter descriptor JSON");
    let zdf_desc: WasmModuleDescriptor =
        serde_json::from_str(&zdf_json).expect("deserialize WasmModuleDescriptor");
    assert_eq!(zdf_desc.name, "ZdfFilter");
    assert!(
        zdf_desc
            .parameters
            .iter()
            .any(|p| p.name == "cutoff" && p.max >= 18_000.0)
    );
    assert!(module_descriptor_json("nonexistent_module_xyz").is_err());

    // Verify `WasmAudioEngine` and `EmbeddedModularGraph` expose identical methods (`rms_level`, `with_channels`).
    let engine_alias = WasmAudioEngine::with_channels(2, f64::from(SAMPLE_RATE_HZ));
    let raw_embedded = EmbeddedModularGraph::with_channels(2, f64::from(SAMPLE_RATE_HZ));
    assert_eq!(raw_embedded.hardware_channels(), 2);
    assert_eq!(engine_alias.rms_level(), 0.0);
    assert_eq!(raw_embedded.rms_level(), 0.0);

    // 2. disconnect_nodes, get_node_parameter, active_voice_count, all_notes_off.
    let mut graph = WasmModularGraph::new(SAMPLE_RATE_HZ);
    assert_eq!(graph.spawn_node(1, "PolySynth"), Ok(true));
    assert_eq!(graph.spawn_node(2, "ZdfFilter"), Ok(true));
    assert_eq!(graph.spawn_node(3, "MasterBus"), Ok(true));
    assert_eq!(graph.connect_nodes(1, "out", 2, "in"), Ok(true));
    assert_eq!(graph.connect_nodes(2, "out", 3, "in"), Ok(true));
    assert!(graph.set_master_output(3));

    assert!(graph.set_node_parameter(2, "freq", 2_400.0));
    let cutoff_readback = graph
        .get_node_parameter(2, "cutoff")
        .expect("cutoff readback must exist");
    assert!(
        (cutoff_readback - 2_400.0).abs() < 1e-3,
        "expected cutoff 2400 Hz, got {cutoff_readback}"
    );
    assert_eq!(graph.active_voice_count(), 0);

    assert!(graph.note_on(1, 0, 60, 0.9, 0));
    assert!(graph.note_on(1, 0, 64, 0.85, 0));
    assert!(graph.note_on(1, 0, 67, 0.85, 0));
    for _ in 0..8 {
        assert_eq!(graph.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);
    }
    assert!(graph.rms_level() > 0.01);
    assert!(graph.active_voice_count() >= 3);
    assert_eq!(graph.node_active_voices(1), graph.active_voice_count());

    // Disconnecting synth -> filter must silence master output (immediate >40 dB drop once
    // MasterBus's 486-sample lookahead flushes, followed by <-80 dBFS after its 3.8 Hz DC-blocker
    // pole relaxes across >8 time constants while all 3 synth voices remain held); reconnecting
    // restores audible chord output.
    assert_eq!(graph.disconnect_nodes(1, "out", 2, "in"), Ok(true));
    assert_eq!(graph.disconnect_nodes(1, "out", 2, "in"), Ok(false));
    for _ in 0..DISCONNECT_LOOKAHEAD_FLUSH_BLOCKS {
        assert_eq!(graph.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);
    }
    assert!(
        graph.rms_level() < POST_FLUSH_MAX_RMS,
        "disconnected synth must drop below {POST_FLUSH_MAX_RMS} after lookahead flush, got rms={}",
        graph.rms_level()
    );
    for _ in 0..DISCONNECT_DC_TAIL_BLOCKS {
        assert_eq!(graph.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);
    }
    assert!(
        graph.rms_level() < POST_RINGDOWN_MAX_RMS,
        "disconnected synth must produce silence at master, got rms={}",
        graph.rms_level()
    );
    assert_eq!(graph.connect_nodes(1, "out", 2, "in"), Ok(true));
    for _ in 0..4 {
        assert_eq!(graph.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);
    }
    assert!(
        graph.rms_level() > 0.01,
        "reconnected synth must resume audible output"
    );

    // all_notes_off releases all held notes cleanly.
    assert!(graph.set_node_parameter(1, "release", 0.005));
    assert!(graph.all_notes_off(1));
    for _ in 0..32 {
        assert_eq!(graph.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);
    }
    assert_eq!(graph.active_voice_count(), 0);

    // 3. `connect_modulation` / `disconnect_modulation`: `Lfo` modulating `ZdfFilter` cutoff!
    graph.reset();
    assert_eq!(graph.spawn_node(4, "Lfo"), Ok(true));
    assert!(graph.set_node_parameter(1, "cutoff", 18_000.0));
    assert!(graph.set_node_parameter(2, "cutoff", 1_100.0));
    assert!(graph.set_node_parameter(2, "resonance", 0.35));
    assert!(graph.set_node_parameter(4, "rate", 6.0));
    assert!(graph.set_node_parameter(4, "depth", 1.0));
    assert_eq!(graph.connect_modulation(4, 0, 2, "cutoff", 1.0), Ok(true));

    assert!(graph.note_on(1, 0, 48, 0.9, 0));
    assert!(graph.note_on(1, 0, 55, 0.85, 0));
    let mut mod_centroids = Vec::new();
    for _ in 0..8 {
        let n = graph.render_planar_in_place(1_024);
        assert_eq!(n, 1_024);
        mod_centroids.push(spectral_centroid_hz(
            graph.planar_left_slice(n),
            SAMPLE_RATE_HZ,
        ));
    }
    let mod_min = mod_centroids.iter().copied().fold(f64::INFINITY, f64::min);
    let mod_max = mod_centroids.iter().copied().fold(0.0_f64, f64::max);
    assert!(
        mod_max > mod_min * 1.35,
        "expected LFO -> ZdfFilter.cutoff modulation to sweep spectral centroid (min={mod_min:.1} Hz, max={mod_max:.1} Hz)"
    );
    assert!(graph.disconnect_modulation(4, 0, 2, "cutoff"));
    assert!(!graph.disconnect_modulation(4, 0, 2, "cutoff"));

    // 4. `load_sample_pcm` on `Sampler`: pitched playback AND preservation across `reset()`!
    let mut sampler_graph = WasmModularGraph::new(SAMPLE_RATE_HZ);
    assert_eq!(sampler_graph.spawn_node(10, "Sampler"), Ok(true));
    assert_eq!(sampler_graph.spawn_node(20, "MasterBus"), Ok(true));
    assert_eq!(sampler_graph.connect_nodes(10, "out", 20, "in"), Ok(true));
    assert!(sampler_graph.set_master_output(20));

    let sample_frames = 24_000usize; // 0.5 s @ 48 kHz, 440 Hz mono sine
    let sine_440: Vec<f32> = (0..sample_frames)
        .map(|i| ((2.0 * core::f32::consts::PI * 440.0 * (i as f32)) / SAMPLE_RATE_HZ).sin() * 0.8)
        .collect();
    assert_eq!(
        sampler_graph.load_sample_pcm(10, 60, &sine_440, SAMPLE_RATE_HZ, 1),
        Ok(true)
    );

    assert!(sampler_graph.note_on(10, 0, 60, 0.95, 0));
    assert_eq!(sampler_graph.render_planar_in_place(2_048), 2_048);
    let root_slice = sampler_graph.planar_left_slice(2_048).to_vec();
    let (sampler_rms_root, _) =
        stereo_rms_and_sample_peak(&root_slice, sampler_graph.planar_right_slice(2_048));
    assert!(
        sampler_rms_root > 0.05,
        "loaded Sampler must render audible audio, got rms={sampler_rms_root}"
    );
    let root_zc = count_positive_zero_crossings(&root_slice[256..1_792]);

    // Trigger +12 semitones (note 72) after reset() WITHOUT calling load_sample_pcm again!
    sampler_graph.reset();
    assert!(sampler_graph.note_on(10, 0, 72, 0.95, 0));
    assert_eq!(sampler_graph.render_planar_in_place(2_048), 2_048);
    let octave_slice = sampler_graph.planar_left_slice(2_048).to_vec();
    let (sampler_rms_after_reset, _) =
        stereo_rms_and_sample_peak(&octave_slice, sampler_graph.planar_right_slice(2_048));
    assert!(
        sampler_rms_after_reset > 0.05,
        "Sampler PCM sample must survive reset() and play audibly, got rms={sampler_rms_after_reset}"
    );
    let octave_zc = count_positive_zero_crossings(&octave_slice[256..1_792]);
    let ratio = (octave_zc as f64) / (root_zc.max(1) as f64);
    assert!(
        (1.75..2.25).contains(&ratio),
        "note 72 (+12 st) must play at ~2.0x frequency of root note 60 (root_zc={root_zc}, octave_zc={octave_zc}, ratio={ratio:.3})"
    );
}

#[test]
fn test_starter_patch_mastering_sanity_and_binary_telemetry_silence_vs_active() {
    let patch_path = workspace_root().join(STARTER_PATCH_REL_PATH);
    let src = fs::read_to_string(&patch_path).expect("read starter_patch.tona");
    let compiled = compile_file(&patch_path);
    assert!(
        compiled.diagnostics.is_empty(),
        "starter_patch.tona must compile with 0 diagnostics, got {:?}",
        compiled.diagnostics
    );
    let graph = compiled
        .graph
        .expect("compiled graph for starter_patch.tona");

    // Render 4.0 seconds (2+ bars at 124 BPM) offline to check mastering headroom and dynamics.
    let mut offline_rt = AudioRuntime::new(SAMPLE_RATE_HZ);
    offline_rt.load_graph(graph, false);
    let (left, right) = offline_rt.render_offline(4.0);
    let (rms, sample_peak) = stereo_rms_and_sample_peak(&left, &right);
    let true_peak = compute_4x_true_peak(&left).max(compute_4x_true_peak(&right));
    let true_peak_dbfs = 20.0 * true_peak.max(1.0e-9).log10();
    let rms_dbfs = 20.0 * rms.max(1.0e-9).log10();
    let crest_db = true_peak_dbfs - rms_dbfs;

    assert!(
        rms > 0.02,
        "starter_patch.tona must produce non-silent stereo RMS, got {rms:.5}"
    );
    assert!(
        sample_peak < 0.94 && true_peak_dbfs <= -0.5,
        "starter_patch.tona True Peak must be <= -0.5 dBFS, got {true_peak_dbfs:.2} dBFS (linear={true_peak:.4})"
    );
    assert!(
        crest_db > 3.0,
        "starter_patch.tona Crest Factor must be > 3.0 dB, got {crest_db:.2} dB"
    );

    // Verify WasmAudioRuntime binary telemetry on active playback vs silence.
    let mut rt = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
    rt.load_script_quantized(&src, 0.0)
        .expect("load starter_patch.tona into WasmAudioRuntime");

    let mut max_active_spec_bin = 0.0_f32;
    for _ in 0..24 {
        assert_eq!(rt.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);
        assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);
        let telem = rt.telemetry_f32_slice();
        assert!((telem[TELEM_IDX_BPM] - 124.0).abs() < 1e-3);
        assert!(telem[TELEM_IDX_PEAK_L].is_finite() && telem[TELEM_IDX_PEAK_R].is_finite());
        let spec =
            &telem[TELEM_OFFSET_SPECTRUM..TELEM_OFFSET_SPECTRUM + BINARY_TELEMETRY_SPECTRUM_LEN];
        for &bin in spec {
            assert!(
                bin.is_finite() && (0.0..=1.0).contains(&bin),
                "spectrum bin out of [0.0, 1.0]: {bin}"
            );
            max_active_spec_bin = max_active_spec_bin.max(bin);
        }
    }
    assert!(
        max_active_spec_bin > 0.10,
        "active starter_patch.tona playback must produce spectrum bins > 0.10, got {max_active_spec_bin}"
    );

    // Pause playback -> first block renders the ~2 ms cosine de-click ramp, next block is silent
    // and every spectrum bin immediately clears to < 0.05!
    rt.set_playing(false);
    assert_eq!(rt.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);
    assert_eq!(rt.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);
    assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);
    let silent_telem = rt.telemetry_f32_slice();
    assert_eq!(silent_telem[TELEM_IDX_RMS], 0.0);
    let silent_spec =
        &silent_telem[TELEM_OFFSET_SPECTRUM..TELEM_OFFSET_SPECTRUM + BINARY_TELEMETRY_SPECTRUM_LEN];
    for (idx, &bin) in silent_spec.iter().enumerate() {
        assert!(
            bin < 0.05,
            "silent block spectrum_bins[{idx}] must be < 0.05, got {bin}"
        );
    }
}

fn assert_zero_alloc_step<F: FnOnce() -> R, R>(label: &str, f: F) -> R {
    let (out, allocs, deallocs) = measure_thread_allocations(f);
    assert_eq!(
        (allocs, deallocs),
        (0, 0),
        "{label} must perform 0 heap allocations and 0 deallocations, got allocs={allocs}, deallocs={deallocs}"
    );
    out
}

#[test]
fn test_wasm_audio_runtime_all_worklet_methods_zero_heap_allocations() {
    let mut rt = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
    let chop_pcm: Vec<f32> = (0..4_800)
        .map(|i| ((2.0 * core::f32::consts::PI * 330.0 * (i as f32)) / SAMPLE_RATE_HZ).sin() * 0.75)
        .collect();
    rt.register_sample_pcm("chop_test.wav", &chop_pcm, SAMPLE_RATE_HZ, 1);

    let full_studio_patch = concat!(
        "bpm: 124\n",
        "root: C3\n",
        "scale: #minor\n",
        "\n",
        "sub = PolySynth(waveform: #sine, cutoff: 160hz, res: 0.15, sustain: 0.90)\n",
        "lead = PolySynth(waveform: #saw, cutoff: 2.0khz, res: 0.30, sustain: 0.85)\n",
        "    .chorus(rate: 0.75hz, depth: 0.65, mix: 0.45)\n",
        "    .reverb(0.22, decay: 0.55, damping: 0.45)\n",
        "kick = Drum(#kick, punch: 0.85)\n",
        "snare = Drum(#snare, snap: 0.40)\n",
        "hat = Drum(#hat_closed)\n",
        "space = Bus()\n",
        "    .reverb(0.35, decay: 0.70, damping: 0.40)\n",
        "\n",
        "mix {\n",
        "    sub    0db\n",
        "    lead   0db  space: -10db\n",
        "    kick   0db\n",
        "    snare  0db\n",
        "    hat    -2db\n",
        "    space  -6db\n",
        "}\n",
        "\n",
        "macro intensity = 0.25 { lead.cutoff: 450hz..5.5khz, lead.drive: 0.05..0.55 }\n",
        "\n",
        "#groove 4bars {\n",
        "    sub [C2:16]\n",
        "    lead [C4:16]\n",
        "}\n",
        "\n",
        "song {\n",
        "    #groove\n",
        "}\n",
    );

    let summary = rt
        .load_script_quantized(full_studio_patch, 0.0)
        .expect("load multi-track studio patch");
    assert!(summary.contains("\"ok\":true"));

    // Warm 1 block so beat-0.0 scheduled NoteOn events have fired and smoothers are active.
    assert_eq!(rt.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);

    let slice_params = [0.0_f32, 8.0, 0.0, 1.0, 0.05, 0.0, 6_500.0, 1.5, 0.9, 1.0];

    // 1. Assert (allocs == 0, deallocs == 0) INDIVIDUALLY for every AudioWorklet method!
    assert!(assert_zero_alloc_step("set_track_solo(lead, true)", || rt
        .set_track_solo("lead", true)));
    assert!(assert_zero_alloc_step(
        "set_track_solo(lead, false)",
        || rt.set_track_solo("lead", false)
    ));

    assert!(assert_zero_alloc_step(
        "set_node_parameter(lead, cutoff)",
        || rt.set_node_parameter("lead", "cutoff", 2_600.0)
    ));
    assert!(assert_zero_alloc_step(
        "set_node_parameter(lead, gain_db)",
        || rt.set_node_parameter("lead", "gain_db", -4.0)
    ));
    assert!(assert_zero_alloc_step(
        "set_node_parameter(lead, muted=1)",
        || rt.set_node_parameter("lead", "muted", 1.0)
    ));
    assert!(assert_zero_alloc_step(
        "set_node_parameter(lead, muted=0)",
        || rt.set_node_parameter("lead", "muted", 0.0)
    ));
    assert!(assert_zero_alloc_step(
        "set_node_parameter(lead, pan)",
        || rt.set_node_parameter("lead", "pan", 0.25)
    ));
    assert!(assert_zero_alloc_step(
        "set_macro_value(intensity, 0.85)",
        || rt.set_macro_value("intensity", 0.85)
    ));
    assert_eq!(
        assert_zero_alloc_step("get_macro_value(intensity)", || {
            rt.get_macro_value("intensity")
        }),
        Some(0.85)
    );
    assert!(!assert_zero_alloc_step(
        "set_macro_value(missing_macro, 0.5)",
        || rt.set_macro_value("missing_macro", 0.5)
    ));

    assert!(assert_zero_alloc_step("play_note(C4, saw)", || rt
        .play_note("C4", 0.05, "saw", 0.85)));
    assert!(assert_zero_alloc_step("play_note(C2, sine)", || rt
        .play_note("C2", 0.05, "sine", 0.90)));

    assert!(assert_zero_alloc_step("play_drum(kick)", || rt.play_drum("kick", 0.90)));
    assert!(assert_zero_alloc_step("play_drum(snare)", || rt.play_drum("snare", 0.85)));
    assert!(assert_zero_alloc_step("play_drum(open_hat)", || rt.play_drum("open_hat", 0.80)));

    assert!(assert_zero_alloc_step(
        "play_sample_slice(chop_test.wav)",
        || rt.play_sample_slice("chop_test.wav", &slice_params, false, "lowpass")
    ));

    assert_zero_alloc_step("set_synth_params", || {
        rt.set_synth_params(10.0, 180.0, 0.7, 250.0, 0.2, 0.25);
    });
    assert_zero_alloc_step("set_bpm(126.0)", || rt.set_bpm(126.0));
    assert_zero_alloc_step("set_loop(0.0, 8.0)", || rt.set_loop(0.0, 8.0));
    assert_zero_alloc_step("seek_to_beat_warm(2.0, 0.25)", || {
        rt.seek_to_beat_warm(2.0, 0.25);
    });
    assert_eq!(
        assert_zero_alloc_step("trigger_punch_in_fx(dj_filter_lp, true)", || {
            rt.trigger_punch_in_fx("dj_filter_lp", true, 0.6)
        }),
        Ok(())
    );
    assert_eq!(
        assert_zero_alloc_step("trigger_punch_in_fx(dj_filter_lp, false)", || {
            rt.trigger_punch_in_fx("dj_filter_lp", false, 0.0)
        }),
        Ok(())
    );

    for blk in 0..32_usize {
        let written = assert_zero_alloc_step("render_planar_in_place(128)", || {
            rt.render_planar_in_place(BLOCK_FRAMES)
        });
        assert_eq!(written, BLOCK_FRAMES, "block {blk} frame count mismatch");
    }
    for _ in 0..8_usize {
        let len = assert_zero_alloc_step("capture_telemetry_in_place()", || {
            rt.capture_telemetry_in_place()
        });
        assert_eq!(len, BINARY_TELEMETRY_F32_LEN);
    }

    // 2. Assert (allocs == 0, deallocs == 0) CUMULATIVELY across the full combined sequence!
    let (cum_peak, cum_allocs, cum_deallocs) = measure_thread_allocations(|| {
        assert!(rt.set_track_solo("lead", true));
        assert!(rt.set_track_solo("lead", false));
        assert!(rt.set_node_parameter("lead", "cutoff", 2_600.0));
        assert!(rt.set_node_parameter("lead", "gain_db", -4.0));
        assert!(rt.set_node_parameter("lead", "muted", 1.0));
        assert!(rt.set_node_parameter("lead", "muted", 0.0));
        assert!(rt.set_node_parameter("lead", "pan", 0.25));
        assert!(rt.set_macro_value("intensity", 0.65));
        assert_eq!(rt.get_macro_value("intensity"), Some(0.65));
        assert!(rt.play_note("C4", 0.05, "saw", 0.85));
        assert!(rt.play_note("C2", 0.05, "sine", 0.90));
        assert!(rt.play_drum("kick", 0.90));
        assert!(rt.play_drum("snare", 0.85));
        assert!(rt.play_drum("open_hat", 0.80));
        assert!(rt.play_sample_slice("chop_test.wav", &slice_params, false, "lowpass"));
        rt.set_synth_params(10.0, 180.0, 0.7, 250.0, 0.2, 0.25);
        rt.set_bpm(126.0);
        rt.set_loop(0.0, 8.0);
        rt.seek_to_beat_warm(2.0, 0.25);
        assert_eq!(rt.trigger_punch_in_fx("dj_filter_lp", true, 0.6), Ok(()));
        assert_eq!(rt.trigger_punch_in_fx("dj_filter_lp", false, 0.0), Ok(()));

        let mut max_peak = 0.0_f32;
        for step in 0..32_usize {
            assert_eq!(rt.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);
            for &s in rt.planar_left_slice(BLOCK_FRAMES) {
                max_peak = max_peak.max(s.abs());
            }
            if step % 4 == 0 {
                assert_eq!(rt.capture_telemetry_in_place(), BINARY_TELEMETRY_F32_LEN);
            }
        }
        max_peak
    });
    assert_eq!(
        (cum_allocs, cum_deallocs),
        (0, 0),
        "Cumulative WasmAudioRuntime worklet sequence must perform 0 heap allocations and 0 deallocations, got allocs={cum_allocs}, deallocs={cum_deallocs}"
    );
    assert!(
        cum_peak > 0.05,
        "Expected audible PCM output across cumulative worklet sequence, got peak={cum_peak}"
    );

    // 3. Behavioral verification on rendered PCM: soloing "lead" silences "sub", unsoloing restores "sub"!
    let mut solo_rt = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
    let sub_isolation_patch = concat!(
        "bpm: 120\n",
        "sub = PolySynth(waveform: #sine, cutoff: 180hz, res: 0.15, sustain: 0.95)\n",
        "lead = PolySynth(waveform: #saw, cutoff: 2.2khz, res: 0.30, sustain: 0.85)\n",
        "    .chorus(rate: 0.75hz, depth: 0.60, mix: 0.40)\n",
        "    .reverb(0.20, decay: 0.50, damping: 0.45)\n",
        "space = Bus().reverb(0.30, decay: 0.60)\n",
        "mix {\n",
        "    sub   0db\n",
        "    lead  0db  space: -10db\n",
        "    space -6db\n",
        "}\n",
        "#sub_only 8bars {\n",
        "    sub [C2:32]\n",
        "    lead [_ _ _ _]\n",
        "}\n",
        "song {\n",
        "    #sub_only\n",
        "}\n",
    );
    solo_rt
        .load_script_quantized(sub_isolation_patch, 0.0)
        .expect("load sub_isolation_patch");

    for _ in 0..8 {
        assert_eq!(solo_rt.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);
    }
    let (rms_initial_sub, _) = stereo_rms_and_sample_peak(
        solo_rt.planar_left_slice(BLOCK_FRAMES),
        solo_rt.planar_right_slice(BLOCK_FRAMES),
    );
    assert!(
        rms_initial_sub > 0.03,
        "Expected 'sub' to render audible PCM before soloing 'lead', got rms={rms_initial_sub}"
    );

    // Soloing "lead" (which rests) must silence "sub" completely!
    assert!(solo_rt.set_track_solo("lead", true));
    for _ in 0..192 {
        assert_eq!(solo_rt.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);
    }
    let (rms_sub_when_lead_soloed, peak_sub_when_lead_soloed) = stereo_rms_and_sample_peak(
        solo_rt.planar_left_slice(BLOCK_FRAMES),
        solo_rt.planar_right_slice(BLOCK_FRAMES),
    );
    assert!(
        rms_sub_when_lead_soloed < 1.0e-5 && peak_sub_when_lead_soloed < 1.0e-4,
        "Soloing 'lead' must silence 'sub', got rms={rms_sub_when_lead_soloed}, peak={peak_sub_when_lead_soloed}"
    );

    // Unsoloing "lead" must restore "sub" audibility!
    assert!(solo_rt.set_track_solo("lead", false));
    for _ in 0..192 {
        assert_eq!(solo_rt.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);
    }
    let (rms_sub_restored, _) = stereo_rms_and_sample_peak(
        solo_rt.planar_left_slice(BLOCK_FRAMES),
        solo_rt.planar_right_slice(BLOCK_FRAMES),
    );
    assert!(
        rms_sub_restored > 0.03,
        "Unsoloing 'lead' must restore 'sub' audibility on rendered PCM, got rms={rms_sub_restored}"
    );

    // Muting "sub" must silence "sub", and unmuting must restore "sub"!
    assert!(solo_rt.set_node_parameter("sub", "muted", 1.0));
    for _ in 0..192 {
        assert_eq!(solo_rt.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);
    }
    let (rms_sub_muted, _) = stereo_rms_and_sample_peak(
        solo_rt.planar_left_slice(BLOCK_FRAMES),
        solo_rt.planar_right_slice(BLOCK_FRAMES),
    );
    assert!(
        rms_sub_muted < 1.0e-5,
        "Muting 'sub' must silence 'sub' on rendered PCM, got rms={rms_sub_muted}"
    );
    assert!(solo_rt.set_node_parameter("sub", "muted", 0.0));
    for _ in 0..192 {
        assert_eq!(solo_rt.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);
    }
    let (rms_sub_unmuted, _) = stereo_rms_and_sample_peak(
        solo_rt.planar_left_slice(BLOCK_FRAMES),
        solo_rt.planar_right_slice(BLOCK_FRAMES),
    );
    assert!(
        rms_sub_unmuted > 0.03,
        "Unmuting 'sub' must restore 'sub' on rendered PCM, got rms={rms_sub_unmuted}"
    );
}

fn goertzel_power(buf: &[f32], freq_hz: f64) -> f64 {
    let coeff = 2.0 * (2.0 * PI * freq_hz / f64::from(SAMPLE_RATE_HZ)).cos();
    let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
    for &x in buf {
        let s0 = f64::from(x) + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    s1 * s1 + s2 * s2 - coeff * s1 * s2
}

#[test]
fn test_m39_1_zero_alloc_multiclip_live_seek_and_continue_playback() {
    const MAX_SEEK_ADVANCE_BLOCKS: usize = 4_096;
    const TARGET_BAR3_BEAT: f64 = 8.15;

    let mut rt = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
    let frames = (2.0 * SAMPLE_RATE_HZ) as usize; // 1 bar = 4 beats @ 120 BPM = 2.0 s
    let pcm_a: Vec<f32> = (0..frames)
        .map(|i| (core::f32::consts::TAU * 260.0 * (i as f32 / SAMPLE_RATE_HZ)).sin() * 0.7)
        .collect();
    let pcm_b: Vec<f32> = (0..frames)
        .map(|i| (core::f32::consts::TAU * 820.0 * (i as f32 / SAMPLE_RATE_HZ)).sin() * 0.7)
        .collect();
    rt.register_sample_pcm("clip_a.wav", &pcm_a, SAMPLE_RATE_HZ, 1);
    rt.register_sample_pcm("clip_b.wav", &pcm_b, SAMPLE_RATE_HZ, 1);

    let script = concat!(
        "bpm: 120\n",
        "automix: off\n",
        "vox = Audio(warp: #off)\n",
        "song {\n",
        "    vox 1 \"clip_a.wav\" dur: 1bar\n",
        "    vox 2 \"clip_b.wav\" dur: 1bar\n",
        "    vox 3 \"clip_a.wav\" dur: 1bar\n",
        "}\n",
    );
    let summary = rt.load_script_quantized(script, 0.0).expect("load script");
    assert!(summary.contains("\"ok\":true"));
    rt.set_playing(true);

    // Warm up clip A across beats 0..0.5 so buffers and smoothers are active.
    let mut a1 = Vec::with_capacity(12_288);
    for _ in 0..96 {
        assert_eq!(rt.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);
        a1.extend_from_slice(rt.planar_left_slice(BLOCK_FRAMES));
    }
    assert!(
        goertzel_power(&a1[2048..10_240], 260.0) > goertzel_power(&a1[2048..10_240], 820.0) * 10.0,
        "initial clip A must strongly dominate at 260 Hz"
    );

    // Live-seek into midpoint of clip B (beat 6.0) with `needs_sample_swap == true`:
    // MUST perform strictly 0 heap allocations and 0 deallocations!
    let ((), seek_allocs, seek_deallocs) = measure_thread_allocations(|| {
        rt.seek_to_beat_warm(6.0, 0.0);
    });
    assert_eq!(
        (seek_allocs, seek_deallocs),
        (0, 0),
        "live multi-clip seek_to_beat_warm (with sample swap) must perform 0 heap allocs and 0 deallocs, got allocs={seek_allocs}, deallocs={seek_deallocs}"
    );

    // Verify clip B renders immediately after live seek (820 Hz).
    let mut b_buf = Vec::with_capacity(16_384);
    for _ in 0..128 {
        assert_eq!(rt.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);
        b_buf.extend_from_slice(rt.planar_left_slice(BLOCK_FRAMES));
    }
    assert!(
        goertzel_power(&b_buf[2048..14_336], 820.0)
            > goertzel_power(&b_buf[2048..14_336], 260.0) * 10.0,
        "live seek into clip B midpoint must render 820 Hz"
    );

    // Continue playback across beat 8.0 into bar 3 (clip A) and verify clip A (260 Hz) plays!
    for _ in 0..MAX_SEEK_ADVANCE_BLOCKS {
        if rt.current_beat() >= TARGET_BAR3_BEAT {
            break;
        }
        assert_eq!(rt.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);
    }
    assert!(
        rt.current_beat() >= TARGET_BAR3_BEAT,
        "expected transport beat to reach >= {TARGET_BAR3_BEAT} within {MAX_SEEK_ADVANCE_BLOCKS} blocks, got {}",
        rt.current_beat()
    );
    let mut a2 = Vec::with_capacity(16_384);
    for _ in 0..128 {
        assert_eq!(rt.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);
        a2.extend_from_slice(rt.planar_left_slice(BLOCK_FRAMES));
    }
    assert!(
        goertzel_power(&a2[2048..14_336], 260.0) > goertzel_power(&a2[2048..14_336], 820.0) * 10.0,
        "continuing playback past beat 8.0 must restore clip A (260 Hz), not stale clip B (820 Hz)"
    );
}

#[test]
fn test_hierarchical_folder_bus_solo_and_mute_zero_alloc_without_explicit_mix_rows() {
    let mut rt = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
    let script = concat!(
        "bpm: 120\n",
        "automix: off\n",
        "sub_a = PolySynth(waveform: #sine, attack: 0.002, sustain: 1.0, release: 0.02)\n",
        "mid_b = PolySynth(waveform: #sine, attack: 0.002, sustain: 1.0, release: 0.02)\n",
        "lead_c = PolySynth(waveform: #sine, attack: 0.002, sustain: 1.0, release: 0.02)\n",
        "inner_bus = Bus(sub_a)\n",
        "outer_bus = Bus(inner_bus, mid_b)\n",
        "#hold 4bars {\n",
        "    sub_a [A3:16]\n",
        "    mid_b [E4:16]\n",
        "    lead_c [A5:16]\n",
        "}\n",
        "song {\n",
        "    #hold\n",
        "}\n",
    );
    let summary = rt
        .load_script_quantized(script, 0.0)
        .expect("load nested folder bus script");
    assert!(summary.contains("\"ok\":true"));

    let render_window = |rt: &mut WasmAudioRuntime| -> Vec<f32> {
        for _ in 0..48 {
            assert_eq!(rt.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);
        }
        let mut buf = Vec::with_capacity(8_192);
        for _ in 0..64 {
            assert_eq!(rt.render_planar_in_place(BLOCK_FRAMES), BLOCK_FRAMES);
            buf.extend_from_slice(rt.planar_left_slice(BLOCK_FRAMES));
        }
        let n = buf.len() as f32;
        for (i, sample) in buf.iter_mut().enumerate() {
            let hann = 0.5 * (1.0 - (core::f32::consts::TAU * (i as f32) / n).cos());
            *sample *= hann;
        }
        buf
    };

    // 1. Solo outer_bus (no mix {} block at all): sub_a (220 Hz) & mid_b (329.6 Hz) audible, lead_c (880 Hz) silent!
    assert!(assert_zero_alloc_step("solo outer_bus", || rt.set_track_solo("outer_bus", true)));
    let w_outer = render_window(&mut rt);
    let p220_outer = goertzel_power(&w_outer, 220.0);
    let p330_outer = goertzel_power(&w_outer, 329.63);
    let p880_outer = goertzel_power(&w_outer, 880.0);
    assert!(
        p220_outer > 1.0e-5 && p330_outer > 1.0e-5,
        "soloing outer_bus must keep nested sub_a and mid_b audible (p220={p220_outer}, p330={p330_outer})"
    );
    assert!(
        p880_outer < p220_outer * 1.0e-4,
        "soloing outer_bus must silence outside track lead_c (p880={p880_outer})"
    );

    // 2. Clear outer_bus solo, solo leaf sub_a: inner_bus & outer_bus stay open for sub_a, while mid_b & lead_c mute!
    assert!(assert_zero_alloc_step("unsolo outer_bus", || rt.set_track_solo("outer_bus", false)));
    assert!(assert_zero_alloc_step("solo sub_a", || rt.set_track_solo("sub_a", true)));
    let w_leaf = render_window(&mut rt);
    let p220_leaf = goertzel_power(&w_leaf, 220.0);
    let p330_leaf = goertzel_power(&w_leaf, 329.63);
    let p880_leaf = goertzel_power(&w_leaf, 880.0);
    assert!(
        p220_leaf > 1.0e-5,
        "soloing leaf sub_a must keep inner_bus + outer_bus open (p220={p220_leaf})"
    );
    assert!(
        p330_leaf < p220_leaf * 1.0e-4 && p880_leaf < p220_leaf * 1.0e-4,
        "soloing leaf sub_a must silence sibling mid_b ({p330_leaf}) and outside lead_c ({p880_leaf})"
    );

    // 3. Muting ancestor outer_bus must silence soloed descendant sub_a with 0 heap allocations!
    assert!(assert_zero_alloc_step("mute outer_bus", || rt
        .set_node_parameter("outer_bus", "muted", 1.0)));
    let w_muted = render_window(&mut rt);
    let peak_muted = w_muted.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak_muted < 1.0e-4,
        "muting ancestor outer_bus must silence all descendants, got peak={peak_muted}"
    );
}
