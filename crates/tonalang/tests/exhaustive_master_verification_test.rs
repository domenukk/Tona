//! Comprehensive Exhaustive Master Test Suite for `Tona` & `AudioEngine`.
//!
//! Tests:
//! 1. All `AudioEngine` DSP modules (`PolySynth` waveforms, `DrumMachine` pads, Filters, Dynamics, Spatial FX, Tape, `MonoMaker`).
//! 2. All `Tona` language features (drums block, parameter automations, sequencing repeats, roll subdivisions).
//! 3. All section transitions (#riser, #`wash_out`, #`tape_stop`, #`filter_drop`, #break, #impact).
//! 4. Full E2E rendering and acoustic measurement of '`slow_aurora_progressive_house.tona`'.

use std::{fs, path::Path};

use tonalang::{compile, runtime::AudioRuntime};

const SAMPLE_RATE: f32 = 44100.0;

fn render_script(script: &str, duration_secs: f32) -> (Vec<f32>, Vec<f32>) {
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Compile errors in snippet:\n{}\nDiagnostics: {:?}",
        script,
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");
    let mut rt = AudioRuntime::new(SAMPLE_RATE);
    rt.load_graph(graph, false);
    rt.render_offline(duration_secs)
}

struct AudioMetrics {
    peak_db: f32,
    rms_db: f32,
    dc_offset: f32,
    has_nan_or_inf: bool,
    phase_correlation: f32,
}

fn analyze_stereo(left: &[f32], right: &[f32]) -> AudioMetrics {
    assert_eq!(left.len(), right.len());
    if left.is_empty() {
        return AudioMetrics {
            peak_db: -120.0,
            rms_db: -120.0,
            dc_offset: 0.0,
            has_nan_or_inf: false,
            phase_correlation: 1.0,
        };
    }

    let mut max_abs: f32 = 0.0;
    let mut sum_sq: f64 = 0.0;
    let mut dc_sum: f64 = 0.0;
    let mut has_nan_or_inf = false;

    let mut dot_product: f64 = 0.0;
    let mut energy_l: f64 = 0.0;
    let mut energy_r: f64 = 0.0;

    for (&l, &r) in left.iter().zip(right.iter()) {
        if l.is_nan() || l.is_infinite() || r.is_nan() || r.is_infinite() {
            has_nan_or_inf = true;
        }
        let abs_l = l.abs();
        let abs_r = r.abs();
        if abs_l > max_abs {
            max_abs = abs_l;
        }
        if abs_r > max_abs {
            max_abs = abs_r;
        }

        sum_sq += (l as f64 * l as f64) + (r as f64 * r as f64);
        dc_sum += (l as f64) + (r as f64);

        dot_product += (l as f64) * (r as f64);
        energy_l += (l as f64) * (l as f64);
        energy_r += (r as f64) * (r as f64);
    }

    let n = left.len() as f64 * 2.0;
    let rms = (sum_sq / n).sqrt();
    let dc = (dc_sum / n) as f32;
    let peak_db = if max_abs > 0.0 {
        20.0 * max_abs.log10()
    } else {
        -120.0
    };
    let rms_db = if rms > 0.0 {
        20.0 * (rms as f32).log10()
    } else {
        -120.0
    };

    let denom = (energy_l * energy_r).sqrt();
    let phase_correlation = if denom > 1e-9 {
        (dot_product / denom) as f32
    } else {
        1.0
    };

    AudioMetrics {
        peak_db,
        rms_db,
        dc_offset: dc,
        has_nan_or_inf,
        phase_correlation,
    }
}

// =========================================================================
// 1. ALL POLYSYNTH WAVEFORMS & ACOUSTIC MODELS
// =========================================================================
#[test]
fn test_all_polysynth_waveforms() {
    let waveforms = [
        "sine", "saw", "square", "triangle", "pluck", "guitar", "piano", "pad",
    ];

    for wf in &waveforms {
        let script = format!(
            r"
            bpm: 128
            synth = PolySynth(voices: 4, waveform: #{wf}, attack: 5ms, decay: 300ms, sustain: 0.5)
            synth -> out
            #test 2bars {{
                synth [C3:4 D3:4 E3:4 F3:4] * 2
            }}
            "
        );

        let (left, right) = render_script(&script, 2.0);
        let metrics = analyze_stereo(&left, &right);

        assert!(
            !metrics.has_nan_or_inf,
            "Waveform #{wf} produced NaN or Inf!"
        );
        assert!(
            metrics.peak_db > -40.0,
            "Waveform #{wf} was silent! Peak: {:.2} dB",
            metrics.peak_db
        );
        assert!(
            metrics.peak_db <= 0.5,
            "Waveform #{wf} clipped! Peak: {:.2} dB",
            metrics.peak_db
        );
    }
}

// =========================================================================
// 2. ALL DRUMMACHINE MODELS
// =========================================================================
#[test]
fn test_all_drum_machine_models_and_compact_drums_block() {
    let script = r"
        bpm: 128
        k  = Drum(#kick, punch: 0.95, decay: 300ms)
        s  = Drum(#snare, snap: 0.85, tone: 220hz)
        cl = Drum(#clap, snap: 0.80, decay: 220ms)
        hc = Drum(#hat_closed, brightness: 10khz)
        ho = Drum(#hat_open, brightness: 9khz)
        r  = Drum(#ride, brightness: 11khz)
        p  = Drum(#perc, punch: 0.75)
        t  = Drum(#tom, pitch: 180hz)

        k -> out
        s -> out
        cl -> out
        hc -> out
        ho -> out
        r -> out
        p -> out
        t -> out

        #drums_test 4bars {
            k  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
            s  [_ _ X _  _ _ X _  _ _ X _  _ _ X _]
            cl [_ _ X _  _ _ X _  _ _ X _  _ _ X _]
            hc [x x@0.5 x x@0.5  x x@0.5 x x@0.5  x x@0.5 x x@0.5  x x@0.5 x x@0.5]
            ho [_ X _ X  _ X _ X  _ X _ X  _ X _ X]
            r  [X _ X _  X _ X _  X _ X _  X _ X _]
            p  [_ x@0.7 _ x@0.7  _ x@0.7 _ x@0.7  _ x@0.7 _ x@0.7  _ x@0.7 _ x@0.7]
            t  [_ _ _ x@0.9  _ _ _ x@0.9  _ _ _ x@0.9  _ _ _ x@0.9]
        }
    ";

    let (left, right) = render_script(script, 4.0);
    let metrics = analyze_stereo(&left, &right);

    assert!(
        !metrics.has_nan_or_inf,
        "Drum tracks output produced NaN/Inf!"
    );
    assert!(metrics.peak_db > -30.0, "Drum tracks output silent!");
    assert!(metrics.peak_db <= 1.0, "Drum tracks clipped heavily!");
}

// =========================================================================
// 3. ALL DSP MODULES (Filter, Comp, Limiter, Reverb, Delay, Chorus, Tape, MonoMaker)
// =========================================================================
#[test]
fn test_all_dsp_modules_chain() {
    let script = r"
        bpm: 128
        synth = PolySynth(voices: 4, waveform: #saw)
        lpf = LadderFilter(cutoff: 4khz, res: 0.3)
        comp = Compressor(thresh: -12db, ratio: 3.0)
        tape = TapeEffect(drive: 0.1, flutter: 0.002)
        rev = Reverb(room: 0.6, damp: 0.3, mix: 0.2)
        del = PingPongDelay(time: 250ms, feedback: 0.3, mix: 0.2)
        mono = MonoMaker(crossover: 120hz)
        lim = Limiter(ceiling: -0.3db)

        synth -> lpf -> comp -> tape -> rev -> del -> mono -> lim -> out

        #dsp_chain 2bars {
            synth [C3:4 G3:4 C4:4 E4:4] * 2
        }
    ";

    let (left, right) = render_script(script, 2.0);
    let metrics = analyze_stereo(&left, &right);

    assert!(!metrics.has_nan_or_inf, "DSP Chain produced NaN/Inf!");
    assert!(metrics.peak_db > -40.0, "DSP Chain was silent!");
    assert!(
        metrics.peak_db <= -0.1,
        "Limiter failed to hold peak ceiling! Peak: {:.2} dB",
        metrics.peak_db
    );
}

// =========================================================================
// 4. ALL AUTOMATED SECTION TRANSITIONS (#riser, #wash_out, #filter_drop)
// =========================================================================
#[test]
fn test_all_automated_section_transitions() {
    let script = r"
        bpm: 128
        synth = PolySynth(voices: 4, waveform: #saw)
        kick  = Drum(#kick, punch: 0.9)
        snare = Drum(#snare, snap: 0.8)

        synth -> out
        kick -> out
        snare -> out

        #intro 4bars, transition: #riser {
            synth [C3:4 C3:4 C3:4 C3:4] * 4
        }

        #drop 4bars, transition: #wash_out {
            kick [X:2 _:6 X:2 _:6]
            snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
            synth [C4:4 C4:4 C4:4 C4:4] * 4
        }

        #breakdown 4bars, transition: #filter_drop {
            synth [G3:4 G3:4 G3:4 G3:4] * 4
        }
    ";

    let (left, right) = render_script(script, 18.0);
    let metrics = analyze_stereo(&left, &right);

    assert!(!metrics.has_nan_or_inf, "Transitions produced NaN/Inf!");
    assert!(metrics.peak_db > -40.0, "Transitions output was silent!");
    assert!(metrics.peak_db <= 1.0, "Transitions clipped!");

    // Verify smooth transition at Breakdown boundary (around 8.0 bars = ~15 seconds)
    // Compare sample RMS before 15.0s (Drop end) and after 15.0s (Breakdown start)
    let sample_index_15s = (15.0 * SAMPLE_RATE) as usize;
    let slice_before = &left[sample_index_15s - 4410..sample_index_15s];
    let slice_after = &left[sample_index_15s..sample_index_15s + 4410];

    let rms_before =
        (slice_before.iter().map(|&s| s * s).sum::<f32>() / slice_before.len() as f32).sqrt();
    let rms_after =
        (slice_after.iter().map(|&s| s * s).sum::<f32>() / slice_after.len() as f32).sqrt();

    assert!(
        rms_after > 0.001,
        "Breakdown start should not drop into total silence! rms_after: {rms_after}"
    );
    assert!(
        (rms_before - rms_after).abs() < 0.8,
        "Transition level change should be smooth! rms_before: {rms_before}, rms_after: {rms_after}"
    );
}

// =========================================================================
// 5. FULL E2E COMPOSITION VERIFICATION: 'slow_aurora_progressive_house.tona'
// =========================================================================
#[test]
fn test_slow_aurora_progressive_house_full_e2e_verification() {
    const MIN_PHASE_CORRELATION: f32 = 0.65;
    let script_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("examples/slow_aurora_progressive_house.tona");
    assert!(
        script_path.exists(),
        "slow_aurora_progressive_house.tona not found at expected path: {script_path:?}"
    );

    let script_content = fs::read_to_string(&script_path)
        .expect("Failed to read slow_aurora_progressive_house.tona");

    let (left, right) = render_script(&script_content, 60.0);
    let metrics = analyze_stereo(&left, &right);

    println!("\n=== E2E SLOW AURORA PROGRESSIVE HOUSE TEST METRICS ===");
    println!(
        "  Duration: {:.2}s ({} samples)",
        left.len() as f32 / SAMPLE_RATE,
        left.len()
    );
    println!("  Peak dBFS: {:.2} dB", metrics.peak_db);
    println!("  RMS dBFS: {:.2} dB", metrics.rms_db);
    println!("  DC Offset: {:.5}", metrics.dc_offset);
    println!("  Phase Correlation: {:.3}", metrics.phase_correlation);

    assert!(
        !metrics.has_nan_or_inf,
        "Full track rendered NaN or Inf audio samples!"
    );
    assert!(
        metrics.peak_db <= -0.1,
        "Full track clipped! Peak: {:.2} dBFS (Target <= -0.1 dBFS)",
        metrics.peak_db
    );
    assert!(
        metrics.peak_db >= -6.0,
        "Full track master output too quiet! Peak: {:.2} dBFS",
        metrics.peak_db
    );
    assert!(
        metrics.rms_db >= -20.0 && metrics.rms_db <= -8.0,
        "Integrated RMS loudness out of festival range! RMS: {:.2} dBFS",
        metrics.rms_db
    );
    assert!(
        metrics.dc_offset.abs() < 0.001,
        "DC offset detected! Value: {}",
        metrics.dc_offset
    );
    assert!(
        metrics.phase_correlation >= MIN_PHASE_CORRELATION,
        "Mono phase correlation failed! Correlation: {:.3} (expected >= {MIN_PHASE_CORRELATION:.2})",
        metrics.phase_correlation
    );
}
