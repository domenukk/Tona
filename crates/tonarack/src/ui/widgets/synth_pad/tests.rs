//! Unit and acoustic fidelity tests for [`SynthCharacterPreset`] and [`SynthMorphPad`].

use super::*;
use crate::core::module::TonaRackModule;

#[test]
fn test_morph_cutoff_logarithmic_roundtrip() {
    assert!((cutoff_hz_from_norm_x(0.0) - MORPH_MIN_CUTOFF_HZ).abs() < 1e-3);
    assert!((cutoff_hz_from_norm_x(1.0) - MORPH_MAX_CUTOFF_HZ).abs() < 1e-1);
    for &norm in &[0.0_f32, 0.2, 0.5, 0.8, 1.0] {
        let hz = cutoff_hz_from_norm_x(norm);
        let back = norm_x_from_cutoff_hz(hz);
        assert!(
            (back - norm).abs() < 1e-4,
            "Expected norm {norm}, got {back} for {hz} Hz"
        );
    }
}

#[test]
fn test_presets_select_authentic_lowpass_filter_topologies() {
    for preset in SynthCharacterPreset::ALL {
        let ft = preset
            .parameters()
            .iter()
            .find_map(|&(name, val)| (name == "filter_type").then_some(val as u8))
            .expect("Every SynthCharacterPreset must specify filter_type");
        assert!(
            matches!(ft, 0 | 4 | 5 | 6 | 8),
            "Preset {preset:?} must use a low-pass filter topology (0, 4, 5, 6, or 8), got {ft}"
        );
    }
}

#[test]
fn test_morph_response_curve_bars_and_topology_readout() {
    let low_bar = compute_morph_response_bar_height(0, 0.5, 0.6, 8);
    let cutoff_bar = compute_morph_response_bar_height(8, 0.5, 0.6, 8);
    let high_bar = compute_morph_response_bar_height(15, 0.5, 0.6, 8);
    assert!(
        cutoff_bar > low_bar && low_bar > high_bar,
        "Diode LP response curve must peak at cutoff ({cutoff_bar:.3}) > passband ({low_bar:.3}) > stopband ({high_bar:.3})"
    );
    let readout = format_morph_readout_with_topology(filter_topology_short_label(8), 1450.0, 0.32);
    assert_eq!(readout, "Diode · 1.5 kHz · Q 0.32");
}

#[test]
fn test_synth_patch_buttons_and_morph_pad_bidirectional_sync() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .add_message::<AppEvent>()
        .add_plugins(SynthPadPlugin);

    let node_id = NodeId::new();
    let root = app
        .world_mut()
        .spawn((
            Node::default(),
            node_id,
            Transform::default(),
            GlobalTransform::default(),
        ))
        .id();

    let synth_mod = crate::modules::synth::SynthModule::default();
    let mut commands = app.world_mut().commands();
    synth_mod.build_ui(&mut commands, root);
    app.update();

    // Verify 16 frequency-response bars were spawned inside SynthMorphPad
    let bar_count = app
        .world_mut()
        .query::<&SynthMorphResponseBar>()
        .iter(app.world())
        .count();
    assert_eq!(bar_count, MORPH_RESPONSE_BAR_COUNT);

    // 1. Tap the [Acid] character preset pill
    let acid_btn = app
        .world_mut()
        .query::<(Entity, &SynthPatchButton)>()
        .iter(app.world())
        .find_map(|(e, b)| (b.preset == SynthCharacterPreset::Acid).then_some(e))
        .expect("Acid SynthPatchButton must exist on SynthModule");
    *app.world_mut().get_mut::<Interaction>(acid_btn).unwrap() = Interaction::Pressed;
    app.update();
    *app.world_mut().get_mut::<Interaction>(acid_btn).unwrap() = Interaction::None;
    app.update();

    let cutoff_val = app
        .world_mut()
        .query::<&Knob>()
        .iter(app.world())
        .find_map(|k| (k.param_name == "cutoff").then_some(k.value))
        .expect("cutoff knob exists");
    assert!(
        (cutoff_val - 1450.0).abs() < 1e-3,
        "Acid preset must set cutoff knob to 1450 Hz, got {cutoff_val}"
    );

    let pad = app
        .world_mut()
        .query::<&SynthMorphPad>()
        .single(app.world())
        .expect("SynthMorphPad exists");
    let expected_nx = norm_x_from_cutoff_hz(1450.0);
    assert!(
        (pad.norm_x - expected_nx).abs() < 1e-2,
        "SynthMorphPad norm_x ({}) must sync from Acid cutoff knob ({expected_nx})",
        pad.norm_x
    );
    assert_eq!(
        pad.filter_type, 8,
        "Acid preset must set SynthMorphPad filter_type to 8 (Diode)"
    );

    // 2. Touch/press the 2D XY Morph Pad at Bevy 0.20 center-origin (0.25, -0.25)
    //    -> norm_x = 0.75, norm_y = 0.75
    let pad_ent = app
        .world_mut()
        .query_filtered::<Entity, With<SynthMorphPad>>()
        .single(app.world())
        .expect("SynthMorphPad entity");
    app.world_mut()
        .get_mut::<RelativeCursorPosition>(pad_ent)
        .expect("RelativeCursorPosition exists")
        .normalized = Some(Vec2::new(0.25, -0.25));
    *app.world_mut()
        .get_mut::<Interaction>(pad_ent)
        .expect("Interaction exists") = Interaction::Pressed;
    app.update();

    let expected_cutoff = cutoff_hz_from_norm_x(0.75);
    let expected_res = 0.75 * MORPH_MAX_RESONANCE;
    let updated_cutoff = app
        .world_mut()
        .query::<&Knob>()
        .iter(app.world())
        .find_map(|k| (k.param_name == "cutoff").then_some(k.value))
        .expect("cutoff knob");
    let updated_res = app
        .world_mut()
        .query::<&Knob>()
        .iter(app.world())
        .find_map(|k| (k.param_name == "resonance").then_some(k.value))
        .expect("resonance knob");
    assert!(
        (updated_cutoff - expected_cutoff).abs() < 1.0,
        "XY Morph Pad drag must update cutoff knob to {expected_cutoff}, got {updated_cutoff}"
    );
    assert!(
        (updated_res - expected_res).abs() < 1e-3,
        "XY Morph Pad drag must update resonance knob to {expected_res}, got {updated_res}"
    );
}

#[test]
fn test_normalized_cursor_to_pad_uv_maps_bevy_center_origin_full_range() {
    // Left edge (-0.5) -> 0.0, center (0.0) -> 0.5, right edge (+0.5) -> 1.0
    // Top edge (-0.5) -> 1.0, center (0.0) -> 0.5, bottom edge (+0.5) -> 0.0
    let (u_left, v_bottom) = normalized_cursor_to_pad_uv(Vec2::new(-0.5, 0.5));
    assert!((u_left - 0.0).abs() < 1e-6);
    assert!((v_bottom - 0.0).abs() < 1e-6);

    let (u_center, v_center) = normalized_cursor_to_pad_uv(Vec2::ZERO);
    assert!((u_center - 0.5).abs() < 1e-6);
    assert!((v_center - 0.5).abs() < 1e-6);

    let (u_right, v_top) = normalized_cursor_to_pad_uv(Vec2::new(0.5, -0.5));
    assert!((u_right - 1.0).abs() < 1e-6);
    assert!((v_top - 1.0).abs() < 1e-6);

    let (u_lt, v_lt) = normalized_cursor_to_pad_uv(Vec2::new(-0.5, -0.5));
    assert!((u_lt - 0.0).abs() < 1e-6);
    assert!((v_lt - 1.0).abs() < 1e-6);

    let (u_rb, v_rb) = normalized_cursor_to_pad_uv(Vec2::new(0.5, 0.5));
    assert!((u_rb - 1.0).abs() < 1e-6);
    assert!((v_rb - 0.0).abs() < 1e-6);

    // Out-of-bounds positions clamp to [0.0, 1.0].
    let (u_min, v_min) = normalized_cursor_to_pad_uv(Vec2::new(-1.2, 1.2));
    assert_eq!((u_min, v_min), (0.0, 0.0));
    let (u_max, v_max) = normalized_cursor_to_pad_uv(Vec2::new(1.2, -1.2));
    assert_eq!((u_max, v_max), (1.0, 1.0));
}

#[test]
fn test_synth_morph_pad_full_range_reachability_and_event_deduplication() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .add_message::<AppEvent>()
        .add_plugins(SynthPadPlugin);

    let node_id = NodeId::new();
    let root = app
        .world_mut()
        .spawn((
            Node::default(),
            node_id,
            Transform::default(),
            GlobalTransform::default(),
        ))
        .id();

    let synth_mod = crate::modules::synth::SynthModule::default();
    let mut commands = app.world_mut().commands();
    synth_mod.build_ui(&mut commands, root);
    app.update();

    let pad_ent = app
        .world_mut()
        .query_filtered::<Entity, With<SynthMorphPad>>()
        .single(app.world())
        .expect("SynthMorphPad entity");

    // 1. Bottom-left (-0.5, +0.5) must reach minimum cutoff (80 Hz) and minimum resonance (0.0).
    app.world_mut()
        .get_mut::<RelativeCursorPosition>(pad_ent)
        .expect("RelativeCursorPosition")
        .normalized = Some(Vec2::new(-0.5, 0.5));
    *app.world_mut()
        .get_mut::<Interaction>(pad_ent)
        .expect("Interaction") = Interaction::Pressed;
    app.update();

    let min_cutoff = app
        .world_mut()
        .query::<&Knob>()
        .iter(app.world())
        .find_map(|k| (k.param_name == "cutoff").then_some(k.value))
        .expect("cutoff knob");
    let min_res = app
        .world_mut()
        .query::<&Knob>()
        .iter(app.world())
        .find_map(|k| (k.param_name == "resonance").then_some(k.value))
        .expect("resonance knob");
    assert!(
        (min_cutoff - MORPH_MIN_CUTOFF_HZ).abs() < 0.5,
        "Left edge (-0.5) must reach {MORPH_MIN_CUTOFF_HZ} Hz, got {min_cutoff}"
    );
    assert!(
        min_res.abs() < 1e-4,
        "Bottom edge (+0.5) must reach 0.0 resonance, got {min_res}"
    );

    let emitted_after_press = app
        .world_mut()
        .resource_mut::<Messages<AppEvent>>()
        .drain()
        .count();
    assert_eq!(
        emitted_after_press, 3,
        "First press must emit cutoff, resonance, and timbre ParameterChange events"
    );

    // 2. Holding still at the exact same coordinates must NOT emit redundant ParameterChange events.
    app.update();
    let emitted_while_stationary = app
        .world_mut()
        .resource_mut::<Messages<AppEvent>>()
        .drain()
        .count();
    assert_eq!(
        emitted_while_stationary, 0,
        "Stationary press must not re-emit redundant ParameterChange events"
    );

    // 3. Top-right (+0.5, -0.5) must reach maximum cutoff (16 kHz) and maximum resonance.
    app.world_mut()
        .get_mut::<RelativeCursorPosition>(pad_ent)
        .expect("RelativeCursorPosition")
        .normalized = Some(Vec2::new(0.5, -0.5));
    app.update();

    let max_cutoff = app
        .world_mut()
        .query::<&Knob>()
        .iter(app.world())
        .find_map(|k| (k.param_name == "cutoff").then_some(k.value))
        .expect("cutoff knob");
    let max_res = app
        .world_mut()
        .query::<&Knob>()
        .iter(app.world())
        .find_map(|k| (k.param_name == "resonance").then_some(k.value))
        .expect("resonance knob");
    assert!(
        (max_cutoff - MORPH_MAX_CUTOFF_HZ).abs() < 1.0,
        "Right edge (+0.5) must reach {MORPH_MAX_CUTOFF_HZ} Hz, got {max_cutoff}"
    );
    assert!(
        (max_res - MORPH_MAX_RESONANCE).abs() < 1e-3,
        "Top edge (-0.5) must reach {MORPH_MAX_RESONANCE} resonance, got {max_res}"
    );

    let emitted_after_move = app
        .world_mut()
        .resource_mut::<Messages<AppEvent>>()
        .drain()
        .count();
    assert_eq!(
        emitted_after_move, 3,
        "Moving to a new UV coordinate must emit cutoff, resonance, and timbre ParameterChange events"
    );
}

fn render_node_preset_excerpt(
    node: &mut dyn audio_engine::graph::GraphNode,
    preset: SynthCharacterPreset,
    notes: &[u8],
    hold_blocks: usize,
    release_blocks: usize,
) -> Vec<f32> {
    use audio_engine::graph::{
        AudioBufferPool, DataBatch, DataValue, GraphMessage, ProcessContext,
    };

    let sample_rate = 48_000.0;
    let frames = 256;
    let channels = 2;
    node.activate(sample_rate, frames);
    for &(name, val) in preset.parameters() {
        node.set_parameter(name, DataValue::Control(val));
    }

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(sample_rate as f32, channels, u64::MAX);

    let on_events: Vec<TimedMidiEvent> = notes
        .iter()
        .map(|&note| TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 0.85,
            },
        })
        .collect();
    node.handle_message(GraphMessage::MidiEvent(on_events));

    let num_inputs = node.definition().inputs.len();
    let mut out_samples = Vec::with_capacity((hold_blocks + release_blocks) * frames * channels);

    for block_idx in 0..(hold_blocks + release_blocks) {
        if block_idx == hold_blocks {
            let off_events: Vec<TimedMidiEvent> = notes
                .iter()
                .map(|&note| TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOff {
                        channel: 0,
                        note,
                        velocity: 0.0,
                    },
                })
                .collect();
            node.handle_message(GraphMessage::MidiEvent(off_events));
        }

        let mut inputs = Vec::with_capacity(num_inputs);
        for (port_idx, port_def) in node.definition().inputs.iter().enumerate() {
            if port_idx == 0 {
                inputs.push(DataValue::Midi(pool.get_midi_buffer()));
            } else if let Some(val) = node.get_parameter(&port_def.name) {
                inputs.push(val);
            } else {
                inputs.push(DataValue::Control(0.0));
            }
        }
        let mut batch = node.process_buffer(DataBatch::new(inputs), frames, &mut pool, &context);
        if !batch.is_empty()
            && let DataValue::Audio(buf) = batch.remove(0)
        {
            out_samples.extend_from_slice(buf.as_raw());
            pool.return_audio_buffer(buf);
        }
        batch.clear(&mut pool);
    }

    out_samples
}

#[test]
fn test_all_synth_character_presets_acoustic_fidelity_and_zero_clicks() {
    let mut showcase_pcm: Vec<f32> = Vec::new();

    for preset in SynthCharacterPreset::ALL {
        let notes: &[u8] = match preset {
            SynthCharacterPreset::Acid => &[36, 48, 55],
            SynthCharacterPreset::Reese => &[36, 48, 58],
            SynthCharacterPreset::Pluck
            | SynthCharacterPreset::Pad
            | SynthCharacterPreset::Lead => &[60, 63, 67, 70],
        };

        let mut synth_node = crate::modules::synth::SynthNode::new(12);
        let synth_pcm = render_node_preset_excerpt(&mut synth_node, preset, notes, 150, 10);

        let mut poly_node = crate::modules::poly_synth::PolySynthNode::new(16);
        let poly_pcm = render_node_preset_excerpt(&mut poly_node, preset, notes, 150, 10);

        for (engine_label, pcm) in [("Synth", &synth_pcm), ("PolySynth", &poly_pcm)] {
            assert_ne!(pcm.len(), 0);
            let mut sum_sq = 0.0_f64;
            let mut sum_dc = 0.0_f64;
            let mut peak = 0.0_f32;
            let mut max_step = 0.0_f32;

            for (idx, &s) in pcm.iter().enumerate() {
                assert!(
                    s.is_finite(),
                    "{engine_label} {:?} produced non-finite sample at {idx}",
                    preset
                );
                sum_sq += f64::from(s) * f64::from(s);
                sum_dc += f64::from(s);
                peak = peak.max(s.abs());
                if idx >= 2 {
                    let step = (s - pcm[idx - 2]).abs();
                    max_step = max_step.max(step);
                }
            }

            let rms = (sum_sq / pcm.len() as f64).sqrt() as f32;
            let dc = (sum_dc / pcm.len() as f64).abs() as f32;
            assert!(
                rms > 0.015 && peak < 1.05,
                "{engine_label} {:?} must have healthy audible RMS ({rms:.4}) and unclipped peak ({peak:.4})",
                preset
            );
            assert!(
                dc < 0.02,
                "{engine_label} {:?} must have minimal DC offset, got {dc:.5}",
                preset
            );
            assert!(
                max_step < 0.45,
                "{engine_label} {:?} must be free of discontinuities/clicks, max_step={max_step:.4}",
                preset
            );
        }

        let seg_frames = synth_pcm.len() / 2;
        let fade_frames = 256.min(seg_frames / 4);
        for frame_idx in 0..seg_frames {
            let fade_in = if frame_idx < fade_frames {
                frame_idx as f32 / fade_frames as f32
            } else {
                1.0
            };
            let rem = seg_frames - 1 - frame_idx;
            let fade_out = if rem < fade_frames {
                rem as f32 / fade_frames as f32
            } else {
                1.0
            };
            let env = fade_in * fade_out;
            let l = (synth_pcm[frame_idx * 2] * 0.45 + poly_pcm[frame_idx * 2] * 0.55) * env;
            let r =
                (synth_pcm[frame_idx * 2 + 1] * 0.45 + poly_pcm[frame_idx * 2 + 1] * 0.55) * env;
            showcase_pcm.push(l.clamp(-0.95, 0.95));
            showcase_pcm.push(r.clamp(-0.95, 0.95));
        }
    }

    let wav_path = std::env::temp_dir().join(format!(
        "tona_synth_presets_showcase_{}.wav",
        std::process::id()
    ));
    match std::fs::File::create(&wav_path) {
        Ok(file) => {
            match audio_engine::io::WavWriter::new(
                file,
                48_000,
                2,
                audio_engine::io::DitherType::None,
                audio_engine::io::BitDepth::Pcm16,
            ) {
                Ok(mut writer) => {
                    if let Err(e) = writer.write_samples(&showcase_pcm) {
                        bevy::log::warn!("Failed to write showcase WAV samples: {e:?}");
                    }
                    if let Err(e) = writer.finalize() {
                        bevy::log::warn!("Failed to finalize showcase WAV: {e:?}");
                    }
                }
                Err(e) => bevy::log::warn!("Failed to init WavWriter: {e:?}"),
            }
            if let Err(e) = std::fs::remove_file(&wav_path) {
                bevy::log::warn!(
                    "Failed to remove temporary showcase WAV {}: {e}",
                    wav_path.display()
                );
            }
        }
        Err(e) => bevy::log::warn!("Failed to create showcase WAV file: {e}"),
    }
}
