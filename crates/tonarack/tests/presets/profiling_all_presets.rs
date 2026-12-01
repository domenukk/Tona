//! Profiling and benchmarking of every tona preset: measures load/setup/render
//! time, real-time budget, and audio quality (NaN, clipping, clicks, silence).

use std::{collections::HashMap, fmt, time::Instant};

use audio_engine::{
    AudioCommand, AudioThreadState,
    graph::{DataValue, GraphMessage, NodeId as EngineNodeId},
};
use crossbeam_channel::unbounded;
use tonarack::{core::module::ModuleRegistry, ui::library::Preset};

// ── Constants ───────────────────────────────────────────────────────────────

const SAMPLE_RATE: f64 = 44100.0;
const CHANNELS: usize = 2;
const BUFFER_SIZE: usize = 1024;
const WARMUP_BLOCKS: usize = 20;
const RENDER_BLOCKS: usize = 215; // ~5 s at 1024-sample blocks @ 44.1 kHz
const MIDI_NOTE: u8 = 48;
const MIDI_VELOCITY: f32 = 1.0;

/// Maximum allowed click ratio (discontinuities / total samples).
const MAX_CLICK_RATIO: f64 = 0.01;
/// Discontinuity threshold: adjacent sample delta above this counts as a click.
const CLICK_THRESHOLD: f32 = 0.5;
/// Maximum allowed peak amplitude before flagging clipping.
const CLIPPING_THRESHOLD: f32 = 1.5;
/// Minimum expected peak amplitude to confirm audio production.
const SILENCE_THRESHOLD: f32 = 0.0001;
/// Real-time budget warning threshold (percent).
const RT_BUDGET_WARN_PERCENT: f64 = 80.0;
/// Real-time budget error threshold (percent).
const RT_BUDGET_ERROR_PERCENT: f64 = 100.0;

// ── Per-preset results ──────────────────────────────────────────────────────

#[derive(Debug)]
struct PresetResult {
    name: &'static str,
    load_time_us: u128,
    setup_time_us: u128,
    render_time_us: u128,
    rt_load_percent: f64,
    peak_amplitude: f32,
    has_nan_inf: bool,
    is_clipping: bool,
    click_count: usize,
    click_ratio: f64,
    total_samples: usize,
    node_count: usize,
    wire_count: usize,
    produced_audio: bool,
}

impl fmt::Display for PresetResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let status = if self.has_nan_inf {
            "NaN/Inf!"
        } else if !self.produced_audio {
            "SILENT!"
        } else if self.is_clipping {
            "CLIP"
        } else if self.rt_load_percent > RT_BUDGET_ERROR_PERCENT {
            "OVERLOAD"
        } else if self.rt_load_percent > RT_BUDGET_WARN_PERCENT {
            "WARN"
        } else {
            "OK"
        };
        write!(
            f,
            "{:<30} │ {:>7} │ {:>6.1}% │ {:>6.3} │ {:>5} │ {:>4}n {:>3}w │ {:>6}k │ {:>6.1}ms │ {}",
            self.name,
            format!("{:.1}ms", self.render_time_us as f64 / 1000.0),
            self.rt_load_percent,
            self.peak_amplitude,
            self.click_count,
            self.node_count,
            self.wire_count,
            self.total_samples / 1000,
            self.setup_time_us as f64 / 1000.0,
            status,
        )
    }
}

// ── All presets (excluding Empty) ───────────────────────────────────────────

fn all_presets() -> Vec<Preset> {
    vec![
        Preset::EurorackVibes,
        Preset::BassFace,
        Preset::GenerativeDream,
        Preset::DuophonicLead,
        Preset::DroneScape,
        Preset::TechnoRumble,
        Preset::GlitchGarden,
        Preset::EtherealPad,
        Preset::LeadScreamer,
        Preset::NoiseIndustrial,
        Preset::CyberpunkBass,
        Preset::HeavenlyChords,
        Preset::KitchenSink,
        Preset::ModuleShowcaseNew,
        Preset::PolysynthShowcase,
        Preset::CaveSoundscape,
        Preset::AdditiveShowcase,
        Preset::AuditShowcase,
        Preset::TonbandTapeSaturated,
        Preset::Benchmarking,
        Preset::BenchmarkingParallel,
        Preset::BundledInstruments,
        Preset::PremiumInstruments,
        Preset::SynthesisShowcase,
        Preset::AllModulesShowcase,
        Preset::DeepCavern,
        Preset::LightRain,
        Preset::Thunderstorm,
        Preset::ChordCathedral,
        Preset::EuclideanPolyrhythm,
        Preset::HowlingWinds,
        Preset::LivePerformance,
        Preset::PhysicalResonance,
        Preset::RingModMayhem,
        Preset::RobotVoice,
        Preset::SpectralShimmer,
        Preset::EffectsExtended,
        Preset::UtilityShowcase,
        Preset::IoMidiShowcase,
        Preset::SequencerClipShowcase,
        Preset::ExperimentalShowcase,
        Preset::PluginHostsShowcase,
        Preset::FmCueShowcase,
    ]
}

// ── Helpers ─────────────────────────────────────────────────────────────────

fn create_registry() -> ModuleRegistry {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);
    // SAFETY: Sequential registration on test startup before any parallel eval.
    unsafe {
        serde_anymap::serdeany::RegistryBuilder::register::<tonarack::core::metadata::KnobValues>();
    }
    for module in registry.modules.values() {
        module.register_metadata();
    }
    registry
}

/// Profile a single preset and return detailed metrics.
fn profile_preset(preset: Preset, registry: &ModuleRegistry) -> PresetResult {
    // ── 1. Load ──────────────────────────────────────────────────────────
    let load_start = Instant::now();
    let mut state = preset.build_state(registry);
    let load_time_us = load_start.elapsed().as_micros();

    let node_count = state.nodes.len();
    let wire_count = state.wires.len();

    if state.nodes.is_empty() {
        return PresetResult {
            name: preset.name(),
            load_time_us,
            setup_time_us: 0,
            render_time_us: 0,
            rt_load_percent: 0.0,
            peak_amplitude: 0.0,
            has_nan_inf: false,
            is_clipping: false,
            click_count: 0,
            click_ratio: 0.0,
            total_samples: 0,
            node_count,
            wire_count,
            produced_audio: false,
        };
    }

    // ── 2. Setup ─────────────────────────────────────────────────────────
    let setup_start = Instant::now();

    let (tx, rx) = unbounded::<AudioCommand>();
    let (monitor_tx, _monitor_rx) = unbounded();
    let mut audio_state = AudioThreadState::new(CHANNELS, SAMPLE_RATE).with_monitor(monitor_tx);
    audio_state.realtime_safety_checks = false;

    // Spawn nodes
    let mut node_defs = HashMap::new();
    for (id, node_data) in &state.nodes {
        let module_name = node_data.state.module_name();
        let Some(module) = registry.get(module_name) else {
            continue;
        };
        let dsp_node = module.spawn_audio_node_with_state(Some(node_data));
        let def = dsp_node.definition();
        node_defs.insert(*id, def);

        tx.send(AudioCommand::SpawnNode(EngineNodeId(*id), dsp_node))
            .expect("failed to send SpawnNode command");

        // NOLINT: node states always serialize to a JSON object; the non-object/Err arm has no parameter keys to enumerate, so skipping it is the correct no-op.
        if let Ok(serde_json::Value::Object(map)) = serde_json::to_value(&node_data.state) {
            for (key, _) in map {
                if let Some(DataValue::Control(f)) = node_data.state.get_parameter(&key) {
                    tx.send(AudioCommand::UpdateParam(
                        EngineNodeId(*id),
                        key.clone().into(),
                        f,
                    ))
                    .expect("failed to send UpdateParam command");
                }
            }
        }
    }

    // Propagate complex state (synth, sequencer, poly synth)
    for (id, node_data) in &state.nodes {
        if let Some(seq_state) = node_data
            .state
            .as_any()
            .downcast_ref::<tonarack::core::data_model::SequencerState>()
        {
            tx.send(AudioCommand::SendNodeMessage(
                EngineNodeId(*id),
                GraphMessage::Custom(std::sync::Arc::new(seq_state.clone())),
            ))
            .expect("failed to send sequencer state");
        }
        if let Some(synth_state) = node_data
            .state
            .as_any()
            .downcast_ref::<tonarack::modules::synth::SynthState>()
        {
            tx.send(AudioCommand::SendNodeMessage(
                EngineNodeId(*id),
                GraphMessage::Custom(std::sync::Arc::new(synth_state.clone())),
            ))
            .expect("failed to send synth state");
        }
        if let Some(ps_state) = node_data
            .state
            .as_any()
            .downcast_ref::<tonarack::modules::poly_synth::PolySynthState>()
        {
            tx.send(AudioCommand::SendNodeMessage(
                EngineNodeId(*id),
                GraphMessage::Custom(std::sync::Arc::new(ps_state.clone())),
            ))
            .expect("failed to send poly synth state");
        }
    }

    // Master output
    if let Some(master_id) = state
        .nodes
        .iter()
        .find(|(_, n)| n.state.module_name() == "Output")
        .map(|(id, _)| *id)
    {
        tx.send(AudioCommand::SetMasterOutput(Some(EngineNodeId(master_id))))
            .expect("failed to send SetMasterOutput command");
    }

    // Wire patching (with port-name fallback)
    for wire in &mut state.wires {
        if let Some(tgt_def) = node_defs.get(&wire.dest_node)
            && wire.dest_port == "in"
            && !tgt_def.inputs.iter().any(|p| p.name == "in")
        {
            if tgt_def.inputs.iter().any(|p| p.name == "events") {
                wire.dest_port = "events".to_string();
            } else if tgt_def.inputs.iter().any(|p| p.name == "midi") {
                wire.dest_port = "midi".to_string();
            }
        }
        if let Some(src_def) = node_defs.get(&wire.source_node)
            && wire.source_port == "midi_out"
            && !src_def.outputs.iter().any(|p| p.name == "midi_out")
        {
            if src_def.outputs.iter().any(|p| p.name == "midi_out_0") {
                wire.source_port = "midi_out_0".to_string();
            } else if src_def.outputs.iter().any(|p| p.name == "events") {
                wire.source_port = "events".to_string();
            }
        }
    }

    // Build engine wires
    let mut engine_wires = Vec::new();
    for wire in &state.wires {
        let Some(src_def) = node_defs.get(&wire.source_node) else {
            continue;
        };
        let Some(tgt_def) = node_defs.get(&wire.dest_node) else {
            continue;
        };
        let Some(output_port) = src_def
            .outputs
            .iter()
            .position(|p| p.name == wire.source_port)
        else {
            continue;
        };
        let Some(input_port) = tgt_def.inputs.iter().position(|p| p.name == wire.dest_port) else {
            continue;
        };
        engine_wires.push(audio_engine::graph::Wire {
            output_node: EngineNodeId(wire.source_node),
            output_port,
            input_node: EngineNodeId(wire.dest_node),
            input_port,
        });
    }

    // Topology
    let mut scheduler = audio_engine::scheduler::GraphScheduler::default();
    let engine_node_ids: Vec<EngineNodeId> =
        state.nodes.keys().map(|&id| EngineNodeId(id)).collect();
    scheduler.analyze_graph(&engine_node_ids, &engine_wires);

    let node_location = audio_engine::scheduler::GraphScheduler::build_node_location_map(
        &scheduler.execution_order,
    );

    let render_wires: Vec<_> = state
        .wires
        .iter()
        .filter_map(|w| {
            const PLUGIN_HOST_MODULES: &[&str] = &["CLAP Host", "AudioUnit", "SandboxedVst3"];

            let src_id = EngineNodeId(w.source_node);
            let tgt_id = EngineNodeId(w.dest_node);
            let is_feedback = {
                if !node_location.contains_key(&src_id) || !node_location.contains_key(&tgt_id) {
                    let src_name = state
                        .nodes
                        .get(&w.source_node)
                        .map_or("?", |n| n.state.module_name());
                    let dst_name = state
                        .nodes
                        .get(&w.dest_node)
                        .map_or("?", |n| n.state.module_name());
                    eprintln!(
                        "  WARN[{}]: wire {}({})  ->{}({}) skipped: node not in scheduler",
                        preset.name(),
                        src_name,
                        w.source_port,
                        dst_name,
                        w.dest_port
                    );
                    return None;
                }
                audio_engine::scheduler::GraphScheduler::is_feedback_wire_with_map(
                    &node_location,
                    &src_id,
                    &tgt_id,
                )
            };
            let src_def = node_defs.get(&w.source_node)?;
            let tgt_def = node_defs.get(&w.dest_node)?;

            // Plugin host nodes have dynamic ports that may not exist without
            // a loaded plugin — skip silently (matches verify_preset_audio_quality).

            let src_name = state
                .nodes
                .get(&w.source_node)
                .map_or("?", |n| n.state.module_name());
            let dst_name = state
                .nodes
                .get(&w.dest_node)
                .map_or("?", |n| n.state.module_name());

            let Some(output_port) = src_def.outputs.iter().position(|p| p.name == w.source_port)
            else {
                if !PLUGIN_HOST_MODULES.contains(&src_name) {
                    eprintln!(
                        "  WARN[{}]: source port '{}' not found on {} (available: {:?}) -> {}:{}",
                        preset.name(),
                        w.source_port,
                        src_name,
                        src_def.outputs.iter().map(|p| &p.name).collect::<Vec<_>>(),
                        dst_name,
                        w.dest_port
                    );
                }
                return None;
            };
            let Some(input_port) = tgt_def.inputs.iter().position(|p| p.name == w.dest_port) else {
                if !PLUGIN_HOST_MODULES.contains(&dst_name) {
                    eprintln!(
                        "  WARN[{}]: dest port '{}' not found on {} (available: {:?}) from {}:{}",
                        preset.name(),
                        w.dest_port,
                        dst_name,
                        tgt_def.inputs.iter().map(|p| &p.name).collect::<Vec<_>>(),
                        src_name,
                        w.source_port
                    );
                }
                return None;
            };
            Some(audio_engine::commands::RenderWire {
                source: src_id,
                source_port: output_port,
                target: tgt_id,
                target_port: input_port,
                feedback: is_feedback,
            })
        })
        .collect();

    tx.send(AudioCommand::UpdateTopology {
        wires: render_wires,
        execution_order: scheduler.execution_order.clone(),
        definitions: node_defs
            .iter()
            .map(|(id, def)| (EngineNodeId(*id), def.clone()))
            .collect(),
        modulations: Vec::new(),
    })
    .expect("failed to send UpdateTopology command");

    tx.send(AudioCommand::UpdateTransport(
        audio_engine::graph::Transport {
            playing: true,
            bpm: 120.0,
            time_sig_map: std::sync::Arc::from(vec![(0.0, 4, 4)]),
            ..Default::default()
        },
    ))
    .expect("failed to send UpdateTransport command");

    let setup_time_us = setup_start.elapsed().as_micros();

    // ── 3. Warm up ───────────────────────────────────────────────────────
    let mut output = vec![0.0f32; BUFFER_SIZE];
    for _ in 0..WARMUP_BLOCKS {
        audio_state.process(&mut output, None, &rx);
    }

    // ── 4. MIDI injection ────────────────────────────────────────────────
    for (id, node_data) in &state.nodes {
        let m_name = node_data.state.module_name();
        let Some(def) = node_defs.get(id) else {
            continue;
        };

        let is_midi_input = matches!(
            m_name,
            "Midi Input" | "Keyboard Input" | "Universal Sequencer" | "Arpeggiator"
        );
        let has_midi_port = def
            .inputs
            .iter()
            .any(|p| p.name == "midi" || p.name == "events" || p.name == "in");
        let is_synth = matches!(
            m_name,
            "Poly Synth" | "Drum Machine" | "Synth" | "CLAP Host"
        );

        if is_midi_input || has_midi_port || is_synth {
            let note_on = audio_engine::events::TimedMidiEvent {
                timing: 0,
                event: audio_engine::events::MidiEvent::NoteOn {
                    channel: 0,
                    note: MIDI_NOTE,
                    velocity: MIDI_VELOCITY,
                },
            };
            tx.send(AudioCommand::SendNodeMessage(
                EngineNodeId(*id),
                GraphMessage::MidiEvent(vec![note_on]),
            ))
            .expect("failed to send MIDI event");
        }
    }

    // ── 5. Render & measure ──────────────────────────────────────────────
    let mut all_samples: Vec<f32> = Vec::with_capacity(RENDER_BLOCKS * BUFFER_SIZE);
    let render_start = Instant::now();
    for _ in 0..RENDER_BLOCKS {
        audio_state.process(&mut output, None, &rx);
        all_samples.extend_from_slice(&output);
    }
    let render_time_us = render_start.elapsed().as_micros();

    // ── 6. Analyse ───────────────────────────────────────────────────────
    let total_samples = all_samples.len();
    let audio_duration_s = (RENDER_BLOCKS * BUFFER_SIZE) as f64 / (SAMPLE_RATE * CHANNELS as f64);
    let render_s = render_time_us as f64 / 1_000_000.0;
    let rt_load_percent = (render_s / audio_duration_s) * 100.0;

    let mut peak_amplitude = 0.0f32;
    let mut has_nan_inf = false;
    for &s in &all_samples {
        if s.is_nan() || s.is_infinite() {
            has_nan_inf = true;
        }
        peak_amplitude = peak_amplitude.max(s.abs());
    }

    let is_clipping = peak_amplitude > CLIPPING_THRESHOLD;
    let produced_audio = peak_amplitude > SILENCE_THRESHOLD;

    // Click/discontinuity detection per channel (stride by CHANNELS for interleaved audio)
    let mut click_count = 0usize;
    if total_samples >= CHANNELS * 2 {
        for i in 0..(total_samples - CHANNELS) {
            if (all_samples[i + CHANNELS] - all_samples[i]).abs() > CLICK_THRESHOLD {
                click_count += 1;
            }
        }
    }
    let click_ratio = if total_samples > CHANNELS {
        click_count as f64 / (total_samples - CHANNELS) as f64
    } else {
        0.0
    };

    PresetResult {
        name: preset.name(),
        load_time_us,
        setup_time_us,
        render_time_us,
        rt_load_percent,
        peak_amplitude,
        has_nan_inf,
        is_clipping,
        click_count,
        click_ratio,
        total_samples,
        node_count,
        wire_count,
        produced_audio,
    }
}

// ── Test ─────────────────────────────────────────────────────────────────────

#[test]
fn profiling_all_presets() {
    // Presets that are expected to be silent in offline test harness:
    // (none — all presets should produce audio in the test harness)
    const EXPECTED_SILENT: &[&str] = &[];

    // Presets whose high click ratios are intentional — not bugs (noise generators, raw oscillators,
    // S&H modules, waveguide feedback, distortion, etc. produce inherent discontinuities by design).
    const EXPECTED_CLICKY: &[&str] = &[
        "Noise Industrial",
        "Cave Soundscape",
        "Physical Resonance",
        "Ring Mod Mayhem",
        "Lead Screamer",
    ];

    // SAFETY: Setting env vars at test start before any parallel threads are running.
    unsafe {
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }

    let registry = create_registry();
    let presets = all_presets();

    let mut results: Vec<PresetResult> = Vec::with_capacity(presets.len());

    println!();
    println!(
        "╔══════════════════════════════════════════════════════════════════════════════════════════╗"
    );
    println!(
        "║  TONA PRESET PROFILING — {count} presets, {seconds:.1}s each, {sr} Hz stereo            ║",
        count = presets.len(),
        seconds = (RENDER_BLOCKS * BUFFER_SIZE) as f64 / (SAMPLE_RATE * CHANNELS as f64),
        sr = SAMPLE_RATE as u32,
    );
    println!(
        "╚══════════════════════════════════════════════════════════════════════════════════════════╝"
    );
    println!();
    let status_header = "Status";
    println!(
        "{:<30} │ {:>7} │ {:>7} │ {:>7} │ {:>5} │ {:>10} │ {:>7} │ {:>9} │ {}",
        "Preset",
        "Render",
        "RT Load",
        "Peak",
        "Clicks",
        "Complexity",
        "Samples",
        "Setup",
        status_header
    );
    println!("{}", "─".repeat(118));

    for preset in presets {
        // Clear global pool between presets to avoid cross-contamination
        audio_engine::buffer_pool::clear_global_pool();

        let result = profile_preset(preset, &registry);
        println!("{result}");
        results.push(result);
    }

    // ── Summary ──────────────────────────────────────────────────────────
    println!();
    println!("═══ SUMMARY ═══");
    println!();

    let total_presets = results.len();
    let silent_presets: Vec<_> = results
        .iter()
        .filter(|r| !r.produced_audio && r.node_count > 0)
        .collect();
    let nan_presets: Vec<_> = results.iter().filter(|r| r.has_nan_inf).collect();
    let clipping_presets: Vec<_> = results.iter().filter(|r| r.is_clipping).collect();
    let overloaded_presets: Vec<_> = results
        .iter()
        .filter(|r| r.rt_load_percent > RT_BUDGET_ERROR_PERCENT)
        .collect();
    let clicky_presets: Vec<_> = results
        .iter()
        .filter(|r| r.click_ratio > MAX_CLICK_RATIO)
        .collect();

    let avg_rt_load = results.iter().map(|r| r.rt_load_percent).sum::<f64>() / total_presets as f64;
    let max_rt_load = results
        .iter()
        .map(|r| r.rt_load_percent)
        .fold(0.0f64, f64::max);
    let max_rt_preset = results
        .iter()
        .max_by(|a, b| a.rt_load_percent.partial_cmp(&b.rt_load_percent).unwrap())
        .map_or("N/A", |r| r.name);

    let avg_load_ms =
        results.iter().map(|r| r.load_time_us).sum::<u128>() as f64 / total_presets as f64 / 1000.0;

    println!("Total presets tested: {total_presets}");
    println!("Average RT load:     {avg_rt_load:.1}%");
    println!("Max RT load:         {max_rt_load:.1}% ({max_rt_preset})");
    println!("Average load time:   {avg_load_ms:.1}ms");
    println!();

    if !silent_presets.is_empty() {
        println!(
            "⚠ SILENT presets ({count}): {names}",
            count = silent_presets.len(),
            names = silent_presets
                .iter()
                .map(|r| r.name)
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if !nan_presets.is_empty() {
        println!(
            "🔴 NaN/Inf presets ({count}): {names}",
            count = nan_presets.len(),
            names = nan_presets
                .iter()
                .map(|r| r.name)
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if !clipping_presets.is_empty() {
        println!(
            "🟡 Clipping presets ({count}): {names}",
            count = clipping_presets.len(),
            names = clipping_presets
                .iter()
                .map(|r| r.name)
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if !overloaded_presets.is_empty() {
        println!(
            "🔴 Overloaded presets ({count}): {names}",
            count = overloaded_presets.len(),
            names = overloaded_presets
                .iter()
                .map(|r| r.name)
                .collect::<Vec<_>>()
                .join(", ")
        );
    }

    let unexpected_clicky: Vec<_> = clicky_presets
        .iter()
        .filter(|r| !EXPECTED_CLICKY.contains(&r.name))
        .collect();
    if !unexpected_clicky.is_empty() {
        println!(
            "🟡 Unexpectedly clicky presets ({count}): {names}",
            count = unexpected_clicky.len(),
            names = unexpected_clicky
                .iter()
                .map(|r| format!("{} ({:.1}%)", r.name, r.click_ratio * 100.0))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if silent_presets.is_empty() && nan_presets.is_empty() && overloaded_presets.is_empty() {
        println!("✅ All presets produce audio, no NaN/Inf, all within RT budget.");
    }

    // ── Hard assertions ──────────────────────────────────────────────────

    assert!(
        nan_presets.is_empty(),
        "FATAL: {count} preset(s) produced NaN/Inf: {names}",
        count = nan_presets.len(),
        names = nan_presets
            .iter()
            .map(|r| r.name)
            .collect::<Vec<_>>()
            .join(", ")
    );

    // Silent presets are a hard failure — except known expected-silent ones
    let unexpected_silent: Vec<_> = silent_presets
        .iter()
        .filter(|r| !EXPECTED_SILENT.contains(&r.name))
        .collect();
    assert!(
        unexpected_silent.is_empty(),
        "FATAL: {count} preset(s) produced no audio unexpectedly: {names}",
        count = unexpected_silent.len(),
        names = unexpected_silent
            .iter()
            .map(|r| r.name)
            .collect::<Vec<_>>()
            .join(", ")
    );

    // Warn (but don't fail) for overloaded presets — this is a profiling test
    if !overloaded_presets.is_empty() {
        println!(
            "\n⚠ WARNING: {count} preset(s) exceed real-time budget. \
             These will cause audio glitches in production:\n  {names}",
            count = overloaded_presets.len(),
            names = overloaded_presets
                .iter()
                .map(|r| format!("{}: {:.1}%", r.name, r.rt_load_percent))
                .collect::<Vec<_>>()
                .join("\n  ")
        );
    }

    // Unexpected clicky presets are a hard failure — catches real smoothing/DSP bugs
    let unexpected_clicky: Vec<_> = clicky_presets
        .iter()
        .filter(|r| !EXPECTED_CLICKY.contains(&r.name))
        .collect();
    assert!(
        unexpected_clicky.is_empty(),
        "FATAL: {count} preset(s) have unexpected click ratios above {max:.0}%: {names}",
        count = unexpected_clicky.len(),
        max = MAX_CLICK_RATIO * 100.0,
        names = unexpected_clicky
            .iter()
            .map(|r| format!("{} ({:.1}%)", r.name, r.click_ratio * 100.0))
            .collect::<Vec<_>>()
            .join(", ")
    );
}
