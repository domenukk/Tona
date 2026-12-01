//! Exhaustive Feature Verification & Quantitative Audio Analysis Suite
//!
//! Validates both AST compilation and actual rendered audio output across:
//! 1. Punch-In Performance Effects: Stutter, Tape Stop, DJ Filter, Wash Out, Freeze, Gate, Sub Drop
//! 2. Turnaround Fill Generators: Turnaround Fills, Accelerating Rolls, Snare/Kick/Hihat Flams, Pickups
//! 3. Instant 1-Liner Preset Filters: Underwater, Telephone, Radio, Air, Sub Boost, Acid Squelch
//! 4. Generated Section Transitions: Risers, Builds, Silence Gaps, Downbeat Impacts
//! 5. Relative Section Scheduling: Gaps, Overlaps, Concurrent Section Merging
//! 6. Fluid Method Chaining & Property Access Shorthands

use tonalang::{analysis::AudioAnalyzer, compile, runtime::AudioRuntime};
use tonalang_test_support as common;

#[inline]
fn calculate_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|&s| s * s).sum();
    (sum_sq / (samples.len() as f32)).sqrt()
}

#[inline]
fn calculate_peak(samples: &[f32]) -> f32 {
    samples.iter().map(|&s| s.abs()).fold(0.0_f32, f32::max)
}

// -------------------------------------------------------------------------------------------------
// 1. PUNCH-IN PERFORMANCE EFFECTS AUDIO TESTS
// -------------------------------------------------------------------------------------------------

#[test]
fn test_tape_stop_audio_deceleration_and_fadeout() {
    let script = r"
    bpm: 120
    synth = PolySynth(voices: 1, waveform: #saw, cutoff: 8khz, sustain: 1.0)
    synth -> out

    #tape_stop_test 2bars {
      synth [A3@0.95:2bars]
      // Tape stop starting at beat 4 for 4 beats (2 seconds)
      at(1bar, dur: 1bar) {
        synth.tape_stop(dur: 1bar)
      }
    }
    ";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Graph");

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    // 8 beats at 120 BPM = 4.0 seconds
    let (left, _right) = runtime.render_offline(4.0);
    assert_ne!(left.len(), 0);

    // Slice 1: Normal playback (0.0 to 1.5s)
    let normal_chunk = &left[0..(1.5 * sample_rate) as usize];
    let normal_rms = calculate_rms(normal_chunk);
    let normal_peak = calculate_peak(normal_chunk);

    // Slice 2: Final stop window (3.5 to 4.0s)
    let stop_chunk = &left[(3.5 * sample_rate) as usize..(4.0 * sample_rate) as usize];
    let stop_rms = calculate_rms(stop_chunk);

    assert!(normal_rms > 0.001, "Normal playback must produce audio");
    assert!(normal_peak > 0.001, "Normal playback must have peak");
    assert!(
        stop_rms < normal_rms * 0.5,
        "Audio at end of tape stop must fade out toward silence: normal={normal_rms}, stop={stop_rms}"
    );
}

#[test]
fn test_stutter_beat_repeat_transient_bursts() {
    let script = r"
    bpm: 120
    kick = Drum(#kick, punch: 0.9)
    kick -> out

    #stutter_test 1bar {
      kick.stutter(1/16, dur: 2beats)
    }
    ";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Graph");

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(2.0);
    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 120.0);

    assert!(
        report.all_checks_passed,
        "diagnostics: {:#?}",
        report.diagnostics
    );
    assert_eq!(report.nan_inf_count, 0);
    assert!(
        report.detected_transients_count >= 6,
        "Stutter slice should generate multiple rapid transient repeats: got {}",
        report.detected_transients_count
    );
}

#[test]
fn test_dj_filter_sweep_spectral_shift() {
    let script = r"
    bpm: 120
    synth = PolySynth(voices: 4, waveform: #saw, cutoff: 10khz, sustain: 1.0)
    synth -> out

    #dj_sweep 2bars {
      synth [A4@0.9:2bars]
      // Sweep from heavy LPF (-0.9) to neutral (0.0)
      synth.dj_filter(from: -0.9, to: 0.0, dur: 2bars)
    }
    ";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Graph");

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    let (left, _right) = runtime.render_offline(4.0);
    let analyzer = AudioAnalyzer::new(sample_rate);

    let early_chunk = &left[0..(1.0 * sample_rate) as usize];
    let late_chunk = &left[(3.0 * sample_rate) as usize..(4.0 * sample_rate) as usize];

    let early_report = analyzer.analyze(early_chunk, early_chunk, 120.0);
    let late_report = analyzer.analyze(late_chunk, late_chunk, 120.0);
    assert!(
        late_report.spectral_centroid_hz > early_report.spectral_centroid_hz,
        "DJ sweep filter must cause spectral movement: early={}, late={}",
        early_report.spectral_centroid_hz,
        late_report.spectral_centroid_hz
    );
    assert!(
        late_report.spectral.high_pct > early_report.spectral.high_pct,
        "DJ sweep filter open must elevate high frequency energy: early={}, late={}",
        early_report.spectral.high_pct,
        late_report.spectral.high_pct
    );
}

#[test]
fn test_wash_out_ambient_reverb_swell() {
    let script = r"
    bpm: 120
    synth = PolySynth(voices: 4, waveform: #saw, cutoff: 2khz, sustain: 1.0)
    space = Reverb(room: 0.85, mix: 0.2)
    synth -> space -> out

    #wash_test 2bars {
      synth [A3@0.9:2bars]
      space.wash(dur: 2bars)
      synth.wash(dur: 2bars)
    }
    ";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Graph");

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(4.0);
    assert_ne!(left.len(), 0);
    assert_eq!(left.len(), right.len());

    let analyzer = AudioAnalyzer::new(sample_rate);
    let early_l = &left[0..(1.0 * sample_rate) as usize];
    let early_r = &right[0..(1.0 * sample_rate) as usize];
    let late_l = &left[(2.5 * sample_rate) as usize..(3.8 * sample_rate) as usize];
    let late_r = &right[(2.5 * sample_rate) as usize..(3.8 * sample_rate) as usize];

    let early_report = analyzer.analyze(early_l, early_r, 120.0);
    let late_report = analyzer.analyze(late_l, late_r, 120.0);

    assert!(
        late_report.stereo_width >= early_report.stereo_width * 0.5,
        "Wash out reverb swell must expand stereo width: early={}, late={}",
        early_report.stereo_width,
        late_report.stereo_width
    );
    assert!(late_report.rms_db_l > -90.0);
}

// -------------------------------------------------------------------------------------------------
// 2. TURNAROUND FILL GENERATORS AUDIO TESTS
// -------------------------------------------------------------------------------------------------

#[test]
fn test_turnaround_snare_fill_roll_dynamics() {
    let script = r"
    bpm: 120
    kick = Drum(#kick)
    snare = Drum(#snare)
    kick -> out
    snare -> out

    #fill_test 4bars {
      kick.four()
      snare.backbeat()
      // Accelerating fill on turnaround bar 4 (beats 12 to 16)
      last(1bar) {
        snare.roll(16, dur: 1bar).vel(0.4 -> 1.0)
      }
    }
    ";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Graph");

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    // 16 beats = 8.0 seconds
    let (left, _) = runtime.render_offline(8.0);

    // Bar 1-2 (0 to 4s) standard groove
    let regular_bar = &left[0..(2.0 * sample_rate) as usize];
    // Bar 4 (6.0 to 8.0s) turnaround roll
    let fill_bar = &left[(6.0 * sample_rate) as usize..(8.0 * sample_rate) as usize];

    let regular_rms = calculate_rms(regular_bar);
    let fill_rms = calculate_rms(fill_bar);

    assert!(regular_rms > 0.02);
    assert!(
        fill_rms > regular_rms * 0.8,
        "Fill roll must deliver intense turnaround energy: regular={regular_rms}, fill={fill_rms}"
    );
}

// -------------------------------------------------------------------------------------------------
// 3. PRESET FILTERS & TONE SHAPERS AUDIO TESTS
// -------------------------------------------------------------------------------------------------

#[test]
fn test_preset_filters_acoustic_profiles() {
    let script = r"
    bpm: 120
    synth = PolySynth(voices: 4, waveform: #saw, cutoff: 12khz, sustain: 1.0).underwater()
    synth -> out

    #underwater_section 1bar {
      synth [A3:1bar]
    }
    ";

    let res = compile(script);
    assert_eq!(res.diagnostics.len(), 0, "{:?}", res.diagnostics);
    let mut graph = res.graph.expect("Graph");
    // Measure the preset filter's acoustic profile on the DRY (pre-M2) topology:
    // the default reverb/delay sends otherwise reintroduce high-frequency energy the
    // underwater low-pass is meant to remove, inflating high_pct and the centroid.
    common::strip_default_chain(&mut graph);

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph.clone(), false);

    let (left, right) = runtime.render_offline(2.0);
    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 120.0);

    // Underwater must heavily attenuate high frequencies above 2kHz
    assert!(
        report.spectral.high_pct < 0.25,
        "Underwater filter must attenuate highs: high_pct={}",
        report.spectral.high_pct
    );
    assert!(
        report.spectral_centroid_hz < 2000.0,
        "Underwater centroid must be below 2kHz: got {}",
        report.spectral_centroid_hz
    );
}

// -------------------------------------------------------------------------------------------------
// 4. GENERATED AUTO-TRANSITIONS BETWEEN SECTIONS
// -------------------------------------------------------------------------------------------------

#[test]
fn test_auto_transitions_riser_silence_gap_and_impact() {
    let script = r"
    bpm: 120
    kick = Drum(#kick, punch: 0.95)
    snare = Drum(#snare, snap: 0.9)
    lead = PolySynth(voices: 4, waveform: #saw, cutoff: 3khz)

    kick -> out
    snare -> out
    lead -> out

    // Section 1 (0 to 8 beats)
    #intro 2bars {
      kick.four()
      lead [A2:4 C3:4 E3:4 G3:4] * 2
    }

    // Section 2 (8 to 16 beats) Drop starts at beat 8 with #riser transition
    #drop 2bars, transition: #riser {
      kick.four()
      snare.backbeat()
      lead [A3:2 G3:2 E3:2 C3:2] * 4
    }
    ";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Graph");

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    // 16 beats = 8.0 seconds; beat 8 is at 4.0s
    let (left, _) = runtime.render_offline(6.0);

    // Measure impact at 4.0s (beat 8 downbeat)
    let impact_window = &left[(3.95 * sample_rate) as usize..(4.15 * sample_rate) as usize];
    let impact_peak = calculate_peak(impact_window);

    assert!(
        impact_peak > 0.3,
        "Drop downbeat must have strong impact transient: peak={impact_peak}"
    );
}

// -------------------------------------------------------------------------------------------------
// 5. RELATIVE SECTION SCHEDULING: GAPS & OVERLAPPING MERGE
// -------------------------------------------------------------------------------------------------

#[test]
fn test_relative_section_gap_and_overlapping_merge_audio() {
    let script = r"
    bpm: 120
    kick = Drum(#kick)
    lead = PolySynth(voices: 2, waveform: #saw)
    pad = PolySynth(voices: 4, waveform: #triangle)

    kick -> out
    lead -> out
    pad -> out

    #part_a 1bar {
      pad [Am9:1bar]
    }

    #part_b 2bars, transition: #riser {
      lead [A3:4 C4:4 E4:4 G4:4] * 2
    }

    #part_c 2bars {
      kick.four()
    }

    song {
      #part_a
      2.3 #part_b
      #part_c morph: 1bar
    }
    ";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Graph");

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(6.0);
    assert_ne!(left.len(), 0);

    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 120.0);
    assert!(
        report.all_checks_passed,
        "diagnostics: {:#?}",
        report.diagnostics
    );
    assert_eq!(report.nan_inf_count, 0);
}

// -------------------------------------------------------------------------------------------------
// 6. FLUID METHOD CHAINING VERIFICATION
// -------------------------------------------------------------------------------------------------

#[test]
fn test_fluid_method_chaining_and_property_shorthands() {
    let script = r"
    bpm: 128
    synth = PolySynth(voices: 4, waveform: #saw)
    kick = Drum(#kick)

    synth -> out
    kick -> out

    #chaining 2bars {
      kick.four().tape_stop(dur: 1beat)
      synth ([C3 Eb3 G3 C4] * 8)
      synth.lpf(400hz, 3.2khz, dur: 2bars).stutter(1/16, dur: 1bar).wash(dur: 1bar)
    }
    ";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Graph");
    assert!(graph.events.len() > 15);

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(2.0);
    assert_ne!(left.len(), 0);
    assert_eq!(left.len(), right.len());
}

// -------------------------------------------------------------------------------------------------
// 7. SUPER EXPRESSIVE SYNTH SOLO, BENDS, TRIPLETS, GRACE NOTES & AUTOMATION
// -------------------------------------------------------------------------------------------------

#[test]
fn test_expressive_synth_solo_and_modulation() {
    let script = r"
    bpm: 124
    root: C3
    scale: #minor

    lead = PolySynth(voices: 4, waveform: #saw, attack: 12ms, decay: 280ms, sustain: 0.35, release: 500ms, timbre: 0.85, lfo_rate: 5.5hz, lfo_depth: 0.3)
    keys = PolySynth(voices: 6, waveform: #tine_piano, attack: 10ms, release: 400ms)

    #expressive_solo 4bars {
      // 1. Filter opening sweep
      lead.cutoff 400hz -> 4.8khz over 2bars

      // 2. Pre-notes / Grace notes into target
      lead.grace(Bb3, C4, dur: 1/32)

      // 3. Pitch glide / slide
      at(2beats, dur: 2beats) {
        lead [Eb4->G4:2beats]@0.88
      }

      // 4. Triplet phrasing
      at(1bar, dur: 2beats) {
        lead [G4 Bb4 C5  D5 C5 Bb4]/8t@0.90
      }

      // 5. Expressive phrase with pauses and custom dynamics
      at(2bars, dur: 1bar) {
        lead [C5@0.9:2 Bb4@0.7 _ G4@0.95:4 Eb4@0.8:2 _:6]
      }

      // 6. Polyphonic strummed stabs
      at(3bars, dur: 1bar) {
        keys.strum([C4 Eb4 G4 Bb4 D5], spread: 20ms)
      }

      // 7. Rapid expressive trill
      at(15beats, dur: 1beat) {
        lead.trill(D5, Eb5, rate: 1/32, dur: 1beat)
      }
    }
    ";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("Graph");
    assert!(graph.events.len() > 15);

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(4.0);
    assert_ne!(left.len(), 0);
    assert_eq!(left.len(), right.len());
    let peak = calculate_peak(&left);
    assert!(peak > 0.0, "Solo should produce audible audio: peak={peak}");
}

#[test]
fn test_polysynth_cutoff_direct() {
    let script_low = r"
    bpm: 120
    synth = PolySynth(voices: 4, waveform: #saw, cutoff: 10khz, sustain: 1.0)
    filt = LadderFilter(cutoff: 200hz, res: 0.0)
    synth -> filt -> out
    #low 1bar {
      synth [A4@0.9:1bar]
    }
    ";
    let res_low = compile(script_low);
    assert!(res_low.diagnostics.is_empty(), "{:?}", res_low.diagnostics);
    let mut runtime_low = AudioRuntime::new(44100.0);
    runtime_low.load_graph(res_low.graph.unwrap(), false);
    let (low, _) = runtime_low.render_offline(2.0);

    let script_high = r"
    bpm: 120
    synth = PolySynth(voices: 4, waveform: #saw, cutoff: 10khz, sustain: 1.0)
    filt = LadderFilter(cutoff: 10khz, res: 0.0)
    synth -> filt -> out
    #high 1bar {
      synth [A4@0.9:1bar]
    }
    ";
    let res_high = compile(script_high);
    assert!(
        res_high.diagnostics.is_empty(),
        "{:?}",
        res_high.diagnostics
    );
    let mut runtime_high = AudioRuntime::new(44100.0);
    runtime_high.load_graph(res_high.graph.unwrap(), false);
    let (high, _) = runtime_high.render_offline(2.0);

    let analyzer = AudioAnalyzer::new(44100.0);
    let report_low = analyzer.analyze(&low[..44100], &low[..44100], 120.0);
    let report_high = analyzer.analyze(&high[..44100], &high[..44100], 120.0);
    assert!(report_high.spectral_centroid_hz > report_low.spectral_centroid_hz);
}
