//! `M41.10b` integration and zero-allocation verification suite for `tonband-wasm`:
//! 1. 60-FPS held-voice `<track>_src` rotary `Cutoff` & generator parameter scrubbing on
//!    FX-chained tracks (`chords = PolySynth(...).reverb(...)`) with `(0, 0)` RT heap allocations.
//! 2. Non-mutating un-spawned Left Browser instrument/drum preview (`kicksynth`, `clapsynth`,
//!    `hihatsynth`, `snaresynth`, `acid_bass`, `fmsynth`, `polysynth`, `tine_piano`, `waveguide`)
//!    rendering audible (`RMS > -35 dBFS`), spectrally distinct audio with `(0, 0)` RT allocs.
//! 3. Click-free `WasmAudioRuntime::load_script` / `load_script_quantized` live hot-swap crossfade
//!    eliminating mid-chord oscillator/filter step-jump discontinuities (`max_step_jump < 0.25`).

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

use tonband_wasm::WasmAudioRuntime;

struct M4110bTrackingAllocator;

thread_local! {
    static TRACK_STATE: Cell<(bool, usize, usize)> = const { Cell::new((false, 0, 0)) };
}

// SAFETY: Forwards all heap operations directly to `std::alloc::System` while counting thread-local calls.
unsafe impl GlobalAlloc for M4110bTrackingAllocator {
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
static GLOBAL_ALLOC: M4110bTrackingAllocator = M4110bTrackingAllocator;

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

fn high_band_power(samples: &[f32], sample_rate: f32) -> f64 {
    const PROBE_FREQS_HZ: [f64; 6] = [1_800.0, 2_600.0, 3_600.0, 4_800.0, 6_400.0, 8_500.0];
    PROBE_FREQS_HZ
        .iter()
        .map(|&f| goertzel_power(samples, sample_rate, f))
        .sum()
}

fn rms_dbfs(left: &[f32], right: &[f32]) -> f64 {
    let n = left.len().min(right.len()).max(1);
    let sum_sq: f64 = left[..n]
        .iter()
        .zip(&right[..n])
        .map(|(&l, &r)| f64::midpoint(f64::from(l) * f64::from(l), f64::from(r) * f64::from(r)))
        .sum();
    let rms = (sum_sq / (n as f64)).sqrt();
    if rms <= 1.0e-9 {
        -180.0
    } else {
        20.0 * rms.log10()
    }
}

fn estimate_zero_crossing_hz(samples: &[f32], sample_rate: f32) -> f64 {
    if samples.len() < 2 {
        return 0.0;
    }
    let mut crossings = 0usize;
    for w in samples.windows(2) {
        if (w[0] >= 0.0 && w[1] < 0.0) || (w[0] < 0.0 && w[1] >= 0.0) {
            crossings += 1;
        }
    }
    (crossings as f64 * f64::from(sample_rate)) / (2.0 * samples.len() as f64)
}

#[test]
fn test_m41_10b_fx_chained_track_src_cutoff_scrubbing_brightens_held_chord_zero_allocs() {
    let mut rt = WasmAudioRuntime::new(SR);
    let script = "\
bpm: 120
automix: off
chords = PolySynth(waveform: #saw, cutoff: 160hz, res: 0.25, attack: 0.004, sustain: 1.0, release: 0.35, gain: 0.78).reverb(mix: 0.25)
mix {
    chords 0db
    master 0db
}
#hold 2bars {
    chords [<C3 G3 C4 Eb4 G4>:8]
}
song {
    #hold
}
";
    let _summary = rt
        .load_script_quantized(script, 0.0)
        .expect("FX-chained chords script must compile");
    rt.set_playing(true);

    let mut left = [0.0_f32; QUANTUM];
    let mut right = [0.0_f32; QUANTUM];
    // Warm up 16 blocks into the held chord at 160 Hz dark filter cutoff.
    for _ in 0..16 {
        assert_eq!(rt.render_planar_block(&mut left, &mut right), QUANTUM);
    }
    let mut dark_window = Vec::with_capacity(QUANTUM * 16);
    for _ in 0..16 {
        assert_eq!(rt.render_planar_block(&mut left, &mut right), QUANTUM);
        dark_window.extend_from_slice(&left);
    }
    let dark_hf = high_band_power(&dark_window, SR);
    let dark_zcr = estimate_zero_crossing_hz(&dark_window, SR);

    // 1. Scrub `cutoff` to 12 kHz mid-note via FX-aliased track name `"chords"` ALONE (`0` RT allocs).
    let ((ok_alias, ok_fx), allocs, deallocs) = measure_allocs(|| {
        let a = rt.set_node_parameter("chords", "cutoff", 12_000.0);
        let c = rt.set_node_parameter("chords_fx_1", "mix", 0.30);
        assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
        (a, c)
    });
    assert!(
        ok_alias,
        "set_node_parameter('chords', 'cutoff') must resolve to chords_src"
    );
    assert!(
        ok_fx,
        "explicit FX slot parameter chords_fx_1.mix must still succeed"
    );
    assert_eq!(
        (allocs, deallocs),
        (0, 0),
        "60-FPS rotary cutoff scrubbing must execute with (0, 0) RT heap allocations"
    );

    // Allow 4 blocks for parameter smoother to open, then measure bright held-chord spectrum.
    for _ in 0..4 {
        assert_eq!(rt.render_planar_block(&mut left, &mut right), QUANTUM);
    }
    let mut bright_window = Vec::with_capacity(QUANTUM * 16);
    for _ in 0..16 {
        assert_eq!(rt.render_planar_block(&mut left, &mut right), QUANTUM);
        bright_window.extend_from_slice(&left);
    }
    let bright_hf = high_band_power(&bright_window, SR);
    let bright_zcr = estimate_zero_crossing_hz(&bright_window, SR);

    assert!(
        bright_hf > dark_hf * 8.0 && bright_hf > 1.0e-5,
        "sweeping cutoff 160 Hz -> 12 kHz mid-chord must immediately boost >1.8 kHz energy >8x without script reload (dark_hf={dark_hf:.3e}, bright_hf={bright_hf:.3e})"
    );
    assert!(
        bright_zcr > dark_zcr * 1.35,
        "sweeping cutoff 160 Hz -> 12 kHz must raise held-chord spectral brightness (dark_zcr={dark_zcr:.1} Hz, bright_zcr={bright_zcr:.1} Hz)"
    );

    // 2. Also verify explicit `"chords_src"` sweeps the same held chord back down to 180 Hz (`0` RT allocs).
    let (ok_src, src_allocs, src_deallocs) =
        measure_allocs(|| rt.set_node_parameter("chords_src", "cutoff", 180.0));
    assert!(
        ok_src,
        "set_node_parameter('chords_src', 'cutoff') must succeed"
    );
    assert_eq!((src_allocs, src_deallocs), (0, 0));
    for _ in 0..48 {
        assert_eq!(rt.render_planar_block(&mut left, &mut right), QUANTUM);
    }
    let mut redark_window = Vec::with_capacity(QUANTUM * 8);
    for _ in 0..8 {
        assert_eq!(rt.render_planar_block(&mut left, &mut right), QUANTUM);
        redark_window.extend_from_slice(&left);
    }
    let redark_hf = high_band_power(&redark_window, SR);
    assert!(
        redark_hf < bright_hf * 0.30,
        "sweeping chords_src cutoff back to 180 Hz must darken held chord (bright={bright_hf:.3e}, redark={redark_hf:.3e})"
    );
}

#[test]
fn test_m41_10b_unspawned_browser_instrument_previews_audible_distinct_and_zero_rt_allocs() {
    let mut rt = WasmAudioRuntime::new(SR);
    let minimal_script = "\
bpm: 124
lead = PolySynth(waveform: #saw, cutoff: 1800hz)
#a 1bar {
    lead [C4 _ _ _]
}
song {
    #a
}
";
    let _summary = rt
        .load_script_quantized(minimal_script, 0.0)
        .expect("minimal script must compile");
    rt.set_playing(false);
    let tracks_before = rt.list_tracks_json();

    let drum_slugs = ["kicksynth", "clapsynth", "hihatsynth", "snaresynth"];
    let mut drum_zcr = [0.0_f64; 4];
    for (idx, slug) in drum_slugs.iter().enumerate() {
        let mut pcm_l = Vec::with_capacity(QUANTUM * 32);
        let mut pcm_r = Vec::with_capacity(QUANTUM * 32);
        let (ok, allocs, deallocs) = measure_allocs(|| {
            let triggered = rt.preview_instrument(slug, "C1", 0.92, 0.35);
            for _ in 0..32 {
                assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
                pcm_l.extend_from_slice(rt.planar_left_slice(QUANTUM));
                pcm_r.extend_from_slice(rt.planar_right_slice(QUANTUM));
            }
            triggered
        });
        // Note: `pcm_l.extend_from_slice` used pre-allocated capacity, so `(allocs, deallocs)` is strictly RT!
        assert!(ok, "preview_instrument('{slug}') must succeed");
        assert_eq!(
            (allocs, deallocs),
            (0, 0),
            "un-spawned drum preview '{slug}' must perform (0, 0) RT heap allocations"
        );
        let dbfs = rms_dbfs(&pcm_l, &pcm_r);
        assert!(
            dbfs > -35.0,
            "un-spawned browser drum preview '{slug}' must be audible (> -35 dBFS), got {dbfs:.2} dBFS"
        );
        drum_zcr[idx] = estimate_zero_crossing_hz(&pcm_l[..QUANTUM * 12], SR);
    }
    assert!(
        drum_zcr[2] > drum_zcr[0] * 3.0 && drum_zcr[1] > drum_zcr[0] * 1.8,
        "hi-hat ({:.0} Hz) and clap ({:.0} Hz) previews must have higher spectral brightness than kick ({:.0} Hz)",
        drum_zcr[2],
        drum_zcr[1],
        drum_zcr[0]
    );

    let synth_items = [
        ("acid_bass", "C2"),
        ("sub_bass", "E1"),
        ("fmsynth", "C4"),
        ("tine_piano", "E3"),
        ("polysynth", "C4"),
        ("waveguide", "G3"),
    ];
    let mut synth_hf = [0.0_f64; 6];
    for (idx, (slug, note)) in synth_items.iter().enumerate() {
        let mut pcm_l = Vec::with_capacity(QUANTUM * 32);
        let mut pcm_r = Vec::with_capacity(QUANTUM * 32);
        let ((ok, released), allocs, deallocs) = measure_allocs(|| {
            let triggered = rt.preview_instrument(slug, note, 0.90, 0.28);
            for _ in 0..32 {
                assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
                pcm_l.extend_from_slice(rt.planar_left_slice(QUANTUM));
                pcm_r.extend_from_slice(rt.planar_right_slice(QUANTUM));
            }
            let released = rt.note_off_scoped(note, slug);
            (triggered, released)
        });
        assert!(ok, "preview_instrument('{slug}', '{note}') must succeed");
        assert!(
            released,
            "note_off_scoped('{note}', '{slug}') must release active preview voice"
        );
        assert_eq!(
            (allocs, deallocs),
            (0, 0),
            "un-spawned synth preview '{slug}' must perform (0, 0) RT heap allocations"
        );
        let dbfs = rms_dbfs(&pcm_l, &pcm_r);
        assert!(
            dbfs > -35.0,
            "un-spawned browser synth preview '{slug}' must be audible (> -35 dBFS), got {dbfs:.2} dBFS"
        );
        synth_hf[idx] = high_band_power(&pcm_l, SR);
    }
    assert!(
        synth_hf[2] > synth_hf[1] * 4.0,
        "fmsynth preview must carry substantially more upper-harmonic energy than sub_bass ({:.3e} vs {:.3e})",
        synth_hf[2],
        synth_hf[1]
    );
    assert_eq!(
        rt.list_tracks_json(),
        tracks_before,
        "auditioning un-spawned browser items must never mutate active project tracks"
    );
}

#[test]
fn test_m41_10b_preview_instrument_ignores_muted_user_track_collision_zero_rt_allocs() {
    let mut rt = WasmAudioRuntime::new(SR);
    let colliding_script = "\
bpm: 124
automix: off
polysynth = PolySynth(waveform: #saw, cutoff: 40hz, gain: 0.0)
fmsynth = Fm(cutoff: 40hz, gain: 0.0)
kick = Drum(#kick, gain: 0.0)
mix {
    polysynth -60db
    fmsynth -60db
    kick -60db
    master 0db
}
#a 1bar {
    polysynth [C4]
}
song {
    #a
}
";
    let _sum = rt
        .load_script_quantized(colliding_script, 0.0)
        .expect("colliding script must compile");
    rt.set_playing(false);
    let tracks_before = rt.list_tracks_json();

    let mut pcm_l = Vec::with_capacity(QUANTUM * 32);
    let mut pcm_r = Vec::with_capacity(QUANTUM * 32);
    let ((ok, released), allocs, deallocs) = measure_allocs(|| {
        let ok = rt.preview_instrument("polysynth", "C4", 0.85, 0.4);
        for _ in 0..32 {
            assert_eq!(rt.render_planar_in_place(QUANTUM), QUANTUM);
            pcm_l.extend_from_slice(rt.planar_left_slice(QUANTUM));
            pcm_r.extend_from_slice(rt.planar_right_slice(QUANTUM));
        }
        let rel = rt.note_off_scoped("C4", "polysynth");
        (ok, rel)
    });
    assert!(
        ok,
        "preview_instrument('polysynth', 'C4', 0.85, 0.4) must succeed"
    );
    assert!(
        released,
        "note_off_scoped('C4', 'polysynth') must release active preview voice"
    );
    assert_eq!((allocs, deallocs), (0, 0));
    let dbfs = rms_dbfs(&pcm_l, &pcm_r);
    assert!(
        dbfs > -35.0,
        "preview_instrument('polysynth') must render bright > -35 dBFS audio even when user script mutes track 'polysynth' (-60db), got {dbfs:.2} dBFS"
    );
    assert_eq!(rt.list_tracks_json(), tracks_before);
}

#[test]
fn test_m41_10b_live_load_script_hot_swap_crossfade_eliminates_step_clicks() {
    let mut rt = WasmAudioRuntime::new(SR);
    let script_a = "\
bpm: 124
automix: off
chords = PolySynth(waveform: #saw, cutoff: 1800hz, attack: 0.002, sustain: 1.0, release: 0.3, gain: 0.55)
mix {
    chords 0db
    master 0db
}
#main 2bars {
    chords [<C3 G3 C4 E4 G4>:8]
}
song {
    #main
}
";
    let script_b = "\
bpm: 124
automix: off
chords = PolySynth(waveform: #saw, cutoff: 1650hz, attack: 0.002, sustain: 1.0, release: 0.3, gain: 0.55).chorus(rate: 0.7hz, depth: 0.30)
mix {
    chords 0db
    master 0db
}
#main 2bars {
    chords [<F3 C4 F4 A4 C5>:8]
}
song {
    #main
}
";
    let _sum_a = rt
        .load_script_quantized(script_a, 0.0)
        .expect("script A must compile");
    rt.set_playing(true);

    let mut left = [0.0_f32; QUANTUM];
    let mut right = [0.0_f32; QUANTUM];
    let mut prev_l = 0.0_f32;
    let mut prev_r = 0.0_f32;
    for _ in 0..120 {
        assert_eq!(rt.render_planar_block(&mut left, &mut right), QUANTUM);
        prev_l = left[QUANTUM - 1];
        prev_r = right[QUANTUM - 1];
        if prev_l.abs().max(prev_r.abs()) > 0.30 && rt.current_beat() > 0.25 {
            break;
        }
    }
    assert!(
        prev_l.abs().max(prev_r.abs()) > 0.28,
        "pre-swap chord must be actively sounding > 0.28 so un-crossfaded reset would step-jump > 0.28, got ({prev_l}, {prev_r})"
    );

    // Immediate hot-swap (`quantize_bars = 0.0`) mid-chord while `is_running == true`.
    let _sum_b = rt
        .load_script_quantized(script_b, 0.0)
        .expect("script B hot-swap must compile");

    let mut max_step_jump = 0.0_f32;
    let mut post_swap_sq = 0.0_f64;
    for _ in 0..16 {
        assert_eq!(rt.render_planar_block(&mut left, &mut right), QUANTUM);
        for i in 0..QUANTUM {
            let step = (left[i] - prev_l).abs().max((right[i] - prev_r).abs());
            max_step_jump = max_step_jump.max(step);
            post_swap_sq += f64::from(left[i] * left[i] + right[i] * right[i]);
            prev_l = left[i];
            prev_r = right[i];
        }
    }
    let post_rms = (post_swap_sq / (16.0 * (QUANTUM as f64) * 2.0)).sqrt();
    assert!(
        post_rms > 0.05,
        "hot-swapped chord must continue sounding continuously without drop-out, got rms={post_rms}"
    );
    assert!(
        max_step_jump < 0.25,
        "hot-swap equal-power crossfade must eliminate mid-chord step clicks (< 0.25), got {max_step_jump}"
    );

    // Also verify default `load_script` (`quantize_bars = 1.0`) back to `script_a` while playing.
    let _sum_a2 = rt
        .load_script(script_a)
        .expect("default load_script hot-swap must compile");
    let mut max_quantized_jump = 0.0_f32;
    for _ in 0..16 {
        assert_eq!(rt.render_planar_block(&mut left, &mut right), QUANTUM);
        for i in 0..QUANTUM {
            let step = (left[i] - prev_l).abs().max((right[i] - prev_r).abs());
            max_quantized_jump = max_quantized_jump.max(step);
            prev_l = left[i];
            prev_r = right[i];
        }
    }
    assert!(
        max_quantized_jump < 0.25,
        "default load_script hot-swap must also stay click-free (< 0.25), got {max_quantized_jump}"
    );
}
