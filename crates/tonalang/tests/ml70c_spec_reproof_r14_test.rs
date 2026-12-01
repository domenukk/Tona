//! `ML.70c` Round-14 Gate R regression suite covering `R14-F01` .. `R14-F05`:
//! - `R14-F01`: Direct `-infdb` / `-inf` / `-inf.db` in `#section` ramps (`syn.gain -> -infdb`,
//!   `-infdb -> 1.0`), `#section` `= -infdb`, and constructor `gain: -infdb` fade and mute cleanly.
//! - `R14-F02`: `SynthNode` exposes `gain` in `#[inputs(...)]` so modulation cables
//!   (`wob * 0.5 -> syn.gain`) connect to `"gain"` (not `"midi"`) and modulate audio output.
//! - `R14-F03`: `automix: false` / `automix: true` match `automix: off` / `automix: on` across
//!   sequential overrides and `use "..."` imported files.
//! - `R14-F04`: `PolySynthNode::is_silent_for_smoother_snap` ignores post-fader DC-blocker tails
//!   so idle-to-`NoteOn` step locks on `gain` and `pan` snap cleanly between 16th notes.
//! - `R14-F05`: Mixed `db` + unitless performance `macro` bounds (`-12db..1.0`, `0..0db`) convert
//!   the unitless endpoint instead of treating `1.0` as `+1.0 dB` or `0` as `0.0 dB`.

use audio_engine::{
    buffer_pool::{AudioBufferPool, PooledBuffer},
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphNode, ProcessContext},
    modules::poly_synth::{PolySynthNode, PolyVoice},
};
use tonalang::{
    automation_shape::db_ramp_value_to_linear,
    compile, compile_to_serialized_graph, compile_with_base_dir,
    runtime::AudioRuntime,
    types::{
        CompiledGraph, MacroScalingKind,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const TEST_SAMPLE_RATE: f32 = 48_000.0;
const HALF_SEC: f32 = 0.5;
const ONE_SEC: f32 = 1.0;
const TWO_SECS: f32 = 2.0;
const FOUR_SECS: f32 = 4.0;

const BLOCK_FRAMES_64: usize = 64;
const STEREO_CHANNELS: usize = 2;
const POLY_VOICES_8: usize = 8;
const IDLE_BLOCKS_80: usize = 80;
const MIDI_CH_0: u8 = 0;
const NOTE_C4: u8 = 60;
const NOTE_E4: u8 = 64;
const NOTE_VELOCITY: f32 = 0.9;
const ZERO_VELOCITY: f32 = 0.0;
const IMMEDIATE_TIMING: u32 = 0;

const ATTACK_1MS: f32 = 0.001;
const DECAY_20MS: f32 = 0.02;
const SUSTAIN_ZERO: f32 = 0.0;
const RELEASE_10MS: f32 = 0.01;
const SPREAD_ZERO: f32 = 0.0;
const LOCK_GAIN_LOW: f32 = 0.25;
const LOCK_GAIN_HIGH: f32 = 0.95;
const PAN_HARD_LEFT: f32 = -1.0;
const PAN_HARD_RIGHT: f32 = 1.0;

const BEAT_ZERO: f64 = 0.0;
const BEAT_QUARTER: f64 = 0.25;
const BEAT_ONE: f64 = 1.0;
const BEAT_TWO: f64 = 2.0;
const BEAT_SIX: f64 = 6.0;

const DB_MINUS_20_LIN: f64 = 0.1;
const DB_MINUS_40_LIN: f64 = 0.01;
const DB_MINUS_6_F32: f32 = -6.0;
const DB_MINUS_12_F64: f64 = -12.0;
const LINEAR_HALF_MID: f64 = 0.25;
const UNIT_GAIN_F64: f64 = 1.0;

const TOL_GAIN_Q1: f64 = 2.0e-3;
const TOL_GAIN_MID: f64 = 1.0e-3;
const TOL_ZERO_GAIN: f64 = 1.0e-5;
const TOL_BINDING_F64: f64 = 1.0e-6;
const TOL_SMOOTHER_SNAP: f32 = 1.0e-6;
const DC_TAIL_MIN_ABS: f32 = 1.0e-4;
const SILENCE_RMS_MAX: f32 = 1.0e-5;
const AUDIBLE_MID_RMS_MIN: f32 = 1.0e-3;
const MOD_DIFF_MIN: f32 = 0.01;
const LEFT_PEAK_MIN: f32 = 0.01;
const RIGHT_PEAK_MIN: f32 = 0.03;
const ONSET_CLICK_MAX: f32 = 0.08;

const S1_WIN_START_S: f32 = 0.05;
const S1_WIN_END_S: f32 = 1.90;
const FADE_EARLY_START_S: f32 = 0.05;
const FADE_EARLY_END_S: f32 = 0.35;
const FADE_MID_START_S: f32 = 0.45;
const FADE_MID_END_S: f32 = 0.95;
const S2_MID_START_S: f32 = 2.20;
const S2_MID_END_S: f32 = 3.00;

const PORT_GAIN: &str = "gain";
const PORT_MIDI: &str = "midi";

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
    let mut runtime = AudioRuntime::new(TEST_SAMPLE_RATE);
    runtime.load_graph(graph.clone(), false);
    let (left, right) = runtime.render_offline(duration_secs);
    (left, right, graph)
}

#[must_use]
fn window_rms(samples: &[f32], start_sec: f32, end_sec: f32) -> f32 {
    let i0 = ((start_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    let i1 = ((end_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    if i1 <= i0 {
        return 0.0;
    }
    let slice = &samples[i0..i1];
    let sum_sq: f64 = slice.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / (slice.len() as f64)).sqrt() as f32
}

#[must_use]
fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b.iter())
        .map(|(&x, &y)| (x - y).abs())
        .fold(0.0_f32, f32::max)
}

#[must_use]
fn stereo_max_diff(al: &[f32], ar: &[f32], bl: &[f32], br: &[f32]) -> f32 {
    max_abs_diff(al, bl).max(max_abs_diff(ar, br))
}

#[test]
fn r14_f01_neg_inf_db_in_section_ramps_assignments_and_constructors_fades_and_mutes_cleanly() {
    let fade_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        syn = Synth()\n\
        syn2 = Synth()\n\
        #s1 1bar {\n\
            syn.gain -> -infdb over 1bar #lin\n\
            syn2.gain -infdb -> 1.0 over 1bar #lin\n\
            syn [C4:16 _ _ _]\n\
            syn2 [G4:16 _ _ _]\n\
        }\n\
        song {\n    #s1\n}\n";
    let (l_fade, _, g_fade) = compile_clean_and_render(fade_src, TWO_SECS);
    let syn_b1 = g_fade
        .param_at_beat("syn", PORT_GAIN, BEAT_ONE)
        .expect("syn.gain at beat 1.0");
    let syn_b2 = g_fade
        .param_at_beat("syn", PORT_GAIN, BEAT_TWO)
        .expect("syn.gain at beat 2.0");
    let syn2_b2 = g_fade
        .param_at_beat("syn2", PORT_GAIN, BEAT_TWO)
        .expect("syn2.gain at beat 2.0");
    let early_rms = window_rms(&l_fade, FADE_EARLY_START_S, FADE_EARLY_END_S);
    let mid_rms = window_rms(&l_fade, FADE_MID_START_S, FADE_MID_END_S);
    assert!(
        (syn_b1 - DB_MINUS_20_LIN).abs() < TOL_GAIN_Q1
            && (syn_b2 - DB_MINUS_40_LIN).abs() < TOL_GAIN_MID
            && (syn2_b2 - DB_MINUS_40_LIN).abs() < TOL_GAIN_MID
            && early_rms > AUDIBLE_MID_RMS_MIN
            && mid_rms > AUDIBLE_MID_RMS_MIN,
        "R14-F01 fade-out/fade-in broken: syn(b1={syn_b1:.5}, b2={syn_b2:.5}), syn2(b2={syn2_b2:.5}), early_rms={early_rms:.5}, mid_rms={mid_rms:.5}"
    );

    let ctor_and_assign_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        syn = Synth()\n\
        r = TinePiano(gain: -infdb)\n\
        #s1 1bar {\n\
            syn.gain = -infdb\n\
            syn [C4:4 _ _ _]\n\
            r [E4:4 _ _ _]\n\
        }\n\
        #s2 1bar {\n\
            syn.gain -> 0.5 over 1bar #lin\n\
            syn [C4:16 _ _ _]\n\
        }\n\
        song {\n    #s1\n    #s2\n}\n";
    let (l_ca, _, g_ca) = compile_clean_and_render(ctor_and_assign_src, FOUR_SECS);
    let ctor_r = g_ca
        .param_at_beat("r", PORT_GAIN, BEAT_QUARTER)
        .expect("TinePiano(gain: -infdb) at beat 0.25");
    let snap_syn = g_ca
        .param_at_beat("syn", PORT_GAIN, BEAT_QUARTER)
        .expect("syn.gain = -infdb at beat 0.25");
    let s2_mid = g_ca
        .param_at_beat("syn", PORT_GAIN, BEAT_SIX)
        .expect("syn.gain -> 0.5 midpoint at beat 6.0");
    let s1_rms = window_rms(&l_ca, S1_WIN_START_S, S1_WIN_END_S);
    let s2_mid_rms = window_rms(&l_ca, S2_MID_START_S, S2_MID_END_S);
    assert!(
        ctor_r.abs() < TOL_ZERO_GAIN
            && snap_syn.abs() < TOL_ZERO_GAIN
            && (s2_mid - LINEAR_HALF_MID).abs() < TOL_GAIN_MID
            && s1_rms < SILENCE_RMS_MAX
            && s2_mid_rms > AUDIBLE_MID_RMS_MIN,
        "R14-F01 ctor/assignment `-infdb` broken: ctor_r={ctor_r:.5}, snap_syn={snap_syn:.5}, s2_mid={s2_mid:.5}, s1_rms={s1_rms:.6}, s2_mid_rms={s2_mid_rms:.5}"
    );
}

#[test]
fn r14_f02_synth_gain_input_port_accepts_lfo_cable_modulation() {
    let mod_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        syn = Synth(gain: 0.5)\n\
        wob = Lfo(rate: 4hz, depth: 0.8, shape: #sine)\n\
        wob * 0.5 -> syn.gain\n\
        #s1 1bar {\n    syn [C4:16 _ _ _]\n}\n\
        song {\n    #s1\n}\n";
    let unmod_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        syn = Synth(gain: 0.5)\n\
        #s1 1bar {\n    syn [C4:16 _ _ _]\n}\n\
        song {\n    #s1\n}\n";
    let (l_mod, _, g_mod) = compile_clean_and_render(mod_src, ONE_SEC);
    let (l_unmod, _, _) = compile_clean_and_render(unmod_src, ONE_SEC);
    let (ser_graph, name_to_id) = compile_to_serialized_graph(&g_mod);
    let syn_node_id = *name_to_id.get("syn").expect("serialized `syn` NodeId");

    let has_gain_wire = ser_graph
        .wires
        .iter()
        .any(|w| w.target_node == syn_node_id && w.target_port == PORT_GAIN);
    let has_midi_miswire = ser_graph
        .wires
        .iter()
        .any(|w| w.target_node == syn_node_id && w.target_port == PORT_MIDI);
    let mod_diff = max_abs_diff(&l_mod, &l_unmod);
    assert!(
        has_gain_wire && !has_midi_miswire && mod_diff > MOD_DIFF_MIN,
        "R14-F02 `wob * 0.5 -> syn.gain` failed: has_gain_wire={has_gain_wire}, has_midi_miswire={has_midi_miswire}, mod_diff={mod_diff:.6}, wires={:?}",
        ser_graph.wires
    );
}

#[test]
fn r14_f03_automix_boolean_literals_work_in_sequential_overrides_and_use_imports() {
    let body = "kick = Drum(#kick)\n\
        bass = Saw(cutoff: 400hz)\n\
        lead = TinePiano().reverb(0.2)\n\
        #s1 1bar {\n\
            kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
            bass [C2 _ G2 _  C2 _ G2 _  C2 _ G2 _  C2 _ G2 _]\n\
            lead [C4 _ E4 _  G4 _ B4 _  C4 _ E4 _  G4 _ B4 _]\n\
        }\n\
        song {\n    #s1\n}\n";

    let (l_on_off, r_on_off, g_on_off) = compile_clean_and_render(
        &format!("bpm: 120\nautomix: on\nautomix: off\n{body}"),
        ONE_SEC,
    );
    let (l_on_false, r_on_false, g_on_false) = compile_clean_and_render(
        &format!("bpm: 120\nautomix: on\nautomix: false\n{body}"),
        ONE_SEC,
    );
    let (l_off_on, r_off_on, g_off_on) = compile_clean_and_render(
        &format!("bpm: 120\nautomix: off\nautomix: on\n{body}"),
        ONE_SEC,
    );
    let (l_off_true, r_off_true, g_off_true) = compile_clean_and_render(
        &format!("bpm: 120\nautomix: off\nautomix: true\n{body}"),
        ONE_SEC,
    );

    let ovr_false_diff = stereo_max_diff(&l_on_false, &r_on_false, &l_on_off, &r_on_off);
    let ovr_true_diff = stereo_max_diff(&l_off_true, &r_off_true, &l_off_on, &r_off_on);
    assert!(
        ovr_false_diff == 0.0
            && ovr_true_diff == 0.0
            && g_on_false.nodes.len() == g_on_off.nodes.len()
            && g_off_true.nodes.len() == g_off_on.nodes.len()
            && g_off_true.nodes.len() > g_on_false.nodes.len(),
        "R14-F03 sequential override mismatch: on->false vs on->off diff={ovr_false_diff:.6} (nodes={}/{}), off->true vs off->on diff={ovr_true_diff:.6} (nodes={}/{})",
        g_on_false.nodes.len(),
        g_on_off.nodes.len(),
        g_off_true.nodes.len(),
        g_off_on.nodes.len()
    );

    let tmp_dir = tempfile::tempdir().expect("create tempdir for `use` automix import test");
    let inc_false = tmp_dir.path().join("inc_automix_false.tona");
    let inc_off = tmp_dir.path().join("inc_automix_off.tona");
    std::fs::write(&inc_false, "automix: false\n").expect("write inc_automix_false.tona");
    std::fs::write(&inc_off, "automix: off\n").expect("write inc_automix_off.tona");

    let (l_use_f, r_use_f, g_use_f) = compile_clean_and_render_with_base_dir(
        &format!("use \"inc_automix_false.tona\"\nbpm: 120\n{body}"),
        Some(tmp_dir.path()),
        ONE_SEC,
    );
    let (l_use_o, r_use_o, g_use_o) = compile_clean_and_render_with_base_dir(
        &format!("use \"inc_automix_off.tona\"\nbpm: 120\n{body}"),
        Some(tmp_dir.path()),
        ONE_SEC,
    );
    let use_diff = stereo_max_diff(&l_use_f, &r_use_f, &l_use_o, &r_use_o);
    assert!(
        use_diff == 0.0 && g_use_f.nodes.len() == g_use_o.nodes.len(),
        "R14-F03 `use` import `automix: false` mismatch: diff={use_diff:.6}, nodes={}/{}",
        g_use_f.nodes.len(),
        g_use_o.nodes.len()
    );
}

#[must_use]
fn measure_stereo_peaks_and_jump(batch: &audio_engine::graph::DataBatch) -> (f32, f32, f32) {
    let mut l_peak = 0.0_f32;
    let mut r_peak = 0.0_f32;
    let mut max_jump = 0.0_f32;
    if let Some(DataValue::Audio(buf)) = batch.get(0) {
        let mut prev = [0.0_f32; STEREO_CHANNELS];
        for frame in buf.as_raw().as_chunks::<STEREO_CHANNELS>().0 {
            l_peak = l_peak.max(frame[0].abs());
            r_peak = r_peak.max(frame[1].abs());
            max_jump = max_jump
                .max((frame[0] - prev[0]).abs())
                .max((frame[1] - prev[1]).abs());
            prev = *frame;
        }
    }
    (l_peak, r_peak, max_jump)
}

#[test]
fn r14_f04_polysynth_idle_smoother_snaps_between_16th_notes_despite_dc_blocker_tail() {
    let mut node = PolySynthNode::new(POLY_VOICES_8);
    node.activate_impl(f64::from(TEST_SAMPLE_RATE), BLOCK_FRAMES_64);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(TEST_SAMPLE_RATE, STEREO_CHANNELS, u64::MAX);

    node.set_parameter_impl("attack", DataValue::Control(ATTACK_1MS));
    node.set_parameter_impl("decay", DataValue::Control(DECAY_20MS));
    node.set_parameter_impl("sustain", DataValue::Control(SUSTAIN_ZERO));
    node.set_parameter_impl("release", DataValue::Control(RELEASE_10MS));
    node.set_parameter_impl("spread", DataValue::Control(SPREAD_ZERO));
    node.set_parameter_impl(PORT_GAIN, DataValue::Control(LOCK_GAIN_LOW));
    node.set_parameter_impl("pan", DataValue::Control(PAN_HARD_LEFT));

    let mut in_note1 = node.create_input_batch(&mut pool);
    in_note1.set(
        0,
        DataValue::Midi(PooledBuffer::new(vec![TimedMidiEvent {
            timing: IMMEDIATE_TIMING,
            event: MidiEvent::NoteOn {
                channel: MIDI_CH_0,
                note: NOTE_C4,
                velocity: NOTE_VELOCITY,
            },
        }])),
        &mut pool,
    );
    let out1 = node.process_buffer(in_note1, BLOCK_FRAMES_64, &mut pool, &ctx);
    let (l_peak_1, r_leak_1, _) = measure_stereo_peaks_and_jump(&out1);
    out1.return_to_pool(&mut pool);
    assert!(
        l_peak_1 > LEFT_PEAK_MIN && r_leak_1 < TOL_SMOOTHER_SNAP,
        "Initial hard-left note failed: l_peak_1={l_peak_1:.5}, r_leak_1={r_leak_1:.6}"
    );

    let mut in_rel = node.create_input_batch(&mut pool);
    in_rel.set(
        0,
        DataValue::Midi(PooledBuffer::new(vec![TimedMidiEvent {
            timing: IMMEDIATE_TIMING,
            event: MidiEvent::NoteOff {
                channel: MIDI_CH_0,
                note: NOTE_C4,
                velocity: ZERO_VELOCITY,
            },
        }])),
        &mut pool,
    );
    node.process_buffer(in_rel, BLOCK_FRAMES_64, &mut pool, &ctx)
        .return_to_pool(&mut pool);
    for _ in 0..IDLE_BLOCKS_80 {
        let idle_in = node.create_input_batch(&mut pool);
        node.process_buffer(idle_in, BLOCK_FRAMES_64, &mut pool, &ctx)
            .return_to_pool(&mut pool);
    }

    let all_voices_finished = node.voices.iter().flatten().all(PolyVoice::is_finished);
    let post_fader_dc_tail = node.lp_out[0][1].abs();
    assert!(
        all_voices_finished && post_fader_dc_tail > DC_TAIL_MIN_ABS,
        "Precondition expected finished voices with post-fader DC tail > 1e-4: finished={all_voices_finished}, lp_out={post_fader_dc_tail:.6}"
    );

    node.set_parameter_impl(PORT_GAIN, DataValue::Control(LOCK_GAIN_HIGH));
    node.set_parameter_impl("pan", DataValue::Control(PAN_HARD_RIGHT));
    let mut in_note2 = node.create_input_batch(&mut pool);
    in_note2.set(
        0,
        DataValue::Midi(PooledBuffer::new(vec![TimedMidiEvent {
            timing: IMMEDIATE_TIMING,
            event: MidiEvent::NoteOn {
                channel: MIDI_CH_0,
                note: NOTE_E4,
                velocity: NOTE_VELOCITY,
            },
        }])),
        &mut pool,
    );
    let out2 = node.process_buffer(in_note2, BLOCK_FRAMES_64, &mut pool, &ctx);
    let snapped_gain = node.gain_smoother.current();
    let snapped_pan = node.pan_smoother.current();
    let (l_leak_2, r_peak_2, onset_jump_2) = measure_stereo_peaks_and_jump(&out2);
    out2.return_to_pool(&mut pool);

    assert!(
        (snapped_gain - LOCK_GAIN_HIGH).abs() < TOL_SMOOTHER_SNAP
            && (snapped_pan - PAN_HARD_RIGHT).abs() < TOL_SMOOTHER_SNAP
            && l_leak_2 < TOL_SMOOTHER_SNAP
            && r_peak_2 > RIGHT_PEAK_MIN
            && onset_jump_2 < ONSET_CLICK_MAX,
        "R14-F04 PolySynth idle smoother failed to snap: gain={snapped_gain:.5}, pan={snapped_pan:.5}, l_leak={l_leak_2:.6}, r_peak={r_peak_2:.5}, onset_jump={onset_jump_2:.5}"
    );
}

#[test]
fn r14_f05_mixed_db_and_unitless_macro_bounds_convert_unitless_endpoint() {
    let mixed_macro_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        macro m_mix = 0.5 {\n    syn.gain: -12db..1.0\n}\n\
        macro m_zero = 0.0 {\n    syn2.gain: 0..0db\n}\n\
        syn = Synth()\n\
        syn2 = Synth()\n\
        #s1 1bar {\n\
            syn [C4:4 _ _ _]\n\
            syn2 [G4:4 _ _ _]\n\
        }\n\
        song {\n    #s1\n}\n";
    let (_, _, g_mm) = compile_clean_and_render(mixed_macro_src, HALF_SEC);
    let got_mix_mid = g_mm
        .param_at_beat("syn", PORT_GAIN, BEAT_ZERO)
        .expect("syn.gain for `-12db..1.0` @ 0.5");
    let got_zero_min = g_mm
        .param_at_beat("syn2", PORT_GAIN, BEAT_ZERO)
        .expect("syn2.gain for `0..0db` @ 0.0");
    let exp_m6_lin = f64::from(db_ramp_value_to_linear(DB_MINUS_6_F32));

    let bindings = g_mm.macro_bindings();
    let mix_bind = &bindings.get("m_mix").expect("m_mix bindings")[0];
    let zero_bind = &bindings.get("m_zero").expect("m_zero bindings")[0];

    assert!(
        (got_mix_mid - exp_m6_lin).abs() < TOL_GAIN_Q1
            && got_zero_min.abs() < TOL_ZERO_GAIN
            && mix_bind.scaling == MacroScalingKind::Decibels
            && (mix_bind.min_val - DB_MINUS_12_F64).abs() < TOL_BINDING_F64
            && mix_bind.max_val.abs() < TOL_BINDING_F64
            && zero_bind.scaling == MacroScalingKind::Linear
            && zero_bind.min_val.abs() < TOL_BINDING_F64
            && (zero_bind.max_val - UNIT_GAIN_F64).abs() < TOL_BINDING_F64,
        "R14-F05 mixed macro bounds failed: mix_mid={got_mix_mid:.5} (exp {exp_m6_lin:.5}), zero_min={got_zero_min:.5} (exp 0.0), mix_bind={mix_bind:?}, zero_bind={zero_bind:?}"
    );
}
