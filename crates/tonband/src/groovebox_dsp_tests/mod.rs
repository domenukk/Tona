//! Behavioral DSP regression tests for groovebox looper, filter, and sequencer nodes.

mod engines;
mod varispeed;

use alloc::{boxed::Box, sync::Arc, vec, vec::Vec};

use crate::{
    buffer_pool::{AudioBufferPool, TEST_MUTEX, set_allow_pool_expansion},
    data_model::{
        AutomationLane, AutomationPoint, CurveType, HarmonyMarker, NoteEvent, Pattern, Scale,
        SequencerData,
    },
    events::MidiEvent,
    graph::{DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext, Transport},
    modules::{
        dj_freeze::{DjFreezeNode, EMBEDDED_FREEZE_FRAMES},
        filter_selection::FilterSelectionNode,
        live_looper::LiveLooperNode,
        performance_fx::{
            EMBEDDED_STUTTER_FRAMES, EMBEDDED_TAPE_FRAMES, PITCH_RISE_INIT_OFFSET,
            PerformanceFxNode,
        },
        sequencer::SequencerNode,
    },
};

pub const SAMPLE_RATE_44K: f64 = 44_100.0;
pub const SAMPLE_RATE_44K_F32: f32 = 44_100.0;
pub const STEREO_CHANNELS: usize = 2;
pub const MONO_CHANNELS: usize = 1;
pub const BLOCK_FRAMES: usize = 256;
const PSRAM_SPILLOVER_BYTES: usize = 163_840;
const MIN_EMBEDDED_LOOPER_STEREO_SAMPLES: usize = 235_200;
const MAX_RP2350_LOOPER_PSRAM_BYTES: usize = 1_450_000;
const MAX_INLINE_NODE_BYTES: usize = 1024;

pub fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|s| s * s).sum();
    libm::sqrtf(sum_sq / (samples.len() as f32))
}

pub fn goertzel_power(signal: &[f32], freq_hz: f32, sample_rate: f32) -> f64 {
    let n = signal.len();
    if n == 0 {
        return 0.0;
    }
    let omega = core::f64::consts::TAU * f64::from(freq_hz) / f64::from(sample_rate);
    let coeff = 2.0 * libm::cos(omega);
    let (mut s_prev, mut s_prev2) = (0.0_f64, 0.0_f64);
    for (i, &x) in signal.iter().enumerate() {
        let hann = 0.5 - 0.5 * libm::cos(core::f64::consts::TAU * (i as f64) / (n as f64));
        let s = f64::from(x) * hann + coeff * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    s_prev * s_prev + s_prev2 * s_prev2 - coeff * s_prev * s_prev2
}

pub fn count_rising_zero_crossings(samples: &[f32]) -> Vec<f32> {
    let mut crossings = Vec::new();
    for i in 1..samples.len() {
        let prev = samples[i - 1];
        let curr = samples[i];
        if prev <= 0.0 && curr > 0.0 {
            let denom = (curr - prev).max(1e-9);
            crossings.push((i - 1) as f32 + (-prev / denom));
        }
    }
    crossings
}

/// Embedded looper capacity >= multi-bar stereo (> 160 KiB PSRAM threshold, <= 2 MiB steady-state), zero double-alloc on activate, & < 1 KiB inline struct.
#[test]
fn test_live_looper_embedded_capacity_and_inline_size() {
    const {
        assert!(LiveLooperNode::EMBEDDED_BASE_CAPACITY >= MIN_EMBEDDED_LOOPER_STEREO_SAMPLES);
    }
    let per_slab_bytes =
        core::hint::black_box(LiveLooperNode::EMBEDDED_BASE_CAPACITY) * core::mem::size_of::<i16>();
    let total_slab_bytes = per_slab_bytes * 3;
    assert!(
        per_slab_bytes > PSRAM_SPILLOVER_BYTES && total_slab_bytes <= MAX_RP2350_LOOPER_PSRAM_BYTES,
        "Embedded LiveLooper 3-slab pool ({total_slab_bytes} B, {per_slab_bytes} B/slab) must exceed 160 KiB PSRAM spillover threshold per slab while keeping cold-boot PSRAM headroom > 1 MiB"
    );
    let inline_bytes = core::hint::black_box(core::mem::size_of::<LiveLooperNode>());
    assert!(
        inline_bytes < MAX_INLINE_NODE_BYTES,
        "LiveLooperNode inline struct size ({inline_bytes}) must remain < 1024 bytes"
    );
    let mut looper = LiveLooperNode::new();
    looper.activate_impl(48_000.0, BLOCK_FRAMES);
    let ptr_before = looper.base_buffer.as_ptr();
    looper.activate_impl(48_000.0, BLOCK_FRAMES);
    assert_eq!(
        looper.base_buffer.as_ptr(),
        ptr_before,
        "LiveLooperNode::activate_impl must reuse matching buffer allocation in-place without double-allocating"
    );
    let mut emb = LiveLooperNode::new_embedded_pool();
    emb.activate_impl(44_100.0, BLOCK_FRAMES);
    let emb_ptr_before = emb.embedded_slabs.as_ref().expect("slabs").base.as_ptr();
    emb.activate_impl(44_100.0, BLOCK_FRAMES);
    assert_eq!(
        emb.embedded_slabs.as_ref().expect("slabs").base.as_ptr(),
        emb_ptr_before,
        "Embedded LiveLooperNode::activate_impl must reuse matching i16 slab allocation in-place"
    );
}

/// Dynamic automation wraps modulo `pattern_len_beats` across bars, disambiguates tracks, and scales [0,1] curves.
#[test]
fn test_dynamic_automation_loops_bars_disambiguates_tracks_and_scales_units() {
    let _lock = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut seq = SequencerNode::default();

    let mut data = SequencerData::default();
    let mut pat_t0 = Pattern {
        length: 16,
        ..Pattern::default()
    };
    let mut cutoff_t0 = AutomationLane::default();
    cutoff_t0.points.push(AutomationPoint {
        position_beats: 0.0,
        value: 0.0,
        curve: CurveType::Linear,
    });
    cutoff_t0.points.push(AutomationPoint {
        position_beats: 4.0,
        value: 1.0,
        curve: CurveType::Linear,
    });
    let mut res_t0 = AutomationLane::default();
    res_t0.points.push(AutomationPoint {
        position_beats: 0.0,
        value: 0.5,
        curve: CurveType::Hold,
    });
    let mut drive_t0 = AutomationLane::default();
    drive_t0.points.push(AutomationPoint {
        position_beats: 0.0,
        value: 0.8,
        curve: CurveType::Hold,
    });
    pat_t0.automation_lanes.push((
        SequencerNode::format_track_automation_target(0, "cutoff").into(),
        cutoff_t0,
    ));
    pat_t0.automation_lanes.push((
        SequencerNode::format_track_automation_target(0, "resonance").into(),
        res_t0,
    ));
    pat_t0.automation_lanes.push((
        SequencerNode::format_track_automation_target(0, "drive").into(),
        drive_t0,
    ));
    let mut res_t0_b = AutomationLane::default();
    res_t0_b.points.push(AutomationPoint {
        position_beats: 0.0,
        value: 0.75,
        curve: CurveType::Hold,
    });
    pat_t0.automation_lanes_b.push((
        SequencerNode::format_track_automation_target(0, "resonance").into(),
        res_t0_b,
    ));

    let mut pat_t1 = Pattern {
        length: 16,
        ..Pattern::default()
    };
    let mut cutoff_t1 = AutomationLane::default();
    cutoff_t1.points.push(AutomationPoint {
        position_beats: 0.0,
        value: 0.5,
        curve: CurveType::Hold,
    });
    pat_t1.automation_lanes.push((
        SequencerNode::format_track_automation_target(1, "cutoff").into(),
        cutoff_t1,
    ));

    let mut fill_pat_t1 = Pattern {
        length: 16,
        b_variation_active: true,
        ..Pattern::default()
    };
    let mut fill_res_t1_b = AutomationLane::default();
    fill_res_t1_b.points.push(AutomationPoint {
        position_beats: 0.0,
        value: 1.0,
        curve: CurveType::Hold,
    });
    let fill_only_target = SequencerNode::format_track_automation_target(1, "thru_resonance");
    fill_pat_t1
        .automation_lanes_b
        .push((fill_only_target.clone().into(), fill_res_t1_b));

    data.tracks[0].patterns[0] = pat_t0;
    data.tracks[1].patterns[0] = pat_t1;
    data.tracks[1].fill_patterns[0] = fill_pat_t1;
    seq.handle_message(GraphMessage::UpdateSequencer(Box::new(data.clone())));

    let def = seq.definition();
    assert!(
        def.outputs.iter().any(|p| p.name == fill_only_target),
        "add_dynamic_automation_ports must expose targets defined in fill_patterns / automation_lanes_b"
    );

    let samples_per_beat = (SAMPLE_RATE_44K * 60.0) / 120.0;
    let base_port = seq.track_count * 4 + 18;

    let transport_bar2 = Transport {
        playing: true,
        bpm: 120.0,
        position_samples: (5.0 * samples_per_beat) as i64,
        ..Transport::default()
    };
    let mut ctx_bar2 = ProcessContext::new(SAMPLE_RATE_44K_F32, STEREO_CHANNELS, u64::MAX);
    ctx_bar2.transport = &transport_bar2;
    let out_bar2 = seq.process_buffer(DataBatch::default(), 64, &mut pool, &ctx_bar2);

    let Some(DataValue::Audio(buf_t0_cut)) = out_bar2.get(base_port) else {
        panic!("Expected Audio buffer for track:0:cutoff");
    };
    let Some(DataValue::Audio(buf_t0_res)) = out_bar2.get(base_port + 1) else {
        panic!("Expected Audio buffer for track:0:resonance");
    };
    let Some(DataValue::Audio(buf_t0_drv)) = out_bar2.get(base_port + 2) else {
        panic!("Expected Audio buffer for track:0:drive");
    };
    let Some(DataValue::Audio(buf_t1_cut)) = out_bar2.get(base_port + 3) else {
        panic!("Expected Audio buffer for track:1:cutoff");
    };

    let expected_t0_hz = 20.0 * libm::powf(1000.0, 0.25);
    let got_t0_hz = buf_t0_cut.as_raw()[0];
    assert!(
        (got_t0_hz - expected_t0_hz).abs() < 5.0,
        "Bar 2 beat 5.0 must wrap to beat 1.0 and scale cutoff to ~{expected_t0_hz:.1} Hz, got {got_t0_hz:.2}"
    );
    assert!(
        (buf_t0_res.as_raw()[0] - 2.0).abs() < 0.05,
        "Normalized resonance 0.5 must scale by MAX_LADDER_RES=4.0 to 2.0, got {}",
        buf_t0_res.as_raw()[0]
    );
    assert!(
        (buf_t0_drv.as_raw()[0] - 8.0).abs() < 0.05,
        "Normalized drive 0.8 must scale to 8.0, got {}",
        buf_t0_drv.as_raw()[0]
    );
    let expected_t1_hz = 20.0 * libm::powf(1000.0, 0.5);
    let got_t1_hz = buf_t1_cut.as_raw()[0];
    assert!(
        (got_t1_hz - expected_t1_hz).abs() < 5.0,
        "Track 1 cutoff must stay independent at ~{expected_t1_hz:.1} Hz, got {got_t1_hz:.2}"
    );
    out_bar2.return_to_pool(&mut pool);

    // Activate B-variation on track 0 + global fill_mode on track 1
    data.tracks[0].patterns[0].b_variation_active = true;
    data.fill_mode = true;
    seq.handle_message(GraphMessage::UpdateSequencer(Box::new(data)));
    let out_fill_b = seq.process_buffer(DataBatch::default(), 64, &mut pool, &ctx_bar2);
    let Some(DataValue::Audio(buf_t0_res_b)) = out_fill_b.get(base_port + 1) else {
        panic!("Expected Audio buffer for track:0:resonance B-variation");
    };
    let Some(DataValue::Audio(buf_t1_fill_res)) = out_fill_b.get(base_port + 4) else {
        panic!("Expected Audio buffer for fill-only track:1:thru_resonance");
    };
    assert!(
        (buf_t0_res_b.as_raw()[0] - 3.0).abs() < 0.05,
        "B-variation resonance 0.75 must evaluate via active_automation_lanes() to 3.0, got {}",
        buf_t0_res_b.as_raw()[0]
    );
    assert!(
        (buf_t1_fill_res.as_raw()[0] - 4.0).abs() < 0.05,
        "Fill-pattern B-variation thru_resonance 1.0 must scale to 4.0 during fill_mode, got {}",
        buf_t1_fill_res.as_raw()[0]
    );
    out_fill_b.return_to_pool(&mut pool);
    set_allow_pool_expansion(false);
}

/// `FilterSelectionNode` supports Audio modulation on port 4 (`drive`) and `"bypass"` parameter.
#[test]
fn test_filter_selection_audio_drive_and_bypass() {
    let _lock = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = crate::test_utils::make_context(STEREO_CHANNELS, SAMPLE_RATE_44K);

    let mut node = FilterSelectionNode::default();
    node.activate_impl(SAMPLE_RATE_44K, BLOCK_FRAMES);
    node.set_parameter("cutoff", DataValue::Control(120.0));
    node.set_parameter("oversample", DataValue::Control(0.0));

    let mut filtered_rms = 0.0_f32;
    for _ in 0..6 {
        let in_buf = crate::test_utils::sine_buffer_with(
            &mut pool,
            5_000.0,
            0.8,
            BLOCK_FRAMES,
            STEREO_CHANNELS,
            SAMPLE_RATE_44K,
        );
        let out = node.process_buffer(
            DataBatch::new(vec![DataValue::Audio(in_buf)]),
            BLOCK_FRAMES,
            &mut pool,
            &ctx,
        );
        filtered_rms = compute_rms(out[0].as_audio().expect("audio").as_raw());
        out.return_to_pool(&mut pool);
    }
    assert!(filtered_rms < 0.05);

    node.set_parameter("bypass", DataValue::Control(1.0));
    assert!(
        node.is_bypassed(),
        "FilterSelectionNode must report is_bypassed() == true when bypass=1.0"
    );
    let dry_in = crate::test_utils::sine_buffer_with(
        &mut pool,
        5_000.0,
        0.8,
        BLOCK_FRAMES,
        STEREO_CHANNELS,
        SAMPLE_RATE_44K,
    );
    let expected_rms = compute_rms(dry_in.as_raw());
    let bypassed_out = node.process_buffer(
        DataBatch::new(vec![DataValue::Audio(dry_in)]),
        BLOCK_FRAMES,
        &mut pool,
        &ctx,
    );
    let bypassed_rms = compute_rms(bypassed_out[0].as_audio().expect("audio").as_raw());
    bypassed_out.return_to_pool(&mut pool);
    assert!(
        (bypassed_rms - expected_rms).abs() < 0.02,
        "Bypassed FilterSelectionNode must pass dry stereo audio unchanged (expected {expected_rms}, got {bypassed_rms})"
    );

    let mut node_clean = FilterSelectionNode::default();
    node_clean.activate_impl(SAMPLE_RATE_44K, BLOCK_FRAMES);
    node_clean.set_parameter("oversample", DataValue::Control(0.0));

    let mut node_driven = FilterSelectionNode::default();
    node_driven.activate_impl(SAMPLE_RATE_44K, BLOCK_FRAMES);
    node_driven.set_parameter("oversample", DataValue::Control(0.0));

    let ctx_mono = crate::test_utils::make_context(MONO_CHANNELS, SAMPLE_RATE_44K);
    let mut clean_out_vec = Vec::new();
    let mut driven_out_vec = Vec::new();
    for _ in 0..4 {
        let in_c = crate::test_utils::sine_buffer_with(
            &mut pool,
            440.0,
            0.7,
            BLOCK_FRAMES,
            MONO_CHANNELS,
            SAMPLE_RATE_44K,
        );
        let mut drv_zero = pool.get_audio_buffer(BLOCK_FRAMES, MONO_CHANNELS);
        drv_zero.as_raw_mut().fill(0.0);
        let out_c = node_clean.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(in_c),
                DataValue::Control(0.0),
                DataValue::Control(16_000.0),
                DataValue::Control(0.0),
                DataValue::Audio(drv_zero),
            ]),
            BLOCK_FRAMES,
            &mut pool,
            &ctx_mono,
        );
        clean_out_vec.clear();
        clean_out_vec.extend_from_slice(out_c[0].as_audio().expect("audio").as_raw());
        out_c.return_to_pool(&mut pool);

        let in_d = crate::test_utils::sine_buffer_with(
            &mut pool,
            440.0,
            0.7,
            BLOCK_FRAMES,
            MONO_CHANNELS,
            SAMPLE_RATE_44K,
        );
        let mut drv_high = pool.get_audio_buffer(BLOCK_FRAMES, MONO_CHANNELS);
        drv_high.as_raw_mut().fill(9.0);
        let out_d = node_driven.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(in_d),
                DataValue::Control(0.0),
                DataValue::Control(16_000.0),
                DataValue::Control(0.0),
                DataValue::Audio(drv_high),
            ]),
            BLOCK_FRAMES,
            &mut pool,
            &ctx_mono,
        );
        driven_out_vec.clear();
        driven_out_vec.extend_from_slice(out_d[0].as_audio().expect("audio").as_raw());
        out_d.return_to_pool(&mut pool);
    }

    let diff_rms = compute_rms(
        &clean_out_vec
            .iter()
            .zip(&driven_out_vec)
            .map(|(a, b)| a - b)
            .collect::<Vec<_>>(),
    );
    assert!(
        diff_rms > 0.05,
        "Audio modulation on FilterSelectionNode port 4 (drive=9.0 vs 0.0) must audibly saturate signal, got diff_rms={diff_rms}"
    );
    set_allow_pool_expansion(false);
}

/// Drum MIDI notes (36, 39, 42, 46) preserved verbatim under C Minor & Harmony when `melodic_scale_follow` == false.
#[test]
fn test_melodic_scale_follow_preserves_drum_notes_under_c_minor() {
    let _lock = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut seq = SequencerNode::default();
    seq.song_mode = true;
    seq.song_sequence = vec![0];
    seq.song_harmony = vec![Some(HarmonyMarker {
        scale: Scale::Minor,
        root_note: 60,
    })];

    let mut data = SequencerData {
        scale: Scale::Minor,
        root_note: 60,
        ..SequencerData::default()
    };
    data.tracks[0].melodic_scale_follow = false;
    data.tracks[0].patterns[0].length = 4;
    data.tracks[0].patterns[0].transpose = 5;
    let drum_notes = [36_u8, 39, 42, 46];
    for (step, &note) in drum_notes.iter().enumerate() {
        data.tracks[0].patterns[0].add_note(NoteEvent {
            step: step as f32,
            note,
            note_index: 0,
            ..NoteEvent::default()
        });
    }

    data.tracks[1].melodic_scale_follow = true;
    data.tracks[1].patterns[0].length = 4;
    data.tracks[1].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 66,
        note_index: 0,
        ..NoteEvent::default()
    });

    seq.handle_message(GraphMessage::UpdateSequencer(Box::new(data)));

    let sps = (SAMPLE_RATE_44K * 60.0 / 120.0) / 4.0;
    let total_frames = (sps * 4.0) as usize + 64;
    let mut emitted_drums = Vec::new();
    let mut emitted_melodic = Vec::new();
    let mut pos: i64 = 0;

    while (pos as usize) < total_frames {
        let transport = Transport {
            playing: true,
            bpm: 120.0,
            position_samples: pos,
            ..Transport::default()
        };
        let mut ctx = ProcessContext::new(SAMPLE_RATE_44K_F32, STEREO_CHANNELS, u64::MAX);
        ctx.transport = &transport;
        let out = seq.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
        if let Some(DataValue::Midi(m0)) = out.get(0) {
            for ev in m0.as_vec() {
                if let MidiEvent::NoteOn { note, velocity, .. } = ev.event
                    && velocity > 0.0
                {
                    emitted_drums.push(note);
                }
            }
        }
        if let Some(DataValue::Midi(m1)) = out.get(1) {
            for ev in m1.as_vec() {
                if let MidiEvent::NoteOn { note, velocity, .. } = ev.event
                    && velocity > 0.0
                {
                    emitted_melodic.push(note);
                }
            }
        }
        out.return_to_pool(&mut pool);
        pos += BLOCK_FRAMES as i64;
    }

    assert_eq!(
        &emitted_drums[..4],
        &drum_notes,
        "Drum track with melodic_scale_follow=false must preserve GM drum notes [36, 39, 42, 46] verbatim under C Minor"
    );
    assert_ne!(
        emitted_melodic[0], 66,
        "Melodic track with melodic_scale_follow=true must quantize F#4 (66) into C Minor"
    );
    set_allow_pool_expansion(false);
}

/// `SequencerNode` `"transport_speed"` supports forward (1x), half (0.5x), double (2x), reverse (-1x), and halt (0x).
#[test]
fn test_sequencer_transport_speed_forward_half_double_reverse_and_halt() {
    let _lock = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    let mut run_with_speed = |speed: f32, blocks: usize| -> Vec<(usize, u8)> {
        let mut seq = SequencerNode::default();
        let mut data = SequencerData::default();
        data.tracks[0].patterns[0].length = 4;
        for (step, &note) in [60_u8, 62, 64, 67].iter().enumerate() {
            data.tracks[0].patterns[0].add_note(NoteEvent {
                step: step as f32,
                note,
                ..NoteEvent::default()
            });
        }
        seq.handle_message(GraphMessage::UpdateSequencer(Box::new(data)));
        seq.set_parameter("transport_speed", DataValue::Control(speed));

        let mut hits = Vec::new();
        for b in 0..blocks {
            let start_sample = (b * BLOCK_FRAMES) as i64;
            let transport = Transport {
                playing: true,
                bpm: 120.0,
                position_samples: start_sample,
                ..Transport::default()
            };
            let mut ctx = ProcessContext::new(SAMPLE_RATE_44K_F32, STEREO_CHANNELS, u64::MAX);
            ctx.transport = &transport;
            let out = seq.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
            if let Some(DataValue::Midi(m0)) = out.get(0) {
                for ev in m0.as_vec() {
                    if let MidiEvent::NoteOn { note, velocity, .. } = ev.event
                        && velocity > 0.0
                    {
                        hits.push((b * BLOCK_FRAMES + ev.timing as usize, note));
                    }
                }
            }
            out.return_to_pool(&mut pool);
        }
        hits
    };

    let fwd_1x = run_with_speed(1.0, 90);
    let fwd_half = run_with_speed(0.5, 90);
    let fwd_double = run_with_speed(2.0, 90);
    let rev_1x = run_with_speed(-1.0, 90);
    let halted = run_with_speed(0.0, 90);

    assert_eq!(
        halted.len(),
        0,
        "transport_speed=0.0 must halt step emission cleanly"
    );
    let fwd_notes: Vec<u8> = fwd_1x.iter().take(4).map(|&(_, n)| n).collect();
    assert_eq!(fwd_notes, vec![60, 62, 64, 67]);

    let rev_notes: Vec<u8> = rev_1x.iter().take(4).map(|&(_, n)| n).collect();
    assert_eq!(
        rev_notes,
        vec![67, 64, 62, 60],
        "Negative transport_speed (-1.0) must emit pattern steps in reverse order"
    );

    let step1_1x = fwd_1x[1].0 as f32;
    let step1_half = fwd_half[1].0 as f32;
    let step1_double = fwd_double[1].0 as f32;
    assert!(
        (step1_half - 2.0 * step1_1x).abs() < 8.0,
        "Half speed (0.5x) step spacing ({step1_half}) must be 2x normal ({step1_1x})"
    );
    assert!(
        (step1_double - 0.5 * step1_1x).abs() < 8.0,
        "Double speed (2.0x) step spacing ({step1_double}) must be 0.5x normal ({step1_1x})"
    );
    set_allow_pool_expansion(false);
}

/// Pattern `swing_override = Some(0.0)` overrides global `groove_amount` and `pattern.swing` to straight 16ths.
#[test]
fn test_pattern_swing_override_zero_forces_straight_timing() {
    let _lock = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    let mut step1_frame_for_override = |swing_override: Option<f32>| -> usize {
        let mut seq = SequencerNode::default();
        let mut data = SequencerData {
            groove_amount: 0.65,
            ..SequencerData::default()
        };
        data.tracks[0].patterns[0].length = 4;
        data.tracks[0].patterns[0].swing = 0.55;
        data.tracks[0].patterns[0].swing_override = swing_override;
        data.tracks[0].patterns[0].add_note(NoteEvent {
            step: 1.0,
            note: 60,
            ..NoteEvent::default()
        });
        seq.handle_message(GraphMessage::UpdateSequencer(Box::new(data)));

        for b in 0..40 {
            let transport = Transport {
                playing: true,
                bpm: 120.0,
                position_samples: (b * BLOCK_FRAMES) as i64,
                ..Transport::default()
            };
            let mut ctx = ProcessContext::new(SAMPLE_RATE_44K_F32, STEREO_CHANNELS, u64::MAX);
            ctx.transport = &transport;
            let out = seq.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
            if let Some(DataValue::Midi(m0)) = out.get(0) {
                for ev in m0.as_vec() {
                    if let MidiEvent::NoteOn { velocity, .. } = ev.event
                        && velocity > 0.0
                    {
                        let frame = b * BLOCK_FRAMES + ev.timing as usize;
                        out.return_to_pool(&mut pool);
                        return frame;
                    }
                }
            }
            out.return_to_pool(&mut pool);
        }
        panic!("Step 1 never fired");
    };

    let swung_frame = step1_frame_for_override(None);
    let straight_frame = step1_frame_for_override(Some(0.0));
    let exact_straight_sps = ((SAMPLE_RATE_44K * 60.0 / 120.0) / 4.0).ceil() as usize;

    assert!(swung_frame > exact_straight_sps + 200);
    assert!(
        straight_frame.abs_diff(exact_straight_sps) <= 2,
        "swing_override=Some(0.0) must override global swing to straight step boundary ({straight_frame} vs {exact_straight_sps})"
    );
    set_allow_pool_expansion(false);
}

/// `generate_euclidean_notes` never fires duplicate ghost notes when `pattern.notes` already carries notes.
#[test]
fn test_no_euclidean_ghost_hits_when_pattern_carries_notes() {
    let _lock = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut seq = SequencerNode::default();

    let mut data = SequencerData::default();
    data.tracks[0].euclidean.steps = 16;
    data.tracks[0].euclidean.hits = 4;
    data.tracks[0].euclidean.offset = 0;
    data.tracks[0].euclidean.probability = 1.0;

    data.tracks[0].patterns[0].length = 16;
    for &step in &[1.0_f32, 5.0, 9.0, 13.0] {
        data.tracks[0].patterns[0].add_note(NoteEvent {
            step,
            note: 38,
            ..NoteEvent::default()
        });
    }
    seq.handle_message(GraphMessage::UpdateSequencer(Box::new(data)));

    let sps = (SAMPLE_RATE_44K * 60.0 / 120.0) / 4.0;
    let loop_samples = (16.0 * sps) as usize;
    let blocks = loop_samples / BLOCK_FRAMES;
    let mut fired_notes = Vec::new();

    for b in 0..blocks {
        let transport = Transport {
            playing: true,
            bpm: 120.0,
            position_samples: (b * BLOCK_FRAMES) as i64,
            ..Transport::default()
        };
        let mut ctx = ProcessContext::new(SAMPLE_RATE_44K_F32, STEREO_CHANNELS, u64::MAX);
        ctx.transport = &transport;
        let out = seq.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
        if let Some(DataValue::Midi(m0)) = out.get(0) {
            for ev in m0.as_vec() {
                if let MidiEvent::NoteOn { note, velocity, .. } = ev.event
                    && velocity > 0.0
                {
                    fired_notes.push(note);
                }
            }
        }
        out.return_to_pool(&mut pool);
    }

    assert_eq!(
        fired_notes,
        vec![38, 38, 38, 38],
        "Pattern with explicit notes must emit ONLY its 4 notes (38) and zero Euclidean ghost notes (36), got {fired_notes:?}"
    );
    set_allow_pool_expansion(false);
}

/// `LiveLooper` `feedback` attenuates Layers 1–8 on overdub AND `speed != 1.0x` keeps overdubbing active.
#[test]
fn test_live_looper_feedback_across_layers_and_varispeed_overdub() {
    let _lock = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut looper = LiveLooperNode::new();
    let ctx = ProcessContext::new(SAMPLE_RATE_44K_F32, STEREO_CHANNELS, u64::MAX);

    let mut in_rec = pool.get_audio_buffer(BLOCK_FRAMES, STEREO_CHANNELS);
    in_rec.as_raw_mut().fill(0.8);
    let out_r = looper.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(in_rec),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
        ]),
        BLOCK_FRAMES,
        &mut pool,
        &ctx,
    );
    out_r.return_to_pool(&mut pool);

    let in_stop = pool.get_audio_buffer_zeroed(16, STEREO_CHANNELS);
    let out_s = looper.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(in_stop),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
        ]),
        16,
        &mut pool,
        &ctx,
    );
    out_s.return_to_pool(&mut pool);
    assert_eq!(looper.loop_length, BLOCK_FRAMES);

    let in_silent_dub = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS);
    let out_dub = looper.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(in_silent_dub),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(0.5),
        ]),
        BLOCK_FRAMES,
        &mut pool,
        &ctx,
    );
    out_dub.return_to_pool(&mut pool);

    let in_check = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS);
    let out_chk = looper.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(in_check),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(0.5),
        ]),
        BLOCK_FRAMES,
        &mut pool,
        &ctx,
    );
    let after_fb_rms = compute_rms(out_chk[0].as_audio().expect("audio").as_raw());
    out_chk.return_to_pool(&mut pool);
    assert!(
        after_fb_rms < 0.50 && after_fb_rms > 0.25,
        "Feedback=0.5 on Pass 1 must attenuate loop from 0.8 to ~0.4 (got rms={after_fb_rms})"
    );

    looper.handle_message_impl(GraphMessage::Custom(Arc::new(
        crate::modules::live_looper::LiveLooperCommand::ClearLoop,
    )));
    let in_base_zero = pool.get_audio_buffer_zeroed(128, STEREO_CHANNELS);
    let o1 = looper.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(in_base_zero),
            DataValue::Control(1.0),
        ]),
        128,
        &mut pool,
        &ctx,
    );
    o1.return_to_pool(&mut pool);
    let in_stop2 = pool.get_audio_buffer_zeroed(4, STEREO_CHANNELS);
    let o2 = looper.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(in_stop2),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
        ]),
        4,
        &mut pool,
        &ctx,
    );
    o2.return_to_pool(&mut pool);

    let mut in_half_dub = pool.get_audio_buffer(BLOCK_FRAMES, STEREO_CHANNELS);
    in_half_dub.as_raw_mut().fill(0.6);
    let o3 = looper.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(in_half_dub),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(0.5),
        ]),
        BLOCK_FRAMES,
        &mut pool,
        &ctx,
    );
    o3.return_to_pool(&mut pool);
    assert!(
        looper.is_recording,
        "LiveLooper must NOT cancel is_recording when overdubbing at speed=0.5x"
    );

    let in_verify = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS);
    let o4 = looper.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(in_verify),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(0.5),
        ]),
        BLOCK_FRAMES,
        &mut pool,
        &ctx,
    );
    let half_dub_rms = compute_rms(o4[0].as_audio().expect("audio").as_raw());
    o4.return_to_pool(&mut pool);
    assert!(
        half_dub_rms > 0.15,
        "Half-speed overdub must record audible signal into loop, got rms={half_dub_rms}"
    );
    set_allow_pool_expansion(false);
}

#[test]
fn test_psram_headroom_performance_fx_and_dj_freeze_activate_and_embedded_caps() {
    const MAX_EMBEDDED_FRAMES: usize = 22_050;
    const RP2350_PSRAM_THRESHOLD_BYTES: usize = 16_384;

    const {
        assert!(EMBEDDED_STUTTER_FRAMES <= MAX_EMBEDDED_FRAMES);
        assert!(EMBEDDED_TAPE_FRAMES <= MAX_EMBEDDED_FRAMES);
        assert!(EMBEDDED_FREEZE_FRAMES <= MAX_EMBEDDED_FRAMES);
        assert!(EMBEDDED_TAPE_FRAMES as f32 >= PITCH_RISE_INIT_OFFSET * 2.0);
    }

    let perf_stutter_bytes = core::hint::black_box(EMBEDDED_STUTTER_FRAMES)
        * STEREO_CHANNELS
        * core::mem::size_of::<f32>();
    let perf_tape_bytes =
        core::hint::black_box(EMBEDDED_TAPE_FRAMES) * STEREO_CHANNELS * core::mem::size_of::<f32>();
    let freeze_bytes = core::hint::black_box(EMBEDDED_FREEZE_FRAMES)
        * STEREO_CHANNELS
        * core::mem::size_of::<f32>();
    assert!(
        perf_stutter_bytes > RP2350_PSRAM_THRESHOLD_BYTES
            && perf_tape_bytes > RP2350_PSRAM_THRESHOLD_BYTES
            && freeze_bytes > RP2350_PSRAM_THRESHOLD_BYTES,
        "Embedded PerformanceFx & DjFreeze buffers must stay > 16 KiB PSRAM routing threshold so 0 B spills into internal SRAM"
    );
    assert_eq!(perf_stutter_bytes + perf_tape_bytes, 352_800);
    assert_eq!(freeze_bytes, 88_200);

    let mut perf = PerformanceFxNode::default();
    perf.stutter_buffer[0] = 0.75;
    perf.stutter_write_ptr = 64;
    perf.activate(48_000.0, BLOCK_FRAMES);
    assert_eq!(
        perf.stutter_write_ptr, 0,
        "PerformanceFxNode::activate must reset cursors and prepare buffers"
    );
    assert!(
        (perf.sample_rate - 48_000.0).abs() < f32::EPSILON,
        "PerformanceFxNode::activate must sync sample_rate"
    );
    assert!(
        perf.stutter_buffer[0].abs() < f32::EPSILON,
        "PerformanceFxNode::activate must clear stutter_buffer in-place"
    );

    let mut freeze = DjFreezeNode::default();
    freeze.activate(44_100.0, BLOCK_FRAMES);
    assert_eq!(
        freeze.buffer_sample_rate, 44_100,
        "DjFreezeNode::activate must pre-configure buffer_sample_rate off the RT path"
    );

    let _lock = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE_44K_F32, STEREO_CHANNELS, 0);

    perf.apply_embedded_buffer_caps();
    freeze.apply_embedded_buffer_cap(SAMPLE_RATE_44K);
    for blk in 0..100 {
        let mut in_buf = pool.get_audio_buffer(BLOCK_FRAMES, STEREO_CHANNELS);
        for (i, frame) in in_buf.frames_iter_mut().enumerate() {
            let s = libm::sinf((blk * BLOCK_FRAMES + i) as f32 * 0.04) * 0.7;
            frame[0] = s;
            frame[1] = s;
        }
        let mut perf_batch = DataBatch::with_capacity_and_pool(11, &mut pool);
        perf_batch.push_with_pool(DataValue::Audio(in_buf), &mut pool);
        perf_batch.push_with_pool(
            DataValue::Control(if blk > 50 { 1.0 } else { 0.0 }),
            &mut pool,
        );
        perf_batch.push_with_pool(DataValue::Control(0.0), &mut pool);
        perf_batch.push_with_pool(DataValue::Control(0.0), &mut pool);
        perf_batch.push_with_pool(DataValue::Control(0.0), &mut pool);
        perf_batch.push_with_pool(DataValue::Control(0.0), &mut pool);
        perf_batch.push_with_pool(
            DataValue::Control(if blk > 25 { 1.0 } else { 0.0 }),
            &mut pool,
        );
        perf_batch.push_with_pool(DataValue::Control(2.0), &mut pool);
        perf_batch.push_with_pool(DataValue::Control(0.0), &mut pool);
        perf_batch.push_with_pool(
            DataValue::Control(if blk > 75 { 1.0 } else { 0.0 }),
            &mut pool,
        );
        perf_batch.push_with_pool(DataValue::Control(1.0), &mut pool);
        let perf_out = perf.process_buffer(perf_batch, BLOCK_FRAMES, &mut pool, &ctx);
        let mut perf_vec = perf_out.into_inner();
        let perf_audio = perf_vec.swap_remove(0);
        pool.return_data_value_vec(perf_vec);

        let freeze_batch = DataBatch::new(vec![
            perf_audio,
            DataValue::Control(if blk > 60 { 1.0 } else { 0.0 }),
            DataValue::Control(0.4),
            DataValue::Control(120.0),
            DataValue::Control(25.0),
            DataValue::Control(7.0),
            DataValue::Control(0.5),
        ]);
        let freeze_out = freeze.process_buffer(freeze_batch, BLOCK_FRAMES, &mut pool, &ctx);
        let raw = freeze_out[0].as_audio().expect("freeze audio out").as_raw();
        assert!(raw.iter().all(|v| v.is_finite()));
        freeze_out.return_to_pool(&mut pool);
    }
    set_allow_pool_expansion(false);
}
