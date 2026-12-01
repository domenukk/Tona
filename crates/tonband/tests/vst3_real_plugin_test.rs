//! Integration tests for the VST3 host using the real `dummy_vst3` plugin.
//!
//! These tests verify both in-process (`Vst3Node`) and sandboxed (`SandboxedVst3Node`)
//! VST3 plugin hosting with a real shared library.
#![cfg(all(feature = "vst3", feature = "all_modules"))]

mod harness;
#[cfg(unix)]
mod vst3_strict_fixture;

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

use harness::TestHarness;
use tonband::{
    graph::GraphNode,
    modules::vst3::{SandboxedVst3Node, Vst3Node},
};

struct Vst3TestAllocator;

thread_local! {
    static TRACK_RT_ALLOCS: Cell<bool> = const { Cell::new(false) };
    static RT_ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
    static RT_DEALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: Delegates directly to `std::alloc::System` while incrementing thread-local `Cell`
// counters without allocating when `TRACK_RT_ALLOCS` is active.
unsafe impl GlobalAlloc for Vst3TestAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        TRACK_RT_ALLOCS.with(|on| {
            if on.get() {
                RT_ALLOC_COUNT.with(|c| c.set(c.get().saturating_add(1)));
            }
        });
        // SAFETY: Forwards valid `layout` to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        TRACK_RT_ALLOCS.with(|on| {
            if on.get() {
                RT_ALLOC_COUNT.with(|c| c.set(c.get().saturating_add(1)));
            }
        });
        // SAFETY: Forwards valid `layout` to `System::alloc_zeroed`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        TRACK_RT_ALLOCS.with(|on| {
            if on.get() {
                RT_DEALLOC_COUNT.with(|c| c.set(c.get().saturating_add(1)));
            }
        });
        // SAFETY: Forwards valid `(ptr, layout)` to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) };
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        TRACK_RT_ALLOCS.with(|on| {
            if on.get() {
                RT_ALLOC_COUNT.with(|c| c.set(c.get().saturating_add(1)));
                RT_DEALLOC_COUNT.with(|c| c.set(c.get().saturating_add(1)));
            }
        });
        // SAFETY: Forwards valid `(ptr, layout, new_size)` to `System::realloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL_TEST_ALLOCATOR: Vst3TestAllocator = Vst3TestAllocator;

struct RtAllocGuard;

impl Drop for RtAllocGuard {
    fn drop(&mut self) {
        TRACK_RT_ALLOCS.with(|on| on.set(false));
    }
}

fn measure_rt_allocs<R>(f: impl FnOnce() -> R) -> (R, usize, usize) {
    RT_ALLOC_COUNT.with(|c| c.set(0));
    RT_DEALLOC_COUNT.with(|c| c.set(0));
    TRACK_RT_ALLOCS.with(|on| on.set(true));
    let guard = RtAllocGuard;
    let out = f();
    drop(guard);
    (
        out,
        RT_ALLOC_COUNT.with(Cell::get),
        RT_DEALLOC_COUNT.with(Cell::get),
    )
}

/// Number of frames per processing block.
const FRAMES: usize = 512;

/// Resolves the path to the built `libdummy_vst3.so` (or platform equivalent).
fn get_dummy_vst3_path() -> Option<String> {
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    #[cfg(target_os = "linux")]
    let lib_name = "libdummy_vst3.so";
    #[cfg(target_os = "macos")]
    let lib_name = "libdummy_vst3.dylib";
    #[cfg(target_os = "windows")]
    let lib_name = "dummy_vst3.dll";

    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    if let Some(target_dir_os) = std::env::var_os("CARGO_TARGET_DIR") {
        let target_dir = std::path::PathBuf::from(target_dir_os);
        for candidate in [
            target_dir.join(profile).join(lib_name),
            target_dir.join(profile).join("deps").join(lib_name),
        ] {
            if candidate.exists() {
                return Some(candidate.to_string_lossy().to_string());
            }
        }
    }
    let mut current = manifest_dir.as_path();
    loop {
        let debug_path = current.join("target").join(profile).join(lib_name);
        if debug_path.exists() {
            return Some(debug_path.to_string_lossy().to_string());
        }
        let deps_path = current
            .join("target")
            .join(profile)
            .join("deps")
            .join(lib_name);
        if deps_path.exists() {
            return Some(deps_path.to_string_lossy().to_string());
        }
        if let Some(parent) = current.parent() {
            current = parent;
        } else {
            break;
        }
    }
    None
}

/// Ensures the `dummy_vst3` plugin is built.
fn ensure_built() {
    if get_dummy_vst3_path().is_some() {
        return;
    }
    let mut args = vec!["--offline", "build", "-p", "dummy_vst3", "-j", "2"];
    if !cfg!(debug_assertions) {
        args.push("--release");
    }
    let status = std::process::Command::new("cargo")
        .args(args)
        .status()
        .expect("Failed to run cargo build");
    assert!(status.success(), "cargo build failed");
}

// ─── In-Process Tests (Vst3Node) ─────────────────────────────────────────────

/// Test: In-process VST3 node loads and produces audio.
#[test]
fn test_vst3_in_process_produces_audio() {
    ensure_built();
    let Some(path) = get_dummy_vst3_path() else {
        eprintln!("Skipping: libdummy_vst3 not found");
        return;
    };

    let mut node = Vst3Node::new(&path).expect("Failed to load dummy_vst3 in-process");
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let input_data = vec![0.0_f32; FRAMES];
    let input_buf = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![input_buf], FRAMES);
    let data = TestHarness::get_audio_data(&outputs[0]);

    assert_eq!(data.len(), FRAMES, "Output must have correct frame count");
    assert!(
        data.iter().all(|x| x.is_finite()),
        "All output samples must be finite"
    );

    // The dummy_vst3 generates a 440Hz sine — output should be non-silent.
    let has_signal = data.iter().any(|&x| x.abs() > 0.001);
    assert!(
        has_signal,
        "In-process VST3 should produce non-silent audio (440Hz sine)"
    );
}

/// Test: In-process VST3 is stable over many iterations.
#[test]
fn test_vst3_in_process_stability() {
    ensure_built();
    let Some(path) = get_dummy_vst3_path() else {
        eprintln!("Skipping: libdummy_vst3 not found");
        return;
    };

    let mut node = Vst3Node::new(&path).expect("Failed to load dummy_vst3 in-process");
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let iteration_count = 200;
    for iter in 0..iteration_count {
        let input_data = vec![0.0_f32; FRAMES];
        let input_buf = harness.create_audio(&input_data, 1);
        let outputs = harness.process(&mut node, vec![input_buf], FRAMES);
        let data = TestHarness::get_audio_data(&outputs[0]);

        assert!(
            data.iter().all(|x| x.is_finite()),
            "Iteration {iter}: all samples must be finite"
        );
    }
}

/// Test: In-process VST3 handles various buffer sizes.
#[test]
fn test_vst3_in_process_various_buffer_sizes() {
    ensure_built();
    let Some(path) = get_dummy_vst3_path() else {
        eprintln!("Skipping: libdummy_vst3 not found");
        return;
    };

    let mut node = Vst3Node::new(&path).expect("Failed to load dummy_vst3 in-process");
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let buffer_sizes = [32, 64, 128, 256, 512, 1024, 2048];
    for &size in &buffer_sizes {
        let input_data = vec![0.0_f32; size];
        let input_buf = harness.create_audio(&input_data, 1);
        let outputs = harness.process(&mut node, vec![input_buf], size);
        let data = TestHarness::get_audio_data(&outputs[0]);
        assert!(
            data.iter().all(|x| x.is_finite()),
            "All output samples must be finite for buffer size {size}"
        );
    }
}

// ─── Sandboxed Tests (SandboxedVst3Node) ─────────────────────────────────────

/// Test: Sandboxed VST3 node should process audio through the daemon.
#[test]
fn test_vst3_sandboxed_with_real_plugin() {
    ensure_built();
    let Some(path) = get_dummy_vst3_path() else {
        eprintln!("Skipping: libdummy_vst3 not found");
        return;
    };

    let mut node = SandboxedVst3Node::new(path);
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let input_data = vec![0.0_f32; FRAMES];
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = harness.process(&mut node, vec![input_buf], FRAMES);
    let data = TestHarness::get_audio_data(&outputs[0]);

    assert_eq!(data.len(), FRAMES);
    assert!(
        data.iter().all(|x| x.is_finite()),
        "All output samples must be finite"
    );
}

/// Test: Sandboxed VST3 node should handle various buffer sizes.
#[test]
fn test_vst3_sandboxed_various_buffer_sizes() {
    ensure_built();
    let Some(path) = get_dummy_vst3_path() else {
        eprintln!("Skipping: libdummy_vst3 not found");
        return;
    };

    let mut node = SandboxedVst3Node::new(path);
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let buffer_sizes = [32, 64, 128, 256, 512, 1024, 2048];
    for &size in &buffer_sizes {
        let input_data = vec![0.0_f32; size];
        let input_buf = harness.create_audio(&input_data, 1);
        let outputs = harness.process(&mut node, vec![input_buf], size);
        let data = TestHarness::get_audio_data(&outputs[0]);
        assert!(
            data.iter().all(|x| x.is_finite()),
            "All output samples must be finite for buffer size {size}"
        );
    }
}

/// Test: Running many iterations should stay stable.
#[test]
fn test_vst3_sandboxed_stability() {
    ensure_built();
    let Some(path) = get_dummy_vst3_path() else {
        eprintln!("Skipping: libdummy_vst3 not found");
        return;
    };

    let mut node = SandboxedVst3Node::new(path);
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let iteration_count = 200;
    for iter in 0..iteration_count {
        let input_data = vec![0.0_f32; FRAMES];
        let input_buf = harness.create_audio(&input_data, 1);
        let outputs = harness.process(&mut node, vec![input_buf], FRAMES);
        let data = TestHarness::get_audio_data(&outputs[0]);

        assert!(
            data.iter().all(|x| x.is_finite()),
            "Iteration {iter}: all samples must be finite"
        );
    }
}

/// Test: Dropping and recreating the sandboxed VST3 node should be safe.
#[test]
fn test_vst3_sandboxed_reload_safety() {
    ensure_built();
    let Some(path) = get_dummy_vst3_path() else {
        eprintln!("Skipping: libdummy_vst3 not found");
        return;
    };

    let reload_count = 3;
    for i in 0..reload_count {
        eprintln!("VST3 sandboxed reload iteration {i}...");
        let mut node = SandboxedVst3Node::new(path.clone());

        let mut harness = TestHarness::new()
            .with_sample_rate(44_100.0)
            .with_channels(1);

        let input_data = vec![0.0_f32; FRAMES];
        let input_buf = harness.create_audio(&input_data, 1);
        let outputs = harness.process(&mut node, vec![input_buf], FRAMES);
        let data = TestHarness::get_audio_data(&outputs[0]);
        assert!(
            data.iter().all(|x| x.is_finite()),
            "Reload {i}: output must be finite"
        );

        drop(node);
    }
    eprintln!("VST3 reload test completed successfully.");
}

/// Test: Sandboxed VST3 node handles MIDI note triggering.
#[test]
fn test_vst3_sandboxed_midi_note_triggering() {
    ensure_built();
    let Some(path) = get_dummy_vst3_path() else {
        eprintln!("Skipping: libdummy_vst3 not found");
        return;
    };

    let mut node = SandboxedVst3Node::new(path);
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    // 1. Send NoteOn for C4 (note 60)
    let note_on = tonband::events::TimedMidiEvent {
        timing: 0,
        event: tonband::events::MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    };
    node.handle_midi_event_impl(note_on);

    let input_data = vec![0.0_f32; FRAMES];
    let input_buf = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![input_buf], FRAMES);
    let data = TestHarness::get_audio_data(&outputs[0]);

    assert_eq!(data.len(), FRAMES);
    assert!(data.iter().all(|x| x.is_finite()));
    let has_signal = data.iter().any(|&x| x.abs() > 0.001);
    assert!(has_signal, "VST3 should produce non-silent audio on NoteOn");

    // 2. Send NoteOff
    let note_off = tonband::events::TimedMidiEvent {
        timing: 0,
        event: tonband::events::MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
    };
    node.handle_midi_event_impl(note_off);

    let input_data2 = vec![0.0_f32; FRAMES];
    let input_buf2 = harness.create_audio(&input_data2, 1);
    let outputs2 = harness.process(&mut node, vec![input_buf2], FRAMES);
    let data2 = TestHarness::get_audio_data(&outputs2[0]);

    assert_eq!(data2.len(), FRAMES);
    assert!(data2.iter().all(|x| x.is_finite()));
    let is_silent = data2.iter().all(|&x| x.abs() < 1e-4);
    assert!(is_silent, "VST3 should be silent after NoteOff");
}

#[test]
fn test_vst3_in_process_stereo_none_mono_input_and_zero_rt_alloc_chunking() {
    const SMALL_MAX_FRAMES: usize = 128;
    const OVERSIZED_FRAMES: usize = 1_100;
    const STEREO_CHANNELS: usize = 2;
    const SAMPLE_RATE_HZ: f32 = 48_000.0;
    const WARM_POOL_COUNT: usize = 8;

    ensure_built();
    let Some(path) = get_dummy_vst3_path() else {
        panic!("libdummy_vst3 must be built");
    };

    let mut node = Vst3Node::new(&path).expect("load dummy_vst3 in-process");
    node.activate(f64::from(SAMPLE_RATE_HZ), SMALL_MAX_FRAMES);

    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE_HZ)
        .with_channels(STEREO_CHANNELS);
    harness.pool.ensure_warm(WARM_POOL_COUNT);

    // 1. `None` audio input in stereo context must produce finite stereo output without OOB.
    let none_outputs = harness.process(&mut node, Vec::new(), FRAMES);
    let none_data = TestHarness::get_audio_data(&none_outputs[0]);
    assert_eq!(none_data.len(), FRAMES * STEREO_CHANNELS);
    assert!(none_data.iter().all(|s| s.is_finite()));

    // 2. Mono audio input in stereo context must expand cleanly to stereo output without OOB.
    let mono_in = harness.create_audio(&[0.25_f32; FRAMES], 1);
    let mono_outputs = harness.process(&mut node, vec![mono_in], FRAMES);
    let mono_data = TestHarness::get_audio_data(&mono_outputs[0]);
    assert_eq!(mono_data.len(), FRAMES * STEREO_CHANNELS);
    assert!(mono_data.iter().all(|s| s.is_finite()));

    // 3. `frames > max_frames` (1,100 > 128, non-power-of-two tail) must chunk with zero RT allocs.
    let mut prealloc_inputs = Vec::with_capacity(1);
    let mut warm_buf = harness
        .pool
        .get_audio_buffer_zeroed(OVERSIZED_FRAMES, STEREO_CHANNELS);
    warm_buf.as_raw_mut().fill(0.1);
    harness.pool.return_audio_buffer(warm_buf);

    let seed_buf = harness
        .pool
        .get_audio_buffer_zeroed(OVERSIZED_FRAMES, STEREO_CHANNELS);
    prealloc_inputs.push(tonband::graph::DataValue::Audio(seed_buf));
    let seed_batch = tonband::graph::DataBatch::new(prealloc_inputs);
    let ctx = tonband::graph::ProcessContext {
        active_take: None,
        budget_start_time: None,
        precision: tonband::graph::context::ProcessingPrecision::F32,
        sample_rate: f64::from(SAMPLE_RATE_HZ),
        transport: &harness.transport,
        delta_time: 1.0 / SAMPLE_RATE_HZ,
        channels: STEREO_CHANNELS,
        node_id: tonband::graph::NodeId::default(),
        status_queue: None,
        ipc_status_queue: None,
        auto_bypass_active: false,
        budget_micros: u64::MAX,
        hardware_input: None,
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        parameters: &[],
        parameter_registry: &[],
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        realtime_safety_checks: true,
        subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
    };

    // Prime one pass so output batch recycling settles, then assert 0 heap allocations.
    let warm_out = node.process_buffer(seed_batch, OVERSIZED_FRAMES, &mut harness.pool, &ctx);
    let mut recycled_vec = warm_out.into_inner();
    assert_eq!(recycled_vec.len(), 1);
    let next_batch = tonband::graph::DataBatch::new(std::mem::take(&mut recycled_vec));

    let (chunked_out, allocs, deallocs) = measure_rt_allocs(|| {
        node.process_buffer(next_batch, OVERSIZED_FRAMES, &mut harness.pool, &ctx)
    });
    assert_eq!(
        (allocs, deallocs),
        (0, 0),
        "Vst3Node chunking frames ({OVERSIZED_FRAMES}) > max_frames ({SMALL_MAX_FRAMES}) allocated on RT path"
    );
    let out_items = chunked_out.into_inner();
    let out_samples = TestHarness::get_audio_data(&out_items[0]);
    assert_eq!(out_samples.len(), OVERSIZED_FRAMES * STEREO_CHANNELS);
    assert!(out_samples.iter().all(|s| s.is_finite()));
    assert!(
        out_samples.iter().any(|&s| s.abs() > 1.0e-3),
        "expected audible output across chunked VST3 render"
    );

    // Also verify `None` input across `frames > max_frames` performs zero heap allocations.
    let (none_chunk_out, none_allocs, none_deallocs) = measure_rt_allocs(|| {
        node.process_buffer(
            tonband::graph::DataBatch::new(Vec::new()),
            OVERSIZED_FRAMES,
            &mut harness.pool,
            &ctx,
        )
    });
    assert_eq!(
        (none_allocs, none_deallocs),
        (0, 0),
        "Vst3Node chunking with None input allocated on RT path"
    );
    let none_chunk_samples = TestHarness::get_audio_data(&none_chunk_out.into_inner()[0]);
    assert_eq!(none_chunk_samples.len(), OVERSIZED_FRAMES * STEREO_CHANNELS);
    assert!(none_chunk_samples.iter().all(|s| s.is_finite()));
}

#[cfg(unix)]
#[test]
fn test_vst3_strict_com_host_context_module_entry_multibus_and_no_aliasing() {
    const MAX_BLOCK: usize = 64;
    const CHUNKED_FRAMES: usize = 500;
    const SHORT_IN_FRAMES: usize = 20;
    const SNAPSHOT_LEN: usize = 11;

    struct TempPluginDir(std::path::PathBuf);
    impl Drop for TempPluginDir {
        fn drop(&mut self) {
            if let Err(err) = std::fs::remove_dir_all(&self.0) {
                eprintln!("warning: failed to clean temp vst3 test dir: {err}");
            }
        }
    }

    let tmp_dir = TempPluginDir(
        std::env::temp_dir().join(format!("tona_audio_strict_vst3_{}", std::process::id())),
    );
    std::fs::create_dir_all(&tmp_dir.0).expect("create temp plugin dir");
    let src_path = tmp_dir.0.join("strict_vst3.rs");
    #[cfg(target_os = "macos")]
    let lib_path = tmp_dir.0.join("libstrict_vst3.dylib");
    #[cfg(not(target_os = "macos"))]
    let lib_path = tmp_dir.0.join("libstrict_vst3.so");
    std::fs::write(&src_path, vst3_strict_fixture::STRICT_VST3_PLUGIN_SRC)
        .expect("write strict_vst3.rs");

    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| String::from("rustc"));
    let status = std::process::Command::new(rustc)
        .args(["--edition=2024", "--crate-type=cdylib", "-O"])
        .arg(&src_path)
        .arg("-o")
        .arg(&lib_path)
        .status()
        .expect("invoke rustc for strict test VST3 plugin");
    assert!(status.success(), "compiling strict test VST3 plugin failed");

    let lib_str = lib_path.to_string_lossy().into_owned();
    // Pin a secondary handle solely so test statics survive across `Vst3Node::drop` for inspection.
    // SAFETY: Loading our freshly compiled self-contained test cdylib.
    let probe_lib = unsafe { libloading::Library::new(&lib_str) }.expect("open probe handle");
    // SAFETY: Matches `pub extern "C" fn vst3_test_reset(i32)` defined above.
    let reset_fn: libloading::Symbol<unsafe extern "C" fn(i32)> =
        unsafe { probe_lib.get(b"vst3_test_reset\0") }.expect("vst3_test_reset symbol");
    // SAFETY: Matches `pub extern "C" fn vst3_test_read(*mut u32)` defined above.
    let read_fn: libloading::Symbol<unsafe extern "C" fn(*mut u32)> =
        unsafe { probe_lib.get(b"vst3_test_read\0") }.expect("vst3_test_read symbol");

    let read_snapshot = || -> [u32; SNAPSHOT_LEN] {
        let mut snap = [0_u32; SNAPSHOT_LEN];
        // SAFETY: `snap` has exact length `SNAPSHOT_LEN` (11).
        unsafe { read_fn(snap.as_mut_ptr()) };
        snap
    };

    // A. Full happy path: ModuleEntry + IHostApplication("tonband") + stereo-out with None/mono/short
    //    input + zero-aliasing stereo + frames > max_frames 0-alloc chunking + reverse-order Drop.
    // SAFETY: Pure atomic reset.
    unsafe { reset_fn(0) };
    let mut node = Vst3Node::new(&lib_str).expect("load strict VST3 plugin");
    node.activate(48_000.0, MAX_BLOCK);

    let mut harness = TestHarness::new()
        .with_sample_rate(48_000.0)
        .with_channels(1);
    harness.pool.ensure_warm(8);

    // A1. `None` input on a stereo VST3 plugin (even with 1-ch harness) outputs intact stereo [0.25, -0.35].
    let out_none = harness.process(&mut node, Vec::new(), 128);
    let pcm_none = TestHarness::get_audio_data(&out_none[0]);
    assert_eq!(pcm_none.len(), 128 * 2);
    for frame in pcm_none.as_chunks::<2>().0 {
        assert!((frame[0] - 0.25).abs() < 1.0e-6);
        assert!((frame[1] - (-0.35)).abs() < 1.0e-6);
    }

    // A2. Mono input (0.4) + shorter-than-block buffer (20 frames for 96-frame process) -> zero OOB!
    let short_mono = harness.create_audio(&[0.4_f32; SHORT_IN_FRAMES], 1);
    let out_mono = harness.process(&mut node, vec![short_mono], 96);
    let pcm_mono = TestHarness::get_audio_data(&out_mono[0]);
    assert_eq!(pcm_mono.len(), 96 * 2);
    for (idx, frame) in pcm_mono.as_chunks::<2>().0.iter().enumerate() {
        let expected_l = if idx < SHORT_IN_FRAMES { 0.45 } else { 0.25 };
        assert!(
            (frame[0] - expected_l).abs() < 1.0e-6,
            "frame {idx} L mismatch"
        );
        assert!(
            (frame[1] - (-0.35)).abs() < 1.0e-6,
            "frame {idx} R mismatch"
        );
    }

    // A3. Stereo input `[0.6, -0.2]` across `frames = 500 > MAX_BLOCK = 64` -> zero aliasing + zero allocs!
    let mut stereo_buf = harness.pool.get_audio_buffer_zeroed(CHUNKED_FRAMES, 2);
    for pair in stereo_buf.as_raw_mut().as_chunks_mut::<2>().0 {
        pair[0] = 0.6;
        pair[1] = -0.2;
    }
    let batch = tonband::graph::DataBatch::new(vec![tonband::graph::DataValue::Audio(stereo_buf)]);
    let ctx = tonband::graph::ProcessContext {
        active_take: None,
        budget_start_time: None,
        precision: tonband::graph::context::ProcessingPrecision::F32,
        sample_rate: 48_000.0,
        transport: &harness.transport,
        delta_time: 1.0 / 48_000.0,
        channels: 2,
        node_id: tonband::graph::NodeId::default(),
        status_queue: None,
        ipc_status_queue: None,
        auto_bypass_active: false,
        budget_micros: u64::MAX,
        hardware_input: None,
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        parameters: &[],
        parameter_registry: &[],
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        realtime_safety_checks: true,
        subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
    };
    let (out_stereo, allocs, deallocs) =
        measure_rt_allocs(|| node.process_buffer(batch, CHUNKED_FRAMES, &mut harness.pool, &ctx));
    assert_eq!(
        (allocs, deallocs),
        (0, 0),
        "strict stereo multi-chunk process allocated"
    );
    let pcm_stereo = TestHarness::get_audio_data(&out_stereo.into_inner()[0]);
    assert_eq!(pcm_stereo.len(), CHUNKED_FRAMES * 2);
    for frame in pcm_stereo.as_chunks::<2>().0 {
        assert!((frame[0] - 0.55).abs() < 1.0e-6);
        assert!((frame[1] - (-0.45)).abs() < 1.0e-6);
    }

    drop(node);
    let snap = read_snapshot();
    assert_eq!(snap[0], 1, "ModuleEntry must be called once");
    assert_eq!(snap[1], 1, "ModuleExit must be called once on Drop");
    assert_eq!(
        snap[2], 1,
        "IHostApplication('tonband') + createInstance must verify"
    );
    assert_eq!(snap[3], 1, "unused aux input bus must be deactivated");
    assert_eq!(snap[4], 1, "unused aux output bus must be deactivated");
    assert_eq!(
        snap[5], 0,
        "zero input/output buffer aliasing or block overrun allowed"
    );
    assert_eq!(
        snap[6], MAX_BLOCK as u32,
        "chunks must never exceed setupProcessing max"
    );
    assert_eq!(snap[7], 1, "IComponent::terminate must run exactly once");
    assert_eq!(
        snap[8], 2,
        "setActive(false) runs on re-activate and on Drop"
    );
    assert_eq!(
        snap[9], 1,
        "COM refs must be inactive, terminated, and released before ModuleExit"
    );
    assert_eq!(snap[10], 0, "zero leaked COM references");

    // B. ModuleEntry returning false fails cleanly without calling ModuleExit.
    // SAFETY: Pure atomic reset.
    unsafe { reset_fn(1) };
    assert!(Vst3Node::new(&lib_str).is_err());
    let snap_b = read_snapshot();
    assert_eq!(
        snap_b[1], 0,
        "ModuleExit must not run when ModuleEntry returned false"
    );

    // C. initialize() failure skips setActive(0)/terminate(), releases COM, and runs ModuleExit.
    // SAFETY: Pure atomic reset.
    unsafe { reset_fn(2) };
    assert!(Vst3Node::new(&lib_str).is_err());
    let snap_c = read_snapshot();
    assert_eq!(
        (snap_c[0], snap_c[1], snap_c[7], snap_c[8], snap_c[9]),
        (1, 1, 0, 0, 1)
    );

    // D. setActive(true) failure skips setActive(0), runs terminate() once, releases COM, and runs ModuleExit.
    // SAFETY: Pure atomic reset.
    unsafe { reset_fn(3) };
    assert!(Vst3Node::new(&lib_str).is_err());
    let snap_d = read_snapshot();
    assert_eq!(
        (snap_d[0], snap_d[1], snap_d[7], snap_d[8], snap_d[9]),
        (1, 1, 1, 0, 1)
    );
}
