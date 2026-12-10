//! Gate R verification tests for embedded game-engine runtime optimizations in `tonalang`:
//! - Single-context `AudioRuntime::from_graph_embedded` + direct zero-copy interleaved rendering
//!   bit-exact parity against legacy planar + scope rendering;
//! - Pre-resolved `LiveParamHandle` (`resolve_live_param` / `set_live_param`) bit-exact parity
//!   across direct nodes, dotted inline FX chains, companion/automated tracks, and `bpm`;
//! - Stale `graph_epoch` and non-finite rejection + `update_parameters_live_batch` parity;
//! - Thread-local `GlobalAlloc` proof of strictly zero heap allocations on `set_live_param` and
//!   steady-state direct `render_interleaved_into`;
//! - `seek_to_beat_warm` automation catch-up and `enable_scope` preservation.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    sync::atomic::{AtomicUsize, Ordering},
};

use tonalang::{
    AudioRuntime, compile, embed,
    runtime::control_slicing::{
        FAST_AUTOMATION_CONTROL_FRAMES, MAX_AUTOMATION_CONTROL_FRAMES,
        MIN_AUTOMATION_CONTROL_FRAMES,
    },
};

const SAMPLE_RATE: f32 = 48_000.0;
const BLOCK_FRAMES: usize = 256;
const STEREO_SAMPLES_PER_BLOCK: usize = BLOCK_FRAMES * 2;
const PARITY_BLOCKS: usize = 32;

struct ThreadCountingAlloc;

static TLS_TEARDOWN_ALLOCS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static TRACKED_ALLOCS: Cell<Option<usize>> = const { Cell::new(None) };
}

// SAFETY: Delegates directly to `std::alloc::System` while counting allocations strictly
// in thread-local storage when tracking is enabled on the calling thread.
unsafe impl GlobalAlloc for ThreadCountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        match TRACKED_ALLOCS.try_with(|cell| {
            if let Some(count) = cell.get() {
                cell.set(Some(count.saturating_add(1)));
            }
        }) {
            Ok(()) => {}
            Err(_access_err) => {
                // Thread-local storage is already torn down during thread/process exit; record metric.
                TLS_TEARDOWN_ALLOCS.fetch_add(1, Ordering::Relaxed);
            }
        }
        // SAFETY: Forwarding to the system global allocator with identical layout.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Forwarding deallocation of pointers allocated by `System`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: ThreadCountingAlloc = ThreadCountingAlloc;

fn count_thread_allocs<F: FnOnce()>(f: F) -> usize {
    let teardown_before = TLS_TEARDOWN_ALLOCS.load(Ordering::Relaxed);
    TRACKED_ALLOCS.with(|c| c.set(Some(0)));
    f();
    let teardown_after = TLS_TEARDOWN_ALLOCS.load(Ordering::Relaxed);
    assert_eq!(
        teardown_after, teardown_before,
        "unexpected TLS teardown while counting thread allocations"
    );
    TRACKED_ALLOCS
        .with(|c| c.replace(None))
        .expect("thread allocation counter was initialized")
}

const DOTTED_FX_AND_AUTO_SCRIPT: &str = r#"
bpm: 120
seed: 4242
mastering: #raw

surf = Noise(#brown).lpf(320hz, res: 0.16).hpf(36hz).gain(0db)
rotor = Noise(#pink).lpf(420hz).tremolo(rate: 14.0, depth: 0.65).gain(0db)
shaft = Osc(#saw, freq: 290hz).distortion(drive: 0.30).lpf(2200hz).gain(0db)

mix {
    surf -6db
    rotor -8db
    shaft -10db
}

#bed 4bars {
    surf.gain -4.0db -> -1.0db over 8beats #sine -> -4.0db over 8beats #sine
}

song {
    #bed
}
"#;

const LOOPING_SONG_SCRIPT: &str = r#"
bpm: 124
seed: 1337
mastering: #raw

lead = PolySynth(waveform: #saw).lpf(1800hz, res: 0.25)
bass = PolySynth(waveform: #square).lpf(420hz, res: 0.15)

mix {
    lead -4db pan: 0.15
    bass -3db
}

#groove 2bars {
    lead [C4 E4 G4 B4 A4 G4 E4 D4]
    bass [C2 _ G1 _ A1 _ E1 _]
    lead.lpf.cutoff 800hz -> 3200hz over 4beats #linear -> 1000hz over 4beats #linear
}

song {
    #groove
}
"#;

fn compile_ok(source: &str) -> tonalang::types::CompiledGraph {
    let res = compile(source);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "unexpected compile errors: {:?}",
        res.diagnostics
    );
    res.graph.expect("compiled graph")
}

fn peak_abs(samples: &[f32]) -> f32 {
    samples
        .iter()
        .copied()
        .fold(0.0_f32, |acc, s| acc.max(s.abs()))
}

#[test]
fn gate_r_direct_interleaved_bit_exact_with_planar_and_scope() {
    for (label, source, enable_loop) in [
        ("dotted_fx_ambient", DOTTED_FX_AND_AUTO_SCRIPT, true),
        ("looping_song", LOOPING_SONG_SCRIPT, true),
        ("non_looping_song", LOOPING_SONG_SCRIPT, false),
    ] {
        let mut graph = compile_ok(source);
        graph.loop_enabled = enable_loop;
        if enable_loop {
            graph.loop_region_beats = Some((0.0, 4.0));
        }

        let mut fast_rt = AudioRuntime::from_graph_embedded(SAMPLE_RATE, graph.clone());
        assert!(!fast_rt.enable_scope);
        assert!(!fast_rt.enable_render_timing);
        assert!(!fast_rt.enable_spectrum);
        assert!(!fast_rt.context.state.parallel_enabled);
        #[cfg(not(target_arch = "wasm32"))]
        assert_eq!(
            fast_rt.context.state.thread_pool.worker_count(),
            0,
            "from_graph_embedded must spawn 0 internal OS worker threads"
        );
        assert!(
            fast_rt.context.state.pool.stats().audio_pool_free <= 64,
            "from_graph_embedded must use compact EmbeddedVoice pool (got {} free audio buffers)",
            fast_rt.context.state.pool.stats().audio_pool_free
        );
        fast_rt.play();

        let mut ref_rt = AudioRuntime::new(SAMPLE_RATE);
        ref_rt.enable_spectrum = false;
        ref_rt.load_graph(graph, false);
        ref_rt.play();

        let mut fast_buf = vec![0.0_f32; STEREO_SAMPLES_PER_BLOCK];
        let mut ref_l = vec![0.0_f32; BLOCK_FRAMES];
        let mut ref_r = vec![0.0_f32; BLOCK_FRAMES];
        let mut max_peak = 0.0_f32;

        for block_idx in 0..PARITY_BLOCKS {
            let fast_frames = fast_rt.render_interleaved_into(&mut fast_buf);
            let ref_frames = ref_rt.render_planar_into(&mut ref_l, &mut ref_r);
            assert_eq!(
                fast_frames, ref_frames,
                "{label} block {block_idx}: rendered frame count mismatch"
            );
            for f in 0..fast_frames {
                let fl = fast_buf[f * 2];
                let fr = fast_buf[f * 2 + 1];
                assert_eq!(
                    fl.to_bits(),
                    ref_l[f].to_bits(),
                    "{label} block {block_idx} frame {f} L mismatch ({fl} vs {})",
                    ref_l[f]
                );
                assert_eq!(
                    fr.to_bits(),
                    ref_r[f].to_bits(),
                    "{label} block {block_idx} frame {f} R mismatch ({fr} vs {})",
                    ref_r[f]
                );
            }
            max_peak = max_peak.max(peak_abs(&fast_buf));
        }
        assert!(
            max_peak > 1.0e-3,
            "{label}: rendered output must be audible (peak={max_peak})"
        );
    }
}

#[test]
fn gate_r_render_script_matches_reference_runtime_bit_exact() {
    let rendered = embed::render_script(LOOPING_SONG_SCRIPT, SAMPLE_RATE, Some(0.5))
        .expect("render_script must succeed");
    assert_eq!(rendered.frames(), 24_000);
    assert_eq!(rendered.samples.len(), rendered.frames() * 2);
    assert!(peak_abs(&rendered.samples) > 1.0e-3);

    let graph = compile_ok(LOOPING_SONG_SCRIPT);
    let mut ref_rt = AudioRuntime::new(SAMPLE_RATE);
    ref_rt.enable_spectrum = false;
    ref_rt.load_graph(graph, false);
    ref_rt.play();
    let mut left = vec![0.0_f32; rendered.frames()];
    let mut right = vec![0.0_f32; rendered.frames()];
    ref_rt.process(&mut left, &mut right);

    for f in 0..rendered.frames() {
        assert_eq!(
            rendered.samples[f * 2].to_bits(),
            left[f].to_bits(),
            "render_script L mismatch at frame {f}"
        );
        assert_eq!(
            rendered.samples[f * 2 + 1].to_bits(),
            right[f].to_bits(),
            "render_script R mismatch at frame {f}"
        );
    }

    let loop_cfg = embed::SeamlessLoopConfig {
        target_secs: 1.0,
        min_secs: 1.0,
        max_secs: 2.0,
        crossfade_secs: 0.05,
        ..embed::SeamlessLoopConfig::default()
    };
    let seamless = embed::render_seamless_loop(DOTTED_FX_AND_AUTO_SCRIPT, SAMPLE_RATE, &loop_cfg)
        .expect("render_seamless_loop must succeed");
    assert_eq!(seamless.frames(), 48_000);
    assert!(seamless.samples.iter().all(|s| s.is_finite()));
    assert!(peak_abs(&seamless.samples) > 1.0e-3);
}

#[test]
fn gate_r_live_param_handle_bit_exact_parity_direct_dotted_fx_and_fallback() {
    let graph = compile_ok(DOTTED_FX_AND_AUTO_SCRIPT);

    let mut handle_rt = AudioRuntime::from_graph_embedded(SAMPLE_RATE, graph.clone());
    let mut legacy_rt = AudioRuntime::from_graph_embedded(SAMPLE_RATE, graph.clone());
    let mut unmod_rt = AudioRuntime::from_graph_embedded(SAMPLE_RATE, graph);
    handle_rt.play();
    legacy_rt.play();
    unmod_rt.play();

    let h_surf_lpf = handle_rt
        .resolve_live_param("surf.lpf", "cutoff")
        .expect("resolve surf.lpf cutoff");
    let h_rotor_rate = handle_rt
        .resolve_live_param("rotor.tremolo", "rate")
        .expect("resolve rotor.tremolo rate");
    let h_shaft_freq = handle_rt
        .resolve_live_param("shaft", "freq")
        .expect("resolve shaft freq");
    let h_shaft_drive = handle_rt
        .resolve_live_param("shaft.distortion", "drive")
        .expect("resolve shaft.distortion drive");
    let h_surf_gain = handle_rt
        .resolve_live_param("surf", "gain")
        .expect("resolve automated surf gain");
    let h_bpm = handle_rt
        .resolve_live_param("master", "bpm")
        .expect("resolve master bpm");

    assert!(
        h_surf_lpf.uses_direct_fast_path(),
        "surf.lpf.cutoff must take direct fast path even though surf.gain is automated"
    );
    assert!(h_rotor_rate.uses_direct_fast_path());
    assert!(h_shaft_freq.uses_direct_fast_path());
    assert!(h_shaft_drive.uses_direct_fast_path());
    assert!(
        !h_surf_gain.uses_direct_fast_path(),
        "automated surf.gain must route through automation-superseding fallback"
    );
    assert!(
        handle_rt
            .resolve_live_param("nonexistent_node", "cutoff")
            .is_none()
    );

    let mut buf_handle = vec![0.0_f32; STEREO_SAMPLES_PER_BLOCK];
    let mut buf_legacy = vec![0.0_f32; STEREO_SAMPLES_PER_BLOCK];
    let mut buf_unmod = vec![0.0_f32; STEREO_SAMPLES_PER_BLOCK];
    let mut total_mod_diff = 0.0_f64;

    for step in 0..24_usize {
        let t = (step as f32) / 23.0;
        let cutoff = 240.0 + 1_400.0 * t;
        let rate = 8.0 + 10.0 * t;
        let freq = 260.0 + 240.0 * t;
        let drive = 0.25 + 0.50 * t;
        let bpm = 118.0 + 12.0 * t;

        assert!(handle_rt.set_live_param(&h_surf_lpf, cutoff));
        assert!(handle_rt.set_live_param(&h_rotor_rate, rate));
        assert!(handle_rt.set_live_param(&h_shaft_freq, freq));
        assert!(handle_rt.set_live_param(&h_shaft_drive, drive));
        assert!(handle_rt.set_live_param(&h_bpm, bpm));
        if step == 12 {
            assert!(handle_rt.set_live_param(&h_surf_gain, 0.5));
        }

        legacy_rt.update_parameter_live("surf.lpf", "cutoff", cutoff);
        legacy_rt.update_parameter_live("rotor.tremolo", "rate", rate);
        legacy_rt.update_parameter_live("shaft", "freq", freq);
        legacy_rt.update_parameter_live("shaft.distortion", "drive", drive);
        legacy_rt.update_parameter_live("master", "bpm", bpm);
        if step == 12 {
            legacy_rt.update_parameter_live("surf", "gain", 0.5);
        }

        handle_rt.render_interleaved_into(&mut buf_handle);
        legacy_rt.render_interleaved_into(&mut buf_legacy);
        unmod_rt.render_interleaved_into(&mut buf_unmod);

        for i in 0..STEREO_SAMPLES_PER_BLOCK {
            assert_eq!(
                buf_handle[i].to_bits(),
                buf_legacy[i].to_bits(),
                "step {step} sample {i}: set_live_param diverged from update_parameter_live ({} vs {})",
                buf_handle[i],
                buf_legacy[i]
            );
            total_mod_diff += f64::from((buf_handle[i] - buf_unmod[i]).abs());
        }
    }

    assert!(
        total_mod_diff > 10.0,
        "live parameter sweep must audibly modulate output (diff={total_mod_diff})"
    );
}

#[test]
fn gate_r_live_param_stale_epoch_non_finite_and_batch_parity() {
    let graph = compile_ok(DOTTED_FX_AND_AUTO_SCRIPT);
    let mut rt = AudioRuntime::from_graph_embedded(SAMPLE_RATE, graph.clone());
    let handle = rt
        .resolve_live_param("shaft", "freq")
        .expect("resolve shaft freq");
    let epoch_before = handle.graph_epoch();

    assert!(!rt.set_live_param(&handle, f32::NAN));
    assert!(!rt.set_live_param(&handle, f32::INFINITY));
    assert!(!rt.set_live_param(&handle, f32::NEG_INFINITY));
    assert!(rt.set_live_param(&handle, 440.0));

    // Reload increments graph_epoch, invalidates previous handles, and preserves embedded mode.
    rt.load_graph(graph.clone(), false);
    assert!(!rt.context.state.parallel_enabled);
    #[cfg(not(target_arch = "wasm32"))]
    assert_eq!(rt.context.state.thread_pool.worker_count(), 0);
    assert!(rt.context.state.pool.stats().audio_pool_free <= 64);
    assert!(!rt.set_live_param(&handle, 512.0));
    let fresh = rt
        .resolve_live_param("shaft", "freq")
        .expect("re-resolve after reload");
    assert_ne!(fresh.graph_epoch(), epoch_before);
    assert!(rt.set_live_param(&fresh, 512.0));

    // Batched updates match sequential updates bit-for-bit.
    let mut batch_rt = AudioRuntime::from_graph_embedded(SAMPLE_RATE, graph.clone());
    let mut seq_rt = AudioRuntime::from_graph_embedded(SAMPLE_RATE, graph);
    batch_rt.play();
    seq_rt.play();

    let updates = [
        ("surf.lpf", "cutoff", 520.0_f32),
        ("rotor.tremolo", "rate", 15.5_f32),
        ("shaft", "freq", 380.0_f32),
        ("shaft.distortion", "drive", 0.55_f32),
    ];
    batch_rt.update_parameters_live_batch(&updates);
    for &(t, p, v) in &updates {
        seq_rt.update_parameter_live(t, p, v);
    }

    let mut b_buf = vec![0.0_f32; STEREO_SAMPLES_PER_BLOCK * 4];
    let mut s_buf = vec![0.0_f32; STEREO_SAMPLES_PER_BLOCK * 4];
    batch_rt.render_interleaved_into(&mut b_buf);
    seq_rt.render_interleaved_into(&mut s_buf);
    for i in 0..b_buf.len() {
        assert_eq!(b_buf[i].to_bits(), s_buf[i].to_bits());
    }
}

#[test]
fn gate_r_live_param_and_direct_interleaved_zero_heap_allocations() {
    let mut graph = compile_ok(DOTTED_FX_AND_AUTO_SCRIPT);
    graph.loop_enabled = true;
    graph.loop_region_beats = Some((0.0, 16.0));

    let mut rt = AudioRuntime::from_graph_embedded(SAMPLE_RATE, graph);
    rt.play();

    let h_lpf = rt
        .resolve_live_param("surf.lpf", "cutoff")
        .expect("surf.lpf");
    let h_rate = rt
        .resolve_live_param("rotor.tremolo", "rate")
        .expect("rotor.tremolo");
    let h_freq = rt.resolve_live_param("shaft", "freq").expect("shaft");
    let h_drive = rt
        .resolve_live_param("shaft.distortion", "drive")
        .expect("shaft.distortion");
    assert!(h_lpf.uses_direct_fast_path());
    assert!(h_rate.uses_direct_fast_path());
    assert!(h_freq.uses_direct_fast_path());
    assert!(h_drive.uses_direct_fast_path());

    // Warm up automation dispatch cache and internal engine buffers before measuring.
    let mut buf = vec![0.0_f32; STEREO_SAMPLES_PER_BLOCK];
    for _ in 0..8 {
        rt.render_interleaved_into(&mut buf);
    }

    let param_allocs = count_thread_allocs(|| {
        for i in 0..128_usize {
            let t = (i as f32) / 127.0;
            assert!(rt.set_live_param(&h_lpf, 240.0 + 300.0 * t));
            assert!(rt.set_live_param(&h_rate, 12.0 + 4.0 * t));
            assert!(rt.set_live_param(&h_freq, 290.0 + 170.0 * t));
            assert!(rt.set_live_param(&h_drive, 0.25 + 0.35 * t));
        }
    });
    assert_eq!(
        param_allocs, 0,
        "set_live_param direct fast path must perform strictly 0 heap allocations"
    );

    let render_allocs = count_thread_allocs(|| {
        for i in 0..32_usize {
            let t = (i as f32) / 31.0;
            assert!(rt.set_live_param(&h_lpf, 250.0 + 200.0 * t));
            assert!(rt.set_live_param(&h_freq, 300.0 + 100.0 * t));
            let rendered = rt.render_interleaved_into(&mut buf);
            assert_eq!(rendered, BLOCK_FRAMES);
        }
    });
    assert_eq!(
        render_allocs, 0,
        "steady-state direct interleaved render + set_live_param must perform 0 heap allocations"
    );
}

#[test]
fn gate_r_seek_to_beat_warm_preserves_scope_flag_and_catches_up_audio() {
    let graph = compile_ok(LOOPING_SONG_SCRIPT);

    for initial_scope in [false, true] {
        let mut rt = AudioRuntime::from_graph_embedded(SAMPLE_RATE, graph.clone());
        rt.enable_scope = initial_scope;
        rt.play();
        rt.seek_to_beat_warm(4.5, 1.0);

        assert_eq!(
            rt.enable_scope, initial_scope,
            "seek_to_beat_warm must restore enable_scope to its pre-seek value"
        );
        assert!(
            (rt.current_beat - 4.5).abs() < 0.05,
            "expected current_beat near 4.5, got {}",
            rt.current_beat
        );
        let mut buf = vec![0.0_f32; STEREO_SAMPLES_PER_BLOCK * 8];
        rt.render_interleaved_into(&mut buf);
        assert!(buf.iter().all(|s| s.is_finite()));
        assert!(
            peak_abs(&buf) > 1.0e-3,
            "warm-seeked song should produce audible output immediately"
        );
    }
}

#[test]
fn gate_r_set_automation_control_frames_reduces_passes_and_clamps() {
    let mut graph = compile_ok(DOTTED_FX_AND_AUTO_SCRIPT);
    graph.loop_enabled = true;
    graph.loop_region_beats = Some((0.0, 16.0));

    let mut rt_32 = AudioRuntime::from_graph_embedded(SAMPLE_RATE, graph.clone());
    assert_eq!(
        rt_32.automation_control_frames(),
        FAST_AUTOMATION_CONTROL_FRAMES
    );
    rt_32.play();

    let mut rt_256 = AudioRuntime::from_graph_embedded(SAMPLE_RATE, graph);
    rt_256.set_automation_control_frames(0);
    assert_eq!(
        rt_256.automation_control_frames(),
        MIN_AUTOMATION_CONTROL_FRAMES
    );
    rt_256.set_automation_control_frames(MIN_AUTOMATION_CONTROL_FRAMES);
    assert_eq!(
        rt_256.automation_control_frames(),
        MIN_AUTOMATION_CONTROL_FRAMES
    );
    rt_256.set_automation_control_frames(MAX_AUTOMATION_CONTROL_FRAMES);
    assert_eq!(
        rt_256.automation_control_frames(),
        MAX_AUTOMATION_CONTROL_FRAMES
    );
    rt_256.set_automation_control_frames(MAX_AUTOMATION_CONTROL_FRAMES + 1);
    assert_eq!(
        rt_256.automation_control_frames(),
        MAX_AUTOMATION_CONTROL_FRAMES
    );
    rt_256.set_automation_control_frames(usize::MAX);
    assert_eq!(
        rt_256.automation_control_frames(),
        MAX_AUTOMATION_CONTROL_FRAMES
    );
    rt_256.set_automation_control_frames(BLOCK_FRAMES);
    assert_eq!(rt_256.automation_control_frames(), BLOCK_FRAMES);
    rt_256.play();

    let mut buf_32 = vec![0.0_f32; STEREO_SAMPLES_PER_BLOCK];
    let mut buf_256 = vec![0.0_f32; STEREO_SAMPLES_PER_BLOCK];
    for _ in 0..8 {
        rt_32.render_interleaved_into(&mut buf_32);
        rt_256.render_interleaved_into(&mut buf_256);
    }

    let passes_32_before = rt_32.engine_pass_count();
    let passes_256_before = rt_256.engine_pass_count();
    let allocs_256 = count_thread_allocs(|| {
        for _ in 0..16 {
            rt_256.render_interleaved_into(&mut buf_256);
        }
    });
    for _ in 0..16 {
        rt_32.render_interleaved_into(&mut buf_32);
    }
    assert_eq!(
        allocs_256, 0,
        "256-frame automation grid must be zero-alloc"
    );
    assert_eq!(rt_256.engine_pass_count() - passes_256_before, 16);
    assert_eq!(
        rt_32.engine_pass_count() - passes_32_before,
        16 * (BLOCK_FRAMES / FAST_AUTOMATION_CONTROL_FRAMES) as u64
    );
    assert!(buf_256.iter().all(|s| s.is_finite()));
    assert!(peak_abs(&buf_256) > 1.0e-3);
}

const STATIC_UNAUTOMATED_SCRIPT: &str = r#"
bpm: 120
seed: 77
mastering: #raw

tone = Osc(#sine, freq: 220hz).lpf(1200hz).gain(-6db)
mix { tone 0db }
#hold 4bars {}
song { #hold }
"#;

const PARAM_LOCK_AND_AUTO_SCRIPT: &str = r#"
bpm: 124
seed: 909
mastering: #raw

lead = PolySynth(waveform: #saw).lpf(1600hz, res: 0.2)
mix { lead -4db }
#locks 2bars {
    lead [C4(cutoff: 400hz) E4(cutoff: 2400hz) G4(cutoff: 700hz) B4(cutoff: 3200hz)]
    lead.gain -8.0db -> -2.0db over 4beats #linear
}
song { #locks }
"#;

#[test]
fn gate_r_automation_control_frames_boundary_conditions() {
    const UNALIGNED_PREFIX_FRAMES: usize = 37;
    const NON_POW2_GRID_SMALL: usize = 100;
    const NON_POW2_GRID_LARGE: usize = 300;
    const STEREO_CH: usize = 2;

    // 1. Minimum boundary (1 frame): sample-accurate 256 passes/block when automated, zero-alloc.
    let mut auto_graph = compile_ok(DOTTED_FX_AND_AUTO_SCRIPT);
    auto_graph.loop_enabled = true;
    auto_graph.loop_region_beats = Some((0.0, 16.0));

    let mut rt_min = AudioRuntime::from_graph_embedded(SAMPLE_RATE, auto_graph.clone());
    rt_min.set_automation_control_frames(MIN_AUTOMATION_CONTROL_FRAMES);
    rt_min.play();
    let mut block_buf = vec![0.0_f32; STEREO_SAMPLES_PER_BLOCK];
    rt_min.render_interleaved_into(&mut block_buf);
    let passes_before = rt_min.engine_pass_count();
    let allocs_min = count_thread_allocs(|| {
        rt_min.render_interleaved_into(&mut block_buf);
    });
    assert_eq!(allocs_min, 0, "1-frame automation grid must be zero-alloc");
    assert_eq!(
        rt_min.engine_pass_count() - passes_before,
        BLOCK_FRAMES as u64,
        "1-frame grid with active short automation must execute 1 pass per sample frame"
    );
    assert!(block_buf.iter().all(|s| s.is_finite()));
    assert!(peak_abs(&block_buf) > 1.0e-3);

    // 2. Minimum boundary (1 frame) with NO short automation must stay 1 pass/block.
    let static_graph = compile_ok(STATIC_UNAUTOMATED_SCRIPT);
    let mut rt_static = AudioRuntime::from_graph_embedded(SAMPLE_RATE, static_graph);
    rt_static.set_automation_control_frames(MIN_AUTOMATION_CONTROL_FRAMES);
    rt_static.play();
    let static_before = rt_static.engine_pass_count();
    rt_static.render_interleaved_into(&mut block_buf);
    assert_eq!(
        rt_static.engine_pass_count() - static_before,
        1,
        "1-frame grid without active automation must not sub-slice blocks"
    );

    // 3. Mid-stream switch after unaligned 37-frame prefix onto non-power-of-two grid (100):
    //    37 -> 100 (63 frames), 100 -> 200 (100 frames), 200 -> 293 (93 frames) => 3 passes.
    let mut rt_unaligned = AudioRuntime::from_graph_embedded(SAMPLE_RATE, auto_graph.clone());
    rt_unaligned.play();
    let mut prefix_buf = vec![0.0_f32; UNALIGNED_PREFIX_FRAMES * STEREO_CH];
    assert_eq!(
        rt_unaligned.render_interleaved_into(&mut prefix_buf),
        UNALIGNED_PREFIX_FRAMES
    );
    rt_unaligned.set_automation_control_frames(NON_POW2_GRID_SMALL);
    let unaligned_before = rt_unaligned.engine_pass_count();
    assert_eq!(
        rt_unaligned.render_interleaved_into(&mut block_buf),
        BLOCK_FRAMES
    );
    assert_eq!(
        rt_unaligned.engine_pass_count() - unaligned_before,
        3,
        "unaligned 37-frame offset with period 100 must split 256 frames into 63 + 100 + 93"
    );

    // 4. Non-divisor grid > BLOCK_FRAMES (300): block 0 = 1 pass (256), block 1 = 2 passes (44 + 212).
    let mut rt_large = AudioRuntime::from_graph_embedded(SAMPLE_RATE, auto_graph.clone());
    rt_large.set_automation_control_frames(NON_POW2_GRID_LARGE);
    rt_large.play();
    let b0_before = rt_large.engine_pass_count();
    rt_large.render_interleaved_into(&mut block_buf);
    assert_eq!(rt_large.engine_pass_count() - b0_before, 1);
    let b1_before = rt_large.engine_pass_count();
    rt_large.render_interleaved_into(&mut block_buf);
    assert_eq!(rt_large.engine_pass_count() - b1_before, 2);

    // 5. Setting survives stop(), seek_to_beat_warm(), cold load_graph(), and hot reload.
    rt_large.set_automation_control_frames(BLOCK_FRAMES);
    rt_large.stop();
    assert_eq!(rt_large.automation_control_frames(), BLOCK_FRAMES);
    rt_large.play();
    rt_large.seek_to_beat_warm(2.0, 0.25);
    assert_eq!(rt_large.automation_control_frames(), BLOCK_FRAMES);
    rt_large.load_graph(auto_graph.clone(), false);
    assert_eq!(rt_large.automation_control_frames(), BLOCK_FRAMES);
    rt_large.load_graph(auto_graph, true);
    assert_eq!(rt_large.automation_control_frames(), BLOCK_FRAMES);

    // 6a. Unaligned 124 BPM loop wrap on automated ambient voice (4 beats = 92,903 frames,
    //     92,903 % 256 = 231) stays finite, audible, and strictly 0-alloc across the wrap.
    let mut wrap_auto_graph = compile_ok(DOTTED_FX_AND_AUTO_SCRIPT);
    wrap_auto_graph.bpm = 124.0;
    wrap_auto_graph.loop_enabled = true;
    wrap_auto_graph.loop_region_beats = Some((0.0, 4.0));
    let mut rt_wrap_auto = AudioRuntime::from_graph_embedded(SAMPLE_RATE, wrap_auto_graph);
    rt_wrap_auto.set_automation_control_frames(BLOCK_FRAMES);
    rt_wrap_auto.play();
    rt_wrap_auto.seek_to_beat_warm(3.96, 0.25);
    rt_wrap_auto.render_interleaved_into(&mut block_buf);
    let wrap_auto_allocs = count_thread_allocs(|| {
        for _ in 0..12 {
            assert_eq!(
                rt_wrap_auto.render_interleaved_into(&mut block_buf),
                BLOCK_FRAMES
            );
        }
    });
    assert_eq!(
        wrap_auto_allocs, 0,
        "unaligned 124 BPM automated loop wrap must remain strictly zero-alloc"
    );
    assert!(block_buf.iter().all(|s| s.is_finite()));
    assert!(peak_abs(&block_buf) > 1.0e-3);

    // 6b. Unaligned 124 BPM loop wrap on sequenced PolySynth song stays finite, audible, and
    //     zero-alloc once automation dispatch caches & MPE maps are warmed across one wrap.
    let mut wrap_graph = compile_ok(LOOPING_SONG_SCRIPT);
    wrap_graph.loop_enabled = true;
    wrap_graph.loop_region_beats = Some((0.0, 4.0));
    let mut rt_wrap = AudioRuntime::from_graph_embedded(SAMPLE_RATE, wrap_graph);
    rt_wrap.set_automation_control_frames(BLOCK_FRAMES);
    rt_wrap.play();
    rt_wrap.seek_to_beat_warm(3.96, 0.25);
    for _ in 0..12 {
        assert_eq!(
            rt_wrap.render_interleaved_into(&mut block_buf),
            BLOCK_FRAMES
        );
    }
    rt_wrap.seek_to_beat_warm(3.96, 0.25);
    rt_wrap.render_interleaved_into(&mut block_buf);
    let wrap_allocs = count_thread_allocs(|| {
        for _ in 0..12 {
            assert_eq!(
                rt_wrap.render_interleaved_into(&mut block_buf),
                BLOCK_FRAMES
            );
        }
    });
    assert_eq!(
        wrap_allocs, 0,
        "warmed unaligned 124 BPM song loop wrap must remain zero-alloc"
    );
    assert!(block_buf.iter().all(|s| s.is_finite()));
    assert!(peak_abs(&block_buf) > 1.0e-3);

    // 7. Max grid (4096) still preserves sample-accurate mid-block parameter-lock pass boundaries.
    let lock_graph = compile_ok(PARAM_LOCK_AND_AUTO_SCRIPT);
    let mut rt_locks = AudioRuntime::from_graph_embedded(SAMPLE_RATE, lock_graph);
    rt_locks.set_automation_control_frames(MAX_AUTOMATION_CONTROL_FRAMES);
    rt_locks.play();
    let total_blocks = 200_u64;
    let lock_passes_before = rt_locks.engine_pass_count();
    for _ in 0..total_blocks {
        rt_locks.render_interleaved_into(&mut block_buf);
    }
    let lock_passes = rt_locks.engine_pass_count() - lock_passes_before;
    assert!(
        lock_passes > total_blocks,
        "MAX_AUTOMATION_CONTROL_FRAMES must still split passes at mid-block parameter locks (got {lock_passes} passes for {total_blocks} blocks)"
    );

    // 8. Bit-exact parity of seek_to_beat_warm direct-interleaved preroll vs studio context preroll.
    let song_graph = compile_ok(LOOPING_SONG_SCRIPT);
    let mut rt_emb_seek = AudioRuntime::from_graph_embedded(SAMPLE_RATE, song_graph.clone());
    let mut rt_ref_seek = AudioRuntime::new(SAMPLE_RATE);
    rt_ref_seek.enable_spectrum = false;
    rt_ref_seek.load_graph(song_graph, false);
    rt_emb_seek.play();
    rt_ref_seek.play();
    rt_emb_seek.seek_to_beat_warm(4.5, 0.5);
    rt_ref_seek.seek_to_beat_warm(4.5, 0.5);
    let mut emb_after = vec![0.0_f32; STEREO_SAMPLES_PER_BLOCK * 4];
    let mut ref_l = vec![0.0_f32; BLOCK_FRAMES * 4];
    let mut ref_r = vec![0.0_f32; BLOCK_FRAMES * 4];
    rt_emb_seek.render_interleaved_into(&mut emb_after);
    rt_ref_seek.render_planar_into(&mut ref_l, &mut ref_r);
    for f in 0..(BLOCK_FRAMES * 4) {
        assert_eq!(
            emb_after[f * 2].to_bits(),
            ref_l[f].to_bits(),
            "post-warm-seek L diverged at frame {f}"
        );
        assert_eq!(
            emb_after[f * 2 + 1].to_bits(),
            ref_r[f].to_bits(),
            "post-warm-seek R diverged at frame {f}"
        );
    }
}

#[test]
#[ignore = "manual release benchmark: run with --release -- --ignored --nocapture"]
fn bench_embedded_game_runtime_optimizations() {
    use std::time::Instant;

    let mut ambient_graph = compile_ok(DOTTED_FX_AND_AUTO_SCRIPT);
    ambient_graph.loop_enabled = true;
    ambient_graph.loop_region_beats = Some((0.0, 16.0));

    let mut song_graph = compile_ok(LOOPING_SONG_SCRIPT);
    song_graph.loop_enabled = true;
    song_graph.loop_region_beats = Some((0.0, 8.0));

    // 1. Live param modulation throughput: legacy update_parameter_live vs batch vs LiveParamHandle.
    let mut rt_legacy = AudioRuntime::from_graph_embedded(SAMPLE_RATE, ambient_graph.clone());
    let mut rt_batch = AudioRuntime::from_graph_embedded(SAMPLE_RATE, ambient_graph.clone());
    let mut rt_handle = AudioRuntime::from_graph_embedded(SAMPLE_RATE, ambient_graph.clone());
    let h_lpf = rt_handle
        .resolve_live_param("surf.lpf", "cutoff")
        .expect("lpf");
    let h_rate = rt_handle
        .resolve_live_param("rotor.tremolo", "rate")
        .expect("rate");
    let h_freq = rt_handle.resolve_live_param("shaft", "freq").expect("freq");
    let h_drive = rt_handle
        .resolve_live_param("shaft.distortion", "drive")
        .expect("drive");

    let param_iters = 20_000_usize;
    let t0 = Instant::now();
    for i in 0..param_iters {
        let t = (i & 255) as f32 / 255.0;
        rt_legacy.update_parameter_live("surf.lpf", "cutoff", 240.0 + 300.0 * t);
        rt_legacy.update_parameter_live("rotor.tremolo", "rate", 12.0 + 4.0 * t);
        rt_legacy.update_parameter_live("shaft", "freq", 290.0 + 170.0 * t);
        rt_legacy.update_parameter_live("shaft.distortion", "drive", 0.25 + 0.35 * t);
    }
    let legacy_param_ns = t0.elapsed().as_nanos() as f64 / (param_iters * 4) as f64;

    let t1 = Instant::now();
    for i in 0..param_iters {
        let t = (i & 255) as f32 / 255.0;
        let batch = [
            ("surf.lpf", "cutoff", 240.0 + 300.0 * t),
            ("rotor.tremolo", "rate", 12.0 + 4.0 * t),
            ("shaft", "freq", 290.0 + 170.0 * t),
            ("shaft.distortion", "drive", 0.25 + 0.35 * t),
        ];
        rt_batch.update_parameters_live_batch(&batch);
    }
    let batch_param_ns = t1.elapsed().as_nanos() as f64 / (param_iters * 4) as f64;

    let t2 = Instant::now();
    for i in 0..param_iters {
        let t = (i & 255) as f32 / 255.0;
        let ok = rt_handle.set_live_param(&h_lpf, 240.0 + 300.0 * t)
            & rt_handle.set_live_param(&h_rate, 12.0 + 4.0 * t)
            & rt_handle.set_live_param(&h_freq, 290.0 + 170.0 * t)
            & rt_handle.set_live_param(&h_drive, 0.25 + 0.35 * t);
        core::hint::black_box(ok);
    }
    let handle_param_ns = t2.elapsed().as_nanos() as f64 / (param_iters * 4) as f64;

    // 2. Steady-state 256-frame block rendering: legacy planar+scope+timing vs direct interleaved.
    let render_blocks = 2_000_usize;
    let mut rt_planar = AudioRuntime::new(SAMPLE_RATE);
    rt_planar.enable_spectrum = false;
    rt_planar.load_graph(ambient_graph.clone(), false);
    rt_planar.play();

    let mut rt_direct = AudioRuntime::from_graph_embedded(SAMPLE_RATE, ambient_graph.clone());
    rt_direct.play();

    let mut rt_direct_256 = AudioRuntime::from_graph_embedded(SAMPLE_RATE, ambient_graph);
    rt_direct_256.set_automation_control_frames(BLOCK_FRAMES);
    rt_direct_256.play();

    let mut buf_l = vec![0.0_f32; BLOCK_FRAMES];
    let mut buf_r = vec![0.0_f32; BLOCK_FRAMES];
    let mut buf_interleaved = vec![0.0_f32; STEREO_SAMPLES_PER_BLOCK];

    // Warm up
    for _ in 0..16 {
        rt_planar.render_planar_into(&mut buf_l, &mut buf_r);
        rt_direct.render_interleaved_into(&mut buf_interleaved);
        rt_direct_256.render_interleaved_into(&mut buf_interleaved);
    }

    let t3 = Instant::now();
    for _ in 0..render_blocks {
        rt_planar.render_planar_into(&mut buf_l, &mut buf_r);
        for f in 0..BLOCK_FRAMES {
            buf_interleaved[f * 2] = buf_l[f];
            buf_interleaved[f * 2 + 1] = buf_r[f];
        }
        core::hint::black_box(&buf_interleaved);
    }
    let planar_block_us = t3.elapsed().as_secs_f64() * 1e6 / render_blocks as f64;

    let t4 = Instant::now();
    for _ in 0..render_blocks {
        rt_direct.render_interleaved_into(&mut buf_interleaved);
        core::hint::black_box(&buf_interleaved);
    }
    let direct_block_us = t4.elapsed().as_secs_f64() * 1e6 / render_blocks as f64;

    let t4b = Instant::now();
    for _ in 0..render_blocks {
        rt_direct_256.render_interleaved_into(&mut buf_interleaved);
        core::hint::black_box(&buf_interleaved);
    }
    let direct_256_block_us = t4b.elapsed().as_secs_f64() * 1e6 / render_blocks as f64;

    // 3. Cold runtime instantiation + graph load: legacy studio AudioRuntime::new+load_graph vs
    // compact single-threaded AudioRuntime::from_graph_embedded.
    let init_iters = 20_usize;
    let t_legacy_init = Instant::now();
    for _ in 0..init_iters {
        let mut rt = AudioRuntime::new(SAMPLE_RATE);
        rt.enable_spectrum = false;
        rt.load_graph(song_graph.clone(), false);
        core::hint::black_box(rt.engine_pass_count());
    }
    let legacy_init_us = t_legacy_init.elapsed().as_secs_f64() * 1e6 / init_iters as f64;

    let t5 = Instant::now();
    for _ in 0..init_iters {
        let rt = AudioRuntime::from_graph_embedded(SAMPLE_RATE, song_graph.clone());
        core::hint::black_box(rt.engine_pass_count());
    }
    let cold_init_us = t5.elapsed().as_secs_f64() * 1e6 / init_iters as f64;

    // 4. Warm mid-song seek (`seek_to_beat_warm`) with 1.0 beat preroll.
    let seek_iters = 20_usize;
    let mut rt_seek = AudioRuntime::from_graph_embedded(SAMPLE_RATE, song_graph);
    rt_seek.play();
    let t6 = Instant::now();
    for i in 0..seek_iters {
        let beat = 2.0 + ((i % 4) as f64);
        rt_seek.seek_to_beat_warm(beat, 1.0);
        core::hint::black_box(rt_seek.current_beat);
    }
    let warm_seek_us = t6.elapsed().as_secs_f64() * 1e6 / seek_iters as f64;

    println!(
        "BENCH live_param: legacy={legacy_param_ns:.1} ns/param | batch={batch_param_ns:.1} ns/param ({:.2}x) | LiveParamHandle={handle_param_ns:.1} ns/param ({:.1}x)",
        legacy_param_ns / batch_param_ns.max(0.1),
        legacy_param_ns / handle_param_ns.max(0.1),
    );
    println!(
        "BENCH render_256f: planar+scope+timing={planar_block_us:.2} us/block | direct_32f={direct_block_us:.2} us/block ({:.2}x) | direct_256f={direct_256_block_us:.2} us/block ({:.2}x)",
        planar_block_us / direct_block_us.max(0.01),
        planar_block_us / direct_256_block_us.max(0.01),
    );
    println!(
        "BENCH cold_init: studio_new+load={legacy_init_us:.1} us/voice | from_graph_embedded={cold_init_us:.1} us/voice ({:.1}x)",
        legacy_init_us / cold_init_us.max(0.1),
    );
    println!("BENCH seek_to_beat_warm (1.0 beat preroll): {warm_seek_us:.1} us/seek");
}
