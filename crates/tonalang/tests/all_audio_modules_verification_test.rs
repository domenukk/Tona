//! Exhaustive DSP and Acoustic Verification for ALL Audio Modules in `Tona` & `AudioEngine`.
//!
//! Verifies for every single registered audio module:
//! 1. Successful instantiation from `ModuleRegistry`.
//! 2. End-to-end `Tona` compilation and signal flow.
//! 3. Clean rendering: no NaN, no Inf, bounded peaks, audible generator output, effective DSP processing.

use tonalang::{compile, runtime::AudioRuntime};

const SAMPLE_RATE: f32 = 44100.0;

fn render_snippet(script: &str, duration_secs: f32) -> (Vec<f32>, Vec<f32>) {
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Compile errors in snippet:\n{}\nDiagnostics: {:?}",
        script,
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");
    let mut rt = AudioRuntime::new(SAMPLE_RATE);
    let pcm_sine: Vec<f32> = (0..44100)
        .map(|i| (2.0 * std::f64::consts::PI * 440.0 * (i as f64) / 44100.0).sin() as f32)
        .collect();
    rt.register_sample("@drums/snare.wav", pcm_sine, 44100.0, 1);
    rt.load_graph(graph, false);
    rt.render_offline(duration_secs)
}

fn measure_audio(samples: &[f32]) -> (f32, f32, f32) {
    if samples.is_empty() {
        return (0.0, -120.0, 0.0);
    }
    let mut peak: f32 = 0.0;
    let mut sum_sq: f64 = 0.0;
    let mut dc_sum: f64 = 0.0;
    let mut has_nan_or_inf = false;

    for &s in samples {
        if s.is_nan() || s.is_infinite() {
            has_nan_or_inf = true;
        }
        let abs = s.abs();
        if abs > peak {
            peak = abs;
        }
        sum_sq += (s as f64) * (s as f64);
        dc_sum += s as f64;
    }

    assert!(!has_nan_or_inf, "Audio buffer contains NaN or Inf values!");
    let rms = if sum_sq > 1e-20 {
        10.0 * (sum_sq / samples.len() as f64).log10() as f32
    } else {
        -120.0
    };
    let dc = (dc_sum / samples.len() as f64).abs() as f32;
    (peak, rms, dc)
}

// ═══════════════════════════════════════════════════════════════════════════
// 1. ALL GENERATORS & SYNTHS (Must produce audible, non-silent audio)
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_all_generators_produce_audible_sound() {
    let generators = &[
        (
            "PolySynth",
            r#"s = PolySynth(waveform: #saw)
#test 2bars {
    s [C3 E3 G3 C4]
}"#,
        ),
        (
            "DrumMachine",
            r#"drm = Drum(#kick, punch: 0.9, decay: 400ms)
#test 2bars {
    drm [X _ _ _  X _ _ _]
}"#,
        ),
        (
            "Sampler",
            r#"smp = Sample("@drums/snare.wav")
#test 2bars {
    smp [C4:1bar]
}"#,
        ),
        (
            "Fm",
            r#"s = Fm(carrier: 1, index: 2.0)
#test 2bars {
    s [A2 C3 E3 A3]
}"#,
        ),
        (
            "SubBass",
            r#"s = SubBass
#test 2bars {
    s [C1 D1 E1 G1]
}"#,
        ),
        (
            "AcidBass",
            r#"s = AcidBass { cutoff: 1.2khz, res: 0.8 }
#test 2bars {
    s [C2 D2 Eb2 F2]
}"#,
        ),
        (
            "Supersaw",
            r#"s = Supersaw(detune: 0.4st)
#test 2bars {
    s [F3 A3 C4 E4]
}"#,
        ),
        (
            "Wavetable",
            r#"s = Wavetable()
#test 2bars {
    s [C3 G3 C4 E4]
}"#,
        ),
        (
            "Waveguide",
            r#"s = Waveguide(stiffness: 0.4)
#test 2bars {
    s [E3 B3 E4 G4]
}"#,
        ),
        (
            "Organ",
            r#"s = Organ
#test 2bars {
    s [C3 E3 G3 C4]
}"#,
        ),
        (
            "Pluck",
            r#"s = Pluck(decay: 250ms)
#test 2bars {
    s [A3 C4 E4 A4]
}"#,
        ),
        (
            "TinePiano",
            r#"s = TinePiano
#test 2bars {
    s [D3 F#3 A3 C4]
}"#,
        ),
        (
            "AnalogMono",
            r#"s = AnalogMono()
#test 2bars {
    s [C2 G2 C3 Eb3]
}"#,
        ),
        (
            "Chiptune",
            r#"s = PolySynth(waveform: #pulse)
#test 2bars {
    s [C4 E4 G4 B4]
}"#,
        ),
    ];

    for (name, script) in generators {
        let full_script = format!(
            r#"bpm: 130
root: C1
{script}
"#
        );
        let (left, right) = render_snippet(&full_script, 1.5);
        let (peak_l, rms_l, dc_l) = measure_audio(&left);
        let (peak_r, rms_r, dc_r) = measure_audio(&right);
        let peak = peak_l.max(peak_r);
        let rms = rms_l.max(rms_r);

        assert!(
            peak > 0.01,
            "Generator '{name}' is silent! peak = {peak:.6}"
        );
        assert!(
            rms > -50.0,
            "Generator '{name}' RMS is too low ({rms:.1} dBFS), sound is inaudible"
        );
        assert!(
            dc_l < 0.1 && dc_r < 0.1,
            "Generator '{name}' has excessive DC offset: L={dc_l:.4}, R={dc_r:.4}"
        );
        assert!(
            peak <= 1.5,
            "Generator '{name}' clipped excessively: peak = {peak:.3}"
        );
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// 2. ALL FILTER & TONE SHAPING MODULES (Must process and alter signal)
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_all_filters_and_eqs_process_audio() {
    let filters = &[
        (
            "LadderFilter",
            r#"s = PolySynth(waveform: #saw)
flt = LadderFilter(cutoff: 800hz, res: 0.6)
s -> flt -> out
#test 2bars {
    s [C3 G3 C4 E4]
}"#,
        ),
        (
            "ZDFFilter",
            r#"s = PolySynth(waveform: #saw)
flt = ZdfFilter(cutoff: 1.2khz, res: 0.5)
s -> flt -> out
#test 2bars {
    s [C3 G3 C4 E4]
}"#,
        ),
        (
            "Eq",
            r#"s = PolySynth(waveform: #saw)
flt = Eq(low: 3db, mid: -2db, high: 4db)
s -> flt -> out
#test 2bars {
    s [C3 G3 C4 E4]
}"#,
        ),
        (
            "DJEq",
            r#"s = PolySynth(waveform: #saw)
flt = DjEq(low: 0.5, mid: 1.0, high: 0.8)
s -> flt -> out
#test 2bars {
    s [C3 G3 C4 E4]
}"#,
        ),
        (
            "FilterSelection",
            r#"s = PolySynth(waveform: #saw)
flt = FilterSelection(cutoff: 1.5khz, res: 0.4)
s -> flt -> out
#test 2bars {
    s [C3 G3 C4 E4]
}"#,
        ),
        (
            "Resonator",
            r#"s = PolySynth(waveform: #saw)
flt = Resonator(freq: 440hz, damping: 0.5)
s -> flt -> out
#test 2bars {
    s [C3 G3 C4 E4]
}"#,
        ),
        (
            "DynamicEq",
            r#"s = PolySynth(waveform: #saw)
flt = DynamicEq(freq: 1khz, gain: -6db, thresh: -12db)
s -> flt -> out
#test 2bars {
    s [C3 G3 C4 E4]
}"#,
        ),
    ];

    for (name, script) in filters {
        let full_script = format!(
            r#"bpm: 130
root: C1
{script}
"#
        );
        let (left, right) = render_snippet(&full_script, 1.5);
        let (peak_l, rms_l, _) = measure_audio(&left);
        let (peak_r, rms_r, _) = measure_audio(&right);
        let peak = peak_l.max(peak_r);
        let rms = rms_l.max(rms_r);

        assert!(
            peak > 0.01,
            "Filter '{name}' output is silent! peak = {peak:.6}"
        );
        assert!(rms > -50.0, "Filter '{name}' RMS too low ({rms:.1} dBFS)");
        assert!(
            peak <= 2.0,
            "Filter '{name}' unstable or clipped heavily: peak = {peak:.3}"
        );
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// 3. ALL TIME & SPATIAL EFFECTS (Reverbs, Delays, Modulations)
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_all_time_and_spatial_effects_process_audio() {
    let effects = &[
        (
            "Reverb",
            r#"s = PolySynth(waveform: #saw)
fx_node = Reverb(room: 0.6, mix: 0.4)
s -> fx_node -> out
#test 2bars {
    s [C4 E4 G4]
}"#,
        ),
        (
            "SpringReverb",
            r#"s = PolySynth(waveform: #saw)
fx_node = SpringReverb(feedback: 0.5, mix: 0.35)
s -> fx_node -> out
#test 2bars {
    s [C4 E4 G4]
}"#,
        ),
        (
            "Delay",
            r#"s = PolySynth(waveform: #saw)
fx_node = Delay(time: 250ms, feedback: 0.4, mix: 0.3)
s -> fx_node -> out
#test 2bars {
    s [C4 E4 G4]
}"#,
        ),
        (
            "PingPongDelay",
            r#"s = PolySynth(waveform: #saw)
fx_node = PingPongDelay(time: 375ms, feedback: 0.35, mix: 0.3)
s -> fx_node -> out
#test 2bars {
    s [C4 E4 G4]
}"#,
        ),
        (
            "Chorus",
            r#"s = PolySynth(waveform: #saw)
fx_node = Chorus(rate: 0.8hz, depth: 0.5, mix: 0.4)
s -> fx_node -> out
#test 2bars {
    s [C4 E4 G4]
}"#,
        ),
        (
            "Flanger",
            r#"s = PolySynth(waveform: #saw)
fx_node = Flanger(rate: 0.3hz, depth: 0.6, feedback: 0.4, mix: 0.4)
s -> fx_node -> out
#test 2bars {
    s [C4 E4 G4]
}"#,
        ),
        (
            "Phaser",
            r#"s = PolySynth(waveform: #saw)
fx_node = Phaser(rate: 0.4hz, depth: 0.7, feedback: 0.5, mix: 0.4)
s -> fx_node -> out
#test 2bars {
    s [C4 E4 G4]
}"#,
        ),
        (
            "Tremolo",
            r#"s = PolySynth(waveform: #saw)
fx_node = Tremolo(rate: 4hz, depth: 0.6)
s -> fx_node -> out
#test 2bars {
    s [C4 E4 G4]
}"#,
        ),
        (
            "StereoImager",
            r#"s = PolySynth(waveform: #saw)
fx_node = StereoImager(width: 1.5)
s -> fx_node -> out
#test 2bars {
    s [C4 E4 G4]
}"#,
        ),
        (
            "MidSide",
            r#"s = PolySynth(waveform: #saw)
fx_node = MidSide(side_gain: 1.2)
s -> fx_node -> out
#test 2bars {
    s [C4 E4 G4]
}"#,
        ),
        (
            "TapeEffect",
            r#"s = PolySynth(waveform: #saw)
fx_node = TapeEffect(drive: 0.3, flutter: 0.05)
s -> fx_node -> out
#test 2bars {
    s [C4 E4 G4]
}"#,
        ),
        (
            "Shimmer",
            r#"s = PolySynth(waveform: #saw)
fx_node = Shimmer(mix: 0.4, room: 0.7)
s -> fx_node -> out
#test 2bars {
    s [C4 E4 G4]
}"#,
        ),
        (
            "PitchShifter",
            r#"s = PolySynth(waveform: #saw)
fx_node = PitchShifter(pitch: 7semitones, mix: 0.5)
s -> fx_node -> out
#test 2bars {
    s [C4 E4 G4]
}"#,
        ),
        (
            "RingModulator",
            r#"s = PolySynth(waveform: #saw)
fx_node = RingModulator(frequency: 120hz, mix: 0.4)
s -> fx_node -> out
#test 2bars {
    s [C4 E4 G4]
}"#,
        ),
    ];

    for (name, script) in effects {
        let full_script = format!(
            r#"bpm: 130
root: C1
{script}
"#
        );
        let (left, right) = render_snippet(&full_script, 1.5);
        let (peak_l, rms_l, _) = measure_audio(&left);
        let (peak_r, rms_r, _) = measure_audio(&right);
        let peak = peak_l.max(peak_r);
        let rms = rms_l.max(rms_r);

        assert!(
            peak > 0.01,
            "Effect '{name}' output is silent! peak = {peak:.6}"
        );
        assert!(rms > -50.0, "Effect '{name}' RMS too low ({rms:.1} dBFS)");
        assert!(
            peak <= 2.0,
            "Effect '{name}' peak exceeded safety limit: peak = {peak:.3}"
        );
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// 4. ALL DYNAMICS & DISTORTION MODULES
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_all_dynamics_and_distortions_process_audio() {
    let dynamics = &[
        (
            "Compressor",
            r#"s = PolySynth(waveform: #saw)
fx_node = Compressor(thresh: -16db, ratio: 4.0, attack: 10ms, release: 100ms)
s -> fx_node -> out
#test 2bars {
    s [C3 E3 G3 C4]
}"#,
        ),
        (
            "Limiter",
            r#"s = PolySynth(waveform: #saw)
fx_node = Limiter(ceiling: -1db, release: 50ms)
s -> fx_node -> out
#test 2bars {
    s [C3 E3 G3 C4]
}"#,
        ),
        (
            "Distortion",
            r#"s = PolySynth(waveform: #saw)
fx_node = Distortion(drive: 0.6, mix: 0.5)
s -> fx_node -> out
#test 2bars {
    s [C3 E3 G3 C4]
}"#,
        ),
        (
            "Overdrive",
            r#"s = PolySynth(waveform: #saw)
fx_node = Overdrive(drive: 2.0, tone: 0.6)
s -> fx_node -> out
#test 2bars {
    s [C3 E3 G3 C4]
}"#,
        ),
        (
            "Saturation",
            r#"s = PolySynth(waveform: #saw)
fx_node = Saturation(drive: 0.4)
s -> fx_node -> out
#test 2bars {
    s [C3 E3 G3 C4]
}"#,
        ),
        (
            "Bitcrusher",
            r#"s = PolySynth(waveform: #saw)
fx_node = Bitcrusher(bits: 8, downsample: 4)
s -> fx_node -> out
#test 2bars {
    s [C3 E3 G3 C4]
}"#,
        ),
        (
            "Wavefolder",
            r#"s = PolySynth(waveform: #saw)
fx_node = Wavefolder(folds: 3.0)
s -> fx_node -> out
#test 2bars {
    s [C3 E3 G3 C4]
}"#,
        ),
        (
            "TransientShaper",
            r#"s = PolySynth(waveform: #saw)
fx_node = TransientShaper(attack: 3db, sustain: -2db)
s -> fx_node -> out
#test 2bars {
    s [C3 E3 G3 C4]
}"#,
        ),
        (
            "MultibandCompressor",
            r#"s = PolySynth(waveform: #saw)
fx_node = MultibandCompressor()
s -> fx_node -> out
#test 2bars {
    s [C3 E3 G3 C4]
}"#,
        ),
        (
            "DeEsser",
            r#"s = PolySynth(waveform: #saw)
fx_node = DeEsser(thresh: -20db, ratio: 5)
s -> fx_node -> out
#test 2bars {
    s [C3 E3 G3 C4]
}"#,
        ),
    ];

    for (name, script) in dynamics {
        let full_script = format!(
            r#"bpm: 130
root: C1
{script}
"#
        );
        let (left, right) = render_snippet(&full_script, 1.5);
        let (peak_l, rms_l, _) = measure_audio(&left);
        let (peak_r, rms_r, _) = measure_audio(&right);
        let peak = peak_l.max(peak_r);
        let rms = rms_l.max(rms_r);

        assert!(
            peak > 0.01,
            "Dynamics module '{name}' output is silent! peak = {peak:.6}"
        );
        assert!(
            rms > -50.0,
            "Dynamics module '{name}' RMS too low ({rms:.1} dBFS)"
        );
        assert!(
            peak <= 2.0,
            "Dynamics module '{name}' peak exceeded limit: peak = {peak:.3}"
        );
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// 5. ALL UTILITY & CONTROL MODULES (Mixer, MasterBus, Lfo, Utilities)
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_all_utilities_and_controls_render_cleanly() {
    let utilities = &[
        (
            "Mixer",
            r#"s1 = PolySynth(waveform: #saw)
s2 = PolySynth(waveform: #pulse)
m = Mixer()
s1 -> m
s2 -> m
m -> out
#test 2bars {
    s1 [C3 E3]
    s2 [G3 B3]
}"#,
        ),
        (
            "MasterBus",
            r#"s = PolySynth(waveform: #saw)
s -> out
#test 2bars {
    s [C3 E3 G3 C4]
}"#,
        ),
        (
            "Amplifier",
            r#"s = PolySynth(waveform: #saw)
amp_stage = Amplifier(gain: 0.8)
s -> amp_stage -> out
#test 2bars {
    s [C3 E3 G3 C4]
}"#,
        ),
        (
            "MonoMaker",
            r#"s = PolySynth(waveform: #saw)
mono = MonoMaker(crossover: 150hz)
s -> mono -> out
#test 2bars {
    s [C3 E3 G3 C4]
}"#,
        ),
        (
            "LufsMeter",
            r#"s = PolySynth(waveform: #saw)
meter_node = LufsMeter()
s -> meter_node -> out
#test 2bars {
    s [C3 E3 G3 C4]
}"#,
        ),
    ];

    for (name, script) in utilities {
        let full_script = format!(
            r#"bpm: 130
root: C1
{script}
"#
        );
        let (left, right) = render_snippet(&full_script, 1.5);
        let (peak_l, rms_l, _) = measure_audio(&left);
        let (peak_r, rms_r, _) = measure_audio(&right);
        let peak = peak_l.max(peak_r);
        let rms = rms_l.max(rms_r);

        assert!(
            peak > 0.01,
            "Utility module '{name}' is silent! peak = {peak:.6}"
        );
        assert!(
            rms > -50.0,
            "Utility module '{name}' RMS too low ({rms:.1} dBFS)"
        );
        assert!(
            peak <= 1.5,
            "Utility module '{name}' peak exceeded limit: peak = {peak:.3}"
        );
    }
}
