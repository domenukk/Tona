use alloc::{sync::Arc, vec::Vec};

use crossbeam_channel::Sender;

use crate::{
    background_worker::BackgroundWorker,
    dsp::analysis::{compute_lufs, compute_waveform_peaks, estimate_bpm_from_samples},
};

/// Maximum number of pending background analysis requests queued before back-pressure.
pub const BACKGROUND_CHANNEL_CAPACITY: usize = 16;

/// A request to analyze an audio sample in the background.
#[derive(Debug)]
pub struct BackgroundAnalysisRequest {
    /// The sample data.
    pub sample_data: Arc<Vec<f32>>,
    /// The sample rate.
    pub sample_rate: u32,
    /// The number of channels.
    pub channels: u32,
    /// Number of buckets for waveform peak computation.
    pub num_waveform_buckets: usize,
    /// The channel to send the result back to.
    pub reply_sender: Sender<BackgroundAnalysisResult>,
}

/// The result of a background analysis task.
#[derive(Debug)]
pub struct BackgroundAnalysisResult {
    /// Waveform peaks (min, max) per bucket.
    pub waveform_peaks: Vec<(f32, f32)>,
    /// Estimated BPM.
    pub bpm: Option<f32>,
    /// Loudness in LUFS.
    pub loudness: f32,
}

/// Manager for background analysis tasks.
#[derive(Debug)]
pub struct BackgroundAnalyzer {
    worker: BackgroundWorker<BackgroundAnalysisRequest>,
}

impl Default for BackgroundAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl BackgroundAnalyzer {
    /// Creates a new `BackgroundAnalyzer` and spawns its worker thread.
    #[must_use]
    pub fn new() -> Self {
        let worker = BackgroundWorker::new(
            "BackgroundAnalyzer",
            BACKGROUND_CHANNEL_CAPACITY,
            |request: BackgroundAnalysisRequest| {
                crate::logging::info!("Received background analysis request.");

                let samples = &request.sample_data;

                let waveform_peaks =
                    compute_waveform_peaks(samples, request.channels, request.num_waveform_buckets);

                let bpm = estimate_bpm_from_samples(samples, request.sample_rate, request.channels);

                let loudness = compute_lufs(samples, request.channels);

                let result = BackgroundAnalysisResult {
                    waveform_peaks,
                    bpm,
                    loudness,
                };

                if let Err(e) = request.reply_sender.send(result) {
                    crate::logging::error!("Failed to send background analysis result: {e:?}");
                }
            },
        );

        Self { worker }
    }

    /// Sends a request to the background analyzer.
    ///
    /// # Errors
    /// Returns a boxed [`crossbeam_channel::SendError`] if the worker thread has
    /// stopped and the request channel is disconnected.
    pub fn request_analysis(
        &self,
        request: BackgroundAnalysisRequest,
    ) -> Result<(), Box<crossbeam_channel::SendError<BackgroundAnalysisRequest>>> {
        self.worker.send(request).map_err(Box::new)
    }
}
