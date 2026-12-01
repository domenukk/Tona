use alloc::{sync::Arc, vec::Vec};
use core::sync::atomic::{AtomicUsize, Ordering};

use crate::{buffer_pool::AudioBufferPool, commands::IpcStatus};

static DROPPED_STATUS_COUNT: AtomicUsize = AtomicUsize::new(0);

/// Number of reusable `Arc<Vec<f32>>` slots kept per visualizer output.
pub const VISUALIZER_ARC_POOL_SIZE: usize = 8;

/// Default sample capacity when initializing a visualizer `Arc<Vec<f32>>` slot.
pub const DEFAULT_VISUALIZER_CAPACITY: usize = 1024;

/// Handle for sending visualization data from DSP to UI.
///
/// Reuses a fixed pool of `Arc<Vec<f32>>` buffers via `Arc::get_mut` for
/// zero-allocation, zero-copy sharing between the DSP and UI threads once
/// warmed up.
#[derive(Debug)]
pub struct VisualizerOutput {
    node_id: u32,
    /// Decimation factor (e.g. 4 means keep 1 sample every 4).
    decimation: u32,
    /// Reusable `Arc<Vec<f32>>` pool; holding one reference here ensures
    /// dropping a clone on the UI thread (or on queue overflow) only
    /// decrements the reference count without freeing on the RT thread.
    shared_pool: [Option<Arc<Vec<f32>>>; VISUALIZER_ARC_POOL_SIZE],
}

impl Default for VisualizerOutput {
    fn default() -> Self {
        Self::new(0, 1)
    }
}

impl VisualizerOutput {
    #[must_use]
    pub const fn new(node_id: u32, decimation: u32) -> Self {
        Self {
            node_id,
            decimation,
            shared_pool: [const { None }; VISUALIZER_ARC_POOL_SIZE],
        }
    }

    /// Updates the runtime `node_id` and `decimation` factor without reallocating `shared_pool`.
    #[inline]
    pub const fn configure(&mut self, node_id: u32, decimation: u32) {
        self.node_id = node_id;
        self.decimation = decimation;
    }

    /// Total visualizer status frames dropped due to a full status queue.
    #[must_use]
    pub fn dropped_status_count() -> usize {
        DROPPED_STATUS_COUNT.load(Ordering::Relaxed)
    }

    /// Pre-allocates the internal `Arc<Vec<f32>>` pool outside the real-time thread.
    pub fn preallocate(&mut self, capacity: usize) {
        let cap = capacity.max(DEFAULT_VISUALIZER_CAPACITY);
        for slot in &mut self.shared_pool {
            if slot.is_none() {
                *slot = Some(Arc::new(Vec::with_capacity(cap)));
            }
        }
    }

    fn fill_samples(vec: &mut Vec<f32>, samples: &[f32], decimation: u32, max_items: usize) {
        vec.clear();
        if decimation <= 1 {
            let take_len = samples.len().min(max_items);
            vec.extend_from_slice(&samples[..take_len]);
        } else {
            for sample in samples.iter().step_by(decimation as usize).take(max_items) {
                vec.push(*sample);
            }
        }
    }

    /// Pushes audio samples to the visualizer.
    ///
    /// Handles decimation and sends the buffer to the UI via the status queue.
    /// Reuses an existing `Arc<Vec<f32>>` whose UI reference has been dropped
    /// (`Arc::get_mut` succeeds), avoiding heap allocations in real-time context.
    pub fn push_samples(
        &mut self,
        samples: &[f32],
        pool: &mut AudioBufferPool,
        status_queue: Option<&crossbeam_queue::ArrayQueue<IpcStatus>>,
    ) {
        let Some(status_queue) = status_queue else {
            return;
        };
        if status_queue.is_full() {
            DROPPED_STATUS_COUNT.fetch_add(1, Ordering::Relaxed);
            return;
        }

        let output_len = if self.decimation > 1 {
            samples.len().div_ceil(self.decimation as usize)
        } else {
            samples.len()
        };

        #[cfg(feature = "std")]
        let in_rt = crate::safety::is_in_real_time_context();
        #[cfg(not(feature = "std"))]
        let in_rt = true;

        // 1. Try to reuse an existing uniquely-owned `Arc<Vec<f32>>` slot.
        for slot in &mut self.shared_pool {
            if let Some(arc) = slot
                && let Some(vec_mut) = Arc::get_mut(arc)
            {
                if vec_mut.capacity() < output_len && !in_rt {
                    vec_mut.reserve(output_len - vec_mut.len());
                }
                let max_items = if in_rt {
                    vec_mut.capacity().min(output_len)
                } else {
                    output_len
                };
                Self::fill_samples(vec_mut, samples, self.decimation, max_items);
                let shared_buffer = Arc::clone(arc);
                let status = IpcStatus::VisualizerReady {
                    node_id: self.node_id,
                    shared_buffer,
                };
                if let Err(_dropped) = status_queue.push(status) {
                    DROPPED_STATUS_COUNT.fetch_add(1, Ordering::Relaxed);
                }
                return;
            }
        }

        // 2. No reusable `Arc` slot available. In strict real-time context,
        // skip this visualization frame rather than allocating `Arc` on the heap.
        if in_rt {
            return;
        }

        let mut vec = pool.get_vec_f32(output_len.max(DEFAULT_VISUALIZER_CAPACITY));
        Self::fill_samples(&mut vec, samples, self.decimation, output_len);
        let shared_buffer = Arc::new(vec);

        let status = IpcStatus::VisualizerReady {
            node_id: self.node_id,
            shared_buffer,
        };

        if let Err(IpcStatus::VisualizerReady { shared_buffer, .. }) = status_queue.push(status) {
            DROPPED_STATUS_COUNT.fetch_add(1, Ordering::Relaxed);
            if let Some(returned_vec) = Arc::into_inner(shared_buffer) {
                pool.return_vec_f32(returned_vec);
            }
        }
    }
}

/// Zero-allocation graph execution and sink-queue health telemetry snapshot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GraphTelemetry {
    /// Total visualizer status frames dropped due to a full IPC status queue.
    pub dropped_visualizer_status_count: usize,
    /// Total live-preview video frames dropped across active `VideoOutNode` sinks.
    pub dropped_video_frames: u64,
    /// Number of full graph topology rebuilds executed on the audio thread.
    pub topology_rebuild_count: u64,
    /// Duration of the most recent DSP process block in microseconds.
    pub last_process_duration_us: u32,
    /// Whether real-time DSP load-shedding auto-bypass is currently active.
    pub auto_bypass_active: bool,
}

#[cfg(test)]
mod tests {
    use alloc::boxed::Box;
    use core::sync::atomic::Ordering;

    use crossbeam_queue::ArrayQueue;

    use super::*;
    use crate::{
        AudioThreadState,
        commands::AudioCommand,
        engine::AudioDiagnostics,
        graph::NodeId,
        modules::video_out::{VideoOutNode, VisualFrameUniforms},
        queues::CommandQueue,
    };

    #[test]
    fn test_visualizer_output_overflow_increments_dropped_status_count() {
        let queue = ArrayQueue::<IpcStatus>::new(2);
        let mut pool = AudioBufferPool::new();
        let mut vis = VisualizerOutput::new(7, 2);
        vis.preallocate(64);
        let samples = [0.25_f32; 64];

        let before = VisualizerOutput::dropped_status_count();
        vis.push_samples(&samples, &mut pool, Some(&queue));
        vis.push_samples(&samples, &mut pool, Some(&queue));
        assert_eq!(queue.len(), 2);

        let filled_baseline = VisualizerOutput::dropped_status_count();
        assert!(filled_baseline >= before);

        vis.push_samples(&samples, &mut pool, Some(&queue));
        vis.push_samples(&samples, &mut pool, Some(&queue));
        vis.push_samples(&samples, &mut pool, Some(&queue));

        let after_drops = VisualizerOutput::dropped_status_count();
        assert!(
            after_drops >= filled_baseline + 3,
            "Expected at least 3 dropped visualizer frames on full queue (baseline={filled_baseline}, after={after_drops})"
        );
    }

    #[test]
    fn test_graph_telemetry_and_diagnostics_surface_dropped_visualizer_and_video_frames() {
        const FRAMES_PER_BLOCK: usize = 200;
        const CHANNELS: usize = 2;
        const BLOCKS_PER_VIDEO_FRAME: usize = 4;
        const VIDEO_FRAMES_TO_EMIT: usize = 6;

        let queue = ArrayQueue::<IpcStatus>::new(1);
        let mut pool = AudioBufferPool::new();
        let mut vis = VisualizerOutput::new(11, 1);
        let samples = [0.5_f32; 32];
        vis.preallocate(samples.len());
        vis.push_samples(&samples, &mut pool, Some(&queue));
        let vis_before = VisualizerOutput::dropped_status_count();
        vis.push_samples(&samples, &mut pool, Some(&queue));
        assert!(VisualizerOutput::dropped_status_count() > vis_before);

        let (prod, _cons) = rtrb::RingBuffer::<VisualFrameUniforms>::new(2);
        let video_node = VideoOutNode::new(Some(prod));
        let video_id = NodeId::new();

        let mut state = AudioThreadState::new(2, 48_000.0);
        let cmd_q = CommandQueue::new();
        assert!(
            cmd_q
                .send(AudioCommand::SpawnNode(video_id, Box::new(video_node)))
                .is_ok()
        );
        assert!(
            cmd_q
                .send(AudioCommand::SetMasterOutput(Some(video_id)))
                .is_ok()
        );
        assert!(cmd_q.send(AudioCommand::ForceRebuild).is_ok());

        // 800 frames @ 48 kHz = 1 video frame @ 60 FPS; render in 200-frame blocks
        // (<= embedded MAX_FRAMES = 256) so 24 blocks = 4,800 frames = 6 video frames
        // into a 2-slot ringbuffer => 4 drops with zero real-time pool allocation.
        let mut out = [0.0_f32; FRAMES_PER_BLOCK * CHANNELS];
        for _ in 0..(BLOCKS_PER_VIDEO_FRAME * VIDEO_FRAMES_TO_EMIT) {
            state.process(&mut out, None, &cmd_q);
        }

        let telem = state.graph_telemetry();
        assert_eq!(state.last_graph_telemetry, telem);
        assert_eq!(
            telem.dropped_video_frames, 4,
            "Expected 4 dropped video frames (6 emitted into 2-slot ringbuffer)"
        );
        assert!(telem.dropped_visualizer_status_count > vis_before);

        let diag = AudioDiagnostics::default();
        diag.record_graph_telemetry(telem);
        assert_eq!(diag.dropped_video_frames.load(Ordering::Relaxed), 4);
        assert_eq!(
            diag.dropped_visualizer_status_count.load(Ordering::Relaxed),
            telem.dropped_visualizer_status_count
        );
    }
}
