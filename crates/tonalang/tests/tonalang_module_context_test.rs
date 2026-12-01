//! Realistic in-context `Tona` integration tests for ALL Audio Modules.
//!
//! Tests audio modules working together in authentic production contexts:
//! - Multi-track arrangements with sections, rhythm macros, and automations.
//! - Sidechain ducking between `DrumMachine` and bass generators.
//! - LFO parameter modulations on filters, delays, and distortion.
//! - Complex chained DSP pipelines (Synth → Filter → Modulation → Delay → Space).
//! - Polyphonic chord progressions, arpeggios, and euclidean polyrhythms.

use tonalang::{compile, runtime::AudioRuntime};

const SAMPLE_RATE: f32 = 44100.0;

fn render_and_measure(script: &str, duration_secs: f32) -> (f32, f32, f32) {
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Compilation failed for script:\n{}\nDiagnostics: {:?}",
        script,
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");
    let mut rt = AudioRuntime::new(SAMPLE_RATE);
    // Register mock PCM sample for any sampler tests
    let pcm_sine: Vec<f32> = (0..44100)
        .map(|i| (2.0 * std::f64::consts::PI * 440.0 * (i as f64) / 44100.0).sin() as f32)
        .collect();
    rt.register_sample("vocal_chop", pcm_sine, 44100.0, 1);
    rt.load_graph(graph, false);
    let (left, right) = rt.render_offline(duration_secs);

    assert!(
        !left.is_empty() && !right.is_empty(),
        "Render returned empty buffers"
    );

    let mut peak: f32 = 0.0;
    let mut sum_sq: f64 = 0.0;
    let mut dc_sum: f64 = 0.0;

    for (l, r) in left.iter().zip(right.iter()) {
        assert!(!l.is_nan() && !l.is_infinite(), "Left channel NaN/Inf");
        assert!(!r.is_nan() && !r.is_infinite(), "Right channel NaN/Inf");
        let max_lr = l.abs().max(r.abs());
        if max_lr > peak {
            peak = max_lr;
        }
        sum_sq += (*l as f64) * (*l as f64) + (*r as f64) * (*r as f64);
        dc_sum += (*l + *r) as f64;
    }

    let n = (left.len() * 2) as f64;
    let rms = if sum_sq > 1e-20 {
        10.0 * (sum_sq / n).log10() as f32
    } else {
        -120.0
    };
    let dc = (dc_sum / n).abs() as f32;

    (peak, rms, dc)
}

// ═══════════════════════════════════════════════════════════════════════════
// 1. Chained DSP FX Pipeline (Synth → Filter → Drive → Modulation → Space)
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_complex_dsp_fx_pipeline_in_context() {
    let code = r"
        bpm: 128
        root: D2
        scale: #minor

        lead = PolySynth(waveform: #saw, voices: 4)
            .lpf(3.2khz, res: 0.45, type: #ladder)
            .overdrive(drive: 2.5)
            .chorus(rate: 1.2hz, depth: 0.4, mix: 0.3)
            .ping_pong(time: 375ms, feedback: 0.35, mix: 0.25)
            .reverb(decay: 0.6, mix: 0.2)

        #chorus 4bars {
            lead [D3 F3 A3 D4  C4 A3 F3 G3]
        }
    ";

    let (peak, rms, dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.05,
        "Pipeline output should be audible: peak = {peak:.3}"
    );
    assert!(rms > -40.0, "Pipeline RMS healthy: rms = {rms:.1} dBFS");
    assert!(dc < 0.05, "DC offset cleanly blocked: dc = {dc:.4}");
    assert!(
        peak <= 1.2,
        "Master bus limiter prevents clipping: peak = {peak:.3}"
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// 2. Drum Kit + Bass with Sidechain Compression Ducking
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_drum_kit_and_sidechain_ducking_in_context() {
    let code = r"
        bpm: 130
        root: F1
        scale: #minor

        kick  = Drum(#kick, punch: 0.98, decay: 350ms)
        snare = Drum(#snare, snap: 0.85, decay: 200ms)
        hat_c = Drum(#hat_closed, brightness: 9.5khz, decay: 45ms)
        bass  = Saw(cutoff: 400hz, res: 0.6)
        sub   = Sine()

        kick.duck(bass, sub, amount: 0.8, release: 90ms)

        #drop 4bars {
            kick.four()
            snare.backbeat()
            hat_c [x x x x  x x x x  x x x x  x x x x].vel(0.5)

            bass [F1 F1 F1 Ab1  F1 F1 Bb1 F1]
            sub  [F1 _ F1 _  F1 _ F1 _]
        }
    ";

    let (peak, rms, _) = render_and_measure(code, 2.0);
    assert!(peak > 0.1, "Drum + bass mix audible: peak = {peak:.3}");
    assert!(rms > -30.0, "Mix energetic: rms = {rms:.1} dBFS");
    assert!(peak <= 1.2, "Transparent master limiting: peak = {peak:.3}");
}

// ═══════════════════════════════════════════════════════════════════════════
// 3. Polyphonic Keyboard Progression (Rhodes + Organ + Stereo Imaging)
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_polyphonic_keys_and_stereo_imager_in_context() {
    let code = r"
        bpm: 120
        root: C2
        scale: #major
        harmony [Cmaj7:1bar  Am7:1bar  Dm7:1bar  G7:1bar]

        epiano = PolySynth(waveform: #tine_piano, voices: 8)
            .tremolo(rate: 3.5hz, depth: 0.4)
            .width(1.4)
            .reverb(decay: 0.5, mix: 0.25)

        organ_pad = PolySynth(waveform: #organ, voices: 8)
            .eq(low: -2db, mid: 1db, high: 3db)
            .tape(drive: 0.2, flutter: 0.15)
            .gain(-4db)

        #verse 4bars {
            epiano    harmony
            organ_pad harmony
        }
    ";

    let (peak, rms, dc) = render_and_measure(code, 2.0);
    assert!(peak > 0.05, "Keys progression audible: peak = {peak:.3}");
    assert!(rms > -35.0, "Warm chords presence: rms = {rms:.1} dBFS");
    assert!(dc < 0.05, "DC offset clean: dc = {dc:.4}");
}

// ═══════════════════════════════════════════════════════════════════════════
// 4. Acid 303 + ZDF Filter Automation + Tape Drive
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_acid_synth_filter_sweep_and_tape_in_context() {
    let code = r"
        bpm: 138
        root: C2
        scale: #minor

        acid = Saw(voices: 1, cutoff: 800hz, res: 0.85)
            .distortion(#tube, drive: 0.45, mix: 0.4)
            .delay(time: 250ms, feedback: 0.3, mix: 0.2)

        #acid_jam 4bars {
            acid.cutoff 400hz -> 4.5khz over 4bars #exp
            acid [C2 C3 Eb2 C2  F2 C2 G2 Bb2]
        }
    ";

    let (peak, rms, _) = render_and_measure(code, 2.0);
    assert!(peak > 0.05, "Acid synth audible: peak = {peak:.3}");
    assert!(rms > -35.0, "Acid line punchy: rms = {rms:.1} dBFS");
}

// ═══════════════════════════════════════════════════════════════════════════
// 5. Polyrhythms, Arpeggios & Euclidean Grooves
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_arp_and_euclidean_in_context() {
    let code = r"
        bpm: 124
        root: A1
        scale: #minor

        arp_synth = PolySynth(waveform: #pluck, decay: 180ms)
            .lpf(3.5khz, res: 0.5, type: #ladder)
            .ping_pong(time: 250ms, feedback: 0.4, mix: 0.3)

        euclid_lead = PolySynth(waveform: #supersaw, voices: 6, detune: 0.35)
            .lpf(4khz, res: 0.4, type: #svf)
            .reverb(decay: 0.4, mix: 0.2)

        #polyrhythm 4bars {
            arp_synth.arp(Am7, 1/16, mode: #updown, octaves: 2)
            euclid_lead [A4(5, 8)]
        }
    ";

    let (peak, rms, _) = render_and_measure(code, 2.0);
    assert!(peak > 0.05, "Arp + Euclid audible: peak = {peak:.3}");
    assert!(
        rms > -35.0,
        "Polyrhythmic groove present: rms = {rms:.1} dBFS"
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// 6. Multiband Dynamics, Dynamic EQ, MonoMaker & Metering
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn test_mastering_chain_in_context() {
    let code = r"
        bpm: 128
        root: C1

        drum  = Drum(#kick, punch: 0.95, decay: 400ms)
        lead  = PolySynth(waveform: #saw, voices: 8)
        master_chain = Bus(lead, drum)
            .multiband()
            .dynamic_eq(freq: 2.5khz, gain: -3db)
            .mono_maker(120hz)
            .limit(-0.5db)

        #mastered_drop 2bars {
            drum.four()
            lead [C2 G2 C3 E3  G3 C4 G3 E3]
        }
    ";

    let (peak, rms, dc) = render_and_measure(code, 2.0);
    assert!(peak > 0.1, "Mastered bus audible: peak = {peak:.3}");
    assert!(
        rms > -30.0,
        "Mastered loudness healthy: rms = {rms:.1} dBFS"
    );
    assert!(dc < 0.05, "MonoMaker & DC filter active: dc = {dc:.4}");
    assert!(peak <= 1.05, "Ceiling clamped accurately: peak = {peak:.3}");
}
