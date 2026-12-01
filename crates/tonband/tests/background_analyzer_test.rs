#![cfg(feature = "std")]
use std::sync::Arc;

use crossbeam_channel::bounded;
use tonband::background_analyzer::{BackgroundAnalysisRequest, BackgroundAnalyzer};

#[test]
fn test_background_analyzer() {
    let analyzer = BackgroundAnalyzer::new();

    // Generate 1 second of audio (sine wave) at 44100Hz, stereo
    let sample_rate = 44_100;
    let channels = 2;
    let num_samples = sample_rate * channels;
    let mut samples = vec![0.0; num_samples as usize];

    for i in 0..sample_rate as usize {
        let val = (i as f32 * 2.0 * std::f32::consts::PI * 440.0 / sample_rate as f32).sin();
        samples[i * 2] = val;
        samples[i * 2 + 1] = val;
    }

    let sample_data = Arc::new(samples);
    let (reply_sender, reply_receiver) = bounded(1);

    let request = BackgroundAnalysisRequest {
        sample_data,
        sample_rate,
        channels,
        num_waveform_buckets: 10,
        reply_sender,
    };

    analyzer.request_analysis(request).unwrap();

    let result = reply_receiver.recv().unwrap();

    assert_eq!(result.waveform_peaks.len(), 10);
    // For a sine wave, peaks should be close to 1.0 and -1.0 in most buckets
    for (min, max) in result.waveform_peaks {
        assert!(min < -0.9);
        assert!(max > 0.9);
    }

    // Loudness should be non-silent
    assert!(result.loudness > -10.0);
}
