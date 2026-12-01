#![cfg(feature = "std")]

use core::sync::atomic::Ordering;
use std::sync::Mutex;

use tonband::{
    buffer_pool::{
        AudioBufferPool, MAX_CHANNELS, MAX_FRAMES, POOL_EXHAUSTION_COUNT, PooledBuffer,
        set_allow_pool_expansion,
    },
    events::{MidiEvent, TimedMidiEvent},
};

static GLOBAL_STATE_MUTEX: Mutex<()> = Mutex::new(());

#[test]
fn test_pooled_buffer_default() {
    let buf: PooledBuffer<f32> = PooledBuffer::default();
    assert_eq!(buf.capacity(), 0);
    assert_eq!(buf.as_vec().len(), 0);
}

#[test]
fn test_pooled_buffer_new() {
    let vec = vec![1.0, 2.0, 3.0];
    let buf = PooledBuffer::new(vec.clone());
    assert_eq!(buf.as_vec(), &vec);
    assert_eq!(buf.capacity(), vec.capacity());
}

#[test]
fn test_pooled_buffer_clone() {
    let vec = vec![1.0, 2.0, 3.0];
    let buf = PooledBuffer::new(vec);
    let cloned = buf.clone();
    assert_eq!(cloned.as_vec(), buf.as_vec());

    // Clean up to avoid leak detection
    drop(cloned.into_inner());
    drop(buf.into_inner());
}

#[test]
fn test_pooled_buffer_clear() {
    let mut buf = PooledBuffer::new(vec![1.0, 2.0, 3.0]);
    buf.clear();
    assert_eq!(buf.as_vec().len(), 0);
}

#[test]
fn test_pooled_buffer_into_inner() {
    let vec = vec![1.0, 2.0, 3.0];
    let buf = PooledBuffer::new(vec.clone());
    let inner = buf.into_inner();
    assert_eq!(inner, vec);
}

#[test]
fn test_pooled_buffer_as_vec_mut() {
    let mut buf = PooledBuffer::new(vec![1.0, 2.0, 3.0]);
    buf.as_vec_mut().push(4.0);
    assert_eq!(buf.as_vec(), &vec![1.0, 2.0, 3.0, 4.0]);
}

#[test]
fn test_pooled_buffer_clone_f32_with_pool() {
    let mut pool = AudioBufferPool::new();
    let buf = PooledBuffer::new(vec![1.0, 2.0, 3.0]);
    let cloned = buf.clone_f32_with_pool(&mut pool);
    assert_eq!(cloned.as_vec(), buf.as_vec());

    let empty_buf: PooledBuffer<f32> = PooledBuffer::new(Vec::new());
    let cloned_empty = empty_buf.clone_f32_with_pool(&mut pool);
    assert_eq!(cloned_empty.as_vec().len(), 0);
}

#[test]
fn test_pooled_buffer_clone_midi_with_pool() {
    let mut pool = AudioBufferPool::new();
    let event = TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    };
    let buf = PooledBuffer::new(vec![event]);
    let cloned = buf.clone_midi_with_pool(&mut pool);
    assert_eq!(cloned.as_vec(), buf.as_vec());
}

#[test]
fn test_audio_buffer_pool_new() {
    let pool = AudioBufferPool::new();
    drop(pool);
}

#[test]
fn test_audio_buffer_pool_get_audio_buffer() {
    let mut pool = AudioBufferPool::new();
    let buf = pool.get_audio_buffer(128, 2);
    assert_eq!(buf.frames(), 128);
    assert_eq!(buf.channels(), 2);
    // get_audio_buffer always returns zeroed buffers
    assert!(buf.as_raw().iter().all(|&v| v == 0.0));
    pool.return_audio_buffer(buf);
}

#[test]
fn test_audio_buffer_pool_get_midi_buffer() {
    let mut pool = AudioBufferPool::new();
    let buf = pool.get_midi_buffer();
    assert_eq!(buf.as_vec().len(), 0);
    pool.return_midi_buffer(buf);
}

#[test]
fn test_audio_buffer_pool_get_data_value_vec() {
    let mut pool = AudioBufferPool::new();
    let vec = pool.get_data_value_vec(10);
    assert_eq!(vec.len(), 0);
    pool.return_data_value_vec(vec);
}

#[test]
fn test_audio_buffer_pool_get_data_batch() {
    let mut pool = AudioBufferPool::new();
    let batch = pool.get_data_batch(10);
    assert_eq!(batch.0.as_vec().len(), 0);
    pool.return_data_batch(batch);
}

#[test]
fn test_create_from_planar() {
    let planar = vec![vec![1.0, 2.0, 3.0], vec![4.0, 5.0, 6.0]];
    let buf = AudioBufferPool::create_from_planar(&planar);
    assert_eq!(buf.as_vec(), &vec![1.0, 4.0, 2.0, 5.0, 3.0, 6.0]);

    let empty_planar: Vec<Vec<f32>> = Vec::new();
    let empty_buf = AudioBufferPool::create_from_planar(&empty_planar);
    assert_eq!(empty_buf.as_vec().len(), 0);
}

#[test]
fn test_midi_from() {
    let event = TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    };
    let buf = AudioBufferPool::midi_from(vec![event]);
    assert_eq!(buf.as_vec().len(), 1);
    assert!(matches!(buf.as_vec()[0].event, MidiEvent::NoteOn { .. }));
}

#[test]
fn test_audio_from() {
    let data = vec![1.0, 2.0, 3.0, 4.0];
    let buf = AudioBufferPool::audio_from(data, 2);
    assert_eq!(buf.channels(), 2);
    assert_eq!(buf.frames(), 2);
}

#[test]
fn test_create_automation_from_vec() {
    let pool = AudioBufferPool::new();
    let data = vec![1.0, 2.0, 3.0];
    let buf = pool.create_automation_from_vec(data.clone());
    assert_eq!(buf.as_vec(), &data);
}

#[test]
fn test_pool_expansion_behavior() {
    let _guard = GLOBAL_STATE_MUTEX.lock().unwrap_or_else(|e| e.into_inner());

    set_allow_pool_expansion(false);
    POOL_EXHAUSTION_COUNT.store(0, Ordering::Relaxed);
    let mut pool = AudioBufferPool::new();

    let large_frames = MAX_FRAMES * MAX_CHANNELS + 1;
    let buf = pool.get_audio_buffer(large_frames, 1);

    // Post-M3 contract: even with expansion disabled, an oversized request must
    // be served at the FULL requested capacity — never silently truncated to
    // `MAX_FRAMES * MAX_CHANNELS`. Truncation was the pre-M3 behavior that
    // silently dropped audio data (the root cause of the live_looper overdub
    // bug that M3 fixed via `resize` instead of `set_len`). This mirrors the
    // `--lib` guard `test_get_vec_f32_honors_capacity_when_scratch_undersized`.
    assert!(
        buf.frames() * buf.channels() >= large_frames,
        "oversized request must honor full capacity, not truncate"
    );
    // The oversized no-expansion path exceeds the pre-sized emergency scratch,
    // so it must be accounted as a pool-exhaustion event.
    assert!(
        POOL_EXHAUSTION_COUNT.load(Ordering::Relaxed) >= 1,
        "oversized no-expansion request must record an exhaustion event"
    );

    set_allow_pool_expansion(true);
}

#[test]
fn test_pool_exhaustion_midi() {
    let _guard = GLOBAL_STATE_MUTEX.lock().unwrap_or_else(|e| e.into_inner());

    set_allow_pool_expansion(false);
    POOL_EXHAUSTION_COUNT.store(0, Ordering::Relaxed);

    let mut pool = AudioBufferPool::new();

    let mut exhausted = false;
    let mut held_buffers = Vec::new();
    // We try many times to drain both local and global pools.
    for _ in 0..3_000_000 {
        held_buffers.push(pool.get_midi_buffer());
        if POOL_EXHAUSTION_COUNT.load(Ordering::Relaxed) > 0 {
            exhausted = true;
            break;
        }
    }

    assert!(exhausted, "Failed to exhaust pool after 3_000_000 tries");

    // Return all held buffers to the pool
    for buf in held_buffers {
        pool.return_midi_buffer(buf);
    }

    set_allow_pool_expansion(true);
}

#[test]
fn test_audio_buffer_resize_upmix() {
    let mut pool = AudioBufferPool::new();
    let mut buf = pool.get_audio_buffer(128, 1);
    buf.fill(1.0);
    assert_eq!(buf.frames(), 128);
    assert_eq!(buf.channels(), 1);

    buf.resize(128, 2, 0.0);
    assert_eq!(buf.frames(), 128);
    assert_eq!(buf.channels(), 2);

    let raw = buf.as_raw();
    for i in 0..128 {
        assert_eq!(raw[i * 2], 1.0);
        assert_eq!(raw[i * 2 + 1], 1.0);
    }
}

#[test]
fn test_audio_buffer_resize_downmix() {
    let mut pool = AudioBufferPool::new();
    let mut buf = pool.get_audio_buffer(128, 2);
    let raw_mut = buf.as_raw_mut();
    for i in 0..128 {
        raw_mut[i * 2] = 1.0;
        raw_mut[i * 2 + 1] = 0.0;
    }

    buf.resize(128, 1, 0.0);
    assert_eq!(buf.frames(), 128);
    assert_eq!(buf.channels(), 1);

    let raw = buf.as_raw();
    for &sample in raw.iter().take(128) {
        assert_eq!(sample, 0.5);
    }
}

#[test]
fn test_data_value_recycle() {
    use tonband::graph::DataValue;

    let mut pool = AudioBufferPool::new();

    // Test recycling Audio
    let audio_buf = pool.get_audio_buffer(128, 2);
    let data_val = DataValue::Audio(audio_buf);
    data_val.recycle(&mut pool);

    // Test recycling Automation
    let auto_buf = pool.get_automation_buffer(128);
    let data_val = DataValue::Automation(auto_buf);
    data_val.recycle(&mut pool);

    // Test recycling Midi
    let midi_buf = pool.get_midi_buffer();
    let data_val = DataValue::Midi(midi_buf);
    data_val.recycle(&mut pool);
}
