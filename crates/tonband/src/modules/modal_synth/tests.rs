use alloc::vec::Vec;

use super::*;
use crate::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
};

/// Creates a test buffer pool with dynamic expansion explicitly enabled so
/// multi-second decay tests never depend on the process-global flag.
fn new_test_pool() -> AudioBufferPool {
    let mut pool = AudioBufferPool::new();
    pool.set_expansion_policy(true);
    pool
}

/// Helper: process one block with a `NoteOn` and return raw samples.
fn process_modal_with_note(node: &mut ModalSynthNode, frames: usize) -> Vec<f32> {
    let mut pool = new_test_pool();
    let context = ProcessContext::new(44100.0, 2, 0);

    let midi_events = alloc::vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    }];

    let audio_in = pool.get_audio_buffer_zeroed(frames, 2);
    let inputs_vec = alloc::vec![
        DataValue::Audio(audio_in),
        DataValue::Midi(crate::buffer_pool::PooledBuffer::new(midi_events)),
    ];
    let inputs = DataBatch::new(inputs_vec);
    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    outputs[0].as_audio().unwrap().as_raw().to_vec()
}

#[test]
fn test_modal_synth_produces_sound_on_midi() {
    let mut node = ModalSynthNode::default();
    let raw = process_modal_with_note(&mut node, 256);
    let max_amp = raw.iter().fold(0.0f32, |a, &s| a.max(s.abs()));
    assert!(
        max_amp > 0.0,
        "ModalSynth should produce sound after NoteOn. Max amp: {max_amp}"
    );
}

#[test]
fn test_modal_synth_silence_without_excitation() {
    let mut node = ModalSynthNode::default();
    let mut pool = new_test_pool();
    let context = ProcessContext::new(44100.0, 2, 0);
    let frames = 128;

    let audio_in = pool.get_audio_buffer_zeroed(frames, 2);
    let inputs = DataBatch::new(alloc::vec![DataValue::Audio(audio_in)]);
    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    let raw = outputs[0].as_audio().unwrap().as_raw();
    for &s in raw {
        assert!(
            s.abs() < 1e-10,
            "Should be silent without excitation, got {s}"
        );
    }
}

#[test]
fn test_modal_synth_material_changes_output() {
    let mut node_metal = ModalSynthNode {
        material: 0.0,
        ..ModalSynthNode::default()
    };
    let raw_metal = process_modal_with_note(&mut node_metal, 256);

    let mut node_wood = ModalSynthNode {
        material: 1.0,
        ..ModalSynthNode::default()
    };
    let raw_wood = process_modal_with_note(&mut node_wood, 256);

    let differs = raw_metal
        .iter()
        .zip(raw_wood.iter())
        .any(|(a, b)| (a - b).abs() > 1e-6);
    assert!(
        differs,
        "Different materials should produce different output"
    );
}

#[test]
fn test_modal_synth_damping_changes_output() {
    let mut node_short = ModalSynthNode {
        damping: 0.1,
        ..ModalSynthNode::default()
    };
    let raw_short = process_modal_with_note(&mut node_short, 256);

    let mut node_long = ModalSynthNode {
        damping: 0.9,
        ..ModalSynthNode::default()
    };
    let raw_long = process_modal_with_note(&mut node_long, 256);

    let differs = raw_short
        .iter()
        .zip(raw_long.iter())
        .any(|(a, b)| (a - b).abs() > 1e-6);
    assert!(differs, "Different damping should produce different output");
}

#[test]
fn test_modal_synth_brightness_changes_output() {
    let mut node_dark = ModalSynthNode {
        brightness: 0.0,
        ..ModalSynthNode::default()
    };
    let raw_dark = process_modal_with_note(&mut node_dark, 256);

    let mut node_bright = ModalSynthNode {
        brightness: 1.0,
        ..ModalSynthNode::default()
    };
    let raw_bright = process_modal_with_note(&mut node_bright, 256);

    let differs = raw_dark
        .iter()
        .zip(raw_bright.iter())
        .any(|(a, b)| (a - b).abs() > 1e-6);
    assert!(differs, "Brightness should affect the output");
}

#[test]
fn test_modal_synth_output_is_finite() {
    let mut node = ModalSynthNode::default();
    let raw = process_modal_with_note(&mut node, 128);
    for (i, &s) in raw.iter().enumerate() {
        assert!(s.is_finite(), "Sample at index {i} is not finite: {s}");
    }
}

#[test]
fn test_modal_synth_set_parameter_aliases() {
    let mut node = ModalSynthNode::default();
    node.set_parameter("num_modes", DataValue::Control(8.0));
    assert_eq!(node.num_modes, 8);

    node.set_parameter("pitch", DataValue::Control(880.0));
    assert!((node.freq - 880.0).abs() < 1e-5);

    node.set_parameter("decay", DataValue::Control(0.3));
    assert!((node.damping - 0.3).abs() < 1e-5);

    node.set_parameter("bright", DataValue::Control(0.9));
    assert!((node.brightness - 0.9).abs() < 1e-5);
}

#[test]
fn test_modal_synth_get_parameter_roundtrip() {
    let mut node = ModalSynthNode::default();
    let params: &[(&str, f32)] = &[
        ("pitch", 880.0),
        ("damp", 0.6),
        ("bright", 0.3),
        ("num_modes", 12.0),
    ];
    for &(name, value) in params {
        node.set_parameter(name, DataValue::Control(value));
        let got = node.get_parameter(name).expect("should return value");
        let got_f32 = got.as_control().expect("should be Control");
        assert!(
            (got_f32 - value).abs() < 1e-3,
            "get_parameter({name}) roundtrip: expected {value}, got {got_f32}"
        );
    }
    assert!(node.get_parameter("nonexistent").is_none());
}

#[test]
fn test_modal_synth_activate_preallocates() {
    let mut node = ModalSynthNode::default();
    assert_eq!(node.channels.len(), PREALLOC_CHANNELS);
    assert_eq!(node.poly_voices.len(), MAX_POLY_MODAL_VOICES);
    node.activate_impl(44100.0, 512);
    assert!(
        node.channels.len() >= PREALLOC_CHANNELS,
        "activate should maintain pre-allocated channels, got {}",
        node.channels.len()
    );
}

#[test]
fn test_modal_synth_all_materials_valid() {
    for mat_val in 0..4 {
        let mut node = ModalSynthNode {
            material: mat_val as f32,
            ..ModalSynthNode::default()
        };
        let raw = process_modal_with_note(&mut node, 128);
        let max_amp = raw.iter().fold(0.0f32, |a, &s| a.max(s.abs()));
        assert!(
            max_amp > 0.0,
            "Material {mat_val} should produce sound, max_amp: {max_amp}"
        );
    }
}

#[test]
fn test_material_preset_ratios_positive() {
    for mat in [
        Material::Metal,
        Material::Wood,
        Material::Glass,
        Material::Membrane,
    ] {
        let ratios = mat.mode_ratios();
        for (i, &r) in ratios.iter().enumerate() {
            assert!(
                r > 0.0,
                "Ratio for {mat:?} mode {i} should be positive, got {r}"
            );
        }
    }
}

#[test]
fn test_modal_synth_mix_zero_is_dry() {
    let mut node = ModalSynthNode {
        mix: 0.0,
        ..ModalSynthNode::default()
    };
    let mut pool = new_test_pool();
    let context = ProcessContext::new(44100.0, 1, 0);
    let frames = 64;

    let mut in_data = alloc::vec![0.0f32; frames];
    in_data[0] = 0.5;
    in_data[1] = -0.3;
    let audio_in = crate::graph::AudioBuffer::from_pooled(
        crate::buffer_pool::PooledBuffer::new(in_data.clone()),
        1,
    );
    let inputs = DataBatch::new(alloc::vec![DataValue::Audio(audio_in)]);
    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    let raw = outputs[0].as_audio().unwrap().as_raw();
    for (i, &s) in raw.iter().enumerate().take(frames) {
        assert!(
            (s - in_data[i]).abs() < 1e-6,
            "Mix=0: expected {}, got {s} at {i}",
            in_data[i]
        );
    }
}

#[test]
fn test_material_mode_ratios_are_ascending() {
    for mat in [
        Material::Metal,
        Material::Wood,
        Material::Glass,
        Material::Membrane,
    ] {
        let ratios = mat.mode_ratios();
        for i in 1..MAX_MODES {
            assert!(
                ratios[i] >= ratios[i - 1],
                "{mat:?} mode ratios not ascending: ratio[{i}]={} < ratio[{}]={}",
                ratios[i],
                i - 1,
                ratios[i - 1]
            );
        }
    }
}

#[test]
fn test_different_materials_produce_different_output() {
    let mut outputs = alloc::vec::Vec::new();
    for mat_val in 0..4 {
        let mut node = ModalSynthNode {
            material: mat_val as f32,
            ..ModalSynthNode::default()
        };
        let raw = process_modal_with_note(&mut node, 512);
        outputs.push(raw);
    }

    for i in 0..4 {
        for j in (i + 1)..4 {
            let diff_energy: f64 = outputs[i]
                .iter()
                .zip(outputs[j].iter())
                .map(|(&a, &b)| (f64::from(a) - f64::from(b)).powi(2))
                .sum();
            assert!(
                diff_energy > 0.001,
                "Material {i} and material {j} should produce different output, \
                 diff_energy={diff_energy:.6}"
            );
        }
    }
}

#[test]
fn test_modal_synth_output_decays_over_time() {
    let frames = 256;
    let mut node = ModalSynthNode::default();

    let _raw_block1 = process_modal_with_note(&mut node, frames);

    let mut pool = new_test_pool();
    let context = ProcessContext::new(44100.0, 2, 0);

    let mut block_energies = alloc::vec::Vec::new();
    for _ in 0..20 {
        let audio_in = pool.get_audio_buffer_zeroed(frames, 2);
        let empty_midi: alloc::vec::Vec<TimedMidiEvent> = alloc::vec![];
        let inputs_vec = alloc::vec![
            DataValue::Audio(audio_in),
            DataValue::Midi(crate::buffer_pool::PooledBuffer::new(empty_midi)),
        ];
        let inputs = DataBatch::new(inputs_vec);
        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let raw = outputs[0].as_audio().unwrap().as_raw().to_vec();
        let energy: f64 = raw.iter().map(|s| f64::from(*s).powi(2)).sum();
        block_energies.push(energy);
    }

    let early_energy = block_energies[0];
    let late_energy = block_energies[block_energies.len() - 1];

    assert!(
        late_energy < early_energy + 1e-6,
        "Modal output should decay over time with default damping: \
         early_energy={early_energy:.6}, late_energy={late_energy:.6}"
    );
}

#[test]
fn test_modal_synth_num_modes_clamped() {
    let mut node = ModalSynthNode::default();

    node.set_parameter("num_modes", DataValue::Control(100.0));
    assert!(
        node.num_modes <= MAX_MODES,
        "num_modes should be clamped to MAX_MODES ({MAX_MODES}), got {}",
        node.num_modes
    );

    node.set_parameter("num_modes", DataValue::Control(0.0));
    assert!(
        node.num_modes >= 1,
        "num_modes should be at least 1, got {}",
        node.num_modes
    );
}

#[test]
fn test_modal_synth_damping_affects_decay_rate() {
    let mut node_short_decay = ModalSynthNode {
        damping: 0.01,
        ..ModalSynthNode::default()
    };
    let raw_short = process_modal_with_note(&mut node_short_decay, 44_100);

    let mut node_long_decay = ModalSynthNode {
        damping: 0.99,
        ..ModalSynthNode::default()
    };
    let raw_long = process_modal_with_note(&mut node_long_decay, 44_100);

    let len = raw_short.len().min(raw_long.len());
    let half = len / 2;

    let late_energy_short: f64 = raw_short[half..len]
        .iter()
        .map(|s| f64::from(*s).powi(2))
        .sum();
    let late_energy_long: f64 = raw_long[half..len]
        .iter()
        .map(|s| f64::from(*s).powi(2))
        .sum();

    assert!(
        late_energy_short < late_energy_long + 0.01,
        "Low damping (short decay) should have less late energy than high \
         damping (long decay): short={late_energy_short:.6}, long={late_energy_long:.6}"
    );
}

#[test]
fn test_modal_mode_default_values() {
    let mode = ModalMode::default();
    assert_eq!(mode.y1, 0.0, "Default y1 should be 0");
    assert_eq!(mode.y2, 0.0, "Default y2 should be 0");
    assert_eq!(mode.ratio, 1.0, "Default ratio should be 1.0");
    assert_eq!(mode.amplitude, 1.0, "Default amplitude should be 1.0");
    assert_eq!(mode.decay_mult, 1.0, "Default decay_mult should be 1.0");
}

#[test]
fn test_modal_synth_stereo_phase_coherent() {
    let mut node = ModalSynthNode {
        material: 1.0,
        damping: 0.6,
        brightness: 0.8,
        ..ModalSynthNode::default()
    };
    let raw = process_modal_with_note(&mut node, 4096);
    let mut sum_lr = 0.0_f64;
    let mut sum_l2 = 0.0_f64;
    let mut sum_r2 = 0.0_f64;
    for &[l_raw, r_raw] in raw.as_chunks::<2>().0 {
        let l = f64::from(l_raw);
        let r = f64::from(r_raw);
        sum_lr += l * r;
        sum_l2 += l * l;
        sum_r2 += r * r;
    }
    let corr = sum_lr / (sum_l2 * sum_r2).sqrt().max(1e-12);
    assert!(
        corr > 0.85,
        "ModalSynth stereo channels must be phase-coherent (got corr={corr:.3})"
    );
}

#[test]
fn test_modal_synth_reset_clears_state() {
    const TEST_RESET_FRAMES: usize = 64;
    const TEST_MIDI_NOTE: u8 = 64;
    const TEST_MIDI_VELOCITY: f32 = 0.8;
    const TEST_EXCITATION_SAMPLES: usize = 32;
    const MIN_SIGNAL_THRESHOLD: f32 = 1e-4;

    let mut node = ModalSynthNode::default();
    let raw = process_modal_with_note(&mut node, TEST_RESET_FRAMES);
    assert!(raw.iter().any(|&s| s.abs() > MIN_SIGNAL_THRESHOLD));
    node.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: TEST_MIDI_NOTE,
            velocity: TEST_MIDI_VELOCITY,
        },
    });
    node.excitation_samples = TEST_EXCITATION_SAMPLES;
    assert!(
        node.channels[0]
            .modes
            .iter()
            .any(|m| m.y1 != 0.0 || m.y2 != 0.0)
    );

    node.reset();

    assert_eq!(node.freq, crate::constants::DEFAULT_REFERENCE_FREQUENCY);
    assert_eq!(node.excitation_samples, 0);
    assert_eq!(node.pending_midi.len(), 0);
    let mut expected_rng = fast_rands::StdRand::with_seed(u64::from(DEFAULT_RAND_SEED));
    assert_eq!(
        fast_rands::Rand::next(&mut node.rng),
        fast_rands::Rand::next(&mut expected_rng)
    );
    for ch in &node.channels {
        for m in &ch.modes {
            assert_eq!(m.y1, 0.0);
            assert_eq!(m.y2, 0.0);
        }
    }
}
