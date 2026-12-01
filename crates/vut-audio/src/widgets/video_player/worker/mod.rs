mod containers;
mod mp4_mkv;
mod pixel_convert;
mod simple_formats;

use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

use containers::VideoDecoderBackend;
use pixel_convert::{RGBA_CHANNELS, RgbaBufferPool};
use tracing::{error, warn};

use super::{DEFAULT_DURATION_FRAMES, VideoCommand, VideoData};

/// Total uncompressed RGBA cache budget per video player worker (128 MiB).
const MAX_CACHE_BYTES: usize = 128 * 1024 * 1024;
const MIN_CACHE_FRAMES: usize = 4;
const MAX_CACHE_FRAMES: usize = 100;
const WORKER_WAIT_TIMEOUT_MS: u64 = 10;

/// Computes the bounded cached frame count from `MAX_CACHE_BYTES` and per-frame RGBA size.
#[must_use]
pub const fn compute_cache_frame_budget(width: u32, height: u32) -> usize {
    let pixels = (width as usize).saturating_mul(height as usize);
    let frame_bytes = pixels.saturating_mul(RGBA_CHANNELS);
    if frame_bytes == 0 {
        return MIN_CACHE_FRAMES;
    }
    let count = MAX_CACHE_BYTES / frame_bytes;
    if count < MIN_CACHE_FRAMES {
        MIN_CACHE_FRAMES
    } else if count > MAX_CACHE_FRAMES {
        MAX_CACHE_FRAMES
    } else {
        count
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PendingControl {
    None,
    Seek(u32),
    Stop,
}

fn drain_pending_commands(receiver: &mpsc::Receiver<VideoCommand>) -> PendingControl {
    let mut latest = PendingControl::None;
    loop {
        match receiver.try_recv() {
            Ok(VideoCommand::Seek(target_frame)) => latest = PendingControl::Seek(target_frame),
            Ok(VideoCommand::Stop) | Err(mpsc::TryRecvError::Disconnected) => {
                return PendingControl::Stop;
            }
            Err(mpsc::TryRecvError::Empty) => return latest,
        }
    }
}

fn wait_for_command_blocking(receiver: &mpsc::Receiver<VideoCommand>) -> PendingControl {
    let first = match receiver.recv() {
        Ok(VideoCommand::Seek(target_frame)) => PendingControl::Seek(target_frame),
        Ok(VideoCommand::Stop) | Err(mpsc::RecvError) => return PendingControl::Stop,
    };
    match drain_pending_commands(receiver) {
        PendingControl::None => first,
        newer => newer,
    }
}

fn wait_for_command_timeout(
    receiver: &mpsc::Receiver<VideoCommand>,
    timeout: Duration,
) -> PendingControl {
    let first = match receiver.recv_timeout(timeout) {
        Ok(VideoCommand::Seek(target_frame)) => PendingControl::Seek(target_frame),
        Ok(VideoCommand::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => {
            return PendingControl::Stop;
        }
        Err(mpsc::RecvTimeoutError::Timeout) => return PendingControl::None,
    };
    match drain_pending_commands(receiver) {
        PendingControl::None => first,
        newer => newer,
    }
}

fn store_video_data(
    video_data_arc: &Arc<Mutex<Option<Result<VideoData, String>>>>,
    value: Result<VideoData, String>,
) {
    match video_data_arc.lock() {
        Ok(mut guard) => *guard = Some(value),
        Err(err) => warn!("Video metadata mutex poisoned while storing status: {err}"),
    }
}

fn update_stream_frame(video_data_arc: &Arc<Mutex<Option<Result<VideoData, String>>>>, frame: u32) {
    match video_data_arc.lock() {
        Ok(mut guard) => {
            if let Some(Ok(data)) = guard.as_mut() {
                data.current_stream_frame = frame;
            }
        }
        Err(err) => warn!("Video metadata mutex poisoned while updating stream frame: {err}"),
    }
}

fn apply_seek(
    target_frame: u32,
    backend: &mut VideoDecoderBackend,
    cache: &Arc<Mutex<HashMap<u32, Vec<u8>>>>,
    video_data_arc: &Arc<Mutex<Option<Result<VideoData, String>>>>,
    pool: &mut RgbaBufferPool,
    min_emit_frame: &mut u32,
    end_of_stream: &mut bool,
) {
    if let Err(err) = backend.seek(target_frame, pool) {
        error!("Failed to seek video: {err}");
    }
    *min_emit_frame = target_frame;
    *end_of_stream = false;
    match cache.lock() {
        Ok(mut lock) => {
            for (_frame_id, buf) in lock.drain() {
                pool.recycle(buf);
            }
        }
        Err(err) => warn!("Video frame cache mutex poisoned on seek: {err}"),
    }
    update_stream_frame(video_data_arc, target_frame);
}

/// Pure-Rust background video decoder populating a byte-budgeted RGBA frame cache.
///
/// Supports H.264 and VP9 inside MP4/MOV/M4V and Matroska/WebM, VP9 IVF, YUV4MPEG2 (`.y4m`),
/// animated `.gif`, and raw Annex-B `.h264` with zero system libraries.
pub(super) fn video_worker(
    path: String,
    command_receiver: mpsc::Receiver<VideoCommand>,
    cache: Arc<Mutex<HashMap<u32, Vec<u8>>>>,
    video_data_arc: Arc<Mutex<Option<Result<VideoData, String>>>>,
) {
    let (mut backend, meta) = match VideoDecoderBackend::open(Path::new(&path)) {
        Ok(opened) => opened,
        Err(err) => {
            store_video_data(&video_data_arc, Err(err));
            return;
        }
    };

    let frame_budget = compute_cache_frame_budget(meta.width, meta.height);
    let mut pool = RgbaBufferPool::default();

    store_video_data(
        &video_data_arc,
        Ok(VideoData {
            width: meta.width,
            height: meta.height,
            fps: meta.fps as f32,
            duration_frames: meta.duration_frames,
            current_stream_frame: 0,
        }),
    );

    let mut min_emit_frame = 0u32;
    let mut end_of_stream = false;

    loop {
        match drain_pending_commands(&command_receiver) {
            PendingControl::Stop => break,
            PendingControl::Seek(target_frame) => apply_seek(
                target_frame,
                &mut backend,
                &cache,
                &video_data_arc,
                &mut pool,
                &mut min_emit_frame,
                &mut end_of_stream,
            ),
            PendingControl::None => {}
        }

        if end_of_stream {
            match wait_for_command_blocking(&command_receiver) {
                PendingControl::Stop => break,
                PendingControl::Seek(target_frame) => apply_seek(
                    target_frame,
                    &mut backend,
                    &cache,
                    &video_data_arc,
                    &mut pool,
                    &mut min_emit_frame,
                    &mut end_of_stream,
                ),
                PendingControl::None => {}
            }
            continue;
        }

        let cache_full = match cache.lock() {
            Ok(lock) => lock.len() >= frame_budget,
            Err(err) => {
                warn!("Video frame cache mutex poisoned: {err}");
                break;
            }
        };
        if cache_full {
            match wait_for_command_timeout(
                &command_receiver,
                Duration::from_millis(WORKER_WAIT_TIMEOUT_MS),
            ) {
                PendingControl::Stop => break,
                PendingControl::Seek(target_frame) => apply_seek(
                    target_frame,
                    &mut backend,
                    &cache,
                    &video_data_arc,
                    &mut pool,
                    &mut min_emit_frame,
                    &mut end_of_stream,
                ),
                PendingControl::None => {}
            }
            continue;
        }

        let Some(decoded) = backend.next_frame(min_emit_frame, &mut pool) else {
            end_of_stream = true;
            continue;
        };

        if decoded.frame_index < min_emit_frame {
            pool.recycle(decoded.rgba);
            continue;
        }

        match cache.lock() {
            Ok(mut lock) => {
                if let Some(replaced) = lock.insert(decoded.frame_index, decoded.rgba) {
                    pool.recycle(replaced);
                }
                while lock.len() > frame_budget {
                    let Some(&oldest_key) = lock.keys().min() else {
                        break;
                    };
                    if let Some(evicted) = lock.remove(&oldest_key) {
                        pool.recycle(evicted);
                    }
                }
            }
            Err(err) => {
                pool.recycle(decoded.rgba);
                warn!("Video frame cache mutex poisoned while caching: {err}");
            }
        }

        update_stream_frame(&video_data_arc, decoded.frame_index);
    }
}
