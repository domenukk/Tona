//! `ML.70c` Round-3 Gate R integration tests covering `R3-F01` through `R3-F07`:
//! - `R3-F01`: Undeclared track diagnostics across active kit (`brass`/`reese`/`arp` under `#punchy_dance`),
//!   `fn` bodies, `->` modulation pipes, `.duck(...)` targets, and `#section` assignments.
//! - `R3-F02`: Step-modifier order `*n(param: v)` and `C3:2@0.8?1.0*2->E3(cutoff:, pan:)` (`SPEC.md` §5.2).
//! - `R3-F03`: `reset_impl()` `freq` survival on `Resonator` / `Waveguide` / `ModalSynth`, ADSR
//!   survival on `Wavetable`, and §8.1 generator parameter wiring (`Saw(detune:)`, `Fm(feedback:)`,
//!   `Additive(odd_even:)`, `PhaseDistortion(morph:)`, `Voice(vibrato:)`).
//! - `R3-F04`: `Statement::PresetDef` Appendix B & parameter validation, plus `#section` unknown
//!   parameter assignments (`x.fake = 0.5`) and ramps (`x.fake 0 -> 1 over 4bars`).
//! - `R3-F05`: `NoiseNode`, `DjStemsNode`, and `HardwarePingNode` `dirty -> reset() -> render`
//!   bit-identity and `ping_timer` saturation safety.
//! - `R3-F06`: `LfoNode` discrete `shape` & `mode` stepping without `Random` (`4.0`) smoother sweep.
//! - `R3-F07`: `fast_tan_for_filter` & `fast_tan_for_filter_f64` internal domain clamping.

use audio_engine::{
    buffer_pool::{AudioBufferPool, set_allow_pool_expansion},
    events::{MidiEvent, TimedMidiEvent},
    fast_math::{fast_tan_for_filter, fast_tan_for_filter_f64},
    graph::{DataBatch, DataValue, GraphNode, ProcessContext},
    modules::{
        DjStemsNode, HardwarePingNode, LfoNode, ModalSynthNode, NoiseNode, ResonatorNode,
        WaveguideNode, WavetableNode,
    },
};
use tonalang::{
    compile,
    runtime::AudioRuntime,
    types::{
        DiagnosticCode,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const TEST_SAMPLE_RATE: f32 = 48_000.0;

fn render_pcm(script: &str, duration_secs: f32) -> (Vec<f32>, Vec<f32>) {
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Expected 0 compile errors, got: {errors:?}\nScript:\n{script}"
    );
    let Some(graph) = res.graph else {
        panic!("Expected compiled graph for script:\n{script}");
    };
    let mut runtime = AudioRuntime::new(TEST_SAMPLE_RATE);
    runtime.load_graph(graph, false);
    runtime.render_offline(duration_secs)
}

fn slice_rms(samples: &[f32], start_sec: f32, end_sec: f32) -> f32 {
    let s = ((start_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    let e = ((end_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    if e <= s {
        return 0.0;
    }
    let energy: f64 = samples[s..e]
        .iter()
        .map(|&x| {
            let v = f64::from(x);
            v * v
        })
        .sum();
    (energy / ((e - s) as f64)).sqrt() as f32
}

fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b.iter())
        .map(|(&x, &y)| (x - y).abs())
        .fold(0.0_f32, f32::max)
}

fn assert_strict_error(case_name: &str, script: &str) {
    let res = compile(script);
    assert!(
        res.diagnostics.iter().any(|d| d.severity == SEVERITY_ERROR),
        "[{case_name}] Expected SEVERITY_ERROR diagnostic, got: {:?}\nScript:\n{script}",
        res.diagnostics
    );
}

fn assert_removed_spelling(case_name: &str, script: &str, expected_hint_substr: &str) {
    let res = compile(script);
    let removed: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR && d.code == Some(DiagnosticCode::RemovedSpelling))
        .collect();
    assert!(
        !removed.is_empty(),
        "[{case_name}] Expected RemovedSpelling SEVERITY_ERROR, got: {:?}\nScript:\n{script}",
        res.diagnostics
    );
    let joined = removed
        .iter()
        .map(|d| {
            format!(
                "{} {} {}",
                d.message,
                d.suggestion.as_deref().unwrap_or(""),
                d.help.as_deref().unwrap_or("")
            )
        })
        .collect::<Vec<_>>()
        .join(" | ")
        .to_ascii_lowercase();
    assert!(
        joined.contains(&expected_hint_substr.to_ascii_lowercase()),
        "[{case_name}] Expected RemovedSpelling hint '{expected_hint_substr}', got: {joined}"
    );
}

fn assert_zero_diags(case_name: &str, script: &str) {
    let res = compile(script);
    let bad: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .collect();
    assert!(
        bad.is_empty(),
        "[{case_name}] Expected 0 errors and 0 warnings, got: {bad:?}\nScript:\n{script}"
    );
}

#[test]
fn r3_f01_undeclared_tracks_across_kit_fn_pipe_duck_and_section() {
    // 1. Static INSTRUMENT_ROUTING names absent from active kit (#punchy_dance / default) must error loudly.
    assert_strict_error(
        "tr909_undeclared_brass",
        "bpm: 128\nmastering: #raw\nkit: #punchy_dance\nbrass [C3:4 _ _ _]\n",
    );
    assert_strict_error(
        "tr909_undeclared_reese",
        "bpm: 128\nmastering: #raw\nkit: #punchy_dance\nreese [C2:4 _ _ _]\n",
    );
    assert_strict_error(
        "default_kit_undeclared_arp",
        "bpm: 128\nmastering: #raw\narp [C4 E4 G4 B4]\n",
    );

    // 2. Undeclared track patterns/clips inside both called and uncalled `fn` bodies must error.
    assert_strict_error(
        "fn_body_undeclared_pattern_called",
        "bpm: 120\nfn helper() {\n    typo_bass [C2 _ E2 _]\n}\nhelper()\n",
    );
    assert_strict_error(
        "fn_body_undeclared_clip_uncalled",
        "bpm: 120\nk = Drum(#kick)\nk [X _ _ _]\nfn unused_helper() {\n    typo_vox \"vocal_chop_1.wav\"\n}\n",
    );
    assert_strict_error(
        "fn_body_undeclared_ident_pattern",
        "bpm: 120\nriff = [C2 _ E2 _]\nfn helper() {\n    typo_lead riff\n}\nhelper()\n",
    );

    // Valid parameterized helper function must NOT false-fire on formal parameter names.
    assert_zero_diags(
        "fn_body_valid_formal_params",
        "bpm: 120\nk = Drum(#kick)\nfn hit_four(trk, pat) {\n    trk pat\n}\nhit_four(k, [X _ X _])\n",
    );

    // 3. Undeclared modulator / destination tracks in `->` pipes, `.duck(...)`, and `#section` `=`.
    assert_strict_error(
        "pipe_undeclared_modulator_source",
        "bpm: 120\nk = Drum(#kick)\ntypo_lfo * 200hz -> k.decay\nk [X _ _ _]\n",
    );
    assert_strict_error(
        "pipe_undeclared_modulation_dest",
        "bpm: 120\nl = Lfo(rate: 2hz)\nl * 200hz -> typo_lead.cutoff\n",
    );
    assert_strict_error(
        "duck_undeclared_target",
        "bpm: 120\nk = Drum(#kick)\nk.duck(typo_bass, amount: 0.8)\nk [X _ _ _]\n",
    );
    assert_strict_error(
        "section_assignment_undeclared_track",
        "bpm: 120\nk = Drum(#kick)\n#v 4bars {\n    k [X _ _ _]\n    typo_lead.cutoff = 2khz\n}\n",
    );
}

#[test]
fn r3_f02_step_modifier_order_ratchet_before_glide_and_param_lock() {
    // 1. `C3*2(cutoff: 400hz)` vs `C3*2(cutoff: 6khz)` must both ratchet AND apply the lock.
    let ratchet_low = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(attack: 1ms, decay: 60ms, sustain: 0.0, release: 8ms, cutoff: 2khz)\nx [C3*2(cutoff: 300hz) _ _ _]\n";
    let ratchet_high = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(attack: 1ms, decay: 60ms, sustain: 0.0, release: 8ms, cutoff: 2khz)\nx [C3*2(cutoff: 7khz) _ _ _]\n";
    let single_high = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(attack: 1ms, decay: 60ms, sustain: 0.0, release: 8ms, cutoff: 2khz)\nx [C3(cutoff: 7khz) _ _ _]\n";
    assert_zero_diags("ratchet_lock_low", ratchet_low);
    assert_zero_diags("ratchet_lock_high", ratchet_high);
    let (rl_l, _) = render_pcm(ratchet_low, 0.5);
    let (rh_l, _) = render_pcm(ratchet_high, 0.5);
    let (sh_l, _) = render_pcm(single_high, 0.5);
    let lock_diff = max_abs_diff(&rl_l, &rh_l);
    assert!(
        lock_diff > 0.05,
        "R3-F02: `C3*2(cutoff: 300hz)` vs `7khz` must apply cutoff lock (maxDiff={lock_diff})"
    );
    // At 120 BPM, 1 step (1/16 note) = 0.125s; second ratchet hit starts at ~0.0625s, where single hit has decayed.
    let second_half_ratchet = slice_rms(&rh_l, 0.065, 0.115);
    let second_half_single = slice_rms(&sh_l, 0.065, 0.115);
    assert!(
        second_half_ratchet > second_half_single * 2.5,
        "R3-F02: `C3*2(cutoff: ...)` must preserve `*2` ratchet sub-hit (ratchet_rms={second_half_ratchet:.4}, single_rms={second_half_single:.4})"
    );

    // 2. Full SPEC.md §5.2 modifier chain: `C3:2@0.8?1.0*2->E3(cutoff: ..., pan: ...)`
    let full_left = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(cutoff: 2khz, glide: 30ms)\nx [C3:2@0.8?1.0*2->E3(cutoff: 400hz, pan: -0.8) _ _ _]\n";
    let full_right = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(cutoff: 2khz, glide: 30ms)\nx [C3:2@0.8?1.0*2->E3(cutoff: 6khz, pan: 0.8) _ _ _]\n";
    assert_zero_diags("full_chain_left", full_left);
    assert_zero_diags("full_chain_right", full_right);
    let (fl_l, fl_r) = render_pcm(full_left, 0.5);
    let (fr_l, fr_r) = render_pcm(full_right, 0.5);
    let stereo_diff = max_abs_diff(&fl_l, &fr_l).max(max_abs_diff(&fl_r, &fr_r));
    assert!(
        stereo_diff > 0.05
            && slice_rms(&fl_l, 0.0, 0.25) > slice_rms(&fl_r, 0.0, 0.25) * 1.5
            && slice_rms(&fr_r, 0.0, 0.25) > slice_rms(&fr_l, 0.0, 0.25) * 1.5,
        "R3-F02: full chain `C3:2@0.8?1.0*2->E3(cutoff:, pan:)` must apply locks (stereo_diff={stereo_diff})"
    );
}

#[test]
fn r3_f03_reset_param_survival_and_generator_param_wiring() {
    // 1. Direct GraphNode `set_parameter("freq", ...) -> reset() -> get_parameter("freq")` survival.
    let mut res_node = ResonatorNode::default();
    res_node.set_parameter("freq", DataValue::Control(2_200.0));
    res_node.reset();
    assert_eq!(
        res_node.get_parameter("freq"),
        Some(DataValue::Control(2_200.0)),
        "R3-F03: ResonatorNode::reset() must preserve user-configured freq"
    );

    let mut wg_node = WaveguideNode::default();
    wg_node.set_parameter("freq", DataValue::Control(2_200.0));
    wg_node.reset();
    assert_eq!(
        wg_node.get_parameter("freq"),
        Some(DataValue::Control(2_200.0)),
        "R3-F03: WaveguideNode::reset() must preserve user-configured freq"
    );

    let mut ms_node = ModalSynthNode::default();
    ms_node.set_parameter("freq", DataValue::Control(2_200.0));
    ms_node.reset();
    assert_eq!(
        ms_node.get_parameter("freq"),
        Some(DataValue::Control(2_200.0)),
        "R3-F03: ModalSynthNode::reset() must preserve user-configured freq"
    );

    let mut wt_node = WavetableNode::default();
    wt_node.set_parameter("attack", DataValue::Control(0.28));
    wt_node.reset();
    assert_eq!(
        wt_node.get_parameter("attack"),
        Some(DataValue::Control(0.28)),
        "R3-F03: WavetableNode::reset() must preserve user-configured attack"
    );

    // End-to-end `Noise(#white) -> Resonator(freq: 220hz vs 2200hz)`
    let res_lo = "bpm: 120\nmastering: #raw\nautomix: false\nn = Noise(#white)\nr = Resonator(freq: 220hz, damping: 0.7)\nn -> r\nr > out\n";
    let res_hi = "bpm: 120\nmastering: #raw\nautomix: false\nn = Noise(#white)\nr = Resonator(freq: 2200hz, damping: 0.7)\nn -> r\nr > out\n";
    let (rlo_l, _) = render_pcm(res_lo, 0.5);
    let (rhi_l, _) = render_pcm(res_hi, 0.5);
    assert!(
        slice_rms(&rlo_l, 0.05, 0.45) > 0.02 && max_abs_diff(&rlo_l, &rhi_l) > 0.05,
        "R3-F03: Resonator(freq: 220hz vs 2200hz) must survive reset() and render distinct spectra"
    );

    // 2. `Wavetable(attack: 2ms)` vs `Wavetable(attack: 280ms)`
    let wt_fast = "bpm: 120\nmastering: #raw\nautomix: false\nw = Wavetable(attack: 2ms, decay: 200ms, sustain: 0.8, release: 50ms)\nw [C3:4 _ _ _]\n";
    let wt_slow = "bpm: 120\nmastering: #raw\nautomix: false\nw = Wavetable(attack: 280ms, decay: 200ms, sustain: 0.8, release: 50ms)\nw [C3:4 _ _ _]\n";
    let (wtf_l, _) = render_pcm(wt_fast, 0.6);
    let (wts_l, _) = render_pcm(wt_slow, 0.6);
    assert!(
        max_abs_diff(&wtf_l, &wts_l) > 0.05
            && slice_rms(&wts_l, 0.005, 0.045) < slice_rms(&wtf_l, 0.005, 0.045) * 0.45,
        "R3-F03: Wavetable(attack: 2ms vs 280ms) must shape attack envelope (maxDiff={})",
        max_abs_diff(&wtf_l, &wts_l)
    );

    // 3. `Saw(detune: 0cents)` vs `Saw(detune: 50cents)` and `Saw(voices: 6, detune: 18cents, cutoff: 680hz)`
    let saw_dry =
        "bpm: 120\nmastering: #raw\nautomix: false\ns = Saw(detune: 0cents)\ns [C3:4 _ _ _]\n";
    let saw_det =
        "bpm: 120\nmastering: #raw\nautomix: false\ns = Saw(detune: 50cents)\ns [C3:4 _ _ _]\n";
    let saw_v6 = "bpm: 120\nmastering: #raw\nautomix: false\ns = Saw(voices: 6, detune: 18cents, cutoff: 680hz)\ns [C3:4 _ _ _]\n";
    let saw_v6_zero = "bpm: 120\nmastering: #raw\nautomix: false\ns = Saw(voices: 6, detune: 0cents, cutoff: 680hz)\ns [C3:4 _ _ _]\n";
    let (sd0_l, _) = render_pcm(saw_dry, 0.6);
    let (sd1_l, _) = render_pcm(saw_det, 0.6);
    let (sv6_l, _) = render_pcm(saw_v6, 0.6);
    let (sv0_l, _) = render_pcm(saw_v6_zero, 0.6);
    assert!(
        max_abs_diff(&sd0_l, &sd1_l) > 0.05 && max_abs_diff(&sv6_l, &sv0_l) > 0.05,
        "R3-F03: Saw(detune:) must audibly detune without requiring explicit unison:"
    );

    // 4. `Fm(algo: 0..3, index: 2.0, feedback: 0.0 vs 0.9)` across all 4 algorithms
    for algo in 0..=3 {
        let fm_no_fb = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\nf = Fm(algo: {algo}, index: 2.0, feedback: 0.0)\nf [C3:4 _ _ _]\n"
        );
        let fm_hi_fb = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\nf = Fm(algo: {algo}, index: 2.0, feedback: 0.9)\nf [C3:4 _ _ _]\n"
        );
        let (fn0_l, _) = render_pcm(&fm_no_fb, 0.5);
        let (fn1_l, _) = render_pcm(&fm_hi_fb, 0.5);
        let fb_diff = max_abs_diff(&fn0_l, &fn1_l);
        assert!(
            fb_diff > 0.05,
            "R3-F03: Fm(algo: {algo}, index: 2.0, feedback: 0.0 vs 0.9) must audibly modulate (maxDiff={fb_diff})"
        );
    }

    // 5. `Additive(odd_even:)` & `PhaseDistortion(morph:)`
    let add_0 = "bpm: 120\nmastering: #raw\nautomix: false\na = Additive(harmonics: 12, odd_even: 0.0)\na [C3:4 _ _ _]\n";
    let add_1 = "bpm: 120\nmastering: #raw\nautomix: false\na = Additive(harmonics: 12, odd_even: 1.0)\na [C3:4 _ _ _]\n";
    let (a0_l, _) = render_pcm(add_0, 0.5);
    let (a1_l, _) = render_pcm(add_1, 0.5);
    assert!(
        max_abs_diff(&a0_l, &a1_l) > 0.05,
        "R3-F03: Additive(odd_even: 0.0 vs 1.0) must render distinct odd/even harmonic balances"
    );

    let pd_0 = "bpm: 120\nmastering: #raw\nautomix: false\np = PhaseDistortion(morph: 0.05)\np [C3:4 _ _ _]\n";
    let pd_1 = "bpm: 120\nmastering: #raw\nautomix: false\np = PhaseDistortion(morph: 0.95)\np [C3:4 _ _ _]\n";
    let (p0_l, _) = render_pcm(pd_0, 0.5);
    let (p1_l, _) = render_pcm(pd_1, 0.5);
    assert!(
        max_abs_diff(&p0_l, &p1_l) > 0.05,
        "R3-F03: PhaseDistortion(morph: 0.05 vs 0.95) must map to dcw and render distinct spectra"
    );

    // 6. `Voice(voice: #nova, vowel: #aah, vibrato: 0.0 vs 1.8)` vowel-mode vibrato
    let vox_flat = "bpm: 120\nmastering: #raw\nautomix: false\nvox = Voice(voice: #nova, vowel: #aah, vibrato: 0.0)\nvox [C4:8]\n";
    let vox_vib = "bpm: 120\nmastering: #raw\nautomix: false\nvox = Voice(voice: #nova, vowel: #aah, vibrato: 1.8)\nvox [C4:8]\n";
    let (vf_l, _) = render_pcm(vox_flat, 1.0);
    let (vv_l, _) = render_pcm(vox_vib, 1.0);
    assert!(
        max_abs_diff(&vf_l, &vv_l) > 0.05,
        "R3-F03: Voice(vowel: #aah, vibrato: 0.0 vs 1.8) must apply vibrato up to 2.0 semitones (maxDiff={})",
        max_abs_diff(&vf_l, &vv_l)
    );
}

#[test]
fn r3_f04_preset_def_and_section_unknown_parameter_sets_and_ramps() {
    assert_removed_spelling(
        "preset_instrument_removed_spellings",
        "bpm: 120\npreset MyLead = Saw(cut: 800hz, dec: 200ms)\nx = MyLead\nx [C3 _ _ _]\n",
        "cutoff",
    );
    assert_removed_spelling(
        "preset_fragment_removed_spellings",
        "bpm: 120\npreset warm = .lpf(cut: 800hz).reverb(vol: 0.3)\nx = Saw().warm()\nx [C3 _ _ _]\n",
        "cutoff",
    );
    assert_strict_error(
        "preset_instrument_unknown_param",
        "bpm: 120\npreset BadLead = Saw(totally_fake_param: 0.5)\nx = BadLead\nx [C3 _ _ _]\n",
    );
    assert_strict_error(
        "preset_fragment_unknown_param",
        "bpm: 120\npreset bad_fx = .lpf(totally_fake_param: 0.5)\nx = Saw().bad_fx()\nx [C3 _ _ _]\n",
    );

    let assign_res = compile(
        "bpm: 120\nx = Saw()\n#v 4bars {\n    x [C3 _ _ _]\n    x.totally_fake_param = 0.5\n}\n",
    );
    assert!(
        assign_res
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.line == 5),
        "R3-F04: `#section` unknown parameter assignment must emit SEVERITY_ERROR at line 5, got: {:?}",
        assign_res.diagnostics
    );

    let ramp_res = compile(
        "bpm: 120\nx = Saw()\n#v 4bars {\n    x [C3 _ _ _]\n    x.totally_fake_param 0 -> 1 over 4bars\n}\n",
    );
    assert!(
        ramp_res
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.line == 5),
        "R3-F04: `#section` unknown parameter ramp must emit SEVERITY_ERROR at line 5, got: {:?}",
        ramp_res.diagnostics
    );
}

#[test]
fn r3_f05_noise_dj_stems_and_hardware_ping_reset_bit_identity() {
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut ctx = ProcessContext::new(48_000.0, 2, 0);
    ctx.channels = 2;
    let frames = 128_usize;

    // 1. `NoiseNode`: dirty (MIDI NoteOn + NoteOff) -> reset() -> free-running bit-identical to fresh
    let mut noise_dirty = NoiseNode::default();
    let mut noise_fresh = NoiseNode::default();
    noise_dirty.activate(48_000.0, frames);
    noise_fresh.activate(48_000.0, frames);
    noise_dirty.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.9,
        },
    });
    noise_dirty.handle_midi_event_impl(TimedMidiEvent {
        timing: 32,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
    });
    let mut warm_out = noise_dirty.process_buffer(DataBatch::default(), frames, &mut pool, &ctx);
    pool.return_data_batch(std::mem::take(&mut warm_out));
    noise_dirty.reset();

    let mut dirty_out = noise_dirty.process_buffer(DataBatch::default(), frames, &mut pool, &ctx);
    let mut fresh_out = noise_fresh.process_buffer(DataBatch::default(), frames, &mut pool, &ctx);
    let dirty_buf = dirty_out
        .take_audio(0, &mut pool)
        .expect("noise dirty audio");
    let fresh_buf = fresh_out
        .take_audio(0, &mut pool)
        .expect("noise fresh audio");
    let noise_rms: f32 = (dirty_buf.as_raw().iter().map(|s| s * s).sum::<f32>()
        / (dirty_buf.as_raw().len() as f32))
        .sqrt();
    assert!(
        noise_rms > 0.05 && max_abs_diff(dirty_buf.as_raw(), fresh_buf.as_raw()) <= 1e-6,
        "R3-F05: NoiseNode after NoteOn+reset() must return to free-running bit-identity (rms={noise_rms}, diff={})",
        max_abs_diff(dirty_buf.as_raw(), fresh_buf.as_raw())
    );
    pool.return_audio_buffer(dirty_buf);
    pool.return_audio_buffer(fresh_buf);

    // 2. `DjStemsNode`: dirty (non-zero stem separation cached_result) -> reset() -> matches fresh
    let mut dj_dirty = DjStemsNode::default();
    let mut dj_fresh = DjStemsNode::default();
    dj_dirty.activate(48_000.0, frames);
    dj_fresh.activate(48_000.0, frames);
    for _ in 0..8 {
        let mut sig = pool.get_audio_buffer_zeroed(frames, 2);
        for (idx, s) in sig.as_raw_mut().iter_mut().enumerate() {
            *s = ((idx as f32) * 0.13).sin() * 0.8;
        }
        let batch = DataBatch::new(vec![DataValue::Audio(sig)]);
        let out = dj_dirty.process_buffer(batch, frames, &mut pool, &ctx);
        pool.return_data_batch(out);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    dj_dirty.reset();

    let zero_a = pool.get_audio_buffer_zeroed(frames, 2);
    let zero_b = pool.get_audio_buffer_zeroed(frames, 2);
    let mut dj_d_out = dj_dirty.process_buffer(
        DataBatch::new(vec![DataValue::Audio(zero_a)]),
        frames,
        &mut pool,
        &ctx,
    );
    let mut dj_f_out = dj_fresh.process_buffer(
        DataBatch::new(vec![DataValue::Audio(zero_b)]),
        frames,
        &mut pool,
        &ctx,
    );
    for port_idx in 0..4 {
        let d_b = dj_d_out
            .take_audio(port_idx, &mut pool)
            .expect("dj dirty stem");
        let f_b = dj_f_out
            .take_audio(port_idx, &mut pool)
            .expect("dj fresh stem");
        assert!(
            max_abs_diff(d_b.as_raw(), f_b.as_raw()) <= 1e-6,
            "R3-F05: DjStemsNode stem {port_idx} diverged after reset() (maxDiff={})",
            max_abs_diff(d_b.as_raw(), f_b.as_raw())
        );
        pool.return_audio_buffer(d_b);
        pool.return_audio_buffer(f_b);
    }

    // 3. `HardwarePingNode`: dirty -> reset() -> matches fresh + saturating ping_timer
    let mut hp_dirty = HardwarePingNode::default();
    let mut hp_fresh = HardwarePingNode::default();
    hp_dirty.activate(48_000.0, frames);
    hp_fresh.activate(48_000.0, frames);
    let hp_test_delay: usize = 96;
    let mut hp_ring = vec![0.0_f32; hp_test_delay];
    let mut hp_cursor = 0usize;
    for _ in 0..300 {
        let mut ping_ret = pool.get_audio_buffer_zeroed(frames, 2);
        for f in 0..frames {
            let sample = hp_ring[hp_cursor];
            ping_ret.as_raw_mut()[f * 2] = sample;
            ping_ret.as_raw_mut()[f * 2 + 1] = sample;
            hp_cursor = (hp_cursor + 1) % hp_test_delay;
        }
        let mut hp_warm = hp_dirty.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(pool.get_audio_buffer_zeroed(frames, 2)),
                DataValue::Audio(ping_ret),
            ]),
            frames,
            &mut pool,
            &ctx,
        );
        let hw_out = hp_warm
            .take_audio(1, &mut pool)
            .expect("hp_dirty warm hw_out");
        let mut write_cursor =
            (hp_cursor + hp_test_delay - (frames % hp_test_delay)) % hp_test_delay;
        for f in 0..frames {
            hp_ring[write_cursor] = hw_out.as_raw()[f * 2];
            write_cursor = (write_cursor + 1) % hp_test_delay;
        }
        pool.return_audio_buffer(hw_out);
        pool.return_data_batch(hp_warm);
        if hp_dirty.is_locked() {
            break;
        }
    }
    assert!(hp_dirty.ping_sent && hp_dirty.latency == hp_test_delay as u32);
    hp_dirty.reset();
    assert_eq!(hp_dirty.latency, 0);
    assert!(!hp_dirty.ping_sent);
    assert_eq!(hp_dirty.ping_timer, 0);
    assert!(!hp_dirty.is_locked());

    let mut hp_d_out = hp_dirty.process_buffer(DataBatch::default(), frames, &mut pool, &ctx);
    let mut hp_f_out = hp_fresh.process_buffer(DataBatch::default(), frames, &mut pool, &ctx);
    let hp_d_hw = hp_d_out.take_audio(1, &mut pool).expect("hp dirty hw_out");
    let hp_f_hw = hp_f_out.take_audio(1, &mut pool).expect("hp fresh hw_out");
    assert_eq!(
        max_abs_diff(hp_d_hw.as_raw(), hp_f_hw.as_raw()),
        0.0,
        "R3-F05: HardwarePingNode hardware_out must re-emit ping after reset()"
    );
    pool.return_audio_buffer(hp_d_hw);
    pool.return_audio_buffer(hp_f_hw);
    pool.return_data_batch(hp_d_out);
    pool.return_data_batch(hp_f_out);

    hp_dirty.ping_timer = u32::MAX - 4;
    let sat_out = hp_dirty.process_buffer(DataBatch::default(), frames, &mut pool, &ctx);
    pool.return_data_batch(sat_out);
    assert_eq!(hp_dirty.ping_timer, u32::MAX);
}

#[test]
fn r3_f06_lfo_discrete_shape_and_mode_step_without_random_noise_burst() {
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut ctx = ProcessContext::new(48_000.0, 1, 0);
    ctx.channels = 1;
    let frames = 128_usize;

    let mut lfo = LfoNode::default();
    lfo.activate(48_000.0, frames);
    lfo.set_parameter("rate", DataValue::Control(1.0));
    lfo.set_parameter("depth", DataValue::Control(1.0));
    lfo.set_parameter("shape", DataValue::Control(0.0)); // Sine
    lfo.reset();

    for _ in 0..2 {
        let out = lfo.process_buffer(DataBatch::default(), frames, &mut pool, &ctx);
        pool.return_data_batch(out);
    }

    // Live switch Sine (0.0) -> SmoothRandom (6.0) WITHOUT reset(): must NOT ramp through Random (4.0)!
    lfo.set_parameter("shape", DataValue::Control(6.0));
    let mut post_switch = Vec::with_capacity(frames * 4);
    for _ in 0..4 {
        let mut out = lfo.process_buffer(DataBatch::default(), frames, &mut pool, &ctx);
        let buf = out.take_audio(0, &mut pool).expect("lfo audio");
        post_switch.extend_from_slice(buf.as_raw());
        pool.return_audio_buffer(buf);
    }
    // Skip index 0->1 boundary step if Sine != initial SmoothRandom value; check intra-stream smoothness!
    let max_d1 = post_switch[1..]
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_d1 < 0.05,
        "R3-F06: live LFO shape switch Sine -> SmoothRandom swept through Random white noise (max_d1={max_d1})"
    );
}

#[test]
fn r3_f07_fast_tan_for_filter_domain_clamping_above_nyquist_and_nan() {
    let sr_inv = 1.0_f32 / 48_000.0;
    let sr_inv_64 = 1.0_f64 / 48_000.0;
    let max_fc = 0.495_f32 * 48_000.0;
    let max_val = fast_tan_for_filter(max_fc, sr_inv);
    let max_val_64 = fast_tan_for_filter_f64(0.495_f64 * 48_000.0, sr_inv_64);

    assert_eq!(fast_tan_for_filter(-500.0, sr_inv), 0.0);
    assert_eq!(fast_tan_for_filter(f32::NAN, sr_inv), 0.0);
    assert_eq!(fast_tan_for_filter(f32::NEG_INFINITY, sr_inv), 0.0);
    let above_nyquist = fast_tan_for_filter(28_800.0, sr_inv);
    let pos_inf = fast_tan_for_filter(f32::INFINITY, sr_inv);
    assert!(
        above_nyquist > 0.0
            && (above_nyquist - max_val).abs() < 1e-4
            && (pos_inf - max_val).abs() < 1e-4,
        "R3-F07: fast_tan_for_filter must clamp >= 0.495*sr to positive max ({max_val}), got above_nyquist={above_nyquist}, pos_inf={pos_inf}"
    );

    assert_eq!(fast_tan_for_filter_f64(-500.0, sr_inv_64), 0.0);
    assert_eq!(fast_tan_for_filter_f64(f64::NAN, sr_inv_64), 0.0);
    assert_eq!(fast_tan_for_filter_f64(f64::NEG_INFINITY, sr_inv_64), 0.0);
    let above_nyq_64 = fast_tan_for_filter_f64(28_800.0, sr_inv_64);
    let pos_inf_64 = fast_tan_for_filter_f64(f64::INFINITY, sr_inv_64);
    assert!(
        above_nyq_64 > 0.0
            && (above_nyq_64 - max_val_64).abs() < 1e-9
            && (pos_inf_64 - max_val_64).abs() < 1e-9,
        "R3-F07: fast_tan_for_filter_f64 must clamp >= 0.495*sr to positive max ({max_val_64}), got above_nyq_64={above_nyq_64}, pos_inf_64={pos_inf_64}"
    );
}
