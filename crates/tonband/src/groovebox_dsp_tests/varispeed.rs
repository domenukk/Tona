//! Varispeed and bidirectional transport tests for `Sequencer` and `LiveLooper`.

use alloc::{boxed::Box, sync::Arc, vec, vec::Vec};

use super::{BLOCK_FRAMES, SAMPLE_RATE_44K, SAMPLE_RATE_44K_F32, STEREO_CHANNELS};
use crate::{
    buffer_pool::{AudioBufferPool, TEST_MUTEX, set_allow_pool_expansion},
    data_model::{
        AutomationLane, AutomationPoint, CurveType, NoteEvent, PlaybackDirection, SequencerData,
        sequencer::{CompLane, CompZone, TakeRegion},
    },
    events::MidiEvent,
    graph::{DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext, Transport},
    modules::{live_looper::LiveLooperNode, sequencer::SequencerNode},
};

/// Live mid-playback `+1.0 -> -1.0 -> 0.0 -> +1.0` sweeps, `PingPong`, Song Mode, automation curve reverse/halt, & comping zones.
#[test]
fn test_sequencer_live_speed_sweep_pingpong_song_automation_and_comping() {
    let _lock = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let samples_per_beat = (SAMPLE_RATE_44K * 60.0) / 120.0;
    let sps = samples_per_beat / 4.0;

    // 1. Live sweep +1.0 -> -1.0 -> 0.0 -> +1.0 on 16-step Forward pattern + automation + comping zone
    let mut seq = SequencerNode::default();
    let mut data = SequencerData::default();
    data.tracks[0].patterns[0].length = 16;
    for step in 0..16_u8 {
        data.tracks[0].patterns[0].add_note(NoteEvent {
            step: f32::from(step),
            note: 60 + step,
            ..NoteEvent::default()
        });
    }
    let mut auto_lane = AutomationLane::default();
    auto_lane.points.push(AutomationPoint {
        position_beats: 0.0,
        value: 0.0,
        curve: CurveType::Linear,
    });
    auto_lane.points.push(AutomationPoint {
        position_beats: 4.0,
        value: 1.0,
        curve: CurveType::Linear,
    });
    data.tracks[0].patterns[0].automation_lanes.push((
        SequencerNode::format_track_automation_target(0, "drive").into(),
        auto_lane,
    ));
    data.tracks[1].comping.lanes.push(CompLane {
        name: "Take 1".into(),
        regions: vec![TakeRegion {
            id: "comp_take".into(),
            start_beat: 0.0,
            length_beats: 2.0,
            media_offset_beats: 0.0,
            notes: vec![NoteEvent {
                step: 0.0,
                note: 84,
                velocity: 1.0,
                duration: 1.0,
                ..NoteEvent::default()
            }],
        }],
    });
    data.tracks[1].comping.active_zones.push(CompZone {
        take_id: "comp_take".into(),
        start_beat: 1.0,
        length_beats: 0.5,
        fade_in_beats: 0.0,
        fade_out_beats: 0.0,
        ..CompZone::default()
    });
    seq.handle_message(GraphMessage::UpdateSequencer(Box::new(data)));
    let auto_port = seq.track_count * 4 + 18;

    let mut host_sample: i64 = 0;
    let mut advance_phase = |seq: &mut SequencerNode,
                             speed: f32,
                             target_samples: usize|
     -> (Vec<u8>, Vec<f32>, usize) {
        seq.set_parameter("transport_speed", DataValue::Control(speed));
        let mut emitted = Vec::new();
        let mut auto_samples = Vec::new();
        let mut comp_hits = 0usize;
        let mut remaining = target_samples;
        while remaining > 0 {
            let chunk = remaining.min(BLOCK_FRAMES);
            let transport = Transport {
                playing: true,
                bpm: 120.0,
                position_samples: host_sample,
                ..Transport::default()
            };
            let mut ctx = ProcessContext::new(SAMPLE_RATE_44K_F32, STEREO_CHANNELS, u64::MAX);
            ctx.transport = &transport;
            let out = seq.process_buffer(DataBatch::default(), chunk, &mut pool, &ctx);
            if let Some(DataValue::Midi(m0)) = out.get(0) {
                for ev in m0.as_vec() {
                    if let MidiEvent::NoteOn { note, velocity, .. } = ev.event
                        && velocity > 0.0
                    {
                        emitted.push(note - 60);
                    }
                }
            }
            if let Some(DataValue::Midi(m1)) = out.get(1) {
                for ev in m1.as_vec() {
                    if let MidiEvent::NoteOn {
                        note: 84, velocity, ..
                    } = ev.event
                        && velocity > 0.0
                    {
                        comp_hits += 1;
                    }
                }
            }
            if let Some(DataValue::Audio(abuf)) = out.get(auto_port) {
                auto_samples.extend_from_slice(abuf.as_raw());
            }
            out.return_to_pool(&mut pool);
            host_sample += chunk as i64;
            remaining -= chunk;
        }
        (emitted, auto_samples, comp_hits)
    };

    let (fwd_steps, fwd_auto, comp_fwd) =
        advance_phase(&mut seq, 1.0, libm::round(5.5 * sps) as usize);
    assert_eq!(
        fwd_steps,
        vec![0, 1, 2, 3, 4, 5],
        "Forward +1.0x phase must emit steps 0..=5"
    );
    assert_eq!(
        comp_fwd, 1,
        "Comping zone at beat 1.0 must fire on initial forward pass"
    );
    assert!(
        fwd_auto.last().copied().unwrap_or(0.0) > fwd_auto.first().copied().unwrap_or(0.0) + 2.5,
        "Forward automation must ramp upward"
    );

    let (rev_steps, rev_auto, _) = advance_phase(&mut seq, -1.0, libm::round(3.0 * sps) as usize);
    assert_eq!(
        rev_steps,
        vec![4, 3, 2],
        "Reversing transport_speed to -1.0 mid-playback at 5.5 steps must step backward 4, 3, 2 without playhead teleport"
    );
    assert!(
        rev_auto.last().copied().unwrap_or(10.0) + 1.2 < rev_auto.first().copied().unwrap_or(0.0),
        "Reverse transport_speed=-1.0 must traverse dynamic automation backward (first={}, last={})",
        rev_auto.first().copied().unwrap_or(0.0),
        rev_auto.last().copied().unwrap_or(0.0)
    );

    let (halt_steps, halt_auto, _) = advance_phase(&mut seq, 0.0, libm::round(2.0 * sps) as usize);
    assert!(
        halt_steps.is_empty(),
        "Halted transport_speed=0.0 must emit zero steps, got {halt_steps:?}"
    );
    let halt_min = halt_auto.iter().copied().fold(f32::MAX, f32::min);
    let halt_max = halt_auto.iter().copied().fold(f32::MIN, f32::max);
    assert!(
        (halt_max - halt_min).abs() < 1e-4,
        "Halted transport_speed=0.0 must freeze dynamic automation at virtual_sample_pos (min={halt_min}, max={halt_max})"
    );

    let (resume_steps, resume_auto, comp_resumed) =
        advance_phase(&mut seq, 1.0, libm::round(2.0 * sps) as usize);
    assert_eq!(
        resume_steps,
        vec![3, 4],
        "Resuming +1.0x from 2.5 steps must emit steps 3, 4 without playhead jump"
    );
    assert_eq!(
        comp_resumed, 1,
        "Comping zone at beat 1.0 (step 4) must still fire when crossed again with variable_speed_active latched true"
    );
    assert!(
        resume_auto.last().copied().unwrap_or(0.0) > halt_max + 1.0,
        "Resuming +1.0x must resume automation upward from halted virtual_sample_pos"
    );

    // 2. PingPong reversal & Song Mode reversal
    let mut pp_seq = SequencerNode::default();
    pp_seq.song_mode = true;
    pp_seq.song_sequence = vec![0, 1];
    let mut pp_data = SequencerData::default();
    pp_data.tracks[0].patterns[0].length = 4;
    pp_data.tracks[0].patterns[1].length = 4;
    for (s, &n) in [60_u8, 62, 64, 67].iter().enumerate() {
        pp_data.tracks[0].patterns[0].add_note(NoteEvent {
            step: s as f32,
            note: n,
            ..NoteEvent::default()
        });
        pp_data.tracks[0].patterns[1].add_note(NoteEvent {
            step: s as f32,
            note: n + 12,
            ..NoteEvent::default()
        });
    }
    pp_data.tracks[1].patterns[0].length = 4;
    pp_data.tracks[1].patterns[0].playback_direction = PlaybackDirection::PingPong;
    pp_data.tracks[1].patterns[1].length = 4;
    pp_data.tracks[1].patterns[1].playback_direction = PlaybackDirection::PingPong;
    for (s, &n) in [48_u8, 50, 52, 55].iter().enumerate() {
        pp_data.tracks[1].patterns[0].add_note(NoteEvent {
            step: s as f32,
            note: n,
            ..NoteEvent::default()
        });
        pp_data.tracks[1].patterns[1].add_note(NoteEvent {
            step: s as f32,
            note: n,
            ..NoteEvent::default()
        });
    }
    pp_seq.handle_message(GraphMessage::UpdateSequencer(Box::new(pp_data)));

    let mut pp_sample: i64 = 0;
    let mut run_pp = |speed: f32, dur_samples: usize| -> (Vec<u8>, Vec<u8>) {
        pp_seq.set_parameter("transport_speed", DataValue::Control(speed));
        let mut song_notes = Vec::new();
        let mut pp_notes = Vec::new();
        let mut rem = dur_samples;
        while rem > 0 {
            let chunk = rem.min(BLOCK_FRAMES);
            let transport = Transport {
                playing: true,
                bpm: 120.0,
                position_samples: pp_sample,
                ..Transport::default()
            };
            let mut ctx = ProcessContext::new(SAMPLE_RATE_44K_F32, STEREO_CHANNELS, u64::MAX);
            ctx.transport = &transport;
            let out = pp_seq.process_buffer(DataBatch::default(), chunk, &mut pool, &ctx);
            if let Some(DataValue::Midi(m0)) = out.get(0) {
                for ev in m0.as_vec() {
                    if let MidiEvent::NoteOn { note, velocity, .. } = ev.event
                        && velocity > 0.0
                    {
                        song_notes.push(note);
                    }
                }
            }
            if let Some(DataValue::Midi(m1)) = out.get(1) {
                for ev in m1.as_vec() {
                    if let MidiEvent::NoteOn { note, velocity, .. } = ev.event
                        && velocity > 0.0
                    {
                        pp_notes.push(note);
                    }
                }
            }
            out.return_to_pool(&mut pool);
            pp_sample += chunk as i64;
            rem -= chunk;
        }
        (song_notes, pp_notes)
    };

    let (song_fwd, pp_fwd) = run_pp(1.0, libm::round(5.5 * sps) as usize);
    assert_eq!(song_fwd, vec![60, 62, 64, 67, 72, 74]);
    assert_eq!(pp_fwd, vec![48, 50, 52, 55, 52, 50]);

    let (song_rev, pp_rev) = run_pp(-1.0, libm::round(3.0 * sps) as usize);
    assert_eq!(
        song_rev,
        vec![72, 67, 64],
        "Song Mode must step backward across pattern boundary (pattern 1 step 0 -> pattern 0 steps 3, 2)"
    );
    assert_eq!(
        pp_rev,
        vec![52, 55, 52],
        "PingPong must reverse smoothly along bounce trajectory (abs_step 4 -> 3 -> 2)"
    );
    set_allow_pool_expansion(false);
}

/// `LiveLooper` `speed = 2.0x` and `reverse = 1.0` overdubs traverse ALL crossed integer frames without zero-stuffing or skipping retention.
#[test]
fn test_live_looper_double_speed_and_reverse_overdub_no_skipped_frames() {
    const LOOP_LEN: usize = 256;
    const HALF_BLOCK: usize = LOOP_LEN / 2;

    let _lock = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut looper = LiveLooperNode::new();
    let ctx = ProcessContext::new(SAMPLE_RATE_44K_F32, STEREO_CHANNELS, u64::MAX);

    // Record 256-frame base loop at 0.8
    let mut in_rec = pool.get_audio_buffer(LOOP_LEN, STEREO_CHANNELS);
    in_rec.as_raw_mut().fill(0.8);
    let r1 = looper.process_buffer(
        DataBatch::new(vec![DataValue::Audio(in_rec), DataValue::Control(1.0)]),
        LOOP_LEN,
        &mut pool,
        &ctx,
    );
    r1.return_to_pool(&mut pool);
    let in_stop = pool.get_audio_buffer_zeroed(4, STEREO_CHANNELS);
    let r2 = looper.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(in_stop),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(2.0),
        ]),
        4,
        &mut pool,
        &ctx,
    );
    r2.return_to_pool(&mut pool);
    looper.read_cursor = 0.0;

    // Overdub 128 frames at speed=2.0x (= 256 loop frames) with feedback=0.5 and linear ramp 0.2..=0.6
    let mut in_2x = pool.get_audio_buffer(HALF_BLOCK, STEREO_CHANNELS);
    {
        let raw = in_2x.as_raw_mut();
        for f in 0..HALF_BLOCK {
            let v = 0.2 + 0.4 * (f as f32 / (HALF_BLOCK - 1) as f32);
            raw[f * STEREO_CHANNELS] = v;
            raw[f * STEREO_CHANNELS + 1] = v;
        }
    }
    let r3 = looper.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(in_2x),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(0.5),
            DataValue::Control(2.0),
        ]),
        HALF_BLOCK,
        &mut pool,
        &ctx,
    );
    r3.return_to_pool(&mut pool);

    for f in 0..LOOP_LEN {
        let base_l = looper.base_buffer[f * STEREO_CHANNELS];
        let base_r = looper.base_buffer[f * STEREO_CHANNELS + 1];
        assert!(
            (base_l - 0.4).abs() < 1e-4 && (base_r - 0.4).abs() < 1e-4,
            "At speed=2.0x, EVERY loop frame (odd & even) must be attenuated once by retention=0.5; frame {f} had ({base_l}, {base_r})"
        );
        let dub_l = looper.mixed_sample(f * STEREO_CHANNELS) - base_l;
        assert!(
            dub_l >= 0.19,
            "At speed=2.0x, frame {f} must receive interpolated overdub (got {dub_l}, zero-stuffing bug!)"
        );
        if f > 0 {
            let prev_dub_l = looper.mixed_sample((f - 1) * STEREO_CHANNELS)
                - looper.base_buffer[(f - 1) * STEREO_CHANNELS];
            assert!(
                (dub_l - prev_dub_l).abs() < 0.02,
                "Interpolated 2.0x overdub must be continuous across adjacent frames {}/{f}: {prev_dub_l} -> {dub_l}",
                f - 1
            );
        }
    }

    // Now test reverse=1.0 overdub at speed=2.0x across a fresh 256-frame loop
    looper.handle_message_impl(GraphMessage::Custom(Arc::new(
        crate::modules::live_looper::LiveLooperCommand::ClearLoop,
    )));
    let mut in_rec_rev = pool.get_audio_buffer(LOOP_LEN, STEREO_CHANNELS);
    in_rec_rev.as_raw_mut().fill(0.8);
    let v1 = looper.process_buffer(
        DataBatch::new(vec![DataValue::Audio(in_rec_rev), DataValue::Control(1.0)]),
        LOOP_LEN,
        &mut pool,
        &ctx,
    );
    v1.return_to_pool(&mut pool);
    let in_stop_rev = pool.get_audio_buffer_zeroed(4, STEREO_CHANNELS);
    let v2 = looper.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(in_stop_rev),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
        ]),
        4,
        &mut pool,
        &ctx,
    );
    v2.return_to_pool(&mut pool);
    looper.read_cursor = 0.0;

    let mut in_rev_dub = pool.get_audio_buffer(HALF_BLOCK, STEREO_CHANNELS);
    {
        let raw = in_rev_dub.as_raw_mut();
        for f in 0..HALF_BLOCK {
            let v = 0.1 + 0.8 * (f as f32 / (HALF_BLOCK - 1) as f32);
            raw[f * STEREO_CHANNELS] = v;
            raw[f * STEREO_CHANNELS + 1] = v;
        }
    }
    let v3 = looper.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(in_rev_dub),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(0.5),
            DataValue::Control(2.0),
        ]),
        HALF_BLOCK,
        &mut pool,
        &ctx,
    );
    v3.return_to_pool(&mut pool);

    for f in 0..LOOP_LEN {
        let base_l = looper.base_buffer[f * STEREO_CHANNELS];
        assert!(
            (base_l - 0.4).abs() < 1e-4,
            "Reverse 2.0x overdub must attenuate every frame once to 0.4; frame {f} had {base_l}"
        );
    }
    let dub_near_end = looper.mixed_sample(240 * STEREO_CHANNELS) - 0.4;
    let dub_near_start = looper.mixed_sample(16 * STEREO_CHANNELS) - 0.4;
    assert!(
        dub_near_start > dub_near_end + 0.4,
        "Reverse overdub of ascending 0.1->0.9 ramp must place higher amplitude near frame 16 ({dub_near_start}) than frame 240 ({dub_near_end})"
    );
    set_allow_pool_expansion(false);
}

/// Embedded `SamplerNode` `GraphMessage::LoadSample` on 66,560-frame (1.51s) stereo take
/// across pads `0..16` performs zero RT allocations, builds zero MIP-maps (`0 B` extra PSRAM), preserves
/// `zones` / `zone_articulations` capacity, and renders clean stereo + pitched bandlimited sinc audio.
#[cfg(feature = "super-nodes")]
#[test]
fn test_embedded_sampler_load_sample_zero_alloc_zero_mipmap_stereo_playback() {
    const RECORDED_STEREO_FRAMES: usize = 66_560;
    const PAD_COUNT: u8 = 16;
    const BASE_DRUM_NOTE: u8 = 36;
    const TARGET_PAD: u8 = 3;
    const TARGET_NOTE: u8 = BASE_DRUM_NOTE + TARGET_PAD;
    const PITCHED_UP_NOTE: u8 = TARGET_NOTE + 12;
    const LEFT_FREQ_HZ: f32 = 440.0;
    const RIGHT_FREQ_HZ: f32 = 660.0;
    const RENDER_BLOCKS: usize = 8;

    let _lock = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let prewarm_out = pool.get_audio_buffer(BLOCK_FRAMES, STEREO_CHANNELS);
    pool.return_audio_buffer(prewarm_out);
    let prewarm_midi = pool.get_midi_buffer();
    pool.return_midi_buffer(prewarm_midi);
    pool.set_expansion_policy(false);
    set_allow_pool_expansion(false);

    let host_sampler = crate::modules::sampler::SamplerNode::new(8);
    assert!(
        host_sampler.zones.capacity() >= usize::from(PAD_COUNT)
            && host_sampler.zone_articulations.capacity() >= usize::from(PAD_COUNT),
        "Default SamplerNode must pre-reserve >= 16 zones and zone_articulations"
    );

    let mut sampler = crate::modules::sampler::SamplerNode::new_embedded(8);
    sampler.vel_to_cutoff = 0.0;
    sampler.vel_to_cutoff_st = 0.0;
    sampler.cutoff = 1.0;
    sampler.activate(SAMPLE_RATE_44K, BLOCK_FRAMES);

    let initial_zones_cap = sampler.zones.capacity();
    let initial_art_cap = sampler.zone_articulations.capacity();
    assert_eq!(
        initial_zones_cap,
        crate::modules::sampler::SamplerNode::EMBEDDED_PREALLOC_ZONES
    );
    assert_eq!(
        initial_art_cap,
        crate::modules::sampler::SamplerNode::EMBEDDED_PREALLOC_ZONES
    );
    let zones_ptr_before = sampler.zones.as_ptr();
    let art_ptr_before = sampler.zone_articulations.as_ptr();

    let mut stereo_take = Vec::with_capacity(RECORDED_STEREO_FRAMES * STEREO_CHANNELS);
    for frame_idx in 0..RECORDED_STEREO_FRAMES {
        let t = (frame_idx as f32) / SAMPLE_RATE_44K_F32;
        stereo_take.push(libm::sinf(core::f32::consts::TAU * LEFT_FREQ_HZ * t) * 0.8);
        stereo_take.push(libm::sinf(core::f32::consts::TAU * RIGHT_FREQ_HZ * t) * 0.8);
    }
    let recorded_take_arc = Arc::new(stereo_take);
    let mut initial_pad_arcs: [Option<Arc<Vec<f32>>>; PAD_COUNT as usize] =
        core::array::from_fn(|p| Some(Arc::new(vec![0.15 * ((p as f32) + 1.0) / 16.0; 512])));
    let mut replacement_pad_arcs: [Option<Arc<Vec<f32>>>; PAD_COUNT as usize] =
        core::array::from_fn(|p| Some(Arc::new(vec![0.25 * ((p as f32) + 1.0) / 16.0; 512])));

    let ctx = ProcessContext::new(SAMPLE_RATE_44K_F32, STEREO_CHANNELS, u64::MAX);
    let mut unity_left = Vec::with_capacity(RENDER_BLOCKS * BLOCK_FRAMES);
    let mut unity_right = Vec::with_capacity(RENDER_BLOCKS * BLOCK_FRAMES);
    let mut pitched_left = Vec::with_capacity(RENDER_BLOCKS * BLOCK_FRAMES);
    let mut pitched_right = Vec::with_capacity(RENDER_BLOCKS * BLOCK_FRAMES);

    {
        let _rt_guard = crate::safety::RealTimeGuard::new();

        // Pass 1: Insert all 16 pads (0..16) with unique Arcs (strong_count == 1 when replaced in Pass 2).
        for (pad_idx, slot) in initial_pad_arcs.iter_mut().enumerate() {
            let note = BASE_DRUM_NOTE + (pad_idx as u8);
            let pad_arc = slot.take().expect("initial pad arc present");
            sampler.handle_message(GraphMessage::LoadSample {
                note,
                data: pad_arc,
                sample_rate: Some(SAMPLE_RATE_44K_F32),
                channels: Some(STEREO_CHANNELS),
                note_range: None,
                velocity_range: None,
                base_bpm: None,
                layer: 0,
            });
        }

        // Pass 2: Replace all 16 pads (0..16), loading the 66,560-frame (1.51s) stereo take onto pad=3 (note=39).
        for pad in 0..PAD_COUNT {
            let note = BASE_DRUM_NOTE + pad;
            let (data, note_range) = if pad == TARGET_PAD {
                (
                    Arc::clone(&recorded_take_arc),
                    Some((TARGET_NOTE, PITCHED_UP_NOTE)),
                )
            } else {
                let arc = replacement_pad_arcs[usize::from(pad)]
                    .take()
                    .expect("replacement arc present");
                (arc, None)
            };
            sampler.handle_message(GraphMessage::LoadSample {
                note,
                data,
                sample_rate: Some(SAMPLE_RATE_44K_F32),
                channels: Some(STEREO_CHANNELS),
                note_range,
                velocity_range: None,
                base_bpm: None,
                layer: 0,
            });
        }

        assert_eq!(sampler.zones.len(), usize::from(PAD_COUNT));
        assert_eq!(sampler.zone_articulations.len(), usize::from(PAD_COUNT));
        assert_eq!(sampler.zones.capacity(), initial_zones_cap);
        assert_eq!(sampler.zone_articulations.capacity(), initial_art_cap);
        assert_eq!(sampler.zones.as_ptr(), zones_ptr_before);
        assert_eq!(sampler.zone_articulations.as_ptr(), art_ptr_before);
        assert!(
            sampler
                .zone_articulations
                .iter()
                .all(|a| a.mip_map.is_none()),
            "Embedded ZeroAllocDirect policy must leave mip_map == None across all zones (0 B extra PSRAM)"
        );

        // Render unity playback (note = 39 / pad = 3) inside RealTimeGuard.
        sampler.handle_midi_event_impl(crate::events::TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: TARGET_NOTE,
                velocity: 1.0,
            },
        });
        for _ in 0..RENDER_BLOCKS {
            let out = sampler.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
            let raw = out[0].as_audio().expect("sampler stereo audio").as_raw();
            for (f, pair) in raw.as_chunks::<STEREO_CHANNELS>().0.iter().enumerate() {
                unity_left.push(pair[0]);
                unity_right.push(pair[1]);
                assert!(
                    pair[0].is_finite() && pair[1].is_finite(),
                    "non-finite sample at {f}"
                );
            }
            out.return_to_pool(&mut pool);
        }

        sampler.handle_message(GraphMessage::HardStop);

        // Render +12st upward-transposed playback (note = 51, 2.0x speed -> sinc_interp_bandlimited_strided with mip_map = None).
        sampler.handle_midi_event_impl(crate::events::TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: PITCHED_UP_NOTE,
                velocity: 1.0,
            },
        });
        for _ in 0..RENDER_BLOCKS {
            let out = sampler.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
            let raw = out[0]
                .as_audio()
                .expect("sampler pitched stereo audio")
                .as_raw();
            for pair in raw.as_chunks::<STEREO_CHANNELS>().0 {
                pitched_left.push(pair[0]);
                pitched_right.push(pair[1]);
            }
            out.return_to_pool(&mut pool);
        }
    }

    let mut retired_gc_count = 0usize;
    while let Some(status) = sampler.poll_status_impl() {
        if matches!(
            status,
            crate::status::StatusUpdate::GarbageCollection { .. }
        ) {
            retired_gc_count += 1;
        }
    }
    assert_eq!(
        retired_gc_count,
        usize::from(PAD_COUNT),
        "All 16 replaced unique pad buffers must retire cleanly through garbage_rx without RT deallocation"
    );

    let unity_rms_l = super::compute_rms(&unity_left[256..]);
    let unity_rms_r = super::compute_rms(&unity_right[256..]);
    assert!(
        unity_rms_l > 0.25 && unity_rms_r > 0.25,
        "66,560-frame stereo take on pad=3 (note=39) with mip_map=None must render audible stereo audio (rms_l={unity_rms_l}, rms_r={unity_rms_r})"
    );
    let p440_l = super::goertzel_power(&unity_left[256..], LEFT_FREQ_HZ, SAMPLE_RATE_44K_F32);
    let p660_l = super::goertzel_power(&unity_left[256..], RIGHT_FREQ_HZ, SAMPLE_RATE_44K_F32);
    let p660_r = super::goertzel_power(&unity_right[256..], RIGHT_FREQ_HZ, SAMPLE_RATE_44K_F32);
    let p440_r = super::goertzel_power(&unity_right[256..], LEFT_FREQ_HZ, SAMPLE_RATE_44K_F32);
    assert!(
        p440_l > p660_l * 20.0 && p660_r > p440_r * 20.0,
        "Stereo L=440 Hz / R=660 Hz channel separation must be preserved (p440_l={p440_l}, p660_r={p660_r})"
    );

    let pitched_rms_l = super::compute_rms(&pitched_left[256..]);
    let pitched_rms_r = super::compute_rms(&pitched_right[256..]);
    let p880_l = super::goertzel_power(
        &pitched_left[256..],
        LEFT_FREQ_HZ * 2.0,
        SAMPLE_RATE_44K_F32,
    );
    let p1320_r = super::goertzel_power(
        &pitched_right[256..],
        RIGHT_FREQ_HZ * 2.0,
        SAMPLE_RATE_44K_F32,
    );
    assert!(
        pitched_rms_l > 0.25 && pitched_rms_r > 0.25 && p880_l > 1.0 && p1320_r > 1.0,
        "+12st playback via sinc_interp_bandlimited_strided (mip_map=None) must render clean 880/1320 Hz stereo (rms_l={pitched_rms_l}, rms_r={pitched_rms_r})"
    );
}
