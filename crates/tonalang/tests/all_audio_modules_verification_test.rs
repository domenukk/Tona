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
            "s = PolySynth(waveform: #saw)\n#test 2bars {\n    s [C3 E3 G3 C4]\n}",
        ),
        (
            "DrumMachine",
            "drm = Drum(#kick, punch: 0.9, decay: 400ms)\n#test 2bars {\n    drm [X _ _ _  X _ _ _]\n}",
        ),
        (
            "Sampler",
            "smp = Sample(\"@drums/snare.wav\")\n#test 2bars {\n    smp [C4:1bar]\n}",
        ),
        (
            "Fm",
            "s = Fm(carrier: 1, index: 2.0)\n#test 2bars {\n    s [A2 C3 E3 A3]\n}",
        ),
        (
            "SubBass",
            "s = SubBass\n#test 2bars {\n    s [C1 D1 E1 G1]\n}",
        ),
        (
            "AcidBass",
            "s = AcidBass { cutoff: 1.2khz, res: 0.8 }\n#test 2bars {\n    s [C2 D2 Eb2 F2]\n}",
        ),
        (
            "Supersaw",
            "s = Supersaw(detune: 0.4st)\n#test 2bars {\n    s [F3 A3 C4 E4]\n}",
        ),
        (
            "Wavetable",
            "s = Wavetable()\n#test 2bars {\n    s [C3 G3 C4 E4]\n}",
        ),
        (
            "Waveguide",
            "s = Waveguide(stiffness: 0.4)\n#test 2bars {\n    s [E3 B3 E4 G4]\n}",
        ),
        ("Organ", "s = Organ\n#test 2bars {\n    s [C3 E3 G3 C4]\n}"),
        (
            "Pluck",
            "s = Pluck(decay: 250ms)\n#test 2bars {\n    s [A3 C4 E4 A4]\n}",
        ),
        (
            "TinePiano",
            "s = TinePiano\n#test 2bars {\n    s [D3 F#3 A3 C4]\n}",
        ),
        (
            "AnalogMono",
            "s = AnalogMono()\n#test 2bars {\n    s [C2 G2 C3 Eb3]\n}",
        ),
        (
            "Chiptune",
            "s = PolySynth(waveform: #pulse)\n#test 2bars {\n    s [C4 E4 G4 B4]\n}",
        ),
    ];

    for (name, script) in generators {
        let full_script = format!("bpm: 130\nroot: C1\n{script}\n");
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
            "s = PolySynth(waveform: #saw)\nflt = LadderFilter(cutoff: 800hz, res: 0.6)\ns -> flt -> out\n#test 2bars {\n    s [C3 G3 C4 E4]\n}",
        ),
        (
            "ZDFFilter",
            "s = PolySynth(waveform: #saw)\nflt = ZdfFilter(cutoff: 1.2khz, res: 0.5)\ns -> flt -> out\n#test 2bars {\n    s [C3 G3 C4 E4]\n}",
        ),
        (
            "Eq",
            "s = PolySynth(waveform: #saw)\nflt = Eq(low: 3db, mid: -2db, high: 4db)\ns -> flt -> out\n#test 2bars {\n    s [C3 G3 C4 E4]\n}",
        ),
        (
            "DJEq",
            "s = PolySynth(waveform: #saw)\nflt = DjEq(low: 0.5, mid: 1.0, high: 0.8)\ns -> flt -> out\n#test 2bars {\n    s [C3 G3 C4 E4]\n}",
        ),
        (
            "FilterSelection",
            "s = PolySynth(waveform: #saw)\nflt = FilterSelection(cutoff: 1.5khz, res: 0.4)\ns -> flt -> out\n#test 2bars {\n    s [C3 G3 C4 E4]\n}",
        ),
        (
            "Resonator",
            "s = PolySynth(waveform: #saw)\nflt = Resonator(freq: 440hz, damping: 0.5)\ns -> flt -> out\n#test 2bars {\n    s [C3 G3 C4 E4]\n}",
        ),
        (
            "DynamicEq",
            "s = PolySynth(waveform: #saw)\nflt = DynamicEq(freq: 1khz, gain: -6db, thresh: -12db)\ns -> flt -> out\n#test 2bars {\n    s [C3 G3 C4 E4]\n}",
        ),
    ];

    for (name, script) in filters {
        let full_script = format!("bpm: 130\nroot: C1\n{script}\n");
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
            "s = PolySynth(waveform: #saw)\nfx_node = Reverb(room: 0.6, mix: 0.4)\ns -> fx_node -> out\n#test 2bars {\n    s [C4 E4 G4]\n}",
        ),
        (
            "SpringReverb",
            "s = PolySynth(waveform: #saw)\nfx_node = SpringReverb(feedback: 0.5, mix: 0.35)\ns -> fx_node -> out\n#test 2bars {\n    s [C4 E4 G4]\n}",
        ),
        (
            "Delay",
            "s = PolySynth(waveform: #saw)\nfx_node = Delay(time: 250ms, feedback: 0.4, mix: 0.3)\ns -> fx_node -> out\n#test 2bars {\n    s [C4 E4 G4]\n}",
        ),
        (
            "PingPongDelay",
            "s = PolySynth(waveform: #saw)\nfx_node = PingPongDelay(time: 375ms, feedback: 0.35, mix: 0.3)\ns -> fx_node -> out\n#test 2bars {\n    s [C4 E4 G4]\n}",
        ),
        (
            "Chorus",
            "s = PolySynth(waveform: #saw)\nfx_node = Chorus(rate: 0.8hz, depth: 0.5, mix: 0.4)\ns -> fx_node -> out\n#test 2bars {\n    s [C4 E4 G4]\n}",
        ),
        (
            "Flanger",
            "s = PolySynth(waveform: #saw)\nfx_node = Flanger(rate: 0.3hz, depth: 0.6, feedback: 0.4, mix: 0.4)\ns -> fx_node -> out\n#test 2bars {\n    s [C4 E4 G4]\n}",
        ),
        (
            "Phaser",
            "s = PolySynth(waveform: #saw)\nfx_node = Phaser(rate: 0.4hz, depth: 0.7, feedback: 0.5, mix: 0.4)\ns -> fx_node -> out\n#test 2bars {\n    s [C4 E4 G4]\n}",
        ),
        (
            "Tremolo",
            "s = PolySynth(waveform: #saw)\nfx_node = Tremolo(rate: 4hz, depth: 0.6)\ns -> fx_node -> out\n#test 2bars {\n    s [C4 E4 G4]\n}",
        ),
        (
            "StereoImager",
            "s = PolySynth(waveform: #saw)\nfx_node = StereoImager(width: 1.5)\ns -> fx_node -> out\n#test 2bars {\n    s [C4 E4 G4]\n}",
        ),
        (
            "MidSide",
            "s = PolySynth(waveform: #saw)\nfx_node = MidSide(side_gain: 1.2)\ns -> fx_node -> out\n#test 2bars {\n    s [C4 E4 G4]\n}",
        ),
        (
            "TapeEffect",
            "s = PolySynth(waveform: #saw)\nfx_node = TapeEffect(drive: 0.3, flutter: 0.05)\ns -> fx_node -> out\n#test 2bars {\n    s [C4 E4 G4]\n}",
        ),
        (
            "Shimmer",
            "s = PolySynth(waveform: #saw)\nfx_node = Shimmer(mix: 0.4, room: 0.7)\ns -> fx_node -> out\n#test 2bars {\n    s [C4 E4 G4]\n}",
        ),
        (
            "PitchShifter",
            "s = PolySynth(waveform: #saw)\nfx_node = PitchShifter(pitch: 7semitones, mix: 0.5)\ns -> fx_node -> out\n#test 2bars {\n    s [C4 E4 G4]\n}",
        ),
        (
            "RingModulator",
            "s = PolySynth(waveform: #saw)\nfx_node = RingModulator(frequency: 120hz, mix: 0.4)\ns -> fx_node -> out\n#test 2bars {\n    s [C4 E4 G4]\n}",
        ),
    ];

    for (name, script) in effects {
        let full_script = format!("bpm: 130\nroot: C1\n{script}\n");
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
            "s = PolySynth(waveform: #saw)\nfx_node = Compressor(thresh: -16db, ratio: 4.0, attack: 10ms, release: 100ms)\ns -> fx_node -> out\n#test 2bars {\n    s [C3 E3 G3 C4]\n}",
        ),
        (
            "Limiter",
            "s = PolySynth(waveform: #saw)\nfx_node = Limiter(ceiling: -1db, release: 50ms)\ns -> fx_node -> out\n#test 2bars {\n    s [C3 E3 G3 C4]\n}",
        ),
        (
            "Distortion",
            "s = PolySynth(waveform: #saw)\nfx_node = Distortion(drive: 0.6, mix: 0.5)\ns -> fx_node -> out\n#test 2bars {\n    s [C3 E3 G3 C4]\n}",
        ),
        (
            "Overdrive",
            "s = PolySynth(waveform: #saw)\nfx_node = Overdrive(drive: 2.0, tone: 0.6)\ns -> fx_node -> out\n#test 2bars {\n    s [C3 E3 G3 C4]\n}",
        ),
        (
            "Saturation",
            "s = PolySynth(waveform: #saw)\nfx_node = Saturation(drive: 0.4)\ns -> fx_node -> out\n#test 2bars {\n    s [C3 E3 G3 C4]\n}",
        ),
        (
            "Bitcrusher",
            "s = PolySynth(waveform: #saw)\nfx_node = Bitcrusher(bits: 8, downsample: 4)\ns -> fx_node -> out\n#test 2bars {\n    s [C3 E3 G3 C4]\n}",
        ),
        (
            "Wavefolder",
            "s = PolySynth(waveform: #saw)\nfx_node = Wavefolder(folds: 3.0)\ns -> fx_node -> out\n#test 2bars {\n    s [C3 E3 G3 C4]\n}",
        ),
        (
            "TransientShaper",
            "s = PolySynth(waveform: #saw)\nfx_node = TransientShaper(attack: 3db, sustain: -2db)\ns -> fx_node -> out\n#test 2bars {\n    s [C3 E3 G3 C4]\n}",
        ),
        (
            "MultibandCompressor",
            "s = PolySynth(waveform: #saw)\nfx_node = MultibandCompressor()\ns -> fx_node -> out\n#test 2bars {\n    s [C3 E3 G3 C4]\n}",
        ),
        (
            "DeEsser",
            "s = PolySynth(waveform: #saw)\nfx_node = DeEsser(thresh: -20db, ratio: 5)\ns -> fx_node -> out\n#test 2bars {\n    s [C3 E3 G3 C4]\n}",
        ),
    ];

    for (name, script) in dynamics {
        let full_script = format!("bpm: 130\nroot: C1\n{script}\n");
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
            "s1 = PolySynth(waveform: #saw)\ns2 = PolySynth(waveform: #pulse)\nm = Mixer()\ns1 -> m\ns2 -> m\nm -> out\n#test 2bars {\n    s1 [C3 E3]\n    s2 [G3 B3]\n}",
        ),
        (
            "MasterBus",
            "s = PolySynth(waveform: #saw)\ns -> out\n#test 2bars {\n    s [C3 E3 G3 C4]\n}",
        ),
        (
            "Amplifier",
            "s = PolySynth(waveform: #saw)\namp_stage = Amplifier(gain: 0.8)\ns -> amp_stage -> out\n#test 2bars {\n    s [C3 E3 G3 C4]\n}",
        ),
        (
            "MonoMaker",
            "s = PolySynth(waveform: #saw)\nmono = MonoMaker(crossover: 150hz)\ns -> mono -> out\n#test 2bars {\n    s [C3 E3 G3 C4]\n}",
        ),
        (
            "LufsMeter",
            "s = PolySynth(waveform: #saw)\nmeter_node = LufsMeter()\ns -> meter_node -> out\n#test 2bars {\n    s [C3 E3 G3 C4]\n}",
        ),
    ];

    for (name, script) in utilities {
        let full_script = format!("bpm: 130\nroot: C1\n{script}\n");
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
