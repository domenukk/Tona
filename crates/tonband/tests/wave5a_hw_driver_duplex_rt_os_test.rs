//! Wave 5A integration & Gate R verification suite:
//! - Unified `tonband::hw` backend trait, options, latency estimation, and `HeadlessHwDriver`
//! - Full-duplex `AudioInNode -> AmplifierNode -> Master` 440 Hz sine path through `HeadlessHwDriver`
//! - Full-duplex live hardware input wiring in `RealtimeAudioDriver` / `AudioThreadContext`
//! - End-to-end 257-frame MTDM hardware loopback calibration (`HeadlessHwDriver` + `HardwarePingNode`)
//! - `AudioRouteManager` live 64-sample `cos^2` / `sin^2` route-change declick inside `AudioThreadContext`
//! - CPAL SIMD PCM format negotiation & conversion (`F32`/`I32`/`I16`/`U16`)
//! - Real OS RT thread promotion (`promote_current_audio_thread_with_outcome`), Mach tick math,
//!   and `enable_windows_high_resolution_timer`

#![cfg(feature = "realtime-cpal")]

use std::{
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use spin::Mutex;
#[cfg(target_os = "linux")]
use tonband::engine::rt_os::RtOsTarget;
use tonband::{
    AudioCommand, AudioThreadState, DataBatch, DataType, DataValue, GraphNode, NodeDefinition,
    NodeId, PortDefinition, ProcessContext, RealtimeAudioCommand, RealtimeAudioConfig,
    RealtimeAudioDriver, StatusQueue, StatusUpdate,
    buffer_pool::AudioBufferPool,
    commands::RenderWire,
    dsp::mtdm::MtdmStatus,
    enable_windows_high_resolution_timer,
    engine::{
        rt_os::{
            AudioRouteTransportState, ROUTE_DECLICK_SAMPLES, RouteChangeEvent, RtThreadConfig,
            ns_to_mach_ticks, promote_current_audio_thread,
            promote_current_audio_thread_with_outcome,
        },
        types::CommandReceiver,
    },
    graph::{ExecutionUnit, PortType},
    hw::{
        HeadlessHwDriver, HwBackendKind, HwDriver, HwDuplexMode, HwOptions, HwSampleFormat,
        compute_hw_latency_estimate, decode_cpal_i16_to_f32, decode_cpal_i32_to_f32,
        decode_cpal_u16_to_f32, encode_f32_to_cpal_i16, encode_f32_to_cpal_i32,
        encode_f32_to_cpal_u16, negotiate_cpal_sample_format,
    },
    modules::{
        amplifier::AmplifierNode, audio_in::AudioInNode, hardware_ping::HardwarePingNode,
        oscillator::OscillatorNode,
    },
    realtime::DEFAULT_SYNTH_GAIN,
};

const TEST_SAMPLE_RATE_HZ: u32 = 48_000;
const TEST_PERIOD_FRAMES: usize = 128;
const STEREO_CH: usize = 2;

struct EmptyCmdReceiver;
impl CommandReceiver for EmptyCmdReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

/// Transparent pass-through probe node that copies incoming audio samples into an SPSC ring
/// so tests can assert sample-exact data delivered by `AudioInNode` inside `AudioThreadState`.
#[derive(Debug)]
struct CaptureProbeNode {
    tx: Mutex<rtrb::Producer<f32>>,
}

impl GraphNode for CaptureProbeNode {
    tonband::impl_graph_node_as_any!();

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: String::from("CaptureProbe"),
            inputs: vec![PortDefinition::new(
                "in",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Audio input",
            )],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Pass-through output",
            )],
        }
    }

    fn process_buffer(
        &mut self,
        mut inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        let out_buf = match inputs.take(0) {
            Some(DataValue::Audio(buf)) => {
                let raw = buf.as_raw();
                let mut tx = self.tx.lock();
                for &sample in raw {
                    if let Err(err) = tx.push(sample) {
                        panic!("CaptureProbeNode ring overflow during test: {err}");
                    }
                }
                buf
            }
            Some(other) => {
                other.recycle(pool);
                pool.get_audio_buffer_zeroed(frames, ctx.channels)
            }
            None => pool.get_audio_buffer_zeroed(frames, ctx.channels),
        };
        DataBatch::new(vec![DataValue::Audio(out_buf)])
    }
}

fn generate_stereo_sine(frames: usize, sample_rate_hz: f32, freq_hz: f32, amp: f32) -> Vec<f32> {
    let mut pcm = Vec::with_capacity(frames * STEREO_CH);
    for n in 0..frames {
        let phase = 2.0 * core::f32::consts::PI * freq_hz * (n as f32) / sample_rate_hz;
        pcm.push(amp * libm::sinf(phase));
        pcm.push(-amp * libm::cosf(phase));
    }
    pcm
}

const fn wire(
    source: NodeId,
    source_port: usize,
    target: NodeId,
    target_port: usize,
) -> RenderWire {
    RenderWire {
        source,
        source_port,
        target,
        target_port,
        feedback: false,
    }
}

#[test]
fn test_headless_hw_driver_full_duplex_audio_in_to_amplifier_sine_440hz() {
    const GAIN: f32 = 1.5;
    const AMP: f32 = 0.25;
    const NUM_CYCLES: usize = 4;
    const TOTAL_FRAMES: usize = TEST_PERIOD_FRAMES * NUM_CYCLES;

    let mut state = AudioThreadState::new(STEREO_CH, f64::from(TEST_SAMPLE_RATE_HZ));
    let audio_in_id = NodeId::new();
    let amp_id = NodeId::new();

    let audio_in_node = AudioInNode::default();
    let audio_in_def = audio_in_node.definition();
    let mut amp_node = AmplifierNode::default();
    amp_node.gain = GAIN;
    amp_node.pan = 0.0;
    let amp_def = amp_node.definition();

    assert!(state.handle_command(AudioCommand::SpawnNode(
        audio_in_id,
        Box::new(audio_in_node),
    )));
    assert!(state.handle_command(AudioCommand::SpawnNode(amp_id, Box::new(amp_node))));
    assert!(state.handle_command(AudioCommand::UpdateTopology {
        wires: vec![wire(audio_in_id, 0, amp_id, 0)],
        execution_order: vec![
            vec![ExecutionUnit::Node(audio_in_id)],
            vec![ExecutionUnit::Node(amp_id)],
        ],
        definitions: vec![(audio_in_id, audio_in_def), (amp_id, amp_def)],
        modulations: Vec::new(),
    }));
    assert!(state.handle_command(AudioCommand::SetMasterOutput(Some(amp_id))));
    assert!(!state.handle_command(AudioCommand::UpdateParam(amp_id, "gain".into(), GAIN,)));
    state.pending_rebuild = true;

    let options = HwOptions {
        backend: HwBackendKind::Headless,
        sample_rate_hz: TEST_SAMPLE_RATE_HZ,
        period_frames: TEST_PERIOD_FRAMES as u32,
        nperiods: 2,
        input_channels: STEREO_CH as u16,
        output_channels: STEREO_CH as u16,
        duplex_mode: HwDuplexMode::FullDuplex,
        ..HwOptions::default()
    };

    let receiver = EmptyCmdReceiver;
    let mut driver = HeadlessHwDriver::new(&options, move |out, hw_in, meta| {
        assert_eq!(meta.frames, TEST_PERIOD_FRAMES);
        assert_eq!(meta.sample_rate_hz, TEST_SAMPLE_RATE_HZ);
        assert_eq!(meta.input_channels, STEREO_CH);
        assert_eq!(meta.output_channels, STEREO_CH);
        assert!(
            hw_in.is_some(),
            "FullDuplex headless driver must pass input"
        );
        state.process(out, hw_in, &receiver);
    });

    assert_eq!(driver.backend_kind(), HwBackendKind::Headless);
    assert_eq!(driver.sample_rate(), TEST_SAMPLE_RATE_HZ);
    assert_eq!(driver.period_frames(), TEST_PERIOD_FRAMES as u32);
    assert_eq!(driver.input_channels(), STEREO_CH as u16);
    assert_eq!(driver.output_channels(), STEREO_CH as u16);
    assert_eq!(driver.xrun_count(), 0);

    let sine_in = generate_stereo_sine(TOTAL_FRAMES, TEST_SAMPLE_RATE_HZ as f32, 440.0, AMP);
    driver.push_input_samples(&sine_in);

    let mut rendered = Vec::with_capacity(sine_in.len());
    for _ in 0..NUM_CYCLES {
        let block = driver.process_cycle();
        assert_eq!(block.len(), TEST_PERIOD_FRAMES * STEREO_CH);
        rendered.extend_from_slice(block);
    }
    assert_eq!(driver.cycles_completed(), NUM_CYCLES as u64);

    let mut max_err = 0.0_f32;
    let mut peak_out = 0.0_f32;
    for (idx, (&inp, &out)) in sine_in.iter().zip(rendered.iter()).enumerate() {
        let expected = inp * GAIN;
        let err = (out - expected).abs();
        max_err = max_err.max(err);
        peak_out = peak_out.max(out.abs());
        assert!(
            err < 1e-4,
            "Sample {idx} mismatch: input={inp}, expected={expected}, got={out}, err={err}"
        );
    }
    assert!(
        peak_out > 0.35,
        "Amplified 440 Hz output must be strong (~0.375), got peak={peak_out}, max_err={max_err}"
    );

    let stop_flag = driver.stop_signaller();
    assert!(!stop_flag.load(Ordering::Acquire));
    driver.stop();
    assert!(stop_flag.load(Ordering::Acquire));
    assert_eq!(driver.process_cycle().len(), 0);
}

#[test]
fn test_realtime_audio_driver_live_duplex_input_reaches_audio_in_node() {
    const BLOCK_FRAMES: usize = 256;

    // Part A: Deterministic manual verification (sample-exact assertion on AudioInNode -> ProbeNode).
    let config = RealtimeAudioConfig {
        sample_rate: TEST_SAMPLE_RATE_HZ,
        buffer_size: BLOCK_FRAMES as u32,
        duplex_mode: HwDuplexMode::FullDuplex,
        backend: HwBackendKind::Headless,
        ..RealtimeAudioConfig::default()
    };
    let mut driver = RealtimeAudioDriver::new_manual(config.clone());
    let (probe_tx, mut probe_rx) = rtrb::RingBuffer::new(BLOCK_FRAMES * STEREO_CH * 8);

    let audio_in_id = NodeId::new();
    let probe_id = NodeId::new();
    let audio_in_node = AudioInNode::default();
    let audio_in_def = audio_in_node.definition();
    let probe_node = CaptureProbeNode {
        tx: Mutex::new(probe_tx),
    };
    let probe_def = probe_node.definition();

    driver
        .send_command(RealtimeAudioCommand::SetMetronomeEnabled(false))
        .expect("disable metronome");
    driver
        .send_graph_command(AudioCommand::SpawnNode(
            audio_in_id,
            Box::new(audio_in_node),
        ))
        .expect("spawn AudioInNode");
    driver
        .send_graph_command(AudioCommand::SpawnNode(probe_id, Box::new(probe_node)))
        .expect("spawn CaptureProbeNode");
    driver
        .send_graph_command(AudioCommand::UpdateTopology {
            wires: vec![wire(audio_in_id, 0, probe_id, 0)],
            execution_order: vec![
                vec![ExecutionUnit::Node(audio_in_id)],
                vec![ExecutionUnit::Node(probe_id)],
            ],
            definitions: vec![(audio_in_id, audio_in_def), (probe_id, probe_def)],
            modulations: Vec::new(),
        })
        .expect("wire AudioInNode -> CaptureProbeNode");
    driver
        .send_graph_command(AudioCommand::SetMasterOutput(Some(probe_id)))
        .expect("set master output");
    driver.play().expect("start playback");

    let live_in = generate_stereo_sine(BLOCK_FRAMES, TEST_SAMPLE_RATE_HZ as f32, 440.0, 0.5);
    let pushed = driver.push_live_input_samples(&live_in);
    assert_eq!(pushed, live_in.len());

    let mut out_block = vec![0.0_f32; BLOCK_FRAMES * STEREO_CH];
    assert!(driver.process_manual_block(&mut out_block));

    let mut captured = Vec::with_capacity(live_in.len());
    while let Ok(sample) = probe_rx.pop() {
        captured.push(sample);
    }
    assert_eq!(
        captured.len(),
        live_in.len(),
        "AudioInNode inside AudioThreadContext must receive exact pushed live input frames"
    );
    for (idx, (&expected, &got)) in live_in.iter().zip(captured.iter()).enumerate() {
        assert!(
            (expected - got).abs() < 1e-6,
            "Live input sample {idx} mismatch inside AudioInNode: expected={expected}, got={got}"
        );
        let expected_master = expected * DEFAULT_SYNTH_GAIN;
        assert!(
            (out_block[idx] - expected_master).abs() < 1e-5,
            "Master output sample {idx} mismatch: expected={expected_master}, got={}",
            out_block[idx]
        );
    }
    assert!(
        driver.peak_db() > -30.0,
        "Driver peak_db must reflect live input audio, got {}",
        driver.peak_db()
    );

    // Part B: Threaded headless pump verification (proves live input ring flows across threads).
    let threaded = RealtimeAudioDriver::new_headless(config);
    let (bg_tx, mut bg_rx) = rtrb::RingBuffer::new(BLOCK_FRAMES * STEREO_CH * 16);
    let bg_in_id = NodeId::new();
    let bg_probe_id = NodeId::new();
    let bg_in_node = AudioInNode::default();
    let bg_in_def = bg_in_node.definition();
    let bg_probe_node = CaptureProbeNode {
        tx: Mutex::new(bg_tx),
    };
    let bg_probe_def = bg_probe_node.definition();

    threaded
        .send_command(RealtimeAudioCommand::SetMetronomeEnabled(false))
        .expect("disable metronome on threaded driver");
    threaded
        .send_graph_command(AudioCommand::SpawnNode(bg_in_id, Box::new(bg_in_node)))
        .expect("spawn threaded AudioInNode");
    threaded
        .send_graph_command(AudioCommand::SpawnNode(
            bg_probe_id,
            Box::new(bg_probe_node),
        ))
        .expect("spawn threaded probe");
    threaded
        .send_graph_command(AudioCommand::UpdateTopology {
            wires: vec![wire(bg_in_id, 0, bg_probe_id, 0)],
            execution_order: vec![
                vec![ExecutionUnit::Node(bg_in_id)],
                vec![ExecutionUnit::Node(bg_probe_id)],
            ],
            definitions: vec![(bg_in_id, bg_in_def), (bg_probe_id, bg_probe_def)],
            modulations: Vec::new(),
        })
        .expect("wire threaded AudioInNode -> probe");
    threaded
        .send_graph_command(AudioCommand::SetMasterOutput(Some(bg_probe_id)))
        .expect("set threaded master");

    let bg_live_in = generate_stereo_sine(BLOCK_FRAMES * 2, TEST_SAMPLE_RATE_HZ as f32, 660.0, 0.4);
    assert_eq!(
        threaded.push_live_input_samples(&bg_live_in),
        bg_live_in.len()
    );
    threaded.play().expect("play threaded driver");

    let mut bg_captured = Vec::new();
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(5));
        while let Ok(sample) = bg_rx.pop() {
            bg_captured.push(sample);
        }
        if bg_captured.len() >= bg_live_in.len() {
            break;
        }
    }
    assert!(
        bg_captured.len() >= bg_live_in.len(),
        "Threaded headless driver must deliver live input into AudioInNode (got {} samples)",
        bg_captured.len()
    );
    let bg_peak = bg_captured
        .iter()
        .take(bg_live_in.len())
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        bg_peak > 0.35,
        "Threaded AudioInNode must observe non-silent live sine input, got peak={bg_peak}"
    );
}

#[test]
fn test_headless_hw_driver_full_duplex_mtdm_257_frame_loopback_calibration() {
    const EXPECTED_DELAY_FRAMES: usize = 257;
    const MAX_CYCLES: usize = 400;

    let mut state = AudioThreadState::new(STEREO_CH, f64::from(TEST_SAMPLE_RATE_HZ));
    let status_queue = Arc::new(StatusQueue::new());
    state.status_queue = Some(Arc::clone(&status_queue));

    let audio_in_id = NodeId::new();
    let carrier_id = NodeId::new();
    let ping_id = NodeId::new();
    let out_tap_id = NodeId::new();

    let audio_in_node = AudioInNode::default();
    let audio_in_def = audio_in_node.definition();
    let carrier_node = OscillatorNode::default();
    let carrier_def = carrier_node.definition();
    let ping_node = HardwarePingNode::default();
    let ping_def = ping_node.definition();
    let out_tap_node = AmplifierNode::default();
    let out_tap_def = out_tap_node.definition();

    assert!(state.handle_command(AudioCommand::SpawnNode(
        audio_in_id,
        Box::new(audio_in_node),
    )));
    assert!(state.handle_command(AudioCommand::SpawnNode(carrier_id, Box::new(carrier_node),)));
    assert!(state.handle_command(AudioCommand::SpawnNode(ping_id, Box::new(ping_node))));
    assert!(state.handle_command(AudioCommand::SpawnNode(out_tap_id, Box::new(out_tap_node),)));
    // Wire: OscillatorNode(0) -> HardwarePingNode(0 = required in_port so silence-bypass stays active)
    //       AudioInNode(0) -> HardwarePingNode(1 = hardware_in)
    //       HardwarePingNode(1 = hardware_out) -> AmplifierNode(0) -> Master
    assert!(state.handle_command(AudioCommand::UpdateTopology {
        wires: vec![
            wire(carrier_id, 0, ping_id, 0),
            wire(audio_in_id, 0, ping_id, 1),
            wire(ping_id, 1, out_tap_id, 0),
        ],
        execution_order: vec![
            vec![
                ExecutionUnit::Node(carrier_id),
                ExecutionUnit::Node(audio_in_id)
            ],
            vec![ExecutionUnit::Node(ping_id)],
            vec![ExecutionUnit::Node(out_tap_id)],
        ],
        definitions: vec![
            (carrier_id, carrier_def),
            (audio_in_id, audio_in_def),
            (ping_id, ping_def),
            (out_tap_id, out_tap_def),
        ],
        modulations: Vec::new(),
    }));
    assert!(state.handle_command(AudioCommand::SetMasterOutput(Some(out_tap_id))));
    state.pending_rebuild = true;

    let shared_state = Arc::new(Mutex::new(state));
    let cb_state = Arc::clone(&shared_state);

    let options = HwOptions {
        backend: HwBackendKind::Headless,
        sample_rate_hz: TEST_SAMPLE_RATE_HZ,
        period_frames: TEST_PERIOD_FRAMES as u32,
        nperiods: 2,
        input_channels: STEREO_CH as u16,
        output_channels: STEREO_CH as u16,
        duplex_mode: HwDuplexMode::FullDuplex,
        ..HwOptions::default()
    };

    let receiver = EmptyCmdReceiver;
    let mut driver = HeadlessHwDriver::new(&options, move |out, hw_in, _meta| {
        let mut st = cb_state.lock();
        st.process(out, hw_in, &receiver);
    });
    driver.set_loopback_delay_frames(EXPECTED_DELAY_FRAMES, 0.5);
    assert_eq!(driver.loopback_delay_frames(), Some(EXPECTED_DELAY_FRAMES));

    let mut reported_latency: Option<u32> = None;
    for _ in 0..MAX_CYCLES {
        let out = driver.process_cycle();
        assert_eq!(out.len(), TEST_PERIOD_FRAMES * STEREO_CH);
        while let Some(status) = status_queue.try_receive() {
            if let StatusUpdate::HardwareLatency {
                node_id,
                latency_samples,
            } = status
                && node_id == ping_id
            {
                reported_latency = Some(latency_samples);
            }
        }
        if reported_latency.is_some() {
            break;
        }
    }

    let measured_status = reported_latency
        .expect("HardwarePingNode must lock and emit StatusUpdate::HardwareLatency");
    assert_eq!(
        measured_status, EXPECTED_DELAY_FRAMES as u32,
        "MTDM status queue latency must match exact 257-frame loopback"
    );

    let st = shared_state.lock();
    let ping_dense = *st
        .node_id_to_dense
        .get(&ping_id)
        .expect("HardwarePingNode dense ID must exist");
    let ping_node = st.nodes[ping_dense]
        .as_ref()
        .and_then(|node| node.as_any().downcast_ref::<HardwarePingNode>())
        .expect("HardwarePingNode must downcast cleanly");
    assert!(ping_node.is_locked());
    assert_eq!(ping_node.measurement_status, MtdmStatus::Resolved);
    assert_eq!(ping_node.latency, EXPECTED_DELAY_FRAMES as u32);
    assert!(
        (ping_node.fractional_latency_frames - (EXPECTED_DELAY_FRAMES as f64)).abs() < 0.2,
        "Fractional MTDM convergence mismatch: expected {EXPECTED_DELAY_FRAMES} ± 0.2, got {}",
        ping_node.fractional_latency_frames
    );
    assert!(!ping_node.polarity_inverted);
}

#[test]
fn test_realtime_audio_context_route_change_headphone_unplug_declick_64_samples() {
    const BLOCK_FRAMES: usize = 256;
    const SINE_FREQ_HZ: f32 = 375.0;

    let config = RealtimeAudioConfig {
        sample_rate: TEST_SAMPLE_RATE_HZ,
        buffer_size: BLOCK_FRAMES as u32,
        duplex_mode: HwDuplexMode::FullDuplex,
        backend: HwBackendKind::Headless,
        ..RealtimeAudioConfig::default()
    };
    let mut driver = RealtimeAudioDriver::new_manual(config);

    let audio_in_id = NodeId::new();
    let audio_in_node = AudioInNode::default();
    let audio_in_def = audio_in_node.definition();
    driver
        .send_command(RealtimeAudioCommand::SetMetronomeEnabled(false))
        .expect("disable metronome");
    driver
        .send_graph_command(AudioCommand::SpawnNode(
            audio_in_id,
            Box::new(audio_in_node),
        ))
        .expect("spawn AudioInNode");
    driver
        .send_graph_command(AudioCommand::UpdateTopology {
            wires: Vec::new(),
            execution_order: vec![vec![ExecutionUnit::Node(audio_in_id)]],
            definitions: vec![(audio_in_id, audio_in_def)],
            modulations: Vec::new(),
        })
        .expect("register AudioInNode topology");
    driver
        .send_graph_command(AudioCommand::SetMasterOutput(Some(audio_in_id)))
        .expect("set master");
    driver.play().expect("start playback");

    // Push 3 continuous blocks of 375 Hz stereo cosine (so frame 0 and frame 32 are non-zero).
    let total_frames = BLOCK_FRAMES * 3;
    let mut continuous_pcm = Vec::with_capacity(total_frames * STEREO_CH);
    for n in 0..total_frames {
        let phase =
            2.0 * core::f32::consts::PI * SINE_FREQ_HZ * (n as f32) / (TEST_SAMPLE_RATE_HZ as f32);
        continuous_pcm.push(0.8 * libm::cosf(phase));
        continuous_pcm.push(0.8 * libm::sinf(phase + 0.3));
    }
    assert_eq!(
        driver.push_live_input_samples(&continuous_pcm),
        continuous_pcm.len()
    );

    // Block 0: steady-state playing audio before unplug.
    let mut prev_block = vec![0.0_f32; BLOCK_FRAMES * STEREO_CH];
    assert!(driver.process_manual_block(&mut prev_block));
    assert!(driver.is_playing());
    assert!(!driver.is_paused_by_headphone_unplug());
    let prev_last_l = prev_block[(BLOCK_FRAMES - 1) * STEREO_CH];

    // Trigger headphone unplug route event before Block 1.
    driver
        .notify_audio_route_change(RouteChangeEvent::OldDeviceUnavailable {
            device_name: String::from("Studio Wired Headphones"),
        })
        .expect("enqueue headphone unplug event");

    let mut unplug_block = vec![0.0_f32; BLOCK_FRAMES * STEREO_CH];
    assert!(driver.process_manual_block(&mut unplug_block));

    assert!(
        !driver.is_playing(),
        "Headphone unplug must pause playback automatically"
    );
    assert!(driver.is_paused_by_headphone_unplug());
    assert_eq!(
        driver.route_transport_state(),
        AudioRouteTransportState::PausedByHeadphoneUnplug
    );

    // Reference un-faded samples for Block 1 (frames BLOCK_FRAMES .. 2 * BLOCK_FRAMES).
    let ref_frame_0_l = continuous_pcm[BLOCK_FRAMES * STEREO_CH] * DEFAULT_SYNTH_GAIN;
    let ref_frame_32_l = continuous_pcm[(BLOCK_FRAMES + 32) * STEREO_CH] * DEFAULT_SYNTH_GAIN;
    let gain_0 = unplug_block[0] / ref_frame_0_l;
    let gain_32 = unplug_block[32 * STEREO_CH] / ref_frame_32_l;
    assert!(
        (gain_0 - 1.0).abs() < 1e-4,
        "cos^2 fade-out gain at frame 0 must be ~1.0, got {gain_0}"
    );
    assert!(
        (gain_32 - 0.5).abs() < 1e-4,
        "cos^2 fade-out gain at frame 32 must be ~0.5, got {gain_32}"
    );

    // Frames 64..BLOCK_FRAMES must be exact silence on both L and R.
    for frame in ROUTE_DECLICK_SAMPLES..BLOCK_FRAMES {
        let l = unplug_block[frame * STEREO_CH];
        let r = unplug_block[frame * STEREO_CH + 1];
        assert_eq!(
            l, 0.0,
            "Left sample at frame {frame} must be 0.0 after fade"
        );
        assert_eq!(
            r, 0.0,
            "Right sample at frame {frame} must be 0.0 after fade"
        );
    }

    // Verify zero click discontinuity across block boundary and throughout the fade ramp.
    let mut max_delta = (unplug_block[0] - prev_last_l).abs();
    for frame in 1..BLOCK_FRAMES {
        let delta_l =
            (unplug_block[frame * STEREO_CH] - unplug_block[(frame - 1) * STEREO_CH]).abs();
        let delta_r =
            (unplug_block[frame * STEREO_CH + 1] - unplug_block[(frame - 1) * STEREO_CH + 1]).abs();
        max_delta = max_delta.max(delta_l).max(delta_r);
    }
    assert!(
        max_delta < 0.025,
        "Declick fade-out must have bounded |Δx[n]| without clicks, got max_delta={max_delta}"
    );

    // Resume playback on speaker -> must apply 64-sample sin^2 fade-in starting cleanly from 0.0.
    driver.play().expect("resume playback on speaker");
    let mut resume_block = vec![0.0_f32; BLOCK_FRAMES * STEREO_CH];
    assert!(driver.process_manual_block(&mut resume_block));
    assert!(driver.is_playing());
    assert!(!driver.is_paused_by_headphone_unplug());
    assert_eq!(
        resume_block[0], 0.0,
        "sin^2 fade-in after unplug resume must start at 0.0"
    );
    let ref_resume_64_l = continuous_pcm[(BLOCK_FRAMES * 2 + 64) * STEREO_CH] * DEFAULT_SYNTH_GAIN;
    assert!(
        (resume_block[64 * STEREO_CH] - ref_resume_64_l).abs() < 1e-4,
        "Frame 64 after sin^2 fade-in must reach full unattenuated signal"
    );
}

#[test]
fn test_hw_options_latency_estimate_cpal_simd_conversions_and_rt_os_promotion() {
    // 1. HwOptions validation & HwLatencyEstimate determinism
    let raw_opts = HwOptions {
        sample_rate_hz: 0,
        period_frames: 4,
        nperiods: 0,
        input_channels: 0,
        output_channels: 0,
        duplex_mode: HwDuplexMode::FullDuplex,
        calibrated_input_latency_frames: 19,
        calibrated_output_latency_frames: 23,
        ..HwOptions::default()
    };
    let valid = raw_opts.validated();
    assert_eq!(valid.sample_rate_hz, 48_000);
    assert_eq!(valid.period_frames, 16);
    assert_eq!(valid.nperiods, 2);
    assert_eq!(valid.input_channels, 1);
    assert_eq!(valid.output_channels, 1);

    let est_duplex = compute_hw_latency_estimate(256, 2, HwDuplexMode::FullDuplex, 12, 18);
    assert_eq!(est_duplex.input_frames, 268);
    assert_eq!(est_duplex.output_frames, 530);
    assert_eq!(est_duplex.roundtrip_frames, 798);
    assert!((est_duplex.roundtrip_ms(48_000) - (798.0 * 1_000.0 / 48_000.0)).abs() < 1e-9);

    let est_out_only = compute_hw_latency_estimate(256, 2, HwDuplexMode::OutputOnly, 12, 18);
    assert_eq!(est_out_only.input_frames, 0);
    assert_eq!(est_out_only.output_frames, 530);
    assert_eq!(est_out_only.roundtrip_frames, 530);

    // 2. CPAL format negotiation priority ladder (F32 > I32 > I16 > U16)
    assert_eq!(
        negotiate_cpal_sample_format(&[
            cpal::SampleFormat::U16,
            cpal::SampleFormat::I16,
            cpal::SampleFormat::I32,
            cpal::SampleFormat::F32,
        ]),
        Some(HwSampleFormat::F32)
    );
    assert_eq!(
        negotiate_cpal_sample_format(&[cpal::SampleFormat::U16, cpal::SampleFormat::I32]),
        Some(HwSampleFormat::I32)
    );
    assert_eq!(
        negotiate_cpal_sample_format(&[cpal::SampleFormat::U16, cpal::SampleFormat::I16]),
        Some(HwSampleFormat::I16)
    );
    assert_eq!(
        negotiate_cpal_sample_format(&[cpal::SampleFormat::U16]),
        Some(HwSampleFormat::U16)
    );
    assert_eq!(negotiate_cpal_sample_format(&[]), None);

    // 3. CPAL SIMD format conversion roundtrip across odd-length buffers including NaN/Inf/clamp
    let test_f32: [f32; 13] = [
        -1.5,
        -1.0,
        -0.5,
        -0.125,
        0.0,
        0.125,
        0.5,
        0.999,
        1.0,
        1.5,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ];

    let mut enc_i16 = [0_i16; 13];
    let mut dec_i16 = [0.0_f32; 13];
    encode_f32_to_cpal_i16(&test_f32, &mut enc_i16);
    assert_eq!(enc_i16[4], 0);
    assert_eq!(enc_i16[10], 0); // NaN -> 0
    assert_eq!(enc_i16[11], i16::MAX); // +Inf -> +32767
    assert_eq!(enc_i16[12], -i16::MAX); // -Inf -> -32767
    decode_cpal_i16_to_f32(&enc_i16, &mut dec_i16);
    assert!((dec_i16[2] - (-0.5)).abs() < 1e-4);
    assert!((dec_i16[6] - 0.5).abs() < 1e-4);

    let mut enc_i32 = [0_i32; 13];
    let mut dec_i32 = [0.0_f32; 13];
    encode_f32_to_cpal_i32(&test_f32, &mut enc_i32);
    assert_eq!(enc_i32[4], 0);
    assert_eq!(enc_i32[8], i32::MAX);
    assert_eq!(enc_i32[10], 0);
    assert_eq!(enc_i32[11], i32::MAX);
    assert_eq!(enc_i32[12], i32::MIN);
    decode_cpal_i32_to_f32(&enc_i32, &mut dec_i32);
    assert!((dec_i32[2] - (-0.5)).abs() < 1e-6);
    assert!((dec_i32[6] - 0.5).abs() < 1e-6);

    let mut enc_u16 = [0_u16; 13];
    let mut dec_u16 = [0.0_f32; 13];
    encode_f32_to_cpal_u16(&test_f32, &mut enc_u16);
    assert_eq!(enc_u16[4], 32_768);
    assert_eq!(enc_u16[10], 32_768); // NaN -> midpoint 32768
    assert_eq!(enc_u16[11], u16::MAX);
    assert_eq!(enc_u16[12], 1);
    decode_cpal_u16_to_f32(&enc_u16, &mut dec_u16);
    assert!((dec_u16[2] - (-0.5)).abs() < 1e-4);
    assert!((dec_u16[4] - 0.0).abs() < 1e-6);
    assert!((dec_u16[6] - 0.5).abs() < 1e-4);

    // 4. Real OS RT thread promotion (graceful unprivileged execution on Linux, zero panics)
    let rt_cfg = RtThreadConfig::for_audio_buffer(48_000, 128);
    let outcome = promote_current_audio_thread_with_outcome(&rt_cfg);
    let target = promote_current_audio_thread(&rt_cfg);
    assert_eq!(target, outcome.effective_target());
    #[cfg(target_os = "linux")]
    {
        if outcome.promoted_scheduler {
            assert_eq!(target, RtOsTarget::LinuxSchedFifo);
            assert!(outcome.priority_applied.is_some());
        } else {
            assert_eq!(target, RtOsTarget::GenericFallback);
            assert!(
                outcome.diagnostic.is_some(),
                "Unprivileged Linux fallback must report diagnostic reason"
            );
        }
    }

    // 5. Mach absolute-time tick conversion math (Intel 1/1 & Apple Silicon 125/3 timebases)
    assert_eq!(ns_to_mach_ticks(2_666_666, 1, 1), 2_666_666);
    assert_eq!(ns_to_mach_ticks(1_000_000, 125, 3), 24_000);
    assert_eq!(ns_to_mach_ticks(1_000_000, 0, 1), 0);

    // 6. WindowsTimerResolutionGuard cross-platform export check
    let timer_guard = enable_windows_high_resolution_timer();
    #[cfg(not(target_os = "windows"))]
    assert!(timer_guard.is_none());
    #[cfg(target_os = "windows")]
    drop(timer_guard);
}

#[cfg(all(target_os = "linux", feature = "hw-alsa"))]
#[test]
fn test_alsa_backend_negotiation_and_mmap_helpers() {
    use std::{cell::Cell, sync::atomic::AtomicBool};

    use tonband::hw::{
        AlsaAccessMode, AlsaNegotiatedFormat, alsa_format_ladder, compute_alsa_sw_thresholds,
        transfer_mmap_period,
    };

    assert_eq!(
        alsa_format_ladder(HwSampleFormat::F32),
        [
            AlsaNegotiatedFormat::S32,
            AlsaNegotiatedFormat::S24InI32,
            AlsaNegotiatedFormat::S24Packed,
            AlsaNegotiatedFormat::S16,
        ]
    );
    let sw_mmap = compute_alsa_sw_thresholds(AlsaAccessMode::MmapInterleaved, 1024, 256);
    assert_eq!(sw_mmap.avail_min, 256);
    assert_eq!(sw_mmap.start_threshold, 0);
    assert_eq!(sw_mmap.stop_threshold, 1024);

    let stop = AtomicBool::new(false);
    let avail = Cell::new(100_usize);
    let done = transfer_mmap_period(
        256,
        &stop,
        || Ok(avail.get() as i64),
        || {
            avail.set(256);
            Ok(true)
        },
        |_off, rem| {
            let step = rem.min(128).min(avail.get());
            avail.set(avail.get() - step);
            Ok(step)
        },
    )
    .expect("mmap period transfer across wrap must succeed");
    assert_eq!(done, 256);
}

#[cfg(all(unix, feature = "hw-jack"))]
#[test]
fn test_jack_backend_planar_simd_helpers() {
    use tonband::hw::{pack_planar_inputs, unpack_interleaved_outputs};

    let l_in = [0.1_f32, -0.2, 0.3, -0.4, 0.5, -0.6, 0.7, -0.8, 0.9];
    let r_in = [-0.9_f32, 0.8, -0.7, 0.6, -0.5, 0.4, -0.3, 0.2, -0.1];
    let mut interleaved = [0.0_f32; 18];
    pack_planar_inputs(&[&l_in, &r_in], 9, &mut interleaved);

    let mut l_out = [0.0_f32; 9];
    let mut r_out = [0.0_f32; 9];
    unpack_interleaved_outputs(&interleaved, 9, &mut [&mut l_out, &mut r_out]);
    assert_eq!(l_out, l_in);
    assert_eq!(r_out, r_in);
}
