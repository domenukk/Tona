//! Real X11/Vulkan UI frame-time, per-frame allocation, and live Bevy layout
//! zero-overlap verification for the `TonaRack` modular synth.
#![cfg(not(target_os = "macos"))]

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    time::Instant,
};

use bevy::{
    prelude::*,
    window::{PresentMode, WindowMode, WindowResolution},
};
use tonarack::ui::library::{LoadPresetEvent, Preset};

struct CountingAlloc;

static COUNT_ACTIVE: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static ALLOC_BYTES: AtomicUsize = AtomicUsize::new(0);

// SAFETY: Delegates directly to `std::alloc::System` and records lock-free counters.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if COUNT_ACTIVE.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        }
        // SAFETY: Forwarded directly to the system allocator with unmodified layout.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Forwarded directly to the system allocator with matching ptr and layout.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

const BENCH_WINDOW_W: u32 = 1600;
const BENCH_WINDOW_H: u32 = 900;
const WARMUP_FRAMES: u32 = 45;
const MEASURED_PLAYING_FRAMES: u32 = 120;
const MEASURED_PAUSED_FRAMES: u32 = 120;
const SETTLE_FRAMES_PER_PRESET: u32 = 16;
const OVERLAP_TOLERANCE_PX: f32 = 2.0;

const OVERLAP_AUDIT_PRESETS: &[Preset] = &[
    Preset::EurorackVibes,
    Preset::BassFace,
    Preset::CyberpunkBass,
    Preset::DuophonicLead,
    Preset::GenerativeDream,
    Preset::SynthesisShowcase,
    Preset::PolysynthShowcase,
    Preset::AllModulesShowcase,
    Preset::TechnoRumble,
    Preset::GlitchGarden,
    Preset::KitchenSink,
    Preset::ModuleShowcaseNew,
];

#[derive(Resource)]
struct PerfBenchState {
    frame: u32,
    frame_start: Instant,
    playing_frame_ms: Vec<f64>,
    playing_allocs: usize,
    playing_bytes: usize,
    paused_frame_ms: Vec<f64>,
    paused_allocs: usize,
    paused_bytes: usize,
    preset_idx: usize,
    preset_frame: u32,
    overlap_failures: Vec<String>,
}

impl Default for PerfBenchState {
    fn default() -> Self {
        Self {
            frame: 0,
            frame_start: Instant::now(),
            playing_frame_ms: Vec::with_capacity(MEASURED_PLAYING_FRAMES as usize),
            playing_allocs: 0,
            playing_bytes: 0,
            paused_frame_ms: Vec::with_capacity(MEASURED_PAUSED_FRAMES as usize),
            paused_allocs: 0,
            paused_bytes: 0,
            preset_idx: 0,
            preset_frame: 0,
            overlap_failures: Vec::new(),
        }
    }
}

#[test]
fn test_live_window_ui_frame_time_allocations_and_zero_overlaps() {
    if std::env::var_os("DISPLAY").is_none() {
        println!("Skipping windowed perf measurement because DISPLAY is unset");
        return;
    }
    // SAFETY: Set before initializing the single Bevy test App in this test binary.
    unsafe {
        std::env::set_var("WINIT_UNIX_BACKEND", "x11");
        std::env::set_var("WINIT_X11_ANY_THREAD", "1");
        std::env::remove_var("TONARACK_HEADLESS");
        std::env::set_var("TONARACK_INITIAL_PRESET", "Eurorack Vibes");
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }

    let mut app = App::new();
    let mut module_registry = tonarack::core::module::ModuleRegistry::default();
    tonarack::register_default_modules(&mut module_registry);
    for module in module_registry.modules.values() {
        module.register_metadata();
        module.plugin(&mut app);
    }
    app.insert_resource(module_registry);

    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "Tona UI Perf Bench".into(),
                    resolution: WindowResolution::new(BENCH_WINDOW_W, BENCH_WINDOW_H)
                        .with_scale_factor_override(1.0),
                    present_mode: PresentMode::AutoNoVsync,
                    mode: WindowMode::Windowed,
                    ..default()
                }),
                ..default()
            })
            .set(ImagePlugin::default_nearest())
            .set(bevy::winit::WinitPlugin {
                run_on_any_thread: true,
            }),
    );
    app.add_plugins(tonarack::GamePlugin);
    app.add_plugins(tonarack::audio::backend::CpalBackendPlugin);
    app.world_mut().spawn(vut::throttler::KeepAwake);
    app.init_resource::<PerfBenchState>();
    app.add_systems(Update, drive_perf_bench);
    app.run();
}

fn percentile_ms(samples: &[f64], pct: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let idx = (((sorted.len() - 1) as f64) * pct).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

type ViewportBoundsQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static tonarack::core::module::ModuleTypeComponent,
        &'static bevy::ui::UiGlobalTransform,
        &'static ComputedNode,
    ),
    With<tonarack::ui::widgets::node::NodeViewport>,
>;

fn drive_perf_bench(
    mut bench: ResMut<PerfBenchState>,
    mut transport: Option<ResMut<tonarack::audio::music::Transport>>,
    mut load_preset: MessageWriter<LoadPresetEvent>,
    viewports: ViewportBoundsQuery,
    mut redraw: MessageWriter<bevy::window::RequestRedraw>,
    mut exit: MessageWriter<AppExit>,
) {
    redraw.write(bevy::window::RequestRedraw);
    let now = Instant::now();
    let dt_ms = now.duration_since(bench.frame_start).as_secs_f64() * 1000.0;
    bench.frame_start = now;
    let f = bench.frame;
    bench.frame += 1;

    let play_start = WARMUP_FRAMES;
    let play_end = play_start + MEASURED_PLAYING_FRAMES;
    let pause_start = play_end + 10;
    let pause_end = pause_start + MEASURED_PAUSED_FRAMES;

    if f == play_start {
        if let Some(ref mut t) = transport {
            t.is_playing = true;
        }
        ALLOC_COUNT.store(0, Ordering::Relaxed);
        ALLOC_BYTES.store(0, Ordering::Relaxed);
        COUNT_ACTIVE.store(true, Ordering::Relaxed);
        return;
    }
    if f > play_start && f <= play_end {
        bench.playing_frame_ms.push(dt_ms);
        if f == play_end {
            COUNT_ACTIVE.store(false, Ordering::Relaxed);
            bench.playing_allocs = ALLOC_COUNT.load(Ordering::Relaxed);
            bench.playing_bytes = ALLOC_BYTES.load(Ordering::Relaxed);
            if let Some(ref mut t) = transport {
                t.is_playing = false;
            }
        }
        return;
    }
    if f == pause_start {
        ALLOC_COUNT.store(0, Ordering::Relaxed);
        ALLOC_BYTES.store(0, Ordering::Relaxed);
        COUNT_ACTIVE.store(true, Ordering::Relaxed);
        return;
    }
    if f > pause_start && f <= pause_end {
        bench.paused_frame_ms.push(dt_ms);
        if f == pause_end {
            COUNT_ACTIVE.store(false, Ordering::Relaxed);
            bench.paused_allocs = ALLOC_COUNT.load(Ordering::Relaxed);
            bench.paused_bytes = ALLOC_BYTES.load(Ordering::Relaxed);
            let play_mean =
                bench.playing_frame_ms.iter().sum::<f64>() / bench.playing_frame_ms.len() as f64;
            let play_p50 = percentile_ms(&bench.playing_frame_ms, 0.50);
            let play_p95 = percentile_ms(&bench.playing_frame_ms, 0.95);
            let pause_mean =
                bench.paused_frame_ms.iter().sum::<f64>() / bench.paused_frame_ms.len() as f64;
            let pause_p50 = percentile_ms(&bench.paused_frame_ms, 0.50);
            let pause_p95 = percentile_ms(&bench.paused_frame_ms, 0.95);
            let play_allocs = bench.playing_allocs as f64 / f64::from(MEASURED_PLAYING_FRAMES);
            let play_kib =
                (bench.playing_bytes as f64 / 1024.0) / f64::from(MEASURED_PLAYING_FRAMES);
            let pause_allocs = bench.paused_allocs as f64 / f64::from(MEASURED_PAUSED_FRAMES);
            let pause_kib =
                (bench.paused_bytes as f64 / 1024.0) / f64::from(MEASURED_PAUSED_FRAMES);
            println!(
                "PERF_METRICS playing: mean={play_mean:.3}ms p50={play_p50:.3}ms p95={play_p95:.3}ms fps={:.1} allocs/frame={play_allocs:.1} KiB/frame={play_kib:.1}",
                1000.0 / play_mean.max(0.001)
            );
            println!(
                "PERF_METRICS paused:  mean={pause_mean:.3}ms p50={pause_p50:.3}ms p95={pause_p95:.3}ms fps={:.1} allocs/frame={pause_allocs:.1} KiB/frame={pause_kib:.1}",
                1000.0 / pause_mean.max(0.001)
            );
        }
        return;
    }
    if f <= pause_end {
        return;
    }

    if bench.preset_idx >= OVERLAP_AUDIT_PRESETS.len() {
        assert!(
            bench.overlap_failures.is_empty(),
            "Detected {} live Bevy node-card overlaps across presets:\n{}",
            bench.overlap_failures.len(),
            bench.overlap_failures.join("\n")
        );
        exit.write(AppExit::Success);
        return;
    }
    let preset = OVERLAP_AUDIT_PRESETS[bench.preset_idx];
    if bench.preset_frame == 0 {
        load_preset.write(LoadPresetEvent(preset));
    }
    bench.preset_frame += 1;
    if bench.preset_frame >= SETTLE_FRAMES_PER_PRESET {
        let rects: Vec<(&str, Vec2, Vec2)> = viewports
            .iter()
            .map(|(mt, ugt, cn)| (mt.0.as_str(), ugt.translation, cn.size()))
            .filter(|(_, _, sz)| sz.x > 4.0 && sz.y > 4.0)
            .collect();
        for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                let (na, ca, sa) = rects[i];
                let (nb, cb, sb) = rects[j];
                let ox = f32::midpoint(sa.x, sb.x) - (ca.x - cb.x).abs();
                let oy = f32::midpoint(sa.y, sb.y) - (ca.y - cb.y).abs();
                if ox > OVERLAP_TOLERANCE_PX && oy > OVERLAP_TOLERANCE_PX {
                    let msg = format!(
                        "OVERLAP [{preset:?}]: {na} (sz={sa:.0?}) <-> {nb} (sz={sb:.0?}) overlap=({ox:.1}x{oy:.1}px)"
                    );
                    println!("{msg}");
                    bench.overlap_failures.push(msg);
                }
            }
        }
        bench.preset_idx += 1;
        bench.preset_frame = 0;
    }
}
