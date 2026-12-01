//! Integration tests for `M1.2`: Web `AudioWorklet` (`tonband_wasm::WasmAudioWorkletEngine`)
//! vs. native `audio_engine` (`AudioThreadState::process` / `AudioRuntime`) stereo PCM parity
//! within `-60 dBFS` (`1e-3` float tolerance).

use audio_engine::{commands::AudioCommand, data_model::MidiEvent, events::TimedMidiEvent};
use tonalang::{compile, runtime::AudioRuntime, types::constants::SEVERITY_ERROR};
use tonband_wasm::WasmAudioWorkletEngine;

const MINUS_60_DBFS_LINEAR: f32 = 1e-3;

#[test]
fn test_m12_web_worklet_vs_native_audio_engine_bit_compatible_stereo_pcm_parity() {
    let script = r#"
bpm: 128
root: C3
scale: #minor

kick = Drum(#kick, pitch: 52hz, decay: 260ms)
snare = Drum(#snare, pitch: 185hz, decay: 180ms)
lead = PolySynth(waveform: #saw, cutoff: 1600hz, res: 0.35)
    .lpf(cutoff: 2100hz, res: 0.30)
    .reverb(mix: 0.16, room: 0.62)

#main 1bar {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
    snare [_ _ _ _  x _ _ _  _ _ _ _  x _ _ _]
    lead [C3:2@0.88 _ Eb3:2@0.88 _ G3:2@0.88 _ Bb3:2@0.88 _]
}
"#;

    let sample_rate = 48_000.0_f32;
    let worklet_quantum_frames = 128_usize;
    let total_blocks = 64_usize; // 8,192 frames (~170.6 ms)

    // 1. Web AudioWorklet path: WasmAudioWorkletEngine rendering 128-frame worklet blocks
    let mut wasm_engine = WasmAudioWorkletEngine::new(sample_rate);
    let summary_json = wasm_engine
        .load_script(script)
        .expect("WasmAudioWorkletEngine::load_script must compile and load script");
    assert!(
        summary_json.contains("\"ok\":true"),
        "Expected ok:true in summary JSON, got: {summary_json}"
    );

    // 2. Native audio_engine path: AudioRuntime driving AudioThreadState::process
    let compiled = compile(script);
    assert!(
        compiled
            .diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "Unexpected diagnostics: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph must exist");
    let mut native_engine = AudioRuntime::new(sample_rate);
    native_engine.load_graph(graph, false);
    native_engine.play();

    let mut wasm_left = vec![0.0_f32; worklet_quantum_frames];
    let mut wasm_right = vec![0.0_f32; worklet_quantum_frames];
    let mut native_left = vec![0.0_f32; worklet_quantum_frames];
    let mut native_right = vec![0.0_f32; worklet_quantum_frames];

    let mut max_abs_diff = 0.0_f32;
    let mut sum_sq_l = 0.0_f64;
    let mut sum_sq_r = 0.0_f64;
    let total_frames = worklet_quantum_frames * total_blocks;

    for block_idx in 0..total_blocks {
        let written = wasm_engine.render_planar_block(&mut wasm_left, &mut wasm_right);
        assert_eq!(written, worklet_quantum_frames);

        native_left.fill(0.0);
        native_right.fill(0.0);
        native_engine.process(&mut native_left, &mut native_right);

        for i in 0..worklet_quantum_frames {
            let diff_l = (wasm_left[i] - native_left[i]).abs();
            let diff_r = (wasm_right[i] - native_right[i]).abs();
            max_abs_diff = max_abs_diff.max(diff_l).max(diff_r);
            assert!(
                diff_l <= MINUS_60_DBFS_LINEAR && diff_r <= MINUS_60_DBFS_LINEAR,
                "Sample mismatch > -60 dBFS at block {block_idx} frame {i}: wasm=({}, {}) vs native=({}, {})",
                wasm_left[i],
                wasm_right[i],
                native_left[i],
                native_right[i]
            );
            sum_sq_l += f64::from(wasm_left[i]).powi(2);
            sum_sq_r += f64::from(wasm_right[i]).powi(2);
        }
    }

    let rms_l = (sum_sq_l / (total_frames as f64)).sqrt();
    let rms_r = (sum_sq_r / (total_frames as f64)).sqrt();
    assert!(
        rms_l > 0.01 && rms_r > 0.01,
        "Rendered stereo signal must have non-silent RMS > 0.01 (got rms_l={rms_l:.6}, rms_r={rms_r:.6})"
    );
    assert!(
        max_abs_diff < MINUS_60_DBFS_LINEAR,
        "Web WasmAudioWorkletEngine and native audio_engine PCM must match within -60 dBFS (1e-3), got max_abs_diff={max_abs_diff}"
    );
}

#[test]
fn test_m12_direct_audio_thread_state_process_vs_wasm_worklet_engine_parity() {
    let script = r#"
bpm: 120
root: C3
scale: #minor

lead = PolySynth(waveform: #saw, cutoff: 1800hz, res: 0.25)
lead > out
"#;

    let sample_rate = 48_000.0_f32;
    let frames_per_block = 128_usize;

    // 1. WasmAudioWorkletEngine triggering a C4 note directly
    let mut wasm_engine = WasmAudioWorkletEngine::new(sample_rate);
    wasm_engine
        .load_script(script)
        .expect("script must load into WasmAudioWorkletEngine");
    assert!(wasm_engine.play_note("C4", 0.5, "saw", 0.85));

    // 2. Native AudioRuntime + AudioThreadState::process triggering the exact same MIDI NoteOn(60)
    let compiled = compile(script);
    let graph = compiled.graph.expect("compiled graph");
    let mut native_rt = AudioRuntime::new(sample_rate);
    native_rt.load_graph(graph, false);
    native_rt.play();
    let lead_id = *native_rt
        .name_to_node_id
        .get("lead")
        .expect("lead node must exist");
    let sender = native_rt.context.command_sender();
    sender
        .send(AudioCommand::InjectMidi(
            lead_id,
            vec![TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 0.85,
                },
            }],
        ))
        .expect("InjectMidi must succeed");
    let rx = sender.receiver();
    native_rt.context.state.process_incoming_commands(&rx);

    let mut wasm_l = vec![0.0_f32; frames_per_block];
    let mut wasm_r = vec![0.0_f32; frames_per_block];
    let mut native_interleaved = vec![0.0_f32; frames_per_block * 2];

    let mut max_diff = 0.0_f32;
    let mut energy = 0.0_f64;

    for _ in 0..16 {
        wasm_engine.render_planar_block(&mut wasm_l, &mut wasm_r);
        native_interleaved.fill(0.0);
        let cmd_rx = native_rt.context.command_sender().receiver();
        native_rt
            .context
            .state
            .process(&mut native_interleaved, None, &cmd_rx);

        for i in 0..frames_per_block {
            let nl = native_interleaved[i * 2];
            let nr = native_interleaved[i * 2 + 1];
            let dl = (wasm_l[i] - nl).abs();
            let dr = (wasm_r[i] - nr).abs();
            max_diff = max_diff.max(dl).max(dr);
            energy += f64::from(wasm_l[i]).powi(2) + f64::from(wasm_r[i]).powi(2);
        }
    }

    assert!(
        energy > 0.05,
        "Triggered C4 synth note must produce audible energy > 0.05 (got {energy})"
    );
    assert!(
        max_diff < MINUS_60_DBFS_LINEAR,
        "Direct AudioThreadState::process and WasmAudioWorkletEngine must match within -60 dBFS, got max_diff={max_diff}"
    );
}

#[test]
fn test_m12_worklet_schedule_and_c_abi_exports_render_non_silent_audio() {
    let mut engine = WasmAudioWorkletEngine::new(48_000.0);
    let schedule_json = r#"{
        "bpm": 134.0,
        "totalBeats": 16.0,
        "drums": [{"instrumentId": "kick", "voice": "kick", "gain": 1.0, "pan": 0.0, "muted": false, "steps": [{"active": true, "velocity": 0.95, "subdivision": 1}]}],
        "synths": [{"instrumentId": "lead", "waveform": "sawtooth", "stepsPerElem": 1, "gain": 1.0, "pan": 0.0, "muted": false, "steps": [{"isRest": false, "isTie": false, "durationSec": 0.25, "velocity": 0.9, "notes": ["C4"]}]}],
        "samplers": []
    }"#;
    assert!(engine.set_schedule(schedule_json));
    assert!((engine.bpm() - 134.0).abs() < 1e-4);
    assert!(engine.play_drum("kick", 0.95));
    assert!(engine.play_note("C4", 0.25, "sawtooth", 0.90));
    engine.set_synth_params(8.0, 160.0, 0.75, 220.0, 0.20, 0.18);
    assert!(engine.set_node_parameter("master_filter", "cutoff", 1900.0));

    let mut left = vec![0.0_f32; 128];
    let mut right = vec![0.0_f32; 128];
    let mut energy = 0.0_f64;
    for _ in 0..16 {
        engine.render_planar_block(&mut left, &mut right);
        for i in 0..128 {
            energy += f64::from(left[i]).powi(2) + f64::from(right[i]).powi(2);
        }
    }
    assert!(
        energy > 0.01,
        "Schedule + note/drum triggers must produce non-silent stereo energy (got {energy})"
    );
    assert!(
        engine.current_beat() > 0.0,
        "Playhead beat must advance across 128-frame worklet blocks"
    );

    // Also verify paused audition rendering via render_planar_block
    engine.set_playing(false);
    let beat_when_paused = engine.current_beat();
    assert!(engine.play_drum("snare", 0.95));
    assert!(engine.play_note("E4", 0.25, "sine", 0.85));
    let mut audition_energy = 0.0_f64;
    for _ in 0..8 {
        let written = engine.render_planar_block(&mut left, &mut right);
        assert_eq!(written, 128);
        for i in 0..128 {
            audition_energy += f64::from(left[i]).powi(2) + f64::from(right[i]).powi(2);
        }
    }
    assert!(
        audition_energy > 0.001,
        "Auditioning drum/note while paused must produce non-silent stereo energy (got {audition_energy})"
    );
    assert!((engine.current_beat() - beat_when_paused).abs() < 1e-6);
}
