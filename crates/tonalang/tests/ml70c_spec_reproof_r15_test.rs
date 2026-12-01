//! `ML.70c` Round-15 Gate R regression suite covering `R15-F01` .. `R15-F05`:
//! - `R15-F01`: Cable-modulated `gain` (`wob * 0.5 -> node.gain`) obeys runtime `#section`
//!   fades and `-infdb` mutes (`SPEC.md` §10 precedence) across `Synth`, `PolySynth`, and
//!   `Amplifier` via [`ModMapCurve::Amplitude`] and runtime `ModMap.center` synchronization.
//! - `R15-F02`: [`SynthNode::set_parameter_impl`] rejects `NaN` and `±Inf` on `gain` (plus
//!   aliases) and all extra parameters, preserving finite `get_parameter(...)` state.
//! - `R15-F03`: [`SynthNode::reset_impl`] restores `self.rng` and `midi_scratch` so multi-SR
//!   (`44.1 / 48 / 96 kHz`) renders with `spread = 0.5` remain bit-identical (`0.0` diff).
//! - `R15-F04`: Bottom-of-file `automix: false` in the entry script is not clobbered by
//!   earlier `automix: true` directives inside transitive `use "a.tona"` -> `use "b.tona"` imports.
//! - `R15-F05`: Invalid `automix:` and `mastering:` directives inside inline `module M { ... }`
//!   blocks emit `1` error diagnostic matching top-level and `use`-imported files.

use audio_engine::{
    buffer_pool::{AudioBufferPool, PooledBuffer},
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphNode, ProcessContext},
    modules::SynthNode,
};
use tonalang::{
    compile, compile_with_base_dir,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_44K1: f32 = 44_100.0;
const SR_48K: f32 = 48_000.0;
const SR_96K: f32 = 96_000.0;

const ONE_SEC: f32 = 1.0;
const SIX_SECS: f32 = 6.0;

const BLOCK_FRAMES_64: usize = 64;
const STEREO_CHANNELS: usize = 2;
const SYNTH_VOICES_8: usize = 8;
const SYNTH_VOICES_12: usize = 12;
const PHRASE_BLOCKS_8: usize = 8;
const NOTE_OFF_BLOCK_5: usize = 5;

const MIDI_CH_0: u8 = 0;
const NOTE_C4: u8 = 60;
const NOTE_E4: u8 = 64;
const VEL_PRIMARY: f32 = 0.85;
const VEL_SECONDARY: f32 = 0.80;
const VEL_ZERO: f32 = 0.0;
const TIMING_IMMEDIATE: u32 = 0;
const TIMING_OFFSET_16: u32 = 16;

const TEST_SPREAD_HALF: f32 = 0.5;
const TEST_BASE_GAIN: f32 = 0.65;
const TEST_GAIN_MOD_DEPTH: f32 = 0.25;
const TEST_GAIN_MOD_PHASE_INC: f32 = 0.02;
const TEST_CUTOFF_HZ: f32 = 1_800.0;
const TEST_RESONANCE: f32 = 0.35;
const TEST_PAN_LEFT_QUARTER: f32 = -0.25;
const TEST_NOISE_LEVEL: f32 = 0.12;
const TEST_LFO_DEPTH: f32 = 0.25;
const TEST_LFO_RATE_HZ: f32 = 5.0;

const S1_START_S: f32 = 0.10;
const S1_END_S: f32 = 1.90;
const S2_LATE_START_S: f32 = 3.20;
const S2_LATE_END_S: f32 = 3.95;
const S3_HOLD_START_S: f32 = 4.20;
const S3_HOLD_END_S: f32 = 5.85;
const S2_S3_START_S: f32 = 2.05;
const S2_S3_END_S: f32 = 5.95;

const BEAT_NINE: f64 = 9.0;
const ZERO_F32: f32 = 0.0;
const ZERO_F64: f64 = 0.0;
const EXPECTED_DIAG_COUNT: usize = 1;

const MIN_S1_AUDIBLE_RMS: f32 = 0.01;
const MIN_MOD_VS_UNMOD_DIFF: f32 = 0.005;
const MAX_S1_CENTER_DRIFT_RATIO: f32 = 0.40;
const MAX_S2_LATE_RATIO: f32 = 0.35;
const MAX_S3_MUTE_RMS: f32 = 1.0e-4;
const MIN_FADE_VS_NOFADE_DIFF: f32 = 0.02;
const TOL_ZERO_PARAM: f64 = 1.0e-6;
const TOL_EXACT_F32: f32 = 1.0e-6;

const PORT_MIDI: &str = "midi";
const PORT_GAIN: &str = "gain";

const SYNTH_GUARDED_PARAMS: &[(&str, f32)] = &[
    ("gain", 0.55),
    ("vol", 0.45),
    ("volume", 0.60),
    ("level", 0.50),
    ("cutoff", 1_400.0),
    ("resonance", 0.30),
    ("detune", 0.05),
    ("filter_type", 1.0),
    ("unison", 0.35),
    ("osc_mix", 0.45),
    ("vibrato_rate", 5.5),
    ("vibrato_depth", 0.4),
    ("vibrato_delay", 0.15),
    ("env_mod", 0.35),
    ("attack", 0.02),
    ("decay", 0.18),
    ("sustain", 0.65),
    ("release", 0.22),
    ("filter_attack", 0.03),
    ("filter_decay", 0.20),
    ("filter_sustain", 0.50),
    ("filter_release", 0.25),
    ("filter_env_amount", 0.45),
    ("filter_keytrack", 0.50),
    ("attack_curve", 0.20),
    ("decay_curve", -0.25),
    ("release_curve", -0.30),
    ("filter_attack_curve", 0.15),
    ("filter_decay_curve", -0.20),
    ("filter_release_curve", -0.25),
    ("vel_curve", 0.25),
    ("vel_to_amp", 0.70),
    ("vel_to_cutoff", 12.0),
    ("vel_to_filter_env", 0.30),
    ("vel_to_attack", -0.20),
    ("vel_to_sample_offset", 0.15),
    ("release_vel_to_release", 0.25),
    ("spread", 0.40),
    ("drive", 0.25),
    ("noise", 0.10),
    ("timbre", 0.30),
    ("lfo_rate", 4.0),
    ("lfo_depth", 0.20),
    ("pwm", 0.50),
    ("pitch", 2.0),
    ("sub_level", 0.35),
    ("glide", 0.05),
    ("pan", -0.35),
];

#[must_use]
fn compile_clean_and_render(
    script: &str,
    duration_secs: f32,
) -> (Vec<f32>, Vec<f32>, CompiledGraph) {
    compile_clean_and_render_with_base_dir(script, None, duration_secs)
}

#[must_use]
fn compile_clean_and_render_with_base_dir(
    script: &str,
    base_dir: Option<&std::path::Path>,
    duration_secs: f32,
) -> (Vec<f32>, Vec<f32>, CompiledGraph) {
    let res = match base_dir {
        Some(dir) => compile_with_base_dir(script, dir),
        None => compile(script),
    };
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    for diag in &res.diagnostics {
        let msg = format!("L{}:C{} {}", diag.line, diag.column, diag.message);
        if diag.severity == SEVERITY_ERROR {
            errors.push(msg);
        } else if diag.severity == SEVERITY_WARNING {
            warnings.push(msg);
        }
    }
    assert!(
        errors.is_empty(),
        "Expected 0 compile errors, got: {errors:?}\nScript:\n{script}"
    );
    assert!(
        warnings.is_empty(),
        "Expected 0 compile warnings, got: {warnings:?}\nScript:\n{script}"
    );
    let graph = res.graph.expect("Expected compiled graph");
    let mut runtime = AudioRuntime::new(SR_48K);
    runtime.load_graph(graph.clone(), false);
    let (left, right) = runtime.render_offline(duration_secs);
    (left, right, graph)
}

#[must_use]
fn window_slice(samples: &[f32], start_sec: f32, end_sec: f32) -> &[f32] {
    let i0 = ((start_sec * SR_48K) as usize).min(samples.len());
    let i1 = ((end_sec * SR_48K) as usize).min(samples.len());
    if i1 <= i0 { &[] } else { &samples[i0..i1] }
}

#[must_use]
fn rms_slice(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return ZERO_F32;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

#[must_use]
fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b.iter())
        .map(|(&x, &y)| (x - y).abs())
        .fold(ZERO_F32, f32::max)
}

#[must_use]
fn stereo_max_diff(al: &[f32], ar: &[f32], bl: &[f32], br: &[f32]) -> f32 {
    max_abs_diff(al, bl).max(max_abs_diff(ar, br))
}

#[must_use]
fn find_input_port_idx(node: &dyn GraphNode, port_name: &str) -> usize {
    node.definition()
        .inputs
        .iter()
        .position(|p| p.name == port_name)
        .unwrap_or_else(|| panic!("Missing input port `{port_name}`"))
}

fn assert_modulated_fade_and_mute(
    label: &str,
    target_var: &str,
    fade_script: &str,
    nofade_script: &str,
    unmod_script: &str,
) {
    let (l_fade, r_fade, g_fade) = compile_clean_and_render(fade_script, SIX_SECS);
    let (l_nofade, r_nofade, _) = compile_clean_and_render(nofade_script, SIX_SECS);
    let (l_unmod, r_unmod, _) = compile_clean_and_render(unmod_script, SIX_SECS);

    let s1_rms = rms_slice(window_slice(&l_fade, S1_START_S, S1_END_S));
    let s1_unmod_rms = rms_slice(window_slice(&l_unmod, S1_START_S, S1_END_S));
    let s1_mod_diff = stereo_max_diff(
        window_slice(&l_fade, S1_START_S, S1_END_S),
        window_slice(&r_fade, S1_START_S, S1_END_S),
        window_slice(&l_unmod, S1_START_S, S1_END_S),
        window_slice(&r_unmod, S1_START_S, S1_END_S),
    );
    let s2_late_rms = rms_slice(window_slice(&l_fade, S2_LATE_START_S, S2_LATE_END_S));
    let s3_hold_rms = rms_slice(window_slice(&l_fade, S3_HOLD_START_S, S3_HOLD_END_S)).max(
        rms_slice(window_slice(&r_fade, S3_HOLD_START_S, S3_HOLD_END_S)),
    );
    let fade_vs_nofade_diff = stereo_max_diff(
        window_slice(&l_fade, S2_S3_START_S, S2_S3_END_S),
        window_slice(&r_fade, S2_S3_START_S, S2_S3_END_S),
        window_slice(&l_nofade, S2_S3_START_S, S2_S3_END_S),
        window_slice(&r_nofade, S2_S3_START_S, S2_S3_END_S),
    );
    let s3_gain_param = g_fade
        .param_at_beat(target_var, PORT_GAIN, BEAT_NINE)
        .expect("target gain query at beat 9.0");

    assert!(
        s1_rms > MIN_S1_AUDIBLE_RMS
            && s1_mod_diff > MIN_MOD_VS_UNMOD_DIFF
            && (s1_rms - s1_unmod_rms).abs() < s1_unmod_rms * MAX_S1_CENTER_DRIFT_RATIO
            && s2_late_rms < s1_rms * MAX_S2_LATE_RATIO
            && s3_hold_rms < MAX_S3_MUTE_RMS
            && fade_vs_nofade_diff > MIN_FADE_VS_NOFADE_DIFF
            && (s3_gain_param - ZERO_F64).abs() < TOL_ZERO_PARAM,
        "R15-F01 `{label}` failed: s1_rms={s1_rms:.5} (unmod={s1_unmod_rms:.5}, mod_diff={s1_mod_diff:.5}), s2_late_rms={s2_late_rms:.5}, s3_hold_rms={s3_hold_rms:.6}, fade_vs_nofade_diff={fade_vs_nofade_diff:.6}, b9_gain={s3_gain_param:.6}"
    );
}

#[test]
fn r15_f01_cable_modulated_gain_obeys_runtime_fade_and_mute_automations_across_synth_polysynth_and_amp()
 {
    assert_modulated_fade_and_mute(
        "Synth",
        "syn",
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         syn = Synth(gain: -6db)\n\
         wob = Lfo(rate: 6hz, depth: 0.6, shape: #sine)\n\
         wob * 0.5 -> syn.gain\n\
         #s1 1bar {\n    syn [C4:1bar]\n}\n\
         #s2 1bar {\n    syn.gain -> -infdb over 1bar #lin\n    syn [C4:1bar]\n}\n\
         #s3 1bar {\n    syn [C4:1bar]\n}\n\
         song {\n    #s1\n    #s2\n    #s3\n}\n",
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         syn = Synth(gain: -6db)\n\
         wob = Lfo(rate: 6hz, depth: 0.6, shape: #sine)\n\
         wob * 0.5 -> syn.gain\n\
         #s1 1bar {\n    syn [C4:1bar]\n}\n\
         #s2 1bar {\n    syn [C4:1bar]\n}\n\
         #s3 1bar {\n    syn [C4:1bar]\n}\n\
         song {\n    #s1\n    #s2\n    #s3\n}\n",
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         syn = Synth(gain: -6db)\n\
         #s1 1bar {\n    syn [C4:1bar]\n}\n\
         #s2 1bar {\n    syn [C4:1bar]\n}\n\
         #s3 1bar {\n    syn [C4:1bar]\n}\n\
         song {\n    #s1\n    #s2\n    #s3\n}\n",
    );

    assert_modulated_fade_and_mute(
        "PolySynth",
        "r",
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         r = TinePiano(gain: -6db)\n\
         wob = Lfo(rate: 6hz, depth: 0.6, shape: #sine)\n\
         wob * 0.5 -> r.gain\n\
         #s1 1bar {\n    r [C4:1bar]\n}\n\
         #s2 1bar {\n    r.gain -> -infdb over 1bar #lin\n    r [C4:1bar]\n}\n\
         #s3 1bar {\n    r [C4:1bar]\n}\n\
         song {\n    #s1\n    #s2\n    #s3\n}\n",
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         r = TinePiano(gain: -6db)\n\
         wob = Lfo(rate: 6hz, depth: 0.6, shape: #sine)\n\
         wob * 0.5 -> r.gain\n\
         #s1 1bar {\n    r [C4:1bar]\n}\n\
         #s2 1bar {\n    r [C4:1bar]\n}\n\
         #s3 1bar {\n    r [C4:1bar]\n}\n\
         song {\n    #s1\n    #s2\n    #s3\n}\n",
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         r = TinePiano(gain: -6db)\n\
         #s1 1bar {\n    r [C4:1bar]\n}\n\
         #s2 1bar {\n    r [C4:1bar]\n}\n\
         #s3 1bar {\n    r [C4:1bar]\n}\n\
         song {\n    #s1\n    #s2\n    #s3\n}\n",
    );

    assert_modulated_fade_and_mute(
        "Amplifier",
        "amp",
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         src = Sine(cutoff: 20khz, gain: 0.5)\n\
         amp = Amplifier(gain: -6db)\n\
         src -> amp -> out\n\
         wob = Lfo(rate: 6hz, depth: 0.6, shape: #sine)\n\
         wob * 0.5 -> amp.gain\n\
         #s1 1bar {\n    src [C4:1bar]\n}\n\
         #s2 1bar {\n    amp.gain -> -infdb over 1bar #lin\n    src [C4:1bar]\n}\n\
         #s3 1bar {\n    src [C4:1bar]\n}\n\
         song {\n    #s1\n    #s2\n    #s3\n}\n",
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         src = Sine(cutoff: 20khz, gain: 0.5)\n\
         amp = Amplifier(gain: -6db)\n\
         src -> amp -> out\n\
         wob = Lfo(rate: 6hz, depth: 0.6, shape: #sine)\n\
         wob * 0.5 -> amp.gain\n\
         #s1 1bar {\n    src [C4:1bar]\n}\n\
         #s2 1bar {\n    src [C4:1bar]\n}\n\
         #s3 1bar {\n    src [C4:1bar]\n}\n\
         song {\n    #s1\n    #s2\n    #s3\n}\n",
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         src = Sine(cutoff: 20khz, gain: 0.5)\n\
         amp = Amplifier(gain: -6db)\n\
         src -> amp -> out\n\
         #s1 1bar {\n    src [C4:1bar]\n}\n\
         #s2 1bar {\n    src [C4:1bar]\n}\n\
         #s3 1bar {\n    src [C4:1bar]\n}\n\
         song {\n    #s1\n    #s2\n    #s3\n}\n",
    );
}

#[test]
fn r15_f02_synth_set_parameter_rejects_nan_and_inf_on_gain_and_all_extra_params() {
    let mut node = SynthNode::new(SYNTH_VOICES_8);
    node.activate_impl(f64::from(SR_48K), BLOCK_FRAMES_64);
    let midi_idx = find_input_port_idx(&node, PORT_MIDI);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_48K, STEREO_CHANNELS, u64::MAX);

    for &(param_name, valid_val) in SYNTH_GUARDED_PARAMS {
        node.set_parameter(param_name, DataValue::Control(valid_val));
        let baseline = node
            .get_parameter(param_name)
            .and_then(|v| v.as_control())
            .unwrap_or_else(|| panic!("Expected Control baseline for `{param_name}`"));
        assert!(
            baseline.is_finite(),
            "Baseline for `{param_name}` must be finite, got {baseline}"
        );

        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            node.set_parameter(param_name, DataValue::Control(bad));
            let after = node
                .get_parameter(param_name)
                .and_then(|v| v.as_control())
                .unwrap_or_else(|| panic!("Expected Control value for `{param_name}`"));
            assert!(
                after.is_finite() && (after - baseline).abs() <= TOL_EXACT_F32,
                "R15-F02 `SynthNode::set_parameter({param_name:?}, {bad})` corrupted state: baseline={baseline}, after={after}"
            );
        }
    }

    let mut batch = node.create_input_batch(&mut pool);
    batch.set(
        midi_idx,
        DataValue::Midi(PooledBuffer::new(vec![TimedMidiEvent {
            timing: TIMING_IMMEDIATE,
            event: MidiEvent::NoteOn {
                channel: MIDI_CH_0,
                note: NOTE_C4,
                velocity: VEL_PRIMARY,
            },
        }])),
        &mut pool,
    );
    let out = node.process_buffer(batch, BLOCK_FRAMES_64, &mut pool, &ctx);
    if let Some(DataValue::Audio(buf)) = out.get(0) {
        assert!(
            buf.as_raw().iter().all(|s| s.is_finite()) && rms_slice(buf.as_raw()) > ZERO_F32,
            "R15-F02 post-NaN SynthNode render must remain finite and audible"
        );
    } else {
        panic!("Expected audio output from SynthNode");
    }
    out.return_to_pool(&mut pool);
}

fn configure_spread_synth(node: &mut SynthNode, sample_rate: f32) {
    node.activate_impl(f64::from(sample_rate), BLOCK_FRAMES_64);
    node.set_parameter(PORT_GAIN, DataValue::Control(TEST_BASE_GAIN));
    node.set_parameter("cutoff", DataValue::Control(TEST_CUTOFF_HZ));
    node.set_parameter("resonance", DataValue::Control(TEST_RESONANCE));
    node.set_parameter("pan", DataValue::Control(TEST_PAN_LEFT_QUARTER));
    node.set_parameter("spread", DataValue::Control(TEST_SPREAD_HALF));
    node.set_parameter("noise", DataValue::Control(TEST_NOISE_LEVEL));
    node.set_parameter("lfo_depth", DataValue::Control(TEST_LFO_DEPTH));
    node.set_parameter("lfo_rate", DataValue::Control(TEST_LFO_RATE_HZ));
}

#[must_use]
fn render_spread_phrase(
    node: &mut SynthNode,
    sample_rate: f32,
    midi_idx: usize,
    gain_idx: usize,
    pool: &mut AudioBufferPool,
) -> Vec<f32> {
    let ctx = ProcessContext::new(sample_rate, STEREO_CHANNELS, u64::MAX);
    let mut rendered = Vec::with_capacity(BLOCK_FRAMES_64 * STEREO_CHANNELS * PHRASE_BLOCKS_8);
    for blk in 0..PHRASE_BLOCKS_8 {
        let mut batch = node.create_input_batch(pool);
        if blk == 0 {
            batch.set(
                midi_idx,
                DataValue::Midi(PooledBuffer::new(vec![
                    TimedMidiEvent {
                        timing: TIMING_IMMEDIATE,
                        event: MidiEvent::NoteOn {
                            channel: MIDI_CH_0,
                            note: NOTE_C4,
                            velocity: VEL_PRIMARY,
                        },
                    },
                    TimedMidiEvent {
                        timing: TIMING_OFFSET_16,
                        event: MidiEvent::NoteOn {
                            channel: MIDI_CH_0,
                            note: NOTE_E4,
                            velocity: VEL_SECONDARY,
                        },
                    },
                ])),
                pool,
            );
        } else if blk == NOTE_OFF_BLOCK_5 {
            batch.set(
                midi_idx,
                DataValue::Midi(PooledBuffer::new(vec![
                    TimedMidiEvent {
                        timing: TIMING_IMMEDIATE,
                        event: MidiEvent::NoteOff {
                            channel: MIDI_CH_0,
                            note: NOTE_C4,
                            velocity: VEL_ZERO,
                        },
                    },
                    TimedMidiEvent {
                        timing: TIMING_IMMEDIATE,
                        event: MidiEvent::NoteOff {
                            channel: MIDI_CH_0,
                            note: NOTE_E4,
                            velocity: VEL_ZERO,
                        },
                    },
                ])),
                pool,
            );
        }
        let mut gain_buf = pool.get_audio_buffer(BLOCK_FRAMES_64, 1);
        for (frame_idx, slot) in gain_buf.as_raw_mut().iter_mut().enumerate() {
            let phase = (blk * BLOCK_FRAMES_64 + frame_idx) as f32 * TEST_GAIN_MOD_PHASE_INC;
            *slot = TEST_BASE_GAIN + TEST_GAIN_MOD_DEPTH * phase.sin();
        }
        batch.set(gain_idx, DataValue::Audio(gain_buf), pool);
        let out = node.process_buffer(batch, BLOCK_FRAMES_64, pool, &ctx);
        if let Some(DataValue::Audio(buf)) = out.get(0) {
            rendered.extend_from_slice(buf.as_raw());
        }
        out.return_to_pool(pool);
    }
    rendered
}

#[test]
fn r15_f03_synth_reset_impl_restores_prng_for_multi_sr_bit_identical_spread_renders() {
    let mut pool = AudioBufferPool::new();
    for sample_rate in [SR_44K1, SR_48K, SR_96K] {
        let mut dirty = SynthNode::new(SYNTH_VOICES_12);
        let midi_idx = find_input_port_idx(&dirty, PORT_MIDI);
        let gain_idx = find_input_port_idx(&dirty, PORT_GAIN);
        configure_spread_synth(&mut dirty, sample_rate);
        let warmup_pcm =
            render_spread_phrase(&mut dirty, sample_rate, midi_idx, gain_idx, &mut pool);
        assert!(
            rms_slice(&warmup_pcm) > MIN_S1_AUDIBLE_RMS,
            "Expected audible warmup phrase at {sample_rate} Hz"
        );
        dirty.reset();

        let mut fresh = SynthNode::new(SYNTH_VOICES_12);
        configure_spread_synth(&mut fresh, sample_rate);

        let pcm_after_reset =
            render_spread_phrase(&mut dirty, sample_rate, midi_idx, gain_idx, &mut pool);
        let pcm_fresh =
            render_spread_phrase(&mut fresh, sample_rate, midi_idx, gain_idx, &mut pool);
        let diff = max_abs_diff(&pcm_after_reset, &pcm_fresh);
        assert_eq!(
            diff, ZERO_F32,
            "R15-F03 `SynthNode::reset()` at {sample_rate} Hz with `spread = 0.5` diverged from fresh node (`max_abs_diff = {diff:.8}`)"
        );
    }
}

#[test]
fn r15_f04_bottom_of_file_automix_false_is_not_clobbered_by_imported_automix_true() {
    let body = "kick = Drum(#kick)\n\
        bass = Saw(cutoff: 400hz)\n\
        lead = TinePiano().reverb(0.2)\n\
        #s1 1bar {\n\
            kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
            bass [C2 _ G2 _  C2 _ G2 _  C2 _ G2 _  C2 _ G2 _]\n\
            lead [C4 _ E4 _  G4 _ B4 _  C4 _ E4 _  G4 _ B4 _]\n\
        }\n\
        song {\n    #s1\n}\n";

    let (l_ref_false, r_ref_false, g_ref_false) =
        compile_clean_and_render(&format!("bpm: 120\nautomix: false\n{body}"), ONE_SEC);

    let tmp_dir = tempfile::tempdir().expect("create tempdir for transitive automix override test");
    let sub1 = tmp_dir.path().join("sub1");
    let sub2 = sub1.join("sub2");
    std::fs::create_dir_all(&sub2).expect("mkdir sub1/sub2");
    let b_vs = sub2.join("b.tona");
    let a_vs = sub1.join("a.tona");
    std::fs::write(&b_vs, "automix: true\n").expect("write sub1/sub2/b.tona");
    std::fs::write(&a_vs, "use \"sub2/b.tona\"\n").expect("write sub1/a.tona");

    let (l_bot_imp, r_bot_imp, g_bot_imp) = compile_clean_and_render_with_base_dir(
        &format!("use \"sub1/a.tona\"\nbpm: 120\n{body}automix: false\n"),
        Some(tmp_dir.path()),
        ONE_SEC,
    );
    let (l_bot_inline, r_bot_inline, g_bot_inline) = compile_clean_and_render(
        &format!("bpm: 120\nautomix: true\n{body}automix: false\n"),
        ONE_SEC,
    );

    let imp_diff = stereo_max_diff(&l_bot_imp, &r_bot_imp, &l_ref_false, &r_ref_false);
    let inline_diff = stereo_max_diff(&l_bot_inline, &r_bot_inline, &l_ref_false, &r_ref_false);
    assert!(
        imp_diff == ZERO_F32
            && inline_diff == ZERO_F32
            && g_bot_imp.nodes.len() == g_ref_false.nodes.len()
            && g_bot_inline.nodes.len() == g_ref_false.nodes.len(),
        "R15-F04 bottom-of-file `automix: false` clobbered: imported_diff={imp_diff:.6} (nodes={}/{}), inline_diff={inline_diff:.6} (nodes={}/{})",
        g_bot_imp.nodes.len(),
        g_ref_false.nodes.len(),
        g_bot_inline.nodes.len(),
        g_ref_false.nodes.len()
    );
}

#[must_use]
fn count_directive_errors(
    script: &str,
    base_dir: Option<&std::path::Path>,
    directive_name: &str,
) -> usize {
    let res = match base_dir {
        Some(dir) => compile_with_base_dir(script, dir),
        None => compile(script),
    };
    res.diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR && d.message.contains(directive_name))
        .count()
}

#[test]
fn r15_f05_invalid_automix_and_mastering_inside_inline_module_emit_diagnostic() {
    let tail = "syn = Synth()\n#s1 1bar {\n    syn [C4:1bar]\n}\nsong {\n    #s1\n}\n";
    let tmp_dir = tempfile::tempdir().expect("create tempdir for directive diagnostic parity test");
    let bad_automix_vs = tmp_dir.path().join("bad_automix.tona");
    let bad_mastering_vs = tmp_dir.path().join("bad_mastering.tona");
    std::fs::write(&bad_automix_vs, "automix: #foo\n").expect("write bad_automix.tona");
    std::fs::write(&bad_mastering_vs, "mastering: #foo\n").expect("write bad_mastering.tona");

    let top_automix = count_directive_errors(
        &format!("bpm: 120\nautomix: #foo\n{tail}"),
        None,
        "automix:",
    );
    let use_automix = count_directive_errors(
        &format!("use \"bad_automix.tona\"\nbpm: 120\n{tail}"),
        Some(tmp_dir.path()),
        "automix:",
    );
    let mod_automix = count_directive_errors(
        &format!("bpm: 120\nmodule M {{\n    automix: #foo\n}}\nuse M\n{tail}"),
        None,
        "automix:",
    );

    let top_mastering = count_directive_errors(
        &format!("bpm: 120\nmastering: #foo\n{tail}"),
        None,
        "mastering:",
    );
    let use_mastering = count_directive_errors(
        &format!("use \"bad_mastering.tona\"\nbpm: 120\n{tail}"),
        Some(tmp_dir.path()),
        "mastering:",
    );
    let mod_mastering = count_directive_errors(
        &format!("bpm: 120\nmodule M {{\n    mastering: #foo\n}}\nuse M\n{tail}"),
        None,
        "mastering:",
    );

    assert!(
        top_automix == EXPECTED_DIAG_COUNT
            && use_automix == EXPECTED_DIAG_COUNT
            && mod_automix == EXPECTED_DIAG_COUNT
            && top_mastering == EXPECTED_DIAG_COUNT
            && use_mastering == EXPECTED_DIAG_COUNT
            && mod_mastering == EXPECTED_DIAG_COUNT,
        "R15-F05 inline `module M` directive diagnostic mismatch: automix(top={top_automix}, use={use_automix}, module={mod_automix}), mastering(top={top_mastering}, use={use_mastering}, module={mod_mastering})"
    );
}
