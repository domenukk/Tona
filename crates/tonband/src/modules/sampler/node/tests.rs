use alloc::{sync::Arc, vec::Vec};

use super::*;
use crate::modules::sampler::types::{SampleData, SampleZone};

fn make_zone(note: u8) -> SampleZone {
    SampleZone {
        data: SampleData::Ram(Arc::new(Vec::from([0.5_f32; 100]))),
        channels: 1,
        sample_rate: 44100.0,
        root_note: note,
        note_range: (0, 127),
        velocity_range: (0.0, 1.0),
        loop_mode: LoopMode::Off,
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
        layer: 0,
        loop_crossfade_samples: 0,
    }
}

// --- Constructor tests ---

#[test]
fn new_creates_correct_voice_count() {
    let node = SamplerNode::new(8);
    // pool_size = max_voices + 8
    assert_eq!(node.voices.len(), 16);
    assert_eq!(node.max_voices, 8);
}

#[test]
fn new_initializes_default_parameters() {
    let node = SamplerNode::new(4);
    assert_eq!(node.engine_sample_rate, 44100.0);
    assert_eq!(node.current_time, 0);
    assert_eq!(node.zones.len(), 0);
    assert!((node.attack - 0.005).abs() < 1e-6);
    assert!((node.decay - 0.1).abs() < 1e-6);
    assert!((node.sustain - 1.0).abs() < 1e-6);
    assert!((node.release - 0.5).abs() < 1e-6);
    assert!((node.cutoff - 1.0).abs() < 1e-6);
    assert!((node.resonance - 0.0).abs() < 1e-6);
    assert!((node.speed - 1.0).abs() < 1e-6);
    assert!((node.volume - 1.0).abs() < 1e-6);
}

#[test]
fn new_all_voices_idle() {
    let node = SamplerNode::new(4);
    for v in &node.voices {
        assert!(!v.playing);
        assert!(!v.dying);
    }
}

// --- get_filter_type ---

#[test]
fn get_filter_type_maps_correctly() {
    let mut node = SamplerNode::new(1);
    node.filter_type = 0.0;
    assert_eq!(node.get_filter_type(), crate::dsp::FilterType::Lowpass);

    node.filter_type = 1.0;
    assert_eq!(node.get_filter_type(), crate::dsp::FilterType::Highpass);

    node.filter_type = 2.0;
    assert_eq!(node.get_filter_type(), crate::dsp::FilterType::Bandpass);

    node.filter_type = 3.0;
    assert_eq!(node.get_filter_type(), crate::dsp::FilterType::Notch);

    node.filter_type = 4.0;
    assert_eq!(node.get_filter_type(), crate::dsp::FilterType::Ladder);

    node.filter_type = 5.0;
    assert_eq!(node.get_filter_type(), crate::dsp::FilterType::Allpass);

    // Out-of-range defaults to Lowpass
    node.filter_type = 6.0;
    assert_eq!(node.get_filter_type(), crate::dsp::FilterType::Lowpass);
}

// --- active_voices_impl ---

#[test]
fn active_voices_impl_counts_playing_non_dying() {
    let mut node = SamplerNode::new(4);
    assert_eq!(node.active_voices_impl(), 0);

    node.zones.push(make_zone(60));
    node.trigger_voice(60, 1.0, 0);
    assert_eq!(node.active_voices_impl(), 1);

    // Dying voices should not count
    let idx = node.last_triggered_voice_idx.unwrap();
    node.voices[idx].dying = true;
    assert_eq!(node.active_voices_impl(), 0);
}

// --- tail_samples_impl ---

#[test]
fn tail_samples_returns_zero_when_no_active_voices() {
    let node = SamplerNode::new(4);
    assert_eq!(node.tail_samples_impl(), 0);
}

#[test]
fn tail_samples_returns_nonzero_when_voices_active() {
    let mut node = SamplerNode::new(4);
    node.zones.push(make_zone(60));
    node.trigger_voice(60, 1.0, 0);

    let tail = node.tail_samples_impl();
    assert!(tail > 0);
    // Minimum of 44100 (1 second)
    assert!(tail >= 44100);
}

// --- reset_impl ---

#[test]
fn reset_impl_stops_all_voices() {
    let mut node = SamplerNode::new(4);
    node.zones.push(make_zone(60));
    node.trigger_voice(60, 1.0, 0);
    assert!(node.voices.iter().any(|v| v.playing));

    node.reset_impl();

    assert!(!node.voices.iter().any(|v| v.playing));
    assert_eq!(node.current_time, 0);
    assert!(node.last_triggered_voice_idx.is_none());
    assert!(node.next_attack.is_none());
    assert!(node.next_release.is_none());
    assert!(node.next_offset.is_none());
}

// --- handle_message_impl ---

#[test]
fn hard_stop_deactivates_all_voices() {
    let mut node = SamplerNode::new(4);
    node.zones.push(make_zone(60));
    node.trigger_voice(60, 1.0, 0);
    node.trigger_voice(60, 0.8, 0);

    node.handle_message_impl(GraphMessage::HardStop);

    for v in &node.voices {
        assert!(!v.playing);
        assert_eq!(v.env.state, crate::dsp::EnvelopeState::Idle);
    }
}

#[test]
fn set_loop_mode_changes_all_zones() {
    let mut node = SamplerNode::new(4);
    node.zones.push(make_zone(60));
    node.zones.push(make_zone(72));

    node.handle_message_impl(GraphMessage::SetLoopMode(LoopMode::Forward));

    for zone in &node.zones {
        assert_eq!(zone.loop_mode, LoopMode::Forward);
    }
}

#[test]
fn set_sample_bounds_updates_matching_zone() {
    let mut node = SamplerNode::new(4);
    node.zones.push(make_zone(60));

    node.handle_message_impl(GraphMessage::SetSampleBounds {
        note: 60,
        loop_start: 0.2,
        loop_end: 0.8,
    });
    assert!((node.zones[0].loop_start - 0.2).abs() < 1e-5);
    assert!((node.zones[0].loop_end - 0.8).abs() < 1e-5);
    assert!((node.zones[0].offset - 0.2).abs() < 1e-5);
    assert!((node.zones[0].end - 0.8).abs() < 1e-5);
}

#[test]
fn set_sample_bounds_ignores_invalid_range() {
    let mut node = SamplerNode::new(4);
    node.zones.push(make_zone(60));
    node.handle_message_impl(GraphMessage::SetSampleBounds {
        note: 60,
        loop_start: 0.8,
        loop_end: 0.2,
    });
    assert!((node.zones[0].loop_start - 0.0).abs() < 1e-5);
    assert!((node.zones[0].loop_end - 1.0).abs() < 1e-5);
}

#[test]
fn clear_sample_removes_zone_and_stops_voices() {
    let mut node = SamplerNode::new(4);
    node.zones.push(make_zone(60));
    node.trigger_voice(60, 1.0, 0);
    assert!(node.voices.iter().any(|v| v.playing && v.note == 60));
    node.handle_message_impl(GraphMessage::ClearSample { note: 60 });
    assert_eq!(node.zones.len(), 0);
    assert!(!node.voices.iter().any(|v| v.playing && v.note == 60));
}

#[test]
fn trigger_note_message_triggers_voice() {
    let mut node = SamplerNode::new(4);
    node.zones.push(make_zone(60));
    node.handle_message_impl(GraphMessage::TriggerNote {
        note: 60,
        velocity: 0.75,
    });
    let playing = node.voices.iter().find(|v| v.playing && v.note == 60);
    assert!(playing.is_some());
    assert!((playing.unwrap().velocity - 0.75).abs() < 1e-5);
}

#[test]
fn release_note_message_releases_voice() {
    let mut node = SamplerNode::new(4);
    node.zones.push(make_zone(60));
    node.trigger_voice(60, 1.0, 0);
    node.handle_message_impl(GraphMessage::ReleaseNote { note: 60 });
    let v = node.voices.iter().find(|v| v.note == 60).unwrap();
    assert_eq!(v.env.state, crate::dsp::EnvelopeState::Release);
}

#[test]
fn set_layer_mix_clamps_range() {
    let mut node = SamplerNode::new(4);
    node.handle_message_impl(GraphMessage::SetLayerMix { note: 60, mix: 1.5 });
    assert!((node.layer_mix[60] - 1.0).abs() < 1e-5);
    node.handle_message_impl(GraphMessage::SetLayerMix {
        note: 60,
        mix: -0.5,
    });
    assert!((node.layer_mix[60] - 0.0).abs() < 1e-5);
}

#[test]
fn set_slices_and_clear_slices() {
    let mut node = SamplerNode::new(4);
    node.handle_message_impl(GraphMessage::SetSlices {
        slices: alloc::vec![(0.0, 50.0), (50.0, 100.0)],
    });
    assert_eq!(node.state.slices.len(), 2);
    assert_eq!(node.state.slices[0], (0, 50));
    assert_eq!(node.state.slices[1], (50, 100));
    node.handle_message_impl(GraphMessage::ClearSlices);
    assert_eq!(node.state.slices.len(), 0);
}

#[test]
fn set_slice_gains() {
    let mut node = SamplerNode::new(4);
    node.handle_message_impl(GraphMessage::SetSliceGains {
        gains: alloc::vec![0.5, 0.75, 1.0],
    });
    assert_eq!(node.state.slice_gains, [0.5, 0.75, 1.0]);
}

#[test]
fn set_zone_range_updates_matching_zone() {
    let mut node = SamplerNode::new(4);
    node.zones.push(make_zone(60));
    node.handle_message_impl(GraphMessage::SetZoneRange {
        note: 60,
        note_range: (48, 72),
    });
    assert_eq!(node.zones[0].note_range, (48, 72));
}

#[test]
fn toggle_reverse_toggles_loop_mode() {
    let mut node = SamplerNode::new(4);
    let mut zone = make_zone(36);
    zone.loop_mode = LoopMode::Off;
    node.zones.push(zone);
    node.handle_message_impl(GraphMessage::ToggleReverse(0));
    assert_eq!(node.zones[0].loop_mode, LoopMode::Reverse);
    node.handle_message_impl(GraphMessage::ToggleReverse(0));
    assert_eq!(node.zones[0].loop_mode, LoopMode::Off);
}

#[test]
fn latency_samples_is_zero() {
    let node = SamplerNode::new(4);
    assert_eq!(node.latency_samples_impl(), 0);
}

#[test]
fn get_midi_output_returns_none() {
    let mut node = SamplerNode::new(4);
    assert!(node.get_midi_output_impl().is_none());
}

#[test]
fn toggle_reverse_large_pad_does_not_panic() {
    let mut node = SamplerNode::new(4);
    node.handle_message_impl(GraphMessage::ToggleReverse(1000));
    node.handle_message_impl(GraphMessage::ToggleReverse(usize::MAX));
}

#[cfg(feature = "std")]
#[test]
fn find_or_steal_voice_zero_rt_allocations() {
    let mut node = SamplerNode::new(2);
    let zone = make_zone(60);
    for (i, v) in node.voices.iter_mut().enumerate() {
        v.playing = true;
        v.dying = false;
        v.note = 60 + i as u8;
        v.velocity = 0.8;
        v.start_time = i as i64;
        v.zone = Some(zone.clone());
        v.env.trigger();
    }
    node.current_time = 100;

    let _guard = crate::safety::RealTimeGuard::new();
    let stolen_idx = node.find_or_steal_voice();
    assert!(stolen_idx < node.voices.len());
    assert!(
        node.stolen_fadeout_voices
            .iter()
            .any(|s| s.as_ref().is_some_and(|v| v.playing && v.dying))
    );
}

#[cfg(feature = "std")]
#[test]
fn retire_sample_data_zero_leak_and_zero_rt_dealloc() {
    let mut node = SamplerNode::new(2);
    let zone = make_zone(60);
    let SampleData::Ram(ref zone_arc) = zone.data else {
        panic!("Expected Ram sample data");
    };
    let weak_zone = Arc::downgrade(zone_arc);
    node.zones.push(zone);

    // 1. Trigger and steal 2,000 voices (> 1024 garbage_tx capacity) under RealTimeGuard:
    // non-unique Arc drops must happen in-place without filling garbage_tx or leaking.
    {
        let _guard = crate::safety::RealTimeGuard::new();
        for step in 0..2000 {
            node.current_time = step;
            node.trigger_voice(60, 0.9, 0);
        }
        node.handle_message_impl(GraphMessage::HardStop);
        node.reset_impl();
    }
    assert_eq!(node.garbage_rx.as_ref().unwrap().0.slots(), 0);
    let SampleData::Ram(ref retained_arc) = node.zones[0].data else {
        panic!("Expected Ram")
    };
    assert_eq!(Arc::strong_count(retained_arc), 1);

    // 2. Clear sample inside RealTimeGuard: unique Arc (strong_count == 1) is queued in garbage_tx
    // without RT deallocation, and freed when garbage_rx is drained.
    {
        let _guard = crate::safety::RealTimeGuard::new();
        node.handle_message_impl(GraphMessage::ClearSample { note: 60 });
    }
    assert_eq!(node.garbage_rx.as_ref().unwrap().0.slots(), 1);
    assert!(weak_zone.upgrade().is_some());
    let status = node.poll_status_impl();
    assert!(matches!(
        status,
        Some(crate::status::StatusUpdate::GarbageCollection { .. })
    ));
    drop(status);
    assert!(
        weak_zone.upgrade().is_none(),
        "SampleData must be fully deallocated once garbage_rx is drained"
    );
}

#[cfg(feature = "std")]
#[test]
fn embedded_load_sample_zero_rt_alloc_and_zero_mipmap_across_16_pads() {
    const PAD_COUNT: u8 = 16;
    const BASE_NOTE: u8 = 36;
    const STEREO_FRAMES: usize = 66_560;
    const STEREO_CH: usize = 2;

    let mut node = SamplerNode::new_embedded(4);
    assert_eq!(node.mip_map_policy, MipMapPolicy::ZeroAllocDirect);
    node.activate_impl(48_000.0, 256);
    assert!((node.engine_sample_rate - 48_000.0).abs() < f32::EPSILON);

    let z_cap = node.zones.capacity();
    let a_cap = node.zone_articulations.capacity();
    assert_eq!(z_cap, EMBEDDED_PREALLOC_ZONES);
    assert_eq!(a_cap, EMBEDDED_PREALLOC_ZONES);
    let z_ptr = node.zones.as_ptr();
    let a_ptr = node.zone_articulations.as_ptr();

    let take_arc = Arc::new(alloc::vec![0.5_f32; STEREO_FRAMES * STEREO_CH]);
    let pad_arcs: Vec<Arc<Vec<f32>>> = (0..PAD_COUNT)
        .map(|i| Arc::new(alloc::vec![f32::from(i + 1) * 0.05; 128]))
        .collect();

    {
        let _guard = crate::safety::RealTimeGuard::new();
        for (pad_idx, pad_arc) in pad_arcs.iter().enumerate() {
            let note = BASE_NOTE + (pad_idx as u8);
            let data = if pad_idx == 3 {
                Arc::clone(&take_arc)
            } else {
                Arc::clone(pad_arc)
            };
            node.handle_message_impl(GraphMessage::LoadSample {
                note,
                data,
                sample_rate: Some(48_000.0),
                channels: Some(STEREO_CH),
                note_range: None,
                velocity_range: None,
                base_bpm: None,
                layer: 0,
            });
        }
    }

    assert_eq!(node.zones.len(), usize::from(PAD_COUNT));
    assert_eq!(node.zone_articulations.len(), usize::from(PAD_COUNT));
    assert_eq!(node.zones.capacity(), z_cap);
    assert_eq!(node.zone_articulations.capacity(), a_cap);
    assert_eq!(node.zones.as_ptr(), z_ptr);
    assert_eq!(node.zone_articulations.as_ptr(), a_ptr);
    assert!(node.zone_articulations.iter().all(|a| a.mip_map.is_none()));
}

#[test]
fn decoupled_trim_and_loop_bounds_play_pre_loop_attack_and_scl_root_stays_unity() {
    use crate::{
        graph::{AudioBufferPool, DataBatch, GraphNode, ProcessContext},
        modules::sampler::node::LoopMode,
    };

    let mut pool = AudioBufferPool::new();
    let mut node = SamplerNode::new_embedded(4);
    node.activate_impl(48_000.0, 256);

    // 400 mono frames: [0..200) attack = +0.75, [200..300) sustain loop = -0.25, [300..400) tail = 0.0.
    let mut pcm = alloc::vec![0.0_f32; 400];
    pcm[..200].fill(0.75);
    pcm[200..300].fill(-0.25);
    node.handle_message_impl(GraphMessage::LoadSample {
        note: 64,
        data: Arc::new(pcm),
        sample_rate: Some(48_000.0),
        channels: Some(1),
        note_range: Some((60, 72)),
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    node.state.loop_mode = LoopMode::Forward;
    node.zones[0].loop_mode = LoopMode::Forward;
    node.set_zone_loop_bounds(64, 0.5, 0.75);
    node.set_zone_trim_bounds(64, 0.0, 1.0);
    assert!((node.zones[0].offset - 0.0).abs() < 1e-6);
    assert!((node.zones[0].end - 1.0).abs() < 1e-6);
    assert!((node.zones[0].loop_start - 0.5).abs() < 1e-6);
    assert!((node.zones[0].loop_end - 0.75).abs() < 1e-6);

    let stretched_scl = "! pentatonic_stretched.scl\n5\n250.0\n500.0\n750.0\n1000.0\n1250.0\n";
    node.handle_message_impl(GraphMessage::LoadScl {
        data: stretched_scl.as_bytes().to_vec(),
    });
    node.state.attack = 0.001;
    node.handle_message_impl(GraphMessage::TriggerNote {
        note: 64,
        velocity: 1.0,
    });
    let ctx = ProcessContext::new(48_000.0, 2, 0);
    // Block 1 (128 frames): must play positive pre-loop attack `[0..128)` at 1.0x pitch!
    let out1 = node.process_buffer(DataBatch::default(), 128, &mut pool, &ctx);
    let raw1 = out1[0].as_audio().expect("audio1").as_raw();
    assert!(
        raw1[120] > 0.10,
        "pre-loop attack [offset..loop_start) must play positive samples before entering loop, got {}",
        raw1[120]
    );
    out1.return_to_pool(&mut pool);

    // Advance past frame 200 into sustain loop `[200..300)` (`-0.25`) and verify loop sustain!
    for _ in 0..3 {
        let out_loop = node.process_buffer(DataBatch::default(), 128, &mut pool, &ctx);
        out_loop.return_to_pool(&mut pool);
    }
    let out_sust = node.process_buffer(DataBatch::default(), 64, &mut pool, &ctx);
    let raw_sust = out_sust[0].as_audio().expect("audio_sust").as_raw();
    assert!(
        raw_sust[16] < -0.02,
        "voice must wrap inside explicit sustain loop [0.5..0.75) (-0.25), got {}",
        raw_sust[16]
    );
    out_sust.return_to_pool(&mut pool);
}
