//! Full 43-preset acoustic, `NaN`/`Inf`, clipping, DC-offset, and sample-step glitch audit for `TonaRack` (`tonarack`).

use std::sync::Arc;

use audio_engine::{
    events::{MidiEvent, TimedMidiEvent},
    graph::GraphMessage,
    offline_renderer::OfflineRenderContext,
};
use tonarack::{
    audio::{
        backend::AudioCommand,
        graph::NodeId,
        persistence::export::{extract_export_data, rehydrate_graph_from_export_data},
    },
    core::{data_model::GlobalSettings, module::ModuleRegistry},
    register_default_modules,
    ui::library::{Preset, sanitize_connections, validate_preset_state},
};

const SAMPLE_RATE_HZ: f64 = 48_000.0;
const CHANNELS: usize = 2;
const RENDER_DURATION_SECS: f64 = 2.0;
const EXPECTED_NON_EMPTY_PRESETS: usize = 43;
const HARD_PEAK_CEILING_LINEAR: f32 = 1.05;
const MAX_ALLOWED_DC_OFFSET: f32 = 0.15;

#[derive(Debug)]
struct PresetAudioMetrics {
    name: &'static str,
    peak: f32,
    rms: f32,
    dc_l: f32,
    dc_r: f32,
    clipped_samples: usize,
    max_step_jump: f32,
    large_jumps: usize,
}

fn render_preset_stereo(preset: Preset, registry: &ModuleRegistry) -> PresetAudioMetrics {
    let mut state = preset.build_state(registry);
    sanitize_connections(&mut state);
    if !state.wires.is_empty() {
        validate_preset_state(&state, registry)
            .unwrap_or_else(|e| panic!("Preset '{}' failed validation: {e}", preset.name()));
    }

    let mut renderer = OfflineRenderContext::new(SAMPLE_RATE_HZ, CHANNELS);
    let sender = renderer.command_sender();
    let export_data = extract_export_data(&state, registry);
    let master_node = rehydrate_graph_from_export_data(&export_data, registry, &sender);

    let bpm = state
        .get_global::<GlobalSettings>()
        .map_or(120.0, |g| g.bpm);
    sender
        .send(AudioCommand::SetTransportTempo(bpm))
        .expect("set tempo");

    let mut keyboard_targets = Vec::new();
    for (&uuid, node_data) in &state.nodes {
        let mod_name = node_data.state.module_name();
        if matches!(
            mod_name,
            "Poly Synth"
                | "Synth"
                | "Note to Freq"
                | "Midi Input"
                | "Keyboard Input"
                | "Wavetable"
                | "FM Synth"
                | "Modal Synth"
                | "Additive Synth"
                | "Sampler"
                | "Drum Machine"
        ) {
            keyboard_targets.push(uuid);
        }
        if let Some(seq_state) = node_data
            .state
            .as_any()
            .downcast_ref::<audio_engine::data_model::SequencerState>()
        {
            sender
                .send(AudioCommand::SendNodeMessage(
                    NodeId(uuid).into(),
                    GraphMessage::Custom(Arc::new(seq_state.clone())),
                ))
                .expect("hydrate sequencer state");
        }
        if let Some(synth_state) = node_data
            .state
            .as_any()
            .downcast_ref::<tonarack::modules::synth::SynthState>()
        {
            sender
                .send(AudioCommand::SendNodeMessage(
                    NodeId(uuid).into(),
                    GraphMessage::Custom(Arc::new(synth_state.clone())),
                ))
                .expect("hydrate synth state");
        }
        if let Some(ps_state) = node_data
            .state
            .as_any()
            .downcast_ref::<tonarack::modules::poly_synth::PolySynthState>()
        {
            sender
                .send(AudioCommand::SendNodeMessage(
                    NodeId(uuid).into(),
                    GraphMessage::Custom(Arc::new(ps_state.clone())),
                ))
                .expect("hydrate poly synth state");
        }
    }

    sender
        .send(AudioCommand::SetTransportPlaying(true))
        .expect("start transport");
    sender
        .send(AudioCommand::SetMasterOutput(master_node.map(Into::into)))
        .expect("set master output");

    // Trigger an audition C4 chord/note on MIDI-accepting nodes after 1 warmup block so
    // keyboard-played patches are audited under live voice excitation as well.
    let mut pcm = Vec::with_capacity((SAMPLE_RATE_HZ as usize) * CHANNELS * 2);
    pcm.extend_from_slice(&renderer.render(0.05, |_| {}));
    for &uuid in &keyboard_targets {
        sender
            .send(AudioCommand::SendNodeMessage(
                NodeId(uuid).into(),
                GraphMessage::MidiEvent(vec![TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: 60,
                        velocity: 0.80,
                    },
                }]),
            ))
            .expect("send audition NoteOn");
    }
    pcm.extend_from_slice(&renderer.render(1.25, |_| {}));
    for &uuid in &keyboard_targets {
        sender
            .send(AudioCommand::SendNodeMessage(
                NodeId(uuid).into(),
                GraphMessage::MidiEvent(vec![TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOff {
                        channel: 0,
                        note: 60,
                        velocity: 0.0,
                    },
                }]),
            ))
            .expect("send audition NoteOff");
    }
    pcm.extend_from_slice(&renderer.render(RENDER_DURATION_SECS - 1.30, |_| {}));

    assert!(
        !pcm.is_empty(),
        "Preset '{}' produced 0 samples",
        preset.name()
    );
    let mut peak = 0.0_f32;
    let mut sum_sq = 0.0_f64;
    let mut sum_l = 0.0_f64;
    let mut sum_r = 0.0_f64;
    let mut clipped_samples = 0_usize;
    let mut max_step_jump = 0.0_f32;
    let mut large_jumps = 0_usize;
    let frames = pcm.len() / 2;

    for i in 0..frames {
        let l = pcm[i * 2];
        let r = pcm[i * 2 + 1];
        assert!(
            l.is_finite() && r.is_finite(),
            "Preset '{}' emitted non-finite sample at frame {i}: L={l}, R={r}",
            preset.name()
        );
        peak = peak.max(l.abs()).max(r.abs());
        sum_sq += f64::from(l) * f64::from(l) + f64::from(r) * f64::from(r);
        sum_l += f64::from(l);
        sum_r += f64::from(r);
        if l.abs() > HARD_PEAK_CEILING_LINEAR || r.abs() > HARD_PEAK_CEILING_LINEAR {
            clipped_samples += 1;
        }
        if i > 0 {
            let dl = (l - pcm[(i - 1) * 2]).abs();
            let dr = (r - pcm[(i - 1) * 2 + 1]).abs();
            let step = dl.max(dr);
            max_step_jump = max_step_jump.max(step);
            if step > 0.85 {
                large_jumps += 1;
            }
        }
    }

    let rms = ((sum_sq / (pcm.len() as f64)).sqrt()) as f32;
    let dc_l = (sum_l / (frames as f64)) as f32;
    let dc_r = (sum_r / (frames as f64)) as f32;

    PresetAudioMetrics {
        name: preset.name(),
        peak,
        rms,
        dc_l,
        dc_r,
        clipped_samples,
        max_step_jump,
        large_jumps,
    }
}

#[test]
fn test_all_43_presets_finite_unclipped_and_glitch_free() {
    let mut registry = ModuleRegistry::default();
    register_default_modules(&mut registry);

    let presets: Vec<Preset> = Preset::ALL_PRESETS
        .iter()
        .copied()
        .filter(|p| *p != Preset::Empty)
        .collect();
    assert_eq!(presets.len(), EXPECTED_NON_EMPTY_PRESETS);

    let mut violations = Vec::new();
    for preset in presets {
        let m = render_preset_stereo(preset, &registry);
        println!(
            "  [{:<26}] peak={:.4} rms={:.5} dc=({:+.4},{:+.4}) clip={} max_jump={:.4} jumps>0.85={}",
            m.name,
            m.peak,
            m.rms,
            m.dc_l,
            m.dc_r,
            m.clipped_samples,
            m.max_step_jump,
            m.large_jumps
        );
        if m.rms < 0.005 {
            violations.push(format!(
                "{}: silent or too quiet (rms={:.5})",
                m.name, m.rms
            ));
        }
        if m.clipped_samples > 0 {
            violations.push(format!(
                "{}: {} samples exceeded {:.2} ceiling (peak={:.4})",
                m.name, m.clipped_samples, HARD_PEAK_CEILING_LINEAR, m.peak
            ));
        }
        if m.large_jumps > 0 {
            violations.push(format!(
                "{}: {} sample-step discontinuities > 0.85 (max_jump={:.4})",
                m.name, m.large_jumps, m.max_step_jump
            ));
        }
        if m.dc_l.abs() > MAX_ALLOWED_DC_OFFSET || m.dc_r.abs() > MAX_ALLOWED_DC_OFFSET {
            violations.push(format!(
                "{}: excessive DC offset L={:+.4} R={:+.4}",
                m.name, m.dc_l, m.dc_r
            ));
        }
    }

    assert!(
        violations.is_empty(),
        "Preset audio audit violations:\n{}",
        violations.join("\n")
    );
}
