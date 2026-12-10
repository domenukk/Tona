//! Per-module bridge parameter allowlists without wildcard prefix catch-alls.

pub(super) const MASTER_BUS_BRIDGE_PARAMS: &str = "preset style master_gain tuning_a4_hz sc_hpf sidechain_hpf eq_off eq_low_gain eq_low_freq eq_mid_gain eq_mid_freq eq_mid_q eq_peak1_gain eq_peak1_freq eq_peak1_q eq_peak2_gain eq_peak2_freq eq_peak2_q eq_high_gain eq_high_freq comp_off comp_thresh comp_threshold comp_ratio comp_attack comp_release comp_makeup comp_knee comp_mix comp_sc_hpf limiter_off limiter_ceiling limiter_thresh limiter_threshold limiter_release limiter_lookahead limiter_oversample maximizer_off maximizer_drive maximizer_ceiling maximizer_release loudness_off loudness_target loudness_range balance_off balance_low_max balance_mud_max balance_high_min exciter_off exciter_drive exciter_freq exciter_mix mono_off mono_crossover mono_amount mono_width";

const EQ_BRIDGE_PARAMS: &str = "low low_gain low_freq low_frequency low_q low_shape low_cut low_shelf mid mid_gain mid_freq mid_frequency mid_q mid_shape peak1_shape peak2_shape low_mid low_mid_gain low_mid_freq low_mid_q high_mid high_mid_gain high_mid_freq high_mid_q high high_gain high_freq high_frequency high_q high_shape high_cut high_shelf eq_low_gain eq_low_freq eq_mid_gain eq_mid_freq eq_mid_q eq_peak1_gain eq_peak1_freq eq_peak1_q eq_peak2_gain eq_peak2_freq eq_peak2_q eq_high_gain eq_high_freq freq frequency q";

const MULTIBAND_COMP_BRIDGE_PARAMS: &str = "crossover crossover1 crossover2 crossover3 crossover_f1 crossover_f2 crossover_f3 low_crossover mid_crossover high_crossover low_mid_crossover mid_high_crossover thresh threshold ratio attack release makeup knee auto_makeup auto_release lookahead lookahead_ms sidechain sc sidechain_hpf sc_hpf sc_hpf_hz sc_filter_mode sc_listen detection_mode det_mode rms_window_ms drive drv mode type mix amount oversample oversample_mode";

const MULTIBAND_PREFIXES: &[&str] = &[
    "l_",
    "m_",
    "lm_",
    "hm_",
    "h_",
    "low_",
    "mid_",
    "low_mid_",
    "high_mid_",
    "high_",
];

const MULTIBAND_SUFFIXES: &[&str] = &[
    "thresh",
    "threshold",
    "ratio",
    "attack",
    "release",
    "makeup",
    "gain",
    "knee",
    "solo",
    "mute",
    "bypass",
    "mix",
];

const COMP_BRIDGE_PARAMS: &str = "thresh threshold ratio attack release makeup knee range auto_makeup auto_release detection_mode det_mode rms_window_ms lookahead lookahead_ms sidechain sc sidechain_hpf sc_hpf sc_hpf_hz sc_filter_mode sc_listen drive drv mode type mix amount speed oversample oversample_mode";

pub(super) const SAMPLER_SLICE_LOOP_PARAMS: &str = "slice slices slice_count slice_index slice_start slice_end slice_len slice_mode slice_offset slice_root_note loop loop_mode loop_start loop_end loop_len loop_length loop_bars loop_beats loop_crossfade clip_gain clip_start clip_end clip_loop clip_mute clip_reverse clip_fade_in clip_fade_out clip_pitch clip_bpm clip_warp voice_mode voice_preset voice_model voice_text type voice model vowel formant formant_scale formant_shift breath breathiness vibrato vibrato_rate vibrato_depth vibrato_delay timbre";

pub(super) const GRANULAR_BRIDGE_PARAMS: &str = "sample path file source grain_size grain_size_ms grain_density grain_pitch grain_spread grain_jitter grain_pos grain_rate grain_window grains max_grains position spray size density pitch pitch_shift pitch_offset pitch_spray pitch_spread pan_spray pos_jitter jitter transpose window envelope reverse reverse_prob gate spatial_mode x y z cutoff freq frequency res resonance drive drv lpf hpf filter_type volume";

fn is_valid_numbered_eq_band_param(p: &str, allow_dynamics: bool) -> bool {
    let rest = if let Some(r) = p.strip_prefix("band") {
        let r = r.strip_prefix('_').unwrap_or(r);
        let Some(first) = r.as_bytes().first() else {
            return false;
        };
        if !(b'1'..=b'8').contains(first) {
            return false;
        }
        &r[1..]
    } else if let Some(r) = p.strip_prefix("peak") {
        let r = r.strip_prefix('_').unwrap_or(r);
        let Some(first) = r.as_bytes().first() else {
            return false;
        };
        if !(b'1'..=b'4').contains(first) {
            return false;
        }
        &r[1..]
    } else {
        return false;
    };
    if rest.is_empty() {
        return true;
    }
    let Some(suffix) = rest.strip_prefix('_') else {
        return false;
    };
    matches!(
        suffix,
        "freq"
            | "frequency"
            | "gain"
            | "q"
            | "shape"
            | "type"
            | "mode"
            | "bypass"
            | "enable"
            | "enabled"
    ) || (allow_dynamics
        && matches!(
            suffix,
            "thresh" | "threshold" | "ratio" | "attack" | "release" | "range"
        ))
}

fn is_valid_multiband_band_param(p: &str) -> bool {
    MULTIBAND_PREFIXES.iter().any(|prefix| {
        p.strip_prefix(prefix)
            .is_some_and(|suffix| MULTIBAND_SUFFIXES.contains(&suffix))
    })
}

pub(super) fn is_valid_eq_or_dynamics_bridge_param(m: &str, p: &str) -> Option<bool> {
    match m {
        "eq" | "linearphaseeq" => Some(
            word_list_contains(EQ_BRIDGE_PARAMS, p) || is_valid_numbered_eq_band_param(p, false),
        ),
        "dynamiceq" => Some(
            word_list_contains(EQ_BRIDGE_PARAMS, p)
                || is_valid_numbered_eq_band_param(p, true)
                || matches!(
                    p,
                    "thresh"
                        | "threshold"
                        | "ratio"
                        | "attack"
                        | "release"
                        | "range"
                        | "sidechain"
                        | "sc"
                ),
        ),
        "djeq" => Some(matches!(
            p,
            "low"
                | "low_gain"
                | "low_freq"
                | "low_kill"
                | "mid"
                | "mid_gain"
                | "mid_freq"
                | "mid_kill"
                | "high"
                | "high_gain"
                | "high_freq"
                | "high_kill"
                | "crossover_low"
                | "crossover_high"
        )),
        "compressor" | "upwardcompressor" => Some(word_list_contains(COMP_BRIDGE_PARAMS, p)),
        "limiter" => Some(matches!(
            p,
            "ceiling"
                | "thresh"
                | "threshold"
                | "release"
                | "attack"
                | "lookahead"
                | "lookahead_ms"
                | "auto_release"
                | "drive"
                | "drv"
                | "makeup"
                | "knee"
                | "mode"
                | "type"
                | "oversample"
                | "oversample_mode"
        )),
        "gate" | "noisegate" => Some(matches!(
            p,
            "thresh"
                | "threshold"
                | "ratio"
                | "attack"
                | "hold"
                | "release"
                | "range"
                | "floor"
                | "hysteresis"
                | "lookahead"
                | "lookahead_ms"
                | "sidechain"
                | "sc"
                | "sidechain_hpf"
                | "sc_hpf"
                | "sc_listen"
                | "mode"
                | "type"
        )),
        "deesser" => Some(matches!(
            p,
            "thresh"
                | "threshold"
                | "freq"
                | "frequency"
                | "q"
                | "bandwidth"
                | "ratio"
                | "attack"
                | "release"
                | "amount"
                | "range"
                | "max_reduction"
                | "listen"
                | "sc_listen"
                | "mode"
                | "type"
        )),
        "transientshaper" => Some(matches!(
            p,
            "attack"
                | "sustain"
                | "release"
                | "punch"
                | "snap"
                | "speed"
                | "drive"
                | "drv"
                | "clip"
                | "lookahead"
                | "lookahead_ms"
                | "oversample"
                | "oversample_mode"
        )),
        "multibandcompressor" | "multibandcomp" => Some(
            word_list_contains(MULTIBAND_COMP_BRIDGE_PARAMS, p) || is_valid_multiband_band_param(p),
        ),
        "spectraldemask" => Some(matches!(p, "amount" | "bypass" | "sidechain" | "sc")),
        "spectralbalancer" => Some(matches!(
            p,
            "amount"
                | "speed"
                | "low"
                | "low_gain"
                | "mid"
                | "mid_gain"
                | "high"
                | "high_gain"
                | "crossover"
                | "crossover1"
                | "crossover2"
                | "mode"
                | "type"
                | "preset"
                | "sidechain"
                | "sc"
        )),
        _ => None,
    }
}

pub(super) fn is_valid_dirt_or_mod_bridge_param(m: &str, p: &str) -> Option<bool> {
    match m {
        "distortion" | "saturation" | "overdrive" => Some(matches!(
            p,
            "drive"
                | "drv"
                | "tone"
                | "cutoff"
                | "mode"
                | "model"
                | "type"
                | "bias"
                | "symmetry"
                | "amount"
                | "harmonics"
                | "ceiling"
                | "oversample"
                | "oversample_mode"
        )),
        "neuralamp" => Some(matches!(
            p,
            "model"
                | "model_path"
                | "nam_json"
                | "path"
                | "input_gain"
                | "in_gain"
                | "drive"
                | "output_gain"
                | "out_gain"
                | "gain"
                | "level"
                | "gate"
                | "threshold"
                | "noise_gate"
                | "bass"
                | "low"
                | "mid"
                | "treble"
                | "high"
                | "normalize"
                | "target_loudness"
                | "loudness"
                | "calibrate"
                | "calibration"
                | "input_dbu"
                | "oversample"
                | "stereo_mode"
                | "dual_mono"
                | "quality"
                | "slim"
                | "slimmable"
                | "dc_block"
                | "mix"
        )),
        "softclipper" => Some(matches!(
            p,
            "drive"
                | "drv"
                | "ceiling"
                | "thresh"
                | "threshold"
                | "knee"
                | "tone"
                | "mode"
                | "type"
                | "bias"
                | "oversample"
                | "oversample_mode"
        )),
        "wavefolder" => Some(matches!(
            p,
            "drive"
                | "drv"
                | "folds"
                | "symmetry"
                | "bias"
                | "tone"
                | "cutoff"
                | "amount"
                | "mode"
                | "type"
                | "oversample"
                | "oversample_mode"
        )),
        "bitcrusher" => Some(matches!(
            p,
            "bits"
                | "rate"
                | "downsample"
                | "drive"
                | "drv"
                | "tone"
                | "cutoff"
                | "jitter"
                | "dither"
                | "mode"
                | "type"
        )),
        "exciter" => Some(matches!(
            p,
            "drive"
                | "drv"
                | "freq"
                | "frequency"
                | "tone"
                | "amount"
                | "harmonics"
                | "mode"
                | "type"
                | "oversample"
                | "oversample_mode"
        )),
        "vinyl" | "lofideck" => Some(matches!(
            p,
            "wear"
                | "age"
                | "crackle"
                | "hiss"
                | "pops"
                | "dust"
                | "click"
                | "head_bump"
                | "bass"
                | "bump"
                | "noise"
                | "wow"
                | "wow_rate"
                | "wow_depth"
                | "flutter"
                | "flutter_rate"
                | "flutter_depth"
                | "drive"
                | "drv"
                | "tone"
                | "cutoff"
                | "rolloff"
                | "bits"
                | "rate"
                | "downsample"
                | "mode"
                | "model"
                | "type"
        )),
        "codecloss" => Some(matches!(
            p,
            "bitrate"
                | "kbps"
                | "bandwidth"
                | "bw"
                | "masking"
                | "packet_loss"
                | "drop"
                | "drops"
                | "jitter"
                | "rate"
                | "bits"
                | "tone"
                | "cutoff"
                | "amount"
                | "mode"
                | "model"
                | "type"
        )),
        "mid/side" | "mid_side" | "midside" => Some(matches!(
            p,
            "mid_gain" | "side_gain" | "width" | "wid" | "mode" | "type"
        )),
        "chorus" | "flanger" => Some(matches!(
            p,
            "rate"
                | "freq"
                | "frequency"
                | "depth"
                | "amount"
                | "feedback"
                | "fb"
                | "delay"
                | "width"
                | "wid"
                | "spread"
                | "voices"
                | "tone"
                | "warmth"
                | "bbd_warmth"
                | "shape"
                | "wave"
                | "waveform"
                | "mode"
                | "type"
                | "sync"
        )),
        "phaser" => Some(matches!(
            p,
            "rate"
                | "freq"
                | "frequency"
                | "depth"
                | "amount"
                | "feedback"
                | "fb"
                | "stages"
                | "center"
                | "spread"
                | "width"
                | "wid"
                | "shape"
                | "wave"
                | "waveform"
                | "mode"
                | "type"
                | "sync"
        )),
        "tremolo" | "autopan" => Some(matches!(
            p,
            "rate"
                | "freq"
                | "frequency"
                | "depth"
                | "amount"
                | "shape"
                | "wave"
                | "waveform"
                | "phase"
                | "width"
                | "wid"
                | "spread"
                | "smooth"
                | "sync"
                | "mode"
                | "type"
        )),
        "ringmodulator" => Some(matches!(
            p,
            "freq"
                | "frequency"
                | "rate"
                | "depth"
                | "amount"
                | "shape"
                | "wave"
                | "waveform"
                | "spread"
                | "mode"
                | "type"
        )),
        "frequencyshifter" => Some(matches!(
            p,
            "shift"
                | "freq"
                | "frequency"
                | "feedback"
                | "fb"
                | "spread"
                | "width"
                | "wid"
                | "direction"
                | "mode"
                | "type"
        )),
        "stereoimager" => Some(matches!(
            p,
            "width"
                | "wid"
                | "haas_ms"
                | "delay"
                | "freq_width"
                | "spread"
                | "crossover"
                | "mono_crossover"
                | "mono_amount"
                | "amount"
                | "mode"
                | "type"
        )),
        "monomaker" => Some(matches!(
            p,
            "crossover"
                | "freq"
                | "frequency"
                | "mono_crossover"
                | "mono_amount"
                | "mono_width"
                | "mono_off"
                | "amount"
                | "width"
                | "wid"
                | "slope"
                | "mode"
                | "type"
        )),
        _ => None,
    }
}

pub(super) const SAMPLER_BRIDGE_PARAMS: &str = "sample path file source soundfont sfz zones bars beats dur duration speed warp warp_mode warp_speed transient_loop_mode bpm source_bpm bpm_sync time_stretch pitch pitch_shift pitch_offset pitch_cents transpose fine cents detune cutoff freq frequency res resonance drive drv lpf hpf filter_type filter_attack filter_decay filter_sustain filter_release filter_env_amount filter_env filter_keytrack attack decay sustain release adsr env filter_adsr vel_curve vel_to_amp vel_to_cutoff vel_to_cutoff_st vel_to_filter_env vel_to_attack vel_to_sample_offset release_vel_to_release round_robin rr_mode sample_offset sample_start sample_end start end start_ratio end_ratio cross_fade fade_in fade_out reverse oneshot choke_group voices polyphony max_voices mode voice_mode legato layers quantize overdub record play markers position spray size density pitch_spray pan_spray pos_jitter pitch_spread volume in channel";

const POLYSYNTH_BRIDGE_PARAMS: &str = "wave waveform waveform_secondary patch patch_b osc osc1 osc2 osc_mix osc_detune voices polyphony max_voices mode voice_mode legato glide portamento unison spread detune detune_amt fine cents pitch poly_pitch freq frequency cutoff filter_cutoff res resonance filter_res filter_resonance drive drv saturation bark timbre mod_wheel tine_mix tine slop analog_slop osc_sync sync hard_sync fm_amount fm cross_mod filter_type filter_env filter_env_amount env_mod filter_attack filter_hold filter_decay filter_sustain filter_release filter_attack_curve filter_decay_curve filter_release_curve filter_keytrack filter_adsr attack poly_attack hold poly_hold decay poly_decay sustain poly_sustain release poly_release attack_curve decay_curve release_curve adsr env decay_keytrack pitch_attack pitch_decay pitch_sustain pitch_release pitch_env_amount pitch_drift lfo lfo_rate lfo_depth vibrato vibrato_rate vibrato_depth vibrato_delay tremolo_rate tremolo_depth pwm pw pulse_width width vel_to_amp vel_to_cutoff vel_to_cutoff_st vel_to_filter_env vel_to_attack vel_to_sample_offset release_vel_to_release vel_curve keyboard_pan mpe_bend mpe_p_gain aftertouch mpe_p_cutoff mpe_p_cut mod_pressure_to_cutoff mpe_t_cutoff mpe_t_cut mod_timbre_to_cutoff lpf hpf chorus";

const DRUM_MACHINE_BRIDGE_PARAMS: &str = "type sample sound kit voice pitch tune decay tone snap snappy punch comp brightness spread master_tune analog_drift drift accent choke choke_group noise fine model slice_start slice_len attack release lpf hpf vel voices rr_mode round_robin cutoff res drive drv";

const KICK_SYNTH_BRIDGE_PARAMS: &str = "trigger trig tune pitch freq frequency decay pitch_depth pitch_decay click drive drv analog_drift drift lpf hpf";

const SNARE_SYNTH_BRIDGE_PARAMS: &str = "trigger trig tune pitch freq frequency decay snappy noise snap noise_decay tone analog_drift drift lpf hpf";

const HIHAT_SYNTH_BRIDGE_PARAMS: &str =
    "trigger trig choke mode type decay tone freq cutoff analog_drift drift lpf hpf";

const CLAP_SYNTH_BRIDGE_PARAMS: &str =
    "trigger trig decay spread flam tone freq cutoff analog_drift drift lpf hpf";

const SYNTH_BRIDGE_PARAMS: &str = "wave waveform osc osc1 osc2 osc3 osc1_type osc2_type osc3_type osc1_waveform osc2_waveform osc3_waveform osc_mix osc_detune sub sub_osc sub_level voices polyphony max_voices mode voice_mode legato glide portamento unison spread detune fine cents pitch freq frequency cutoff res drive drv timbre noise pwm pw pulse_width width filter_type filter_env filter_env_amount env_mod filter_attack filter_hold filter_decay filter_sustain filter_release filter_attack_curve filter_decay_curve filter_release_curve filter_keytrack filter_adsr attack hold decay sustain release attack_curve decay_curve release_curve adsr env lfo lfo_rate lfo_depth lfo_shape lfo_dest lfo_sync vibrato vibrato_rate vibrato_depth vibrato_delay vel_to_amp vel_to_cutoff vel_to_cutoff_st vel_to_filter_env vel_to_attack vel_to_sample_offset release_vel_to_release vel_curve lpf hpf chorus";

const FM_BRIDGE_PARAMS: &str = "algo algorithm carrier ratio mod_ratio index mod_index depth fm_depth feedback fb voices polyphony max_voices mode voice_mode legato glide portamento detune fine cents pitch freq frequency cutoff res drive drv timbre filter_env filter_env_amount env_mod filter_adsr filter_attack filter_decay filter_sustain filter_release attack decay sustain release adsr env lfo_rate lfo_depth vibrato_rate vibrato_depth vibrato_delay spread stereo_spread vel_to_amp vel_to_cutoff lpf hpf chorus";

const WAVETABLE_BRIDGE_PARAMS: &str = "table sample path file position morph spectral_morph warp unison detune spread voices polyphony mode voice_mode legato glide portamento pitch freq frequency cutoff res drive drv filter_type filter_env filter_env_amount env_mod filter_adsr filter_attack filter_decay filter_sustain filter_release attack decay sustain release adsr env frame_size custom_table_size table_size window lfo_rate lfo_depth vibrato_rate vibrato_depth vel_to_amp vel_to_cutoff lpf hpf chorus";

const ADDITIVE_BRIDGE_PARAMS: &str = "harmonics partials tilt odd_even inharmonicity brightness morph decay attack sustain release adsr env voices polyphony detune spread pitch freq frequency cutoff res resonance drive drv lpf hpf";

const OSCILLATOR_BRIDGE_PARAMS: &str = "wave waveform shape type freq frequency pitch detune fine cents pwm pw pulse_width width phase sync";

const NOISE_BRIDGE_PARAMS: &str = "color type mode density crackle cutoff res resonance drive drv attack decay sustain release adsr env lpf hpf";

const MODAL_BRIDGE_PARAMS: &str = "material mat structure brightness damp damping decay release num_modes position voices pitch freq frequency res resonance drive drv cutoff lpf hpf filter_type";

const WAVEGUIDE_BRIDGE_PARAMS: &str = "damp damping brightness feedback fb feedback_tension tension stiffness pick_pos exciter body_size decay pitch pitch_offset freq frequency cutoff res resonance drive drv lpf hpf filter_type tone";

const PHASE_DISTORTION_BRIDGE_PARAMS: &str =
    "freq frequency morph dcw shape wave waveform res resonance env_depth env_rate lpf hpf";

const SUBHARMONIC_BRIDGE_PARAMS: &str = "freq frequency freq1 freq2 shape wave waveform lpf hpf";

const RESONATOR_BRIDGE_PARAMS: &str = "freq frequency pitch pitch_offset decay damp damping bright brightness material structure stiffness coupling position lpf hpf";

pub(super) fn word_list_contains(list: &str, word: &str) -> bool {
    list.split_whitespace().any(|w| w == word)
}

pub(super) fn is_valid_per_generator_bridge_param(m: &str, p: &str) -> bool {
    match m {
        "polysynth" => word_list_contains(POLYSYNTH_BRIDGE_PARAMS, p),
        "synth" => word_list_contains(SYNTH_BRIDGE_PARAMS, p),
        "fm" => word_list_contains(FM_BRIDGE_PARAMS, p),
        "wavetable" => word_list_contains(WAVETABLE_BRIDGE_PARAMS, p),
        "additive" => word_list_contains(ADDITIVE_BRIDGE_PARAMS, p),
        "oscillator" => word_list_contains(OSCILLATOR_BRIDGE_PARAMS, p),
        "noise" => word_list_contains(NOISE_BRIDGE_PARAMS, p),
        "modalsynth" => word_list_contains(MODAL_BRIDGE_PARAMS, p),
        "resonator" => word_list_contains(RESONATOR_BRIDGE_PARAMS, p),
        "waveguide" => word_list_contains(WAVEGUIDE_BRIDGE_PARAMS, p),
        "phasedistortion" => word_list_contains(PHASE_DISTORTION_BRIDGE_PARAMS, p),
        "subharmonic" => word_list_contains(SUBHARMONIC_BRIDGE_PARAMS, p),
        "drummachine" | "drumrack" => word_list_contains(DRUM_MACHINE_BRIDGE_PARAMS, p),
        "kicksynth" => word_list_contains(KICK_SYNTH_BRIDGE_PARAMS, p),
        "snaresynth" => word_list_contains(SNARE_SYNTH_BRIDGE_PARAMS, p),
        "hihatsynth" => word_list_contains(HIHAT_SYNTH_BRIDGE_PARAMS, p),
        "clapsynth" => word_list_contains(CLAP_SYNTH_BRIDGE_PARAMS, p),
        "vectorsynth" | "wavefieldsynthesis" => matches!(p, "lpf" | "hpf"),
        _ => false,
    }
}
