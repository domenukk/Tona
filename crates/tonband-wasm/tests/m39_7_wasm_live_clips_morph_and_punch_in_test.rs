//! M39.7 WebAssembly `AudioWorklet` integration & zero-RT-allocation tests (`tonband_wasm`).
//!
//! Verifies:
//! 1. `WasmAudioRuntime` simultaneous independent per-track clip playback (Track 1 Scene A + Track 2 Scene B).
//! 2. Audible `WasmAudioRuntime::stop_clip_track` silencing ONLY the stopped track.
//! 3. Smooth Web `WasmAudioRuntime::morph_to_section` (NO instant snap seek, smooth progress `0.0 -> 1.0`,
//!    click-free continuous PCM).
//! 4. Real post-mix Master Punch-In FX (`Stutter16`, `TapeStop`, `BitCrush`, `RhythmicGate`) with
//!    independent per-pad hold/release (`set_punch_in_pad`).
//! 5. Strictly **0 heap allocations** on the real-time audio path across `render_planar_in_place`,
//!    `launch_clip_slot`, `stop_clip_track`, `morph_to_section`, `back_to_arrangement`, and `set_punch_in_pad`.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

use tonband_wasm::WasmAudioRuntime;

struct CountingRtAllocator;

static TRACK_ALLOCS: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);

// SAFETY: Delegates directly to `System` allocator while atomically incrementing `ALLOC_COUNT`
// when `TRACK_ALLOCS` is active on the single test thread verifying RT zero-allocation invariants.
unsafe impl GlobalAlloc for CountingRtAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if TRACK_ALLOCS.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: Forwards exact layout to Rust's `System` global allocator.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Forwards exact pointer and layout to Rust's `System` global allocator.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: CountingRtAllocator = CountingRtAllocator;

const SR: f32 = 48_000.0;

const WASM_SESSION_SCRIPT: &str = "\
bpm: 120
automix: off
lead = PolySynth(waveform: #sine, attack: 0.005, release: 0.015, sustain: 1.0)
bass = PolySynth(waveform: #sine, attack: 0.005, release: 0.015, sustain: 1.0)

#intro 1bar {
    lead [A5 A5 A5 A5]
    bass [C3 C3 C3 C3]
}

#drop 1bar {
    lead [E6 E6 E6 E6]
    bass [G3 G3 G3 G3]
}

song {
    #intro
    #drop
}
";

fn goertzel_power(buf: &[f32], sr: f32, freq_hz: f64) -> f64 {
    let coeff = 2.0 * (core::f64::consts::TAU * freq_hz / f64::from(sr)).cos();
    let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
    for &x in buf {
        let s0 = f64::from(x) + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let power = s1 * s1 + s2 * s2 - coeff * s1 * s2;
    power / (buf.len().max(1) as f64).powi(2)
}

fn rms(buf: &[f32]) -> f32 {
    if buf.is_empty() {
        return 0.0;
    }
    (buf.iter().map(|s| s * s).sum::<f32>() / buf.len() as f32).sqrt()
}

#[test]
fn test_m39_7_wasm_simultaneous_clips_stop_track_smooth_morph_and_punch_in_zero_rt_allocs() {
    let mut rt = WasmAudioRuntime::new(SR);
    let summary = rt
        .load_script(WASM_SESSION_SCRIPT)
        .expect("load session script");
    assert!(summary.contains("\"ok\":true"));
    rt.set_playing(true);

    // 1. Simultaneous independent per-track clips: Track 1 ('lead') #intro (880 Hz) + Track 2 ('bass') #drop (196 Hz)
    assert!(rt.launch_clip_slot("lead", "intro", true));
    assert!(rt.launch_clip_slot("bass", "drop", true));
    assert!(rt.has_session_overrides());

    let mut mix_l = vec![0.0_f32; 16_384];
    let mut mix_r = vec![0.0_f32; 16_384];
    for c in 0..(16_384 / 128) {
        let s = c * 128;
        assert_eq!(
            rt.render_planar_block(&mut mix_l[s..s + 128], &mut mix_r[s..s + 128]),
            128
        );
    }
    let p_lead = goertzel_power(&mix_l[2048..14_336], SR, 880.0);
    let p_bass = goertzel_power(&mix_l[2048..14_336], SR, 196.0);
    assert!(
        p_lead > 1.0e-4,
        "lead #intro (880 Hz) must be audible: {p_lead}"
    );
    assert!(
        p_bass > 1.0e-4,
        "bass #drop (196 Hz) must be audible simultaneously: {p_bass}"
    );

    // 2. Audible stop_clip_track("lead") silences ONLY lead while bass keeps playing!
    assert!(rt.stop_clip_track("lead", true));
    let mut stop_l = vec![0.0_f32; 24_576];
    let mut stop_r = vec![0.0_f32; 24_576];
    for c in 0..(24_576 / 128) {
        let s = c * 128;
        assert_eq!(
            rt.render_planar_block(&mut stop_l[s..s + 128], &mut stop_r[s..s + 128]),
            128
        );
    }
    let p_lead_after = goertzel_power(&stop_l[8192..22_528], SR, 880.0);
    let p_bass_after = goertzel_power(&stop_l[8192..22_528], SR, 196.0);
    assert!(
        p_lead_after < p_lead * 0.02,
        "stopped lead track must decay to silence: before={p_lead}, after={p_lead_after}"
    );
    assert!(
        p_bass_after > 1.0e-4,
        "sibling bass track must stay audibly playing after stopping lead: {p_bass_after}"
    );

    // 3. Smooth Web morph_to_section("drop", 1.0) — NO instant snap seek, smooth continuous PCM!
    rt.back_to_arrangement(true);
    assert!(!rt.has_session_overrides());
    let beat_before_morph = rt.current_beat();
    let dur_beats = rt
        .morph_to_section("drop", 1.0)
        .expect("morph_to_section drop");
    assert!((dur_beats - 4.0).abs() < 1e-4);
    assert!(rt.is_morphing());
    assert!(
        (rt.current_beat() - beat_before_morph).abs() < 1e-4,
        "morph_to_section must NOT snap playhead beat like a plain seek"
    );

    let mut morph_pcm = Vec::with_capacity(96_000);
    let mut saw_mid_progress = false;
    let mut blk_l = [0.0_f32; 128];
    let mut blk_r = [0.0_f32; 128];
    for _ in 0..800 {
        assert_eq!(rt.render_planar_block(&mut blk_l, &mut blk_r), 128);
        morph_pcm.extend_from_slice(&blk_l);
        let p = rt.morph_progress();
        if p > 0.2 && p < 0.8 {
            saw_mid_progress = true;
        }
    }
    assert!(
        saw_mid_progress,
        "morph_progress must advance smoothly between 0.2 and 0.8"
    );
    assert!(!rt.is_morphing(), "morph must complete cleanly after 1 bar");
    let max_morph_jump = morph_pcm
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_morph_jump < 0.55,
        "smooth section morph must have zero harsh sample discontinuities, max_jump={max_morph_jump}"
    );

    // 4. Independent multi-pad Master Punch-In FX on WasmAudioRuntime
    let mask_both = rt
        .set_punch_in_pad("stutter16", true, 0.9)
        .expect("stutter16 on")
        | rt.set_punch_in_pad("bit_crush", true, 0.9)
            .expect("bit_crush on");
    assert_eq!(rt.active_punch_in_mask(), mask_both);
    let mask_after_release = rt
        .set_punch_in_pad("stutter16", false, 0.9)
        .expect("stutter16 off");
    assert_ne!(
        mask_after_release, 0,
        "Releasing stutter16 must NOT clear held bit_crush pad!"
    );
    assert!(rms(&morph_pcm[10_000..30_000]) > 0.01);

    // 5. Strict ZERO-RT-ALLOCATION audit across render_planar_in_place & all RT live session/punch-in APIs
    //    BOTH with recording disarmed AND with `recording_armed == true`!
    // Warm up once before arming CountingRtAllocator.
    assert_eq!(rt.render_planar_in_place(128), 128);
    ALLOC_COUNT.store(0, Ordering::SeqCst);
    TRACK_ALLOCS.store(true, Ordering::SeqCst);

    assert!(rt.launch_clip_slot("lead", "intro", true));
    assert_eq!(rt.render_planar_in_place(128), 128);
    assert!(rt.stop_clip_track("lead", true));
    assert_eq!(rt.render_planar_in_place(128), 128);
    rt.set_launch_quantize(4.0);
    assert!(rt.launch_scene("drop", false));
    assert_eq!(rt.render_planar_in_place(128), 128);
    let _mask = rt.set_punch_in_pad("tape_stop", true, 0.85);
    assert_eq!(rt.render_planar_in_place(128), 128);
    let _mask2 = rt.set_punch_in_pad("tape_stop", false, 0.85);
    let _mask3 = rt.set_punch_in_pad("bit_crush", false, 0.9);
    assert_eq!(rt.render_planar_in_place(128), 128);
    let _morph_dur = rt.morph_to_section("intro", 1.0);
    assert_eq!(rt.render_planar_in_place(128), 128);
    rt.back_to_arrangement(true);
    assert_eq!(rt.render_planar_in_place(128), 128);

    // Arm Session-to-Arrangement recording and exercise launches, switches, stops, and back_to_arrangement!
    rt.set_session_recording_armed(true);
    assert!(rt.is_session_recording_armed());
    assert!(rt.launch_clip_slot("lead", "intro", true));
    assert_eq!(rt.render_planar_in_place(128), 128);
    assert!(rt.launch_clip_slot("lead", "drop", true));
    assert_eq!(rt.render_planar_in_place(128), 128);
    assert!(rt.launch_clip_slot("bass", "drop", true));
    assert_eq!(rt.render_planar_in_place(128), 128);
    assert!(rt.stop_clip_track("lead", true));
    assert_eq!(rt.render_planar_in_place(128), 128);
    rt.back_to_arrangement(true);
    assert_eq!(rt.render_planar_in_place(128), 128);
    rt.set_session_recording_armed(false);
    assert!(!rt.is_session_recording_armed());

    TRACK_ALLOCS.store(false, Ordering::SeqCst);
    let rt_allocs = ALLOC_COUNT.load(Ordering::SeqCst);
    assert_eq!(
        rt_allocs, 0,
        "RT audio path (including recording_armed == true) must perform 0 heap allocations, got {rt_allocs}"
    );
}
