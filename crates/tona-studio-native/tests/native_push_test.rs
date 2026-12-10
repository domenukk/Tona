//! Integration tests verifying non-blocking async dispatch, in-order callback
//! delivery of 200 rapid intents, 60 Hz real-time telemetry delivery,
//! deferred asynchronous C-ABI buffer reclamation under stalled consumers (1,000+ queued pointers
//! with zero Use-After-Free), concurrent callback registration/unregistration, and zero memory leaks.

use std::{
    ffi::{CString, c_char},
    sync::{
        Arc, Condvar,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use parking_lot::Mutex;
use tona_studio_native::{
    tona_studio_native_create, tona_studio_native_destroy, tona_studio_native_free_buffer,
    tona_studio_native_free_string, tona_studio_native_in_flight_buffers,
    tona_studio_native_post_command, tona_studio_native_post_command_bytes,
    tona_studio_native_register_callback, tona_studio_native_total_allocated_buffers,
    tona_studio_native_total_freed_buffers,
};
use tona_studio_protocol::{
    command::{ClientEnvelope, StudioCommand},
    ids::{ClientSeq, Rev},
    intent::StudioIntent,
    server::ServerEnvelope,
};

const INTENT_COUNT: usize = 200;
const STALLED_QUEUE_INTENT_COUNT: usize = 1_000;

/// Serializes tests in this binary that share process-global callback state and buffer counters.
static TEST_SERIAL_LOCK: Mutex<()> = Mutex::new(());

/// Shared test collector receiving pushed envelopes across the C-ABI callback boundary.
struct TestCollector {
    envelopes: Mutex<Vec<ServerEnvelope>>,
    telemetry_count: AtomicUsize,
    state_delta_count: AtomicUsize,
    condvar: Condvar,
    condvar_mutex: std::sync::Mutex<()>,
}

impl TestCollector {
    const fn new() -> Self {
        Self {
            envelopes: Mutex::new(Vec::new()),
            telemetry_count: AtomicUsize::new(0),
            state_delta_count: AtomicUsize::new(0),
            condvar: Condvar::new(),
            condvar_mutex: std::sync::Mutex::new(()),
        }
    }

    fn push(&self, envelope: ServerEnvelope) {
        match &envelope {
            ServerEnvelope::RealtimeTelemetry { .. } => {
                self.telemetry_count.fetch_add(1, Ordering::SeqCst);
            }
            ServerEnvelope::StateDelta(_) => {
                self.state_delta_count.fetch_add(1, Ordering::SeqCst);
            }
            _ => {}
        }

        self.envelopes.lock().push(envelope);
        let _guard = self.condvar_mutex.lock().unwrap();
        self.condvar.notify_all();
    }

    fn wait_for_state_deltas(&self, expected_count: usize, timeout: Duration) -> bool {
        let start = Instant::now();
        let mut guard = self.condvar_mutex.lock().unwrap();
        while self.state_delta_count.load(Ordering::SeqCst) < expected_count {
            let elapsed = start.elapsed();
            let Some(remaining) = timeout.checked_sub(elapsed) else {
                return false;
            };
            let result = self.condvar.wait_timeout(guard, remaining).unwrap();
            guard = result.0;
        }
        drop(guard);
        true
    }

    fn wait_for_telemetry(&self, min_count: usize, timeout: Duration) -> bool {
        let start = Instant::now();
        let mut guard = self.condvar_mutex.lock().unwrap();
        while self.telemetry_count.load(Ordering::SeqCst) < min_count {
            let elapsed = start.elapsed();
            let Some(remaining) = timeout.checked_sub(elapsed) else {
                return false;
            };
            let result = self.condvar.wait_timeout(guard, remaining).unwrap();
            guard = result.0;
        }
        drop(guard);
        true
    }
}

static GLOBAL_COLLECTOR: Mutex<Option<Arc<TestCollector>>> = Mutex::new(None);

extern "C" fn test_c_abi_callback(data_ptr: *const u8, data_len: usize) {
    if data_ptr.is_null() {
        return;
    }
    if data_len > 0 {
        // SAFETY: data_ptr points to a valid UTF-8 JSON buffer allocated via CString::into_raw
        let slice = unsafe { std::slice::from_raw_parts(data_ptr, data_len) };
        let envelope = serde_json::from_slice::<ServerEnvelope>(slice)
            .expect("Pushed C-ABI payload must be valid ServerEnvelope JSON");
        let collector_opt = GLOBAL_COLLECTOR.lock().clone();
        if let Some(collector) = collector_opt {
            collector.push(envelope);
        }
    }
    // SAFETY: data_ptr was transferred via CString::into_raw in push_server_envelope
    unsafe {
        tona_studio_native_free_string(data_ptr.cast_mut().cast::<c_char>());
    }
}

/// Simulates Dart's `NativeCallable.listener` queueing raw `(data_ptr, data_len)` pairs
/// onto an isolate event loop while the UI thread is stalled, deferring all reads and frees.
struct StalledRawPointerQueue {
    raw_packets: Mutex<Vec<(usize, usize)>>,
    condvar: Condvar,
    condvar_mutex: std::sync::Mutex<()>,
}

impl StalledRawPointerQueue {
    const fn new() -> Self {
        Self {
            raw_packets: Mutex::new(Vec::new()),
            condvar: Condvar::new(),
            condvar_mutex: std::sync::Mutex::new(()),
        }
    }

    fn enqueue_without_reading(&self, ptr: *const u8, len: usize) {
        self.raw_packets.lock().push((ptr as usize, len));
        let _guard = self.condvar_mutex.lock().unwrap();
        self.condvar.notify_all();
    }

    fn wait_for_queued_packets(&self, min_count: usize, timeout: Duration) -> bool {
        let start = Instant::now();
        let mut guard = self.condvar_mutex.lock().unwrap();
        while self.raw_packets.lock().len() < min_count {
            let elapsed = start.elapsed();
            let Some(remaining) = timeout.checked_sub(elapsed) else {
                return false;
            };
            let result = self.condvar.wait_timeout(guard, remaining).unwrap();
            guard = result.0;
        }
        drop(guard);
        true
    }
}

static STALLED_QUEUE: Mutex<Option<Arc<StalledRawPointerQueue>>> = Mutex::new(None);

extern "C" fn stalled_queue_c_abi_callback(data_ptr: *const u8, data_len: usize) {
    if data_ptr.is_null() {
        return;
    }
    // Intentionally DO NOT read or free `data_ptr` here!
    // This mirrors `NativeCallable.listener` posting `(data_ptr, data_len)` to a stalled UI thread.
    let queue_opt = STALLED_QUEUE.lock().clone();
    if let Some(queue) = queue_opt {
        queue.enqueue_without_reading(data_ptr, data_len);
    } else {
        // SAFETY: fallback cleanup if no queue is attached
        unsafe {
            tona_studio_native_free_buffer(data_ptr.cast_mut(), data_len);
        }
    }
}

#[test]
fn test_dispatch_200_rapid_intents_non_blocking_in_order_with_60hz_telemetry() {
    let _serial = TEST_SERIAL_LOCK.lock();

    let alloc_before = tona_studio_native_total_allocated_buffers();
    let freed_before = tona_studio_native_total_freed_buffers();
    assert_eq!(
        tona_studio_native_in_flight_buffers(),
        0,
        "In-flight buffers must start at 0"
    );

    let collector = Arc::new(TestCollector::new());
    *GLOBAL_COLLECTOR.lock() = Some(Arc::clone(&collector));

    // 1. Create native instance and register push callback
    let instance = tona_studio_native_create();
    assert!(
        !instance.is_null(),
        "tona_studio_native_create returned null"
    );

    // SAFETY: instance is valid pointer from tona_studio_native_create
    unsafe {
        tona_studio_native_register_callback(instance, Some(test_c_abi_callback));
    }

    // 2. Verify 60 Hz telemetry delivery starts running
    let telemetry_arrived = collector.wait_for_telemetry(3, Duration::from_secs(2));
    assert!(
        telemetry_arrived,
        "Expected at least 3 60 Hz telemetry frames within 2 s"
    );

    // 3. Dispatch 200 rapid intents and measure synchronous FFI blocking
    let mut max_call_duration = Duration::ZERO;
    let total_dispatch_start = Instant::now();

    for i in 0..INTENT_COUNT {
        let client_seq = ClientSeq((i + 1) as u64);
        let intent = StudioIntent::SetTempoBpm {
            bpm: 100.0 + (i as f64) * 0.1,
        };
        let envelope = ClientEnvelope::new(client_seq, Rev(0), StudioCommand::ApplyIntent(intent));
        let json_str = serde_json::to_string(&envelope).expect("Serialize ClientEnvelope failed");
        let c_str = CString::new(json_str).expect("CString::new failed");

        let call_start = Instant::now();
        // SAFETY: instance and c_str are valid
        let ok = unsafe { tona_studio_native_post_command(instance, c_str.as_ptr()) };
        let call_duration = call_start.elapsed();

        assert!(
            ok,
            "tona_studio_native_post_command failed to enqueue intent {i}"
        );
        if call_duration > max_call_duration {
            max_call_duration = call_duration;
        }
    }
    let total_dispatch_duration = total_dispatch_start.elapsed();

    // Verify non-blocking FFI channel enqueue on sender (even under CI VM preemption):
    let avg_call_us = total_dispatch_duration.as_micros() / (INTENT_COUNT as u128);
    println!(
        "Dispatched {INTENT_COUNT} intents in {total_dispatch_duration:?} (avg: {avg_call_us} µs/call, max: {max_call_duration:?})"
    );
    assert!(
        avg_call_us < 5_000,
        "Synchronous FFI dispatch exceeded non-blocking budget: avg was {avg_call_us} µs"
    );

    // 4. Verify all 200 responses received via callback in order
    let received_all = collector.wait_for_state_deltas(INTENT_COUNT, Duration::from_secs(10));
    assert!(
        received_all,
        "Failed to receive all {INTENT_COUNT} responses within 10s. Received: {}",
        collector.state_delta_count.load(Ordering::SeqCst)
    );

    // Extract all StateDelta responses and verify monotonic sequence order
    let all_envelopes = collector.envelopes.lock().clone();
    let state_deltas: Vec<_> = all_envelopes
        .into_iter()
        .filter_map(|env| match env {
            ServerEnvelope::StateDelta(delta) => Some(delta),
            _ => None,
        })
        .collect();

    assert!(
        state_deltas.len() >= INTENT_COUNT,
        "Expected at least {INTENT_COUNT} state deltas, got {}",
        state_deltas.len()
    );

    for (idx, delta) in state_deltas.iter().take(INTENT_COUNT).enumerate() {
        let expected_seq = ClientSeq((idx + 1) as u64);
        assert_eq!(
            delta.last_applied_client_seq,
            Some(expected_seq),
            "State delta response out of order at index {idx}: expected {expected_seq:?}, got {:?}",
            delta.last_applied_client_seq
        );
    }

    // 5. Verify 60 Hz telemetry delivery continued throughout dispatch
    let telemetry_continued = collector.wait_for_telemetry(5, Duration::from_secs(2));
    assert!(
        telemetry_continued,
        "Expected at least 5 telemetry frames, got {}",
        collector.telemetry_count.load(Ordering::SeqCst)
    );

    // 6. Clean shutdown & zero-leak verification
    // SAFETY: instance is valid and not yet destroyed
    unsafe {
        tona_studio_native_destroy(instance);
    }
    *GLOBAL_COLLECTOR.lock() = None;

    let alloc_after = tona_studio_native_total_allocated_buffers();
    let freed_after = tona_studio_native_total_freed_buffers();
    assert_eq!(
        tona_studio_native_in_flight_buffers(),
        0,
        "All pushed C-ABI buffers must be freed after worker shutdown"
    );
    assert_eq!(
        alloc_after - alloc_before,
        freed_after - freed_before,
        "Total allocated buffers must equal total freed buffers"
    );
    assert!(
        alloc_after - alloc_before >= INTENT_COUNT + 5,
        "Expected at least {} allocated buffers, got {}",
        INTENT_COUNT + 5,
        alloc_after - alloc_before
    );
}

#[test]
fn test_deferred_async_free_under_stalled_consumer_1000_queued_envelopes_zero_uaf() {
    let _serial = TEST_SERIAL_LOCK.lock();
    assert_eq!(tona_studio_native_in_flight_buffers(), 0);

    let stalled_queue = Arc::new(StalledRawPointerQueue::new());
    *STALLED_QUEUE.lock() = Some(Arc::clone(&stalled_queue));

    let instance = tona_studio_native_create();
    assert!(!instance.is_null());

    // SAFETY: instance is valid
    unsafe {
        tona_studio_native_register_callback(instance, Some(stalled_queue_c_abi_callback));
    }

    // Dispatch 1,000 rapid intents while the receiver never reads or frees a single pointer!
    // Under any fixed-size ring buffer (e.g. 512), this overwrites earlier buffers and causes UAF.
    for i in 0..STALLED_QUEUE_INTENT_COUNT {
        let client_seq = ClientSeq((i + 1) as u64);
        let intent = StudioIntent::SetTempoBpm {
            bpm: 90.0 + (i as f64) * 0.05,
        };
        let envelope = ClientEnvelope::new(client_seq, Rev(0), StudioCommand::ApplyIntent(intent));
        let json_bytes = serde_json::to_vec(&envelope).expect("Serialize ClientEnvelope failed");

        // SAFETY: instance and json_bytes slice are valid
        let ok = unsafe {
            tona_studio_native_post_command_bytes(instance, json_bytes.as_ptr(), json_bytes.len())
        };
        assert!(ok, "Failed to post command bytes for intent {i}");
    }

    // Wait until at least 1,000 packets are sitting unread in `stalled_queue`
    let queued_all =
        stalled_queue.wait_for_queued_packets(STALLED_QUEUE_INTENT_COUNT, Duration::from_secs(15));
    assert!(
        queued_all,
        "Timed out waiting for {STALLED_QUEUE_INTENT_COUNT} queued raw pointers"
    );

    // Unregister callback and stop worker before draining the stalled queue
    // SAFETY: instance is valid
    unsafe {
        tona_studio_native_register_callback(instance, None);
        tona_studio_native_destroy(instance);
    }
    *STALLED_QUEUE.lock() = None;

    let raw_packets = std::mem::take(&mut *stalled_queue.raw_packets.lock());
    assert!(
        raw_packets.len() >= STALLED_QUEUE_INTENT_COUNT,
        "Expected at least {STALLED_QUEUE_INTENT_COUNT} raw packets, got {}",
        raw_packets.len()
    );

    // Every single one of those 1,000+ buffers must still be alive in flight right now
    assert_eq!(
        tona_studio_native_in_flight_buffers(),
        raw_packets.len(),
        "In-flight buffer count must match queued raw pointer count before reclamation"
    );

    // Now simulate the stalled Dart isolate waking up and decoding + freeing all 1,000+ pointers
    let mut decoded_deltas = Vec::with_capacity(STALLED_QUEUE_INTENT_COUNT);
    for (idx, (ptr_addr, len)) in raw_packets.into_iter().enumerate() {
        let data_ptr = ptr_addr as *mut u8;
        assert!(!data_ptr.is_null(), "Packet {idx} had null pointer");
        assert!(len > 0, "Packet {idx} had zero length");

        // SAFETY: ownership of `data_ptr` was transferred to us and has not yet been freed
        let slice = unsafe { std::slice::from_raw_parts(data_ptr.cast_const(), len) };
        let envelope = serde_json::from_slice::<ServerEnvelope>(slice).unwrap_or_else(|err| {
            panic!("UAF / corrupted JSON at packet {idx} (len={len}): {err}");
        });

        if let ServerEnvelope::StateDelta(delta) = envelope {
            decoded_deltas.push(delta);
        }

        // Alternate between `tona_studio_native_free_string` and `tona_studio_native_free_buffer`
        // to exercise both C-ABI deallocation entrypoints.
        // SAFETY: `data_ptr` was allocated in `push_server_envelope` and is freed exactly once here.
        unsafe {
            if idx % 2 == 0 {
                tona_studio_native_free_string(data_ptr.cast::<c_char>());
            } else {
                tona_studio_native_free_buffer(data_ptr, len);
            }
        }
    }

    assert_eq!(
        tona_studio_native_in_flight_buffers(),
        0,
        "All 1,000+ deferred buffers must be reclaimed with 0 leaks"
    );

    assert_eq!(decoded_deltas.len(), STALLED_QUEUE_INTENT_COUNT);
    for (idx, delta) in decoded_deltas.iter().enumerate() {
        let expected_seq = ClientSeq((idx + 1) as u64);
        assert_eq!(delta.last_applied_client_seq, Some(expected_seq));
    }
}

#[test]
fn test_concurrent_callback_unregister_and_reregister_zero_leaks() {
    let _serial = TEST_SERIAL_LOCK.lock();
    assert_eq!(tona_studio_native_in_flight_buffers(), 0);

    let collector = Arc::new(TestCollector::new());
    *GLOBAL_COLLECTOR.lock() = Some(Arc::clone(&collector));

    let instance = tona_studio_native_create();
    assert!(!instance.is_null());
    let inst_addr = instance as usize;

    // Spawn a thread that rapidly registers and unregisters the callback while commands are firing
    let toggle_thread = thread::spawn(move || {
        let inst_ptr = inst_addr as *mut tona_studio_native::NativeStudioInstance;
        for step in 0..100 {
            let cb = if step % 2 == 0 {
                Some(test_c_abi_callback as tona_studio_native::EventCallback)
            } else {
                None
            };
            // SAFETY: `inst_ptr` remains valid until `toggle_thread.join()` completes
            unsafe {
                tona_studio_native_register_callback(inst_ptr, cb);
            }
            thread::sleep(Duration::from_micros(250));
        }
    });

    for i in 0..120 {
        let client_seq = ClientSeq((i + 1) as u64);
        let intent = StudioIntent::SetTempoBpm {
            bpm: 110.0 + (i as f64) * 0.2,
        };
        let envelope = ClientEnvelope::new(client_seq, Rev(0), StudioCommand::ApplyIntent(intent));
        let json_bytes = serde_json::to_vec(&envelope).expect("Serialize failed");
        // SAFETY: instance and json_bytes are valid
        let ok = unsafe {
            tona_studio_native_post_command_bytes(instance, json_bytes.as_ptr(), json_bytes.len())
        };
        assert!(ok);
        thread::sleep(Duration::from_micros(150));
    }

    toggle_thread.join().expect("Toggle thread panicked");

    // SAFETY: instance is valid
    unsafe {
        tona_studio_native_register_callback(instance, None);
        tona_studio_native_destroy(instance);
    }
    *GLOBAL_COLLECTOR.lock() = None;

    assert_eq!(
        tona_studio_native_in_flight_buffers(),
        0,
        "Concurrent callback registration/unregistration must leak 0 buffers"
    );
    assert_eq!(
        tona_studio_native_total_allocated_buffers(),
        tona_studio_native_total_freed_buffers(),
        "Allocated count must equal freed count after concurrent callback toggling"
    );
}

#[test]
fn test_null_safety_and_post_command_bytes_roundtrip() {
    let _serial = TEST_SERIAL_LOCK.lock();
    let freed_before = tona_studio_native_total_freed_buffers();

    // 1. Verify null-pointer safety across all C-ABI functions
    // SAFETY: testing explicit null-pointer guards
    unsafe {
        tona_studio_native_register_callback(std::ptr::null_mut(), Some(test_c_abi_callback));
        assert!(!tona_studio_native_post_command(
            std::ptr::null_mut(),
            std::ptr::null()
        ));
        assert!(!tona_studio_native_post_command_bytes(
            std::ptr::null_mut(),
            std::ptr::null(),
            0
        ));
        tona_studio_native_free_string(std::ptr::null_mut());
        tona_studio_native_free_buffer(std::ptr::null_mut(), 0);
        tona_studio_native_destroy(std::ptr::null_mut());
    }

    // Freeing null pointers must not corrupt the freed buffer counter
    assert_eq!(tona_studio_native_total_freed_buffers(), freed_before);

    // 2. Verify invalid UTF-8 / malformed JSON returns false without panicking or leaking
    let instance = tona_studio_native_create();
    assert!(!instance.is_null());
    let invalid_json = b"{not_valid_json";
    // SAFETY: instance and slice are valid
    let ok_invalid = unsafe {
        tona_studio_native_post_command_bytes(instance, invalid_json.as_ptr(), invalid_json.len())
    };
    assert!(
        !ok_invalid,
        "Malformed JSON must return false from tona_studio_native_post_command_bytes"
    );
    // SAFETY: testing empty length guard
    let ok_empty =
        unsafe { tona_studio_native_post_command_bytes(instance, invalid_json.as_ptr(), 0) };
    assert!(!ok_empty, "Zero-length slice must return false");

    // SAFETY: destroy valid instance
    unsafe {
        tona_studio_native_destroy(instance);
    }
    assert_eq!(tona_studio_native_in_flight_buffers(), 0);
}

static TARGET_DIR_SEQ: AtomicUsize = AtomicUsize::new(1);

/// RAII test directory strictly under `<workspace>/target/m25_3_native_test_*` (zero `/tmp` writes).
struct ScopedTargetTestDir {
    path: std::path::PathBuf,
}

impl ScopedTargetTestDir {
    fn new(label: &str) -> Self {
        let seq = TARGET_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let name = format!("m25_3_native_test_{label}_{}_{seq}", std::process::id());
        let target_root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(name);
        if target_root.exists() {
            std::fs::remove_dir_all(&target_root).expect("clean stale target/m25_3_native_test_*");
        }
        std::fs::create_dir_all(&target_root).expect("create target/m25_3_native_test_* dir");
        Self { path: target_root }
    }

    fn path(&self) -> &std::path::Path {
        &self.path
    }
}

impl Drop for ScopedTargetTestDir {
    fn drop(&mut self) {
        if self.path.exists()
            && let Err(err) = std::fs::remove_dir_all(&self.path)
        {
            eprintln!("failed to clean {}: {err}", self.path.display());
        }
    }
}

fn post_cmd_checked(
    instance: *mut tona_studio_native::NativeStudioInstance,
    seq: u64,
    command: StudioCommand,
) {
    let envelope = ClientEnvelope::new(ClientSeq(seq), Rev(0), command);
    let json_bytes = serde_json::to_vec(&envelope).expect("serialize ClientEnvelope");
    // SAFETY: `instance` and `json_bytes` are valid for the duration of the call
    let ok = unsafe {
        tona_studio_native_post_command_bytes(instance, json_bytes.as_ptr(), json_bytes.len())
    };
    assert!(ok, "tona_studio_native_post_command_bytes returned false");
}

fn post_export(
    instance: *mut tona_studio_native::NativeStudioInstance,
    seq: u64,
    format: &str,
    path: &std::path::Path,
) {
    post_cmd_checked(
        instance,
        seq,
        StudioCommand::ExportFile {
            format: String::from(format),
            output_path: path.to_string_lossy().into_owned(),
            sample_rate: 48_000,
        },
    );
}

fn delta_for_seq(
    collector: &TestCollector,
    seq: u64,
) -> Option<tona_studio_protocol::server::StateDelta> {
    collector.envelopes.lock().iter().find_map(|env| match env {
        ServerEnvelope::StateDelta(d) if d.last_applied_client_seq == Some(ClientSeq(seq)) => {
            Some(d.clone())
        }
        _ => None,
    })
}

fn wait_for_envelope_matching<F>(
    collector: &TestCollector,
    timeout: Duration,
    predicate: F,
) -> Option<ServerEnvelope>
where
    F: Fn(&ServerEnvelope) -> bool,
{
    let start = Instant::now();
    loop {
        let found_opt = collector
            .envelopes
            .lock()
            .iter()
            .find(|env| predicate(env))
            .cloned();
        if let Some(found) = found_opt {
            return Some(found);
        }
        let remaining = timeout.checked_sub(start.elapsed())?;
        let guard = collector.condvar_mutex.lock().unwrap();
        drop(
            collector
                .condvar
                .wait_timeout(guard, remaining.min(Duration::from_millis(25)))
                .unwrap(),
        );
    }
}

#[test]
fn test_m25_3_export_file_wav_mid_als_tona_v3_vs_and_invalid_format_reject() {
    use tona_studio_protocol::server::DiagnosticSeverity;

    let _serial = TEST_SERIAL_LOCK.lock();
    let scratch = ScopedTargetTestDir::new("export");
    let collector = Arc::new(TestCollector::new());
    *GLOBAL_COLLECTOR.lock() = Some(Arc::clone(&collector));

    let instance = tona_studio_native_create();
    assert!(!instance.is_null());
    // SAFETY: `instance` is valid
    unsafe { tona_studio_native_register_callback(instance, Some(test_c_abi_callback)) };

    let proj_dir = scratch.path().join("proj");
    post_cmd_checked(
        instance,
        1,
        StudioCommand::OpenProject {
            path: proj_dir.to_string_lossy().into_owned(),
        },
    );
    assert!(collector.wait_for_state_deltas(1, Duration::from_secs(5)));

    let song_script = r#"bpm: 124
lead = Saw(cutoff: 1800hz)
#intro 2bars {
    lead [C4 E4 G4 B4]
}
"#;
    post_cmd_checked(
        instance,
        2,
        StudioCommand::ApplyIntent(StudioIntent::EditCodeText {
            new_text: String::from(song_script),
        }),
    );
    assert!(collector.wait_for_state_deltas(2, Duration::from_secs(5)));

    // 1. Export offline WAV (48 kHz) and verify non-silent PCM synthesis
    let wav_path = scratch.path().join("exports/mixdown.wav");
    post_export(instance, 3, "wav", &wav_path);
    assert!(
        collector.wait_for_state_deltas(3, Duration::from_secs(10)),
        "expected 3 state deltas after wav export, got envelopes: {:?}",
        collector.envelopes.lock()
    );
    let wav_bytes = std::fs::read(&wav_path).expect("exported WAV file must exist on disk");
    assert!(wav_bytes.len() > 44);
    assert_eq!(&wav_bytes[0..4], b"RIFF");
    assert_eq!(&wav_bytes[8..12], b"WAVE");
    let max_abs_i16 = wav_bytes[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[lo, hi]| i32::from(i16::from_le_bytes([lo, hi])).abs())
        .max()
        .expect("exported WAV PCM payload must contain at least one 16-bit sample");
    assert!(
        max_abs_i16 > 250,
        "Exported WAV must contain audible synthesized PCM, got peak={max_abs_i16}"
    );

    // 2. Export MIDI SMF (.mid), Ableton Live Set (.als), .tona V3 bundle, and .tona script
    let mid_path = scratch.path().join("exports/song.mid");
    post_export(instance, 4, "mid", &mid_path);
    assert!(collector.wait_for_state_deltas(4, Duration::from_secs(5)));
    let mid_bytes = std::fs::read(&mid_path).expect("exported .mid file must exist");
    assert_eq!(&mid_bytes[0..4], b"MThd");
    assert!(mid_bytes.windows(4).any(|w| w == b"lead"));

    let als_path = scratch.path().join("exports/song.als");
    post_export(instance, 5, "als", &als_path);
    assert!(collector.wait_for_state_deltas(5, Duration::from_secs(5)));
    assert!(std::fs::read(&als_path).expect("exported .als").len() > 32);

    let tona_path = scratch.path().join("exports/song.vibe");
    post_export(instance, 6, "tona_v3", &tona_path);
    assert!(collector.wait_for_state_deltas(6, Duration::from_secs(5)));
    let tona_bytes = std::fs::read(&tona_path).expect("exported .tona V3 bundle must exist");
    let parsed_bundle = tonalang::workspace::tona_bundle_v3::TonaBundleReader::open(&tona_bytes)
        .expect("exported .tona V3 bundle must parse cleanly");
    assert!(
        parsed_bundle
            .read_text_entry("main.tona")
            .expect("read main.tona from .tona V3 bundle")
            .contains("bpm: 124")
    );
    assert!(
        parsed_bundle
            .read_text_entry("tracks/lead.tona")
            .expect("read tracks/lead.tona from .tona V3 bundle")
            .contains("Saw")
    );

    let vs_path = scratch.path().join("exports/song.tona");
    post_export(instance, 7, "vs", &vs_path);
    assert!(collector.wait_for_state_deltas(7, Duration::from_secs(5)));
    assert_eq!(
        std::fs::read_to_string(&vs_path).expect("exported .tona"),
        song_script
    );

    // 3. Invalid export format must emit CompileDiagnostics(Error) + Reject without creating file
    let bad_path = scratch.path().join("exports/invalid.ogg");
    post_export(instance, 8, "ogg_unsupported", &bad_path);
    assert!(
        wait_for_envelope_matching(&collector, Duration::from_secs(5), |env| {
            matches!(
                env,
                ServerEnvelope::Reject {
                    client_seq: ClientSeq(8),
                    ..
                }
            )
        })
        .is_some()
    );
    let err_diag = collector.envelopes.lock().iter().any(|env| {
        matches!(
            env,
            ServerEnvelope::CompileDiagnostics { diagnostics, .. }
                if diagnostics.iter().any(|d| d.severity == DiagnosticSeverity::Error)
        )
    });
    assert!(
        err_diag,
        "Unsupported export format must emit Error diagnostic"
    );
    assert!(!bad_path.exists());

    // SAFETY: `instance` is valid
    unsafe {
        tona_studio_native_register_callback(instance, None);
        tona_studio_native_destroy(instance);
    }
    *GLOBAL_COLLECTOR.lock() = None;
    assert_eq!(tona_studio_native_in_flight_buffers(), 0);
}

#[test]
fn test_m25_3_bind_shortcut_updates_preferences_deduplicates_chords_and_persists() {
    use tona_studio_protocol::server::StudioSlice;

    let _serial = TEST_SERIAL_LOCK.lock();
    let scratch = ScopedTargetTestDir::new("shortcuts");
    let proj_dir = scratch.path().join("shortcut_proj");
    let collector = Arc::new(TestCollector::new());
    *GLOBAL_COLLECTOR.lock() = Some(Arc::clone(&collector));

    let instance = tona_studio_native_create();
    assert!(!instance.is_null());
    // SAFETY: `instance` is valid
    unsafe { tona_studio_native_register_callback(instance, Some(test_c_abi_callback)) };

    post_cmd_checked(
        instance,
        1,
        StudioCommand::OpenProject {
            path: proj_dir.to_string_lossy().into_owned(),
        },
    );
    post_cmd_checked(
        instance,
        2,
        StudioCommand::UpdatePreferences {
            preferences_json: String::from(r#"{"sample_rate":48000,"metronome_enabled":true}"#),
        },
    );
    for (seq, act, chord) in [
        (3, "transport.toggle_play", "Space"),
        (4, "project.save", "Ctrl+S"),
        (5, "project.export", "Ctrl+S"),
    ] {
        post_cmd_checked(
            instance,
            seq,
            StudioCommand::BindShortcut {
                action: String::from(act),
                key_combination: String::from(chord),
            },
        );
    }
    assert!(collector.wait_for_state_deltas(5, Duration::from_secs(5)));

    post_cmd_checked(
        instance,
        6,
        StudioCommand::BindShortcut {
            action: String::from("   "),
            key_combination: String::from("Ctrl+K"),
        },
    );
    assert!(
        wait_for_envelope_matching(&collector, Duration::from_secs(5), |env| {
            matches!(
                env,
                ServerEnvelope::Reject {
                    client_seq: ClientSeq(6),
                    ..
                }
            )
        })
        .is_some()
    );

    let seq5_prefs_json = delta_for_seq(&collector, 5)
        .and_then(|d| {
            d.changed_slices.into_iter().find_map(|s| match s {
                StudioSlice::Preferences(p) => Some(p.preferences_json),
                _ => None,
            })
        })
        .expect("StateDelta for client_seq 5 must carry StudioSlice::Preferences");
    let parsed_prefs: serde_json::Value = serde_json::from_str(&seq5_prefs_json).unwrap();
    assert_eq!(parsed_prefs["sample_rate"], 48000);
    assert_eq!(parsed_prefs["shortcuts"]["transport.toggle_play"], "Space");
    assert_eq!(parsed_prefs["shortcuts"]["project.export"], "Ctrl+S");
    assert!(parsed_prefs["shortcuts"].get("project.save").is_none());

    // SAFETY: shut down first worker cleanly
    unsafe {
        tona_studio_native_register_callback(instance, None);
        tona_studio_native_destroy(instance);
    }

    // Reopen project in a fresh worker and verify shortcut bindings persisted on disk
    let collector2 = Arc::new(TestCollector::new());
    *GLOBAL_COLLECTOR.lock() = Some(Arc::clone(&collector2));
    let instance2 = tona_studio_native_create();
    // SAFETY: `instance2` is valid
    unsafe { tona_studio_native_register_callback(instance2, Some(test_c_abi_callback)) };
    post_cmd_checked(
        instance2,
        10,
        StudioCommand::OpenProject {
            path: proj_dir.to_string_lossy().into_owned(),
        },
    );
    assert!(collector2.wait_for_state_deltas(1, Duration::from_secs(5)));
    let reopened_prefs = delta_for_seq(&collector2, 10)
        .and_then(|d| {
            d.changed_slices.into_iter().find_map(|s| match s {
                StudioSlice::Preferences(p) => Some(p.preferences_json),
                _ => None,
            })
        })
        .expect("OpenProject must emit Preferences slice");
    let reopened_val: serde_json::Value = serde_json::from_str(&reopened_prefs).unwrap();
    assert_eq!(reopened_val["shortcuts"]["project.export"], "Ctrl+S");
    assert_eq!(
        reopened_val["key_bindings"]["transport.toggle_play"],
        "Space"
    );

    // SAFETY: `instance2` is valid
    unsafe {
        tona_studio_native_register_callback(instance2, None);
        tona_studio_native_destroy(instance2);
    }
    *GLOBAL_COLLECTOR.lock() = None;
    assert_eq!(tona_studio_native_in_flight_buffers(), 0);
}

#[test]
fn test_m25_3_accept_diff_applies_staged_patch_and_unified_diff_clears_pending_and_syncs() {
    use tona_studio_core::StudioCore;
    use tona_studio_native::StudioWorkerHandle;
    use tona_studio_protocol::{command::AgentCommand, server::StudioSlice};

    let _serial = TEST_SERIAL_LOCK.lock();
    let scratch = ScopedTargetTestDir::new("accept_diff");
    let collector = Arc::new(TestCollector::new());
    *GLOBAL_COLLECTOR.lock() = Some(Arc::clone(&collector));

    let mut core = StudioCore::new();
    core.apply_intent(StudioIntent::EditCodeText {
        new_text: String::from(
            r#"bpm: 120
lead = Saw()
#intro 2.bars {
    lead [C4 _ _ _]
}
"#,
        ),
    })
    .expect("seed initial script");
    core.state_mut().agent_pending_diff = Some(String::from(
        r#"{"request_id":"req_patch_1","path":"main.tona","formatted_source":"bpm: 136\nlead = Saw()\nbass = Sub()\n#intro 2.bars {\n    lead [C4 E4 G4 C5]\n    bass [C2 _ C2 _]\n}\n"}"#,
    ));
    core.state_mut().agent_is_busy = true;

    let mut worker = StudioWorkerHandle::with_core(core);
    worker.register_callback(Some(test_c_abi_callback));

    assert!(worker.post_envelope(ClientEnvelope::new(
        ClientSeq(1),
        Rev(0),
        StudioCommand::AgentChat(AgentCommand::AcceptDiff {
            request_id: String::from("req_patch_1"),
        }),
    )));
    assert!(collector.wait_for_state_deltas(1, Duration::from_secs(5)));

    let accept_delta = delta_for_seq(&collector, 1).expect("StateDelta for client_seq 1");
    let agent_slice = accept_delta
        .changed_slices
        .iter()
        .find_map(|s| match s {
            StudioSlice::AgentChat(a) => Some(a),
            _ => None,
        })
        .expect("AcceptDiff StateDelta must include StudioSlice::AgentChat");
    assert!(agent_slice.pending_diff.is_none());
    assert!(!agent_slice.is_busy);

    let ws_slice = accept_delta
        .changed_slices
        .iter()
        .find_map(|s| match s {
            StudioSlice::Workspace(w) => Some(w),
            _ => None,
        })
        .expect("AcceptDiff StateDelta must include StudioSlice::Workspace");
    assert!(ws_slice.code_text.contains("bpm: 136") && ws_slice.code_text.contains("bass = Sub()"));

    let arr_slice = accept_delta
        .changed_slices
        .iter()
        .find_map(|s| match s {
            StudioSlice::Arrangement(a) => Some(a),
            _ => None,
        })
        .expect("AcceptDiff StateDelta must include StudioSlice::Arrangement");
    assert!(arr_slice.clips.len() >= 2);
    let mixer_slice = accept_delta
        .changed_slices
        .iter()
        .find_map(|s| match s {
            StudioSlice::TracksMixer(m) => Some(m),
            _ => None,
        })
        .expect("AcceptDiff StateDelta must include StudioSlice::TracksMixer");
    assert!(mixer_slice.tracks.iter().any(|t| t.name == "bass"));

    // Attach persistent project, apply unified diff hunk via AcceptDiff, and verify threads.jsonl
    let proj_dir = scratch.path().join("agent_proj");
    assert!(worker.post_envelope(ClientEnvelope::new(
        ClientSeq(2),
        Rev(0),
        StudioCommand::SaveProject {
            path: Some(proj_dir.to_string_lossy().into_owned()),
            force: false,
        },
    )));
    assert!(
        wait_for_envelope_matching(&collector, Duration::from_secs(5), |env| {
            matches!(env, ServerEnvelope::SaveStatusChanged { .. })
        })
        .is_some()
    );

    let unified_diff = r#"@@ -1,2 +1,2 @@
-bpm: 136
+bpm: 142
 lead = Saw()
"#;
    assert!(worker.post_envelope(ClientEnvelope::new(
        ClientSeq(3),
        Rev(0),
        StudioCommand::AgentChat(AgentCommand::AcceptDiff {
            request_id: String::from(unified_diff),
        }),
    )));
    assert!(collector.wait_for_state_deltas(2, Duration::from_secs(5)));

    let seq3_ws = delta_for_seq(&collector, 3)
        .and_then(|d| {
            d.changed_slices.into_iter().find_map(|s| match s {
                StudioSlice::Workspace(w) => Some(w.code_text),
                _ => None,
            })
        })
        .expect("Unified diff AcceptDiff must emit updated Workspace slice");
    assert!(seq3_ws.starts_with("bpm: 142\n"));
    let journal_text = std::fs::read_to_string(proj_dir.join(".tona/agent/threads.jsonl"))
        .expect("threads.jsonl must record applied diff");
    assert!(journal_text.contains("applied") && journal_text.contains("Accepted diff"));

    // Out-of-bounds unified diff must emit Reject without corrupting code_text
    assert!(worker.post_envelope(ClientEnvelope::new(
        ClientSeq(4),
        Rev(0),
        StudioCommand::AgentChat(AgentCommand::AcceptDiff {
            request_id: String::from("@@ -99,2 +99,2 @@\n-missing\n+bad\n"),
        }),
    )));
    assert!(
        wait_for_envelope_matching(&collector, Duration::from_secs(5), |env| {
            matches!(
                env,
                ServerEnvelope::Reject {
                    client_seq: ClientSeq(4),
                    ..
                }
            )
        })
        .is_some()
    );

    worker.register_callback(None);
    worker.shutdown();
    *GLOBAL_COLLECTOR.lock() = None;
    assert_eq!(tona_studio_native_in_flight_buffers(), 0);
}

#[test]
fn test_m25_3_calibration_test_tone_440hz_pcm_generation_and_worker_toggle() {
    use tona_studio_native::{
        CALIBRATION_TEST_TONE_AMPLITUDE, CALIBRATION_TEST_TONE_HZ, CalibrationTestToneGenerator,
    };

    let _serial = TEST_SERIAL_LOCK.lock();

    let sample_rate = 48_000.0;
    let total_frames = 4_800usize;
    let mut generator = CalibrationTestToneGenerator::new(sample_rate);
    let mut pcm = vec![0.0_f32; total_frames * 2];
    let rendered = generator.render_into_interleaved(
        true,
        CALIBRATION_TEST_TONE_HZ,
        CALIBRATION_TEST_TONE_AMPLITUDE,
        2,
        &mut pcm,
    );
    assert_eq!(rendered, total_frames);

    let steady_left: Vec<f32> = pcm[128..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[left, right]| {
            assert!(left.is_finite() && right.is_finite());
            assert!((left - right).abs() < 1e-6);
            left
        })
        .collect();
    let peak = steady_left
        .iter()
        .copied()
        .fold(0.0_f32, |acc, s| acc.max(s.abs()));
    assert!((peak - CALIBRATION_TEST_TONE_AMPLITUDE).abs() < 2e-4);

    let positive_zero_crossings = steady_left
        .windows(2)
        .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
        .count();
    let estimated_hz =
        (positive_zero_crossings as f64) / ((steady_left.len() as f64) / sample_rate);
    assert!((estimated_hz - f64::from(CALIBRATION_TEST_TONE_HZ)).abs() < 6.0);

    let mut tail_pcm = vec![0.0_f32; 256 * 2];
    let faded_frames = generator.render_into_interleaved(
        false,
        CALIBRATION_TEST_TONE_HZ,
        CALIBRATION_TEST_TONE_AMPLITUDE,
        2,
        &mut tail_pcm,
    );
    assert!(faded_frames <= 65);
    assert!(tail_pcm[200..].iter().all(|&s| s == 0.0));

    let collector = Arc::new(TestCollector::new());
    *GLOBAL_COLLECTOR.lock() = Some(Arc::clone(&collector));
    let instance = tona_studio_native_create();
    assert!(!instance.is_null());
    // SAFETY: `instance` is valid until `tona_studio_native_destroy` below
    let cal_ctrl = unsafe { Arc::clone((*instance).worker().calibration_control()) };
    assert!(!cal_ctrl.is_enabled());
    // SAFETY: `instance` is valid
    unsafe { tona_studio_native_register_callback(instance, Some(test_c_abi_callback)) };

    post_cmd_checked(
        instance,
        1,
        StudioCommand::UpdatePreferences {
            preferences_json: String::from(r#"{"calibration_test_tone_enabled":true}"#),
        },
    );
    assert!(collector.wait_for_state_deltas(1, Duration::from_secs(5)));
    assert!(cal_ctrl.is_enabled());
    assert!((cal_ctrl.frequency_hz() - 440.0).abs() < 1e-3);
    assert!((cal_ctrl.amplitude() - 0.125).abs() < 1e-4);

    let start = Instant::now();
    while cal_ctrl.rendered_frames() == 0 && start.elapsed() < Duration::from_secs(3) {
        thread::sleep(Duration::from_millis(15));
    }
    assert!(cal_ctrl.rendered_frames() > 0);

    post_cmd_checked(
        instance,
        2,
        StudioCommand::UpdatePreferences {
            preferences_json: String::from(r#"{"audio":{"testToneEnabled":false}}"#),
        },
    );
    assert!(collector.wait_for_state_deltas(2, Duration::from_secs(5)));
    assert!(!cal_ctrl.is_enabled());

    // SAFETY: `instance` is valid
    unsafe {
        tona_studio_native_register_callback(instance, None);
        tona_studio_native_destroy(instance);
    }
    *GLOBAL_COLLECTOR.lock() = None;
    assert_eq!(tona_studio_native_in_flight_buffers(), 0);
}
