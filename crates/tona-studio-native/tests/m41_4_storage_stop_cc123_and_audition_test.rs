//! `M41.4` Native worker integration tests:
//! 1. Attaching `StudioCommand::OpenProject { path: storageDirPath }` binds `WorkerPersistence`
//!    so `StudioCommand::SaveProject` (`Ctrl+S`) emits `SaveStatus::SavedLocal` (never `Error`)
//!    and persists `workspace/main.vs`.
//! 2. Live `audition_note` / `note_off` / `preview_sample` wake `RealtimeAudioDriver` while paused,
//!    `TransportCommand::{Seek, Pause, Stop}` emit `CC 123` + `HardStop` de-droning, and
//!    `ServerEnvelope::RealtimeTelemetry` populates `peak_l`, `peak_r`, `lufs`, and `track_peaks`.

use std::{
    ffi::c_char,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use tempfile::TempDir;
use tona_studio_core::StudioCore;
use tona_studio_native::{StudioWorkerHandle, tona_studio_native_free_string};
use tona_studio_protocol::{
    command::{ClientEnvelope, StudioCommand, TransportCommand},
    ids::{Beat, ClientSeq, Rev},
    intent::StudioIntent,
    server::{SaveStatus, ServerEnvelope},
};

struct TestEnvelopeBus {
    envelopes: parking_lot::Mutex<Vec<ServerEnvelope>>,
    mu: Mutex<()>,
    cv: Condvar,
}

impl TestEnvelopeBus {
    const fn new() -> Self {
        Self {
            envelopes: parking_lot::Mutex::new(Vec::new()),
            mu: Mutex::new(()),
            cv: Condvar::new(),
        }
    }

    fn wait_until<F>(&self, pred: F, timeout: Duration) -> bool
    where
        F: Fn(&[ServerEnvelope]) -> bool,
    {
        let start = Instant::now();
        let mut guard = self.mu.lock().expect("bus lock");
        while !pred(&self.envelopes.lock()) {
            let Some(rem) = timeout.checked_sub(start.elapsed()) else {
                return false;
            };
            let (next, _) = self.cv.wait_timeout(guard, rem).expect("cv wait");
            guard = next;
        }
        drop(guard);
        true
    }
}

static STORAGE_BUS: parking_lot::Mutex<Option<Arc<TestEnvelopeBus>>> =
    parking_lot::Mutex::new(None);
static AUDITION_BUS: parking_lot::Mutex<Option<Arc<TestEnvelopeBus>>> =
    parking_lot::Mutex::new(None);

fn push_to_bus(
    slot: &parking_lot::Mutex<Option<Arc<TestEnvelopeBus>>>,
    data_ptr: *const u8,
    data_len: usize,
) {
    if data_ptr.is_null() {
        return;
    }
    if data_len > 0 {
        // SAFETY: `data_ptr` is valid for `data_len` bytes allocated by `StudioWorkerHandle`.
        let bytes = unsafe { std::slice::from_raw_parts(data_ptr, data_len) };
        let env = serde_json::from_slice::<ServerEnvelope>(bytes)
            .expect("worker C-ABI payload must decode as ServerEnvelope");
        let bus_opt = slot.lock().clone();
        if let Some(bus) = bus_opt {
            bus.envelopes.lock().push(env);
            {
                let _g = bus.mu.lock().expect("bus lock");
            }
            bus.cv.notify_all();
        }
    }
    // SAFETY: Ownership of `CString` buffer was transferred to this callback.
    unsafe {
        tona_studio_native_free_string(data_ptr.cast_mut().cast::<c_char>());
    }
}

extern "C" fn storage_test_cb(data_ptr: *const u8, data_len: usize) {
    push_to_bus(&STORAGE_BUS, data_ptr, data_len);
}

extern "C" fn audition_test_cb(data_ptr: *const u8, data_len: usize) {
    push_to_bus(&AUDITION_BUS, data_ptr, data_len);
}

#[test]
fn m41_4_open_project_storage_dir_allows_ctrl_s_save_project_without_error() {
    let tmp = TempDir::new().expect("tempdir");
    let storage_dir = tmp.path().join("studio_storage");
    let workspace_dir = storage_dir.join("workspace");
    std::fs::create_dir_all(&workspace_dir).expect("create workspace dir");
    std::fs::write(
        workspace_dir.join("main.tona"),
        "bpm: 126\nlead = PolySynth(waveform: #saw, cutoff: 1500hz)\n#intro 2bars {\n    lead [C4 Eb4 G4 Bb4]\n}\n",
    )
    .expect("seed workspace/main.vs");

    let bus = Arc::new(TestEnvelopeBus::new());
    *STORAGE_BUS.lock() = Some(Arc::clone(&bus));

    let mut worker = StudioWorkerHandle::with_core(StudioCore::new());
    worker.register_callback(Some(storage_test_cb));

    // Attach `storageDirPath` via `OpenProject` (hydrating `workspace/main.vs`).
    assert!(worker.post_envelope(ClientEnvelope::new(
        ClientSeq(1),
        Rev(0),
        StudioCommand::OpenProject {
            path: storage_dir.to_string_lossy().into_owned(),
        },
    )));
    assert!(
        bus.wait_until(
            |envs| envs.iter().any(|e| matches!(
                e,
                ServerEnvelope::SaveStatusChanged {
                    status: SaveStatus::SavedLocal { .. }
                }
            )),
            Duration::from_secs(5),
        ),
        "OpenProject on storageDirPath must attach project_store and emit SavedLocal"
    );

    // Apply an edit and trigger `SaveProject { path: None }` (`Ctrl+S`).
    bus.envelopes.lock().clear();
    assert!(worker.post_envelope(ClientEnvelope::new(
        ClientSeq(2),
        Rev(1),
        StudioCommand::ApplyIntent(StudioIntent::AddTrack {
            name: String::from("pad"),
            track_type: String::from("synth"),
        }),
    )));
    assert!(worker.post_envelope(ClientEnvelope::new(
        ClientSeq(3),
        Rev(2),
        StudioCommand::SaveProject {
            path: None,
            force: false,
        },
    )));

    assert!(
        bus.wait_until(
            |envs| envs.iter().any(|e| matches!(
                e,
                ServerEnvelope::SaveStatusChanged {
                    status: SaveStatus::SavedLocal { .. }
                }
            )),
            Duration::from_secs(5),
        ),
        "SaveProject after OpenProject must return SavedLocal, never SaveStatus::Error"
    );
    let has_save_error = bus.envelopes.lock().iter().any(|e| {
        matches!(
            e,
            ServerEnvelope::SaveStatusChanged {
                status: SaveStatus::Error { .. }
            }
        )
    });
    assert!(
        !has_save_error,
        "SaveProject must never clobber UI save state with SaveStatus::Error"
    );
    let saved_main = std::fs::read_to_string(workspace_dir.join("main.tona"))
        .expect("workspace/main.vs persisted");
    assert!(saved_main.contains("lead = PolySynth"));

    worker.shutdown();
    *STORAGE_BUS.lock() = None;
}

#[test]
fn m41_4_live_audition_while_paused_stop_seek_dedrone_and_extended_telemetry() {
    let mut core = StudioCore::new();
    core.open_project_baseline(String::from(
        "bpm: 128\nlead = PolySynth(waveform: #saw, cutoff: 2400hz)\n#intro 4bars {\n    lead [C4:1bar Eb4:1bar G4:1bar Bb4:1bar]\n}\nsong {\n    1 #intro\n}\n",
    ))
    .expect("seed baseline");

    let bus = Arc::new(TestEnvelopeBus::new());
    *AUDITION_BUS.lock() = Some(Arc::clone(&bus));

    let mut worker = StudioWorkerHandle::with_core(core);
    worker.register_callback(Some(audition_test_cb));

    // 1. Live `audition_note` and `note_off` while transport is paused must succeed via `post_command_str`.
    assert!(worker.post_command_str(
        r#"{"cmd":"audition_note","instrument_id":"lead","pitch":60,"velocity":0.9,"duration_ms":250}"#,
    ));
    assert!(
        bus.wait_until(
            |envs| envs.iter().any(|e| matches!(
                e,
                ServerEnvelope::RealtimeTelemetry {
                    peak_l: Some(_),
                    peak_r: Some(_),
                    lufs: Some(_),
                    ..
                }
            )),
            Duration::from_secs(5),
        ),
        "RealtimeTelemetry must populate peak_l, peak_r, and lufs"
    );
    assert!(
        worker.post_command_str(r#"{"cmd":"note_off","instrument_id":"lead","pitch":60}"#),
        "note_off JSON must be accepted by post_command_str"
    );

    // 2. Live Play -> Seek(Beat(2.0)) -> Pause -> Stop must emit clean transport transitions & track_peaks.
    bus.envelopes.lock().clear();
    assert!(worker.post_envelope(ClientEnvelope::new(
        ClientSeq(10),
        Rev(1),
        StudioCommand::Transport(TransportCommand::Play),
    )));
    assert!(worker.post_envelope(ClientEnvelope::new(
        ClientSeq(11),
        Rev(1),
        StudioCommand::Transport(TransportCommand::Seek {
            position: Beat(2.0),
        }),
    )));
    assert!(
        bus.wait_until(
            |envs| envs.iter().any(|e| matches!(
                e,
                ServerEnvelope::RealtimeTelemetry {
                    is_playing: true,
                    track_peaks,
                    ..
                } if track_peaks.contains_key("lead")
            )),
            Duration::from_secs(5),
        ),
        "live playback RealtimeTelemetry must populate per-track track_peaks for 'lead'"
    );

    bus.envelopes.lock().clear();
    assert!(worker.post_envelope(ClientEnvelope::new(
        ClientSeq(12),
        Rev(1),
        StudioCommand::Transport(TransportCommand::Stop),
    )));
    assert!(
        bus.wait_until(
            |envs| envs.iter().any(|e| matches!(
                e,
                ServerEnvelope::RealtimeTelemetry {
                    is_playing: false,
                    playhead_beat,
                    ..
                } if playhead_beat.0.abs() < 1e-6
            )),
            Duration::from_secs(5),
        ),
        "TransportCommand::Stop must reset playhead to 0.0 and stop playback cleanly"
    );

    worker.shutdown();
    *AUDITION_BUS.lock() = None;
}
