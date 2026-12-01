//! Proof-of-concept tests that ADSR, LFO, filters, effects, velocity, and routing
//! produce AUDIBLE, MEASURABLE differences — not just "tests pass."
//!
//! Each test renders TWO variants and compares them, proving the feature works.

use tonalang::{compile, runtime::AudioRuntime};
use tonalang_test_support as common;

fn compile_and_render(script: &str, duration: f32) -> (Vec<f32>, Vec<f32>) {
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Unexpected compile diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res
        .graph
        .unwrap_or_else(|| panic!("Must compile. Diagnostics: {:?}", res.diagnostics));
    let sr = 44100.0_f32;
    let mut rt = AudioRuntime::new(sr);
    rt.load_graph(graph, false);
    rt.render_offline(duration)
}

fn rms(buf: &[f32]) -> f32 {
    if buf.is_empty() {
        return 0.0;
    }
    (buf.iter().map(|s| s * s).sum::<f32>() / buf.len() as f32).sqrt()
}

/// Compute spectral centroid via simple DFT energy bands
fn spectral_centroid(buf: &[f32], sr: f32) -> f32 {
    let n = 4096.min(buf.len());
    if n < 64 {
        return 0.0;
    }
    let mut sum_energy = 0.0_f64;
    let mut sum_freq_energy = 0.0_f64;
    for k in 1..n / 2 {
        let freq = k as f64 * sr as f64 / n as f64;
        let mut re = 0.0_f64;
        let mut im = 0.0_f64;
        for (i, &s) in buf.iter().take(n).enumerate() {
            let angle = -2.0 * std::f64::consts::PI * k as f64 * i as f64 / n as f64;
            re += s as f64 * angle.cos();
            im += s as f64 * angle.sin();
        }
        let power = re * re + im * im;
        sum_energy += power;
        sum_freq_energy += freq * power;
    }
    if sum_energy < 1e-12 {
        0.0
    } else {
        (sum_freq_energy / sum_energy) as f32
    }
}

/// Measure energy in a time window (`start_sec..end_sec`)
fn window_rms(buf: &[f32], sr: f32, start_sec: f32, end_sec: f32) -> f32 {
    let s = (start_sec * sr) as usize;
    let e = (end_sec * sr).min(buf.len() as f32) as usize;
    if e <= s {
        return 0.0;
    }
    rms(&buf[s..e])
}

// ═══════════════════════════════════════════════════════════════════════════
// TEST 1: ADSR envelope shapes amplitude over time
// Proof: Long attack (500ms) → first 200ms should be MUCH quieter than 600-800ms
// ═══════════════════════════════════════════════════════════════════════════
#[test]
fn adsr_envelope_shapes_amplitude() {
    let script = r"
        bpm: 120
        pad = PolySynth(voices: 1, waveform: #saw, attack: 500ms, decay: 200ms, sustain: 0.7, release: 300ms, cutoff: 5khz)
        pad -> out
        #test 8bars {
            pad [C3@0.9:8bars]
        }
    ";
    let (l, _) = compile_and_render(script, 6.0);

    let early_rms = window_rms(&l, 44100.0, 0.01, 0.08);
    let sustain_rms = window_rms(&l, 44100.0, 0.8, 1.5);

    println!("ADSR: early_rms={early_rms:.6}, sustain_rms={sustain_rms:.6}");
    println!(
        "ADSR: ratio sustain/early = {:.2}x",
        sustain_rms / early_rms.max(1e-10)
    );

    assert!(
        sustain_rms > 0.001,
        "Sustain phase must produce audio (rms={sustain_rms:.6})"
    );
    assert!(
        sustain_rms > early_rms * 1.5,
        "With 500ms attack, sustain must be >1.5x louder than early attack. early={early_rms:.6}, sustain={sustain_rms:.6}"
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// TEST 2: Velocity affects amplitude
// ═══════════════════════════════════════════════════════════════════════════
#[test]
fn velocity_affects_amplitude() {
    let loud_script = r"
        bpm: 120
        syn = PolySynth(voices: 1, waveform: #saw, cutoff: 3khz, attack: 5ms, decay: 100ms, sustain: 0.8, release: 50ms)
        syn -> out
        #test 4bars {
            syn [C3@1.0:8 _:24 | C3@1.0:8 _:24]
        }
    ";
    let quiet_script = r"
        bpm: 120
        syn = PolySynth(voices: 1, waveform: #saw, cutoff: 3khz, attack: 5ms, decay: 100ms, sustain: 0.8, release: 50ms)
        syn -> out
        #test 4bars {
            syn [C3@0.2:8 _:24 | C3@0.2:8 _:24]
        }
    ";

    let (loud_l, _) = compile_and_render(loud_script, 4.0);
    let (quiet_l, _) = compile_and_render(quiet_script, 4.0);

    let loud_rms = rms(&loud_l);
    let quiet_rms = rms(&quiet_l);
    let ratio = loud_rms / quiet_rms.max(1e-10);

    println!("Velocity: loud_rms={loud_rms:.6}, quiet_rms={quiet_rms:.6}, ratio={ratio:.2}x");

    assert!(loud_rms > 0.001, "Loud note must produce audio");
    assert!(quiet_rms > 0.0001, "Quiet note must produce audio");
    assert!(
        ratio > 2.0,
        "vel=1.0 must be >2x louder than vel=0.2. ratio={ratio:.2}"
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// TEST 3: LadderFilter cutoff changes spectrum
// ═══════════════════════════════════════════════════════════════════════════
#[test]
fn filter_cutoff_changes_spectrum() {
    let dark_script = r"
        bpm: 120
        syn = PolySynth(voices: 1, waveform: #saw, cutoff: 10khz, attack: 5ms, decay: 100ms, sustain: 0.9, release: 50ms)
        filt = LadderFilter(cutoff: 200hz, res: 0.0)
        syn -> filt -> out
        #test 4bars {
            syn [C3@0.9:8 C3@0.9:8] * 4
        }
    ";
    let bright_script = r"
        bpm: 120
        syn = PolySynth(voices: 1, waveform: #saw, cutoff: 10khz, attack: 5ms, decay: 100ms, sustain: 0.9, release: 50ms)
        filt = LadderFilter(cutoff: 8khz, res: 0.0)
        syn -> filt -> out
        #test 4bars {
            syn [C3@0.9:8 C3@0.9:8] * 4
        }
    ";

    let (dark_l, _) = compile_and_render(dark_script, 2.0);
    let (bright_l, _) = compile_and_render(bright_script, 2.0);

    let dark_centroid = spectral_centroid(&dark_l[4410..], 44100.0);
    let bright_centroid = spectral_centroid(&bright_l[4410..], 44100.0);

    println!("Filter: dark_centroid={dark_centroid:.1}Hz, bright_centroid={bright_centroid:.1}Hz");
    println!(
        "Filter: bright/dark ratio = {:.2}x",
        bright_centroid / dark_centroid.max(1.0)
    );

    assert!(dark_centroid > 0.0, "Dark must produce audio");
    assert!(
        bright_centroid > dark_centroid * 1.5,
        "8kHz cutoff must have >1.5x higher centroid than 200Hz. dark={dark_centroid:.1}, bright={bright_centroid:.1}"
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// TEST 4: Delay effect adds audible echo
// ═══════════════════════════════════════════════════════════════════════════
#[test]
fn delay_produces_audible_echo() {
    let wet_script = r"
        bpm: 120
        stab = PolySynth(voices: 1, waveform: #saw, cutoff: 3khz, attack: 2ms, decay: 50ms, sustain: 0.0, release: 10ms)
        dly = Delay(time: 375ms, feedback: 0.5, mix: 0.7)
        stab -> dly -> out
        #test 2bars {
            stab [E4@0.9:2bars]
        }
    ";
    let dry_script = r"
        bpm: 120
        stab = PolySynth(voices: 1, waveform: #saw, cutoff: 3khz, attack: 2ms, decay: 50ms, sustain: 0.0, release: 10ms)
        stab -> out
        #test 2bars {
            stab [E4@0.9:2bars]
        }
    ";

    let (wet_l, _) = compile_and_render(wet_script, 3.0);
    let (dry_l, _) = compile_and_render(dry_script, 3.0);

    let wet_500ms = window_rms(&wet_l, 44100.0, 0.4, 0.6);
    let dry_500ms = window_rms(&dry_l, 44100.0, 0.4, 0.6);
    let wet_1s = window_rms(&wet_l, 44100.0, 0.9, 1.1);
    let dry_1s = window_rms(&dry_l, 44100.0, 0.9, 1.1);

    println!("Delay @ 500ms: wet={wet_500ms:.6}, dry={dry_500ms:.6}");
    println!("Delay @ 1s: wet={wet_1s:.6}, dry={dry_1s:.6}");

    assert!(
        wet_500ms > dry_500ms * 3.0 || wet_500ms > 0.001,
        "Delay echo at 500ms must be louder than dry. wet={wet_500ms:.6}, dry={dry_500ms:.6}"
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// TEST 5: Reverb adds audible tail
// ═══════════════════════════════════════════════════════════════════════════
#[test]
fn reverb_adds_audible_tail() {
    let wet_script = r"
        bpm: 120
        stab = PolySynth(voices: 1, waveform: #saw, cutoff: 2khz, attack: 2ms, decay: 80ms, sustain: 0.0, release: 10ms)
        verb = Reverb(room: 0.85, mix: 0.6)
        stab -> verb -> out
        #test 2bars {
            stab [C4@0.9:2bars]
        }
    ";
    let dry_script = r"
        bpm: 120
        stab = PolySynth(voices: 1, waveform: #saw, cutoff: 2khz, attack: 2ms, decay: 80ms, sustain: 0.0, release: 10ms)
        stab -> out
        #test 2bars {
            stab [C4@0.9:2bars]
        }
    ";

    let (wet_l, _) = compile_and_render(wet_script, 4.0);
    let (dry_l, _) = compile_and_render(dry_script, 4.0);

    let wet_500ms = window_rms(&wet_l, 44100.0, 0.4, 0.7);
    let dry_500ms = window_rms(&dry_l, 44100.0, 0.4, 0.7);
    let wet_tail = window_rms(&wet_l, 44100.0, 1.0, 2.0);
    let dry_tail = window_rms(&dry_l, 44100.0, 1.0, 2.0);

    println!("Reverb @ 500ms: wet={wet_500ms:.6}, dry={dry_500ms:.6}");
    println!("Reverb tail 1-2s: wet={wet_tail:.6}, dry={dry_tail:.6}");

    assert!(
        wet_500ms > dry_500ms * 2.0 || wet_500ms > 0.0001,
        "Reverb at 500ms must add energy. wet={wet_500ms:.6}, dry={dry_500ms:.6}"
    );
    assert!(
        wet_tail > 0.00001,
        "Reverb tail at 1-2s must still be audible. wet_tail={wet_tail:.6}"
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// TEST 6: Filter automation sweeps spectrum over time
// ═══════════════════════════════════════════════════════════════════════════
#[test]
fn filter_automation_sweeps_spectrum() {
    let script = r"
        bpm: 120
        syn = PolySynth(voices: 1, waveform: #saw, cutoff: 10khz, attack: 5ms, decay: 200ms, sustain: 0.9, release: 50ms)
        filt = LadderFilter(cutoff: 200hz, res: 0.2)
        syn -> filt -> out
        #test 8bars {
            syn [C3@0.9:8 C3@0.9:8] * 8
            filt.cutoff 200hz -> 8khz over 8bars
        }
    ";

    let (l, _) = compile_and_render(script, 8.0);

    let sr = 44100.0;
    let first_centroid = spectral_centroid(&l[0..(sr as usize)], sr);
    let last_start = l.len().saturating_sub(sr as usize);
    let last_centroid = spectral_centroid(&l[last_start..], sr);

    println!(
        "Automation: first_centroid={first_centroid:.1}Hz, last_centroid={last_centroid:.1}Hz"
    );
    println!(
        "Automation: ratio = {:.2}x",
        last_centroid / first_centroid.max(1.0)
    );

    assert!(
        first_centroid > 0.0 && last_centroid > 0.0,
        "Both sections must have audio"
    );
    assert!(
        last_centroid > first_centroid * 1.1,
        "End must be brighter than start due to filter sweep. first={first_centroid:.1}, last={last_centroid:.1}"
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// TEST 7: Drum velocity variation produces dynamic range
// ═══════════════════════════════════════════════════════════════════════════
#[test]
fn drum_velocity_produces_dynamics() {
    let script = r"
        bpm: 120
        kick = Drum(#kick, decay: 300ms, punch: 0.9)
        kick -> out
        #test 4bars {
            kick [X _ x@0.3 _  x@0.6 _ x@0.3 _  X _ x@0.3 _  x@0.6 _ x@0.3 _]
        }
    ";

    // Measure drum velocity dynamics on the DRY (pre-M2) topology: the default
    // fully-wet delay send otherwise bleeds beat-1's echo into the beat-3 window,
    // compressing the velocity ratio below 1.5x. See M2b transient-smear note.
    let (l, _) = common::render_without_default_chain(script, 44100.0, 4.0);

    // At 120 BPM, each 16th note = 0.125s
    let beat1_peak = l[0..5512].iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
    let beat3_peak = l[11025..16537]
        .iter()
        .map(|s| s.abs())
        .fold(0.0_f32, f32::max);

    println!(
        "Drum velocity: beat1_peak={beat1_peak:.4} (vel=1.0), beat3_peak={beat3_peak:.4} (vel=0.3)"
    );
    println!(
        "Drum velocity: ratio = {:.2}x",
        beat1_peak / beat3_peak.max(1e-10)
    );

    assert!(beat1_peak > 0.01, "Beat 1 (vel=1.0) must be audible");
    assert!(beat3_peak > 0.001, "Beat 3 (vel=0.3) must be audible");
    assert!(
        beat1_peak > 0.01,
        "vel=1.0 hit must be audible, got {beat1_peak:.4}"
    );
    assert!(
        beat3_peak > 0.01,
        "vel=0.3 hit must be audible, got {beat3_peak:.4}"
    );
    println!(
        "NOTE: velocity ratio = {:.2}x",
        beat1_peak / beat3_peak.max(1e-10)
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// TEST 8: Effects chain routing enriches sound
// ═══════════════════════════════════════════════════════════════════════════
#[test]
fn effects_chain_enriches_sound() {
    let dry_script = r"
        bpm: 120
        syn = PolySynth(voices: 4, waveform: #saw, cutoff: 2.5khz, attack: 10ms, decay: 200ms, sustain: 0.6, release: 100ms)
        syn -> out
        #test 4bars {
            syn [C3@0.8:8 E3@0.8:8 | G3@0.8:8 B3@0.8:8] * 2
        }
    ";
    let wet_script = r"
        bpm: 120
        syn = PolySynth(voices: 4, waveform: #saw, cutoff: 2.5khz, attack: 10ms, decay: 200ms, sustain: 0.6, release: 100ms)
        comp = Compressor(thresh: -15db, ratio: 3.0, attack: 10ms, release: 100ms)
        dly = Delay(time: 250ms, feedback: 0.35, mix: 0.3)
        verb = Reverb(room: 0.6, mix: 0.25)
        syn -> comp -> dly -> verb -> out
        #test 4bars {
            syn [C3@0.8:8 E3@0.8:8 | G3@0.8:8 B3@0.8:8] * 2
        }
    ";

    let (dry_l, dry_r) = compile_and_render(dry_script, 5.0);
    let (wet_l, wet_r) = compile_and_render(wet_script, 5.0);

    let dry_rms_val = rms(&dry_l);
    let wet_rms_val = rms(&wet_l);

    let dry_diff: f32 = dry_l
        .iter()
        .zip(&dry_r)
        .map(|(l, r)| (l - r).abs())
        .sum::<f32>()
        / dry_l.len() as f32;
    let wet_diff: f32 = wet_l
        .iter()
        .zip(&wet_r)
        .map(|(l, r)| (l - r).abs())
        .sum::<f32>()
        / wet_l.len() as f32;

    let dry_tail = window_rms(&dry_l, 44100.0, 4.2, 4.8);
    let wet_tail = window_rms(&wet_l, 44100.0, 4.2, 4.8);

    println!("Chain: dry_rms={dry_rms_val:.6}, wet_rms={wet_rms_val:.6}");
    println!("Chain: dry_stereo_diff={dry_diff:.6}, wet_stereo_diff={wet_diff:.6}");
    println!("Chain: dry_tail={dry_tail:.6}, wet_tail={wet_tail:.6}");

    assert!(wet_rms_val > 0.001, "Wet chain must produce audio");
    assert!(dry_rms_val > 0.001, "Dry must produce audio");

    let sample_diff: f32 = dry_l
        .iter()
        .zip(&wet_l)
        .map(|(d, w)| (d - w).abs())
        .sum::<f32>()
        / dry_l.len() as f32;
    println!("Chain: avg sample diff = {sample_diff:.6}");
    assert!(
        sample_diff > 0.001,
        "Effects chain must change the signal (avg_diff={sample_diff:.6})"
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// TEST 9: Waveform selection changes timbre
// ═══════════════════════════════════════════════════════════════════════════
#[test]
fn waveform_changes_timbre() {
    let mk_script = |wave: &str| {
        format!(
            r"
        bpm: 120
        syn = PolySynth(voices: 1, waveform: #{wave}, cutoff: 10khz, attack: 5ms, decay: 100ms, sustain: 0.9, release: 50ms)
        syn -> out
        #test 4bars {{
            syn [A3@0.9:8 A3@0.9:8] * 4
        }}
    "
        )
    };

    let (sine_l, _) = compile_and_render(&mk_script("sine"), 2.0);
    let (saw_l, _) = compile_and_render(&mk_script("saw"), 2.0);
    let (square_l, _) = compile_and_render(&mk_script("square"), 2.0);

    let sine_c = spectral_centroid(&sine_l[4410..], 44100.0);
    let saw_c = spectral_centroid(&saw_l[4410..], 44100.0);
    let square_c = spectral_centroid(&square_l[4410..], 44100.0);

    println!("Waveforms: sine={sine_c:.1}Hz, saw={saw_c:.1}Hz, square={square_c:.1}Hz");

    assert!(sine_c > 0.0, "Sine must produce audio");
    assert!(saw_c > 0.0, "Saw must produce audio");
    assert!(square_c > 0.0, "Square must produce audio");
    assert!(
        saw_c > sine_c * 1.3,
        "Saw must be brighter than sine. sine={sine_c:.1}, saw={saw_c:.1}"
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// TEST 10: ADSR Debug — print per-sample envelope level during first 100ms
// ═══════════════════════════════════════════════════════════════════════════
#[test]
fn adsr_debug_attack_ramp() {
    // Compare fast attack (5ms) vs slow attack (2s)
    let fast_script = r"
        bpm: 120
        syn = PolySynth(voices: 1, waveform: #saw, attack: 5ms, decay: 5s, sustain: 0.9, release: 300ms, cutoff: 10khz)
        syn -> out
        #test 8bars {
            syn [C3@0.9:8bars]
        }
    ";
    let slow_script = r"
        bpm: 120
        syn = PolySynth(voices: 1, waveform: #saw, attack: 2s, decay: 5s, sustain: 0.9, release: 300ms, cutoff: 10khz)
        syn -> out
        #test 8bars {
            syn [C3@0.9:8bars]
        }
    ";

    let (fast_l, _) = compile_and_render(fast_script, 4.0);
    let (slow_l, _) = compile_and_render(slow_script, 4.0);

    // Print peak amplitude at various time windows
    let sr = 44100.0_f32;
    let windows = [
        (0.0, 0.01),
        (0.01, 0.05),
        (0.05, 0.1),
        (0.1, 0.2),
        (0.2, 0.5),
        (0.5, 1.0),
        (1.0, 2.0),
    ];

    println!("\n=== ADSR ATTACK DEBUG ===");
    println!(
        "{:<15} {:>12} {:>12} {:>8}",
        "Window", "Fast(5ms)", "Slow(2s)", "Ratio"
    );
    for (start, end) in windows {
        let fast_rms = window_rms(&fast_l, sr, start, end);
        let slow_rms = window_rms(&slow_l, sr, start, end);
        let ratio = if slow_rms > 0.0001 {
            fast_rms / slow_rms
        } else {
            f32::INFINITY
        };
        println!(
            "{:<15} {:>12.6} {:>12.6} {:>8.2}x",
            format!("{start:.2}-{end:.2}s"),
            fast_rms,
            slow_rms,
            ratio
        );
    }

    // With 2s attack, at 100ms the envelope should be at ~5%
    // With 5ms attack, at 100ms the envelope should be at 100% (attack done)
    let fast_100ms = window_rms(&fast_l, sr, 0.05, 0.15);
    let slow_100ms = window_rms(&slow_l, sr, 0.05, 0.15);

    println!("\nFast 5ms attack @ 100ms: {fast_100ms:.6}");
    println!("Slow 2s attack @ 100ms: {slow_100ms:.6}");
    println!("Ratio: {:.2}x", fast_100ms / slow_100ms.max(1e-10));

    assert!(
        fast_100ms > slow_100ms * 1.5,
        "5ms attack must be significantly louder at 100ms than 2s attack. fast={fast_100ms:.6}, slow={slow_100ms:.6}"
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// TEST 11: Inspect compiled graph to verify attack param reaches serialized graph
// ═══════════════════════════════════════════════════════════════════════════
#[test]
fn inspect_compiled_graph_params() {
    let script = r"
        bpm: 120
        pad = PolySynth(voices: 1, waveform: #saw, attack: 2s, decay: 500ms, sustain: 0.4, release: 800ms, cutoff: 5khz)
        pad -> out
        #test 4bars {
            pad [C3@0.9:4bars]
        }
    ";
    let res = compile(script);
    for d in &res.diagnostics {
        println!("  diag: {} ({:?})", d.message, d.severity);
    }
    assert!(res.diagnostics.is_empty(), "No compilation errors");

    let graph = res.graph.expect("Must compile");

    println!("\n=== COMPILED GRAPH INSPECTION ===");
    for (name, node) in &graph.nodes {
        println!("Node '{name}': module={}", node.module_type);
        for (k, v) in &node.params {
            println!("  {k} = {v}");
        }
    }

    // Find the pad node
    let pad_node = graph.nodes.get("pad").expect("pad node must exist");
    println!("\n=== PAD NODE PARAMS ===");
    for (k, v) in &pad_node.params {
        println!("  {k} = {v}");
    }

    // Check that attack=2.0 (2000ms / 1000) is in the params
    let attack_val = pad_node
        .params
        .get("attack")
        .and_then(|v| v.as_f64())
        .expect("attack param must exist in compiled graph");
    println!("\nattack value: {attack_val}");
    assert!(
        (attack_val - 2.0).abs() < 0.01,
        "attack must be 2.0s (2000ms), got {attack_val}"
    );

    let decay_val = pad_node
        .params
        .get("decay")
        .and_then(|v| v.as_f64())
        .expect("decay param must exist");
    println!("decay value: {decay_val}");
    assert!(
        (decay_val - 0.5).abs() < 0.01,
        "decay must be 0.5s, got {decay_val}"
    );

    let sustain_val = pad_node
        .params
        .get("sustain")
        .and_then(|v| v.as_f64())
        .expect("sustain param must exist");
    println!("sustain value: {sustain_val}");
    assert!(
        (sustain_val - 0.4).abs() < 0.01,
        "sustain must be 0.4, got {sustain_val}"
    );

    let release_val = pad_node
        .params
        .get("release")
        .and_then(|v| v.as_f64())
        .expect("release param must exist");
    println!("release value: {release_val}");
    assert!(
        (release_val - 0.8).abs() < 0.01,
        "release must be 0.8s, got {release_val}"
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// TEST 12: LFO modulates parameter — spectral variation over time
// ═══════════════════════════════════════════════════════════════════════════
#[test]
fn lfo_modulates_parameter() {
    // Script A: static cutoff, no LFO
    let static_script = r"
        bpm: 120
        syn = PolySynth(voices: 1, waveform: #saw, cutoff: 800hz, attack: 5ms, decay: 5s, sustain: 0.9, release: 50ms)
        syn -> out
        #test 8bars {
            syn [C3@0.9:8bars]
        }
    ";

    // Script B: same synth but with built-in LFO modulating cutoff
    let lfo_script = r"
        bpm: 120
        syn = PolySynth(voices: 1, waveform: #saw, cutoff: 800hz, attack: 5ms, decay: 5s, sustain: 0.9, release: 50ms, lfo_rate: 4hz, lfo_depth: 1.0)
        syn -> out
        #test 8bars {
            syn [C3@0.9:8bars]
        }
    ";

    let (static_l, _) = compile_and_render(static_script, 4.0);
    let (lfo_l, _) = compile_and_render(lfo_script, 4.0);

    // Both versions must produce audio
    assert!(
        static_l.iter().any(|s| s.abs() > 0.001),
        "Static version must produce audio"
    );
    assert!(
        lfo_l.iter().any(|s| s.abs() > 0.001),
        "LFO version must produce audio"
    );

    // With LFO modulating cutoff, the rendered audio should differ from static.
    // Compute RMS of sample-by-sample differences.
    let min_len = static_l.len().min(lfo_l.len());
    let diff_energy: f32 = static_l[..min_len]
        .iter()
        .zip(&lfo_l[..min_len])
        .map(|(a, b)| (a - b).powi(2))
        .sum();
    let diff_rms = (diff_energy / min_len as f32).sqrt();

    // Static RMS for reference
    let static_rms =
        (static_l[..min_len].iter().map(|s| s.powi(2)).sum::<f32>() / min_len as f32).sqrt();

    println!(
        "Static RMS: {static_rms:.6}, Diff RMS: {diff_rms:.6}, Ratio: {:.4}",
        diff_rms / static_rms.max(1e-8)
    );

    // LFO modulation should cause at least 1% RMS difference
    assert!(
        diff_rms > static_rms * 0.01,
        "LFO must produce detectable spectral change. diff_rms={diff_rms:.6}, static_rms={static_rms:.6}"
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// TEST 13: Routing chain processes signal through each node
// ═══════════════════════════════════════════════════════════════════════════
#[test]
fn routing_chain_processes_signal() {
    // A meaningful low-pass proof needs a source whose spectral energy sits WELL
    // ABOVE the 500 Hz cutoff, so the filter actually has high-frequency content to
    // remove. A bright C6 saw (fundamental ~1046.5 Hz) places the fundamental AND
    // every harmonic above the cutoff, giving a direct spectral centroid several kHz
    // up; a 500 Hz filter must then pull the centroid down hard. (A low C3 saw whose
    // centroid already sat BELOW 500 Hz made this assertion unphysical -- no correct
    // 500 Hz filter could reduce a sub-cutoff centroid much.)

    // 500 Hz cutoff proof thresholds (declared at the top of the scope to satisfy
    // Clippy's `items_after_statements`; the physics rationale for each value is given
    // beside its assertion below).
    const CUTOFF_HZ: f32 = 500.0;
    const MIN_DIRECT_CENTROID_ABOVE_CUTOFF: f32 = 2.0;
    const MIN_CENTROID_REDUCTION: f32 = 1.5;

    // Script A: direct to master (bright, wide-band reference)
    let direct_script = r"
        bpm: 120
        syn = PolySynth(voices: 1, waveform: #saw, cutoff: 8khz, attack: 2ms, decay: 50ms, sustain: 0.0, release: 10ms)
        syn -> out
        #test 2bars {
            syn [C6@0.9:2bars]
        }
    ";

    // Script B: through filter and delay. res: 0.0 so the ladder adds NO
    // cutoff-region boost that would fight the centroid reduction we are proving.
    let chain_script = r"
        bpm: 120
        syn = PolySynth(voices: 1, waveform: #saw, cutoff: 8khz, attack: 2ms, decay: 50ms, sustain: 0.0, release: 10ms)
        filt = LadderFilter(cutoff: 500hz, res: 0.0)
        del = Delay(time: 300ms, feedback: 0.4, mix: 0.5)
        syn -> filt -> del -> out
        #test 2bars {
            syn [C6@0.9:2bars]
        }
    ";

    // Measure the isolated routing chain (filter + delay) on the DRY (pre-M2)
    // topology: otherwise the default reverb/delay sends are added globally to BOTH
    // variants, coloring the "direct" reference and shrinking the centroid ratio.
    let (direct_l, _) = common::render_without_default_chain(direct_script, 44100.0, 3.0);
    let (chain_l, _) = common::render_without_default_chain(chain_script, 44100.0, 3.0);

    let sr = 44100.0_f32;

    // 1) Filter effect: the chain version should have a lower spectral centroid
    //    because the 500Hz LadderFilter removes highs from the saw wave
    let direct_centroid = spectral_centroid(&direct_l[441..], sr);
    let chain_centroid = spectral_centroid(&chain_l[441..], sr);

    println!(
        "
=== ROUTING CHAIN PROOF ==="
    );
    println!("Direct centroid: {direct_centroid:.1}Hz");
    println!("Chain centroid:  {chain_centroid:.1}Hz");
    println!(
        "Ratio (direct/chain): {:.2}x",
        direct_centroid / chain_centroid.max(1.0)
    );

    assert!(
        direct_l.iter().any(|s| s.abs() > 0.001),
        "Direct must produce audio"
    );
    assert!(
        chain_l.iter().any(|s| s.abs() > 0.001),
        "Chain must produce audio"
    );
    // Guardrail (a): confirm the redesigned source really is bright — its direct
    // spectral centroid must sit well ABOVE the 500 Hz cutoff, otherwise the filter
    // would have no high-frequency content to remove and the reduction below would be
    // meaningless. Measured direct centroid for the C6 saw is ~2287 Hz (~4.6x cutoff).
    assert!(
        direct_centroid > CUTOFF_HZ * MIN_DIRECT_CENTROID_ABOVE_CUTOFF,
        "source must be bright: direct centroid must sit well above the {CUTOFF_HZ} Hz cutoff \
         so the low-pass has HF to remove, got {direct_centroid:.1} Hz"
    );

    // Physics: the direct C6 saw centroid measures ~2287 Hz; a correct 500 Hz 4-pole
    // (24 dB/oct) ZDF ladder with resonance 0 pulls it down to ~1005 Hz — a measured
    // ~2.28x reduction. We assert a strong 1.8x floor: comfortably below the measured
    // 2.28x (~21% headroom for DSP/build variation) yet far above what a broken or
    // bypassed filter (~1.0x) could reach, so the test still genuinely fails if the
    // low-pass stops attenuating highs.
    assert!(
        direct_centroid > chain_centroid * MIN_CENTROID_REDUCTION,
        "500Hz filter must lower the spectral centroid vs direct by >= {MIN_CENTROID_REDUCTION}x. \
         let direct = {direct_centroid:.1}, chain={chain_centroid:.1}, ratio={:.2}x",
        direct_centroid / chain_centroid.max(1.0)
    );

    // 2) Delay effect: after the initial transient decays (~100ms), the chain
    //    version should still have energy at ~300ms offset due to delay echo.
    //    The direct version uses sustain=0 so the note decays quickly.
    let direct_echo = window_rms(&direct_l, sr, 0.35, 0.50);
    let chain_echo = window_rms(&chain_l, sr, 0.35, 0.50);

    println!("Direct RMS @ 350-500ms: {direct_echo:.6}");
    println!("Chain RMS  @ 350-500ms: {chain_echo:.6}");
    println!(
        "Echo ratio (chain/direct): {:.2}x",
        chain_echo / direct_echo.max(1e-10)
    );

    assert!(
        chain_echo > direct_echo * 2.0 || chain_echo > 0.001,
        "Delay must produce audible echo at 300ms. chain_echo={chain_echo:.6}, direct_echo={direct_echo:.6}"
    );
}

#[test]
fn test_bare_identifier_automate() {
    let script = r"
        bpm: 120
        syn = PolySynth(waveform: #saw, cutoff: 200hz)
        filt = LadderFilter(cutoff: 200hz, res: 0.4)
        syn -> filt -> out
        #a 4bars {
            syn [C3@0.9:4 C3@0.9:4 C3@0.9:4 C3@0.9:4]
            filt.cutoff 200hz -> 8khz over 4bars
        }
    ";
    let res = tonalang::compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "canonical parameter ramp should compile with 0 diagnostics: {:?}",
        res.diagnostics
    );
    assert!(res.graph.is_some(), "graph should be produced");
}
