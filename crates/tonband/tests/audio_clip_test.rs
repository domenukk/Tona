#[cfg(all(feature = "std", feature = "time-stretch"))]
mod tests {
    use std::{sync::Arc, vec::Vec};

    use tonband::{
        graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
        modules::audio_clip::AudioClipNode,
    };

    const fn f64_to_f32(x: f64) -> f32 {
        x as f32
    }

    #[test]
    fn test_audio_clip_playback() {
        let mut node = AudioClipNode::default();

        // Create dummy sample data: 1 second of 440Hz sine wave at 44100Hz, mono
        let sample_rate = 44_100.0;
        let mut data = Vec::with_capacity(44_100);
        for i in 0..44100 {
            let t = f32::from(u16::try_from(i).unwrap()) / sample_rate;
            data.push((t * 440.0 * 2.0 * core::f32::consts::PI).sin());
        }

        node.sample_data = Some(Arc::new(data));
        node.channels = 1;
        node.sample_rate = sample_rate;
        node.source_bpm = 120.0;
        node.target_bpm = 120.0;
        node.start_beat = 0.0;
        node.length_beats = 4.0; // 2 seconds at 120 BPM

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            active_take: None,
            sample_rate: f64::from(sample_rate),
            transport: &tonband::graph::Transport {
                bpm: 120.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let frames = 256;
        node.activate_impl(f64::from(sample_rate), frames);
        let mut pos_buf = pool.get_audio_buffer(frames, 1);
        // Fill position ramp with 0.0 (start of clip)
        pos_buf.fill(0.0);

        let mut inputs = DataBatch::new(Vec::new());
        inputs.push(DataValue::Audio(pos_buf));

        let output = node.process_buffer(inputs, frames, &mut pool, &ctx);

        let out_audio = output.get(0).unwrap().as_audio().unwrap();
        assert_eq!(out_audio.channels(), 2); // AudioClipNode outputs stereo
        assert_eq!(out_audio.frames(), frames);

        // Check that we got some audio (not silent)
        assert!(!out_audio.is_silent());
    }

    #[test]
    fn test_audio_clip_time_stretch() {
        let mut node = AudioClipNode::default();

        let sample_rate = 44_100.0;
        let mut data = Vec::with_capacity(44_100);
        for i in 0..44100 {
            data.push(f32::from(u16::try_from(i).unwrap())); // Simple ramp to easily check position
        }

        node.sample_data = Some(Arc::new(data));
        node.channels = 1;
        node.sample_rate = sample_rate;
        node.source_bpm = 120.0;
        node.target_bpm = 60.0; // Play at half speed
        node.start_beat = 0.0;
        node.length_beats = 4.0;

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            active_take: None,
            sample_rate: f64::from(sample_rate),
            transport: &tonband::graph::Transport {
                bpm: 60.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let frames = 256;
        node.activate_impl(f64::from(sample_rate), frames);
        let mut pos_buf = pool.get_audio_buffer(frames, 1);
        pos_buf.fill(0.0);

        let mut inputs = DataBatch::new(Vec::new());
        inputs.push(DataValue::Audio(pos_buf));

        node.process_buffer(inputs, frames, &mut pool, &ctx);

        assert!((node.source_position - 128.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_audio_clip_dynamic_tempo() {
        let mut node = AudioClipNode::default();

        let sample_rate = 44_100.0;
        let mut data = Vec::with_capacity(44_100);
        for i in 0..44100 {
            data.push(f32::from(u16::try_from(i).unwrap()));
        }

        node.sample_data = Some(Arc::new(data));
        node.channels = 1;
        node.sample_rate = sample_rate;
        node.source_bpm = 120.0;
        node.target_bpm = 0.0; // Follow transport
        node.start_beat = 0.0;
        node.length_beats = 10.0;

        let mut pool = AudioBufferPool::new();
        let mut ctx = ProcessContext {
            active_take: None,
            sample_rate: f64::from(sample_rate),
            transport: &tonband::graph::Transport {
                bpm: 120.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let frames = 256;
        node.activate_impl(f64::from(sample_rate), frames);
        let mut pos_buf = pool.get_audio_buffer(frames, 1);
        pos_buf.fill(0.0);

        let mut inputs = DataBatch::new(Vec::new());
        inputs.push(DataValue::Audio(pos_buf));

        node.process_buffer(inputs, frames, &mut pool, &ctx);

        // At 120 BPM (same as source), we should consume exactly 'frames' samples
        assert!((node.source_position - 256.0).abs() < f64::EPSILON);

        // Now change transport BPM
        let mut t = ctx.transport.clone();
        t.bpm = 60.0;
        ctx = ProcessContext {
            active_take: None,
            transport: &t,
            ..ctx
        };

        let mut pos_buf2 = pool.get_audio_buffer(frames, 1);
        // Advance position in beats: 256 frames at 120 BPM is 256 / 44_100 seconds.
        // Beats = seconds * (BPM / 60) = (256 / 44_100) * (120 / 60) = 512 / 44100.
        let advanced_beats = (256.0 / 44_100.0) * (120.0 / 60.0);
        pos_buf2.fill(f64_to_f32(advanced_beats));

        let mut inputs2 = DataBatch::new(Vec::new());
        inputs2.push(DataValue::Audio(pos_buf2));

        node.process_buffer(inputs2, frames, &mut pool, &ctx);

        // At 60 BPM, we should consume half as many samples: 128.
        // Total should be 256 + 128 = 384.
        assert!((node.source_position - 384.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_audio_clip_pitch_curve() {
        tonband::buffer_pool::set_allow_pool_expansion(true);
        let mut node = AudioClipNode::default();

        let sample_rate = 44_100.0;
        let mut data = Vec::with_capacity(44_100);
        for i in 0..44100 {
            let t = i as f32 / sample_rate;
            data.push((t * 440.0 * 2.0 * core::f32::consts::PI).sin());
        }

        node.sample_data = Some(Arc::new(data.clone()));
        node.channels = 1;
        node.sample_rate = sample_rate;
        node.source_bpm = 120.0;
        node.target_bpm = 120.0;
        node.start_beat = 0.0;
        node.length_beats = 4.0;

        // Create a pitch curve that shifts up by 12 semitones (1 octave)
        let points = vec![tonband::data_model::automation::AutomationPoint {
            position_beats: 0.0,
            value: 12.0,
            curve: tonband::data_model::automation::CurveType::Linear,
        }];
        let pitch_curve = tonband::data_model::arranger::PitchCurve {
            lane: tonband::data_model::automation::AutomationLane {
                points,
                loop_start_idx: None,
                loop_end_idx: None,
            },
        };
        node.pitch_curve = Some(pitch_curve);

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            active_take: None,
            sample_rate: f64::from(sample_rate),
            transport: &tonband::graph::Transport {
                bpm: 120.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let frames = 4096;
        node.activate_impl(f64::from(sample_rate), frames);
        let mut pos_buf = pool.get_audio_buffer(frames, 1);
        pos_buf.fill(0.0);

        let mut inputs = DataBatch::new(Vec::new());
        inputs.push(DataValue::Audio(pos_buf));

        let output = node.process_buffer(inputs, frames, &mut pool, &ctx);

        let out_audio = output.get(0).unwrap().as_audio().unwrap();
        assert_eq!(out_audio.channels(), 2);
        assert_eq!(out_audio.frames(), frames);

        assert!(!out_audio.is_silent());

        // Now run without pitch curve and compare
        let mut node2 = AudioClipNode {
            sample_data: Some(Arc::new(data)),
            channels: 1,
            sample_rate,
            source_bpm: 120.0,
            target_bpm: 120.0,
            start_beat: 0.0,
            length_beats: 4.0,
            ..AudioClipNode::default()
        };
        node2.activate_impl(f64::from(sample_rate), frames);

        let mut pos_buf2 = pool.get_audio_buffer(frames, 1);
        pos_buf2.fill(0.0);
        let mut inputs2 = DataBatch::new(Vec::new());
        inputs2.push(DataValue::Audio(pos_buf2));

        let output2 = node2.process_buffer(inputs2, frames, &mut pool, &ctx);
        let out_audio2 = output2.get(0).unwrap().as_audio().unwrap();

        // They should be different because one is pitch shifted
        let raw1 = out_audio.as_raw();
        let raw2 = out_audio2.as_raw();

        let mut different = false;
        for i in 0..raw1.len() {
            if (raw1[i] - raw2[i]).abs() > 1e-5 {
                different = true;
                break;
            }
        }
        assert!(different);
    }

    #[test]
    fn test_audio_clip_warp_marker_transient_alignment() {
        use tonband::data_model::arranger::WarpMarker;

        let mut node = AudioClipNode::default();
        let sample_rate = 44_100.0;
        let mut data = vec![0.0; 44_100];

        // Create a transient at sample 22_050 (0.5s in 120BPM = beat 1.0)
        data[22_050] = 1.0;
        data[22_051] = -0.5;

        node.sample_data = Some(Arc::new(data));
        node.channels = 1;
        node.sample_rate = sample_rate;
        node.source_bpm = 120.0;
        node.target_bpm = 120.0; // Playback at 120 BPM normally
        node.start_beat = 0.0;
        node.length_beats = 4.0;

        // Apply a warp marker that forces the transient (sample 22_050)
        // to appear at beat 1.5 instead of 1.0. This stretches the first half heavily (1.5x slower).
        node.warp_markers = vec![
            WarpMarker {
                sample_offset: 0,
                beat_offset: 0.0,
            },
            WarpMarker {
                sample_offset: 22_050,
                beat_offset: 1.5,
            },
            WarpMarker {
                sample_offset: 44_100,
                beat_offset: 2.0,
            },
        ];

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            active_take: None,
            sample_rate: f64::from(sample_rate),
            transport: &tonband::graph::Transport {
                bpm: 120.0,
                ..Default::default()
            },
            ..Default::default()
        };

        // Render block by block until we hit 34_000 to pass the transient mapped to beat 1.5 (0.75s = 33_075 samples at 120 BPM).
        let frames = 512;
        node.activate_impl(f64::from(sample_rate), frames);
        let mut total_rendered = 0;
        let mut peak_val = 0.0f32;
        let mut peak_pos = 0;

        let mut current_beat = 0.0;
        let beat_increment = (frames as f64) * (120.0 / 60.0) / 44_100.0;

        while total_rendered < 35_000 {
            let mut pos_buf = pool.get_audio_buffer(frames, 1);
            pos_buf.fill(f64_to_f32(current_beat));

            let mut inputs = DataBatch::new(Vec::new());
            inputs.push(DataValue::Audio(pos_buf));

            let output = node.process_buffer(inputs, frames, &mut pool, &ctx);
            let out_audio = output.get(0).unwrap().as_audio().unwrap();
            let raw = out_audio.as_raw();

            for i in 0..frames {
                let s = raw[i * 2].abs(); // Left channel
                if s > peak_val {
                    peak_val = s;
                    peak_pos = total_rendered + i;
                }
            }

            total_rendered += frames;
            current_beat += beat_increment;
        }

        // Transient appears near warped position (sample ~33_075) with preserved amplitude, accounting for PV latency.
        assert!(
            peak_val > 0.1,
            "Transient amplitude was lost, max peak: {peak_val}"
        );
        let expected_pos = 33_075;
        let latency = 1561; // Observed PV latency
        let error = (peak_pos as isize - (expected_pos + latency)).abs();
        assert!(
            error < 500,
            "Transient misaligned! Expected near {}, got {}",
            expected_pos + latency,
            peak_pos
        );
    }
}
