use alloc::{sync::Arc, vec::Vec};

use super::SamplerNode;
use crate::{
    dsp::EnvelopeState,
    graph::LoopMode,
    modules::sampler::types::{SampleData, SampleZone},
};

fn create_dummy_zone(layer: u8, loop_mode: LoopMode) -> SampleZone {
    SampleZone {
        data: SampleData::Ram(Arc::new(Vec::from([0.0; 100]))),
        channels: 1,
        sample_rate: 44_100.0,
        root_note: 60,
        note_range: (0, 127),
        velocity_range: (0.0, 1.0),
        loop_mode,
        loop_start: 0.0,
        loop_end: 1.0,
        offset: 0.0,
        end: 1.0,
        tune_cents: 0,
        attenuation_db: 0.0,
        ampeg_attack: None,
        ampeg_decay: None,
        ampeg_sustain: None,
        ampeg_release: None,
        base_bpm: None,
        pan: 0.0,
        layer,
        loop_crossfade_samples: 0,
    }
}

#[test]
fn test_setup_single_voice_basic() {
    let mut node = SamplerNode::new(8);
    let zone = create_dummy_zone(0, LoopMode::Off);
    node.zones.push(zone);

    node.setup_single_voice(0, 60, 1.0, 0.5, (None, None, None), 0);

    let voice_idx = node.last_triggered_voice_idx.expect("voice index");
    let v = &node.voices[voice_idx];

    assert!(v.playing);
    assert_eq!(v.note, 60);
    assert_eq!(v.velocity, 1.0);
    assert_eq!(v.layer_gain, 0.5);
    assert_eq!(v.pos, 0.0);
}

#[test]
fn test_setup_single_voice_layer_1() {
    let mut node = SamplerNode::new(8);
    let zone = create_dummy_zone(1, LoopMode::Off);
    node.zones.push(zone);

    node.setup_single_voice(0, 60, 1.0, 0.7, (None, None, None), 0);

    let voice_idx = node.last_triggered_voice_idx.expect("voice index");
    let v = &node.voices[voice_idx];

    assert_eq!(v.layer_gain, 0.7);
}

#[test]
fn test_setup_single_voice_reverse() {
    let mut node = SamplerNode::new(8);
    let zone = create_dummy_zone(0, LoopMode::Reverse);
    node.zones.push(zone);

    node.setup_single_voice(0, 60, 1.0, 0.5, (None, None, None), 0);

    let voice_idx = node.last_triggered_voice_idx.expect("voice index");
    let v = &node.voices[voice_idx];

    assert_eq!(v.pos, 99.0);
}

#[cfg(feature = "time-stretch")]
#[test]
fn test_setup_single_voice_time_stretch() {
    let mut node = SamplerNode {
        time_stretch: 1.0,
        ..SamplerNode::new(8)
    };
    // Use a stereo zone so that min(channels=2, VOCODER_CHANNELS=2) = 2 vocoders
    let mut zone = create_dummy_zone(0, LoopMode::Off);
    zone.channels = 2;
    zone.data = SampleData::Ram(Arc::new(Vec::from([0.0; 200]))); // 100 stereo frames
    node.zones.push(zone);

    node.setup_single_voice(0, 60, 1.0, 0.5, (None, None, None), 0);

    let voice_idx = node.last_triggered_voice_idx.expect("voice index");
    let v = &node.voices[voice_idx];

    assert_eq!(v.vocoders.len(), 2);
}

#[test]
fn test_setup_single_voice_next_params() {
    let mut node = SamplerNode::new(8);
    let zone = create_dummy_zone(0, LoopMode::Off);
    node.zones.push(zone);

    node.setup_single_voice(0, 60, 1.0, 0.5, (Some(0.1), Some(0.2), Some(0.3)), 0);

    let voice_idx = node.last_triggered_voice_idx.expect("voice index");
    let v = &node.voices[voice_idx];

    assert_eq!(v.attack, Some(0.1));
    assert_eq!(v.release, Some(0.2));
    assert!(
        (v.pos - 30.0).abs() < 1e-5,
        "Expected v.pos to be close to 30.0, got {}",
        v.pos
    );
}

#[test]
fn test_setup_single_voice_zero_channels() {
    let mut node = SamplerNode::new(8);
    let mut zone = create_dummy_zone(0, LoopMode::Off);
    zone.channels = 0;
    node.zones.push(zone);

    node.setup_single_voice(0, 60, 1.0, 0.5, (None, None, None), 0);

    assert!(node.last_triggered_voice_idx.is_none());
}

#[test]
fn test_sampler_mono_voice_cap_and_legato_retarget() {
    let mut node = SamplerNode::new(8);
    node.zones.push(create_dummy_zone(0, LoopMode::Off));
    assert!(node.set_parameter_impl("voices", crate::graph::DataValue::Control(1.0)));
    assert_eq!(
        node.get_parameter_impl("voices"),
        Some(crate::graph::DataValue::Control(1.0))
    );

    node.trigger_voice(60, 0.9, 0);
    node.trigger_voice(64, 0.9, 0);
    node.trigger_voice(67, 0.9, 0);
    assert_eq!(node.active_voices_impl(), 1);
    assert_eq!(node.voices[0].note, 67);

    node.reset_impl();
    assert!(node.set_parameter_impl("legato", crate::graph::DataValue::Control(1.0)));
    node.trigger_voice(60, 0.8, 0);
    node.voices[0].pos = 42.5;
    node.voices[0].env.current_level = 0.75;
    node.voices[0].env.state = EnvelopeState::Sustain;
    node.trigger_voice(65, 0.9, 0);
    assert_eq!(node.active_voices_impl(), 1);
    assert_eq!(node.voices[0].note, 65);
    assert!((node.voices[0].pos - 42.5).abs() < 1e-6);
    assert!((node.voices[0].env.current_level - 0.75).abs() < 1e-6);
}

#[test]
fn test_rt_context_skips_mip_map_alloc_and_idle_process_marks_buffer_silent() {
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    let mut node = SamplerNode::new(4);
    node.activate_impl(48_000.0, 256);

    let rt_zone = create_dummy_zone(0, LoopMode::Off);
    {
        let _rt = crate::safety::RealTimeGuard::new();
        node.push_zone_with_articulation(
            rt_zone,
            crate::modules::sampler::types::SampleZoneArticulation::default(),
        );
        node.build_mip_maps();
    }
    assert!(
        node.zone_articulations[0].mip_map.is_none(),
        "MIP-map pyramid must never be allocated inside RealTimeGuard"
    );

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(48_000.0, 2, 0);
    let out = node.process_buffer(DataBatch::default(), 256, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio output");
    };
    assert!(
        out_buf.is_silent(),
        "0-voice idle SamplerNode::process must return a silent AudioBuffer"
    );
    out.return_to_pool(&mut pool);
}

#[test]
fn test_trimmed_reverse_oneshot_and_looped_reverse_seek_offset() {
    use crate::modules::sampler::node::ReversePlayMode;

    // 1. Trimmed reverse one-shot (`zone.offset = 0.25, zone.end = 0.75, sample_start = 0.0`):
    //    must start at `0.75 * 100 - 1 = 74`, NOT double-subtract `zone.offset` (`0.50 * 100 - 1 = 49`)!
    let mut node = SamplerNode::new(4);
    let mut zone = create_dummy_zone(0, LoopMode::Reverse);
    zone.offset = 0.25;
    zone.end = 0.75;
    zone.loop_start = 0.25;
    zone.loop_end = 0.75;
    node.zones.push(zone);
    node.reverse_play_mode = ReversePlayMode::OneShot;
    node.sample_start = 0.0;
    node.trigger_voice(60, 0.9, 0);
    assert!(node.voices[0].playing);
    assert_eq!(
        node.voices[0].pos as usize, 74,
        "trimmed reverse one-shot without caller offset must start at zone_end (frame 74)"
    );

    // 2. Looped reverse (`LoopMode::Reverse` + `ReversePlayMode::Loop`) with mid-clip CC seek offset:
    //    `next_offset = Some(0.5)` must start at `(1.0 - 0.5) * 100 - 1 = 49`, not `99`!
    let mut loop_node = SamplerNode::new(4);
    let mut loop_zone = create_dummy_zone(0, LoopMode::Reverse);
    loop_zone.offset = 0.0;
    loop_zone.end = 1.0;
    loop_zone.loop_start = 0.0;
    loop_zone.loop_end = 1.0;
    loop_node.zones.push(loop_zone);
    loop_node.reverse_play_mode = ReversePlayMode::Loop;
    loop_node.next_offset = Some(0.5);
    loop_node.trigger_voice(60, 0.9, 0);
    assert!(loop_node.voices[0].playing);
    assert_eq!(
        loop_node.voices[0].pos as usize, 49,
        "looped reverse with CC_SAMPLE_START_OFFSET=0.5 must start at midpoint (frame 49)"
    );
}

#[test]
fn test_rt_load_sample_replacement_retires_mip_map_without_rt_alloc_or_dealloc() {
    use alloc::sync::Arc;

    use crate::graph::GraphMessage;

    let mut node = SamplerNode::new(4);
    node.activate_impl(48_000.0, 256);
    let pcm_a = Arc::new(alloc::vec![0.25_f32; 256]);
    let pcm_b = Arc::new(alloc::vec![0.50_f32; 256]);

    // Off-RT load builds a MIP-map for clip A and starts a playing voice referencing it.
    node.handle_message_impl(GraphMessage::LoadSample {
        note: 60,
        data: Arc::clone(&pcm_a),
        sample_rate: Some(48_000.0),
        channels: Some(1),
        note_range: Some((0, 127)),
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    assert!(node.zone_articulations[0].mip_map.is_some());
    node.trigger_voice(60, 0.9, 0);

    // Under RealTimeGuard (enforced by AuditAllocator in audio_engine tests!), HardStop +
    // LoadSample swap + NoteOn must perform ZERO heap allocations and ZERO deallocations!
    {
        let _rt = crate::safety::RealTimeGuard::new();
        node.handle_message_impl(GraphMessage::HardStop);
        node.handle_message_impl(GraphMessage::LoadSample {
            note: 60,
            data: Arc::clone(&pcm_b),
            sample_rate: Some(48_000.0),
            channels: Some(1),
            note_range: Some((0, 127)),
            velocity_range: None,
            base_bpm: None,
            layer: 0,
        });
        node.trigger_voice(60, 0.9, 0);
    }
    assert!(node.zone_articulations[0].mip_map.is_none());
    assert_eq!(
        node.scratch.retired_mip_maps.len(),
        1,
        "replaced MIP-map must be retired without RT deallocation"
    );
    // Off-RT poll_status drains retired MIP-maps cleanly.
    let _status = node.poll_status_impl();
    assert_eq!(node.scratch.retired_mip_maps.len(), 0);
}
