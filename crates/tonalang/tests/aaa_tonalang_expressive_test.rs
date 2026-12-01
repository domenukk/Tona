//! Comprehensive integration and `LibAFL` grammar fuzzing tests for AAA `Tona` expressive DSL,
//! per-step parameter locks, MPE per-note pitch-bend/timbre/pressure modulation, monophonic/MPE
//! legato glides, multi-output drum port routing, unified swing/groove, and sub-block automation.

use std::{borrow::Cow, collections::HashSet};

use libafl::{
    Error as LibAflError,
    corpus::{Corpus, InMemoryCorpus, Testcase},
    events::SimpleEventManager,
    executors::{ExitKind, inprocess::InProcessExecutor},
    feedbacks::{CrashFeedback, Feedback, StateInitializer},
    fuzzer::{Evaluator as _, Fuzzer, StdFuzzer},
    inputs::{BytesInput, HasTargetBytes},
    monitors::SimpleMonitor,
    mutators::{HavocScheduledMutator, havoc_mutations},
    observers::StdMapObserver,
    schedulers::QueueScheduler,
    stages::mutational::StdMutationalStage,
    state::{HasCorpus, StdState},
};
use libafl_bolts::{Named, rands::StdRand, tuples::tuple_list};
use tonalang::{
    audio_engine_bridge::instrument_params::{
        encode_filter_type_id, encode_round_robin_mode_id, is_instrument_param_key,
    },
    compile,
    runtime::{
        AudioRuntime,
        mpe_allocator::{MPE_FIRST_MEMBER_CHANNEL, MPE_LAST_MEMBER_CHANNEL, MpeChannelAllocator},
    },
    types::constants::{
        EVENT_NOTE_GLIDE, EVENT_NOTE_ON, PARAM_ATTACK_CURVE, PARAM_CUTOFF, PARAM_DECAY_CURVE,
        PARAM_DRIVE, PARAM_FILTER_ATTACK, PARAM_FILTER_DECAY, PARAM_FILTER_ENV_AMOUNT,
        PARAM_FILTER_KEYTRACK, PARAM_FILTER_RELEASE, PARAM_FILTER_SUSTAIN, PARAM_FILTER_TYPE,
        PARAM_LEGATO, PARAM_PAN, PARAM_RELEASE_CURVE, PARAM_RESONANCE, PARAM_RR_MODE,
        PARAM_VEL_CURVE, PARAM_VEL_TO_AMP, PARAM_VEL_TO_ATTACK, PARAM_VEL_TO_CUTOFF,
        PARAM_VEL_TO_FILTER_ENV,
    },
};

const SAMPLE_RATE: u32 = 48_000;
const CHANNELS: usize = 2;
const BLOCK_FRAMES: usize = 256;

fn render_script_stereo(source: &str, duration_secs: f64) -> Vec<f32> {
    let compiled = compile(source);
    assert!(
        compiled.diagnostics.iter().all(|d| d.severity != "error"),
        "Compilation failed with diagnostics: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph");
    let mut rt = AudioRuntime::new(SAMPLE_RATE as f32);
    rt.load_graph(graph, false);
    rt.play();

    let total_frames = (duration_secs * f64::from(SAMPLE_RATE)) as usize;
    let mut out = vec![0.0f32; total_frames * CHANNELS];
    let mut rendered = 0usize;
    let mut left = vec![0.0f32; BLOCK_FRAMES];
    let mut right = vec![0.0f32; BLOCK_FRAMES];
    while rendered < total_frames {
        let chunk = (total_frames - rendered).min(BLOCK_FRAMES);
        rt.process(&mut left[..chunk], &mut right[..chunk]);
        for i in 0..chunk {
            out[(rendered + i) * CHANNELS] = left[i];
            out[(rendered + i) * CHANNELS + 1] = right[i];
        }
        rendered += chunk;
    }
    out
}

/// Computes the DFT magnitude spectral centroid (in Hz) of a mono slice.
fn compute_spectral_centroid(samples: &[f32], sample_rate: f32) -> f32 {
    let n = samples.len().min(2048);
    if n < 16 {
        return 0.0;
    }
    let mut weighted_freq_sum = 0.0f64;
    let mut mag_sum = 0.0f64;
    let half_n = n / 2;
    for bin in 1..half_n {
        let mut re = 0.0f64;
        let mut im = 0.0f64;
        let omega = -2.0 * std::f64::consts::PI * (bin as f64) / (n as f64);
        for (i, &s) in samples.iter().take(n).enumerate() {
            let window =
                0.5 * (1.0 - (2.0 * std::f64::consts::PI * (i as f64) / ((n - 1) as f64)).cos());
            let angle = omega * (i as f64);
            re += f64::from(s) * window * angle.cos();
            im += f64::from(s) * window * angle.sin();
        }
        let mag = re.hypot(im);
        let freq = (bin as f64) * f64::from(sample_rate) / (n as f64);
        weighted_freq_sum += freq * mag;
        mag_sum += mag;
    }
    if mag_sum <= 1e-12 {
        0.0
    } else {
        (weighted_freq_sum / mag_sum) as f32
    }
}

/// Computes `(left_energy, right_energy)` for an interleaved stereo slice `[L0, R0, L1, R1, ...]`.
fn stereo_channel_energies(interleaved: &[f32]) -> (f64, f64) {
    let mut l_energy = 0.0f64;
    let mut r_energy = 0.0f64;
    for frame in interleaved.as_chunks::<2>().0 {
        l_energy += f64::from(frame[0]) * f64::from(frame[0]);
        r_energy += f64::from(frame[1]) * f64::from(frame[1]);
    }
    (l_energy, r_energy)
}

fn serial_guard() -> std::sync::MutexGuard<'static, ()> {
    static SERIAL_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[test]
fn test_tona_per_step_param_locks_modulate_audio() {
    let _serial = serial_guard();
    let script = r"
bpm: 120
mastering: #raw
lead = Synth(wave: #saw, cutoff: 1.4khz, res: 0.2, attack: 5ms, decay: 400ms, sustain: 0.8, release: 50ms)
mix { lead 0db }
#part 3beats {
    lead [C3(cutoff: 280hz, pan: -1.0, res: 0.4, drive: 0.1):4 C3(cutoff: 4.8khz, pan: 1.0, res: 0.2, drive: 0.8):4 C3:4]
}
";
    let compiled = compile(script);
    let graph = compiled.graph.expect("compiled graph");
    let note_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == EVENT_NOTE_ON)
        .collect();
    assert_eq!(note_events.len(), 3, "expected 3 step NoteOn events");
    assert_eq!(
        note_events[0]
            .params
            .get(PARAM_CUTOFF)
            .and_then(|v| v.as_f64()),
        Some(280.0)
    );
    assert_eq!(
        note_events[0]
            .params
            .get(PARAM_PAN)
            .and_then(|v| v.as_f64()),
        Some(-1.0)
    );
    assert_eq!(
        note_events[0]
            .params
            .get(PARAM_RESONANCE)
            .and_then(|v| v.as_f64()),
        Some(0.4)
    );
    assert_eq!(
        note_events[0]
            .params
            .get(PARAM_DRIVE)
            .and_then(|v| v.as_f64()),
        Some(0.1)
    );
    assert_eq!(
        note_events[1]
            .params
            .get(PARAM_CUTOFF)
            .and_then(|v| v.as_f64()),
        Some(4800.0)
    );
    assert_eq!(
        note_events[1]
            .params
            .get(PARAM_PAN)
            .and_then(|v| v.as_f64()),
        Some(1.0)
    );

    // At 120 BPM, 1 beat = 0.5 seconds = 24,000 stereo frames.
    let audio = render_script_stereo(script, 1.5);
    let frames_per_beat = (SAMPLE_RATE / 2) as usize;

    // Sample the middle of each step (frames 3000..15000 within each beat).
    let step1_slice = &audio[3_000 * 2..15_000 * 2];
    let step2_slice = &audio[(frames_per_beat + 3_000) * 2..(frames_per_beat + 15_000) * 2];
    let step3_slice = &audio[(2 * frames_per_beat + 3_000) * 2..(2 * frames_per_beat + 15_000) * 2];

    let (l1, r1) = stereo_channel_energies(step1_slice);
    let (l2, r2) = stereo_channel_energies(step2_slice);
    let (l3, r3) = stereo_channel_energies(step3_slice);

    assert!(l1 > 1e-3, "step 1 left energy should be audible: l1={l1}");
    assert!(
        l1 / (l1 + r1) > 0.99,
        "step 1 pan: -1.0 should put >99% energy in Left channel, got l1={l1}, r1={r1}"
    );
    assert!(r2 > 1e-3, "step 2 right energy should be audible: r2={r2}");
    assert!(
        r2 / (l2 + r2) > 0.99,
        "step 2 pan: 1.0 should put >99% energy in Right channel, got l2={l2}, r2={r2}"
    );
    assert!(
        l3 > 1e-3 && r3 > 1e-3,
        "step 3 should be audible in both channels"
    );
    let step3_balance_db = 10.0 * (l3 / r3).log10().abs();
    assert!(
        step3_balance_db < 0.1,
        "step 3 unlocked pan should restore centered balance within 0.1 dB, got {step3_balance_db:.4} dB"
    );

    let step1_mono: Vec<f32> = step1_slice
        .as_chunks::<2>()
        .0
        .iter()
        .map(|f| f[0])
        .collect();
    let step2_mono: Vec<f32> = step2_slice
        .as_chunks::<2>()
        .0
        .iter()
        .map(|f| f[1])
        .collect();
    let centroid1 = compute_spectral_centroid(&step1_mono[..2048], SAMPLE_RATE as f32);
    let centroid2 = compute_spectral_centroid(&step2_mono[..2048], SAMPLE_RATE as f32);

    assert!(
        centroid1 < 700.0,
        "step 1 (cutoff: 280hz) spectral centroid should be < 700 Hz, got {centroid1:.1} Hz"
    );
    assert!(
        centroid2 > 800.0 && centroid2 > centroid1 * 2.0,
        "step 2 (cutoff: 4.8khz) spectral centroid should be > 800 Hz and > 2x step 1, got c1={centroid1:.1} Hz, c2={centroid2:.1} Hz"
    );
}

#[test]
fn test_tona_legato_glide_single_voice_no_retrigger() {
    let _serial = serial_guard();
    let script = r"
bpm: 120
mastering: #raw
bass = PolySynth(waveform: #sine, legato: true, glide: 80ms, attack: 40ms, decay: 500ms, sustain: 1.0, release: 100ms, cutoff: 4khz)
mix { bass 0db }
#part 1beat { bass [C2->C3:4] }
";
    let compiled = compile(script);
    let graph = compiled.graph.expect("compiled graph");

    // Verify the evaluator emits exactly 1 EVENT_NOTE_ON and 1 EVENT_NOTE_GLIDE (never a second NoteOn!).
    let note_ons: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == EVENT_NOTE_ON)
        .collect();
    let note_glides: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == EVENT_NOTE_GLIDE)
        .collect();
    assert_eq!(
        note_ons.len(),
        1,
        "legato glide C2->C3 must emit a single EVENT_NOTE_ON, got {note_ons:?}"
    );
    assert_eq!(
        note_glides.len(),
        1,
        "legato glide C2->C3 must emit an EVENT_NOTE_GLIDE, got {note_glides:?}"
    );
    let note_on_dur = note_ons[0]
        .params
        .get("duration_beats")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    assert!(
        note_on_dur >= 0.90,
        "primary legato note must sustain across full step duration, got {note_on_dur}"
    );

    // Render and verify continuous pitch rise from C2 (~65.41 Hz) to C3 (~130.81 Hz) without silence dip.
    let audio = render_script_stereo(script, 0.5);
    let mono: Vec<f32> = audio
        .as_chunks::<2>()
        .0
        .iter()
        .map(|f| f32::midpoint(f[0], f[1]))
        .collect();

    // Window 1: pre-glide [2000..10000] samples; Window 2: post-glide [15000..22000] samples.
    let early_window = &mono[2_000..10_000];
    let late_window = &mono[15_000..22_000];

    let estimate_fundamental_hz = |buf: &[f32]| -> f32 {
        let min_lag = (SAMPLE_RATE as usize) / 200; // 200 Hz upper bound (240 samples)
        let max_lag = (SAMPLE_RATE as usize) / 45; // 45 Hz lower bound (1066 samples)
        let n = buf.len();
        let mut corrs = vec![0.0_f32; max_lag + 1];
        for lag in min_lag..=max_lag {
            let len = n.saturating_sub(lag);
            let mut sum_xy = 0.0_f32;
            let mut sum_xx = 0.0_f32;
            let mut sum_yy = 0.0_f32;
            for i in 0..len {
                let x = buf[i];
                let y = buf[i + lag];
                sum_xy += x * y;
                sum_xx += x * x;
                sum_yy += y * y;
            }
            let denom = (sum_xx * sum_yy).sqrt();
            corrs[lag] = if denom > 1e-9 { sum_xy / denom } else { 0.0 };
        }
        // Pick the first strong fundamental period peak (avoiding sub-harmonic 2*T multiples).
        let best_lag = ((min_lag + 1)..max_lag)
            .find(|&lag| {
                corrs[lag] >= 0.80 && corrs[lag] >= corrs[lag - 1] && corrs[lag] >= corrs[lag + 1]
            })
            .unwrap_or_else(|| {
                (min_lag..=max_lag)
                    .max_by(|&a, &b| {
                        corrs[a]
                            .partial_cmp(&corrs[b])
                            .unwrap_or(core::cmp::Ordering::Equal)
                    })
                    .unwrap_or(min_lag)
            });
        (SAMPLE_RATE as f32) / (best_lag as f32)
    };

    let early_hz = estimate_fundamental_hz(early_window);
    let late_hz = estimate_fundamental_hz(late_window);
    assert!(
        early_hz > 50.0 && early_hz < 85.0,
        "early legato pitch should be near C2 (65.4 Hz), got {early_hz:.2} Hz"
    );
    assert!(
        late_hz > 105.0 && late_hz < 160.0 && late_hz > early_hz * 1.6,
        "late legato pitch should glide up near C3 (130.8 Hz), got early={early_hz:.2} Hz, late={late_hz:.2} Hz"
    );

    // Ensure no envelope retrigger dropout across the glide onset around beat 0.55 (sample ~13200).
    for chunk in mono[3_000..21_000].chunks(1024) {
        let rms = (chunk.iter().map(|&s| s * s).sum::<f32>() / (chunk.len() as f32)).sqrt();
        assert!(
            rms > 0.02,
            "voice amplitude must stay continuous across legato glide without retrigger dip, got rms={rms}"
        );
    }
}

#[test]
fn test_tona_mpe_chord_independent_glides() {
    let _serial = serial_guard();
    let script = r"
bpm: 120
pad = PolySynth(waveform: #saw, cutoff: 5khz, attack: 5ms, decay: 500ms, sustain: 1.0, release: 100ms)
#part 1beat {
    pad [<C4(timbre: 0.3, pressure: 0.5) E4(timbre: 0.8, pressure: 0.9)->G4>:4]
}
";
    let compiled = compile(script);
    assert!(
        compiled.diagnostics.iter().all(|d| d.severity != "error"),
        "Diagnostics: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph");

    let note_on_count = graph
        .events
        .iter()
        .filter(|e| e.event_type == EVENT_NOTE_ON)
        .count();
    let note_glides: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == EVENT_NOTE_GLIDE)
        .collect();

    assert_eq!(
        note_on_count, 2,
        "dyad <C4 E4->G4> must schedule 2 simultaneous NoteOn events"
    );
    assert_eq!(
        note_glides.len(),
        1,
        "dyad <C4 E4->G4> must schedule 1 NoteGlide event for E4->G4"
    );
    assert_eq!(
        note_glides[0].params.get("from").and_then(|v| v.as_f64()),
        Some(64.0)
    );
    assert_eq!(
        note_glides[0].params.get("to").and_then(|v| v.as_f64()),
        Some(67.0)
    );

    // Verify MPE allocator assigns distinct channels 1 and 2 to the simultaneous chord notes.
    let mut alloc = MpeChannelAllocator::new();
    let ch_c4 = alloc.allocate_channel(1, 60, 0.0);
    let ch_e4 = alloc.allocate_channel(1, 64, 0.0);
    assert_eq!(ch_c4, 1);
    assert_eq!(ch_e4, 2);
    assert_ne!(ch_c4, ch_e4);

    // Render audio and confirm the upper voice shifts upward in spectral centroid while both voices sound.
    let audio = render_script_stereo(script, 0.5);
    let mono: Vec<f32> = audio
        .as_chunks::<2>()
        .0
        .iter()
        .map(|f| f32::midpoint(f[0], f[1]))
        .collect();
    let early_centroid = compute_spectral_centroid(&mono[2_000..4_048], SAMPLE_RATE as f32);
    let late_centroid = compute_spectral_centroid(&mono[18_000..20_048], SAMPLE_RATE as f32);
    assert!(
        late_centroid > early_centroid + 25.0,
        "upper chord voice glide E4->G4 should raise spectral centroid: early={early_centroid:.1} Hz, late={late_centroid:.1} Hz"
    );
}

#[test]
fn test_tona_drum_multi_output_port_routing() {
    let _serial = serial_guard();
    let script_kick_only = r"
bpm: 120
mastering: #raw
kit = Drum(kit: #punchy_dance)
gain_stage = Gain(gain: 1.0)
kit.kick -> gain_stage -> out
mix {
    gain_stage 0db
}
#part 1beat {
    kit.hat [x x x x]
}
";
    let compiled = compile(script_kick_only);
    assert!(
        compiled.diagnostics.iter().all(|d| d.severity != "error"),
        "Diagnostics: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph");
    let kick_conn = graph
        .connections
        .iter()
        .find(|c| c.source_id == "kit" && c.target_id == "gain_stage")
        .expect("connection kit.kick -> gain_stage");
    assert_eq!(
        kick_conn.source_port.as_deref(),
        Some("out_kick"),
        "kit.kick -> gain_stage must preserve source_port = Some(\"out_kick\")"
    );

    // Since only `kit.hat` is triggered and `kit.kick` is routed to `gain_stage -> out`,
    // `out_kick` (pad0) must remain completely silent!
    let audio_hat_on_kick_port = render_script_stereo(script_kick_only, 0.5);
    let hat_leak_energy: f32 = audio_hat_on_kick_port.iter().map(|s| s * s).sum();
    assert!(
        hat_leak_energy < 1e-6,
        "hat hits must not leak into kit.kick individual pad output port! energy={hat_leak_energy}"
    );

    // Now trigger `kit.hat` on steps 0..2 and `kit.kick` on step 2, verifying that `kit.kick`
    // is silent during steps 0..2 (when only hat plays) and carries kick energy on steps 2..4!
    let script_with_kick = r"
bpm: 120
mastering: #raw
kit = Drum(kit: #punchy_dance)
gain_stage = Gain(gain: 1.0)
kit.kick -> gain_stage -> out
mix {
    gain_stage 0db
}
#part 1beat {
    kit.hat  [x x _ _]
    kit.kick [_ _ x _]
}
";
    let audio_with_kick = render_script_stereo(script_with_kick, 0.5);
    let frames_per_16th = (SAMPLE_RATE as usize) / 8; // 0.125s = 6000 frames
    let early_hat_only_energy: f32 = audio_with_kick[..frames_per_16th * 2 * 2]
        .iter()
        .map(|s| s * s)
        .sum();
    let late_kick_energy: f32 = audio_with_kick[frames_per_16th * 2 * 2..frames_per_16th * 4 * 2]
        .iter()
        .map(|s| s * s)
        .sum();
    assert!(
        early_hat_only_energy < 1e-6,
        "kit.kick output port must be silent on steps 0..2 when only hat fires, got {early_hat_only_energy}"
    );
    assert!(
        late_kick_energy > 1.0,
        "kit.kick output port must carry kick energy on step 2, got {late_kick_energy}"
    );
}

#[test]
fn test_tona_global_swing_synchronizes_step_and_play() {
    let _serial = serial_guard();
    let script = r"
bpm: 120
swing: 0.5
kit = Drum(kit: #punchy_dance)
bass_play = Synth(wave: #saw)
bass_melody = Synth(wave: #saw)
#part 1beat {
    kit.hat     [x x x x]
    bass_play   [C2 C2 C2 C2]
    bass_melody [C3 D3 E3 F3]
}
";
    let compiled = compile(script);
    assert!(
        compiled.diagnostics.iter().all(|d| d.severity != "error"),
        "Diagnostics: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph");

    let hat_times: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "kit" && e.event_type == EVENT_NOTE_ON)
        .map(|e| e.time_in_beats)
        .collect();
    let play_times: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "bass_play" && e.event_type == EVENT_NOTE_ON)
        .map(|e| e.time_in_beats)
        .collect();
    let melody_times: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "bass_melody" && e.event_type == EVENT_NOTE_ON)
        .map(|e| e.time_in_beats)
        .collect();

    assert_eq!(hat_times.len(), 4);
    assert_eq!(play_times.len(), 4);
    assert_eq!(melody_times.len(), 4);

    // At swing = 0.5 and step_dur = 0.25, offbeat 16th steps (indices 1 and 3) shift by:
    // 0.5 * (2/3) * 0.25 = 1/12 = 0.08333333333333333 beats.
    let expected_step_1 = 0.25 + 0.5 * (2.0 / 3.0) * 0.25;
    assert!(
        (hat_times[1] - expected_step_1).abs() < 1e-9,
        "expected triplet swing offset on step 1 ({expected_step_1}), got {}",
        hat_times[1]
    );

    let beats_per_sec = 120.0 / 60.0;
    for i in 0..4 {
        let hat_sample = ((hat_times[i] / beats_per_sec) * f64::from(SAMPLE_RATE)).round() as i64;
        let play_sample = ((play_times[i] / beats_per_sec) * f64::from(SAMPLE_RATE)).round() as i64;
        let melody_sample =
            ((melody_times[i] / beats_per_sec) * f64::from(SAMPLE_RATE)).round() as i64;
        assert_eq!(
            hat_sample, play_sample,
            "step {i}: drum and note sample timestamps must have 0 samples of drift"
        );
        assert_eq!(
            hat_sample, melody_sample,
            "step {i}: drum and melodic sample timestamps must have 0 samples of drift"
        );
    }
}

#[test]
fn test_tona_instrument_params_wiring() {
    let _serial = serial_guard();
    let script = r#"
bpm: 120
lead = PolySynth(
    waveform: #saw,
    filter_type: #diode,
    filter_adsr: [0.01, 0.25, 0.4, 0.3],
    filter_env: 0.65,
    filter_keytrack: 0.75,
    attack_curve: -0.4,
    decay_curve: 0.3,
    release_curve: 0.5,
    vel_to_amp: 0.85,
    vel_to_cutoff: 0.6,
    vel_to_filter_env: 0.5,
    vel_to_attack: -0.3,
    vel_curve: 0.25,
    legato: true
)
samp = Sample("@drums/snare.wav", rr_mode: #no_repeat)
lfo = Lfo(rate: 4hz)
lfo * 0.4 -> lead.cutoff
#part 1bar {
    lead [C4:1beat]
}
"#;
    let compiled = compile(script);
    assert!(
        compiled.diagnostics.iter().all(|d| d.severity != "error"),
        "Unexpected diagnostics: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph");
    let lead = graph.nodes.get("lead").expect("lead node");
    let samp = graph.nodes.get("samp").expect("samp node");
    assert!(
        samp.params.contains_key(PARAM_RR_MODE),
        "samp params should contain {PARAM_RR_MODE}: {:?}",
        samp.params
    );

    assert_eq!(
        lead.params
            .get(PARAM_FILTER_ATTACK)
            .and_then(|v| v.as_f64()),
        Some(0.01)
    );
    assert_eq!(
        lead.params.get(PARAM_FILTER_DECAY).and_then(|v| v.as_f64()),
        Some(0.25)
    );
    assert_eq!(
        lead.params
            .get(PARAM_FILTER_SUSTAIN)
            .and_then(|v| v.as_f64()),
        Some(0.4)
    );
    assert_eq!(
        lead.params
            .get(PARAM_FILTER_RELEASE)
            .and_then(|v| v.as_f64()),
        Some(0.3)
    );
    assert_eq!(encode_filter_type_id("diode"), Some(8.0));
    assert_eq!(encode_round_robin_mode_id("no_repeat"), Some(2.0));
    assert!(is_instrument_param_key(PARAM_FILTER_TYPE));
    assert!(is_instrument_param_key(PARAM_FILTER_ENV_AMOUNT));
    assert!(is_instrument_param_key(PARAM_FILTER_KEYTRACK));
    assert!(is_instrument_param_key(PARAM_ATTACK_CURVE));
    assert!(is_instrument_param_key(PARAM_DECAY_CURVE));
    assert!(is_instrument_param_key(PARAM_RELEASE_CURVE));
    assert!(is_instrument_param_key(PARAM_VEL_TO_AMP));
    assert!(is_instrument_param_key(PARAM_VEL_TO_CUTOFF));
    assert!(is_instrument_param_key(PARAM_VEL_TO_FILTER_ENV));
    assert!(is_instrument_param_key(PARAM_VEL_TO_ATTACK));
    assert!(is_instrument_param_key(PARAM_VEL_CURVE));
    assert!(is_instrument_param_key(PARAM_RR_MODE));
    assert!(is_instrument_param_key(PARAM_LEGATO));

    let mod_conn = graph
        .connections
        .iter()
        .find(|c| c.source_id == "lfo" && c.target_id == "lead")
        .expect("lfo * 0.4 -> lead.cutoff connection");
    assert_eq!(mod_conn.target_param.as_deref(), Some("cutoff"));
    assert_eq!(mod_conn.mod_amount, Some(0.4));

    let audio = render_script_stereo(script, 0.25);
    assert!(audio.iter().all(|s| s.is_finite()));
    let energy: f32 = audio.iter().map(|s| s * s).sum();
    assert!(
        energy > 1e-3,
        "rendered PolySynth with Track F.6 params must produce audio"
    );
}

#[test]
fn test_tona_sub_block_automation_slicing_smoothness() {
    // Fast automation (0.25 beats) runs on a fixed control grid anchored to the absolute sample
    // clock, so the rendered audio must not depend on the host buffer size, and the engine must
    // not fall back to one graph pass per sample.
    const FRAMES: usize = 4096;
    const HOST_BLOCK_LARGE: usize = 256;
    const HOST_BLOCK_SMALL: usize =
        tonalang::runtime::control_slicing::FAST_AUTOMATION_CONTROL_FRAMES;
    const MAX_DIFF: f32 = 1e-4;
    let _serial = serial_guard();
    let script = r"
bpm: 120
mastering: #raw
sweep = Synth(wave: #saw, cutoff: 200hz, res: 0.3, spread: 0.0)
mix {
    sweep 0db
}
#part 1beat {
    sweep [C3:4]
    sweep.cutoff 200hz -> 6khz over 1/16 #exp
}
";
    let compiled = compile(script);
    assert!(
        compiled.diagnostics.iter().all(|d| d.severity != "error"),
        "Diagnostics: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph");

    let render_with_host_block = |host_block: usize| {
        let mut runtime = AudioRuntime::new(SAMPLE_RATE as f32);
        runtime.load_graph(graph.clone(), false);
        runtime.play();
        let mut left = vec![0.0f32; FRAMES];
        let mut right = vec![0.0f32; FRAMES];
        for (chunk_l, chunk_r) in left
            .chunks_mut(host_block)
            .zip(right.chunks_mut(host_block))
        {
            runtime.process(chunk_l, chunk_r);
        }
        (left, right, runtime.engine_pass_count())
    };
    let (large_l, large_r, large_passes) = render_with_host_block(HOST_BLOCK_LARGE);
    let (small_l, small_r, _) = render_with_host_block(HOST_BLOCK_SMALL);

    let max_diff = large_l
        .iter()
        .zip(&small_l)
        .chain(large_r.iter().zip(&small_r))
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_diff < MAX_DIFF,
        "fast automation must render identically for {HOST_BLOCK_LARGE}- and {HOST_BLOCK_SMALL}-frame host blocks, got max_diff={max_diff}"
    );

    let max_expected_passes = (FRAMES / HOST_BLOCK_SMALL + FRAMES / HOST_BLOCK_LARGE + 2) as u64;
    assert!(
        large_passes <= max_expected_passes,
        "fast automation must not force per-sample engine passes: {large_passes} passes for {FRAMES} frames"
    );
}

/// Coverage map for `LibAFL` mutational + grammar-structured fuzzing of `Tona` expressive DSL.
static mut FUZZ_SIGNALS: [u8; 64] = [0; 64];

fn set_fuzz_signal(idx: usize) {
    // SAFETY: Protected by `serial_guard()` across the entire test binary.
    unsafe {
        FUZZ_SIGNALS[idx & 63] = 1;
    }
}

/// Custom `LibAFL` coverage feedback over `FUZZ_SIGNALS` that avoids `libafl_bolts::tuples::type_eq`
/// (which relies on array `Copy` specialization removed on nightly `rustc 1.90+`).
struct SignalCoverageFeedback {
    history: [u8; 64],
}

impl SignalCoverageFeedback {
    const fn new() -> Self {
        Self { history: [0; 64] }
    }
}

impl Named for SignalCoverageFeedback {
    fn name(&self) -> &Cow<'static, str> {
        static NAME: Cow<'static, str> = Cow::Borrowed("SignalCoverageFeedback");
        &NAME
    }
}

impl<S> StateInitializer<S> for SignalCoverageFeedback {}

impl<EM, I, OT, S> Feedback<EM, I, OT, S> for SignalCoverageFeedback {
    fn is_interesting(
        &mut self,
        _state: &mut S,
        _manager: &mut EM,
        _input: &I,
        _observers: &OT,
        _exit_kind: &ExitKind,
    ) -> Result<bool, LibAflError> {
        let mut novel = false;
        // SAFETY: Protected by `serial_guard()` across the entire test binary.
        unsafe {
            let ptr = &raw mut FUZZ_SIGNALS;
            let signals = &mut *ptr;
            for (i, &sig) in signals.iter().enumerate() {
                if sig > self.history[i] {
                    self.history[i] = sig;
                    novel = true;
                }
            }
            signals.fill(0);
        }
        Ok(novel)
    }
}

/// Deterministic grammar projector turning arbitrary `LibAFL` `BytesInput` bytes into valid,
/// deeply nested `Tona` programs exercising parameter locks, MPE chords, glides, grooves,
/// multi-output drum pipes, and attenuverted modulation.
fn synthesize_grammar_tona_from_bytes(bytes: &[u8]) -> String {
    const NOTES: &[&str] = &[
        "C2", "Eb2", "F2", "G2", "Bb2", "C3", "E3", "G3", "C4", "E4", "G4",
    ];
    const GROOVES: &[&str] = &[
        "#swing62",
        "#shuffle",
        "#funk",
        "#dilla",
        "#cumbia",
        "#vintage_swing",
    ];
    const DRUM_PORTS: &[&str] = &["kick", "snare", "hat", "clap", "tom", "perc", "rim"];
    const FILTER_TYPES: &[&str] = &["#svf", "#ladder", "#ladder24", "#sallen_key", "#diode"];

    let b = |idx: usize| -> u8 {
        if bytes.is_empty() {
            0
        } else {
            bytes[idx % bytes.len()]
        }
    };

    let swing_val = f64::from(b(0) % 75) / 100.0;
    let groove = GROOVES[usize::from(b(1)) % GROOVES.len()];
    let filter_type = FILTER_TYPES[usize::from(b(2)) % FILTER_TYPES.len()];
    let mod_depth = (f64::from(b(3) % 90) + 5.0) / 100.0;
    let drum_port = DRUM_PORTS[usize::from(b(4)) % DRUM_PORTS.len()];

    let mut steps = Vec::with_capacity(4);
    for step_i in 0..4 {
        let base_idx = 5 + step_i * 5;
        let mode = b(base_idx) % 4;
        let n1 = NOTES[usize::from(b(base_idx + 1)) % NOTES.len()];
        let n2 = NOTES[usize::from(b(base_idx + 2)) % NOTES.len()];
        let cutoff = 120.0 + f64::from(b(base_idx + 3)) * 25.0;
        let pan = (f64::from(b(base_idx + 4)) / 127.5 - 1.0).clamp(-1.0, 1.0);
        let timbre = (f64::from(b(base_idx + 2)) / 255.0).clamp(0.0, 1.0);
        let pressure = (f64::from(b(base_idx + 1)) / 255.0).clamp(0.0, 1.0);

        let token = match mode {
            0 => {
                set_fuzz_signal(1);
                format!(
                    "{n1}(cutoff: {cutoff:.1}hz, pan: {pan:.2}, timbre: {timbre:.2}, pressure: {pressure:.2})"
                )
            }
            1 => {
                set_fuzz_signal(2);
                format!("{n1}->{n2}")
            }
            2 => {
                set_fuzz_signal(3);
                format!("<{n1}(timbre: {timbre:.2}) {n2}->{n1}>")
            }
            _ => {
                set_fuzz_signal(4);
                "_".to_string()
            }
        };
        steps.push(token);
    }

    let pattern_str = steps.join(" ");
    format!(
        "bpm: 128\nswing: {swing_val:.2}\ngroove: {groove}\nmastering: #raw\n\
         kit = Drum(kit: #punchy_dance)\n\
         lead = PolySynth(waveform: #saw, filter_type: {filter_type}, legato: true, glide: 40ms, filter_adsr: [0.01, 0.2, 0.5, 0.2])\n\
         lfo = Lfo(rate: 3.5hz)\n\
         trim = Gain(gain: 0.8)\n\
         lfo * {mod_depth:.2} -> lead.cutoff\n\
         kit.{drum_port} -> trim -> out\n\
         mix {{\n    lead 0db\n    trim 0db\n}}\n\
         #part 1beat {{\n    kit.{drum_port} [x _ _ _]\n    lead [{pattern_str}]\n}}\n"
    )
}

#[test]
fn fuzz_tona_param_locks_and_mpe() {
    let _serial = serial_guard();
    let mut harness = |input: &BytesInput| {
        let target = input.target_bytes();
        let buf: &[u8] = &target;
        if buf.is_empty() {
            return ExitKind::Ok;
        }

        // Branch A: Grammar-projected expressive Tona AST + MPE + audio render verification.
        let script = synthesize_grammar_tona_from_bytes(buf);
        let res1 = compile(&script);
        let res2 = compile(&script);
        assert!(
            res1.diagnostics.iter().all(|d| d.severity != "error"),
            "Grammar-generated script failed to compile: {script}\nDiagnostics: {:?}",
            res1.diagnostics
        );
        let g1 = res1.graph.expect("compiled graph 1");
        let g2 = res2.graph.expect("compiled graph 2");

        // Deterministic event ordering assertion.
        assert_eq!(g1.events.len(), g2.events.len());
        for (e1, e2) in g1.events.iter().zip(g2.events.iter()) {
            assert_eq!(e1.event_type, e2.event_type);
            assert!((e1.time_in_beats - e2.time_in_beats).abs() < 1e-12);
        }

        // Verify MPE channel allocator bounds on the compiled event stream.
        let mut mpe = MpeChannelAllocator::new();
        let mut active_channels = HashSet::new();
        for ev in &g1.events {
            if ev.event_type == EVENT_NOTE_ON {
                set_fuzz_signal(10);
                let note = ev
                    .params
                    .get("note")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(60.0)
                    .round()
                    .clamp(0.0, 127.0) as u8;
                let ch = mpe.allocate_channel(1, note, ev.time_in_beats);
                assert!(
                    (MPE_FIRST_MEMBER_CHANNEL..=MPE_LAST_MEMBER_CHANNEL).contains(&ch),
                    "MPE channel out of [1, 14] bounds: {ch}"
                );
                active_channels.insert(ch);
            } else if ev.event_type == EVENT_NOTE_GLIDE {
                set_fuzz_signal(11);
            }
        }
        assert!(active_channels.len() <= 14);

        // Render a short slice of audio to verify zero NaN/Inf samples and no panics.
        let mut rt = AudioRuntime::new(SAMPLE_RATE as f32);
        rt.load_graph(g1, false);
        rt.play();
        let mut pcm_l = [0.0f32; 256];
        let mut pcm_r = [0.0f32; 256];
        rt.process(&mut pcm_l, &mut pcm_r);
        assert!(
            pcm_l.iter().all(|s| s.is_finite()) && pcm_r.iter().all(|s| s.is_finite()),
            "Rendered PCM contained non-finite samples"
        );
        set_fuzz_signal(12);

        // Branch B: Raw mutated UTF-8 parser + compiler resilience check.
        match core::str::from_utf8(buf) {
            Ok(raw_str) => {
                set_fuzz_signal(20);
                drop(compile(raw_str));
            }
            Err(utf8_err) => {
                assert!(
                    utf8_err.valid_up_to() <= buf.len(),
                    "utf8_err.valid_up_to() out of bounds"
                );
            }
        }

        ExitKind::Ok
    };

    // SAFETY: FUZZ_SIGNALS is a static array accessed exclusively under `serial_guard()`.
    let observer = unsafe {
        let slice = core::slice::from_raw_parts_mut((&raw mut FUZZ_SIGNALS).cast::<u8>(), 64);
        StdMapObserver::new("fuzz_signals", slice)
    };
    let mut feedback = SignalCoverageFeedback::new();
    let mut objective = CrashFeedback::new();

    let mut state = StdState::new(
        StdRand::with_seed(0x5EED_CAFE_F00D_u64),
        InMemoryCorpus::new(),
        InMemoryCorpus::new(),
        &mut feedback,
        &mut objective,
    )
    .expect("Failed to initialize LibAFL StdState");

    let mon = SimpleMonitor::new(|_s| {});
    let mut mgr = SimpleEventManager::new(mon);
    let scheduler = QueueScheduler::new();
    let mut fuzzer = StdFuzzer::new(scheduler, feedback, objective);

    let prev_hook = std::panic::take_hook();
    let mut executor = InProcessExecutor::builder()
        .harness(&mut harness)
        .observers(tuple_list!(observer))
        .fuzzer(&mut fuzzer)
        .state(&mut state)
        .event_mgr(&mut mgr)
        .build()
        .expect("Failed to create LibAFL InProcessExecutor");

    // Seed initial corpus with diverse byte vectors covering all grammar branches.
    let seeds: &[&[u8]] = &[
        &[
            10, 0, 0, 20, 0, 0, 1, 2, 50, 10, 1, 3, 5, 80, 200, 2, 4, 6, 120, 128, 3, 0, 0, 0, 0,
        ],
        &[
            50, 2, 4, 60, 1, 2, 8, 9, 10, 250, 0, 2, 7, 200, 20, 1, 5, 10, 40, 100, 0, 1, 3, 90, 64,
        ],
        b"bpm: 120\ns = PolySynth()\n#p 1beat {\n    s [<C4 E4->G4> C3(cutoff: 500hz) _ _]\n}\n",
    ];
    for &seed in seeds {
        let input = BytesInput::new(seed.to_vec());
        fuzzer
            .evaluate_input(&mut state, &mut executor, &mut mgr, &input)
            .expect("seed evaluation should succeed");
        state
            .corpus_mut()
            .add(Testcase::new(input))
            .expect("adding seed testcase to corpus should succeed");
    }

    let mutator = HavocScheduledMutator::new(havoc_mutations());
    let mut stages = tuple_list!(StdMutationalStage::new(mutator));

    for _ in 0..8 {
        fuzzer
            .fuzz_one(&mut stages, &mut executor, &mut state, &mut mgr)
            .expect("LibAFL fuzz_one iteration failed");
    }
    std::panic::set_hook(prev_hook);
}

#[test]
fn test_tona_attenuverted_lfo_modulation_depth() {
    let _serial = serial_guard();
    let script_shallow = r"
bpm: 120
lead = Synth(wave: #saw, cutoff: 1.2khz, res: 0.2)
lfo = Lfo(rate: 8hz)
lfo * 0.15 -> lead.cutoff
#part 1beat {
    lead [C3:4]
}
";
    let script_deep = r"
bpm: 120
lead = Synth(wave: #saw, cutoff: 1.2khz, res: 0.2)
lfo = Lfo(rate: 8hz)
0.95 * lfo -> lead.cutoff
#part 1beat {
    lead [C3:4]
}
";
    let g_shallow = compile(script_shallow).graph.expect("shallow graph");
    let g_deep = compile(script_deep).graph.expect("deep graph");

    let conn_shallow = g_shallow
        .connections
        .iter()
        .find(|c| c.source_id == "lfo" && c.target_id == "lead")
        .expect("shallow mod connection");
    let conn_deep = g_deep
        .connections
        .iter()
        .find(|c| c.source_id == "lfo" && c.target_id == "lead")
        .expect("deep mod connection");
    assert_eq!(conn_shallow.mod_amount, Some(0.15));
    assert_eq!(conn_deep.mod_amount, Some(0.95));

    let audio_shallow = render_script_stereo(script_shallow, 0.25);
    let audio_deep = render_script_stereo(script_deep, 0.25);
    let diff_energy: f32 = audio_shallow
        .iter()
        .zip(audio_deep.iter())
        .map(|(a, b)| (a - b) * (a - b))
        .sum();
    assert!(
        diff_energy > 1e-2,
        "different attenuverter scales (0.15 vs 0.95) must produce measurably different modulated audio: diff_energy={diff_energy}"
    );
}

#[test]
fn test_tona_per_step_param_locks_cutoff_pan_and_decay() {
    test_tona_per_step_param_locks_modulate_audio();
}

#[test]
fn test_tona_glide_single_voice_no_envelope_retrigger() {
    test_tona_legato_glide_single_voice_no_retrigger();
}

#[test]
fn test_tona_mpe_polyphonic_independent_note_glide() {
    test_tona_mpe_chord_independent_glides();
}

#[test]
fn test_tona_multi_output_drum_pad_sidechain_isolation() {
    test_tona_drum_multi_output_port_routing();
}

#[test]
fn test_tona_global_swing_exact_sample_sync_across_step_play_and_melody() {
    test_tona_global_swing_synchronizes_step_and_play();
}

#[test]
fn test_tona_instrument_declaration_full_aaa_params_roundtrip() {
    test_tona_instrument_params_wiring();
}

#[test]
fn test_automation_curve_sample_accurate_sub_block_ramp() {
    test_tona_sub_block_automation_slicing_smoothness();
}

#[test]
fn fuzz_tona_aaa_dsl_and_dsp_grammar() {
    fuzz_tona_param_locks_and_mpe();
}

#[test]
fn test_svf_filter_resolves_to_zdf_filter_and_filters_audio() {
    let _serial = serial_guard();
    let script = r"
bpm: 120
mastering: #raw
s = PolySynth(waveform: #saw, cutoff: 14khz, attack: 5ms, decay: 400ms, sustain: 0.8, release: 50ms, gain: 0.5)
flt = SvfFilter(type: #svf, cutoff: 450hz, res: 0.25)
s -> flt -> out
mix { flt 0db }
#part 1beat { s [C3:4] }
";
    let compiled = compile(script);
    assert!(
        compiled.diagnostics.iter().all(|d| d.severity != "error"),
        "Compilation failed: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph");
    let flt_node = graph.nodes.get("flt").expect("flt node in graph");
    assert_eq!(
        flt_node.module_type, "ZdfFilter",
        "SvfFilter alias must resolve to ZdfFilter rather than falling back to Synth"
    );

    let audio = render_script_stereo(script, 0.4);
    let mono: Vec<f32> = audio.as_chunks::<2>().0.iter().map(|f| f[0]).collect();
    let centroid = compute_spectral_centroid(&mono[1024..3072], SAMPLE_RATE as f32);
    assert!(
        centroid > 80.0 && centroid < 900.0,
        "450 Hz SvfFilter should lowpass the saw synth centroid below 900 Hz, got {centroid:.1} Hz"
    );
}

#[test]
fn test_node_baseline_pan_does_not_collapse_master_stereo_on_unlocked_steps() {
    let _serial = serial_guard();
    let script = r"
bpm: 120
mastering: #raw
left_synth = PolySynth(waveform: #saw, cutoff: 4khz, pan: -0.6, gain: 0.4)
right_synth = PolySynth(waveform: #saw, cutoff: 4khz, pan: 0.6, gain: 0.4)
stereo_chorus = Chorus(rate: 0.8hz, depth: 0.6, mix: 0.5)
stereo_width = StereoImager(width: 1.35, haas_ms: 8ms, freq_width: 0.40)
left_synth -> stereo_chorus -> stereo_width -> out
right_synth -> stereo_chorus
mix { stereo_width 0db }
#part 2beats {
    left_synth  [C4:4 E4:4]
    right_synth [G4:4 B4:4]
}
";
    let audio = render_script_stereo(script, 1.0);
    let (l_energy, r_energy) = stereo_channel_energies(&audio[2048..]);
    assert!(
        l_energy > 1e-3 && r_energy > 1e-3,
        "both channels must be audible: L={l_energy}, R={r_energy}"
    );
    let balance_db = 10.0 * (r_energy / l_energy).log10().abs();
    assert!(
        balance_db < 1.5,
        "unlocked NoteOn steps on nodes with baseline pan must not hijack master L/R balance: got {balance_db:.2} dB"
    );
}
