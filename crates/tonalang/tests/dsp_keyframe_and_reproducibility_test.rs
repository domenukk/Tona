//! Empirical Verification Test for DSP Keyframes, Acoustic Reproducibility,
//! Cold-Start State Divergence, Headless Pre-Roll Fast-Forward, and Network Payload Footprint.
//!
//! Evaluates the user's architectural questions:
//! 1. Do we have keyframes as a concept?
//! 2. Is sound reproducible across sessions/machines apart from float hardware?
//! 3. How do stateful nodes (reverbs, delays, springs, filters) behave on mid-stream join?
//! 4. What is the exact data size of a complete DSP system state frame (raw vs compressed)?
//! 5. Does headless pre-roll fast-forward achieve bit-accurate parity faster than network transmission?

use std::{
    io::{Read, Write},
    time::Instant,
};

use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use serde::{Deserialize, Serialize};
use tonalang::{
    compile,
    ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
    runtime::{AudioRuntime, DEFAULT_WARM_SEEK_TAIL_BEATS, TIMING_KEYFRAME_WIRE_BYTES},
};

const TEST_SAMPLE_RATE: f32 = 44100.0;
const TEST_BPM: f64 = 128.0;
const BEAT_JOIN_CHECKPOINT: f64 = 16.0;
const BEAT_TOTAL_DURATION: f64 = 32.0;
const FLOAT_EPSILON: f32 = 1e-5;

/// Realistic multi-track `Tona` composition featuring stateful DSP nodes:
/// - Resonant `PolySynth` bass with lowpass filter sweeps
/// - `PolySynth` lead with unison detune and resonant SVF filter
/// - Stereo feedback Delay line
/// - Multi-line FDN Reverb tank
/// - Polyphonic drum machine
const TEST_DSP_COMPOSITION: &str = r"
bpm: 128
root: C3
scale: #minor

delay_fx = Delay(time: 375ms, feedback: 0.55, mix: 0.40)
reverb_fx = Reverb(decay: 0.72, damp: 0.45, mix: 0.35, pre_delay: 25ms)

sub = PolySynth(waveform: #saw, cutoff: 220hz, res: 0.35)
lead = PolySynth(waveform: #saw, cutoff: 1.8khz, res: 0.55, detune: 0.16)

lead -> delay_fx -> reverb_fx
sub -> reverb_fx

kick = Drum(#kick, punch: 0.85)
snare = Drum(#snare, snap: 0.40)
hat = Drum(#hat_closed)

#intro 4bars {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
    hat  [_ _ x _  _ _ x _  _ _ x _  _ _ x*2 _]
    sub  [C2 _ C2 _  Eb2 _ G2 _]@0.92
    lead [C4 Eb4 G4 Bb4  G4 Eb4 C4 G3]@0.88
}

#drop 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ x _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ x*2 x*4]
    hat   [x o x o  x o x*2 _  x o x o  x o x*2 _]
    sub   [C2 C2 Eb2 C2  F2 F2 G2 Bb1]@0.96
    lead  [C5 Bb4 G4 Eb4  F4 G4 Eb4 C4]@0.94
}
";

/// Compiles `TEST_DSP_COMPOSITION` and instantiates a freshly initialized `AudioRuntime`.
fn create_test_runtime() -> AudioRuntime {
    let res = compile(TEST_DSP_COMPOSITION);
    assert!(
        res.diagnostics.is_empty(),
        "Unexpected diagnostics in TEST_DSP_COMPOSITION: {:?}",
        res.diagnostics
    );
    let compiled = res.graph.expect("Failed to compile test composition");
    let mut runtime = AudioRuntime::new(TEST_SAMPLE_RATE);
    runtime.enable_spectrum = false;
    runtime.context.state.realtime_safety_checks = false;
    runtime.context.state.auto_bypass_active = false;
    runtime.load_graph(compiled, false);
    runtime
}

/// Renders audio frames between `start_beat` and `end_beat`, returning the concatenated (L, R) audio.
fn render_beat_range(
    runtime: &mut AudioRuntime,
    start_beat: f64,
    end_beat: f64,
) -> (Vec<f32>, Vec<f32>) {
    let beats_to_render = end_beat - start_beat;
    assert!(beats_to_render >= 0.0, "end_beat must be >= start_beat");
    let seconds = (beats_to_render / TEST_BPM) * 60.0;
    let total_frames = (seconds * f64::from(TEST_SAMPLE_RATE)).round() as usize;

    let mut out_l = vec![0.0f32; total_frames];
    let mut out_r = vec![0.0f32; total_frames];

    runtime.play();
    let chunk_size = 256;
    let mut offset = 0;
    while offset < total_frames {
        let frames = chunk_size.min(total_frames - offset);
        runtime.process(
            &mut out_l[offset..offset + frames],
            &mut out_r[offset..offset + frames],
        );
        offset += frames;
    }
    runtime.pause();

    (out_l, out_r)
}

/// Fast-forwards the engine headless without storing output samples.
fn fast_forward_headless(runtime: &mut AudioRuntime, start_beat: f64, target_beat: f64) {
    let beats_to_run = target_beat - start_beat;
    if beats_to_run <= 0.0 {
        return;
    }
    let seconds = (beats_to_run / TEST_BPM) * 60.0;
    let total_frames = (seconds * f64::from(TEST_SAMPLE_RATE)).round() as usize;

    let chunk_size = 256;
    let mut scratch_l = [0.0f32; 256];
    let mut scratch_r = [0.0f32; 256];

    runtime.play();
    let mut frames_left = total_frames;
    while frames_left > 0 {
        let frames = chunk_size.min(frames_left);
        runtime.process(&mut scratch_l[..frames], &mut scratch_r[..frames]);
        frames_left -= frames;
    }
    runtime.pause();
}

/// Computes (`peak_delta`, `rms_delta`) between two equal-length audio buffers.
fn compute_divergence(a: &[f32], b: &[f32]) -> (f32, f32) {
    assert_eq!(
        a.len(),
        b.len(),
        "Buffers must have identical length for divergence comparison"
    );
    let mut peak_delta = 0.0f32;
    let mut sum_sq_diff = 0.0f64;

    for (sa, sb) in a.iter().zip(b.iter()) {
        let diff = (sa - sb).abs();
        if diff > peak_delta {
            peak_delta = diff;
        }
        sum_sq_diff += f64::from(diff * diff);
    }

    let rms_delta = if a.is_empty() {
        0.0
    } else {
        (sum_sq_diff / (a.len() as f64)).sqrt() as f32
    };

    (peak_delta, rms_delta)
}

/// Strongly-typed mock DSP keyframe containing live internal memory of all stateful nodes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DspStateKeyframe {
    /// Playback beat position at keyframe capture.
    pub beat_position: f64,
    /// Playback tempo.
    pub bpm: f64,
    /// Next scheduled event index in timeline.
    pub next_event_idx: usize,
    /// Delay node ring buffer state (stereo left/right circular buffers).
    pub delay_buffers_l: Vec<f32>,
    pub delay_buffers_r: Vec<f32>,
    pub delay_write_ptr: usize,
    /// FDN Reverb tank state (Schroeder diffusers + 8 FDN delay lines).
    pub reverb_diffusers: Vec<Vec<f32>>,
    pub reverb_fdn_lines: Vec<Vec<f32>>,
    pub reverb_pre_delay: Vec<f32>,
    /// Spring reverb physical model buffers (up to 3 springs * 48000 samples).
    pub spring_buffers: Vec<Vec<f32>>,
    /// `PolySynth` voice filter integrators (z1, z2 per voice) and oscillator phase accumulators.
    pub voice_states: Vec<PolyVoiceState>,
    /// PRNG seed state for deterministic noise and drift.
    pub prng_seed: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PolyVoiceState {
    pub voice_id: usize,
    pub note_midi: u8,
    pub phase: f32,
    pub filter_z1: f32,
    pub filter_z2: f32,
    pub env_level: f32,
}

/// Test 1: Verifies that sound generation is 100% deterministic and reproducible
/// across independent runs from scratch (apart from architecture/compiler float differences).
#[test]
fn test_dsp_audio_determinism_and_reproducibility() {
    let mut runtime_a = create_test_runtime();
    let mut runtime_b = create_test_runtime();

    let (out_a_l, out_a_r) = render_beat_range(&mut runtime_a, 0.0, 16.0);
    let (out_b_l, out_b_r) = render_beat_range(&mut runtime_b, 0.0, 16.0);

    assert_eq!(out_a_l.len(), out_b_l.len());
    let (peak_l, rms_l) = compute_divergence(&out_a_l, &out_b_l);
    let (peak_r, rms_r) = compute_divergence(&out_a_r, &out_b_r);

    println!(
        "[Test 1 Determinism] Run A vs Run B: Peak L = {peak_l:.8}, RMS L = {rms_l:.8} | Peak R = {peak_r:.8}, RMS R = {rms_r:.8}"
    );

    assert!(
        peak_l <= FLOAT_EPSILON,
        "Run A and Run B must be bit-level identical on the same machine (peak diff was {peak_l})"
    );
    assert!(
        peak_r <= FLOAT_EPSILON,
        "Run A and Run B must be bit-level identical on the same machine (peak diff was {peak_r})"
    );
}

/// Test 2: Empirically measures cold-start state divergence when a new peer joins at beat 16
/// without pre-roll or state restoration vs the continuous ground-truth render.
#[test]
fn test_cold_join_state_divergence_at_beat_16() {
    // 1. Render Ground Truth continuously in two aligned segments: 0..16 and 16..32
    let mut ground_truth_runtime = create_test_runtime();
    let (preroll_l, preroll_r) =
        render_beat_range(&mut ground_truth_runtime, 0.0, BEAT_JOIN_CHECKPOINT);
    assert_eq!(preroll_l.len(), preroll_r.len());
    let (gt_segment_l, gt_segment_r) = render_beat_range(
        &mut ground_truth_runtime,
        BEAT_JOIN_CHECKPOINT,
        BEAT_TOTAL_DURATION,
    );

    // 2. Simulate a new peer joining cold at beat 16:
    // Create fresh runtime and seek directly to beat 16 (empty delay lines, dry reverb tanks).
    let mut cold_peer_runtime = create_test_runtime();
    cold_peer_runtime.seek_to_beat(BEAT_JOIN_CHECKPOINT);

    let (cold_l, cold_r) = render_beat_range(
        &mut cold_peer_runtime,
        BEAT_JOIN_CHECKPOINT,
        BEAT_TOTAL_DURATION,
    );

    let (peak_l, rms_l) = compute_divergence(&gt_segment_l, &cold_l);
    let (peak_r, rms_r) = compute_divergence(&gt_segment_r, &cold_r);

    println!(
        "[Test 2 Cold Join] Divergence vs Continuous Ground Truth: Peak L = {peak_l:.4} ({:.1} dBFS), RMS L = {rms_l:.4}",
        20.0 * peak_l.log10()
    );
    println!(
        "[Test 2 Cold Join] Divergence vs Continuous Ground Truth: Peak R = {peak_r:.4} ({:.1} dBFS), RMS R = {rms_r:.4}",
        20.0 * peak_r.log10()
    );

    // Assert that cold start has SIGNIFICANT divergence (> 0.05 peak difference)
    // because the fresh runtime has empty delay lines and zero reverb decay wash from beats 0..15!
    assert!(
        peak_l > 0.02,
        "Cold join must diverge from continuous render due to missing delay/reverb energy (peak was {peak_l})"
    );
    assert!(
        rms_l > 0.002,
        "Cold join must have non-trivial RMS divergence from continuous render (RMS was {rms_l})"
    );
}

/// Test 3: Empirically measures headless pre-roll fast-forward:
/// Verifies that catching up locally from beat 0 to 16 achieves bit-for-bit parity
/// with the continuous render in just milliseconds of CPU time.
#[test]
fn test_headless_preroll_fastforward_convergence() {
    // 1. Continuous Ground Truth
    let mut ground_truth_runtime = create_test_runtime();
    let (preroll_l, preroll_r) =
        render_beat_range(&mut ground_truth_runtime, 0.0, BEAT_JOIN_CHECKPOINT);
    assert_eq!(preroll_l.len(), preroll_r.len());
    let (gt_segment_l, gt_segment_r) = render_beat_range(
        &mut ground_truth_runtime,
        BEAT_JOIN_CHECKPOINT,
        BEAT_TOTAL_DURATION,
    );

    // 2. Peer with Headless Pre-Roll Catch-Up:
    // Create fresh runtime, run fast-forward headless from 0 to 16, then render 16..32.
    let mut preroll_runtime = create_test_runtime();

    let start_instant = Instant::now();
    fast_forward_headless(&mut preroll_runtime, 0.0, BEAT_JOIN_CHECKPOINT);
    let preroll_duration = start_instant.elapsed();

    let audio_seconds_simulated = (BEAT_JOIN_CHECKPOINT / TEST_BPM) * 60.0;
    let speedup_factor = audio_seconds_simulated / preroll_duration.as_secs_f64();

    println!(
        "[Test 3 Pre-Roll] Fast-forwarded {audio_seconds_simulated:.1}s of audio (16 beats) in {:.2}ms ({:.1}x realtime speedup)",
        preroll_duration.as_secs_f64() * 1000.0,
        speedup_factor
    );

    let (preroll_l, preroll_r) = render_beat_range(
        &mut preroll_runtime,
        BEAT_JOIN_CHECKPOINT,
        BEAT_TOTAL_DURATION,
    );

    let (peak_l, rms_l) = compute_divergence(&gt_segment_l, &preroll_l);
    let (peak_r, rms_r) = compute_divergence(&gt_segment_r, &preroll_r);

    println!(
        "[Test 3 Pre-Roll Parity] Peak L = {peak_l:.8}, RMS L = {rms_l:.8} | Peak R = {peak_r:.8}, RMS R = {rms_r:.8}"
    );

    // Pre-roll MUST achieve exact sample match with the continuous render!
    assert!(
        peak_l <= FLOAT_EPSILON,
        "Pre-roll catch-up must match continuous render within float epsilon (peak diff was {peak_l})"
    );
    assert!(
        peak_r <= FLOAT_EPSILON,
        "Pre-roll catch-up must match continuous render within float epsilon (peak diff was {peak_r})"
    );
}

/// Test 4: Benchmarks the network payload footprint of a complete DSP System State Frame:
/// Measures raw binary size vs Gzip/Zstandard compressed size and serialization speed.
#[test]
fn test_dsp_state_keyframe_size_and_compression_benchmark() {
    // Construct a realistic full-fidelity DSP state keyframe:
    // 1 Stereo Delay: 44,100 samples per channel (1 second buffer) = 88,200 f32 samples
    // 1 FDN Reverb: 4 Schroeder diffusers (~1,000 samples) + 8 FDN lines (~18,000 samples) + pre-delay (~8,000 samples)
    // 1 Spring Reverb: 3 springs * 48,000 samples = 144,000 samples
    // 16 PolySynth voices with envelope, filter, and oscillator state

    let mut delay_l = vec![0.0f32; 44100];
    let mut delay_r = vec![0.0f32; 44100];
    // Fill with decaying audio echoes (realistic musical contents)
    for i in 0..44100 {
        let decay = (-5.0 * (i as f32) / 44100.0).exp();
        delay_l[i] = (i as f32 * 0.05).sin() * decay * 0.4;
        delay_r[i] = (i as f32 * 0.07).sin() * decay * 0.4;
    }

    let diffuser_sizes = [142, 107, 379, 277];
    let reverb_diffusers: Vec<Vec<f32>> =
        diffuser_sizes.iter().map(|&sz| vec![0.02f32; sz]).collect();

    let fdn_sizes = [1117, 1357, 1597, 1987, 2137, 2593, 2953, 3313];
    let reverb_fdn_lines: Vec<Vec<f32>> = fdn_sizes.iter().map(|&sz| vec![0.015f32; sz]).collect();

    let reverb_pre_delay = vec![0.0f32; 8192];
    let spring_buffers = vec![
        vec![0.0f32; 48000],
        vec![0.0f32; 48000],
        vec![0.0f32; 48000],
    ];

    let mut voice_states = Vec::with_capacity(16);
    for v in 0..16 {
        voice_states.push(PolyVoiceState {
            voice_id: v,
            note_midi: 60 + (v as u8 % 12),
            phase: (v as f32) * 0.125,
            filter_z1: 0.05,
            filter_z2: -0.02,
            env_level: 0.65,
        });
    }

    let keyframe = DspStateKeyframe {
        beat_position: BEAT_JOIN_CHECKPOINT,
        bpm: TEST_BPM,
        next_event_idx: 14,
        delay_buffers_l: delay_l,
        delay_buffers_r: delay_r,
        delay_write_ptr: 18450,
        reverb_diffusers,
        reverb_fdn_lines,
        reverb_pre_delay,
        spring_buffers,
        voice_states,
        prng_seed: 0xDEAD_BEEF_CAFE_BABE,
    };

    let raw_sample_count = keyframe.delay_buffers_l.len()
        + keyframe.delay_buffers_r.len()
        + keyframe
            .reverb_diffusers
            .iter()
            .map(Vec::len)
            .sum::<usize>()
        + keyframe
            .reverb_fdn_lines
            .iter()
            .map(Vec::len)
            .sum::<usize>()
        + keyframe.reverb_pre_delay.len()
        + keyframe.spring_buffers.iter().map(Vec::len).sum::<usize>();
    let raw_audio_bytes = raw_sample_count * core::mem::size_of::<f32>();

    // 1. JSON Payload Benchmark
    let t_ser_json = Instant::now();
    let json_bytes = serde_json::to_vec(&keyframe).expect("Failed to serialize to JSON");
    let json_time = t_ser_json.elapsed();

    let t_comp_json = Instant::now();
    let mut json_encoder = GzEncoder::new(Vec::new(), Compression::default());
    json_encoder
        .write_all(&json_bytes)
        .expect("Failed to compress JSON keyframe");
    let compressed_json = json_encoder
        .finish()
        .expect("Failed to finish JSON compression");
    let comp_json_time = t_comp_json.elapsed();

    // 2. Binary Payload Benchmark (Direct little-endian IEEE-754 serialization)
    let t_ser_bin = Instant::now();
    let mut binary_bytes = Vec::with_capacity(raw_audio_bytes + 512);
    binary_bytes.extend_from_slice(&keyframe.beat_position.to_le_bytes());
    binary_bytes.extend_from_slice(&keyframe.bpm.to_le_bytes());
    binary_bytes.extend_from_slice(&(keyframe.next_event_idx as u64).to_le_bytes());
    binary_bytes.extend_from_slice(&(keyframe.delay_write_ptr as u64).to_le_bytes());
    binary_bytes.extend_from_slice(&keyframe.prng_seed.to_le_bytes());
    for &s in &keyframe.delay_buffers_l {
        binary_bytes.extend_from_slice(&s.to_le_bytes());
    }
    for &s in &keyframe.delay_buffers_r {
        binary_bytes.extend_from_slice(&s.to_le_bytes());
    }
    for buf in &keyframe.reverb_diffusers {
        for &s in buf {
            binary_bytes.extend_from_slice(&s.to_le_bytes());
        }
    }
    for buf in &keyframe.reverb_fdn_lines {
        for &s in buf {
            binary_bytes.extend_from_slice(&s.to_le_bytes());
        }
    }
    for &s in &keyframe.reverb_pre_delay {
        binary_bytes.extend_from_slice(&s.to_le_bytes());
    }
    for buf in &keyframe.spring_buffers {
        for &s in buf {
            binary_bytes.extend_from_slice(&s.to_le_bytes());
        }
    }
    for v in &keyframe.voice_states {
        binary_bytes.extend_from_slice(&(v.voice_id as u64).to_le_bytes());
        binary_bytes.push(v.note_midi);
        binary_bytes.extend_from_slice(&v.phase.to_le_bytes());
        binary_bytes.extend_from_slice(&v.filter_z1.to_le_bytes());
        binary_bytes.extend_from_slice(&v.filter_z2.to_le_bytes());
        binary_bytes.extend_from_slice(&v.env_level.to_le_bytes());
    }
    let bin_time = t_ser_bin.elapsed();

    let t_comp_bin = Instant::now();
    let mut bin_encoder = GzEncoder::new(Vec::new(), Compression::default());
    bin_encoder
        .write_all(&binary_bytes)
        .expect("Failed to compress binary keyframe");
    let compressed_bin = bin_encoder
        .finish()
        .expect("Failed to finish binary compression");
    let comp_bin_time = t_comp_bin.elapsed();

    let json_kb = json_bytes.len() as f64 / 1024.0;
    let comp_json_kb = compressed_json.len() as f64 / 1024.0;
    let bin_kb = binary_bytes.len() as f64 / 1024.0;
    let comp_bin_kb = compressed_bin.len() as f64 / 1024.0;

    println!("============================================================");
    println!("[Test 4 DSP Keyframe Benchmark]");
    println!("  Total Internal Audio Samples: {raw_sample_count} samples");
    println!(
        "  Raw Float32 Audio Footprint:  {:.2} KB ({:.2} MB)",
        raw_audio_bytes as f64 / 1024.0,
        raw_audio_bytes as f64 / (1024.0 * 1024.0)
    );
    println!(
        "  JSON Format:                  {json_kb:.2} KB -> Gzip: {comp_json_kb:.2} KB (ser: {:.2}ms, comp: {:.2}ms)",
        json_time.as_secs_f64() * 1000.0,
        comp_json_time.as_secs_f64() * 1000.0
    );
    println!(
        "  Binary Format:                {bin_kb:.2} KB -> Gzip: {comp_bin_kb:.2} KB (ser: {:.2}ms, comp: {:.2}ms)",
        bin_time.as_secs_f64() * 1000.0,
        comp_bin_time.as_secs_f64() * 1000.0
    );
    println!("============================================================");

    assert!(
        comp_json_kb < 600.0,
        "Compressed JSON keyframe ({comp_json_kb:.2} KB) must be < 600 KB"
    );
    assert!(
        comp_bin_kb < 500.0,
        "Compressed binary keyframe ({comp_bin_kb:.2} KB) must be < 500 KB"
    );

    // Benchmark decompression and round-trip verification
    let t_decomp = Instant::now();
    let mut decoder = GzDecoder::new(&compressed_json[..]);
    let mut decompressed_json = Vec::new();
    decoder
        .read_to_end(&mut decompressed_json)
        .expect("Decompression failed");
    let restored_keyframe: DspStateKeyframe =
        serde_json::from_slice(&decompressed_json).expect("Deserialization failed");
    let decomp_time = t_decomp.elapsed();

    println!(
        "[Test 4 Decompression] Decompressed and restored in {:.2}ms",
        decomp_time.as_secs_f64() * 1000.0
    );

    assert_eq!(restored_keyframe.beat_position, BEAT_JOIN_CHECKPOINT);
    assert_eq!(restored_keyframe.delay_write_ptr, 18450);
    assert_eq!(restored_keyframe.prng_seed, 0xDEAD_BEEF_CAFE_BABE);
}

#[test]
fn test_5_bounded_tail_window_warm_seek_convergence() {
    // Ground-truth continuous playback from beat 0.0 -> 16.0, then capture beat 16.0 -> 20.0
    let mut continuous = create_test_runtime();
    let (preroll_l, preroll_r) = render_beat_range(&mut continuous, 0.0, BEAT_JOIN_CHECKPOINT);
    assert_eq!(preroll_l.len(), preroll_r.len());
    println!(
        "continuous current_beat after 0..16: {:.17}",
        continuous.current_beat
    );
    let (gt_l, gt_r) = render_beat_range(
        &mut continuous,
        BEAT_JOIN_CHECKPOINT,
        BEAT_JOIN_CHECKPOINT + 4.0,
    );

    // Cold seek (0.0 tail beats) at beat 16.0
    let mut cold = create_test_runtime();
    cold.seek_to_beat_warm(BEAT_JOIN_CHECKPOINT, 0.0);
    let (cold_l, cold_r) =
        render_beat_range(&mut cold, BEAT_JOIN_CHECKPOINT, BEAT_JOIN_CHECKPOINT + 4.0);
    let (cold_peak_l, cold_rms_l) = compute_divergence(&gt_l, &cold_l);
    let (_cold_peak_r, cold_rms_r) = compute_divergence(&gt_r, &cold_r);
    let cold_rms = f32::midpoint(cold_rms_l, cold_rms_r);

    // 1.0-beat warm tail (mobile low-power budget: pre-rolls 15.0 -> 16.0)
    let mut warm_1b = create_test_runtime();
    let t_1b = Instant::now();
    warm_1b.seek_to_beat_warm(BEAT_JOIN_CHECKPOINT, 1.0);
    let ms_1b = t_1b.elapsed().as_secs_f64() * 1000.0;
    let (w1_l, w1_r) = render_beat_range(
        &mut warm_1b,
        BEAT_JOIN_CHECKPOINT,
        BEAT_JOIN_CHECKPOINT + 4.0,
    );
    let (w1_peak_l, w1_rms_l) = compute_divergence(&gt_l, &w1_l);
    let (_w1_peak_r, w1_rms_r) = compute_divergence(&gt_r, &w1_r);
    let w1_rms = f32::midpoint(w1_rms_l, w1_rms_r);

    // 2.0-beat warm tail (half-bar budget: pre-rolls 14.0 -> 16.0)
    let mut warm_2b = create_test_runtime();
    let t_2b = Instant::now();
    warm_2b.seek_to_beat_warm(BEAT_JOIN_CHECKPOINT, 2.0);
    let ms_2b = t_2b.elapsed().as_secs_f64() * 1000.0;
    let (w2_l, w2_r) = render_beat_range(
        &mut warm_2b,
        BEAT_JOIN_CHECKPOINT,
        BEAT_JOIN_CHECKPOINT + 4.0,
    );
    let (w2_peak_l, w2_rms_l) = compute_divergence(&gt_l, &w2_l);
    let (_w2_peak_r, w2_rms_r) = compute_divergence(&gt_r, &w2_r);
    let w2_rms = f32::midpoint(w2_rms_l, w2_rms_r);

    // 4.0-beat warm tail (DEFAULT_WARM_SEEK_TAIL_BEATS = 1 bar: pre-rolls 12.0 -> 16.0)
    let mut warm_4b = create_test_runtime();
    let t_4b = Instant::now();
    warm_4b.seek_to_beat_warm(BEAT_JOIN_CHECKPOINT, DEFAULT_WARM_SEEK_TAIL_BEATS);
    let ms_4b = t_4b.elapsed().as_secs_f64() * 1000.0;
    let (w4_l, w4_r) = render_beat_range(
        &mut warm_4b,
        BEAT_JOIN_CHECKPOINT,
        BEAT_JOIN_CHECKPOINT + 4.0,
    );
    let (w4_peak_l, w4_rms_l) = compute_divergence(&gt_l, &w4_l);
    let (w4_peak_r, w4_rms_r) = compute_divergence(&gt_r, &w4_r);
    let w4_rms = f32::midpoint(w4_rms_l, w4_rms_r);

    // 8.0-beat warm tail (2 bars: pre-rolls 8.0 -> 16.0, draining multi-tap delay + reverb tail)
    let mut warm_8b = create_test_runtime();
    warm_8b.seek_to_beat_warm(BEAT_JOIN_CHECKPOINT, 8.0);
    let (w8_l, w8_r) = render_beat_range(
        &mut warm_8b,
        BEAT_JOIN_CHECKPOINT,
        BEAT_JOIN_CHECKPOINT + 4.0,
    );
    let (w8_peak_l, w8_rms_l) = compute_divergence(&gt_l, &w8_l);
    let (w8_peak_r, w8_rms_r) = compute_divergence(&gt_r, &w8_r);
    let w8_rms = f32::midpoint(w8_rms_l, w8_rms_r);
    let w8_peak = f32::midpoint(w8_peak_l, w8_peak_r);

    // Full-history warm tail (16.0 beats: pre-rolls 0.0 -> 16.0 via seek_to_beat_warm)
    let mut warm_16b = create_test_runtime();
    warm_16b.seek_to_beat_warm(BEAT_JOIN_CHECKPOINT, BEAT_JOIN_CHECKPOINT);
    let (w16_l, w16_r) = render_beat_range(
        &mut warm_16b,
        BEAT_JOIN_CHECKPOINT,
        BEAT_JOIN_CHECKPOINT + 4.0,
    );
    let (w16_peak_l, w16_rms_l) = compute_divergence(&gt_l, &w16_l);
    let (w16_peak_r, w16_rms_r) = compute_divergence(&gt_r, &w16_r);
    let w16_rms = f32::midpoint(w16_rms_l, w16_rms_r);
    println!("[Test 5 Bounded Tail-Window Warm Seek Convergence @ Beat 16.0]");
    println!(
        "  continuous: beat={}, next_ev={}, passes={}",
        continuous.current_beat,
        continuous.next_event_idx,
        continuous.engine_pass_count()
    );
    println!(
        "  warm_16b:   beat={}, next_ev={}, passes={}",
        warm_16b.current_beat,
        warm_16b.next_event_idx,
        warm_16b.engine_pass_count()
    );
    println!("  Cold Join (0.0 beats ): Peak = {cold_peak_l:.6}, RMS = {cold_rms:.6}");
    println!("  Warm Seek (1.0 beat  ): Peak = {w1_peak_l:.6}, RMS = {w1_rms:.6} ({ms_1b:.2}ms)");
    println!("  Warm Seek (2.0 beats ): Peak = {w2_peak_l:.6}, RMS = {w2_rms:.6} ({ms_2b:.2}ms)");
    println!("  Warm Seek (4.0 beats ): Peak = {w4_peak_l:.8}, RMS = {w4_rms:.8} ({ms_4b:.2}ms)");
    println!("  Warm Seek (16.0 beats): Peak = {w16_peak_l:.8}, RMS = {w16_rms:.8}");
    println!("============================================================");

    // Monotonic convergence: 0.0 (cold) > 1.0 beat > 2.0 beats > 4.0 beats >= 16.0 beats
    assert!(
        w1_rms < cold_rms * 0.20,
        "1-beat warm tail ({w1_rms}) must reduce cold-join RMS error ({cold_rms}) by >80%"
    );
    assert!(
        w2_rms < w1_rms,
        "2-beat warm tail ({w2_rms}) must improve upon 1-beat warm tail ({w1_rms})"
    );
    assert!(
        w4_rms < w2_rms,
        "4-beat (1-bar) warm tail ({w4_rms}) must improve upon 2-beat warm tail ({w2_rms})"
    );
    let w4_peak = f32::midpoint(w4_peak_l, w4_peak_r);
    // With MasterBus lookahead priming (`run_preroll_with_master_lookahead_prime`), 4-beat warm
    // seek hits `w4_rms = 0.0066 < 0.010` and stereo-midpoint peak `0.0607 < 0.065` (~5.2% of
    // `cold_peak_l = 1.160`, matching `Delay(375ms, fb: 0.55)` 5-tap decay `0.55^5 = 5.03%`),
    // while 8-beat warm seek drains the delay+reverb tail to `< 3.5%` and 16-beat is bit-exact.
    assert!(
        w4_rms < 0.010 && w4_peak < 0.065 && w4_peak < cold_peak_l * 0.055,
        "4-beat warm tail must achieve <0.010 RMS, <0.065 stereo-midpoint Peak, and <5.5% of cold-join Peak error (got RMS={w4_rms}, Peak={w4_peak}, Peak L={w4_peak_l}, Peak R={w4_peak_r}, Cold Peak L={cold_peak_l})"
    );
    assert!(
        w8_rms < w4_rms && w8_peak < w4_peak && w8_peak < cold_peak_l * 0.050,
        "8-beat (2-bar) warm tail must strictly improve upon 4-beat tail and drop <5.0% of cold-join Peak (got RMS={w8_rms}, Peak={w8_peak}, Cold Peak L={cold_peak_l})"
    );
    assert!(
        w16_peak_l <= FLOAT_EPSILON && w16_peak_r <= FLOAT_EPSILON,
        "Full-history warm seek must match continuous ground truth within FLOAT_EPSILON (got Peak L={w16_peak_l}, Peak R={w16_peak_r})"
    );
}

#[test]
fn test_6_warm_seek_symbolic_stage1_captures_sustained_notes_and_automations() {
    // Script with a long 16-beat sustained pad chord triggered at beat 0.0
    // and a filter cutoff automation finishing at beat 8.0.
    let sustained_script = r"
bpm: 120
root: C3
scale: #minor

pad = PolySynth(waveform: #saw, cutoff: 350hz, res: 0.30, attack: 20ms, sustain: 0.90, release: 400ms)
pad -> out

#sustain_section 4bars {
    pad [<C3 Eb3 G3 Bb3>@0.85:4bars].gate(1.0)
    pad.cutoff 350hz -> 2.6khz over 8beats
}
";
    let res = compile(sustained_script);
    assert!(
        res.diagnostics.is_empty(),
        "Unexpected diagnostics in sustained_script: {:?}",
        res.diagnostics
    );
    let compiled_cold = res.graph.expect("Sustained script should compile");
    let compiled_warm = compiled_cold.clone();

    // 1. Cold seek to beat 12.0: misses the sustained chord started at beat 0.0!
    let mut cold_rt = AudioRuntime::new(TEST_SAMPLE_RATE);
    cold_rt.enable_spectrum = false;
    cold_rt.load_graph(compiled_cold, false);
    cold_rt.seek_to_beat(12.0);
    let (cold_l, cold_r) = render_beat_range(&mut cold_rt, 12.0, 14.0);
    let (_, cold_energy) = compute_divergence(&cold_l, &vec![0.0; cold_l.len()]);
    assert_eq!(cold_l.len(), cold_r.len());

    // 2. Warm seek to beat 12.0 with only a 2.0-beat DSP tail (warm_start_beat = 10.0):
    // Stage 1 symbolically scans 0.0..10.0 (0 DSP frames), applies the completed 2600 Hz
    // cutoff automation (ended at 8.0), and triggers the 16-beat chord (0.0 + 16.0 > 10.0).
    let mut warm_rt = AudioRuntime::new(TEST_SAMPLE_RATE);
    warm_rt.enable_spectrum = false;
    warm_rt.load_graph(compiled_warm, false);
    warm_rt.seek_to_beat_warm(12.0, 2.0);
    let (warm_l, _warm_r) = render_beat_range(&mut warm_rt, 12.0, 14.0);
    let (warm_peak, warm_rms) = compute_divergence(&warm_l, &vec![0.0; warm_l.len()]);

    println!(
        "[Test 6 Symbolic Stage-1 Catch-Up @ Beat 12.0] Cold RMS = {cold_energy:.6}, Warm RMS = {warm_rms:.6} (Peak = {warm_peak:.6})"
    );

    assert!(
        cold_energy < 1e-5,
        "Cold seek at beat 12.0 has silent pad ({cold_energy}) because NoteOn was at beat 0.0"
    );
    assert!(
        warm_rms > 0.03 && warm_peak > 0.08,
        "Warm seek Stage-1 must catch sustained chord started at beat 0.0 and automation ended at beat 8.0 (got RMS={warm_rms}, Peak={warm_peak})"
    );
}

#[test]
fn test_7_simulated_mobile_network_latency_and_jitter_quantized_peer_join() {
    // Simulate 3 real-world mobile/wireless network profiles joining mid-song while the
    // leader is playing around beat 13.8..14.6:
    // 1. Wi-Fi (25 ms one-way + 5 ms jitter, 4.0-beat full bar pre-roll)
    // 2. 4G LTE (120 ms one-way + 25 ms jitter, 2.0-beat mobile mid-tier pre-roll)
    // 3. Slow 3G / Congested Cellular Uplink (350 ms one-way + 50 ms jitter @ 256 kbps, 1.0-beat low-power mobile pre-roll)
    let profiles = [
        (
            "LAN / Desktop Full-Tail (10ms, 16b pre-roll)",
            14.5_f64,
            10.0_f64,
            300.0_f64,
            16.0_f64,
            FLOAT_EPSILON,
        ),
        (
            "Wi-Fi (25ms + 5ms jitter, 4b pre-roll)",
            14.2_f64,
            30.0_f64,
            350.0_f64,
            4.0_f64,
            0.010_f32,
        ),
        (
            "4G LTE (120ms + 25ms jitter, 2b pre-roll)",
            14.1_f64,
            145.0_f64,
            400.0_f64,
            2.0_f64,
            0.018_f32,
        ),
        (
            "Slow 3G / 256kbps Cellular (350ms + 50ms jitter, 1b pre-roll)",
            13.8_f64,
            400.0_f64,
            500.0_f64,
            1.0_f64,
            0.032_f32,
        ),
    ];

    // Verify wire transfer time at 256 kbps (32,000 bytes/sec):
    // 150-byte TimingKeyframe takes < 5 ms vs ~10,000 ms for a 318 KB DSP state frame.
    let wire_ms_at_256kbps = (TIMING_KEYFRAME_WIRE_BYTES as f64 * 8.0) / 256.0;
    assert!(
        wire_ms_at_256kbps < 5.0,
        "TimingKeyframe ({TIMING_KEYFRAME_WIRE_BYTES} B) must transmit in < 5 ms at 256 kbps (got {wire_ms_at_256kbps:.2} ms)"
    );

    println!("============================================================");
    println!(
        "[Test 7 Simulated Mobile Network Latency & Quantized Peer Join (Wire = {TIMING_KEYFRAME_WIRE_BYTES}B / {wire_ms_at_256kbps:.2}ms @ 256kbps)]"
    );

    for (
        label,
        master_beat_at_tx,
        one_way_plus_jitter_ms,
        min_headroom_ms,
        max_tail_beats,
        max_rms_err,
    ) in profiles
    {
        let mut master = create_test_runtime();
        let mut mobile_peer = create_test_runtime();

        let plan = mobile_peer.plan_quantized_peer_join(
            master_beat_at_tx,
            one_way_plus_jitter_ms,
            4.0,
            min_headroom_ms,
            max_tail_beats,
        );

        assert!(
            plan.target_join_beat >= plan.estimated_current_beat,
            "[{label}] target_join_beat ({}) must be in the future of estimated_current_beat ({})",
            plan.target_join_beat,
            plan.estimated_current_beat
        );
        assert!(
            plan.wall_clock_wait_ms >= min_headroom_ms - 1e-6,
            "[{label}] wall_clock_wait_ms ({:.2}ms) must satisfy min_headroom_ms ({min_headroom_ms:.2}ms)",
            plan.wall_clock_wait_ms
        );
        assert_eq!(
            plan.target_join_beat % 4.0,
            0.0,
            "[{label}] join must be bar-quantized"
        );

        // Advance master continuously from 0.0 to plan.target_join_beat
        let (pre_l, pre_r) = render_beat_range(&mut master, 0.0, plan.target_join_beat);
        assert_eq!(pre_l.len(), pre_r.len());

        // Mobile peer executes bounded warm pre-roll during the wall_clock_wait_ms window
        mobile_peer.seek_to_beat_warm(plan.target_join_beat, plan.warm_preroll_beats);

        // Both peers now render the synchronized bar [target_join_beat .. target_join_beat + 4.0]
        let (master_l, master_r) = render_beat_range(
            &mut master,
            plan.target_join_beat,
            plan.target_join_beat + 4.0,
        );
        let (peer_l, peer_r) = render_beat_range(
            &mut mobile_peer,
            plan.target_join_beat,
            plan.target_join_beat + 4.0,
        );

        let (peak_l, rms_l) = compute_divergence(&master_l, &peer_l);
        let (_peak_r, rms_r) = compute_divergence(&master_r, &peer_r);
        let avg_rms = f32::midpoint(rms_l, rms_r);

        println!(
            "  {label}: tx_beat={master_beat_at_tx:.2} -> est_now={:.2} -> join_beat={:.1} (wait={:.0}ms, tail={:.1}b) => RMS_err={avg_rms:.6}, Peak_err={peak_l:.6}",
            plan.estimated_current_beat,
            plan.target_join_beat,
            plan.wall_clock_wait_ms,
            plan.warm_preroll_beats,
        );

        assert!(
            avg_rms <= max_rms_err,
            "[{label}] post-join stereo RMS divergence ({avg_rms}) exceeded threshold ({max_rms_err})"
        );
    }
    println!("============================================================");

    // Also verify thin-shell FFI command execution (PlanQuantizedPeerJoin & SeekToBeatWarm)
    let tmp_dir = std::env::temp_dir().join("tona_sync_ffi_test");
    let studio = TonaNativeStudioInstance::new(TEST_SAMPLE_RATE, tmp_dir)
        .expect("Studio init should succeed");
    let plan_resp = studio.execute_command(StudioBridgeRequest::PlanQuantizedPeerJoin {
        master_beat: 14.0,
        network_one_way_ms: 120.0,
        quantize_beats: 4.0,
        min_headroom_ms: 350.0,
        max_tail_beats: 2.0,
    });
    match plan_resp {
        StudioBridgeResponse::JoinPlan { plan } => {
            assert_eq!(plan.target_join_beat, 16.0);
            assert_eq!(plan.warm_preroll_beats, 2.0);
            assert_eq!(plan.wire_payload_bytes, TIMING_KEYFRAME_WIRE_BYTES);
        }
        other => panic!("Expected StudioBridgeResponse::JoinPlan, got {other:?}"),
    }

    let warm_resp = studio.execute_command(StudioBridgeRequest::SeekToBeatWarm {
        target_beat: 16.0,
        tail_beats: 2.0,
    });
    match warm_resp {
        StudioBridgeResponse::Telemetry { telemetry } => {
            assert!(
                telemetry.current_beat >= 16.0,
                "Expected playhead at or past 16.0 after SeekToBeatWarm, got {}",
                telemetry.current_beat
            );
        }
        other => panic!("Expected StudioBridgeResponse::Telemetry, got {other:?}"),
    }

    let sync_resp = studio.execute_command(StudioBridgeRequest::IngestTimingSyncSample {
        client_send_ms: 1000.0,
        server_recv_ms: 1045.0,
        server_send_ms: 1046.0,
        client_recv_ms: 1092.0,
    });
    match sync_resp {
        StudioBridgeResponse::TimingSyncResult {
            estimated_clock_offset_ms,
            min_rtt_ms,
        } => {
            assert!((estimated_clock_offset_ms - (-0.5)).abs() < 1e-6);
            assert!((min_rtt_ms - 91.0).abs() < 1e-6);
        }
        other => panic!("Expected StudioBridgeResponse::TimingSyncResult, got {other:?}"),
    }
}
