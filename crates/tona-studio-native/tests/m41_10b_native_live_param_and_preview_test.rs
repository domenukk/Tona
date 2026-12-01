//! `M41.10b` Native `StudioWorkerHandle` live parameter & non-colliding `preview_instrument` tests:
//! 1. `post_command_str` with `{"cmd":"set_node_parameter",...}` routes bare `<track>` generator
//!    priority parameters (`cutoff`, `decay`, `drive`, `attack`, `release`) to `<track>_src` even
//!    when the FX-chained tail node exposes the same parameter name, while `<track>_fx_1` targets
//!    that explicit FX slot on the live `RealtimeAudioDriver`.
//! 2. `post_command_str` with `{"cmd":"preview_instrument",...}` wakes the paused native audio
//!    driver and triggers dedicated preview voices without colliding with muted user tracks of the
//!    same name (`polysynth`, `fmsynth`, `kick`).

use std::{
    ffi::c_char,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use tona_studio_core::StudioCore;
use tona_studio_native::{StudioWorkerHandle, tona_studio_native_free_string};
use tona_studio_protocol::{
    command::{ClientEnvelope, StudioCommand, TransportCommand},
    ids::{ClientSeq, Rev},
    server::ServerEnvelope,
};

struct NativeTelemetryBus {
    envelopes: parking_lot::Mutex<Vec<ServerEnvelope>>,
    mu: Mutex<()>,
    cv: Condvar,
}

impl NativeTelemetryBus {
    const fn new() -> Self {
        Self {
            envelopes: parking_lot::Mutex::new(Vec::new()),
            mu: Mutex::new(()),
            cv: Condvar::new(),
        }
    }

    fn clear(&self) {
        self.envelopes.lock().clear();
    }

    fn wait_until<F>(&self, pred: F, timeout: Duration) -> bool
    where
        F: Fn(&[ServerEnvelope]) -> bool,
    {
        let start = Instant::now();
        let mut guard = self.mu.lock().expect("telemetry bus lock");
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

static PARAM_BUS: parking_lot::Mutex<Option<Arc<NativeTelemetryBus>>> =
    parking_lot::Mutex::new(None);
static PREVIEW_BUS: parking_lot::Mutex<Option<Arc<NativeTelemetryBus>>> =
    parking_lot::Mutex::new(None);

fn record_envelope(
    slot: &parking_lot::Mutex<Option<Arc<NativeTelemetryBus>>>,
    data_ptr: *const u8,
    data_len: usize,
) {
    if data_ptr.is_null() {
        return;
    }
    if data_len > 0 {
        // SAFETY: `data_ptr` points to `data_len` initialized bytes allocated by `StudioWorkerHandle`.
        let bytes = unsafe { std::slice::from_raw_parts(data_ptr, data_len) };
        let env = serde_json::from_slice::<ServerEnvelope>(bytes)
            .expect("worker C-ABI callback payload must decode as ServerEnvelope");
        let bus_opt = slot.lock().clone();
        if let Some(bus) = bus_opt {
            bus.envelopes.lock().push(env);
            {
                let _g = bus.mu.lock().expect("bus lock");
            }
            bus.cv.notify_all();
        }
    }
    // SAFETY: Frees `CString` buffer transferred by `StudioWorkerHandle`.
    unsafe {
        tona_studio_native_free_string(data_ptr.cast_mut().cast::<c_char>());
    }
}

extern "C" fn param_cb(data_ptr: *const u8, data_len: usize) {
    record_envelope(&PARAM_BUS, data_ptr, data_len);
}

extern "C" fn preview_cb(data_ptr: *const u8, data_len: usize) {
    record_envelope(&PREVIEW_BUS, data_ptr, data_len);
}

#[test]
fn m41_10b_native_set_node_parameter_prioritizes_src_on_fx_chain_and_preserves_fx_slot() {
    let mut core = StudioCore::new();
    // `chords_src` (`PolySynth`) starts choked at `cutoff: 30hz` while `chords_fx_1` (`LadderFilter`)
    // starts wide open at `cutoff: 16000hz` on a sustained `C6` (`1046.5 Hz`) sine note.
    // Both `PolySynth` and `LadderFilter` own `"cutoff"`.
    let script = "bpm: 120\nautomix: off\nchords = PolySynth(waveform: #sine, cutoff: 30hz, res: 0.15, attack: 0.002, sustain: 1.0, release: 0.3, gain: 0.90).lpf(16000hz)\nmix {\n    chords 0db\n    master 0db\n}\n#hold 8bars {\n    chords [C6:8bars]\n}\nsong {\n    1 #hold\n}\n";
    let check = tonalang::compile(script);
    assert!(
        check.graph.is_some() && !check.diagnostics.iter().any(|d| d.severity == "error"),
        "FX-chained baseline must compile cleanly: {:?}",
        check.diagnostics
    );
    core.open_project_baseline(String::from(script))
        .expect("seed FX-chained baseline");

    let bus = Arc::new(NativeTelemetryBus::new());
    *PARAM_BUS.lock() = Some(Arc::clone(&bus));

    let mut worker = StudioWorkerHandle::with_core(core);
    worker.register_callback(Some(param_cb));

    assert!(worker.post_envelope(ClientEnvelope::new(
        ClientSeq(1),
        Rev(1),
        StudioCommand::Transport(TransportCommand::Play),
    )));

    // Wait for playback to settle on the choked 30 Hz `chords_src` filter (`C6` attenuated < 0.02).
    assert!(
        bus.wait_until(
            |envs| envs
                .iter()
                .filter(|e| matches!(
                    e,
                    ServerEnvelope::RealtimeTelemetry {
                        is_playing: true,
                        ..
                    }
                ))
                .count()
                >= 8,
            Duration::from_secs(5),
        ),
        "expected initial playing telemetry frames"
    );
    let initial_peak = bus
        .envelopes
        .lock()
        .iter()
        .rev()
        .take(4)
        .filter_map(|e| match e {
            ServerEnvelope::RealtimeTelemetry {
                is_playing: true,
                peak_l: Some(pl),
                ..
            } => Some(*pl),
            _ => None,
        })
        .fold(0.0_f32, f32::max);
    assert!(
        initial_peak < 0.05,
        "held C6 through 30 Hz PolySynth filter must start heavily attenuated, got peak_l={initial_peak}"
    );

    // 1. Bare `"chords"` `cutoff -> 14000 Hz` MUST update `chords_src` (`PolySynth`) via
    //    `is_generator_priority_param`, opening the held `C6` voice to audible output!
    bus.clear();
    assert!(worker.post_command_str(
        r#"{"cmd":"set_node_parameter","node_name":"chords","param_name":"cutoff","value":14000.0}"#,
    ));
    assert!(worker.post_command_str(
        r#"{"cmd":"set_node_parameter","node_name":"chords","param_name":"decay","value":0.45}"#,
    ));
    assert!(
        bus.wait_until(
            |envs| envs.iter().any(|e| matches!(
                e,
                ServerEnvelope::RealtimeTelemetry {
                    is_playing: true,
                    peak_l: Some(pl),
                    ..
                } if *pl > 0.12
            )),
            Duration::from_secs(5),
        ),
        "set_node_parameter('chords', 'cutoff', 14000.0) must open chords_src filter on held C6 (> 0.12 linear peak)"
    );

    // 2. Explicit `"chords_fx_1"` `cutoff -> 30 Hz` MUST update the `.lpf(...)` FX slot,
    //    choking the tail LPF back down while `chords_src` stays open!
    assert!(worker.post_command_str(
        r#"{"cmd":"set_node_parameter","node_name":"chords_fx_1","param_name":"cutoff","value":30.0}"#,
    ));
    std::thread::sleep(Duration::from_millis(120));
    bus.clear();
    assert!(
        bus.wait_until(
            |envs| envs
                .iter()
                .filter(|e| matches!(
                    e,
                    ServerEnvelope::RealtimeTelemetry {
                        is_playing: true,
                        ..
                    }
                ))
                .count()
                >= 4,
            Duration::from_secs(5),
        ),
        "expected telemetry after chords_fx_1 LPF choke"
    );
    let fx_choked_peak = bus
        .envelopes
        .lock()
        .iter()
        .filter_map(|e| match e {
            ServerEnvelope::RealtimeTelemetry {
                is_playing: true,
                peak_l: Some(pl),
                ..
            } => Some(*pl),
            _ => None,
        })
        .fold(0.0_f32, f32::max);
    assert!(
        fx_choked_peak < 0.05,
        "set_node_parameter('chords_fx_1', 'cutoff', 30.0) must choke explicit LPF FX stage, got peak_l={fx_choked_peak}"
    );

    worker.shutdown();
    *PARAM_BUS.lock() = None;
}

#[test]
fn m41_10b_native_preview_instrument_ignores_muted_user_track_collision_while_paused() {
    let mut core = StudioCore::new();
    // User project defines tracks named `polysynth` and `kick` that are muted (`gain: 0.0`, `-60db`).
    core.open_project_baseline(String::from(
        "bpm: 124\nautomix: off\npolysynth = PolySynth(waveform: #saw, cutoff: 40hz, gain: 0.0)\nkick = Drum(#kick, gain: 0.0)\nmix {\n    polysynth -60db\n    kick -60db\n    master 0db\n}\n#a 1bar {\n    polysynth [C4]\n}\nsong {\n    1 #a\n}\n",
    ))
    .expect("seed muted colliding tracks");

    let bus = Arc::new(NativeTelemetryBus::new());
    *PREVIEW_BUS.lock() = Some(Arc::clone(&bus));

    let mut worker = StudioWorkerHandle::with_core(core);
    worker.register_callback(Some(preview_cb));

    // Warm up driver (completing any headless fallback swap on hosts without live ALSA hardware)
    // and ensure `RealtimeTelemetry` is actively streaming `Some(_)` meter snapshots while paused.
    assert!(worker.post_command_str(
        r#"{"cmd":"preview_instrument","slug":"polysynth","note":"C4","velocity":0.9,"duration_sec":0.45}"#,
    ));
    assert!(
        bus.wait_until(
            |envs| envs.iter().any(|e| matches!(
                e,
                ServerEnvelope::RealtimeTelemetry {
                    peak_l: Some(_),
                    ..
                }
            )),
            Duration::from_secs(5),
        ),
        "paused preview_instrument must wake audio driver and begin emitting meter snapshots"
    );

    // Re-trigger `preview_instrument` for `"polysynth"` while transport is PAUSED!
    bus.clear();
    assert!(worker.post_command_str(
        r#"{"cmd":"preview_instrument","slug":"polysynth","note":"C4","velocity":0.9,"duration_sec":0.45}"#,
    ));
    assert!(
        bus.wait_until(
            |envs| envs.iter().any(|e| matches!(
                e,
                ServerEnvelope::RealtimeTelemetry {
                    is_playing: false,
                    peak_l: Some(pl),
                    ..
                } if *pl > 0.02
            )),
            Duration::from_secs(5),
        ),
        "preview_instrument('polysynth') while paused must wake RealtimeAudioDriver and sound on dedicated preview PolySynth despite muted 'polysynth' track"
    );

    bus.clear();
    assert!(worker.post_command_str(
        r#"{"cmd":"preview_instrument","slug":"kicksynth","note":"C1","velocity":0.92,"duration_sec":0.35}"#,
    ));
    assert!(
        bus.wait_until(
            |envs| envs.iter().any(|e| matches!(
                e,
                ServerEnvelope::RealtimeTelemetry {
                    is_playing: false,
                    peak_l: Some(pl),
                    ..
                } if *pl > 0.02
            )),
            Duration::from_secs(5),
        ),
        "preview_instrument('kicksynth') must render audible kick preview while paused"
    );

    worker.shutdown();
    *PREVIEW_BUS.lock() = None;
}
