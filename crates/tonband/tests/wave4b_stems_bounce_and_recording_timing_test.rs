//! Integration tests for Wave 4B:
//! - Single-pass streaming multi-stem offline bounce & pre-fader freeze (`offline_renderer`)
//! - O(1)-RAM streaming WAV export with Float32 `fact` chunk & cancellation
//! - Recording round-trip latency compensation, startup frame discard, and exact intra-block
//!   punch/loop splitting (`input_capture::timing`, `DiskWriterNode`, `SamplingRecorderNode`)
//! - Live incremental bounded peak stripes & multi-take `StreamingDiskRecorder` rotation + `Drop`.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

use tonband::{
    commands::{AudioCommand, RenderWire},
    engine::input_capture::{
        MAX_LIVE_PREVIEW_STRIPES, RECORDING_STRIPE_FRAMES, RecordingPeakStripes,
        RecordingTimingConfig, StreamingDiskRecorder, StreamingDiskRecorderConfig,
        clamp_record_discard_seed, recording_segments_for_cycle,
    },
    graph::{
        AudioBufferPool, DataBatch, DataType, DataValue, GraphNode, NodeDefinition, NodeId,
        PortDefinition, PortType, ProcessContext, RecordMode, Transport,
    },
    io::{BitDepth, Cursor, DitherType, ExportOptions, WavReader, WavWriter},
    modules::{
        AmplifierNode, MixerNode, disk_writer::DiskWriterNode,
        sampling_recorder::SamplingRecorderNode,
    },
    offline_renderer::{OfflineRenderContext, StemTapSpec},
};

const SAMPLE_RATE_48K: f64 = 48_000.0;
const SAMPLE_RATE_44K1_F32: f32 = 44_100.0;
const SAMPLE_RATE_48K_U32: u32 = 48_000;
const SAMPLE_RATE_44K1_U32: u32 = 44_100;
const STEREO_CHANNELS: usize = 2;
const STEREO_CHANNELS_U16: u16 = 2;
const BLOCK_FRAMES_256: usize = 256;
const BPM_120: f32 = 120.0;
const SAMPLES_PER_BEAT_48K_120BPM: f64 = 24_000.0;

/// Pure deterministic stereo sine generator that counts every `process_buffer` invocation so tests
/// can prove the single-pass multi-stem renderer steps each node strictly once per block.
#[derive(Debug)]
struct CountingSineNode {
    freq_hz: f64,
    amplitude: f32,
    sample_index: u64,
    step_count: Arc<AtomicUsize>,
}

impl CountingSineNode {
    const fn new(freq_hz: f64, amplitude: f32, step_count: Arc<AtomicUsize>) -> Self {
        Self {
            freq_hz,
            amplitude,
            sample_index: 0,
            step_count,
        }
    }
}

impl GraphNode for CountingSineNode {
    tonband::impl_graph_node_as_any!();

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "CountingSine".to_string(),
            inputs: Vec::new(),
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Counting sine output",
            )],
        }
    }

    fn is_generator(&self) -> bool {
        true
    }

    fn process_buffer(
        &mut self,
        _inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        self.step_count.fetch_add(1, Ordering::SeqCst);
        let ch = ctx.channels.max(1);
        let mut buf = pool.get_audio_buffer(frames, ch);
        let raw = buf.as_raw_mut();
        let phase_step = core::f64::consts::TAU * self.freq_hz / ctx.sample_rate;
        for f in 0..frames {
            let s = (phase_step * (self.sample_index as f64)).sin() as f32 * self.amplitude;
            self.sample_index += 1;
            let base = f * ch;
            for c in 0..ch {
                raw[base + c] = s;
            }
        }
        let mut out = pool.get_data_batch(1);
        out.push(DataValue::Audio(buf));
        out
    }
}

/// Computes the normalized Goertzel DFT magnitude for channel 0 at `target_hz`.
fn goertzel_amplitude_ch0(
    interleaved: &[f32],
    channels: usize,
    sample_rate: f64,
    target_hz: f64,
) -> f64 {
    let frames = interleaved.len() / channels;
    assert!(frames > 0, "Expected non-empty signal for Goertzel check");
    let omega = core::f64::consts::TAU * target_hz / sample_rate;
    let coeff = 2.0 * omega.cos();
    let mut s_prev = 0.0_f64;
    let mut s_prev2 = 0.0_f64;
    for f in 0..frames {
        let x = f64::from(interleaved[f * channels]);
        let s = x + coeff * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    let real = s_prev - s_prev2 * omega.cos();
    let imag = s_prev2 * omega.sin();
    2.0 * real.hypot(imag) / (frames as f64)
}

fn rms_ch0(interleaved: &[f32], channels: usize) -> f64 {
    let frames = interleaved.len() / channels;
    let sum_sq: f64 = (0..frames)
        .map(|f| {
            let s = f64::from(interleaved[f * channels]);
            s * s
        })
        .sum();
    (sum_sq / (frames.max(1) as f64)).sqrt()
}

fn peak_abs(samples: &[f32]) -> f32 {
    samples
        .iter()
        .copied()
        .fold(0.0_f32, |acc, s| acc.max(s.abs()))
}

#[test]
fn test_single_pass_streaming_multi_stem_bounce_pre_fader_resample_limiter_and_single_step_count() {
    let duration_secs = 0.25_f64;
    let expected_src_frames = (duration_secs * SAMPLE_RATE_48K).ceil() as u64;
    let expected_blocks = (expected_src_frames as usize).div_ceil(BLOCK_FRAMES_256);

    let mut ctx = OfflineRenderContext::new(SAMPLE_RATE_48K, STEREO_CHANNELS);

    let osc1_steps = Arc::new(AtomicUsize::new(0));
    let osc2_steps = Arc::new(AtomicUsize::new(0));
    let osc3_steps = Arc::new(AtomicUsize::new(0));

    let osc1_id = NodeId::new();
    let osc2_id = NodeId::new();
    let osc3_id = NodeId::new();
    let amp1_id = NodeId::new();
    let amp2_id = NodeId::new();
    let amp3_id = NodeId::new();
    let mixer_id = NodeId::new();

    let mut amp1 = AmplifierNode::default();
    amp1.gain = 0.25;
    amp1.pan = 0.0;
    let mut amp2 = AmplifierNode::default();
    amp2.gain = 0.50;
    amp2.pan = 0.0;
    let mut amp3 = AmplifierNode::default();
    amp3.gain = 1.0;
    amp3.pan = 0.0;

    let mut mixer = MixerNode::default();
    mixer.gains[0] = 1.0;
    mixer.gains[1] = 1.0;
    mixer.gains[2] = 1.0;
    mixer.master_gain = 1.0;

    let mixer_def = mixer.definition();
    let in0_port = mixer_def
        .inputs
        .iter()
        .position(|p| p.name == "in0")
        .expect("Mixer has in0");
    let in1_port = mixer_def
        .inputs
        .iter()
        .position(|p| p.name == "in1")
        .expect("Mixer has in1");
    let in2_port = mixer_def
        .inputs
        .iter()
        .position(|p| p.name == "in2")
        .expect("Mixer has in2");

    ctx.state.handle_command(AudioCommand::SpawnNode(
        osc1_id,
        Box::new(CountingSineNode::new(220.0, 0.8, osc1_steps.clone())),
    ));
    ctx.state.handle_command(AudioCommand::SpawnNode(
        osc2_id,
        Box::new(CountingSineNode::new(440.0, 0.8, osc2_steps.clone())),
    ));
    ctx.state.handle_command(AudioCommand::SpawnNode(
        osc3_id,
        Box::new(CountingSineNode::new(880.0, 0.8, osc3_steps.clone())),
    ));
    ctx.state
        .handle_command(AudioCommand::SpawnNode(amp1_id, Box::new(amp1)));
    ctx.state
        .handle_command(AudioCommand::SpawnNode(amp2_id, Box::new(amp2)));
    ctx.state
        .handle_command(AudioCommand::SpawnNode(amp3_id, Box::new(amp3)));
    ctx.state
        .handle_command(AudioCommand::SpawnNode(mixer_id, Box::new(mixer)));

    ctx.state
        .handle_command(AudioCommand::SetMasterOutput(Some(mixer_id)));
    ctx.state.topology_wires = vec![
        RenderWire {
            source: osc1_id,
            source_port: 0,
            target: amp1_id,
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: osc2_id,
            source_port: 0,
            target: amp2_id,
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: osc3_id,
            source_port: 0,
            target: amp3_id,
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: amp1_id,
            source_port: 0,
            target: mixer_id,
            target_port: in0_port,
            feedback: false,
        },
        RenderWire {
            source: amp2_id,
            source_port: 0,
            target: mixer_id,
            target_port: in1_port,
            feedback: false,
        },
        RenderWire {
            source: amp3_id,
            source_port: 0,
            target: mixer_id,
            target_port: in2_port,
            feedback: false,
        },
    ];
    ctx.state.handle_command(AudioCommand::ForceRebuild);

    let temp_dir = tempfile::tempdir().expect("create temp dir for multi-stem bounce");
    let stem1_path = temp_dir.path().join("stem1_220hz_prefader_44k1.wav");
    let stem2_path = temp_dir.path().join("stem2_440hz_postfader.wav");
    let stem3_path = temp_dir.path().join("stem3_880hz_limited.wav");
    let master_path = temp_dir.path().join("master_mix.wav");

    let specs = [
        StemTapSpec {
            stem_id: "track1_pre_44k1".to_string(),
            tap_node_id: amp1_id,
            output_port: 0,
            apply_fader: false,
            pre_fader_node_id: Some(osc1_id),
            target_sample_rate: Some(SAMPLE_RATE_44K1_F32),
            limiter_ceiling: None,
        },
        StemTapSpec {
            stem_id: "track2_post".to_string(),
            tap_node_id: amp2_id,
            output_port: 0,
            apply_fader: true,
            pre_fader_node_id: None,
            target_sample_rate: None,
            limiter_ceiling: None,
        },
        StemTapSpec {
            stem_id: "track3_limited".to_string(),
            tap_node_id: amp3_id,
            output_port: 0,
            apply_fader: true,
            pre_fader_node_id: None,
            target_sample_rate: None,
            limiter_ceiling: Some(0.4),
        },
        StemTapSpec {
            stem_id: "master".to_string(),
            tap_node_id: mixer_id,
            output_port: 0,
            apply_fader: true,
            pre_fader_node_id: None,
            target_sample_rate: None,
            limiter_ceiling: None,
        },
    ];

    let targets: Vec<(StemTapSpec, &std::path::Path)> = vec![
        (specs[0].clone(), stem1_path.as_path()),
        (specs[1].clone(), stem2_path.as_path()),
        (specs[2].clone(), stem3_path.as_path()),
        (specs[3].clone(), master_path.as_path()),
    ];

    let export_opts = ExportOptions {
        bit_depth: BitDepth::Float32,
        dither_type: DitherType::None,
        ..ExportOptions::default()
    };

    let mut progress_callbacks = 0_usize;
    let results = ctx
        .render_stems_single_pass_to_files(
            &targets,
            duration_secs,
            export_opts,
            BLOCK_FRAMES_256,
            None,
            Some(&mut |done, total| {
                assert!(done <= total);
                progress_callbacks += 1;
            }),
        )
        .expect("single-pass multi-stem export succeeds");

    assert_eq!(results.len(), 4);
    assert_eq!(progress_callbacks, expected_blocks);

    // CRITICAL: Single-pass guarantee — each oscillator stepped ONCE per block, NOT 4×!
    assert_eq!(
        osc1_steps.load(Ordering::SeqCst),
        expected_blocks,
        "Track 1 oscillator must step exactly once per block"
    );
    assert_eq!(
        osc2_steps.load(Ordering::SeqCst),
        expected_blocks,
        "Track 2 oscillator must step exactly once per block"
    );
    assert_eq!(
        osc3_steps.load(Ordering::SeqCst),
        expected_blocks,
        "Track 3 oscillator must step exactly once per block"
    );

    // 1. Stem 1: pre-fader 220 Hz resampled to 44.1 kHz
    let reader1 = WavReader::open(stem1_path.to_str().expect("utf8 path")).expect("read stem 1");
    assert_eq!(reader1.sample_rate, SAMPLE_RATE_44K1_U32);
    assert_eq!(reader1.channels, STEREO_CHANNELS_U16);
    let samples1 = reader1.read_samples();
    let expected_44k1_frames = (expected_src_frames as f64 * f64::from(SAMPLE_RATE_44K1_U32)
        / SAMPLE_RATE_48K)
        .round() as usize;
    assert_eq!(samples1.len(), expected_44k1_frames * STEREO_CHANNELS);
    let amp1_220 = goertzel_amplitude_ch0(
        &samples1,
        STEREO_CHANNELS,
        f64::from(SAMPLE_RATE_44K1_U32),
        220.0,
    );
    let amp1_440 = goertzel_amplitude_ch0(
        &samples1,
        STEREO_CHANNELS,
        f64::from(SAMPLE_RATE_44K1_U32),
        440.0,
    );
    assert!(
        (amp1_220 - 0.8).abs() < 0.05,
        "Pre-fader stem 1 should preserve 0.8 amplitude at 220 Hz (bypassing 0.25 fader), got {amp1_220}"
    );
    assert!(
        amp1_440 < 0.02,
        "Stem 1 must not bleed 440 Hz from Track 2, got {amp1_440}"
    );

    // 2. Stem 2: post-fader 440 Hz (0.8 * 0.50 = 0.40) at 48 kHz
    let reader2 = WavReader::open(stem2_path.to_str().expect("utf8 path")).expect("read stem 2");
    assert_eq!(reader2.sample_rate, SAMPLE_RATE_48K_U32);
    assert_eq!(reader2.channels, STEREO_CHANNELS_U16);
    let samples2 = reader2.read_samples();
    assert_eq!(
        samples2.len(),
        expected_src_frames as usize * STEREO_CHANNELS
    );
    let amp2_440 = goertzel_amplitude_ch0(&samples2, STEREO_CHANNELS, SAMPLE_RATE_48K, 440.0);
    let rms2 = rms_ch0(&samples2, STEREO_CHANNELS);
    assert!(
        (amp2_440 - 0.40).abs() < 0.03,
        "Post-fader stem 2 should have 0.40 amplitude at 440 Hz, got {amp2_440}"
    );
    assert!(
        (rms2 - (0.40 / core::f64::consts::SQRT_2)).abs() < 0.03,
        "Stem 2 RMS mismatch: {rms2}"
    );

    // 3. Stem 3: 880 Hz with limiter_ceiling = 0.4
    let reader3 = WavReader::open(stem3_path.to_str().expect("utf8 path")).expect("read stem 3");
    assert_eq!(reader3.sample_rate, SAMPLE_RATE_48K_U32);
    let samples3 = reader3.read_samples();
    assert_eq!(
        samples3.len(),
        expected_src_frames as usize * STEREO_CHANNELS
    );
    let peak3 = peak_abs(&samples3);
    assert!(
        (0.39..=0.4 + 1e-6).contains(&peak3),
        "Stem 3 peak must be hard-clamped at limiter_ceiling 0.4, got {peak3}"
    );
    let amp3_880 = goertzel_amplitude_ch0(&samples3, STEREO_CHANNELS, SAMPLE_RATE_48K, 880.0);
    assert!(
        amp3_880 > 0.4,
        "Stem 3 fundamental at 880 Hz should dominate, got {amp3_880}"
    );

    // 4. Master stem: contains post-fader 220 Hz (0.20), 440 Hz (0.40), and 880 Hz (0.80)
    let reader_m = WavReader::open(master_path.to_str().expect("utf8 path")).expect("read master");
    assert_eq!(reader_m.sample_rate, SAMPLE_RATE_48K_U32);
    let samples_m = reader_m.read_samples();
    assert_eq!(
        samples_m.len(),
        expected_src_frames as usize * STEREO_CHANNELS
    );
    let m_220 = goertzel_amplitude_ch0(&samples_m, STEREO_CHANNELS, SAMPLE_RATE_48K, 220.0);
    let m_440 = goertzel_amplitude_ch0(&samples_m, STEREO_CHANNELS, SAMPLE_RATE_48K, 440.0);
    let m_880 = goertzel_amplitude_ch0(&samples_m, STEREO_CHANNELS, SAMPLE_RATE_48K, 880.0);
    assert!(
        (m_220 - 0.20).abs() < 0.03,
        "Master must contain post-fader Track 1 (0.20 @ 220 Hz), got {m_220}"
    );
    assert!(
        (m_440 - 0.40).abs() < 0.03,
        "Master must contain post-fader Track 2 (0.40 @ 440 Hz), got {m_440}"
    );
    assert!(
        (m_880 - 0.80).abs() < 0.03,
        "Master must contain post-fader Track 3 (0.80 @ 880 Hz), got {m_880}"
    );

    // 5. Verify pre-fader neutralization (apply_fader: false, pre_fader_node_id: None)
    // neutralizes gain & pan during freeze bounce and restores them cleanly afterward.
    if let Some(dense_amp1) = ctx.state.node_id_to_dense.get(&amp1_id).copied()
        && let Some(Some(node)) = ctx.state.nodes.get_mut(dense_amp1)
        && let Some(amp) = node.as_any_mut().downcast_mut::<AmplifierNode>()
    {
        amp.gain = 0.2;
        amp.pan = -0.6;
        amp.gain_smoother.reset(0.2);
        amp.pan_smoother.reset(-0.6);
    }

    let freeze_specs = [StemTapSpec {
        stem_id: "track1_freeze_neutralized".to_string(),
        tap_node_id: amp1_id,
        output_port: 0,
        apply_fader: false,
        pre_fader_node_id: None,
        target_sample_rate: None,
        limiter_ceiling: None,
    }];
    let freeze_out =
        ctx.render_stems_single_pass_in_memory(&freeze_specs, 0.05, BLOCK_FRAMES_256, None, None);
    assert_eq!(freeze_out.len(), 1);
    let frozen_amp = goertzel_amplitude_ch0(
        &freeze_out[0].samples,
        STEREO_CHANNELS,
        SAMPLE_RATE_48K,
        220.0,
    );
    assert!(
        (frozen_amp - 0.8).abs() < 0.05,
        "Pre-fader neutralized bounce should output unity 0.8 amplitude, got {frozen_amp}"
    );

    // Confirm original fader gain & pan are restored live after pre-fader freeze.
    let dense_amp1 = ctx
        .state
        .node_id_to_dense
        .get(&amp1_id)
        .copied()
        .expect("amp1 dense id");
    let amp_after = ctx.state.nodes[dense_amp1]
        .as_ref()
        .expect("amp1 present")
        .as_any()
        .downcast_ref::<AmplifierNode>()
        .expect("AmplifierNode");
    assert!((amp_after.gain - 0.2).abs() < f32::EPSILON);
    assert!((amp_after.pan - (-0.6)).abs() < f32::EPSILON);
}

#[test]
fn test_streaming_wav_export_fact_chunk_and_clean_cancellation() {
    let mut ctx = OfflineRenderContext::new(SAMPLE_RATE_48K, STEREO_CHANNELS);
    let osc_steps = Arc::new(AtomicUsize::new(0));
    let osc_id = NodeId::new();
    ctx.state.handle_command(AudioCommand::SpawnNode(
        osc_id,
        Box::new(CountingSineNode::new(440.0, 0.5, osc_steps)),
    ));
    ctx.state
        .handle_command(AudioCommand::SetMasterOutput(Some(osc_id)));
    ctx.state.handle_command(AudioCommand::ForceRebuild);

    let export_opts = ExportOptions {
        bit_depth: BitDepth::Float32,
        dither_type: DitherType::None,
        sample_rate: Some(SAMPLE_RATE_44K1_U32),
        ..ExportOptions::default()
    };

    let temp_dir = tempfile::tempdir().expect("create temp dir for streaming WAV export");
    let full_wav_path = temp_dir.path().join("streamed_full_44k1_f32.wav");
    let full_file = std::fs::File::create(&full_wav_path).expect("create streamed WAV file");

    // 1. Complete streaming export with Float32 fact chunk and 48k -> 44.1k resampling
    let mut last_progress = (0_u64, 0_u64);
    let summary = ctx
        .render_streaming_to_wav(
            full_file,
            0.2,
            export_opts,
            512,
            None,
            Some(&mut |done, total| {
                last_progress = (done, total);
            }),
        )
        .expect("streaming WAV export succeeds");

    assert!(!summary.canceled);
    assert_eq!(summary.output_sample_rate, SAMPLE_RATE_44K1_U32);
    assert_eq!(summary.written_output_frames, 8_820);
    assert_eq!(last_progress.0, last_progress.1);
    assert_eq!(last_progress.0, 9_600);

    let wav_bytes = std::fs::read(&full_wav_path).expect("read streamed WAV bytes");
    assert!(
        wav_bytes.windows(4).any(|w| w == b"fact"),
        "Float32 streaming WAV must contain RIFF fact chunk"
    );
    let reader = WavReader::from_bytes(&wav_bytes).expect("decode streamed Float32 WAV");
    assert_eq!(reader.sample_rate, SAMPLE_RATE_44K1_U32);
    assert_eq!(reader.channels, STEREO_CHANNELS_U16);
    assert_eq!(reader.read_samples().len(), 8_820 * STEREO_CHANNELS);

    // 2. Mid-export cancellation aborts cleanly without panicking and finalizes valid WAV
    let cancel = AtomicBool::new(false);
    let mut blocks_seen = 0_usize;
    let cancel_wav_path = temp_dir.path().join("streamed_canceled_44k1_f32.wav");
    let cancel_file = std::fs::File::create(&cancel_wav_path).expect("create canceled WAV file");
    let cancel_summary = ctx
        .render_streaming_to_wav(
            cancel_file,
            1.0,
            export_opts,
            256,
            Some(&cancel),
            Some(&mut |_done, _total| {
                blocks_seen += 1;
                if blocks_seen >= 2 {
                    cancel.store(true, Ordering::Relaxed);
                }
            }),
        )
        .expect("canceled streaming WAV export returns Ok cleanly");

    assert!(cancel_summary.canceled);
    assert_eq!(blocks_seen, 2);
    assert_eq!(cancel_summary.rendered_source_frames, 512);
    let partial_wav = std::fs::read(&cancel_wav_path).expect("read canceled WAV bytes");
    let partial_reader =
        WavReader::from_bytes(&partial_wav).expect("canceled WAV must still be valid RIFF");
    assert_eq!(partial_reader.sample_rate, SAMPLE_RATE_44K1_U32);
}

#[test]
fn test_recording_roundtrip_latency_compensation_and_startup_discard() {
    const HW_OUT_LATENCY: u64 = 200;
    const HW_IN_LATENCY: u64 = 117;
    const TOTAL_DELAY: usize = (HW_OUT_LATENCY + HW_IN_LATENCY) as usize; // 317

    // 1. Pure math verification
    assert_eq!(clamp_record_discard_seed(2_048, 256), 256);
    assert_eq!(clamp_record_discard_seed(64, 256), 64);

    let cfg = RecordingTimingConfig {
        hw_output_latency_frames: HW_OUT_LATENCY,
        hw_input_latency_frames: HW_IN_LATENCY,
        loop_range_samples: None,
        punch_range_samples: None,
    };
    let mut discard = 0_u64;
    assert_eq!(
        recording_segments_for_cycle(0, 0, BLOCK_FRAMES_256, &cfg, &mut discard).len(),
        0
    );
    let segs_b1 = recording_segments_for_cycle(0, 256, BLOCK_FRAMES_256, &cfg, &mut discard);
    assert_eq!(segs_b1.len(), 1);
    assert_eq!(segs_b1[0].timeline_start, 0);
    assert_eq!(
        segs_b1[0].buffer_frame_offset,
        TOTAL_DELAY - BLOCK_FRAMES_256
    );

    // 2. End-to-end DiskWriterNode & SamplingRecorderNode delayed impulse test
    let (dw_prod, mut dw_cons) = rtrb::RingBuffer::new(8192);
    let (bounce_p, _bounce_c) = rtrb::RingBuffer::new(1024);
    let mut disk_writer = DiskWriterNode::new(dw_prod, bounce_p);
    disk_writer.set_hw_latency_frames(HW_OUT_LATENCY, HW_IN_LATENCY);
    assert_eq!(
        disk_writer.hw_roundtrip_latency_samples(),
        TOTAL_DELAY as u64
    );

    let (sr_prod, mut sr_cons) = rtrb::RingBuffer::new(8192);
    let mut sampling_rec = SamplingRecorderNode::new(sr_prod);
    sampling_rec.set_hw_latency_frames(HW_OUT_LATENCY, HW_IN_LATENCY);
    sampling_rec.force_start();

    let mut pool = AudioBufferPool::new();
    for block_idx in 0..3_usize {
        let block_start = (block_idx * BLOCK_FRAMES_256) as i64;
        let transport = Transport {
            playing: true,
            recording: true,
            position_samples: block_start,
            bpm: BPM_120,
            ..Default::default()
        };
        let mut ctx = ProcessContext::new(SAMPLE_RATE_48K as f32, STEREO_CHANNELS, 0);
        ctx.transport = &transport;

        let mut dw_buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES_256, STEREO_CHANNELS);
        let mut sr_buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES_256, STEREO_CHANNELS);

        // Inject unit impulse at global capture frame 317 (block 1, frame 61)
        let block_lo = block_idx * BLOCK_FRAMES_256;
        let block_hi = block_lo + BLOCK_FRAMES_256;
        if TOTAL_DELAY >= block_lo && TOTAL_DELAY < block_hi {
            let local_frame = TOTAL_DELAY - block_lo;
            dw_buf.as_raw_mut()[local_frame * 2] = 1.0;
            dw_buf.as_raw_mut()[local_frame * 2 + 1] = -1.0;
            sr_buf.as_raw_mut()[local_frame * 2] = 1.0;
            sr_buf.as_raw_mut()[local_frame * 2 + 1] = -1.0;
        }

        let mut dw_batch = DataBatch::new(Vec::new());
        dw_batch.push(DataValue::Audio(dw_buf));
        dw_batch.push(DataValue::Control(1.0));
        let mut dw_out = disk_writer.process_buffer(dw_batch, BLOCK_FRAMES_256, &mut pool, &ctx);
        dw_out.clear(&mut pool);

        let mut sr_batch = DataBatch::new(Vec::new());
        sr_batch.push(DataValue::Audio(sr_buf));
        let mut sr_out = sampling_rec.process_buffer(sr_batch, BLOCK_FRAMES_256, &mut pool, &ctx);
        sr_out.clear(&mut pool);
    }

    assert_eq!(disk_writer.last_recorded_timeline_start(), Some(0));
    assert_eq!(sampling_rec.last_recorded_timeline_start(), Some(0));

    let expected_recorded_frames = 3 * BLOCK_FRAMES_256 - TOTAL_DELAY;
    for (label, consumer) in [
        ("DiskWriterNode", &mut dw_cons),
        ("SamplingRecorderNode", &mut sr_cons),
    ] {
        assert_eq!(
            consumer.slots(),
            expected_recorded_frames * STEREO_CHANNELS,
            "{label} recorded sample count mismatch"
        );
        let mut samples = Vec::with_capacity(consumer.slots());
        while let Ok(v) = consumer.pop() {
            samples.push(v);
        }
        assert_eq!(
            samples[0], 1.0,
            "{label}: delayed impulse (frame 317) must align to exact timeline frame 0 (L)"
        );
        assert_eq!(
            samples[1], -1.0,
            "{label}: delayed impulse (frame 317) must align to exact timeline frame 0 (R)"
        );
        assert!(
            samples[2..].iter().all(|&s| s == 0.0),
            "{label}: all frames after aligned impulse should be silence"
        );
    }

    // 3. Startup invalid-frame discard shifts timeline_start & buffer_offset together
    let (disc_prod, mut disc_cons) = rtrb::RingBuffer::new(4096);
    let (disc_bp, _disc_bc) = rtrb::RingBuffer::new(1024);
    let mut disc_writer = DiskWriterNode::new(disc_prod, disc_bp);
    disc_writer.set_hw_latency_frames(HW_OUT_LATENCY, HW_IN_LATENCY);
    disc_writer.set_startup_discard_frames(15, 256);

    for block_idx in 0..2_usize {
        let transport = Transport {
            playing: true,
            recording: true,
            position_samples: (block_idx * BLOCK_FRAMES_256) as i64,
            bpm: BPM_120,
            ..Default::default()
        };
        let mut ctx = ProcessContext::new(SAMPLE_RATE_48K as f32, STEREO_CHANNELS, 0);
        ctx.transport = &transport;

        let mut buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES_256, STEREO_CHANNELS);
        let target_capture_frame = TOTAL_DELAY + 15;
        let block_lo = block_idx * BLOCK_FRAMES_256;
        if target_capture_frame >= block_lo && target_capture_frame < block_lo + BLOCK_FRAMES_256 {
            let f = target_capture_frame - block_lo;
            buf.as_raw_mut()[f * 2] = 0.75;
            buf.as_raw_mut()[f * 2 + 1] = 0.75;
        }
        let mut batch = DataBatch::new(Vec::new());
        batch.push(DataValue::Audio(buf));
        batch.push(DataValue::Control(1.0));
        let mut out = disc_writer.process_buffer(batch, BLOCK_FRAMES_256, &mut pool, &ctx);
        out.clear(&mut pool);
    }
    assert_eq!(disc_writer.last_recorded_timeline_start(), Some(15));
    assert_eq!(disc_cons.pop().expect("first retained sample L"), 0.75);
    assert_eq!(disc_cons.pop().expect("first retained sample R"), 0.75);
}

#[test]
fn test_sample_accurate_intra_block_punch_and_mid_block_loop_splitting() {
    const PUNCH_START_SAMPLE: usize = 37;
    const PUNCH_END_SAMPLE: usize = 191;
    const LOOP_END_SAMPLE: usize = 140;

    let punch_mode = RecordMode::PunchIn {
        start: PUNCH_START_SAMPLE as f64 / SAMPLES_PER_BEAT_48K_120BPM,
        end: PUNCH_END_SAMPLE as f64 / SAMPLES_PER_BEAT_48K_120BPM,
    };
    let loop_mode = RecordMode::LoopRecord {
        start: 0.0,
        end: LOOP_END_SAMPLE as f64 / SAMPLES_PER_BEAT_48K_120BPM,
    };

    let mut pool = AudioBufferPool::new();
    let transport = Transport {
        playing: true,
        recording: true,
        position_samples: 0,
        bpm: BPM_120,
        ..Default::default()
    };
    let mut ctx = ProcessContext::new(SAMPLE_RATE_48K as f32, STEREO_CHANNELS, 0);
    ctx.transport = &transport;

    // --- Part A: Exact intra-block PunchIn [37, 191) on both DiskWriterNode and SamplingRecorderNode ---
    let (dw_prod, mut dw_cons) = rtrb::RingBuffer::new(4096);
    let (dw_bp, _dw_bc) = rtrb::RingBuffer::new(1024);
    let mut disk_writer = DiskWriterNode::new(dw_prod, dw_bp);
    disk_writer.record_mode = punch_mode;

    let (sr_prod, mut sr_cons) = rtrb::RingBuffer::new(4096);
    let mut sampling_rec = SamplingRecorderNode::new(sr_prod);
    sampling_rec.record_mode = punch_mode;
    sampling_rec.force_start();

    let mut dw_buf = pool.get_audio_buffer(BLOCK_FRAMES_256, STEREO_CHANNELS);
    let mut sr_buf = pool.get_audio_buffer(BLOCK_FRAMES_256, STEREO_CHANNELS);
    for f in 0..BLOCK_FRAMES_256 {
        let tag = f as f32;
        dw_buf.as_raw_mut()[f * 2] = tag;
        dw_buf.as_raw_mut()[f * 2 + 1] = -tag;
        sr_buf.as_raw_mut()[f * 2] = tag;
        sr_buf.as_raw_mut()[f * 2 + 1] = -tag;
    }

    let mut dw_batch = DataBatch::new(Vec::new());
    dw_batch.push(DataValue::Audio(dw_buf));
    dw_batch.push(DataValue::Control(1.0));
    let mut dw_out = disk_writer.process_buffer(dw_batch, BLOCK_FRAMES_256, &mut pool, &ctx);
    dw_out.clear(&mut pool);

    let mut sr_batch = DataBatch::new(Vec::new());
    sr_batch.push(DataValue::Audio(sr_buf));
    let mut sr_out = sampling_rec.process_buffer(sr_batch, BLOCK_FRAMES_256, &mut pool, &ctx);
    sr_out.clear(&mut pool);

    let expected_punch_frames = PUNCH_END_SAMPLE - PUNCH_START_SAMPLE; // 154
    for (label, consumer) in [
        ("DiskWriterNode punch", &mut dw_cons),
        ("SamplingRecorderNode punch", &mut sr_cons),
    ] {
        assert_eq!(
            consumer.slots(),
            expected_punch_frames * STEREO_CHANNELS,
            "{label}: exact punch frame count mismatch"
        );
        for offset in 0..expected_punch_frames {
            let expected_tag = (PUNCH_START_SAMPLE + offset) as f32;
            let l = consumer.pop().expect("punched L sample");
            let r = consumer.pop().expect("punched R sample");
            assert_eq!(
                l, expected_tag,
                "{label}: L bleed or offset mismatch at {offset}"
            );
            assert_eq!(
                r, -expected_tag,
                "{label}: R bleed or offset mismatch at {offset}"
            );
        }
    }

    // --- Part B: Exact mid-block LoopRecord wrap at sample 140 inside a 256-sample block ---
    let (dw_loop_prod, mut dw_loop_cons) = rtrb::RingBuffer::new(4096);
    let (dw_loop_bp, _dw_loop_bc) = rtrb::RingBuffer::new(1024);
    let mut loop_disk_writer = DiskWriterNode::new(dw_loop_prod, dw_loop_bp);
    loop_disk_writer.record_mode = loop_mode;

    let (sr_loop_prod, mut sr_loop_cons) = rtrb::RingBuffer::new(4096);
    let mut loop_sampling_rec = SamplingRecorderNode::new(sr_loop_prod);
    loop_sampling_rec.record_mode = loop_mode;
    loop_sampling_rec.force_start();

    let mut dw_lbuf = pool.get_audio_buffer(BLOCK_FRAMES_256, STEREO_CHANNELS);
    let mut sr_lbuf = pool.get_audio_buffer(BLOCK_FRAMES_256, STEREO_CHANNELS);
    for f in 0..BLOCK_FRAMES_256 {
        let tag = (f + 1) as f32;
        dw_lbuf.as_raw_mut()[f * 2] = tag;
        dw_lbuf.as_raw_mut()[f * 2 + 1] = -tag;
        sr_lbuf.as_raw_mut()[f * 2] = tag;
        sr_lbuf.as_raw_mut()[f * 2 + 1] = -tag;
    }

    let mut dw_lbatch = DataBatch::new(Vec::new());
    dw_lbatch.push(DataValue::Audio(dw_lbuf));
    dw_lbatch.push(DataValue::Control(1.0));
    let mut dw_lout = loop_disk_writer.process_buffer(dw_lbatch, BLOCK_FRAMES_256, &mut pool, &ctx);
    dw_lout.clear(&mut pool);

    let mut sr_lbatch = DataBatch::new(Vec::new());
    sr_lbatch.push(DataValue::Audio(sr_lbuf));
    let mut sr_lout =
        loop_sampling_rec.process_buffer(sr_lbatch, BLOCK_FRAMES_256, &mut pool, &ctx);
    sr_lout.clear(&mut pool);

    let take2_frames = BLOCK_FRAMES_256 - LOOP_END_SAMPLE; // 116
    for (label, consumer) in [
        ("DiskWriterNode loop", &mut dw_loop_cons),
        ("SamplingRecorderNode loop", &mut sr_loop_cons),
    ] {
        // 140 frames (Take 1) + 1 NaN separator frame + 116 frames (Take 2)
        assert_eq!(
            consumer.slots(),
            (LOOP_END_SAMPLE + 1 + take2_frames) * STEREO_CHANNELS,
            "{label}: mid-block loop split sample count mismatch"
        );
        for f in 0..LOOP_END_SAMPLE {
            let l = consumer.pop().expect("take1 L");
            let r = consumer.pop().expect("take1 R");
            assert_eq!(l, (f + 1) as f32);
            assert_eq!(r, -((f + 1) as f32));
        }
        let sep_l = consumer.pop().expect("NaN sep L");
        let sep_r = consumer.pop().expect("NaN sep R");
        assert!(
            sep_l.is_nan() && sep_r.is_nan(),
            "{label}: NaN separator must appear at exact loop boundary frame {LOOP_END_SAMPLE}"
        );
        for f in 0..take2_frames {
            let expected = (LOOP_END_SAMPLE + f + 1) as f32;
            let l = consumer.pop().expect("take2 L");
            let r = consumer.pop().expect("take2 R");
            assert_eq!(l, expected);
            assert_eq!(r, -expected);
        }
    }
}

#[test]
fn test_live_peak_stripes_folding_and_streaming_disk_recorder_multi_take_rotation() {
    // 1. Live peak stripes fold pairs cleanly when exceeding MAX_LIVE_PREVIEW_STRIPES (4096)
    let mut stripes = RecordingPeakStripes::new(1);
    let mut block = vec![0.0_f32; RECORDING_STRIPE_FRAMES];
    for stripe_idx in 0..=MAX_LIVE_PREVIEW_STRIPES {
        block.fill(0.0);
        if stripe_idx == 7 {
            block[10] = -0.93;
        }
        if stripe_idx == MAX_LIVE_PREVIEW_STRIPES {
            block[20] = 0.97;
        }
        stripes.push_interleaved(&block);
    }
    assert!(
        stripes.stripe_count() <= MAX_LIVE_PREVIEW_STRIPES,
        "Stripe count {} must never exceed MAX_LIVE_PREVIEW_STRIPES",
        stripes.stripe_count()
    );
    assert_eq!(stripes.frames_per_stripe(), RECORDING_STRIPE_FRAMES * 2);
    let bins = stripes.channel_stripes(0).expect("mono stripes exist");
    let global_min = bins.iter().fold(f32::INFINITY, |acc, b| acc.min(b.min));
    let global_max = bins.iter().fold(f32::NEG_INFINITY, |acc, b| acc.max(b.max));
    assert!((global_min - (-0.93)).abs() < f32::EPSILON);
    assert!((global_max - 0.97).abs() < f32::EPSILON);

    // 2. StreamingDiskRecorder consuming DiskWriterNode across 2 loop takes separated by NaN
    let temp_dir = tempfile::tempdir().expect("create temp dir for streaming disk recorder");
    let (producer, consumer) = rtrb::RingBuffer::new(32_768);
    let (bounce_p, _bounce_c) = rtrb::RingBuffer::new(1024);
    let mut disk_writer = DiskWriterNode::new(producer, bounce_p);
    disk_writer.record_mode = RecordMode::LoopRecord {
        start: 0.0,
        end: 512.0 / SAMPLES_PER_BEAT_48K_120BPM,
    };

    let config = StreamingDiskRecorderConfig::new(
        temp_dir.path().to_path_buf(),
        "vox_loop",
        SAMPLE_RATE_48K_U32,
        STEREO_CHANNELS_U16,
    );
    let recorder =
        StreamingDiskRecorder::start(consumer, config).expect("start streaming recorder");

    let mut pool = AudioBufferPool::new();
    // Feed 3 blocks of 256 frames (768 frames total):
    //   - Frames 0..512 => Take 1 (L = +0.25, R = -0.50)
    //   - NaN separator emitted at exact loop boundary frame 512
    //   - Frames 512..768 => Take 2 (256 frames, L = -0.75, R = +0.60)
    for block_idx in 0..3_usize {
        let pos_samples = (block_idx * BLOCK_FRAMES_256) as i64;
        let transport = Transport {
            playing: true,
            recording: true,
            position_samples: pos_samples % 512,
            bpm: BPM_120,
            ..Default::default()
        };
        let mut ctx = ProcessContext::new(SAMPLE_RATE_48K as f32, STEREO_CHANNELS, 0);
        ctx.transport = &transport;

        let mut buf = pool.get_audio_buffer(BLOCK_FRAMES_256, STEREO_CHANNELS);
        let (l_val, r_val) = if block_idx < 2 {
            (0.25_f32, -0.50_f32)
        } else {
            (-0.75_f32, 0.60_f32)
        };
        for f in 0..BLOCK_FRAMES_256 {
            buf.as_raw_mut()[f * 2] = l_val;
            buf.as_raw_mut()[f * 2 + 1] = r_val;
        }
        let mut batch = DataBatch::new(Vec::new());
        batch.push(DataValue::Audio(buf));
        batch.push(DataValue::Control(1.0));
        let mut out = disk_writer.process_buffer(batch, BLOCK_FRAMES_256, &mut pool, &ctx);
        out.clear(&mut pool);
    }

    // Poll briefly until the background worker ingests live frames so we exercise try_preview_snapshot
    for _ in 0..100 {
        if recorder.total_frames_written() >= 768 {
            break;
        }
        thread::sleep(Duration::from_millis(2));
    }
    let snapshot = recorder
        .try_preview_snapshot()
        .expect("live preview snapshot available");
    assert_eq!(snapshot.total_frames_written, 768);
    assert_eq!(snapshot.completed_takes, 1);
    assert_eq!(snapshot.active_take_number, 2);

    let takes = recorder.stop().expect("stop and finalize streaming takes");
    assert_eq!(takes.len(), 2, "Expected 2 rotated take WAV files");

    // Verify Take 1 on disk + stripes
    assert_eq!(takes[0].take_number, 1);
    assert_eq!(takes[0].frames_written, 512);
    let r1 = WavReader::open(takes[0].path.to_str().expect("take1 path")).expect("read take 1 WAV");
    assert_eq!(r1.sample_rate, SAMPLE_RATE_48K_U32);
    assert_eq!(r1.channels, STEREO_CHANNELS_U16);
    let s1 = r1.read_samples();
    assert_eq!(s1.len(), 512 * STEREO_CHANNELS);
    assert!(
        s1.as_chunks::<2>()
            .0
            .iter()
            .all(|lr| lr[0] == 0.25 && lr[1] == -0.50)
    );
    let t1_l_stripes = takes[0]
        .peak_stripes
        .channel_stripes(0)
        .expect("take1 L stripes");
    let t1_r_stripes = takes[0]
        .peak_stripes
        .channel_stripes(1)
        .expect("take1 R stripes");
    assert_eq!(t1_l_stripes.len(), 2);
    assert!((t1_l_stripes[0].max - 0.25).abs() < f32::EPSILON);
    assert!((t1_r_stripes[0].min - (-0.50)).abs() < f32::EPSILON);

    // Verify Take 2 on disk + stripes
    assert_eq!(takes[1].take_number, 2);
    assert_eq!(takes[1].frames_written, 256);
    let r2 = WavReader::open(takes[1].path.to_str().expect("take2 path")).expect("read take 2 WAV");
    assert_eq!(r2.sample_rate, SAMPLE_RATE_48K_U32);
    assert_eq!(r2.channels, STEREO_CHANNELS_U16);
    let s2 = r2.read_samples();
    assert_eq!(s2.len(), 256 * STEREO_CHANNELS);
    assert!(
        s2.as_chunks::<2>()
            .0
            .iter()
            .all(|lr| lr[0] == -0.75 && lr[1] == 0.60)
    );
    let t2_l_stripes = takes[1]
        .peak_stripes
        .channel_stripes(0)
        .expect("take2 L stripes");
    let t2_r_stripes = takes[1]
        .peak_stripes
        .channel_stripes(1)
        .expect("take2 R stripes");
    assert_eq!(t2_l_stripes.len(), 1);
    assert!((t2_l_stripes[0].min - (-0.75)).abs() < f32::EPSILON);
    assert!((t2_r_stripes[0].max - 0.60).abs() < f32::EPSILON);

    // 3. Verify deterministic Drop flush & thread join without calling stop()
    let drop_dir = temp_dir.path().join("drop_check");
    let (drop_prod, drop_cons) = rtrb::RingBuffer::new(4096);
    let (drop_bp, _drop_bc) = rtrb::RingBuffer::new(1024);
    let mut drop_writer = DiskWriterNode::new(drop_prod, drop_bp);
    {
        let drop_cfg = StreamingDiskRecorderConfig::new(
            drop_dir.clone(),
            "drop_test",
            SAMPLE_RATE_48K_U32,
            STEREO_CHANNELS_U16,
        );
        let drop_rec = StreamingDiskRecorder::start(drop_cons, drop_cfg).expect("start drop rec");
        assert!(drop_rec.is_running());

        let ctx = ProcessContext::new(SAMPLE_RATE_48K as f32, STEREO_CHANNELS, 0);
        let mut buf = pool.get_audio_buffer(BLOCK_FRAMES_256, STEREO_CHANNELS);
        buf.as_raw_mut().fill(0.35);
        let mut batch = DataBatch::new(Vec::new());
        batch.push(DataValue::Audio(buf));
        batch.push(DataValue::Control(1.0));
        let mut out = drop_writer.process_buffer(batch, BLOCK_FRAMES_256, &mut pool, &ctx);
        out.clear(&mut pool);
        // `drop_rec` drops here, joining background worker and finalizing WAV cleanly!
    }

    let drop_wav_path = drop_dir.join("drop_test_take1.wav");
    let drop_reader =
        WavReader::open(drop_wav_path.to_str().expect("drop path")).expect("read Drop-flushed WAV");
    let drop_samples = drop_reader.read_samples();
    assert_eq!(drop_samples.len(), BLOCK_FRAMES_256 * STEREO_CHANNELS);
    assert!(
        drop_samples
            .iter()
            .all(|&s| (s - 0.35).abs() < f32::EPSILON)
    );
}

#[test]
fn test_render_stems_single_pass_with_in_memory_wav_writers() {
    let mut ctx = OfflineRenderContext::new(SAMPLE_RATE_48K, STEREO_CHANNELS);
    let steps = Arc::new(AtomicUsize::new(0));
    let osc_id = NodeId::new();
    ctx.state.handle_command(AudioCommand::SpawnNode(
        osc_id,
        Box::new(CountingSineNode::new(330.0, 0.5, steps.clone())),
    ));
    ctx.state
        .handle_command(AudioCommand::SetMasterOutput(Some(osc_id)));
    ctx.state.handle_command(AudioCommand::ForceRebuild);

    let writer = WavWriter::new(
        Cursor::new(Vec::new()),
        SAMPLE_RATE_48K_U32,
        STEREO_CHANNELS_U16,
        DitherType::None,
        BitDepth::Float32,
    )
    .expect("create cursor WavWriter");

    let mut paired = vec![(
        StemTapSpec {
            stem_id: "osc_330".to_string(),
            tap_node_id: osc_id,
            output_port: 0,
            apply_fader: true,
            pre_fader_node_id: None,
            target_sample_rate: None,
            limiter_ceiling: None,
        },
        writer,
    )];

    let results = ctx
        .render_stems_single_pass(&mut paired, 0.1, BLOCK_FRAMES_256, None, None)
        .expect("render_stems_single_pass succeeds");
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].frames_written, 4_800);
    assert_eq!(
        steps.load(Ordering::SeqCst),
        4_800_usize.div_ceil(BLOCK_FRAMES_256)
    );

    let wav_bytes = paired.remove(0).1.into_inner().into_inner();
    let reader = WavReader::from_bytes(&wav_bytes).expect("decode cursor stem WAV");
    let samples = reader.read_samples();
    assert_eq!(samples.len(), 4_800 * STEREO_CHANNELS);
    let amp = goertzel_amplitude_ch0(&samples, STEREO_CHANNELS, SAMPLE_RATE_48K, 330.0);
    assert!((amp - 0.5).abs() < 0.03, "Expected 0.5 @ 330 Hz, got {amp}");
}
