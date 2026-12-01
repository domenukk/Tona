#![cfg(feature = "std")]

use tonband::{
    commands::AudioCommand,
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphNode, NodeId},
    modules::poly_synth::PolySynthNode,
    offline_renderer::OfflineRenderContext,
};

#[test]
fn test_poly_synth_glitch_repro() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let synth_id = NodeId::new();

    let mut poly_node = PolySynthNode::new(8);
    poly_node.set_parameter("unison", DataValue::Control(0.65));
    poly_node.set_parameter("waveform_secondary", DataValue::Control(1.0));
    poly_node.set_parameter("mix", DataValue::Control(0.5));

    let sender = context.command_sender();
    sender
        .send(AudioCommand::SpawnNode(synth_id, Box::new(poly_node)))
        .unwrap();
    sender
        .send(AudioCommand::SetMasterOutput(Some(synth_id)))
        .unwrap();
    sender.send(AudioCommand::ForceRebuild).unwrap();

    context.midi_input_node = Some(synth_id);
    context.render(0.01, |_| {});

    // Inject many notes quickly to trigger voice stealing
    if let Some(midi_tx) = &context.midi_input {
        for i in 0..100 {
            midi_tx
                .send(TimedMidiEvent {
                    timing: i * 10, // Very fast succession (every 10 samples)
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: u8::try_from(60 + (i % 12)).unwrap(),
                        velocity: 0.1, // Very low velocity to avoid clipping
                    },
                })
                .unwrap();
        }
    }

    // Render 1 second of audio
    let samples = context.render(1.0, |_| {});
    assert_ne!(samples.len(), 0);

    // Analyze >6 kHz residual (4th-order Butterworth HPF) for isolated voice-stealing clicks
    let channels = 2usize;
    let frames = samples.len() / channels;
    let sr = 44_100.0_f64;
    let window = ((0.020 * sr) as usize).max(8);

    for ch in 0..channels {
        let mut hp: Vec<f64> = (0..frames)
            .map(|f| f64::from(samples[f * channels + ch]))
            .collect();
        let wc = (core::f64::consts::PI * 6000.0 / sr).tan();
        let wc2 = wc * wc;
        for k in 0..2 {
            let theta = core::f64::consts::PI * ((2 * k + 1) as f64) / 8.0;
            let alpha = 2.0 * theta.sin();
            let a0 = 1.0 + alpha * wc + wc2;
            let b0 = 1.0 / a0;
            let b1 = -2.0 / a0;
            let b2 = 1.0 / a0;
            let a1 = 2.0 * (wc2 - 1.0) / a0;
            let a2 = (1.0 - alpha * wc + wc2) / a0;
            let (mut z1, mut z2) = (0.0_f64, 0.0_f64);
            for s in &mut hp {
                let x = *s;
                let y = b0 * x + z1;
                z1 = b1 * x - a1 * y + z2;
                z2 = b2 * x - a2 * y;
                *s = y;
            }
        }

        let d_len = hp.len() - 1;
        let mut d1 = vec![0.0_f64; d_len];
        let mut prefix_sq = vec![0.0_f64; d_len + 1];
        for i in 0..d_len {
            let d = (hp[i + 1] - hp[i]).abs();
            d1[i] = d;
            prefix_sq[i + 1] = prefix_sq[i] + d * d;
        }

        let half_w = (window - 1) / 2;
        let inv_w = 1.0 / (window as f64);
        let mut isolated_clicks = 0usize;
        let mut last: isize = -(window as isize);

        for i in window..(d_len - window) {
            let d = d1[i];
            if d <= 0.05 {
                continue;
            }
            let neighbours = d1[i - 2].max(d1[i + 2]);
            if d <= 3.0 * neighbours {
                continue;
            }
            let k = i + half_w;
            let start = k.saturating_sub(window - 1);
            let end = (k + 1).min(d_len);
            let local_rms = ((prefix_sq[end] - prefix_sq[start]) * inv_w)
                .max(0.0)
                .sqrt();
            if d > 12.0 * local_rms && (i as isize) - last > (window as isize) {
                isolated_clicks += 1;
                last = i as isize;
            }
        }
        assert_eq!(
            isolated_clicks, 0,
            "Channel {ch} had {isolated_clicks} isolated voice-stealing click(s)"
        );
    }
}
