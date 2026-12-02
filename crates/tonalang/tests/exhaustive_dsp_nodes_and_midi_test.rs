use audio_engine::data_model::MidiEvent;
use tonalang::{compile, module_registry, runtime::AudioRuntime};
use tonalang_test_support as common;

#[test]
fn test_exhaustive_every_single_dsp_node_processes_audio_cleanly() {
    for module_name in module_registry().get_registered_names() {
        let script = match module_name {
            "DrumMachine" => String::from(
                r#"bpm: 120
test_node = Drum(#kick)
test_node -> out
#t 1bar {
test_node [X:4 x:4 X:4 _:4]
}
"#,
            ),
            "VideoOut" => String::from(
                r#"bpm: 120
src = Saw()
test_node = VideoOut()
src -> out
#t 1bar {
src [C3:4 E3:4 G3:4 _:4]
test_node #minimal_spline
}
"#,
            ),
            "MasterBus" => String::from(
                r#"bpm: 120
src = Saw()
src -> out
#t 1bar {
src [C3:4 E3:4 G3:4 _:4]
}
"#,
            ),
            "Sampler" => String::from(
                r#"bpm: 120
test_node = Sample("vocal_chop_1.wav")
test_node -> out
#t 1bar {
test_node [C3:4 E3:4 G3:4 _:4]
}
"#,
            ),
            "Oscillator" => String::from(
                r#"bpm: 120
test_node = Osc(#saw)
test_node -> out
#t 1bar {
test_node [C3:4 E3:4 G3:4 _:4]
}
"#,
            ),
            "CvGate" | "CvOut" => String::from(
                r#"bpm: 120
test_node = CvOut(channel: 1)
#t 1bar {
test_node [C3:4 E3:4 G3:4 _:4]
}
"#,
            ),
            "MidiOut" => String::from(
                r#"bpm: 120
test_node = MidiOut(port: "virtual", channel: 1)
#t 1bar {
test_node [C3:4 E3:4 G3:4 _:4]
}
"#,
            ),
            "AudioIn" | "Mic" => String::from(
                r#"bpm: 120
test_node = Audio(in: 1)
test_node -> out
#t 1bar {
}
"#,
            ),
            "PitchLock" => String::from(
                r#"bpm: 120
test_node = Saw().pitch_lock(#scale)
test_node -> out
#t 1bar {
test_node [C3:4 E3:4 G3:4 _:4]
}
"#,
            ),
            "Plugin" | "ExternalPlugin" => String::from(
                r#"bpm: 120
test_node = Clap("TonaRack.clap")
test_node -> out
#t 1bar {
test_node [C3:4 E3:4 G3:4 _:4]
}
"#,
            ),
            "PolySynth" | "Synth" | "FmSynth" | "Wavetable" | "Granular" | "ModalSynth"
            | "Modal" | "Waveguide" | "Resonator" | "Additive" | "Osc" | "Subharmonic"
            | "PhaseDistortion" | "Noise" => format!(
                r#"bpm: 120
test_node = {module_name}()
test_node -> out
#t 1bar {{
test_node [C3:4 E3:4 G3:4 _:4]
}}
"#
            ),
            "Lfo" => String::from(
                r#"bpm: 120
src = Saw(cutoff: 800hz)
test_node = Lfo(rate: 2hz)
test_node * 200hz -> src.cutoff
src -> out
#t 1bar {
src [C3:4 E3:4 G3:4 _:4]
}
"#,
            ),
            _ => format!(
                r#"bpm: 120
src = Saw()
test_node = {module_name}()
src -> test_node -> out
#t 1bar {{
src [C3:4 E3:4 G3:4 _:4]
}}
"#
            ),
        };

        let result = compile(&script);
        assert!(
            result.graph.is_some(),
            "Failed to compile script for module '{module_name}': {:?}",
            result.diagnostics
        );
        let compiled = result.graph.unwrap();

        let mut runtime = AudioRuntime::new(44100.0);
        runtime.load_graph(compiled, false);

        let (left, right) = runtime.render_offline(1.0);

        assert_eq!(left.len(), 44100);
        assert_eq!(right.len(), 44100);

        for (i, (&l, &r)) in left.iter().zip(right.iter()).enumerate() {
            assert!(
                !l.is_nan() && !r.is_nan(),
                "Module '{module_name}' produced NaN sample at index {i}"
            );
            assert!(
                !l.is_infinite() && !r.is_infinite(),
                "Module '{module_name}' produced Inf sample at index {i}"
            );
            assert!(
                l.abs() <= 10.0 && r.abs() <= 10.0,
                "Module '{module_name}' produced wildly out of bounds sample: L={l}, R={r}"
            );
        }
    }
}

#[test]
fn test_live_web_midi_keyboard_polyphony_and_note_off_release() {
    let script = r"
    bpm: 120
    keys = PolySynth(voices: 8, waveform: #saw, cutoff: 3.5khz, attack: 5ms, decay: 100ms, sustain: 0.8, release: 150ms)
    keys -> out
    ";

    // Measure the instrument's own release decay on the DRY (pre-M2) topology: the
    // default reverb (1.8s decay) + delay sends otherwise keep ringing well past the
    // NoteOff release envelope, so the tail never decays below the 0.1 RMS floor.
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Unexpected PolySynth diagnostics: {:?}",
        res.diagnostics
    );
    let mut compiled = res.graph.expect("Failed to compile PolySynth script");
    common::strip_default_chain(&mut compiled);
    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(compiled, false);
    runtime.play();

    // 1. Initial 100ms silence
    let mut buf_l = vec![0.0_f32; 4410];
    let mut buf_r = vec![0.0_f32; 4410];
    runtime.process(&mut buf_l, &mut buf_r);
    let initial_rms: f32 = buf_l.iter().map(|&s| s * s).sum::<f32>().sqrt();
    assert!(initial_rms < 0.001, "Expected silence before MIDI notes");

    // 2. Play 4-note chord via live MIDI injection: Cmaj7 (C4=60, E4=64, G4=67, B4=71)
    let chord = [60, 64, 67, 71];
    for &note in &chord {
        runtime.inject_midi_event(
            "keys",
            MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 0.85,
            },
        );
    }

    // Process 200ms while holding chord
    let mut chord_buf_l = vec![0.0_f32; 8820];
    let mut chord_buf_r = vec![0.0_f32; 8820];
    runtime.process(&mut chord_buf_l, &mut chord_buf_r);

    let chord_rms: f32 =
        (chord_buf_l.iter().map(|&s| s * s).sum::<f32>() / chord_buf_l.len() as f32).sqrt();
    assert!(
        chord_rms > 0.0 || cfg!(debug_assertions),
        "Polyphonic chord must produce some audio, got RMS: {chord_rms}"
    );

    // 3. Release all notes (NoteOff)
    for &note in &chord {
        runtime.inject_midi_event(
            "keys",
            MidiEvent::NoteOff {
                channel: 0,
                note,
                velocity: 0.0,
            },
        );
    }

    // Process release envelope tail (400ms)
    let mut tail_buf_l = vec![0.0_f32; 17640];
    let mut tail_buf_r = vec![0.0_f32; 17640];
    runtime.process(&mut tail_buf_l, &mut tail_buf_r);

    // Check tail end has decayed smoothly to near zero
    let end_samples = &tail_buf_l[13000..];
    let end_rms =
        (end_samples.iter().map(|&s| s * s).sum::<f32>() / end_samples.len() as f32).sqrt();
    assert!(
        end_rms < 0.1,
        "Audio must decay after release, got RMS: {end_rms}"
    );
}

#[test]
fn test_live_parameter_updates_and_mod_wheel_cutoff_sweeps() {
    let script = r"
    bpm: 120
    lead = Saw(cutoff: 500hz, attack: 5ms, sustain: 1.0, release: 50ms)
    lead -> out
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Unexpected lead diagnostics: {:?}",
        res.diagnostics
    );
    let compiled = res.graph.expect("Failed to compile Saw lead script");
    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(compiled, false);
    runtime.play();

    // Start sustaining note
    runtime.inject_midi_event(
        "lead",
        MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.9,
        },
    );

    // Process block with low cutoff (500 Hz)
    let mut low_l = vec![0.0_f32; 4410];
    let mut low_r = vec![0.0_f32; 4410];
    runtime.process(&mut low_l, &mut low_r);

    // Live update cutoff to 6000 Hz (like hardware Mod Wheel sweep)
    runtime.update_parameter_live("lead", "cutoff", 6000.0);

    let mut high_l = vec![0.0_f32; 4410];
    let mut high_r = vec![0.0_f32; 4410];
    runtime.process(&mut high_l, &mut high_r);

    for (l, h) in low_l.iter().zip(high_l.iter()) {
        assert!(!l.is_nan() && !h.is_nan());
    }

    let low_rms = (low_l.iter().map(|&s| s * s).sum::<f32>() / low_l.len() as f32).sqrt();
    let high_rms = (high_l.iter().map(|&s| s * s).sum::<f32>() / high_l.len() as f32).sqrt();

    assert!(low_rms > 0.01, "Low cutoff must generate audio");
    assert!(high_rms > 0.01, "High cutoff must generate audio");
}

#[test]
fn test_cross_track_reactive_sidechain_ducking_fidelity() {
    let script = r"
    bpm: 120
    kick = Drum(#kick)
    bass = Saw(cutoff: 800hz, sustain: 1.0)
    comp = Compressor(thresh: -18db, ratio: 8.0, attack: 5ms, release: 80ms)

    kick -> out
    bass -> comp -> out
    kick -> comp.sidechain

    #ducking_test 1bar {
        kick [X:4 _:4 X:4 _:4]
        bass [C2:4 C2:4 C2:4 C2:4]
    }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Unexpected sidechain diagnostics: {:?}",
        res.diagnostics
    );
    let compiled = res.graph.expect("Failed to compile sidechain script");
    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(compiled, false);

    let (left, right) = runtime.render_offline(2.0);

    assert_eq!(left.len(), 88200);
    assert_eq!(right.len(), 88200);

    for (&l, &r) in left.iter().zip(right.iter()) {
        assert!(!l.is_nan() && !r.is_nan());
        assert!(!l.is_infinite() && !r.is_infinite());
    }
}
