use alloc::{sync::Arc, vec::Vec};

use super::*;
use crate::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext},
};

const TEST_SR_HZ: f32 = 44_100.0;
const TEST_BLOCK_FRAMES: usize = 256;
const AUDIBLE_PEAK_MIN: f32 = 0.05;
const LOADED_SAMPLE_LEN: usize = 512;

fn note_on_batch(pool: &mut AudioBufferPool, note: u8) -> DataBatch {
    let mut midi = pool.get_midi_buffer();
    midi.push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note,
            velocity: 1.0,
        },
    });
    let mut inputs = DataBatch::default();
    inputs.push(DataValue::Midi(midi));
    inputs
}

fn load_msg(
    note: u8,
    data: Vec<f32>,
    sample_rate: Option<f32>,
    channels: Option<usize>,
) -> GraphMessage {
    GraphMessage::LoadSample {
        note,
        data: Arc::new(data),
        sample_rate,
        channels,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    }
}

#[test]
fn test_drum_machine_empty_sentinel_clears_sample_and_falls_back_to_synth() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut dm = DrumMachineNode::new();
    dm.activate_impl(f64::from(TEST_SR_HZ), TEST_BLOCK_FRAMES);

    let orig_vel_to_decay = 0.65_f32;
    let orig_lp_cutoff = 9_500.0_f32;
    dm.pad_articulations[PAD_IDX_KICK].vel_to_decay = orig_vel_to_decay;
    dm.pad_articulations[PAD_IDX_KICK].base_lp_cutoff_hz = orig_lp_cutoff;

    dm.handle_message_impl(load_msg(
        NOTE_KICK,
        alloc::vec![0.3_f32; LOADED_SAMPLE_LEN],
        Some(48_000.0),
        Some(1),
    ));
    dm.handle_message_impl(load_msg(
        NOTE_SNARE,
        alloc::vec![0.4_f32; LOADED_SAMPLE_LEN],
        Some(48_000.0),
        Some(1),
    ));
    assert!(dm.samples.contains_key(&NOTE_KICK));
    assert!(dm.samples.contains_key(&NOTE_SNARE));

    // Send empty-sentinel clear message (e.g. App::load_samples for a streaming pad).
    dm.handle_message_impl(load_msg(NOTE_KICK, Vec::new(), None, None));

    assert!(
        !dm.samples.contains_key(&NOTE_KICK),
        "empty sentinel must remove note from samples map instead of storing empty Arc"
    );
    assert!(
        dm.samples.contains_key(&NOTE_SNARE),
        "empty sentinel for kick must preserve sibling snare sample"
    );
    assert_eq!(dm.pad_articulations[PAD_IDX_KICK].sample_rate, 0.0);
    assert_eq!(
        dm.pad_articulations[PAD_IDX_KICK].vel_to_decay, orig_vel_to_decay,
        "clearing sample must preserve unrelated pad articulation params"
    );
    assert_eq!(
        dm.pad_articulations[PAD_IDX_KICK].base_lp_cutoff_hz,
        orig_lp_cutoff
    );

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(TEST_SR_HZ, 2, 0);
    let inputs = note_on_batch(&mut pool, NOTE_KICK);
    let out = dm.process_buffer(inputs, TEST_BLOCK_FRAMES, &mut pool, &ctx);
    let Some(DataValue::Audio(buf)) = out.get(0) else {
        panic!("Expected audio output from DrumMachineNode");
    };
    let peak = buf
        .as_raw()
        .iter()
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak > AUDIBLE_PEAK_MIN,
        "cleared pad must fall back to audible drum synthesis, got peak={peak}"
    );
    out.return_to_pool(&mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_drum_machine_rejects_zero_channels_and_incomplete_stereo_and_bad_sr() {
    let mut dm = DrumMachineNode::new();
    dm.activate_impl(f64::from(TEST_SR_HZ), TEST_BLOCK_FRAMES);

    dm.handle_message_impl(load_msg(
        NOTE_SNARE,
        alloc::vec![0.4_f32; LOADED_SAMPLE_LEN],
        Some(48_000.0),
        Some(1),
    ));
    dm.handle_message_impl(load_msg(
        NOTE_KICK,
        alloc::vec![0.5_f32; LOADED_SAMPLE_LEN],
        Some(44_100.0),
        Some(1),
    ));

    // Invalid channels = Some(0) must clear NOTE_KICK cleanly without panicking or affecting snare.
    dm.handle_message_impl(load_msg(
        NOTE_KICK,
        alloc::vec![0.5_f32; LOADED_SAMPLE_LEN],
        Some(44_100.0),
        Some(0),
    ));
    assert!(
        !dm.samples.contains_key(&NOTE_KICK),
        "channels=Some(0) must be rejected and not inserted"
    );
    assert!(dm.samples.contains_key(&NOTE_SNARE));

    // Truncated stereo buffer (`len = 1 < 2`) yields 0 complete frames: must not insert empty Arc.
    dm.handle_message_impl(load_msg(
        NOTE_KICK,
        alloc::vec![0.5_f32],
        Some(44_100.0),
        Some(2),
    ));
    assert!(
        !dm.samples.contains_key(&NOTE_KICK),
        "truncated multi-channel buffer with 0 complete frames must not insert empty Arc"
    );

    // Invalid sample_rate (NaN, +Inf, -Inf, negative, 0) must normalize to 0.0 (engine rate).
    for bad_sr in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -44_100.0, 0.0] {
        dm.handle_message_impl(load_msg(
            NOTE_KICK,
            alloc::vec![0.25_f32; 64],
            Some(bad_sr),
            Some(1),
        ));
        assert_eq!(
            dm.pad_articulations[PAD_IDX_KICK].sample_rate, 0.0,
            "bad sample_rate {bad_sr:?} must normalize to 0.0 fallback"
        );
    }
}

#[test]
fn test_drum_machine_stereo_load_sample_zero_copy_and_preallocated() {
    const STEREO_FRAMES: usize = 256;

    let mut dm = DrumMachineNode::new();
    dm.activate_impl(f64::from(TEST_SR_HZ), TEST_BLOCK_FRAMES);
    let initial_cap = dm.samples.capacity();
    assert!(
        initial_cap >= 16,
        "DrumMachineNode::samples must be pre-reserved to avoid RT alloc on LoadSample (got cap={initial_cap})"
    );

    let mut interleaved = Vec::with_capacity(STEREO_FRAMES * 2);
    for _ in 0..STEREO_FRAMES {
        interleaved.push(0.8_f32);
        interleaved.push(0.2_f32);
    }
    let arc = Arc::new(interleaved);
    dm.handle_message_impl(GraphMessage::LoadSample {
        note: NOTE_KICK,
        data: Arc::clone(&arc),
        sample_rate: Some(TEST_SR_HZ),
        channels: Some(2),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    let stored = dm
        .samples
        .get(&NOTE_KICK)
        .expect("stereo sample must be stored");
    assert!(
        Arc::ptr_eq(stored, &arc),
        "LoadSample with channels=2 must store caller Arc zero-copy without allocating a downmix Vec"
    );
}

#[test]
fn test_drum_machine_stereo_load_sample_render_parity_and_rt_zero_alloc() {
    use crate::graph::{AudioBufferPool, DataBatch, GraphNode, ProcessContext};

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut dm = DrumMachineNode::new();
    dm.activate_impl(f64::from(TEST_SR_HZ), TEST_BLOCK_FRAMES);

    // Load all 16 GM pads inside RealTimeGuard proving pre-reserved map needs 0 allocations.
    let stereo_payload: Arc<Vec<f32>> = Arc::new(
        (0..1024)
            .flat_map(|_| [0.8_f32, 0.2_f32])
            .collect::<Vec<f32>>(),
    );
    let mono_ref_payload: Arc<Vec<f32>> = Arc::new(alloc::vec![0.5_f32; 1024]);
    let pad_notes: [u8; 16] = [
        36, 38, 42, 46, 39, 49, 51, 56, 41, 43, 45, 47, 48, 50, 53, 55,
    ];
    let pre_cap = dm.samples.capacity();
    for &note in &pad_notes {
        dm.handle_message_impl(GraphMessage::LoadSample {
            note,
            data: Arc::clone(&stereo_payload),
            sample_rate: Some(TEST_SR_HZ),
            channels: Some(2),
            note_range: None,
            velocity_range: None,
            base_bpm: None,
            layer: 0,
        });
    }
    assert_eq!(
        dm.samples.capacity(),
        pre_cap,
        "Loading 16 pads must NOT reallocate pre-reserved samples HashMap"
    );

    // Verify rendered stereo (0.8, 0.2) downmix matches mono (0.5) at both 1.0x and >1.0x pitch!
    for tune in [0.5_f32, 0.75_f32] {
        let mut dm_stereo = DrumMachineNode::new();
        let mut dm_mono = DrumMachineNode::new();
        dm_stereo.activate_impl(f64::from(TEST_SR_HZ), TEST_BLOCK_FRAMES);
        dm_mono.activate_impl(f64::from(TEST_SR_HZ), TEST_BLOCK_FRAMES);
        dm_stereo.handle_message_impl(GraphMessage::LoadSample {
            note: NOTE_KICK,
            data: Arc::clone(&stereo_payload),
            sample_rate: Some(TEST_SR_HZ),
            channels: Some(2),
            note_range: None,
            velocity_range: None,
            base_bpm: None,
            layer: 0,
        });
        dm_mono.handle_message_impl(GraphMessage::LoadSample {
            note: NOTE_KICK,
            data: Arc::clone(&mono_ref_payload),
            sample_rate: Some(TEST_SR_HZ),
            channels: Some(1),
            note_range: None,
            velocity_range: None,
            base_bpm: None,
            layer: 0,
        });
        dm_stereo.set_parameter("tune", crate::graph::DataValue::Control(tune));
        dm_mono.set_parameter("tune", crate::graph::DataValue::Control(tune));
        dm_stereo.handle_message_impl(GraphMessage::TriggerNote {
            note: NOTE_KICK,
            velocity: 1.0,
        });
        dm_mono.handle_message_impl(GraphMessage::TriggerNote {
            note: NOTE_KICK,
            velocity: 1.0,
        });

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(TEST_SR_HZ, 2, 0);
        let out_s = dm_stereo.process_buffer(DataBatch::default(), 64, &mut pool, &ctx);
        let out_m = dm_mono.process_buffer(DataBatch::default(), 64, &mut pool, &ctx);
        let raw_s = out_s[0].as_audio().expect("audio").as_raw();
        let raw_m = out_m[0].as_audio().expect("audio").as_raw();
        let max_diff = raw_s
            .iter()
            .zip(raw_m.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_diff < 1e-4,
            "stereo zero-copy downmix must match mono (L+R)*0.5 at tune={tune}, max_diff={max_diff}"
        );
        out_s.return_to_pool(&mut pool);
        out_m.return_to_pool(&mut pool);
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}
