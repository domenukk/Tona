//! Integration tests for `M38.2`: native `cpal` / `RealtimeAudioDriver` per-step parameter locks
//! (`cutoff`, `bend`/`pitch`, and `Sampler` `reverse`) and unlocked baseline restoration.

use std::{
    ffi::c_char,
    fs,
    path::PathBuf,
    sync::{Arc, Condvar, Mutex as StdMutex},
    time::{Duration, Instant},
};

use parking_lot::Mutex;
use tona_studio_native::{StudioWorkerHandle, tona_studio_native_free_string};
use tona_studio_protocol::{
    command::{ClientEnvelope, StudioCommand, TransportCommand},
    ids::{ClientSeq, Rev},
    intent::StudioIntent,
    server::ServerEnvelope,
};
use tonalang::runtime::uploaded_samples_dir;

static SERIAL_NATIVE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Copy)]
struct TelemetrySample {
    beat: f64,
    peak_db: f32,
    rms_db: f32,
}

struct TelemetryCollector {
    frames: StdMutex<Vec<TelemetrySample>>,
    deltas: StdMutex<usize>,
    cv: Condvar,
}

impl TelemetryCollector {
    const fn new() -> Self {
        Self {
            frames: StdMutex::new(Vec::new()),
            deltas: StdMutex::new(0),
            cv: Condvar::new(),
        }
    }

    fn record(&self, env: ServerEnvelope) {
        match env {
            ServerEnvelope::RealtimeTelemetry {
                playhead_beat,
                is_playing: true,
                peak_db,
                rms_db,
                ..
            } => {
                self.frames
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(TelemetrySample {
                        beat: playhead_beat.0,
                        peak_db: peak_db.0,
                        rms_db: rms_db.0,
                    });
                self.cv.notify_all();
            }
            ServerEnvelope::StateDelta(_) => {
                *self
                    .deltas
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) += 1;
                self.cv.notify_all();
            }
            _ => {}
        }
    }

    fn wait_for_deltas(&self, target: usize, timeout: Duration) -> bool {
        let start = Instant::now();
        let mut guard = self
            .deltas
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while *guard < target {
            let Some(rem) = timeout.checked_sub(start.elapsed()) else {
                return false;
            };
            let wait_res = self
                .cv
                .wait_timeout(guard, rem)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard = wait_res.0;
        }
        *guard >= target
    }

    fn wait_until_beat(&self, min_beat: f64, timeout: Duration) -> Vec<TelemetrySample> {
        let start = Instant::now();
        let mut guard = self
            .frames
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while !guard.last().is_some_and(|f| f.beat >= min_beat) {
            let Some(rem) = timeout.checked_sub(start.elapsed()) else {
                return guard.clone();
            };
            let wait_res = self
                .cv
                .wait_timeout(guard, rem)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard = wait_res.0;
        }
        guard.clone()
    }
}

static ACTIVE_COLLECTOR: Mutex<Option<Arc<TelemetryCollector>>> = Mutex::new(None);

extern "C" fn collect_telemetry_cb(data_ptr: *const u8, data_len: usize) {
    if data_ptr.is_null() {
        return;
    }
    if data_len > 0 {
        // SAFETY: `data_ptr` points to a valid `data_len`-byte UTF-8 JSON buffer from `StudioWorkerHandle`.
        let slice = unsafe { std::slice::from_raw_parts(data_ptr, data_len) };
        let envelope = serde_json::from_slice::<ServerEnvelope>(slice)
            .expect("valid ServerEnvelope JSON payload");
        let collector_opt = ACTIVE_COLLECTOR.lock().clone();
        if let Some(collector) = collector_opt {
            collector.record(envelope);
        }
    }
    // SAFETY: `data_ptr` was allocated via `CString::into_raw` and transferred to this callback.
    unsafe {
        tona_studio_native_free_string(data_ptr.cast_mut().cast::<c_char>());
    }
}

fn render_script_telemetry(script: &str, target_beats: f64) -> Vec<TelemetrySample> {
    let compiled_check = tonalang::compile(script);
    assert!(
        compiled_check.graph.is_some(),
        "Test script failed to compile: {:?}",
        compiled_check.diagnostics
    );

    let collector = Arc::new(TelemetryCollector::new());
    *ACTIVE_COLLECTOR.lock() = Some(Arc::clone(&collector));

    let mut worker = StudioWorkerHandle::new();
    worker.register_callback(Some(collect_telemetry_cb));
    // Allow asynchronous `tonband-hw-init` device enumeration to settle before arming playback.
    std::thread::sleep(Duration::from_millis(250));

    assert!(worker.post_envelope(ClientEnvelope::new(
        ClientSeq(1),
        Rev(0),
        StudioCommand::UpdatePreferences {
            preferences_json: String::from("{\"metronome_enabled\":false}"),
        },
    )));
    assert!(worker.post_envelope(ClientEnvelope::new(
        ClientSeq(2),
        Rev(0),
        StudioCommand::ApplyIntent(StudioIntent::EditCodeText {
            new_text: String::from(script),
        }),
    )));
    assert!(worker.post_envelope(ClientEnvelope::new(
        ClientSeq(3),
        Rev(0),
        StudioCommand::Transport(TransportCommand::SetLoop {
            start: tona_studio_protocol::ids::Beat(0.0),
            end: tona_studio_protocol::ids::Beat(64.0),
            enabled: false,
        }),
    )));
    assert!(worker.post_envelope(ClientEnvelope::new(
        ClientSeq(4),
        Rev(0),
        StudioCommand::Transport(TransportCommand::Stop),
    )));
    assert!(
        collector.wait_for_deltas(4, Duration::from_secs(5)),
        "Timed out waiting for setup StateDeltas"
    );

    collector
        .frames
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();
    assert!(worker.post_envelope(ClientEnvelope::new(
        ClientSeq(5),
        Rev(0),
        StudioCommand::Transport(TransportCommand::Play),
    )));

    let samples = collector.wait_until_beat(target_beats, Duration::from_secs(8));
    assert!(worker.post_envelope(ClientEnvelope::new(
        ClientSeq(6),
        Rev(0),
        StudioCommand::Transport(TransportCommand::Stop),
    )));
    worker.shutdown();
    *ACTIVE_COLLECTOR.lock() = None;
    samples
}

fn max_rms_in_beat_window(samples: &[TelemetrySample], start_beat: f64, end_beat: f64) -> f32 {
    samples
        .iter()
        .filter(|s| s.beat >= start_beat && s.beat <= end_beat)
        .map(|s| s.rms_db)
        .fold(-120.0_f32, f32::max)
}

fn max_peak_in_beat_window(samples: &[TelemetrySample], start_beat: f64, end_beat: f64) -> f32 {
    samples
        .iter()
        .filter(|s| s.beat >= start_beat && s.beat <= end_beat)
        .map(|s| s.peak_db)
        .fold(-120.0_f32, f32::max)
}

fn write_front_loaded_wav(path: &PathBuf) {
    const SR: u32 = 44_100;
    const TOTAL_FRAMES: usize = 16_538; // 0.375 s == 0.75 beats at 120 BPM
    const BURST_FRAMES: usize = 3_969; // first 0.09 s loud 880 Hz burst, remaining 0.285 s silent

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create sample parent dir");
    }
    let mut pcm_i16 = Vec::with_capacity(TOTAL_FRAMES);
    for i in 0..TOTAL_FRAMES {
        let sample = if i < BURST_FRAMES {
            let phase = (i as f32) * 880.0 / (SR as f32) * core::f32::consts::TAU;
            (phase.sin() * 0.90 * 32_767.0) as i16
        } else {
            0_i16
        };
        pcm_i16.push(sample);
    }

    let data_bytes = (TOTAL_FRAMES * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1_u16.to_le_bytes()); // mono
    wav.extend_from_slice(&SR.to_le_bytes());
    wav.extend_from_slice(&(SR * 2).to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for s in pcm_i16 {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    fs::write(path, wav).expect("write front-loaded test WAV");
}

#[test]
fn test_m38_2_native_cutoff_step_lock_attenuates_locked_step_and_restores_baseline() {
    let _guard = SERIAL_NATIVE_LOCK.lock();

    // 16 sixteenth-note slots with `~` sustain ties => 3 notes at beats 0.0, 1.0, 2.0 (each 0.75 beats long):
    // - Beat 0.0: locked `cutoff: 70hz` strongly attenuates C6 (~1046.5 Hz).
    // - Beat 1.0: unlocked `C6` restores baseline `cutoff: 8000hz` for full-level output.
    // - Beat 2.0: locked `cutoff: 70hz` attenuates again.
    let script = "\
bpm: 120
mastering: #raw
automix: false
lead = PolySynth(waveform: #saw, cutoff: 8000hz, res: 0.1, filter_env_amount: 0.0, vel_to_cutoff: 0.0, attack: 1ms, decay: 500ms, sustain: 1.0, release: 5ms)
lead > out
#main 1bar {
    lead [C6(cutoff: 70hz) ~ ~ _  C6 ~ ~ _  C6(cutoff: 70hz) ~ ~ _  _ _ _ _]
}
";
    let samples = render_script_telemetry(script, 3.1);
    let step0_locked_rms = max_rms_in_beat_window(&samples, 0.12, 0.70);
    let step1_restored_rms = max_rms_in_beat_window(&samples, 1.12, 1.70);
    let step2_locked_rms = max_rms_in_beat_window(&samples, 2.12, 2.70);

    assert!(
        step1_restored_rms > -32.0,
        "Unlocked step 1 must restore 8000 Hz cutoff baseline and play audibly, got {step1_restored_rms:.2} dB (samples={samples:?})"
    );
    assert!(
        step1_restored_rms > step0_locked_rms + 12.0,
        "Step 0 cutoff: 70hz lock ({step0_locked_rms:.2} dB) must be >= 12 dB quieter than unlocked step 1 ({step1_restored_rms:.2} dB)"
    );
    assert!(
        step1_restored_rms > step2_locked_rms + 12.0,
        "Step 2 cutoff: 70hz lock ({step2_locked_rms:.2} dB) must re-attenuate >= 12 dB below unlocked step 1 ({step1_restored_rms:.2} dB)"
    );
}

#[test]
fn test_m38_2_native_mpe_bend_and_pitch_step_locks_and_baseline_restore() {
    let _guard = SERIAL_NATIVE_LOCK.lock();

    // Base note C6 (~1046.5 Hz) routed through a 4-pole 260 Hz Ladder low-pass filter:
    // - Beat 0.0: `C6(bend: -36)` bends -3 octaves down to C3 (~130.8 Hz), passing right through the 260 Hz LPF!
    // - Beat 1.0: unlocked `C6` restores PitchBend(0.0) (~1046.5 Hz), attenuated >= 18 dB by the 260 Hz 4-pole LPF!
    // - Beat 2.0: `C6(pitch: -36semitones)` shifts -3 octaves via MPE PitchBend (~130.8 Hz), passing LPF!
    // - Beat 3.0: unlocked `C6` restores PitchBend(0.0) (~1046.5 Hz), attenuated by LPF!
    let script = "\
bpm: 120
lead = PolySynth(waveform: #sine, attack: 1ms, decay: 500ms, sustain: 1.0, release: 5ms)
    .lpf(cutoff: 260hz, res: 0.1, type: #ladder)
#main 1bar {
    lead [C6(bend: -36) ~ ~ _  C6 ~ ~ _  C6(pitch: -36semitones) ~ ~ _  C6 ~ ~ _]
}
";
    let samples = render_script_telemetry(script, 3.85);
    let step0_bent_rms = max_rms_in_beat_window(&samples, 0.12, 0.70);
    let step1_base_rms = max_rms_in_beat_window(&samples, 1.12, 1.70);
    let step2_pitched_rms = max_rms_in_beat_window(&samples, 2.12, 2.70);
    let step3_base_rms = max_rms_in_beat_window(&samples, 3.12, 3.70);

    assert!(
        step0_bent_rms > step1_base_rms + 12.0,
        "Step 0 bend: -36 ({step0_bent_rms:.2} dB) must pass 260 Hz 4-pole LPF >= 12 dB louder than unlocked C6 step 1 ({step1_base_rms:.2} dB)"
    );
    assert!(
        step2_pitched_rms > step3_base_rms + 12.0,
        "Step 2 pitch: -36semitones ({step2_pitched_rms:.2} dB) must pass 260 Hz 4-pole LPF >= 12 dB louder than unlocked C6 step 3 ({step3_base_rms:.2} dB)"
    );
}

#[test]
fn test_m38_2_native_sampler_reverse_step_lock_time_flips_and_restores_forward() {
    let _guard = SERIAL_NATIVE_LOCK.lock();

    let wav_name = format!("m38_2_front_pulse_{}.wav", std::process::id());
    let wav_path = uploaded_samples_dir().join(&wav_name);
    write_front_loaded_wav(&wav_path);

    let script = format!(
        "\
bpm: 120
mastering: #raw
automix: false
smp = Sample(\"{wav_name}\", release: 5ms)
smp > out
#main 1bar {{
    smp [C4(reverse: true) ~ ~ _  C4 ~ ~ _  _ _ _ _  _ _ _ _]
}}
"
    );
    let samples = render_script_telemetry(&script, 2.0);
    if let Err(err) = fs::remove_file(&wav_path) {
        eprintln!("Warning cleaning test wav {}: {err}", wav_path.display());
    }

    let step0_early_peak = max_peak_in_beat_window(&samples, 0.06, 0.42);
    let step0_late_peak = max_peak_in_beat_window(&samples, 0.52, 0.85);
    let step1_early_peak = max_peak_in_beat_window(&samples, 1.02, 1.30);
    let step1_late_peak = max_peak_in_beat_window(&samples, 1.42, 1.85);

    assert!(
        step0_late_peak > step0_early_peak + 15.0,
        "Reversed step 0 must place front-loaded pulse at the end of beat 0..1 (early={step0_early_peak:.2} dB, late={step0_late_peak:.2} dB, samples={samples:?})"
    );
    assert!(
        step1_early_peak > step1_late_peak + 15.0,
        "Unlocked step 1 must restore forward playback with pulse at the start of beat 1..2 (early={step1_early_peak:.2} dB, late={step1_late_peak:.2} dB, samples={samples:?})"
    );
}
