//! Tona audio engine simulator for benchmarking and testing.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Instant,
};

use audio_engine::{
    AudioCommand,
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataType, DataValue, NodeId as EngineNodeId, Transport},
    offline_renderer::OfflineRenderContext,
};
use tonarack::{
    audio::persistence::{extract_export_data, rehydrate_graph_from_export_data},
    core::module::ModuleRegistry,
    ui::library::Preset,
};

#[derive(Debug, Clone)]
struct SimulatorArgs {
    drift_check: bool,
    duration_secs: f64,
    preset_name: Option<String>,
    wav_path: Option<PathBuf>,
}

fn parse_args_from(args_vec: &[String]) -> SimulatorArgs {
    let mut drift_check = false;
    let mut duration_secs = 20.0;
    let mut preset_name = None;
    let mut wav_path = None;

    let mut i = 0;
    while i < args_vec.len() {
        if args_vec[i] == "--drift-check" {
            drift_check = true;
        } else if args_vec[i] == "--wav" {
            if let Some(next) = args_vec.get(i + 1) {
                wav_path = Some(PathBuf::from(next));
                i += 1;
            }
        // NOLINT: CLI arg parse — a non-numeric arg is not a duration (Err) and correctly falls through to be treated as a preset name below.
        } else if let Ok(d) = args_vec[i].parse::<f64>() {
            duration_secs = d;
        } else {
            preset_name = Some(args_vec[i].clone());
        }
        i += 1;
    }
    SimulatorArgs {
        drift_check,
        duration_secs,
        preset_name,
        wav_path,
    }
}

fn get_preset(preset_name: Option<&str>) -> Preset {
    let Some(raw) = preset_name else {
        return Preset::TechnoRumble;
    };
    if let Some(preset) = Preset::from_query(raw) {
        preset
    } else {
        eprintln!("Warning: Unknown preset '{raw}'; falling back to TechnoRumble.");
        Preset::TechnoRumble
    }
}

fn load_state(
    registry: &ModuleRegistry,
    preset_name: Option<&str>,
    preset: Preset,
) -> tonarack::core::state::TonaRackState {
    if preset_name == Some("benchmarking")
        && Path::new("assets/presets/benchmarking.json").is_file()
    {
        let path = "assets/presets/benchmarking.json";
        println!("DEBUG: Loading custom preset from {path}");
        let json_str = std::fs::read_to_string(path).expect("read benchmarking.json");
        tonarack::core::state::TonaRackState::from_json_with_registry(&json_str, registry)
            .expect("deserialize benchmarking.json")
    } else {
        preset.build_state(registry)
    }
}

fn find_special_nodes(
    state: &tonarack::core::state::TonaRackState,
) -> (Option<uuid::Uuid>, Option<uuid::Uuid>) {
    let mut synth_node_id = None;
    let mut midi_input_node_id = None;
    for (id, node_data) in &state.nodes {
        let name = node_data.state.module_name();
        if name == "Poly Synth" || name == "Synth" || name == "Note to Freq" {
            synth_node_id = Some(*id);
        }
        if name == "Midi Input" {
            midi_input_node_id = Some(*id);
        }
    }
    (synth_node_id, midi_input_node_id)
}

fn spawn_nodes(
    registry: &ModuleRegistry,
    state: &tonarack::core::state::TonaRackState,
    tx: &audio_engine::offline_renderer::OfflineCommandSender,
) -> (
    HashMap<uuid::Uuid, audio_engine::graph::NodeDefinition>,
    Option<uuid::Uuid>,
) {
    let mut node_defs = HashMap::new();
    let mut midi_node_id = None;

    for (id, node_data) in &state.nodes {
        let module_name = node_data.state.module_name();
        let module = registry
            .get(module_name)
            .unwrap_or_else(|| panic!("Unknown module: {module_name}"));
        let dsp_node = module.spawn_audio_node();
        let def = dsp_node.definition();
        node_defs.insert(*id, def.clone());

        if midi_node_id.is_none() {
            for input in &def.inputs {
                if input.data_types.contains(&DataType::Midi) {
                    midi_node_id = Some(*id);
                    println!("Found MIDI accepting node: {id:?} ({module_name})");
                    break;
                }
            }
        }

        tx.send(AudioCommand::SpawnNode(EngineNodeId(*id), dsp_node))
            .unwrap();

        // Parameters
        // NOLINT: node states always serialize to a JSON object; the non-object/Err arm has no parameter keys to enumerate, so skipping it is the correct no-op.
        if let Ok(serde_json::Value::Object(map)) = serde_json::to_value(&node_data.state) {
            for (key, _) in map {
                if let Some(DataValue::Control(f)) = node_data.state.get_parameter(&key) {
                    tx.send(AudioCommand::UpdateParam(
                        EngineNodeId(*id),
                        key.clone().into(),
                        f,
                    ))
                    .unwrap();
                }
            }
        }
    }
    (node_defs, midi_node_id)
}

fn propagate_complex_state(
    state: &tonarack::core::state::TonaRackState,
    tx: &audio_engine::offline_renderer::OfflineCommandSender,
) {
    for (id, node_data) in &state.nodes {
        if let Some(synth_state) = node_data
            .state
            .as_any()
            .downcast_ref::<tonarack::modules::poly_synth::PolySynthState>()
        {
            tx.send(AudioCommand::SendNodeMessage(
                EngineNodeId(*id),
                audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(synth_state.clone())),
            ))
            .unwrap();
        }
        if let Some(seq_state) = node_data
            .state
            .as_any()
            .downcast_ref::<tonarack::core::data_model::SequencerState>()
        {
            tx.send(AudioCommand::SendNodeMessage(
                EngineNodeId(*id),
                audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(seq_state.clone())),
            ))
            .unwrap();
        }

        let module_name = node_data.state.module_name();
        if module_name == "Sampler"
            && let Some(path) = node_data.state.get_string_parameter("sample_path")
        {
            println!("  Loading sample for Sampler node {id}");
            // NOLINT: sample decode failure (Err) is reported by the else-branch println below; the simulator continues without that sample.
            if let Ok(decoded) =
                tonarack::audio::decoder::decode_audio_file(std::path::Path::new(&path))
            {
                tx.send(AudioCommand::LoadSample {
                    node_id: EngineNodeId(*id),
                    note: 60,
                    data: std::sync::Arc::new(decoded.samples),
                    sample_rate: Some(decoded.sample_rate as f32),
                    channels: Some(decoded.channels as usize),
                    base_bpm: None,
                    layer: 0, // layer
                })
                .unwrap();
            } else {
                println!("Failed to decode sample {path:?}");
            }
        }
    }
}

fn connect_wires(
    state: &tonarack::core::state::TonaRackState,
    node_defs: &HashMap<uuid::Uuid, audio_engine::graph::NodeDefinition>,
) -> Vec<audio_engine::graph::Wire> {
    let mut engine_wires = Vec::new();
    for wire in &state.wires {
        let Some(src_def) = node_defs.get(&wire.source_node) else {
            continue;
        };
        let Some(tgt_def) = node_defs.get(&wire.dest_node) else {
            continue;
        };

        let output_port = src_def
            .outputs
            .iter()
            .position(|p| p.name == wire.source_port);
        let input_port = tgt_def.inputs.iter().position(|p| p.name == wire.dest_port);

        if let (Some(output_port), Some(input_port)) = (output_port, input_port) {
            engine_wires.push(audio_engine::graph::Wire {
                output_node: EngineNodeId(wire.source_node),
                output_port,
                input_node: EngineNodeId(wire.dest_node),
                input_port,
            });
        }
    }
    engine_wires
}

fn run_benchmark(
    context: &mut OfflineRenderContext,
    duration_secs: f64,
    target_midi_node: Option<EngineNodeId>,
    drift_check: bool,
) {
    println!("Starting benchmark with active load...");
    let start_time = Instant::now();

    if let Some(midi_id) = target_midi_node {
        context.midi_input_node = Some(midi_id);
    }

    let chunk_duration = 0.1; // 100ms chunks
    let mut samples = Vec::new();
    let steps = (duration_secs / chunk_duration) as usize;

    for step in 0..steps {
        inject_midi_events(context, target_midi_node, step);
        let mut chunk_samples = context.render(chunk_duration, |_| {});
        samples.append(&mut chunk_samples);
    }

    write_and_check_audio(&samples);

    let elapsed = start_time.elapsed();

    if drift_check {
        check_drift(context);
    }

    print_benchmark_results(duration_secs, elapsed);
}

fn inject_midi_events(
    context: &OfflineRenderContext,
    target_midi_node: Option<EngineNodeId>,
    step: usize,
) {
    if target_midi_node.is_none() {
        return;
    }
    if step.is_multiple_of(2) {
        for i in 0..50 {
            let note = 60 + u8::try_from((step + i) % 12).unwrap();
            context.inject_midi_event(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note,
                    velocity: 0.8,
                },
            });
        }
    } else {
        for i in 0..50 {
            let prev_note = 60 + u8::try_from((step - 1 + i) % 12).unwrap();
            context.inject_midi_event(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOff {
                    channel: 0,
                    note: prev_note,
                    velocity: 0.0,
                },
            });
        }
    }
}

const DEFAULT_SIMULATOR_RAW_PATH: &str = "target/simulator_audio.raw";
const ENV_SIMULATOR_RAW_PATH: &str = "TONARACK_SIMULATOR_AUDIO_PATH";

fn write_and_check_audio(samples: &[f32]) {
    let raw_path = match std::env::var(ENV_SIMULATOR_RAW_PATH) {
        Ok(val) if !val.trim().is_empty() => std::path::PathBuf::from(val),
        Ok(_) | Err(std::env::VarError::NotPresent) => {
            std::path::PathBuf::from(DEFAULT_SIMULATOR_RAW_PATH)
        }
        Err(err) => {
            eprintln!(
                "Warning: {ENV_SIMULATOR_RAW_PATH} invalid UTF-8 ({err}); using {DEFAULT_SIMULATOR_RAW_PATH}"
            );
            std::path::PathBuf::from(DEFAULT_SIMULATOR_RAW_PATH)
        }
    };
    if let Some(parent) = raw_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).expect("create simulator output directory");
    }
    // SAFETY: Writing f32 slice as u8. Length is samples.len() * 4, data valid during write.
    std::fs::write(&raw_path, unsafe {
        std::slice::from_raw_parts(samples.as_ptr().cast::<u8>(), samples.len() * 4)
    })
    .unwrap();

    let sum_sq: f32 = samples.iter().map(|&s| s * s).sum();
    let rms = (sum_sq / samples.len() as f32).sqrt();
    println!("RMS: {rms:.6}");
    if rms > 1e-6 {
        println!("AUDIO_EMITTED: SUCCESS");
    } else {
        println!("AUDIO_EMITTED: FAILURE (Silent)");
    }
}

fn check_drift(context: &OfflineRenderContext) {
    if let Some(rx) = &context.midi_monitor {
        let mut event_count = 0;
        let mut last_event_timing = 0;
        while let Ok(event) = rx.try_recv() {
            if matches!(event.event, audio_engine::events::MidiEvent::NoteOn { .. }) {
                event_count += 1;
                last_event_timing = event.timing;
            }
        }
        println!("Drift Check Results:");
        println!("  Total NoteOn Events: {event_count}");
        println!("  Last Event Timing: {last_event_timing} samples");
    }
}

fn print_benchmark_results(duration_secs: f64, elapsed: std::time::Duration) {
    let elapsed_secs = elapsed.as_secs_f64();
    let cpu_load = (elapsed_secs / duration_secs) * 100.0;

    println!("-------------------------------");
    println!("Benchmark Results:");
    println!("Total Real-time Duration: {duration_secs}s");
    println!("Time Taken: {elapsed_secs:.4}s");
    println!("Speedup: {:.2}x", duration_secs / elapsed_secs);
    println!("Estimated CPU Load: {cpu_load:.2}%");
    println!("-------------------------------");

    if cpu_load > 100.0 {
        println!("WARNING: CPU load > 100%! This would cause dropouts in real-time.");
    } else {
        println!("SUCCESS: Engine is performing well below real-time limits.");
    }
}

fn print_startup_info(preset: Preset, duration_secs: f64, drift_check: bool) {
    println!("--- Tona Native Simulator ---");
    println!("Preset: {preset:?}");
    println!("Duration: {duration_secs} seconds");
    println!("Sample Rate: 44100 Hz");
    if drift_check {
        println!("Mode: DRIFT CHECK");
    }
    println!("-------------------------------");
}

fn set_master_output(
    state: &tonarack::core::state::TonaRackState,
    tx: &audio_engine::offline_renderer::OfflineCommandSender,
) {
    let master_node = state
        .nodes
        .iter()
        .find(|(_, n)| n.state.module_name() == "Output")
        .map(|(id, _)| *id);

    if let Some(master_id) = master_node {
        tx.send(AudioCommand::SetMasterOutput(Some(EngineNodeId(master_id))))
            .unwrap();
    }
}

fn setup_scheduler_and_topology(
    state: &tonarack::core::state::TonaRackState,
    tx: &audio_engine::offline_renderer::OfflineCommandSender,
    engine_wires: &[audio_engine::graph::Wire],
) {
    let mut scheduler = audio_engine::scheduler::GraphScheduler::default();
    let engine_node_ids: Vec<EngineNodeId> =
        state.nodes.keys().map(|&id| EngineNodeId(id)).collect();
    scheduler.analyze_graph(&engine_node_ids, engine_wires);

    let node_location = audio_engine::scheduler::GraphScheduler::build_node_location_map(
        &scheduler.execution_order,
    );

    let render_wires: Vec<_> = engine_wires
        .iter()
        .filter_map(|w| {
            if node_location.contains_key(&w.output_node)
                && node_location.contains_key(&w.input_node)
            {
                Some(audio_engine::commands::RenderWire {
                    source: w.output_node,
                    source_port: w.output_port,
                    target: w.input_node,
                    target_port: w.input_port,
                    feedback: audio_engine::scheduler::GraphScheduler::is_feedback_wire_with_map(
                        &node_location,
                        &w.output_node,
                        &w.input_node,
                    ),
                })
            } else {
                None
            }
        })
        .collect();

    tx.send(AudioCommand::UpdateTopology {
        wires: render_wires,
        execution_order: scheduler.execution_order.clone(),
        definitions: Vec::new(),
        modulations: std::vec::Vec::new(),
    })
    .unwrap();
}

fn start_transport(tx: &audio_engine::offline_renderer::OfflineCommandSender) {
    tx.send(AudioCommand::UpdateTransport(Transport {
        playing: true,
        recording: false,
        bpm: 120.0,
        tempo_map: None,
        playback_speed: 1.0,
        position: 0.0,
        position_samples: 0,
        bar_beat: 0.0,
        time_sig_map: vec![(0.0, 4, 4)].into(),
        loop_enabled: false,
        loop_start: 0.0,
        loop_end: 0.0,
        smpte_frame_rate: 24.0,
        smpte_offset_seconds: 0.0,
    }))
    .unwrap();
}

const AUDITION_SAMPLE_RATE: f64 = 44_100.0;
const AUDITION_CHANNELS: usize = 2;
const AUDITION_BLOCK_FRAMES: usize = 512;
const AUDITION_FADE_IN_FRAMES: usize = 882; // 20ms
const AUDITION_FADE_OUT_FRAMES: usize = 3_528; // 80ms
const AUDITION_SAFE_PEAK: f32 = 0.89;

fn send_custom_node_states(
    state: &tonarack::core::state::TonaRackState,
    sender: &audio_engine::offline_renderer::OfflineCommandSender,
) {
    let mut sorted_nodes: Vec<_> = state.nodes.iter().collect();
    sorted_nodes.sort_by_key(|(uuid, _)| *uuid);
    for (uuid, node_data) in sorted_nodes {
        macro_rules! try_send {
            ($t:ty) => {
                if let Some(st) = node_data.state.as_any().downcast_ref::<$t>() {
                    sender
                        .send(AudioCommand::SendNodeMessage(
                            EngineNodeId(*uuid),
                            audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(
                                st.clone(),
                            )),
                        ))
                        .expect("send custom node state");
                }
            };
        }
        try_send!(audio_engine::modules::mixer::MixerState);
        try_send!(audio_engine::data_model::SequencerState);
        try_send!(audio_engine::modules::drum_machine::DrumMachineState);
        try_send!(audio_engine::modules::synth::SynthState);
        try_send!(audio_engine::modules::WavetableState);
        try_send!(audio_engine::modules::poly_synth::PolySynthState);
        try_send!(audio_engine::modules::sampler::SamplerState);
        try_send!(audio_engine::modules::live_looper::LiveLooperState);
        try_send!(audio_engine::modules::tonalang::TonalangState);
    }
}

fn collect_audition_midi_targets(
    export_data: &tonarack::audio::persistence::ExportGraphData,
) -> (bool, Vec<EngineNodeId>) {
    let has_autonomous_seq = export_data.nodes.iter().any(|n| {
        matches!(
            n.module_name.as_str(),
            "Universal Sequencer" | "Euclidean Sequencer" | "Turing Machine" | "Tona"
        )
    });
    let targets = export_data
        .nodes
        .iter()
        .filter(|n| {
            matches!(
                n.module_name.as_str(),
                "Midi Input"
                    | "Keyboard Input"
                    | "Poly Synth"
                    | "Synth"
                    | "Note to Freq"
                    | "Wavetable"
                    | "Additive"
                    | "Modal Synth"
                    | "Karplus-Strong"
                    | "Resonator"
                    | "Chordifier"
                    | "Arpeggiator"
                    | "FM"
            )
        })
        .map(|n| EngineNodeId(n.uuid))
        .collect();
    (has_autonomous_seq, targets)
}

fn dispatch_audition_phrase_step(
    sender: &audio_engine::offline_renderer::OfflineCommandSender,
    targets: &[EngineNodeId],
    phrase_idx: usize,
    note_on: bool,
) {
    const CHORDS: [[u8; 3]; 4] = [[60, 63, 67], [56, 60, 63], [53, 56, 60], [55, 58, 62]];
    let chord = CHORDS[phrase_idx % CHORDS.len()];
    let events: Vec<TimedMidiEvent> = chord
        .into_iter()
        .map(|note| TimedMidiEvent {
            timing: 0,
            event: if note_on {
                MidiEvent::NoteOn {
                    channel: 0,
                    note,
                    velocity: 0.76,
                }
            } else {
                MidiEvent::NoteOff {
                    channel: 0,
                    note,
                    velocity: 0.0,
                }
            },
        })
        .collect();
    for &target in targets {
        sender
            .send(AudioCommand::SendNodeMessage(
                target,
                audio_engine::graph::GraphMessage::MidiEvent(events.clone()),
            ))
            .expect("send audition midi event");
    }
}

fn postprocess_and_write_wav(samples: &mut [f32], wav_path: &Path) {
    let frames = samples.len() / AUDITION_CHANNELS;
    // Remove DC offset per channel and measure peak
    let mut sum_l = 0.0_f64;
    let mut sum_r = 0.0_f64;
    for f in 0..frames {
        let l = samples[f * 2];
        let r = samples[f * 2 + 1];
        sum_l += if l.is_finite() { f64::from(l) } else { 0.0 };
        sum_r += if r.is_finite() { f64::from(r) } else { 0.0 };
    }
    let dc_l = (sum_l / frames.max(1) as f64) as f32;
    let dc_r = (sum_r / frames.max(1) as f64) as f32;

    let mut peak = 0.0_f32;
    for f in 0..frames {
        let l = if samples[f * 2].is_finite() {
            samples[f * 2] - dc_l
        } else {
            0.0
        };
        let r = if samples[f * 2 + 1].is_finite() {
            samples[f * 2 + 1] - dc_r
        } else {
            0.0
        };
        let fade_in = if f < AUDITION_FADE_IN_FRAMES {
            f as f32 / AUDITION_FADE_IN_FRAMES as f32
        } else {
            1.0
        };
        let rem = frames.saturating_sub(1 + f);
        let fade_out = if rem < AUDITION_FADE_OUT_FRAMES {
            rem as f32 / AUDITION_FADE_OUT_FRAMES as f32
        } else {
            1.0
        };
        let env = fade_in * fade_out;
        samples[f * 2] = l * env;
        samples[f * 2 + 1] = r * env;
        peak = peak.max(samples[f * 2].abs()).max(samples[f * 2 + 1].abs());
    }

    if peak > AUDITION_SAFE_PEAK {
        let gain = AUDITION_SAFE_PEAK / peak;
        for s in samples.iter_mut() {
            *s *= gain;
        }
    }

    if let Some(parent) = wav_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).expect("create wav output directory");
    }
    let file = std::fs::File::create(wav_path).expect("create output WAV file");
    let mut writer = audio_engine::io::WavWriter::new(
        file,
        AUDITION_SAMPLE_RATE as u32,
        AUDITION_CHANNELS as u16,
        audio_engine::io::DitherType::None,
        audio_engine::io::BitDepth::Float32,
    )
    .expect("initialize WavWriter");
    writer.write_samples(samples).expect("write WAV samples");
    writer.finalize().expect("finalize WAV file");
}

fn render_audition_wav(
    registry: &ModuleRegistry,
    state: &tonarack::core::state::TonaRackState,
    duration_secs: f64,
    wav_path: &Path,
) {
    audio_engine::buffer_pool::clear_global_pool();
    let mut context = OfflineRenderContext::new(AUDITION_SAMPLE_RATE, AUDITION_CHANNELS);
    context.state.transport.playing = true;
    context.state.transport.bpm = 120.0;
    context.state.transport.position = 0.0;
    context.state.transport.position_samples = 0;
    let sender = context.command_sender();

    let export_data = extract_export_data(state, registry);
    let master_node = rehydrate_graph_from_export_data(&export_data, registry, &sender)
        .expect("Preset must contain an Output master node");
    sender
        .send(AudioCommand::SetMasterOutput(Some(EngineNodeId(
            master_node.0,
        ))))
        .expect("set master output");
    send_custom_node_states(state, &sender);

    let (has_seq, midi_targets) = collect_audition_midi_targets(&export_data);
    let total_blocks =
        ((duration_secs * AUDITION_SAMPLE_RATE) / AUDITION_BLOCK_FRAMES as f64).ceil() as usize;
    let blocks_per_bar =
        ((2.0 * AUDITION_SAMPLE_RATE) / AUDITION_BLOCK_FRAMES as f64).round() as usize;
    let rx = sender.receiver();

    let mut chunk = vec![0.0_f32; AUDITION_BLOCK_FRAMES * AUDITION_CHANNELS];
    let mut all_samples = Vec::with_capacity(total_blocks * chunk.len());
    let mut block_times_us = Vec::with_capacity(total_blocks);

    for b in 0..total_blocks {
        if !has_seq && !midi_targets.is_empty() && blocks_per_bar > 2 {
            let step_in_bar = b % blocks_per_bar;
            let bar_idx = b / blocks_per_bar;
            if step_in_bar == 0 {
                dispatch_audition_phrase_step(&sender, &midi_targets, bar_idx, true);
            } else if step_in_bar == blocks_per_bar - 4 {
                dispatch_audition_phrase_step(&sender, &midi_targets, bar_idx, false);
            }
        }
        chunk.fill(0.0);
        let t0 = Instant::now();
        context.state.process(&mut chunk, None, &rx);
        block_times_us.push(t0.elapsed().as_secs_f64() * 1_000_000.0);
        all_samples.extend_from_slice(&chunk);
    }

    postprocess_and_write_wav(&mut all_samples, wav_path);
    write_and_check_audio(&all_samples);

    let budget_us = (AUDITION_BLOCK_FRAMES as f64 / AUDITION_SAMPLE_RATE) * 1_000_000.0;
    let steady = if block_times_us.len() > 1 {
        &block_times_us[1..]
    } else {
        &block_times_us[..]
    };
    let avg_us = steady.iter().sum::<f64>() / steady.len().max(1) as f64;
    let mut sorted_us = steady.to_vec();
    sorted_us.sort_by(f64::total_cmp);
    let p99_us = sorted_us
        .get((sorted_us.len() * 99) / 100)
        .copied()
        .unwrap_or(avg_us);
    let cpu_pct = (avg_us / budget_us) * 100.0;
    println!(
        "DSP_BLOCK_METRICS: avg_us={avg_us:.1} p99_us={p99_us:.1} budget_us={budget_us:.1} cpu_pct={cpu_pct:.2}% wav={}",
        wav_path.display()
    );
}

fn main() {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let args = parse_args_from(&raw_args);
    let preset = get_preset(args.preset_name.as_deref());

    print_startup_info(preset, args.duration_secs, args.drift_check);

    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let state = load_state(&registry, args.preset_name.as_deref(), preset);

    if let Some(ref wav_path) = args.wav_path {
        render_audition_wav(&registry, &state, args.duration_secs, wav_path);
        return;
    }

    let (synth_node_id, midi_input_node_id) = find_special_nodes(&state);
    println!("Found Synth/NoteToFreq node: {synth_node_id:?}");
    println!("Found Midi Input node: {midi_input_node_id:?}");

    let mut context = OfflineRenderContext::new(44100.0, 2);
    let tx = context.command_sender();

    let (node_defs, midi_node_id) = spawn_nodes(&registry, &state, &tx);
    propagate_complex_state(&state, &tx);

    set_master_output(&state, &tx);

    let engine_wires = connect_wires(&state, &node_defs);
    setup_scheduler_and_topology(&state, &tx, &engine_wires);

    start_transport(&tx);

    let target_midi_node = midi_input_node_id.or(synth_node_id).or(midi_node_id);
    run_benchmark(
        &mut context,
        args.duration_secs,
        target_midi_node.map(EngineNodeId),
        args.drift_check,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_get_preset_resolves_all_44_factory_presets_and_slugs() {
        assert_eq!(get_preset(Some("EurorackVibes")), Preset::EurorackVibes);
        assert_eq!(get_preset(Some("Eurorack Vibes")), Preset::EurorackVibes);
        assert_eq!(
            get_preset(Some("Physical Resonance")),
            Preset::PhysicalResonance
        );
        assert_eq!(
            get_preset(Some("PhysicalResonance")),
            Preset::PhysicalResonance
        );
        assert_eq!(get_preset(Some("IoMidiShowcase")), Preset::IoMidiShowcase);
        assert_eq!(get_preset(Some("IO MIDI Showcase")), Preset::IoMidiShowcase);
        assert_eq!(get_preset(None), Preset::TechnoRumble);
        assert_eq!(get_preset(Some("UnknownPreset")), Preset::TechnoRumble);

        for &preset in Preset::ALL_PRESETS {
            let variant_str = format!("{preset:?}");
            assert_eq!(get_preset(Some(&variant_str)), preset);
            assert_eq!(get_preset(Some(preset.name())), preset);
        }
    }

    #[test]
    fn test_parse_args_wav_flag() {
        let parsed = parse_args_from(&[
            "18".to_string(),
            "Glitch Garden".to_string(),
            "--wav".to_string(),
            "/tmp/test_out.wav".to_string(),
        ]);
        assert!((parsed.duration_secs - 18.0).abs() < 1e-6);
        assert_eq!(parsed.preset_name.as_deref(), Some("Glitch Garden"));
        assert_eq!(
            parsed.wav_path.as_deref(),
            Some(Path::new("/tmp/test_out.wav"))
        );
    }

    #[test]
    fn test_find_special_nodes() {
        let mut registry = ModuleRegistry::default();
        tonarack::register_default_modules(&mut registry);

        let preset = Preset::EurorackVibes;
        let state = preset.build_state(&registry);
        let (synth, midi) = find_special_nodes(&state);
        assert!(
            synth.is_some(),
            "EurorackVibes preset should contain a synth node"
        );
        assert!(
            midi.is_none(),
            "EurorackVibes preset should not contain a MIDI input node"
        );
    }

    #[test]
    fn test_connect_wires() {
        let mut registry = ModuleRegistry::default();
        tonarack::register_default_modules(&mut registry);
        let state = Preset::EurorackVibes.build_state(&registry);

        let context = audio_engine::offline_renderer::OfflineRenderContext::new(44100.0, 2);
        let offline_tx = context.command_sender();

        let (node_defs, _) = spawn_nodes(&registry, &state, &offline_tx);
        let engine_wires = connect_wires(&state, &node_defs);
        // It shouldn't panic, and we should have wires
        assert_ne!(engine_wires.len(), 0, "engine wires should not be empty");
    }
}
