#![cfg(all(feature = "all_modules", feature = "std", not(target_arch = "wasm32")))]

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    fs::File,
    io::Write,
    path::Path,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use tonband::{
    AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext,
    dsp::mixing::{FadeCurve, apply_fade_curve},
    graph::{AudioBuffer, Transport, context::EMPTY_PARAM_SLICES},
    io::{
        BitDepth, DitherType, FlacWriter, WavWriter,
        stream_reader::{
            DEFAULT_DISK_IO_THREADS, DEFAULT_STREAM_RING_FRAMES, Float32SliceStreamer,
            SharedDiskStreamPool, WavSampleEncoding, open_audio_stream_with_pool,
            open_wav_stream_with_pool, parse_wav_pcm_layout,
        },
    },
    modules::{audio_clip::AudioClipNode, frozen_track::FrozenTrackNode},
    spooling::{QueuedStreamFrame, SeekableStreamConsumer, SpoolerNode, StreamMetadata},
};

const SR_48K: u32 = 48_000;
const SR_96K: u32 = 96_000;
const STEREO_CH: usize = 2;
const BLOCK_FRAMES: usize = 256;
const WAIT_TIMEOUT: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(2);
const PCM16_TOL: f32 = 2.0 / 32_767.0;
const PCM24_TOL: f32 = 2.0 / 8_388_607.0;
const PCM8_TOL: f32 = 1.5 / 128.0;
const FLOAT32_TOL: f32 = 1.0e-6;
const WAV_EXTENSIBLE_GUID_TAIL: [u8; 14] = [
    0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
];

struct PerThreadTrackingAllocator;

thread_local! {
    static TRACK_THIS_THREAD: Cell<bool> = const { Cell::new(false) };
    static THREAD_ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: Delegates directly to `System` while counting allocations on the tracked
// thread using thread-local `Cell`s without re-entrant heap allocation.
unsafe impl GlobalAlloc for PerThreadTrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if matches!(TRACK_THIS_THREAD.try_with(Cell::get), Ok(true)) {
            let _recorded = match THREAD_ALLOC_COUNT.try_with(|c| c.set(c.get() + 1)) {
                Ok(()) => true,
                Err(_teardown) => false,
            };
        }
        // SAFETY: Valid delegation to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Valid delegation to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_TRACKER: PerThreadTrackingAllocator = PerThreadTrackingAllocator;

static POOL_EXPANSION_MUTEX: Mutex<()> = Mutex::new(());

struct AllocGuard;

impl AllocGuard {
    fn start() -> Self {
        THREAD_ALLOC_COUNT.with(|c| c.set(0));
        TRACK_THIS_THREAD.with(|c| c.set(true));
        Self
    }

    fn count() -> usize {
        THREAD_ALLOC_COUNT.with(Cell::get)
    }
}

impl Drop for AllocGuard {
    fn drop(&mut self) {
        TRACK_THIS_THREAD.with(|c| c.set(false));
    }
}

struct PoolExpansionGuard;

impl PoolExpansionGuard {
    fn disable() -> Self {
        tonband::buffer_pool::set_allow_pool_expansion(false);
        Self
    }
}

impl Drop for PoolExpansionGuard {
    fn drop(&mut self) {
        tonband::buffer_pool::set_allow_pool_expansion(true);
    }
}

#[must_use]
fn synthetic_stereo_signal(frames: usize, stream_id: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(frames * STEREO_CH);
    let freq_l = 170.0 + (stream_id as f32) * 37.0;
    let freq_r = 263.0 + (stream_id as f32) * 53.0;
    for f in 0..frames {
        let t = (f as f32) / (SR_48K as f32);
        let ramp = ((f as f32) / (frames.max(1) as f32)) * 0.35 - 0.175;
        let l = 0.55 * (core::f32::consts::TAU * freq_l * t).sin() + ramp;
        let r = 0.55 * (core::f32::consts::TAU * freq_r * t).cos() - ramp;
        out.push(l.clamp(-0.95, 0.95));
        out.push(r.clamp(-0.95, 0.95));
    }
    out
}

fn write_custom_wav(
    path: &Path,
    sample_rate: u32,
    channels: u16,
    encoding: WavSampleEncoding,
    use_extensible: bool,
    with_odd_chunks: bool,
    samples: &[f32],
) {
    let bps = encoding.bytes_per_sample();
    let bits_per_sample = encoding.bits_per_sample();
    let block_align = channels * (bps as u16);
    let byte_rate = sample_rate * u32::from(block_align);
    let base_tag: u16 = match encoding {
        WavSampleEncoding::Float32 => 3,
        WavSampleEncoding::PcmU8
        | WavSampleEncoding::PcmI16
        | WavSampleEncoding::PcmI24
        | WavSampleEncoding::PcmI32 => 1,
    };

    let mut payload = Vec::with_capacity(samples.len() * bps);
    for &s in samples {
        match encoding {
            WavSampleEncoding::PcmU8 => {
                let q = ((s.clamp(-1.0, 1.0) * 127.0).round() as i8 as u8) ^ 0x80;
                payload.push(q);
            }
            WavSampleEncoding::PcmI16 => {
                let q = (s.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
                payload.extend_from_slice(&q.to_le_bytes());
            }
            WavSampleEncoding::PcmI24 => {
                let q = (s.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
                let le = q.to_le_bytes();
                payload.extend_from_slice(&le[0..3]);
            }
            WavSampleEncoding::PcmI32 => {
                let q = (s.clamp(-1.0, 1.0) * 2_147_483_520.0).round() as i32;
                payload.extend_from_slice(&q.to_le_bytes());
            }
            WavSampleEncoding::Float32 => {
                payload.extend_from_slice(&s.to_le_bytes());
            }
        }
    }

    let mut fmt_body = Vec::new();
    let tag_field = if use_extensible { 0xFFFE_u16 } else { base_tag };
    fmt_body.extend_from_slice(&tag_field.to_le_bytes());
    fmt_body.extend_from_slice(&channels.to_le_bytes());
    fmt_body.extend_from_slice(&sample_rate.to_le_bytes());
    fmt_body.extend_from_slice(&byte_rate.to_le_bytes());
    fmt_body.extend_from_slice(&block_align.to_le_bytes());
    fmt_body.extend_from_slice(&bits_per_sample.to_le_bytes());
    if use_extensible {
        fmt_body.extend_from_slice(&22_u16.to_le_bytes());
        fmt_body.extend_from_slice(&bits_per_sample.to_le_bytes());
        fmt_body.extend_from_slice(&3_u32.to_le_bytes()); // stereo channel mask
        fmt_body.extend_from_slice(&base_tag.to_le_bytes());
        fmt_body.extend_from_slice(&WAV_EXTENSIBLE_GUID_TAIL);
    }

    let mut body = Vec::new();
    body.extend_from_slice(b"WAVE");

    if with_odd_chunks {
        // Odd-sized JUNK chunk (7 bytes + 1 pad byte)
        body.extend_from_slice(b"JUNK");
        body.extend_from_slice(&7_u32.to_le_bytes());
        body.extend_from_slice(b"1234567");
        body.push(0);

        // Odd-sized LIST chunk (11 bytes + 1 pad byte)
        body.extend_from_slice(b"LIST");
        body.extend_from_slice(&11_u32.to_le_bytes());
        body.extend_from_slice(b"INFOodddata");
        body.push(0);
    }

    body.extend_from_slice(b"fmt ");
    body.extend_from_slice(&(fmt_body.len() as u32).to_le_bytes());
    body.extend_from_slice(&fmt_body);

    if encoding == WavSampleEncoding::Float32 || with_odd_chunks {
        let total_frames = (samples.len() / usize::from(channels)) as u32;
        body.extend_from_slice(b"fact");
        body.extend_from_slice(&4_u32.to_le_bytes());
        body.extend_from_slice(&total_frames.to_le_bytes());
    }

    body.extend_from_slice(b"data");
    body.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    body.extend_from_slice(&payload);

    let mut file = File::create(path).expect("create custom WAV");
    file.write_all(b"RIFF").expect("write RIFF");
    file.write_all(&(body.len() as u32).to_le_bytes())
        .expect("write RIFF size");
    file.write_all(&body).expect("write WAV body");
    file.flush().expect("flush WAV");
}

fn wait_until_buffered(consumer: &mut SeekableStreamConsumer, min_frames: usize) {
    let deadline = Instant::now() + WAIT_TIMEOUT;
    while Instant::now() < deadline {
        let ready = consumer.ready_frames();
        if consumer.is_seek_caught_up() && (ready >= min_frames || consumer.is_eof()) {
            return;
        }
        thread::sleep(POLL_INTERVAL);
    }
    panic!(
        "timed out waiting for stream (caught_up={}, ready={}, min={min_frames}, eof={})",
        consumer.is_seek_caught_up(),
        consumer.ready_frames(),
        consumer.is_eof()
    );
}

#[test]
fn test_wav_parser_and_pread_stream_all_pcm_formats_extensible_and_odd_chunks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pool = SharedDiskStreamPool::new(DEFAULT_DISK_IO_THREADS).expect("create pool");

    let frames = 2_048;
    let source = synthetic_stereo_signal(frames, 1);

    let cases: [(&str, WavSampleEncoding, bool, bool, f32); 7] = [
        ("pcm8.wav", WavSampleEncoding::PcmU8, false, true, PCM8_TOL),
        (
            "pcm16.wav",
            WavSampleEncoding::PcmI16,
            false,
            true,
            PCM16_TOL,
        ),
        (
            "pcm24.wav",
            WavSampleEncoding::PcmI24,
            false,
            true,
            PCM24_TOL,
        ),
        ("pcm32.wav", WavSampleEncoding::PcmI32, false, true, 1.0e-5),
        (
            "float32.wav",
            WavSampleEncoding::Float32,
            false,
            true,
            FLOAT32_TOL,
        ),
        (
            "ext_pcm24.wav",
            WavSampleEncoding::PcmI24,
            true,
            true,
            PCM24_TOL,
        ),
        (
            "ext_f32.wav",
            WavSampleEncoding::Float32,
            true,
            true,
            FLOAT32_TOL,
        ),
    ];

    for (name, encoding, extensible, odd_chunks, tol) in cases {
        let path = dir.path().join(name);
        write_custom_wav(
            &path,
            SR_48K,
            STEREO_CH as u16,
            encoding,
            extensible,
            odd_chunks,
            &source,
        );

        let layout = parse_wav_pcm_layout(&path).expect("parse WAV layout");
        assert_eq!(layout.encoding, encoding, "encoding mismatch for {name}");
        assert_eq!(layout.channels, STEREO_CH as u16);
        assert_eq!(layout.sample_rate, SR_48K);
        assert_eq!(layout.total_frames(), frames as u64);

        let mut consumer = open_wav_stream_with_pool(&path, 4_096, &pool).expect("open wav");
        wait_until_buffered(&mut consumer, BLOCK_FRAMES);

        // 1. Sequential read at frame 0
        let mut out = vec![0.0_f32; BLOCK_FRAMES * STEREO_CH];
        let outcome0 = consumer.read_frames(0, &mut out, STEREO_CH);
        assert_eq!(outcome0.frames_read, BLOCK_FRAMES, "{name}: frame 0 read");
        assert!(!outcome0.underran);
        for (i, (&actual, &expected)) in out.iter().zip(source.iter()).enumerate() {
            assert!(
                (actual - expected).abs() <= tol,
                "{name} start sample {i}: actual={actual}, expected={expected}, tol={tol}"
            );
        }

        // 2. O(1) seek directly to frame 1280
        let seek_frame = 1_280u64;
        let seek_gen = consumer.seek(seek_frame);
        assert_eq!(seek_gen, 1);
        wait_until_buffered(&mut consumer, BLOCK_FRAMES);

        let outcome_seek = consumer.read_frames(seek_frame, &mut out, STEREO_CH);
        assert_eq!(
            outcome_seek.frames_read, BLOCK_FRAMES,
            "{name}: post-seek read"
        );
        assert!(!outcome_seek.underran);
        let expected_slice = &source[(seek_frame as usize) * STEREO_CH..];
        for (i, (&actual, &expected)) in out.iter().zip(expected_slice.iter()).enumerate() {
            assert!(
                (actual - expected).abs() <= tol,
                "{name} seek sample {i}: actual={actual}, expected={expected}, tol={tol}"
            );
        }
    }
}

#[test]
fn test_rapid_generation_tagged_seeks_and_loop_wraps_zero_stale_leak() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("rapid_seek.wav");
    let total_frames = 32_768usize;
    let source = synthetic_stereo_signal(total_frames, 3);
    write_custom_wav(
        &path,
        SR_48K,
        STEREO_CH as u16,
        WavSampleEncoding::Float32,
        false,
        false,
        &source,
    );

    let pool = SharedDiskStreamPool::new(DEFAULT_DISK_IO_THREADS).expect("create pool");
    let mut consumer = open_wav_stream_with_pool(&path, 8_192, &pool).expect("open stream");
    wait_until_buffered(&mut consumer, 2_048);

    // Rapid forward, backward, and loop-wrap seek sequence
    let seek_targets: [u64; 10] = [
        0, 24_576, 4_096, 28_672, 1_024, 16_384, 512, 20_480, 0, 12_288,
    ];
    let mut out = vec![0.0_f32; BLOCK_FRAMES * STEREO_CH];

    for (idx, &target) in seek_targets.iter().enumerate() {
        let new_gen = consumer.seek(target);
        assert_eq!(new_gen, (idx + 1) as u32);
        wait_until_buffered(&mut consumer, BLOCK_FRAMES * 2);

        // Read two consecutive blocks after each seek to verify alignment & zero stale leak
        for blk in 0..2u64 {
            let from = target + blk * (BLOCK_FRAMES as u64);
            let outcome = consumer.read_frames(from, &mut out, STEREO_CH);
            assert_eq!(outcome.frames_read, BLOCK_FRAMES);
            assert!(!outcome.underran);
            assert!(!outcome.seek_requested);
            let expected = &source[(from as usize) * STEREO_CH..];
            for (i, (&actual, &exp)) in out.iter().zip(expected.iter()).enumerate() {
                assert!(
                    (actual - exp).abs() <= FLOAT32_TOL,
                    "seek #{idx} target={target} blk={blk} sample {i}: actual={actual}, expected={exp}"
                );
            }
        }
    }

    // Now test implicit loop-wrap seek inside `read_frames` without calling `seek()` explicitly
    let loop_start = 4_096u64;
    let outcome_jump = consumer.read_frames(loop_start, &mut out, STEREO_CH);
    assert!(outcome_jump.seek_requested);
    // Underrun deadline jumps to loop_start + BLOCK_FRAMES so the next block lands on time!
    let next_deadline = loop_start + BLOCK_FRAMES as u64;
    assert_eq!(consumer.control().seek_target(), next_deadline);
    wait_until_buffered(&mut consumer, BLOCK_FRAMES);

    let outcome_aligned = consumer.read_frames(next_deadline, &mut out, STEREO_CH);
    assert_eq!(outcome_aligned.frames_read, BLOCK_FRAMES);
    assert!(!outcome_aligned.underran);
    assert!(!outcome_aligned.seek_requested);
    let expected = &source[(next_deadline as usize) * STEREO_CH..];
    for (i, (&actual, &exp)) in out.iter().zip(expected.iter()).enumerate() {
        assert!(
            (actual - exp).abs() <= FLOAT32_TOL,
            "implicit wrap sample {i}: actual={actual}, expected={exp}"
        );
    }
}

#[test]
fn test_underrun_deadline_jump_prevents_timeline_drift_and_rejects_late_frames() {
    let (mut producer, control, mut consumer) = SeekableStreamConsumer::pair(
        512,
        StreamMetadata {
            total_frames: Some(4_096),
            sample_rate: SR_48K,
            channels: STEREO_CH as u16,
        },
        None,
    );

    // Prime only block 0 (frames 0..128) at generation 0
    for f in 0..128u64 {
        producer
            .push(QueuedStreamFrame::stereo(f, 0, f as f32, -(f as f32)))
            .expect("push block 0");
    }

    let mut out = vec![0.0_f32; 128 * STEREO_CH];
    let ok0 = consumer.read_frames(0, &mut out, STEREO_CH);
    assert_eq!(ok0.frames_read, 128);
    assert!(!ok0.underran);
    assert_eq!(consumer.underrun_count(), 0);

    // Block 1 (frames 128..256): ring is starved! Must underrun, silence-fill,
    // and publish deadline jump to frame 256 with bumped generation = 1.
    let underrun_res = consumer.read_frames(128, &mut out, STEREO_CH);
    assert!(underrun_res.underran);
    assert_eq!(underrun_res.frames_read, 0);
    assert_eq!(consumer.underrun_count(), 1);
    assert!(out.iter().all(|&s| s == 0.0));
    assert_eq!(control.load_seek_state(), (1, 256));

    // Late producer pushes stale gen-0 frames for missed window 128..256,
    // followed by fresh gen-1 frames for deadline window 256..384.
    for f in 128..256u64 {
        producer
            .push(QueuedStreamFrame::stereo(f, 0, 999.0, -999.0))
            .expect("push late stale frames");
    }
    for f in 256..384u64 {
        producer
            .push(QueuedStreamFrame::stereo(f, 1, f as f32, -(f as f32)))
            .expect("push fresh deadline frames");
    }

    // Block 2 (frames 256..384): must discard all stale gen-0 frames and deliver 256..384 exact!
    let recovered = consumer.read_frames(256, &mut out, STEREO_CH);
    assert_eq!(recovered.frames_read, 128);
    assert!(!recovered.underran);
    assert!(!recovered.seek_requested);
    for f in 0..128usize {
        let expected = (256 + f) as f32;
        assert_eq!(out[f * 2], expected);
        assert_eq!(out[f * 2 + 1], -expected);
    }
}

#[test]
fn test_shared_two_thread_pool_multiplexes_eight_concurrent_wav_streams_and_reaps_cleanly() {
    const STREAM_COUNT: usize = 8;
    const STREAM_FRAMES: usize = 16_384;

    let dir = tempfile::tempdir().expect("tempdir");
    let pool = SharedDiskStreamPool::new(DEFAULT_DISK_IO_THREADS).expect("create 2-thread pool");
    assert_eq!(pool.worker_count(), DEFAULT_DISK_IO_THREADS);

    let mut signals = Vec::with_capacity(STREAM_COUNT);
    let mut consumers = Vec::with_capacity(STREAM_COUNT);

    for id in 0..STREAM_COUNT {
        let path = dir.path().join(format!("stream_{id}.wav"));
        let sig = synthetic_stereo_signal(STREAM_FRAMES, id + 1);
        write_custom_wav(
            &path,
            SR_48K,
            STEREO_CH as u16,
            WavSampleEncoding::Float32,
            false,
            false,
            &sig,
        );
        let consumer = open_wav_stream_with_pool(&path, 4_096, &pool).expect("open stream");
        signals.push(sig);
        consumers.push(consumer);
    }

    assert_eq!(pool.active_stream_count(), STREAM_COUNT);

    // Interleave sequential reads and distinct seeks across all 8 streams simultaneously
    let mut out = vec![0.0_f32; BLOCK_FRAMES * STEREO_CH];
    for (id, consumer) in consumers.iter_mut().enumerate() {
        wait_until_buffered(consumer, BLOCK_FRAMES);
        let outcome = consumer.read_frames(0, &mut out, STEREO_CH);
        assert_eq!(outcome.frames_read, BLOCK_FRAMES);
        for (i, (&actual, &exp)) in out.iter().zip(signals[id].iter()).enumerate() {
            assert!(
                (actual - exp).abs() <= FLOAT32_TOL,
                "stream {id} start sample {i}: actual={actual}, expected={exp}"
            );
        }

        let target = ((id + 1) * 1_024) as u64;
        let new_gen = consumer.seek(target);
        assert_eq!(new_gen, 1);
    }

    for (id, consumer) in consumers.iter_mut().enumerate() {
        let target = ((id + 1) * 1_024) as u64;
        wait_until_buffered(consumer, BLOCK_FRAMES);
        let outcome = consumer.read_frames(target, &mut out, STEREO_CH);
        assert_eq!(outcome.frames_read, BLOCK_FRAMES);
        let expected = &signals[id][(target as usize) * STEREO_CH..];
        for (i, (&actual, &exp)) in out.iter().zip(expected.iter()).enumerate() {
            assert!(
                (actual - exp).abs() <= FLOAT32_TOL,
                "stream {id} seek target={target} sample {i}: actual={actual}, expected={exp}"
            );
        }
    }

    // Drop half the consumers and verify automatic worker reaping
    consumers.truncate(STREAM_COUNT / 2);
    let reap_deadline = Instant::now() + WAIT_TIMEOUT;
    while Instant::now() < reap_deadline && pool.active_stream_count() > STREAM_COUNT / 2 {
        thread::sleep(POLL_INTERVAL);
    }
    assert_eq!(pool.active_stream_count(), STREAM_COUNT / 2);

    // Drop remaining consumers and verify pool reaches 0 active streams before clean Drop join
    consumers.clear();
    let zero_deadline = Instant::now() + WAIT_TIMEOUT;
    while Instant::now() < zero_deadline && pool.active_stream_count() > 0 {
        thread::sleep(POLL_INTERVAL);
    }
    assert_eq!(pool.active_stream_count(), 0);
    drop(pool);
}

#[test]
fn test_symphonia_compressed_flac_accurate_seek_to_75_percent_and_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("compressed_seek.flac");

    // Exact multiple of flacenc's 4096-frame block size (`16 * 4096 = 65_536` frames).
    let total_frames = 65_536usize;
    let source = synthetic_stereo_signal(total_frames, 5);
    {
        let file = File::create(&path).expect("create flac");
        let mut writer =
            FlacWriter::new(file, SR_48K, STEREO_CH as u16, DitherType::None).expect("flac writer");
        writer.write_samples(&source).expect("write flac samples");
        writer.finalize().expect("finalize flac");
    }

    // Confirm codec-free WAV parser rejects FLAC so open_audio_stream uses Symphonia
    assert!(
        parse_wav_pcm_layout(&path).is_err(),
        "FLAC must route to Symphonia compressed backend"
    );

    let pool = SharedDiskStreamPool::new(DEFAULT_DISK_IO_THREADS).expect("create pool");
    let mut consumer =
        open_audio_stream_with_pool(&path, DEFAULT_STREAM_RING_FRAMES, &pool).expect("open flac");
    assert_eq!(consumer.sample_rate(), SR_48K);
    assert_eq!(consumer.channels(), STEREO_CH as u16);

    // Seek directly to ~75% into the compressed FLAC file at a non-block-aligned frame
    // (`49_152 + 348 = 49_500`) to exercise both `FormatReader::seek` and intra-packet skip!
    let target_75 = ((total_frames * 3 / 4) + 348) as u64;
    let gen1 = consumer.seek(target_75);
    assert_eq!(gen1, 1);
    wait_until_buffered(&mut consumer, BLOCK_FRAMES * 4);

    let mut out = vec![0.0_f32; BLOCK_FRAMES * STEREO_CH];
    for blk in 0..4u64 {
        let from = target_75 + blk * (BLOCK_FRAMES as u64);
        let outcome = consumer.read_frames(from, &mut out, STEREO_CH);
        assert_eq!(outcome.frames_read, BLOCK_FRAMES);
        assert!(!outcome.underran);
        let expected = &source[(from as usize) * STEREO_CH..];
        for (i, (&actual, &exp)) in out.iter().zip(expected.iter()).enumerate() {
            assert!(
                (actual - exp).abs() <= PCM16_TOL,
                "FLAC 75% seek blk={blk} sample {i}: actual={actual}, expected={exp}"
            );
        }
    }

    // Seek backward to 25% + 123 frames (mid-block) and verify exact sample match
    let target_25 = ((total_frames / 4) + 123) as u64;
    let gen2 = consumer.seek(target_25);
    assert_eq!(gen2, 2);
    wait_until_buffered(&mut consumer, BLOCK_FRAMES * 2);

    let outcome_back = consumer.read_frames(target_25, &mut out, STEREO_CH);
    assert_eq!(outcome_back.frames_read, BLOCK_FRAMES);
    let expected_25 = &source[(target_25 as usize) * STEREO_CH..];
    for (i, (&actual, &exp)) in out.iter().zip(expected_25.iter()).enumerate() {
        assert!(
            (actual - exp).abs() <= PCM16_TOL,
            "FLAC 25% backward seek sample {i}: actual={actual}, expected={exp}"
        );
    }
}

#[test]
fn test_frozen_track_f32_precision_native_rates_gain_and_transport_seek() {
    let mut node = FrozenTrackNode::new();
    node.activate(f64::from(SR_96K), BLOCK_FRAMES);
    assert_eq!(node.sample_rate(), SR_96K as f32);

    // Include sub-16-bit precision (1.5e-5) + >0 dBFS headroom (1.42) + distinct frame markers
    let total_frames = 1_024usize;
    let mut samples = Vec::with_capacity(total_frames * STEREO_CH);
    for f in 0..total_frames {
        let l = if f == 0 {
            1.5e-5_f32
        } else if f == 1 {
            1.42_f32
        } else {
            ((f as f32) / (total_frames as f32)) * 0.8
        };
        let r = -l;
        samples.push(l);
        samples.push(r);
    }
    let audio_buf = AudioBuffer::from_pooled(
        tonband::buffer_pool::PooledBuffer::new(samples.clone()),
        STEREO_CH,
    );
    node.load_frozen_audio_with_rate(&audio_buf, SR_96K as f32);
    assert_eq!(node.sample_rate(), SR_96K as f32);
    assert_eq!(node.total_frames, total_frames);

    let mut pool = AudioBufferPool::new();
    let mut transport = Transport::default();
    transport.playing = true;
    transport.position_samples = 0;

    // 1. Unity gain (1.0): verify bit-exact f32 precision including sub-16-bit and >1.0 headroom
    let mut ctx = ProcessContext::new(SR_96K as f32, STEREO_CH, 0);
    ctx.transport = &transport;
    let out1 = node.process_buffer(DataBatch::new(vec![]), 64, &mut pool, &ctx);
    let buf1 = out1.get(0).and_then(DataValue::as_audio).expect("audio");
    assert_eq!(buf1.as_raw()[0].to_bits(), 1.5e-5_f32.to_bits());
    assert_eq!(buf1.as_raw()[1].to_bits(), (-1.5e-5_f32).to_bits());
    assert_eq!(buf1.as_raw()[2].to_bits(), 1.42_f32.to_bits());
    assert_eq!(buf1.as_raw()[3].to_bits(), (-1.42_f32).to_bits());

    // 2. Half gain (0.5 -> -6.02 dB) + transport jump to frame 512
    node.gain = 0.5;
    transport.position_samples = 512;
    let mut ctx_seek = ProcessContext::new(SR_96K as f32, STEREO_CH, 0);
    ctx_seek.transport = &transport;
    let out_half = node.process_buffer(DataBatch::new(vec![]), 64, &mut pool, &ctx_seek);
    let buf_half = out_half
        .get(0)
        .and_then(DataValue::as_audio)
        .expect("audio");
    for f in 0..64usize {
        let exp_l = samples[(512 + f) * STEREO_CH] * 0.5;
        let exp_r = samples[(512 + f) * STEREO_CH + 1] * 0.5;
        assert!((buf_half.as_raw()[f * 2] - exp_l).abs() <= FLOAT32_TOL);
        assert!((buf_half.as_raw()[f * 2 + 1] - exp_r).abs() <= FLOAT32_TOL);
    }

    // 3. Zero gain (0.0 -> silence)
    node.gain = 0.0;
    transport.position_samples = 256;
    let mut ctx_zero = ProcessContext::new(SR_96K as f32, STEREO_CH, 0);
    ctx_zero.transport = &transport;
    let out_zero = node.process_buffer(DataBatch::new(vec![]), 64, &mut pool, &ctx_zero);
    let buf_zero = out_zero
        .get(0)
        .and_then(DataValue::as_audio)
        .expect("audio");
    assert!(buf_zero.as_raw().iter().all(|&s| s == 0.0));

    // 4. Per-sample gain automation slice via ProcessContext::param_slices
    node.gain = 1.0;
    transport.position_samples = 600;
    let gain_auto = [0.25_f32; 64];
    let mut param_slices = EMPTY_PARAM_SLICES;
    param_slices[FrozenTrackNode::PARAM_IDX_GAIN as usize] = Some(&gain_auto);
    let mut ctx_auto = ProcessContext::new(SR_96K as f32, STEREO_CH, 0);
    ctx_auto.transport = &transport;
    ctx_auto.param_slices = &param_slices;
    let out_auto = node.process_buffer(DataBatch::new(vec![]), 64, &mut pool, &ctx_auto);
    let buf_auto = out_auto
        .get(0)
        .and_then(DataValue::as_audio)
        .expect("audio");
    let exp_auto = samples[600 * STEREO_CH] * 0.25;
    assert!((buf_auto.as_raw()[0] - exp_auto).abs() <= FLOAT32_TOL);
}

#[test]
fn test_frozen_track_disk_wav_streaming_zero_rt_allocations() {
    let _pool_lock = POOL_EXPANSION_MUTEX
        .lock()
        .expect("lock pool expansion guard");
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("frozen_stem_96k.wav");
    let total_frames = 16_384usize;
    let source = synthetic_stereo_signal(total_frames, 7);

    // Write via real WavWriter at 96 kHz Float32
    {
        let file = File::create(&path).expect("create wav");
        let mut writer = WavWriter::new(
            file,
            SR_96K,
            STEREO_CH as u16,
            DitherType::None,
            BitDepth::Float32,
        )
        .expect("wav writer");
        writer.write_samples(&source).expect("write wav samples");
        writer.finalize().expect("finalize wav");
    }

    let disk_pool = SharedDiskStreamPool::new(DEFAULT_DISK_IO_THREADS).expect("disk pool");
    let mut node = FrozenTrackNode::new();
    node.load_frozen_wav_stream_with_pool(&path, 8_192, &disk_pool)
        .expect("load frozen wav stream");
    assert!(node.is_streaming());
    assert_eq!(node.sample_rate(), SR_96K as f32);
    assert_eq!(node.total_frames, total_frames);

    if let Some(stream) = node.stream_consumer_mut() {
        wait_until_buffered(stream, BLOCK_FRAMES * 4);
    } else {
        panic!("expected stream consumer");
    }

    let mut audio_pool = AudioBufferPool::new();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    // Pre-warm audio pool slots, batches, and ProcessContext static LazyLock off-RT
    let prewarm_buf = audio_pool.get_audio_buffer(BLOCK_FRAMES, STEREO_CH);
    audio_pool.return_audio_buffer(prewarm_buf);
    let prewarm_batch_a = audio_pool.get_data_batch(4);
    let prewarm_batch_b = audio_pool.get_data_batch(4);
    prewarm_batch_a.return_to_pool(&mut audio_pool);
    prewarm_batch_b.return_to_pool(&mut audio_pool);

    node.gain = 0.5;
    let mut transport = Transport::default();
    transport.playing = true;
    transport.position_samples = 0;
    let _warm_ctx = ProcessContext::new(SR_96K as f32, STEREO_CH, 0);

    let _no_expand = PoolExpansionGuard::disable();

    // Run sequential blocks AND a mid-stream transport seek under strict 0-allocation tracking
    let mut verified_samples = 0usize;
    {
        let _alloc_guard = AllocGuard::start();

        for blk in 0..4usize {
            transport.position_samples = (blk * BLOCK_FRAMES) as i64;
            let mut ctx = ProcessContext::new(SR_96K as f32, STEREO_CH, 0);
            ctx.transport = &transport;
            let in_batch = audio_pool.get_data_batch(0);
            let out_batch = node.process_buffer(in_batch, BLOCK_FRAMES, &mut audio_pool, &ctx);
            if let Some(DataValue::Audio(buf)) = out_batch.get(0) {
                let expected = &source[(blk * BLOCK_FRAMES) * STEREO_CH..];
                for (i, (&actual, &exp)) in buf.as_raw().iter().zip(expected.iter()).enumerate() {
                    assert!(
                        (actual - exp * 0.5).abs() <= FLOAT32_TOL,
                        "frozen stream blk={blk} sample {i}: actual={actual}, expected={}",
                        exp * 0.5
                    );
                }
                verified_samples += buf.as_raw().len();
            } else {
                panic!("expected audio output");
            }
            out_batch.return_to_pool(&mut audio_pool);
        }

        // Trigger a mid-stream transport seek on the RT thread (must also allocate 0 bytes!)
        transport.position_samples = 8_192;
        let mut ctx_seek = ProcessContext::new(SR_96K as f32, STEREO_CH, 0);
        ctx_seek.transport = &transport;
        let in_batch = audio_pool.get_data_batch(0);
        let out_batch = node.process_buffer(in_batch, BLOCK_FRAMES, &mut audio_pool, &ctx_seek);
        assert_eq!(out_batch.len(), 1);
        out_batch.return_to_pool(&mut audio_pool);

        assert_eq!(
            AllocGuard::count(),
            0,
            "FrozenTrackNode disk streaming + seek must perform 0 RT heap allocations"
        );
    }
    assert_eq!(verified_samples, 4 * BLOCK_FRAMES * STEREO_CH);

    // Wait for background pool to serve the post-seek deadline (8192 + BLOCK_FRAMES)
    let next_pos = 8_192 + BLOCK_FRAMES;
    if let Some(stream) = node.stream_consumer_mut() {
        wait_until_buffered(stream, BLOCK_FRAMES);
    }
    transport.position_samples = next_pos as i64;
    let mut ctx_after = ProcessContext::new(SR_96K as f32, STEREO_CH, 0);
    ctx_after.transport = &transport;
    let in_batch = audio_pool.get_data_batch(0);
    let out_after = node.process_buffer(in_batch, BLOCK_FRAMES, &mut audio_pool, &ctx_after);
    if let Some(DataValue::Audio(buf)) = out_after.get(0) {
        let expected = &source[next_pos * STEREO_CH..];
        for (i, (&actual, &exp)) in buf.as_raw().iter().zip(expected.iter()).enumerate() {
            assert!(
                (actual - exp * 0.5).abs() <= FLOAT32_TOL,
                "post-seek frozen stream sample {i}: actual={actual}, expected={}",
                exp * 0.5
            );
        }
    } else {
        panic!("expected audio output after seek");
    }
    out_after.return_to_pool(&mut audio_pool);
}

#[test]
fn test_audio_clip_disk_streaming_with_fades_gain_transport_seek_and_zero_rt_allocs() {
    let _pool_lock = POOL_EXPANSION_MUTEX
        .lock()
        .expect("lock pool expansion guard");
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("clip_stream_48k.wav");

    // 4 beats at 120 BPM, 48 kHz = 2 seconds = 96_000 frames.
    // First half (beats 0..2): constant +0.8 L / -0.8 R.
    // Second half (beats 2..4): constant -0.6 L / +0.6 R.
    let frames_per_beat = 24_000usize;
    let total_frames = frames_per_beat * 4;
    let mut source = Vec::with_capacity(total_frames * STEREO_CH);
    for f in 0..total_frames {
        if f < frames_per_beat * 2 {
            source.push(0.8_f32);
            source.push(-0.8_f32);
        } else {
            source.push(-0.6_f32);
            source.push(0.6_f32);
        }
    }
    write_custom_wav(
        &path,
        SR_48K,
        STEREO_CH as u16,
        WavSampleEncoding::Float32,
        false,
        false,
        &source,
    );

    let disk_pool = SharedDiskStreamPool::new(DEFAULT_DISK_IO_THREADS).expect("disk pool");
    let mut consumer = open_wav_stream_with_pool(&path, 8_192, &disk_pool).expect("open clip wav");
    wait_until_buffered(&mut consumer, BLOCK_FRAMES * 4);

    let mut clip = AudioClipNode {
        source_bpm: 120.0,
        target_bpm: 120.0,
        start_beat: 0.0,
        length_beats: 4.0,
        loop_enabled: false,
        fade_in_beats: 0.5,
        fade_out_beats: 0.5,
        fade_curve: FadeCurve::Linear,
        gain: 0.5,
        ..AudioClipNode::default()
    };
    clip.set_stream_source(consumer);
    clip.activate_impl(f64::from(SR_48K), BLOCK_FRAMES);
    assert!(clip.sample_data.is_none());
    assert!(clip.stream_source().is_some());

    let mut audio_pool = AudioBufferPool::new();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let warm_buf = audio_pool.get_audio_buffer(BLOCK_FRAMES, STEREO_CH);
    audio_pool.return_audio_buffer(warm_buf);
    let warm_batch_a = audio_pool.get_data_batch(4);
    let warm_batch_b = audio_pool.get_data_batch(4);
    warm_batch_a.return_to_pool(&mut audio_pool);
    warm_batch_b.return_to_pool(&mut audio_pool);

    let mut transport = Transport::default();
    transport.playing = true;
    transport.bpm = 120.0;
    transport.position = 0.0;
    let _warm_ctx = ProcessContext::new(SR_48K as f32, STEREO_CH, 0);

    let _no_expand = PoolExpansionGuard::disable();

    // 1. Process initial block inside fade-in region (beat 0.0..) under 0-alloc tracking
    let beats_per_sample = 120.0_f64 / (60.0 * f64::from(SR_48K));
    {
        let _alloc_guard = AllocGuard::start();
        let mut ctx = ProcessContext::new(SR_48K as f32, STEREO_CH, 0);
        ctx.transport = &transport;
        let in_batch = audio_pool.get_data_batch(0);
        let out_batch = clip.process_buffer(in_batch, BLOCK_FRAMES, &mut audio_pool, &ctx);
        if let Some(DataValue::Audio(buf)) = out_batch.get(0) {
            let raw = buf.as_raw();
            // Frame 0 is at fade_in t = 0 -> ~0.0; last frame ramps up monotonically
            assert!(raw[0].abs() <= 1.0e-5, "fade-in frame 0 should start at 0");
            let last_f = BLOCK_FRAMES - 1;
            let expected_t = ((last_f as f64) * beats_per_sample / 0.5) as f32;
            let expected_l = 0.8 * 0.5 * apply_fade_curve(FadeCurve::Linear, expected_t);
            let expected_r = -expected_l;
            assert!(
                (raw[last_f * 2] - expected_l).abs() <= 1.0e-4,
                "fade-in L mismatch: actual={}, expected={expected_l}",
                raw[last_f * 2]
            );
            assert!(
                (raw[last_f * 2 + 1] - expected_r).abs() <= 1.0e-4,
                "fade-in R mismatch: actual={}, expected={expected_r}",
                raw[last_f * 2 + 1]
            );
        } else {
            panic!("expected audio output");
        }
        out_batch.return_to_pool(&mut audio_pool);
        assert_eq!(
            AllocGuard::count(),
            0,
            "AudioClipNode disk streaming must perform 0 RT heap allocations"
        );
    }

    // 2. Transport seek directly to beat 2.5 (sample 60_000, inside second half: -0.6 L / +0.6 R)
    let seek_beat = 2.5_f64;
    let seek_frame = (seek_beat * (frames_per_beat as f64)) as u64;
    if let Some(stream) = clip.stream_source_mut() {
        let seek_gen = stream.seek(seek_frame);
        assert!(seek_gen >= 1);
        wait_until_buffered(stream, BLOCK_FRAMES * 2);
    }

    transport.position = seek_beat;
    let mut ctx_seek = ProcessContext::new(SR_48K as f32, STEREO_CH, 0);
    ctx_seek.transport = &transport;
    let in_batch = audio_pool.get_data_batch(0);
    let out_seek = clip.process_buffer(in_batch, BLOCK_FRAMES, &mut audio_pool, &ctx_seek);
    if let Some(DataValue::Audio(buf)) = out_seek.get(0) {
        let raw = buf.as_raw();
        // Past the 1ms seek edge de-click ramp (48 frames at 48 kHz), amplitude = -0.6 * 0.5 = -0.3
        let check_f = 128usize;
        assert!(
            (raw[check_f * 2] - (-0.3_f32)).abs() <= 1.0e-4,
            "post-seek clip L mismatch: actual={}, expected=-0.3",
            raw[check_f * 2]
        );
        assert!(
            (raw[check_f * 2 + 1] - 0.3_f32).abs() <= 1.0e-4,
            "post-seek clip R mismatch: actual={}, expected=0.3",
            raw[check_f * 2 + 1]
        );
    } else {
        panic!("expected audio output after clip seek");
    }
    out_seek.return_to_pool(&mut audio_pool);
}

#[test]
fn test_float32_slice_streamer_and_spooler_node_seek_integration() {
    let total_frames = 4_096usize;
    let source = Arc::new(synthetic_stereo_signal(total_frames, 9));
    let pool = SharedDiskStreamPool::new(DEFAULT_DISK_IO_THREADS).expect("pool");
    let mut consumer = Float32SliceStreamer::open_with_pool(
        Arc::clone(&source),
        STEREO_CH as u16,
        SR_48K,
        2_048,
        &pool,
    )
    .expect("open slice streamer");
    wait_until_buffered(&mut consumer, BLOCK_FRAMES * 2);

    let mut spooler = SpoolerNode::from_seekable(consumer, STEREO_CH);
    let mut audio_pool = AudioBufferPool::new();
    let mut transport = Transport::default();
    transport.playing = true;
    transport.position_samples = 0;

    let mut ctx = ProcessContext::new(SR_48K as f32, STEREO_CH, 0);
    ctx.transport = &transport;
    let out1 = spooler.process_buffer(DataBatch::new(vec![]), BLOCK_FRAMES, &mut audio_pool, &ctx);
    let buf1 = out1.get(0).and_then(DataValue::as_audio).expect("audio");
    for (i, (&actual, &exp)) in buf1.as_raw().iter().zip(source.iter()).enumerate() {
        assert!((actual - exp).abs() <= FLOAT32_TOL, "spooler sample {i}");
    }

    // Jump transport to frame 2048 and verify SpoolerNode seeks & streams exact audio
    if let Some(stream) = spooler.seekable_consumer_mut() {
        let seek_gen = stream.seek(2_048);
        assert_eq!(seek_gen, 1);
        wait_until_buffered(stream, BLOCK_FRAMES);
    }
    transport.position_samples = 2_048;
    let mut ctx2 = ProcessContext::new(SR_48K as f32, STEREO_CH, 0);
    ctx2.transport = &transport;
    let out2 = spooler.process_buffer(DataBatch::new(vec![]), BLOCK_FRAMES, &mut audio_pool, &ctx2);
    let buf2 = out2.get(0).and_then(DataValue::as_audio).expect("audio");
    let expected = &source[2_048 * STEREO_CH..];
    for (i, (&actual, &exp)) in buf2.as_raw().iter().zip(expected.iter()).enumerate() {
        assert!(
            (actual - exp).abs() <= FLOAT32_TOL,
            "spooler post-seek sample {i}: actual={actual}, expected={exp}"
        );
    }
}

#[test]
fn test_audio_clip_disk_streaming_loop_wrap_triggers_generation_seek() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("clip_loop_wrap.wav");
    // 2 beats at 120 BPM, 48 kHz = 48_000 frames.
    // Loop [0.0..1.0) beat -> frames 0..24_000.
    // Frames 0..12_000 = +0.75, frames 12_000..24_000 = -0.5.
    let frames_per_beat = 24_000usize;
    let total_frames = frames_per_beat * 2;
    let mut source = Vec::with_capacity(total_frames * STEREO_CH);
    for f in 0..total_frames {
        let v = if f < 12_000 { 0.75_f32 } else { -0.5_f32 };
        source.push(v);
        source.push(v);
    }
    write_custom_wav(
        &path,
        SR_48K,
        STEREO_CH as u16,
        WavSampleEncoding::Float32,
        false,
        false,
        &source,
    );

    let disk_pool = SharedDiskStreamPool::new(DEFAULT_DISK_IO_THREADS).expect("disk pool");
    let mut consumer = open_wav_stream_with_pool(&path, 8_192, &disk_pool).expect("open loop wav");
    wait_until_buffered(&mut consumer, BLOCK_FRAMES * 2);

    let mut clip = AudioClipNode {
        source_bpm: 120.0,
        target_bpm: 120.0,
        start_beat: 0.0,
        length_beats: 4.0,
        loop_start_beats: 0.0,
        loop_end_beats: 1.0,
        loop_enabled: true,
        gain: 1.0,
        ..AudioClipNode::default()
    };
    clip.set_stream_source(consumer);
    clip.activate_impl(f64::from(SR_48K), BLOCK_FRAMES);

    let mut audio_pool = AudioBufferPool::new();
    let mut transport = Transport::default();
    transport.playing = true;
    transport.bpm = 120.0;

    // Position right at beat 1.0 - 64 samples (frame 23_936) so one 256-frame block crosses
    // the loop_end boundary (24_000) and wraps back to loop_start (frame 0)!
    let beats_per_sample = 120.0_f64 / (60.0 * f64::from(SR_48K));
    let pre_wrap_frame = 24_000u64 - 64;
    if let Some(stream) = clip.stream_source_mut() {
        let seek_gen = stream.seek(pre_wrap_frame);
        assert_eq!(seek_gen, 1);
        wait_until_buffered(stream, BLOCK_FRAMES);
    }

    transport.position = (pre_wrap_frame as f64) * beats_per_sample;
    let mut ctx = ProcessContext::new(SR_48K as f32, STEREO_CH, 0);
    ctx.transport = &transport;
    let out = clip.process_buffer(DataBatch::new(vec![]), BLOCK_FRAMES, &mut audio_pool, &ctx);
    assert_eq!(out.len(), 1);
    // The loop wrap inside the block must have bumped stream generation beyond 1!
    let post_wrap_gen = clip
        .stream_source()
        .expect("stream source")
        .current_generation();
    assert!(
        post_wrap_gen > 1,
        "loop wrap inside AudioClipNode must bump stream generation, got {post_wrap_gen}"
    );
}
