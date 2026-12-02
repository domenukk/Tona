use super::*;

#[test]
fn round2_all_58_remaining_appendix_b_constructs_rejected_with_removed_spelling() {
    let cases: &[(&str, &str, &str)] = &[
        // Row 1 (SPEC.md:1126)
        (
            "r01_at_8_tenths",
            r#"bpm: 120
x = Saw()
x [C3@8 _ _ _]
"#,
            "@0.8",
        ),
        (
            "r01_bang_accent",
            r#"bpm: 120
x = Saw()
x [!C3 _ _ _]
"#,
            "@1",
        ),
        (
            "r01_tilde_ghost",
            r#"bpm: 120
x = Saw()
x [~C3 _ _ _]
"#,
            "@0.35",
        ),
        (
            "r01_prefix_q_note",
            r#"bpm: 120
x = Saw()
x [?Eb3 _ _ _]
"#,
            "eb3?",
        ),
        // Row 2 (SPEC.md:1127)
        (
            "r02_macro_arrow_block",
            r#"bpm: 120
x = Saw()
macro m = 0.5 -> {
    x.cutoff: 200hz..2khz
}
x [C3 _ _ _]
"#,
            "macro",
        ),
        // Row 3 (SPEC.md:1128)
        (
            "r03_bare_param_juxtaposition",
            r#"bpm: 120
x = Saw()
#s 4bars {
    x [C3 _ _ _]
    x.cutoff 4khz
}
"#,
            "->",
        ),
        (
            "r03_bpm_mul_2",
            r#"bpm: 120
x = Saw()
#s 4bars {
    bpm *2
    x [C3 _ _ _]
}
"#,
            "bpm = bpm * 2",
        ),
        (
            "r03_bpm_assign_mul_2",
            r#"bpm: 120
x = Saw()
#s 4bars {
    bpm =*2
    x [C3 _ _ _]
}
"#,
            "bpm = bpm * 2",
        ),
        // Row 4 (SPEC.md:1129)
        (
            "r04_step_kw_arg",
            r#"bpm: 120
x = Saw()
x [C3 E3], step: 1/8
"#,
            "/8",
        ),
        (
            "r04_dur_kw_arg_seq",
            r#"bpm: 120
x = Saw()
x [C3 E3], dur: 2bars
"#,
            ":dur",
        ),
        (
            "r04_repeat_kw_arg",
            r#"bpm: 120
x = Saw()
x [C3 E3], repeat: 2
"#,
            "*",
        ),
        (
            "r04_vels_kw_arg",
            r#"bpm: 120
x = Saw()
x [C3 E3], vels: [0.8 0.5]
"#,
            ".vel",
        ),
        (
            "r04_gate_kw_arg",
            r#"bpm: 120
x = Saw()
x [C3 E3], gate: 0.5
"#,
            ".gate",
        ),
        // Row 6 (SPEC.md:1131)
        (
            "r06_colon_3t",
            r#"bpm: 120
x = Saw()
x [C3:3t E3:3t G3:3t _]
"#,
            "/8t",
        ),
        (
            "r06_polymeter_pct",
            r#"bpm: 120
k = Drum(#kick)
k [X _ x]%3
"#,
            ":length",
        ),
        (
            "r06_euclid_fn",
            r#"bpm: 120
k = Drum(#kick)
k euclid(3, 8)
"#,
            "x(",
        ),
        (
            "r06_pat_slice_2arg",
            r#"bpm: 120
x = Saw()
p = [C3 D3 E3 F3].slice(0, 2)
x p
"#,
            "..",
        ),
        (
            "r06_pat_take",
            r#"bpm: 120
x = Saw()
p = [C3 D3 E3 F3].take(2)
x p
"#,
            "..",
        ),
        (
            "r06_pat_drop",
            r#"bpm: 120
x = Saw()
p = [C3 D3 E3 F3].drop(2)
x p
"#,
            "..",
        ),
        (
            "r06_colon_1st",
            r#"bpm: 120
k = Drum(#kick)
k [x:1st _ _ _]
"#,
            "?1st",
        ),
        (
            "r06_colon_fill",
            r#"bpm: 120
k = Drum(#kick)
k [x:fill _ _ _]
"#,
            "?fill",
        ),
        // Row 7 (SPEC.md:1132)
        (
            "r07_gates_kw",
            r#"bpm: 120
x = Saw()
x [C3 E3 G3 C4], gates: [0.2 0.8]
"#,
            ".gate",
        ),
        (
            "r07_cutoffs_kw_arg",
            r#"bpm: 120
x = Saw()
x [C3 E3], cutoffs: [400hz 1200hz]
"#,
            ".cutoff [",
        ),
        (
            "r07_dot_crescendo",
            r#"bpm: 120
x = Saw()
x [C3 E3 G3 C4].crescendo()
"#,
            ".vel",
        ),
        (
            "r07_dot_decrescendo",
            r#"bpm: 120
x = Saw()
x [C3 E3 G3 C4].decrescendo()
"#,
            ".vel",
        ),
        (
            "r07_vel_plus",
            r#"bpm: 120
x = Saw()
x [C3 E3 G3 C4].vel(+0.1)
"#,
            ".vel",
        ),
        // Row 8 (SPEC.md:1133)
        (
            "r08_section_kw_tag",
            r#"bpm: 120
x = Saw()
section #verse(4bars) {
    x [C3 _ _ _]
}
"#,
            "#verse",
        ),
        (
            "r08_sec_kw_tag",
            r#"bpm: 120
x = Saw()
sec #verse(4bars) {
    x [C3 _ _ _]
}
"#,
            "#verse",
        ),
        (
            "r08_paren_dur_tag",
            r#"bpm: 120
x = Saw()
#verse(4bars) {
    x [C3 _ _ _]
}
"#,
            "#verse 4bars",
        ),
        (
            "r08_section_string_name",
            r#"bpm: 120
x = Saw()
section "verse" (4bars) {
    x [C3 _ _ _]
}
"#,
            "#",
        ),
        (
            "r08_section_call_string",
            r#"bpm: 120
x = Saw()
section("verse", bars: 4) {
    x [C3 _ _ _]
}
"#,
            "#",
        ),
        (
            "r08_pickup_block",
            r#"bpm: 120
x = Saw()
#v 4bars {
    x [C3 _ _ _]
    pickup(1bar) {
        x [G3 _ _ _]
    }
}
"#,
            "last",
        ),
        // Row 9 (SPEC.md:1134)
        (
            "r09_transition_stmt",
            r#"bpm: 120
x = Saw()
#v 4bars {
    transition(#riser)
    x [C3 _ _ _]
}
"#,
            "transition:",
        ),
        (
            "r09_cue_stmt",
            r#"bpm: 120
x = Saw()
#v 4bars {
    x [C3 _ _ _]
}
cue #v
"#,
            "live",
        ),
        // Row 10 (SPEC.md:1135)
        (
            "r10_kit_stmt",
            r#"bpm: 120
kit #punchy_dance
kick [x _ _ _]
"#,
            "kit:",
        ),
        (
            "r10_drumkit_call",
            r#"bpm: 120
drumkit(#punchy_dance)
kick [x _ _ _]
"#,
            "kit:",
        ),
        // Row 12 (SPEC.md:1137)
        (
            "r12_unit_2sec",
            r#"bpm: 120
x = Saw(release: 2sec)
x [C3 _ _ _]
"#,
            "2s",
        ),
        (
            "r12_unit_secs",
            r#"bpm: 120
x = Saw(release: 2secs)
x [C3 _ _ _]
"#,
            "2s",
        ),
        (
            "r12_unit_2bt",
            r#"bpm: 120
x = Saw().delay(time: 2bt)
x [C3 _ _ _]
"#,
            "beats",
        ),
        (
            "r12_unit_dotted",
            r#"bpm: 120
x = Saw().delay(time: 1dotted)
x [C3 _ _ _]
"#,
            "3/8",
        ),
        (
            "r12_unit_triplet",
            r#"bpm: 120
x = Saw().delay(time: 1triplet)
x [C3 _ _ _]
"#,
            "/8t",
        ),
        (
            "r12_unit_120bpm",
            r#"bpm: 120bpm
x = Saw()
x [C3 _ _ _]
"#,
            "120",
        ),
        // Row 13 (SPEC.md:1138)
        (
            "r13_dot_filter_mode",
            r#"bpm: 120
x = Saw().filter(cutoff: 800hz, mode: #lp)
x [C3 _ _ _]
"#,
            ".lpf",
        ),
        // Row 15 (SPEC.md:1140)
        (
            "r15_clip_fade",
            r#"bpm: 120
x = Audio("vocal_chop_1.wav")
x.clip_fade(1bar)
"#,
            "song",
        ),
        (
            "r15_clip_gain",
            r#"bpm: 120
x = Audio("vocal_chop_1.wav")
x.clip_gain(-3db)
"#,
            "song",
        ),
        (
            "r15_clip_mute",
            r#"bpm: 120
x = Audio("vocal_chop_1.wav")
x.clip_mute()
"#,
            "song",
        ),
        (
            "r15_clip_slip",
            r#"bpm: 120
x = Audio("vocal_chop_1.wav")
x.clip_slip(1beat)
"#,
            "song",
        ),
        (
            "r15_automate_clip",
            r#"bpm: 120
x = Saw()
automate(x.cutoff, 200hz, 2khz)
x [C3 _ _ _]
"#,
            "song",
        ),
        (
            "r15_master_tempo_ramp",
            r#"bpm: 120
x = Saw()
master.tempo_ramp(120, 140, 4bars)
x [C3 _ _ _]
"#,
            "song",
        ),
        (
            "r15_gain_db_fn",
            r#"bpm: 120
x = Saw()
x.gain_db(-3)
x [C3 _ _ _]
"#,
            ".gain",
        ),
        // Row 16 (SPEC.md:1141)
        (
            "r16_toplevel_param_assign",
            r#"bpm: 120
x = Saw()
x.cutoff = 1khz
x [C3 _ _ _]
"#,
            "declaration",
        ),
        // Row 17 (SPEC.md:1142)
        (
            "r17_preset_gt_pipe",
            r#"bpm: 120
preset ch = > Chorus(0.3) > Reverb(0.3)
x = Saw()
x [C3 _ _ _]
"#,
            ".chorus",
        ),
        (
            "r17_duck_bracket",
            r#"bpm: 120
k = Drum(#kick)
b = Saw()
k.duck [b]
k [x _ _ _]
b [C2 _ _ _]
"#,
            ".duck(",
        ),
        // Row 22 (SPEC.md:1147)
        (
            "r22_pl_key_arg",
            r#"bpm: 120
x = Saw().pitch_lock(#scale, key: #c)
x [C3 _ _ _]
"#,
            "root",
        ),
        (
            "r22_pl_formant_shift_arg",
            r#"bpm: 120
x = Saw().pitch_lock(#scale, formant_shift: 2)
x [C3 _ _ _]
"#,
            "formant",
        ),
        (
            "r22_pl_pitch_shift_arg",
            r#"bpm: 120
x = Saw().pitch_lock(#scale, pitch_shift: 2)
x [C3 _ _ _]
"#,
            "transpose",
        ),
        (
            "r22_chord_colon_step",
            r#"bpm: 120
x = Saw()
x [chord:Cm9]
"#,
            "harmony",
        ),
        // Row 25 (SPEC.md:1150)
        (
            "r25_macro_pattern",
            r#"bpm: 120
k = Drum(#kick)
macro p = [X _ _ _]
k p
"#,
            "p =",
        ),
    ];

    assert_eq!(cases.len(), 58, "Expected all 58 Round-2 Appendix B probes");
    for &(name, src, hint) in cases {
        assert_removed_spelling_error(name, src, hint);
    }
}

#[test]
fn round2_canonical_counterparts_compile_with_zero_diagnostics() {
    let src = r#"
bpm: 120
root: C3
scale: #minor
kit: #punchy_dance

preset ch = .chorus(0.3).reverb(0.3)
lead = Saw(cutoff: 800hz, release: 2s).pitch_lock(#scale, root: #c, formant: 2, transpose: 2)
chop = Sample("vocal_chop_1.wav", dur: 2bars).slice(8)
bass = Saw(cutoff: 300hz)
kick.duck(bass)

macro brightness = 0.5 {
    lead.cutoff: 300hz..2.4khz
}

notes = [1, 2, 3, 4].filter(n => n > 2)

#verse 4bars transition: #riser {
    harmony [Cm9:2bars Fm9:2bars]
    kick [X _ x?0.5 _  x?1st _ x?fill _]
    lead [C3@0 C3@0.8 C3@1 ~  Eb3? C3~ G3 _]/8t
    lead.cutoff [400hz 800hz 1.2khz 600hz]
    lead.cutoff = 900hz
    bass [C2 E2 G2 C3].vel(0.4 -> 1.0)
    chop [0 1 2 3].vel([0.8 0.5 0.9 0.6]).gate(0.75)
    bpm = bpm * 1
    last(1bar) {
        snare [x x x X]
    }
}

#chorus < #verse {
    lead [G3 C4 Eb4 G4].vel(0.85)
}

song {
    #verse
    #chorus
}
"#;
    assert_compiles_zero_diags("round2_canonical_counterparts", src);
}

#[test]
fn f01_preserved_canonical_routing_and_wgsl_let_bindings_compile_cleanly() {
    let canonical_src = r#"
bpm: 120
kick = Drum(#kick)
bass = Saw(cutoff: 220hz).compress(ratio: 4, thresh: -18db)
amp_bus = Amplifier(gain: 0.9)
osc_sink = OscOut(target: "127.0.0.1:9000", address: "/kick")

kick -> bass.compress.sidechain
kick > amp_bus
kick -> osc_sink

fn pulse_shader(p, t) {
    let r = length(p)
    let glow_amt = kick.env * 0.5 + r * 0.2
    vec3(glow_amt, glow_amt * 0.5, r)
}

_viz = VideoOut(shader: pulse_shader)

kick [x _ x _]
bass [C2 _ G1 _]
"#;
    assert_compiles_zero_diags("canonical_routing_and_wgsl_let", canonical_src);
}

#[test]
fn f03_unknown_voice_sample_audio_looper_args_rejected_with_error() {
    assert_strict_error(
        "unknown_voice_arg_bare",
        r#"bpm: 120
_v = Voice(totally_unknown_param: 0.5)
"#,
    );
    assert_strict_error(
        "unknown_voice_arg",
        r#"bpm: 120
v = Voice(model: #formant, totally_unknown_param: 0.5)
v [C4 _ _ _]
"la"
"#,
    );
    assert_strict_error(
        "unknown_sample_arg",
        r#"bpm: 120
s = Sample("assets/samples/vocal_chop_1.wav", totally_unknown_param: 0.5)
s [C3 _ _ _]
"#,
    );
    assert_strict_error(
        "unknown_audio_arg",
        r#"bpm: 120
_a = Audio(in: 1, totally_unknown_param: 0.5)
"#,
    );
    assert_strict_error(
        "unknown_looper_arg",
        r#"bpm: 120
_l = Looper(dur: 4bars, totally_unknown_param: 0.5)
"#,
    );
}

#[test]
fn f03_all_18_tag_enum_domains_reject_unknown_tags_and_accept_canonical_tags() {
    let invalid_tag_cases: &[(&str, &str)] = &[
        (
            "1_saw_waveform",
            r#"bpm: 120
x = Saw(waveform: #fake_wave)
x [C3 _ _ _]
"#,
        ),
        (
            "2_polysynth_waveform",
            r#"bpm: 120
x = PolySynth(waveform: #fake_wave)
x [C3 _ _ _]
"#,
        ),
        (
            "3_polysynth_filter_type",
            r#"bpm: 120
x = PolySynth(filter_type: #fake_filter)
x [C3 _ _ _]
"#,
        ),
        (
            "4_drum_voice",
            r#"bpm: 120
d = Drum(#fake_drum_voice)
d [x _ _ _]
"#,
        ),
        (
            "5_noise_color",
            r#"bpm: 120
n = Noise(#fake_color)
n [x _ _ _]
"#,
        ),
        (
            "6_distortion_mode",
            r#"bpm: 120
x = Saw().distortion(#fake_dist_mode)
x [C3 _ _ _]
"#,
        ),
        (
            "7_lfo_shape",
            r#"bpm: 120
w = Lfo(rate: 2hz, shape: #fake_shape)
x = Saw(cutoff: 800hz)
w * 100hz -> x.cutoff
x [C3 _ _ _]
"#,
        ),
        (
            "8_voice_preset",
            r#"bpm: 120
v = Voice(voice: #fake_singer, model: #formant)
v [C4 _ _ _]
"la"
"#,
        ),
        (
            "9_voice_model",
            r#"bpm: 120
v = Voice(model: #fake_engine)
v [C4 _ _ _]
"la"
"#,
        ),
        (
            "10_voice_vowel",
            r#"bpm: 120
v = Voice(model: #formant, vowel: #fake_vowel)
v [C4 _ _ _]
"la"
"#,
        ),
        (
            "11_pitch_lock_mode",
            r#"bpm: 120
x = Saw().pitch_lock(#fake_pl_mode)
x [C3 _ _ _]
"#,
        ),
        (
            "12_audio_warp",
            r#"bpm: 120
_a = Audio("assets/samples/vocal_chop_1.wav", warp: #fake_warp)
"#,
        ),
        (
            "13_sample_rr_mode",
            r#"bpm: 120
s = Sample("assets/samples/vocal_chop_1.wav", rr_mode: #fake_rr)
s [C3 _ _ _]
"#,
        ),
        (
            "14_video_out_theme",
            r#"bpm: 120
_v = VideoOut(theme: #fake_theme)
"#,
        ),
        (
            "15_video_out_scene",
            r#"bpm: 120
v = VideoOut()
#intro 4bars {
    v #fake_scene
}
"#,
        ),
        (
            "16_arp_mode",
            r#"bpm: 120
x = Saw()
x [C3 E3 G3].arp(#fake_arp_mode)
"#,
        ),
        (
            "17_groove_header",
            r#"bpm: 120
groove: #fake_groove
x = Saw()
x [C3 _ _ _]
"#,
        ),
        (
            "18_kit_header",
            r#"bpm: 120
kit: #fake_kit_9999
kick [x _ _ _]
"#,
        ),
        (
            "19_section_transition",
            r#"bpm: 120
x = Saw()
#intro 4bars transition: #fake_transition {
    x [C3 _ _ _]
}
"#,
        ),
        (
            "20_mastering_header",
            r#"bpm: 120
mastering: #fake_mastering
x = Saw()
x [C3 _ _ _]
"#,
        ),
    ];

    for &(name, src) in invalid_tag_cases {
        assert_strict_error(name, src);
    }

    for filter_tag in [
        "#svf",
        "#ladder",
        "#ladder12",
        "#ladder18",
        "#ladder24",
        "#diode",
        "#sallen_key",
        "#sallen_key_hp",
        "#morph",
    ] {
        let src = format!(
            r#"bpm: 120
x = Saw(filter_type: {filter_tag}).lpf(1.2khz, type: {filter_tag})
x [C3 _ _ _]
"#
        );
        assert_compiles_zero_diags(&format!("valid_filter_{filter_tag}"), &src);
    }

    for mastering_tag in [
        "#auto",
        "#raw",
        "#club",
        "#deep_house",
        "#dub_techno",
        "#lofi",
        "#boom_bap",
        "#ambient",
        "#mobile",
    ] {
        let src = format!(
            r#"bpm: 120
mastering: {mastering_tag}
x = Saw()
x [C3 _ _ _]
"#
        );
        assert_compiles_zero_diags(&format!("valid_mastering_{mastering_tag}"), &src);
    }
}

#[test]
fn f03_unknown_song_live_sections_mix_channels_and_step_locks_rejected() {
    assert_strict_error(
        "unknown_section_in_song",
        r#"bpm: 120
x = Saw()
#intro 4bars {
    x [C3 _ _ _]
}
song {
    #intro
    #nonexistent_section
}
"#,
    );
    assert_strict_error(
        "unknown_section_in_song_track_row",
        r#"bpm: 120
x = Saw()
#intro 4bars {
    x [C3 _ _ _]
}
song {
    x 1 #nonexistent_section
}
"#,
    );
    assert_compiles_zero_diags(
        "valid_video_scene_in_song_track_row",
        r#"bpm: 120
x = Saw()
visuals = VideoOut()
#intro 4bars {
    x [C3 _ _ _]
    visuals #neon_tunnel
}
song {
    #intro
    visuals 1 #minimal_spline
}
"#,
    );
    assert_strict_error(
        "unknown_video_scene_in_song_track_row",
        r#"bpm: 120
x = Saw()
visuals = VideoOut()
#intro 4bars {
    x [C3 _ _ _]
}
song {
    #intro
    visuals 1 #fake_scene
}
"#,
    );
    assert_strict_error(
        "unknown_section_in_live",
        r#"bpm: 120
x = Saw()
#intro 4bars {
    x [C3 _ _ _]
}
live {
    loop #nonexistent_section
}
"#,
    );
    assert_strict_error(
        "unknown_channel_in_mix",
        r#"bpm: 120
x = Saw()
x [C3 _ _ _]
mix {
    nonexistent_track -3db
}
"#,
    );
    assert_strict_error(
        "unknown_step_lock_key",
        r#"bpm: 120
x = Saw()
x [C3(totally_fake_lock: 0.5) _ _ _]
"#,
    );
}

#[test]
fn f04_per_generator_parameter_validation_rejects_phantom_and_cross_module_params() {
    let rejected: &[(&str, &str)] = &[
        (
            "polysynth_warmth",
            r#"bpm: 120
x = Saw(warmth: 0.5)
x [C3 _ _ _]
"#,
        ),
        (
            "polysynth_sub_level",
            r#"bpm: 120
x = Saw(sub_level: 0.5)
x [C3 _ _ _]
"#,
        ),
        (
            "polysynth_sub_octave",
            r#"bpm: 120
x = Saw(sub_octave: -1)
x [C3 _ _ _]
"#,
        ),
        (
            "polysynth_pwm_rate",
            r#"bpm: 120
x = Pulse(pwm_rate: 2hz)
x [C3 _ _ _]
"#,
        ),
        (
            "polysynth_pwm_depth",
            r#"bpm: 120
x = Pulse(pwm_depth: 0.4)
x [C3 _ _ _]
"#,
        ),
        (
            "polysynth_filter_slope",
            r#"bpm: 120
x = Saw(filter_slope: 24)
x [C3 _ _ _]
"#,
        ),
        (
            "synth_sub_octave",
            r#"bpm: 120
x = Synth(sub_octave: -2)
x [C3 _ _ _]
"#,
        ),
        (
            "synth_pwm_rate",
            r#"bpm: 120
x = Synth(pwm_rate: 2hz)
x [C3 _ _ _]
"#,
        ),
        (
            "synth_pwm_depth",
            r#"bpm: 120
x = Synth(pwm_depth: 0.4)
x [C3 _ _ _]
"#,
        ),
        (
            "noise_fm_depth",
            r#"bpm: 120
n = Noise(#pink, fm_depth: 0.5)
n [x _ _ _]
"#,
        ),
    ];
    for &(name, src) in rejected {
        assert_strict_error(name, src);
    }

    assert_compiles_zero_diags(
        "polysynth_and_synth_real_curves",
        r#"bpm: 120
a = Saw(mode: #mono, attack_curve: -0.4, decay_curve: -0.5, release_curve: -0.5)
b = Synth(mode: #legato, sub_level: 0.35, attack_curve: -0.3, decay_curve: -0.5, release_curve: -0.5)
a [C3 _ E3 _]
b [C2 _ G2 _]
"#,
    );
}
