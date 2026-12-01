//! Release stress-test choreography, 1080p30 video capture, audio bar-lock verification,
//! and thread-aware allocator + engine frame profiler for Tona.
//!
//! Runs 240 frames (8.0 s at 30 FPS = 4 full 4/4 bars at 120 BPM) on `Eurorack Vibes`
//! exercising steady-state baseline playback, node addition with force-field separation,
//! live node dragging, smooth zoom in/out, canvas panning, cable connect/disconnect
//! (`Mixer` N+1 `in4` port + collapsed `gain3` knob), `Ladder Filter` cutoff sweep, and
//! node removal while profiling unpolluted `First -> Last` engine latency, UI vs background
//! heap allocations, monotonic `Transport` progression, and glitch-free 48 kHz stereo WAV.
#![cfg(not(target_os = "macos"))]

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, Once,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

use bevy::{
    ecs::system::SystemParam,
    prelude::*,
    ui::UiGlobalTransform,
    window::{PresentMode, PrimaryWindow, WindowMode, WindowResolution},
};
use serde::Serialize;
use serde_anymap::serdeany::RegistryBuilder;
use tonarack::{
    audio::{
        backend::{CpalBackendPlugin, enable_frame_synced_audio_recording},
        graph::{AudioGraph, NodeId},
        music::Transport,
    },
    core::{
        events::AppEvent,
        handlers::handle_app_events,
        metadata::{FilePath, IsBypassed, IsCollapsed, KnobValues, PluginState},
        module::{ModuleRegistry, ModuleTypeComponent},
        state::TonaRackState,
    },
    ui::{
        editor::{GraphEditorWorld, GraphScaler, GraphWorldEntity, sync_graph_scale},
        interaction::{InteractionState, handle_interactions},
        physics::NodePhysics,
        undo::{UndoCommand, UndoStack},
        widgets::{
            cables_3d::Cable3d, expansion::ParameterItem, knob::Knob, node::NodeViewport,
            ports::Port,
        },
    },
};

// =============================================================================
// Thread-Aware Lock-Free Counting Global Allocator
// =============================================================================

pub(crate) const ROLE_UNKNOWN: u8 = 0;
pub(crate) const ROLE_CLASSIFYING: u8 = 1;
pub(crate) const ROLE_UI: u8 = 2;
pub(crate) const ROLE_AUDIO: u8 = 3;
pub(crate) const ROLE_WORKER: u8 = 4;
pub(crate) const AUDIO_THREAD_NAME: &str = "HeadlessAudioPump";

static COUNTING_ENABLED: AtomicU64 = AtomicU64::new(0);
static GLOBAL_ALLOC_COUNT: AtomicU64 = AtomicU64::new(0);
static GLOBAL_ALLOC_BYTES: AtomicU64 = AtomicU64::new(0);
static GLOBAL_DEALLOC_COUNT: AtomicU64 = AtomicU64::new(0);
static UI_ALLOC_COUNT: AtomicU64 = AtomicU64::new(0);
static UI_ALLOC_BYTES: AtomicU64 = AtomicU64::new(0);
static AUDIO_ALLOC_COUNT: AtomicU64 = AtomicU64::new(0);
static AUDIO_ALLOC_BYTES: AtomicU64 = AtomicU64::new(0);
static BG_ALLOC_COUNT: AtomicU64 = AtomicU64::new(0);
static BG_ALLOC_BYTES: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static THREAD_ROLE: Cell<u8> = const { Cell::new(ROLE_UNKNOWN) };
}

#[inline]
fn current_thread_role() -> u8 {
    THREAD_ROLE
        .try_with(|cell| {
            let role = cell.get();
            if role != ROLE_UNKNOWN {
                return role;
            }
            // Guard against re-entrant allocations inside `std::thread::current().name()`.
            cell.set(ROLE_CLASSIFYING);
            let resolved = if std::thread::current().name() == Some(AUDIO_THREAD_NAME) {
                ROLE_AUDIO
            } else {
                ROLE_WORKER
            };
            cell.set(resolved);
            resolved
        })
        .unwrap_or(ROLE_WORKER)
}

pub(crate) fn register_ui_thread() {
    THREAD_ROLE.with(|cell| cell.set(ROLE_UI));
    COUNTING_ENABLED.store(1, Ordering::Release);
}

#[inline]
fn record_alloc_event(bytes: usize) {
    let byte_count = bytes as u64;
    GLOBAL_ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
    GLOBAL_ALLOC_BYTES.fetch_add(byte_count, Ordering::Relaxed);
    if COUNTING_ENABLED.load(Ordering::Relaxed) != 0 {
        let pair = match current_thread_role() {
            ROLE_UI => Some((&UI_ALLOC_COUNT, &UI_ALLOC_BYTES)),
            ROLE_AUDIO => Some((&AUDIO_ALLOC_COUNT, &AUDIO_ALLOC_BYTES)),
            ROLE_WORKER => Some((&BG_ALLOC_COUNT, &BG_ALLOC_BYTES)),
            _ => None,
        };
        if let Some((cnt, sum)) = pair {
            cnt.fetch_add(1, Ordering::Relaxed);
            sum.fetch_add(byte_count, Ordering::Relaxed);
        }
    }
}

#[derive(Debug)]
pub(crate) struct ThreadCountingAlloc;

// SAFETY: Delegates directly to `std::alloc::System` while recording lock-free `AtomicU64`
// counters without heap-allocating or acquiring locks.
unsafe impl GlobalAlloc for ThreadCountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record_alloc_event(layout.size());
        // SAFETY: Forwarded directly to `System::alloc` with unmodified layout.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record_alloc_event(layout.size());
        // SAFETY: Forwarded directly to `System::alloc_zeroed` with unmodified layout.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        GLOBAL_DEALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        // SAFETY: Forwarded directly to `System::dealloc` with matching pointer and layout.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        GLOBAL_DEALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        record_alloc_event(new_size);
        // SAFETY: Forwarded directly to `System::realloc` with unmodified arguments.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL_ALLOCATOR: ThreadCountingAlloc = ThreadCountingAlloc;

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct AllocSnapshot {
    pub(crate) global_allocs: u64,
    pub(crate) global_bytes: u64,
    pub(crate) global_deallocs: u64,
    pub(crate) ui_allocs: u64,
    pub(crate) ui_bytes: u64,
    pub(crate) audio_allocs: u64,
    pub(crate) audio_bytes: u64,
    pub(crate) bg_allocs: u64,
    pub(crate) bg_bytes: u64,
}

impl AllocSnapshot {
    pub(crate) fn capture() -> Self {
        Self {
            global_allocs: GLOBAL_ALLOC_COUNT.load(Ordering::Relaxed),
            global_bytes: GLOBAL_ALLOC_BYTES.load(Ordering::Relaxed),
            global_deallocs: GLOBAL_DEALLOC_COUNT.load(Ordering::Relaxed),
            ui_allocs: UI_ALLOC_COUNT.load(Ordering::Relaxed),
            ui_bytes: UI_ALLOC_BYTES.load(Ordering::Relaxed),
            audio_allocs: AUDIO_ALLOC_COUNT.load(Ordering::Relaxed),
            audio_bytes: AUDIO_ALLOC_BYTES.load(Ordering::Relaxed),
            bg_allocs: BG_ALLOC_COUNT.load(Ordering::Relaxed),
            bg_bytes: BG_ALLOC_BYTES.load(Ordering::Relaxed),
        }
    }

    pub(crate) const fn delta_since(&self, prev: &Self) -> Self {
        Self {
            global_allocs: self.global_allocs.saturating_sub(prev.global_allocs),
            global_bytes: self.global_bytes.saturating_sub(prev.global_bytes),
            global_deallocs: self.global_deallocs.saturating_sub(prev.global_deallocs),
            ui_allocs: self.ui_allocs.saturating_sub(prev.ui_allocs),
            ui_bytes: self.ui_bytes.saturating_sub(prev.ui_bytes),
            audio_allocs: self.audio_allocs.saturating_sub(prev.audio_allocs),
            audio_bytes: self.audio_bytes.saturating_sub(prev.audio_bytes),
            bg_allocs: self.bg_allocs.saturating_sub(prev.bg_allocs),
            bg_bytes: self.bg_bytes.saturating_sub(prev.bg_bytes),
        }
    }

    pub(crate) const fn saturating_add_assign(&mut self, rhs: &Self) {
        self.global_allocs = self.global_allocs.saturating_add(rhs.global_allocs);
        self.global_bytes = self.global_bytes.saturating_add(rhs.global_bytes);
        self.global_deallocs = self.global_deallocs.saturating_add(rhs.global_deallocs);
        self.ui_allocs = self.ui_allocs.saturating_add(rhs.ui_allocs);
        self.ui_bytes = self.ui_bytes.saturating_add(rhs.ui_bytes);
        self.audio_allocs = self.audio_allocs.saturating_add(rhs.audio_allocs);
        self.audio_bytes = self.audio_bytes.saturating_add(rhs.audio_bytes);
        self.bg_allocs = self.bg_allocs.saturating_add(rhs.bg_allocs);
        self.bg_bytes = self.bg_bytes.saturating_add(rhs.bg_bytes);
    }
}

// =============================================================================
// Named Constants
// =============================================================================

pub(crate) const WINDOW_WIDTH_PX: u32 = 1920;
pub(crate) const WINDOW_HEIGHT_PX: u32 = 1080;
pub(crate) const WINDOW_SCALE_FACTOR: f32 = 1.0;

pub(crate) const TARGET_VIDEO_FPS: u32 = 30;
pub(crate) const WARMUP_FRAMES: u32 = 25;
pub(crate) const WARMUP_REFRAME_TICK: u32 = 18;
pub(crate) const TOTAL_VIDEO_FRAMES: u32 = 240;

pub(crate) const AUDIO_SAMPLE_RATE_HZ: u32 = 48_000;
pub(crate) const AUDIO_CHANNELS: u32 = 2;
/// Interleaved stereo samples granted per 30 FPS frame (`48_000 * 2 / 30 = 3_200`).
pub(crate) const SAMPLES_PER_VIDEO_FRAME: usize =
    (AUDIO_SAMPLE_RATE_HZ as usize * AUDIO_CHANNELS as usize) / TARGET_VIDEO_FPS as usize;
pub(crate) const HALF_VIDEO_FRAME_SAMPLES: usize = SAMPLES_PER_VIDEO_FRAME / 2;
pub(crate) const AUDIO_DRAIN_MAX_WAIT_MS: u64 = 120;
pub(crate) const INTERLEAVED_SAMPLES_PER_BEAT: usize =
    (AUDIO_SAMPLE_RATE_HZ as usize / 2) * AUDIO_CHANNELS as usize;

pub(crate) const EXPECTED_PRESET_NAME: &str = "Eurorack Vibes";
pub(crate) const EXPECTED_BPM: f32 = 120.0;
pub(crate) const BPM_TOLERANCE: f32 = 0.5;
pub(crate) const MIN_EURORACK_BASELINE_NODES: usize = 16;

pub(crate) const MODULE_AMPLIFIER: &str = "Amplifier";
pub(crate) const MODULE_MIXER: &str = "Mixer";
pub(crate) const MODULE_REVERB: &str = "Reverb";
pub(crate) const MODULE_LADDER_FILTER: &str = "Ladder Filter";
pub(crate) const PIN_OUT: &str = "out";
pub(crate) const PIN_IN3: &str = "in3";
pub(crate) const PIN_IN4: &str = "in4";
pub(crate) const PARAM_GAIN3: &str = "gain3";
pub(crate) const PARAM_CUTOFF: &str = "cutoff";

pub(crate) const PHASE_1_START: u32 = 30;
pub(crate) const PHASE_2_START: u32 = 60;
pub(crate) const PHASE_3_START: u32 = 100;
pub(crate) const PHASE_4_START: u32 = 140;
pub(crate) const PHASE_5_START: u32 = 170;
pub(crate) const PHASE_6_START: u32 = 200;
pub(crate) const PHASE_7_START: u32 = 225;

pub(crate) const VF_KEY_BASELINE: u32 = 15;
pub(crate) const VF_VERIFY_NODE_ADDED: u32 = 52;
pub(crate) const VF_DRAG_ADDED_END: u32 = 78;
pub(crate) const VF_DRAG_ADDED_RELEASE: u32 = 79;
pub(crate) const VF_DRAG_REVERB_START: u32 = 80;
pub(crate) const VF_KEY_MOVING_NODES: u32 = 88;
pub(crate) const VF_DRAG_REVERB_END: u32 = 98;
pub(crate) const VF_DRAG_REVERB_RELEASE: u32 = 99;
pub(crate) const VF_ZOOM_IN_RAMP_END: u32 = 111;
pub(crate) const VF_KEY_ZOOMED_IN: u32 = 120;
pub(crate) const VF_ZOOM_OUT_START: u32 = 121;
pub(crate) const VF_ZOOM_OUT_RAMP_END: u32 = 131;
pub(crate) const VF_KEY_ZOOMED_OUT: u32 = 138;
pub(crate) const VF_ZOOM_OUT_END: u32 = PHASE_4_START - 1;
pub(crate) const VF_KEY_PANNED: u32 = 148;
pub(crate) const VF_PAN_END: u32 = PHASE_5_START - 1;
pub(crate) const VF_KEY_CABLE_CONNECTED: u32 = 180;
pub(crate) const VF_DISCONNECT_CABLE: u32 = 185;
pub(crate) const VF_KEY_CABLE_DISCONNECTED: u32 = 196;
pub(crate) const VF_KNOB_SWEEP_END: u32 = 212;
pub(crate) const VF_VERIFY_KNOB_SWEPT: u32 = 213;
pub(crate) const VF_REMOVE_NODE: u32 = 214;
pub(crate) const VF_KEY_NODE_REMOVED: u32 = 222;
pub(crate) const VF_KEY_FINAL_SETTLED: u32 = 236;
pub(crate) const VF_FINAL_FRAME: u32 = TOTAL_VIDEO_FRAMES - 1;

pub(crate) const HALF: f32 = 0.5;
pub(crate) const ADDED_NODE_SPAWN_OFFSET: Vec2 = Vec2::new(-160.0, 40.0);
pub(crate) const DRAG_ADDED_ARC_X_PX: f32 = 140.0;
pub(crate) const DRAG_ADDED_ARC_Y_PX: f32 = 95.0;
pub(crate) const DRAG_REVERB_ARC_X_PX: f32 = 130.0;
pub(crate) const DRAG_REVERB_ARC_Y_PX: f32 = 80.0;
pub(crate) const MIN_NODE_DRAG_DISTANCE_PX: f32 = 50.0;

pub(crate) const ZOOM_IN_TARGET: f32 = 1.75;
pub(crate) const ZOOM_IN_VERIFY_MIN: f32 = 1.55;
pub(crate) const ZOOM_RETURN_TOLERANCE: f32 = 0.12;
pub(crate) const MIN_VALID_OVERVIEW_ZOOM: f32 = 0.1;
pub(crate) const FALLBACK_OVERVIEW_ZOOM: f32 = 0.65;
pub(crate) const FALLBACK_GRAPH_BOUNDS: (f32, f32, f32, f32) = (50.0, 2240.0, 50.0, 860.0);

pub(crate) const PAN_EXCURSION_X_PX: f32 = 180.0;
pub(crate) const PAN_EXCURSION_Y_PX: f32 = 90.0;
pub(crate) const PAN_FIGURE8_Y_FREQ_MULT: f32 = 2.0;
pub(crate) const MIN_PAN_EXCURSION_VERIFY_PX: f32 = 150.0;
pub(crate) const MAX_PAN_RETURN_ERROR_PX: f32 = 2.5;

pub(crate) const LADDER_CUTOFF_START_HZ: f32 = 12_000.0;
pub(crate) const LADDER_CUTOFF_LOW_HZ: f32 = 1_400.0;
pub(crate) const LADDER_CUTOFF_FINAL_HZ: f32 = 6_800.0;
pub(crate) const LADDER_CUTOFF_VERIFY_EPS: f32 = 15.0;

pub(crate) const OVERLAP_TOLERANCE_PX: f32 = 3.0;
pub(crate) const MIN_COMPUTED_CARD_EXTENT_PX: f32 = 4.0;
pub(crate) const MIN_TRANSFORM_SCALE_EPS: f64 = 1e-4;
pub(crate) const ANCESTOR_SEARCH_MAX_DEPTH: usize = 12;

pub(crate) const MS_PER_SEC: f64 = 1_000.0;
pub(crate) const MIN_FPS_MS_FLOOR: f64 = 0.001;
pub(crate) const BYTES_PER_KIB: f64 = 1_024.0;
pub(crate) const PCT_P50: f64 = 0.50;
pub(crate) const PCT_P95: f64 = 0.95;
pub(crate) const PCT_P99: f64 = 0.99;

pub(crate) const CLIP_PEAK_THRESHOLD: f32 = 0.99;
pub(crate) const MAX_ALLOWED_SAMPLE_STEP: f32 = 0.45;
pub(crate) const MIN_AUDIBLE_BEAT_RMS: f64 = 0.012;
pub(crate) const MIN_DB_FLOOR_AMP: f64 = 1e-9;
pub(crate) const DB_AMPLITUDE_SCALE: f64 = 20.0;
pub(crate) const MIN_RECORDED_DURATION_SECS: f64 = 7.5;
pub(crate) const MIN_RECORDED_BEATS: usize = 15;
pub(crate) const TRANSPORT_BACKWARD_EPSILON: f64 = 1e-6;
pub(crate) const TRANSPORT_ADVANCE_EPSILON: f64 = 1e-5;
pub(crate) const MAX_CONSECUTIVE_FROZEN_FRAMES: usize = 2;
pub(crate) const MIN_TOTAL_BEATS_ADVANCED: f64 = 12.0;

pub(crate) const MAX_STEADY_STATE_UI_ALLOCS_PER_FRAME: f64 = 10_000.0;
pub(crate) const MAX_INTERACTIVE_UI_ALLOCS_PER_FRAME: f64 = 25_000.0;

pub(crate) const MIN_WAV_BYTES_FOR_MUX: u64 = 1024;
pub(crate) const MIN_OUTPUT_MP4_BYTES: u64 = 16_384;
pub(crate) const FFMPEG_CRF: &str = "18";
pub(crate) const FFMPEG_AUDIO_BITRATE: &str = "192k";
pub(crate) const FFMPEG_FRAMERATE: &str = "30";
pub(crate) const FFMPEG_SCALE_FILTER: &str =
    "scale=1920:1080:force_original_aspect_ratio=decrease,pad=1920:1080:(ow-iw)/2:(oh-ih)/2";

pub(crate) const PROFILE_JSON_FILENAME: &str = "release_stress_profile.json";
pub(crate) const RECORDED_WAV_FILENAME: &str = "release_stress_audio.wav";
pub(crate) const OUTPUT_MP4_FILENAME: &str = "tona_release_stress_demo.mp4";

// =============================================================================
// Strongly-Typed Telemetry & Report Schema
// =============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum StressPhase {
    Baseline,
    AddNode,
    MoveNodes,
    ZoomInOut,
    Pan,
    ConnectDisconnectCables,
    TweakKnobAndRemoveNode,
    FinalSettled,
}

impl StressPhase {
    pub(crate) const ALL: [Self; 8] = [
        Self::Baseline,
        Self::AddNode,
        Self::MoveNodes,
        Self::ZoomInOut,
        Self::Pan,
        Self::ConnectDisconnectCables,
        Self::TweakKnobAndRemoveNode,
        Self::FinalSettled,
    ];

    pub(crate) const fn from_frame(vf: u32) -> Self {
        match vf {
            0..PHASE_1_START => Self::Baseline,
            PHASE_1_START..PHASE_2_START => Self::AddNode,
            PHASE_2_START..PHASE_3_START => Self::MoveNodes,
            PHASE_3_START..PHASE_4_START => Self::ZoomInOut,
            PHASE_4_START..PHASE_5_START => Self::Pan,
            PHASE_5_START..PHASE_6_START => Self::ConnectDisconnectCables,
            PHASE_6_START..PHASE_7_START => Self::TweakKnobAndRemoveNode,
            _ => Self::FinalSettled,
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Baseline => "baseline",
            Self::AddNode => "add_node",
            Self::MoveNodes => "move_nodes",
            Self::ZoomInOut => "zoom_in_out",
            Self::Pan => "pan",
            Self::ConnectDisconnectCables => "connect_disconnect",
            Self::TweakKnobAndRemoveNode => "knob_and_remove",
            Self::FinalSettled => "final_settled",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct FrameSample {
    pub(crate) phase: StressPhase,
    pub(crate) engine_dt_ms: f64,
    pub(crate) allocs: AllocSnapshot,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct PhaseFrameMetrics {
    pub(crate) phase: &'static str,
    pub(crate) frame_count: usize,
    pub(crate) mean_ms: f64,
    pub(crate) p50_ms: f64,
    pub(crate) p95_ms: f64,
    pub(crate) p99_ms: f64,
    pub(crate) max_ms: f64,
    pub(crate) mean_fps: f64,
    pub(crate) min_fps: f64,
    pub(crate) mean_ui_allocs_per_frame: f64,
    pub(crate) max_ui_allocs_per_frame: u64,
    pub(crate) mean_ui_bytes_per_frame: f64,
    pub(crate) total_ui_allocs: u64,
    pub(crate) total_ui_bytes: u64,
    pub(crate) total_audio_allocs: u64,
    pub(crate) total_audio_bytes: u64,
    pub(crate) total_bg_allocs: u64,
    pub(crate) total_bg_bytes: u64,
    pub(crate) total_global_allocs: u64,
    pub(crate) total_global_bytes: u64,
    pub(crate) total_global_deallocs: u64,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct AudioProfileReport {
    pub(crate) wav_path: String,
    pub(crate) sample_rate_hz: u32,
    pub(crate) channels: u32,
    pub(crate) sample_count: usize,
    pub(crate) duration_secs: f64,
    pub(crate) peak_abs: f32,
    pub(crate) clipped_samples: usize,
    pub(crate) max_sample_step: f32,
    pub(crate) discontinuity_count: usize,
    pub(crate) beat_rms_db: Vec<f64>,
    pub(crate) silent_beats: usize,
    pub(crate) min_beat_rms_db: f64,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct TransportProfileReport {
    pub(crate) initial_beats: f64,
    pub(crate) final_beats: f64,
    pub(crate) total_beats_advanced: f64,
    pub(crate) backward_jumps: usize,
    pub(crate) max_consecutive_frozen_frames: usize,
    pub(crate) transport_monotonic: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub(crate) struct VerificationFlags {
    pub(crate) baseline_node_count: usize,
    pub(crate) baseline_wire_count: usize,
    pub(crate) node_added_verified: bool,
    pub(crate) node_moved_verified: bool,
    pub(crate) zoom_verified: bool,
    pub(crate) pan_verified: bool,
    pub(crate) cable_connected_verified: bool,
    pub(crate) cable_disconnected_verified: bool,
    pub(crate) knob_tweaked_verified: bool,
    pub(crate) node_removed_verified: bool,
    pub(crate) peak_zoom_level: f32,
    pub(crate) max_pan_excursion_px: f32,
    pub(crate) max_added_node_drag_px: f32,
    pub(crate) max_reverb_drag_px: f32,
    pub(crate) font_atlas_keys: usize,
    pub(crate) font_atlas_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ReleaseStressProfileReport {
    pub(crate) preset: String,
    pub(crate) window_width: u32,
    pub(crate) window_height: u32,
    pub(crate) target_fps: u32,
    pub(crate) total_frames: u32,
    pub(crate) video_path: String,
    pub(crate) overall: PhaseFrameMetrics,
    pub(crate) phases: Vec<PhaseFrameMetrics>,
    pub(crate) audio: AudioProfileReport,
    pub(crate) transport: TransportProfileReport,
    pub(crate) verifications: VerificationFlags,
}

#[derive(Debug, Clone)]
pub(crate) struct CapturedRunData {
    pub(crate) frame_samples: Vec<FrameSample>,
    pub(crate) transport_beats: Vec<f64>,
    pub(crate) verifications: VerificationFlags,
}

#[derive(Resource, Clone, Debug)]
pub(crate) struct SharedRunOutput(pub(crate) Arc<Mutex<Option<CapturedRunData>>>);

// =============================================================================
// Bevy ECS Resources & Disjoint Queries
// =============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum FrameStage {
    #[default]
    Warmup,
    ExecuteAndMeasure,
    SettleAndCapture,
    AwaitingScreenshot,
    Done,
}

#[derive(Resource, Debug)]
pub(crate) struct FrameProfiler {
    pub(crate) frame_start_instant: Instant,
    pub(crate) frame_start_alloc: AllocSnapshot,
    pub(crate) harness_overhead: bool,
    pub(crate) measured_phase: Option<StressPhase>,
    pub(crate) samples: Vec<FrameSample>,
}

impl Default for FrameProfiler {
    fn default() -> Self {
        Self {
            frame_start_instant: Instant::now(),
            frame_start_alloc: AllocSnapshot::default(),
            harness_overhead: false,
            measured_phase: None,
            samples: Vec::with_capacity(TOTAL_VIDEO_FRAMES as usize),
        }
    }
}

#[derive(Resource, Debug, Default)]
pub(crate) struct StressSuiteState {
    pub(crate) warmup_ticks: u32,
    pub(crate) vf: u32,
    pub(crate) stage: FrameStage,
    pub(crate) artifact_dir: PathBuf,
    pub(crate) frames_dir: PathBuf,
    pub(crate) overview_zoom: f32,
    pub(crate) overview_pan: Vec2,
    pub(crate) mixer_node_id: Option<NodeId>,
    pub(crate) mixer_entity: Option<Entity>,
    pub(crate) reverb_entity: Option<Entity>,
    pub(crate) reverb_drag_origin: Option<Vec2>,
    pub(crate) ladder_node_id: Option<NodeId>,
    pub(crate) ladder_entity: Option<Entity>,
    pub(crate) added_node_id: Option<NodeId>,
    pub(crate) added_node_entity: Option<Entity>,
    pub(crate) added_drag_origin: Option<Vec2>,
    pub(crate) zoom_in_verified: bool,
    pub(crate) transport_beats: Vec<f64>,
    pub(crate) verifications: VerificationFlags,
}

impl StressSuiteState {
    pub(crate) fn new(artifact_dir: PathBuf, frames_dir: PathBuf) -> Self {
        Self {
            artifact_dir,
            frames_dir,
            overview_zoom: FALLBACK_OVERVIEW_ZOOM,
            transport_beats: Vec::with_capacity(TOTAL_VIDEO_FRAMES as usize),
            ..Default::default()
        }
    }
}

pub(crate) type ViewportNodeQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static NodeId,
        &'static ModuleTypeComponent,
        &'static mut NodePhysics,
        &'static mut Node,
        &'static UiGlobalTransform,
        &'static ComputedNode,
    ),
    (With<NodeViewport>, Without<GraphEditorWorld>),
>;

pub(crate) type PortStyleQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Port, &'static Node),
    (Without<GraphEditorWorld>, Without<NodeViewport>),
>;

pub(crate) type ParamItemStyleQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static ParameterItem, &'static Node),
    (
        Without<GraphEditorWorld>,
        Without<NodeViewport>,
        Without<Port>,
    ),
>;

pub(crate) type KnobWidgetQuery<'w, 's> =
    Query<'w, 's, (Entity, &'static mut Knob), (Without<GraphEditorWorld>, Without<NodeViewport>)>;

#[derive(SystemParam)]
pub(crate) struct StressSystemQueries<'w, 's> {
    pub(crate) window: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    pub(crate) world_style: Query<'w, 's, &'static mut Node, With<GraphEditorWorld>>,
    pub(crate) viewports: ViewportNodeQuery<'w, 's>,
    pub(crate) ports: PortStyleQuery<'w, 's>,
    pub(crate) param_items: ParamItemStyleQuery<'w, 's>,
    pub(crate) knobs: KnobWidgetQuery<'w, 's>,
    pub(crate) parents: Query<'w, 's, &'static ChildOf>,
    pub(crate) cables: Query<'w, 's, &'static Cable3d>,
    pub(crate) transport: Option<ResMut<'w, Transport>>,
    pub(crate) interaction: Option<ResMut<'w, InteractionState>>,
    pub(crate) ui_scale: Res<'w, UiScale>,
    pub(crate) scaler_tf: Query<'w, 's, &'static UiTransform, With<GraphScaler>>,
    pub(crate) font_atlases: Option<Res<'w, bevy::text::FontAtlasSet>>,
    pub(crate) images: Option<Res<'w, Assets<Image>>>,
    pub(crate) audio_graph: ResMut<'w, AudioGraph>,
    pub(crate) tonarack_state: ResMut<'w, TonaRackState>,
    pub(crate) world_entity_res: Option<Res<'w, GraphWorldEntity>>,
    pub(crate) app_events: MessageWriter<'w, AppEvent>,
}

// =============================================================================
// Path, Metadata, Keyframe & Geometry Helpers
// =============================================================================

pub(crate) fn stress_temp_root() -> PathBuf {
    std::env::temp_dir().join(format!("tona_release_stress_{}", std::process::id()))
}

pub(crate) fn resolve_artifact_dir() -> PathBuf {
    std::env::var_os("TONA_STRESS_ARTIFACT_DIR")
        .or_else(|| std::env::var_os("TONA_ARTIFACT_DIR"))
        .map_or_else(|| stress_temp_root().join("artifacts"), PathBuf::from)
}

pub(crate) fn resolve_wav_path(artifact_dir: &Path) -> PathBuf {
    std::env::var_os("TONARACK_RECORD_AUDIO_PATH")
        .map_or_else(|| artifact_dir.join(RECORDED_WAV_FILENAME), PathBuf::from)
}

pub(crate) const fn keyframe_name_for(vf: u32) -> Option<&'static str> {
    match vf {
        VF_KEY_BASELINE => Some("stress_00_baseline.png"),
        VF_VERIFY_NODE_ADDED => Some("stress_01_node_added.png"),
        VF_KEY_MOVING_NODES => Some("stress_02_moving_nodes.png"),
        VF_KEY_ZOOMED_IN => Some("stress_03_zoomed_in.png"),
        VF_KEY_ZOOMED_OUT => Some("stress_04_zoomed_out.png"),
        VF_KEY_PANNED => Some("stress_05_panned.png"),
        VF_KEY_CABLE_CONNECTED => Some("stress_06_cable_connected.png"),
        VF_KEY_CABLE_DISCONNECTED => Some("stress_07_cable_disconnected.png"),
        VF_KEY_NODE_REMOVED => Some("stress_08_node_removed.png"),
        VF_KEY_FINAL_SETTLED => Some("stress_09_final_settled.png"),
        _ => None,
    }
}

pub(crate) const fn val_px_or_zero(val: Val) -> f32 {
    match val {
        Val::Px(px) => px,
        _ => 0.0,
    }
}

pub(crate) fn register_metadata_types() {
    static META_INIT: Once = Once::new();
    META_INIT.call_once(|| {
        // SAFETY: One-time registration guarded by `std::sync::Once` before `App` creation.
        unsafe {
            RegistryBuilder::register::<KnobValues>();
            RegistryBuilder::register::<FilePath>();
            RegistryBuilder::register::<PluginState>();
            RegistryBuilder::register::<IsCollapsed>();
            RegistryBuilder::register::<IsBypassed>();
        }
    });
}

pub(crate) fn has_ancestor(start: Entity, target: Entity, parents: &Query<&ChildOf>) -> bool {
    let mut curr = start;
    for _ in 0..ANCESTOR_SEARCH_MAX_DEPTH {
        if curr == target {
            return true;
        }
        let Ok(parent) = parents.get(curr) else {
            break;
        };
        curr = parent.0;
    }
    false
}

fn push_undo_command<F>(commands: &mut Commands, build_cmd: F)
where
    F: FnOnce(&mut World) -> Box<dyn UndoCommand> + Send + 'static,
{
    commands.queue(move |world: &mut World| {
        assert!(
            world.contains_resource::<UndoStack>(),
            "UndoStack resource must exist for interactive graph mutations"
        );
        let cmd = build_cmd(world);
        world.resource_scope(|world, mut stack: Mut<UndoStack>| {
            stack.push(cmd, world);
        });
    });
}

pub(crate) fn resolve_world_root(world: &mut World, cached: Option<Entity>) -> Option<Entity> {
    cached.or_else(|| {
        world
            .query_filtered::<Entity, With<GraphEditorWorld>>()
            .iter(world)
            .next()
    })
}

pub(crate) fn has_amp_mixer_wire(graph: &AudioGraph, amp_id: NodeId, mixer_id: NodeId) -> bool {
    graph.wires.iter().any(|w| {
        w.source_node == amp_id
            && w.source_pin == PIN_OUT
            && w.target_node == mixer_id
            && w.target_pin == PIN_IN3
    })
}

pub(crate) fn has_amp_mixer_cable(
    cables: &Query<&Cable3d>,
    amp_id: NodeId,
    mixer_id: NodeId,
) -> bool {
    cables.iter().any(|c| {
        !c.is_drag
            && c.source_node == Some(amp_id)
            && c.source_pin.as_deref() == Some(PIN_OUT)
            && c.target_node == Some(mixer_id)
            && c.target_pin.as_deref() == Some(PIN_IN3)
    })
}

// =============================================================================

mod choreography;
mod reporting;

use choreography::{
    begin_frame_profile, drive_stress_suite, end_frame_profile, on_stress_screenshot_captured,
};
use reporting::{
    analyze_recorded_wav, analyze_transport, assert_release_gates, compute_phase_metrics,
    encode_stress_mp4, print_profile_summary,
};

// Main Release Stress Video + FPS + Bar-Lock + Allocator Profiler Test
// =============================================================================

#[test]
fn test_release_stress_video_fps_bar_lock_and_allocator_profile() {
    if std::env::var_os("DISPLAY").is_none() {
        println!("Skipping windowed release stress test because DISPLAY is unset");
        return;
    }

    register_ui_thread();
    register_metadata_types();

    let artifact_dir = resolve_artifact_dir();
    let frames_dir = stress_temp_root().join("frames");
    let wav_path = resolve_wav_path(&artifact_dir);
    std::fs::create_dir_all(&artifact_dir).expect("create stress artifact dir");
    std::fs::create_dir_all(&frames_dir).expect("create stress frames dir");

    // SAFETY: Configured once on the test thread prior to Bevy `App` initialization.
    unsafe {
        std::env::set_var("WINIT_UNIX_BACKEND", "x11");
        std::env::set_var("WINIT_X11_ANY_THREAD", "1");
        std::env::remove_var("TONARACK_HEADLESS");
        std::env::set_var("TONARACK_INITIAL_PRESET", EXPECTED_PRESET_NAME);
        std::env::set_var("TONARACK_NO_CPAL", "1");
        std::env::set_var("TONARACK_RECORD_AUDIO_PATH", &wav_path);
    }
    enable_frame_synced_audio_recording();

    let shared_slot: Arc<Mutex<Option<CapturedRunData>>> = Arc::new(Mutex::new(None));
    let mut app = App::new();
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);
    for module in registry.modules.values() {
        module.register_metadata();
        module.plugin(&mut app);
    }
    app.insert_resource(registry);
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "Tona Release Stress Video & Profile Test".into(),
                    resolution: WindowResolution::new(WINDOW_WIDTH_PX, WINDOW_HEIGHT_PX)
                        .with_scale_factor_override(WINDOW_SCALE_FACTOR),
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
    app.add_plugins(CpalBackendPlugin);

    app.insert_resource(StressSuiteState::new(
        artifact_dir.clone(),
        frames_dir.clone(),
    ));
    app.init_resource::<FrameProfiler>();
    app.insert_resource(SharedRunOutput(Arc::clone(&shared_slot)));
    app.add_systems(bevy::app::First, begin_frame_profile);
    app.add_systems(
        Update,
        drive_stress_suite
            .after(handle_interactions)
            .after(sync_graph_scale)
            .after(handle_app_events),
    );
    app.add_systems(bevy::app::Last, end_frame_profile);
    app.add_observer(on_stress_screenshot_captured);

    app.run();
    drop(app);

    let captured = {
        let mut guard = shared_slot.lock().expect("lock SharedRunOutput after exit");
        guard
            .take()
            .expect("Stress run must record telemetry before AppExit::Success")
    };

    let audio = analyze_recorded_wav(&wav_path);
    let transport = analyze_transport(&captured.transport_beats);
    let overall = compute_phase_metrics("overall", &captured.frame_samples);
    let phases: Vec<PhaseFrameMetrics> = StressPhase::ALL
        .iter()
        .map(|&phase| {
            let phase_samples: Vec<FrameSample> = captured
                .frame_samples
                .iter()
                .copied()
                .filter(|s| s.phase == phase)
                .collect();
            compute_phase_metrics(phase.label(), &phase_samples)
        })
        .collect();

    let out_mp4 = artifact_dir.join(OUTPUT_MP4_FILENAME);
    encode_stress_mp4(&frames_dir, &wav_path, &out_mp4);

    let report = ReleaseStressProfileReport {
        preset: EXPECTED_PRESET_NAME.to_string(),
        window_width: WINDOW_WIDTH_PX,
        window_height: WINDOW_HEIGHT_PX,
        target_fps: TARGET_VIDEO_FPS,
        total_frames: TOTAL_VIDEO_FRAMES,
        video_path: out_mp4.display().to_string(),
        overall,
        phases,
        audio,
        transport,
        verifications: captured.verifications,
    };

    let profile_path = artifact_dir.join(PROFILE_JSON_FILENAME);
    let json = serde_json::to_string_pretty(&report)
        .expect("serialize ReleaseStressProfileReport to JSON");
    std::fs::write(&profile_path, json)
        .unwrap_or_else(|e| panic!("write profile JSON {}: {e}", profile_path.display()));

    print_profile_summary(&report, &profile_path);
    assert_release_gates(&report);

    if frames_dir.exists()
        && let Err(err) = std::fs::remove_dir_all(&frames_dir)
    {
        eprintln!(
            "Warning: Failed to clean up temporary frames directory {}: {err}",
            frames_dir.display()
        );
    }
}
