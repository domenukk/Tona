//! Klatt `formant_v7` cycle-cached Fant-LF + band-progressive HNR aperiodicity + phase-coherent
//! 5-formant cascade/parallel singing engine with pure `KLGLOTT88` `AH` `/h/` + `[ɦ]`, homorganic
//! geminate suppression, preconsonantal coda stop softening, Japanese mora phonology, and a
//! 6-singer stereo `#choir`.

use alloc::{string::String, vec::Vec};
use core::f32::consts::{PI, TAU};

use fast_rands::{Rand, StdRand};

use super::{
    SungSyllableNote, VoicePreset, VoiceSynthConfig,
    choir_ensemble::{
        CHOIR_ATTACK_SEC, CHOIR_COARTIC_SEC, CHOIR_LEGATO_FLOOR, CHOIR_RELEASE_SEC,
        CHOIR_VOICE_COUNT, ChoirFrameParams, ChoirSingerState, init_choir_singers,
        soften_target_for_choir, step_choir_singers,
    },
    effective_tract_scale,
    formant_consonants::{ConsonantFrame, ConsonantSynthState, SyllableSegmentTiming},
    formant_tract::{
        FantLfCycleCoeffs, FiveFormantTract, SingerVoiceProfile, TractExcitation,
        adapt_glottal_shape, compute_expressive_singing_f0, evaluate_coarticulated_target,
        singer_voice_profile,
    },
    is_pure_vowel_symbol,
    japanese_mora::parse_japanese_mora,
    phonology::{
        ConsonantManner, FiveFormantTarget, FormantSyllablePlan, NUM_TRACT_FORMANTS,
        analyze_formant_syllable, resolve_named_five_formants,
    },
    phonology_japanese::{formant_plan_from_japanese_mora, should_use_japanese_formant_phonology},
    remove_dc_slice_in_place,
};
use crate::fast_math::{db_to_linear, ext::MissingFloatExt};

const MAX_VIBRATO_DEPTH_SEMITONES: f32 = 2.0;
const MAX_BREATHINESS: f32 = 1.0;
const MIN_NOTE_DURATION_SEC: f32 = 0.01;
const MIN_VELOCITY_GAIN: f32 = 0.15;
const MAX_VELOCITY_GAIN: f32 = 1.0;
const LEGATO_MAX_GAP_SEC: f32 = 0.022;
const LEGATO_PORTAMENTO_SEC: f32 = 0.066;
const LEGATO_PORTAMENTO_MAX_FRAC: f32 = 0.24;
const CHOIR_GLIDE_SEC: f32 = 0.044;
const PHRASE_SCOOP_MIN_NOTE_SEC: f32 = 0.18;
/// Physiological cycle-synchronous `1/f` micro-jitter, shimmer, and open-quotient (`O_q`) flutter
/// breaking deterministic metallic comb periodicity while keeping high-register vowel placement clean.
const CYCLE_VAR_POLE: f32 = 0.62;
const CYCLE_JITTER_DRIVE: f32 = 0.0028;
const CYCLE_JITTER_MAX: f32 = 0.0020;
const CYCLE_JITTER_LOW_REG_EXTRA: f32 = 0.0018;
const CYCLE_SHIMMER_DRIVE_DB: f32 = 0.36;
const CYCLE_SHIMMER_MAX_DB: f32 = 0.28;
const CYCLE_SHIMMER_LOW_REG_EXTRA_DB: f32 = 0.26;
const CYCLE_OQ_FLUTTER_DRIVE: f32 = 0.012;
const CYCLE_OQ_FLUTTER_MAX: f32 = 0.009;
const CYCLE_OQ_LOW_REG_EXTRA: f32 = 0.016;
const CYCLE_LOW_REG_PIVOT_HZ: f32 = 225.0;
const CYCLE_LOW_REG_SPAN_HZ: f32 = 135.0;
/// Subtle asynchronous expressive `F1/F2` jaw/tongue micro-motion eliminating frozen resonances.
const EXPRESSIVE_F1_MICRO_DEPTH: f32 = 0.0062;
const EXPRESSIVE_F2_MICRO_DEPTH: f32 = 0.0052;
const TRACT_SMOOTH_TAU_SEC: f32 = 0.009;
const LEGATO_VELOCITY_RAMP_SEC: f32 = 0.010;
const LEGATO_VELOCITY_RAMP_MAX_NOTE_FRAC: f32 = 0.50;
const SOLO_ATTACK_SEC: f32 = 0.022;
const SOLO_RELEASE_SEC: f32 = 0.038;
const SOLO_LEGATO_FLOOR: f32 = 0.80;
/// Boundary micro-guard (`4 ms`) preserving crisp word-final release taps and `/h/` attacks.
const CONSONANT_EDGE_GUARD_SEC: f32 = 0.004;
/// Preconsonantal stop release softening (`"mid-night"`, `"night light"`, `"dark night"`).
const PRECONSONANTAL_CODA_TAP_SCALE: f32 = 0.42;
/// Pre-beat consonant lead-in bounds keeping `[0.80, 0.94]s` `"ka"` pure vowel and rests open.
const FORMANT_MAX_ONSET_BORROW_SHARE: f32 = 0.28;
const FORMANT_MAX_ONSET_BORROW_SEC: f32 = 0.056;
const FORMANT_MIN_VOWEL_CORE_SEC: f32 = 0.032;
const FORMANT_CODA_GUARD_SEC: f32 = 0.005;
const PER_NOTE_PEAK_CLAMP: f32 = 0.98;
const ACCUMULATED_SOFT_LIMIT_KNEE: f32 = 0.88;
const ACCUMULATED_PEAK_CEILING: f32 = 0.98;
const SOLO_TRACT_MAKEUP_GAIN: f32 = 1.88;
const SOLO_AH_ASPIR_DRIVE: f32 = 1.65;
const SOLO_DIRECT_AIR_MIX: f32 = 0.58;
const SOLO_FRICATION_MIX: f32 = 0.74;
const CHOIR_FRICATION_MIX: f32 = 0.46;
const FORMANT_PRNG_SEED: u64 = 0x4348_4F49_525F_4C46;
const BIPOLAR_SCALE: f64 = 2.0;
const BIPOLAR_OFFSET: f64 = 1.0;
/// Minimum and maximum vocal F0 clamp bounds (Hz, supporting up to operatic `E6`/`C7`).
pub(super) const MIN_F0_HZ: f32 = 30.0;
pub(super) const MAX_F0_HZ: f32 = 2_200.0;
pub(super) const NYQUIST_F0_FRAC: f32 = 0.42;
pub(super) const MIN_SAFE_SR_HZ: f32 = 8_000.0;
const CONCERT_A4_HZ: f32 = 440.0;
const CONCERT_A4_MIDI: f32 = 69.0;
const SEMITONES_PER_OCTAVE: f32 = 12.0;
pub(super) const CENTS_PER_SEMITONE: f32 = 100.0;

#[inline]
#[must_use]
pub(super) fn one_pole_coeff(cutoff_hz: f32, sr: f32) -> f32 {
    (1.0 - libm::expf(-TAU * cutoff_hz / sr.max(MIN_SAFE_SR_HZ))).clamp(0.001, 0.85)
}

#[inline]
#[must_use]
pub(super) fn soft_limit_accumulated_sample(sample: f32) -> f32 {
    const HEADROOM: f32 = ACCUMULATED_PEAK_CEILING - ACCUMULATED_SOFT_LIMIT_KNEE;
    if !sample.is_finite() {
        return 0.0;
    }
    let abs_s = sample.abs();
    if abs_s <= ACCUMULATED_SOFT_LIMIT_KNEE {
        return sample;
    }
    let compressed = ACCUMULATED_SOFT_LIMIT_KNEE
        + HEADROOM * libm::tanhf((abs_s - ACCUMULATED_SOFT_LIMIT_KNEE) / HEADROOM);
    libm::copysignf(compressed, sample)
}

#[inline]
#[must_use]
fn smoothed_cosine_ramp(local_sec: f32, ramp_sec: f32, start_val: f32, target_val: f32) -> f32 {
    if ramp_sec > 1.0e-5 && local_sec < ramp_sec {
        let u = (local_sec / ramp_sec).clamp(0.0, 1.0);
        start_val + (target_val - start_val) * 0.5 * (1.0 - libm::cosf(u * PI))
    } else {
        target_val
    }
}

/// Persistent synthesizer state across a rendered phrase.
struct FormantSingerState {
    glottal_phase: f32,
    lf_coeffs: FantLfCycleCoeffs,
    lf_ready: bool,
    cycle_jitter_state: f32,
    cycle_shimmer_state: f32,
    cycle_oq_state: f32,
    cycle_jitter_mult: f32,
    cycle_shimmer_gain: f32,
    cycle_oq_delta: f32,
    choir_singers: [ChoirSingerState; CHOIR_VOICE_COUNT],
    choir_lp: (f32, f32),
    rng: StdRand,
    tract_solo: FiveFormantTract,
    cons_synth: ConsonantSynthState,
    smoothed_freqs: [f32; NUM_TRACT_FORMANTS],
    smoothed_bws: [f32; NUM_TRACT_FORMANTS],
    smoothed_par_gains: [f32; NUM_TRACT_FORMANTS],
    tract_alpha: f32,
}

impl FormantSingerState {
    fn new(init: FiveFormantTarget, tract_scale: f32, is_choir: bool, sr: f32) -> Self {
        let base_target = if is_choir {
            soften_target_for_choir(init)
        } else {
            init
        };
        let mut smoothed_freqs = [0.0_f32; NUM_TRACT_FORMANTS];
        for (dst, &f) in smoothed_freqs.iter_mut().zip(&base_target.freqs_hz) {
            *dst = f * tract_scale;
        }
        let smooth_tau = if is_choir {
            CHOIR_COARTIC_SEC
        } else {
            TRACT_SMOOTH_TAU_SEC
        };
        Self {
            glottal_phase: 0.0,
            lf_coeffs: FantLfCycleCoeffs::default(),
            lf_ready: false,
            cycle_jitter_state: 0.0,
            cycle_shimmer_state: 0.0,
            cycle_oq_state: 0.0,
            cycle_jitter_mult: 1.0,
            cycle_shimmer_gain: 1.0,
            cycle_oq_delta: 0.0,
            choir_singers: init_choir_singers(),
            choir_lp: (0.0, 0.0),
            rng: StdRand::with_seed(FORMANT_PRNG_SEED),
            tract_solo: FiveFormantTract::default(),
            cons_synth: ConsonantSynthState::default(),
            smoothed_freqs,
            smoothed_bws: base_target.bws_hz,
            smoothed_par_gains: base_target.parallel_gains,
            tract_alpha: (1.0 - libm::expf(-1.0 / (smooth_tau * sr.max(MIN_SAFE_SR_HZ))))
                .clamp(0.0002, 0.25),
        }
    }

    #[inline]
    fn next_white(&mut self) -> f32 {
        (self.rng.next_float() * BIPOLAR_SCALE - BIPOLAR_OFFSET) as f32
    }

    #[inline]
    fn update_cycle_micro_variation(&mut self, expressive: bool, inst_f0: f32) {
        if expressive {
            let low_reg =
                ((CYCLE_LOW_REG_PIVOT_HZ - inst_f0) / CYCLE_LOW_REG_SPAN_HZ).clamp(0.0, 1.0);
            let u_jit = self.next_white();
            let u_shim = self.next_white();
            let u_oq = self.next_white();
            self.cycle_jitter_state =
                CYCLE_VAR_POLE * self.cycle_jitter_state + (1.0 - CYCLE_VAR_POLE) * u_jit;
            self.cycle_shimmer_state =
                CYCLE_VAR_POLE * self.cycle_shimmer_state + (1.0 - CYCLE_VAR_POLE) * u_shim;
            self.cycle_oq_state =
                CYCLE_VAR_POLE * self.cycle_oq_state + (1.0 - CYCLE_VAR_POLE) * u_oq;
            let jit_max = CYCLE_JITTER_MAX + CYCLE_JITTER_LOW_REG_EXTRA * low_reg;
            let jit_drive = CYCLE_JITTER_DRIVE + CYCLE_JITTER_LOW_REG_EXTRA * 1.35 * low_reg;
            let shim_max = CYCLE_SHIMMER_MAX_DB + CYCLE_SHIMMER_LOW_REG_EXTRA_DB * low_reg;
            let shim_drive =
                CYCLE_SHIMMER_DRIVE_DB + CYCLE_SHIMMER_LOW_REG_EXTRA_DB * 1.35 * low_reg;
            let oq_max = CYCLE_OQ_FLUTTER_MAX + CYCLE_OQ_LOW_REG_EXTRA * low_reg;
            let oq_drive = CYCLE_OQ_FLUTTER_DRIVE + CYCLE_OQ_LOW_REG_EXTRA * 1.35 * low_reg;
            let jitter = (self.cycle_jitter_state * jit_drive).clamp(-jit_max, jit_max);
            let shimmer_db = (self.cycle_shimmer_state * shim_drive).clamp(-shim_max, shim_max);
            self.cycle_jitter_mult = 1.0 + jitter;
            self.cycle_shimmer_gain = db_to_linear(shimmer_db);
            self.cycle_oq_delta = (self.cycle_oq_state * oq_drive).clamp(-oq_max, oq_max);
        } else {
            self.cycle_jitter_mult = 1.0;
            self.cycle_shimmer_gain = 1.0;
            self.cycle_oq_delta = 0.0;
        }
    }
}

/// Per-note synthesized context passed into the sample loop.
struct NoteRenderSpec {
    start_frame: usize,
    end_frame: usize,
    lead_frames: usize,
    dur_sec: f32,
    start_hz: f32,
    target_hz: f32,
    glide_dur_sec: f32,
    enable_scoop: bool,
    is_legato_in: bool,
    is_legato_out: bool,
    start_vel: f32,
    target_vel: f32,
    vel_ramp_sec: f32,
    vib_offset_sec: f32,
    plan: FormantSyllablePlan,
    timing: SyllableSegmentTiming,
}

/// Per-sample synthesis parameters for the solo Fant-LF vocal path.
#[derive(Clone, Copy)]
struct SoloSampleInputs {
    inst_f0: f32,
    tract_scale: f32,
    vel_gain: f32,
    breathiness: f32,
    sr: f32,
    oq: f32,
    tau: f32,
    soft_air_boost: f32,
    shaped_air: f32,
    glottal_aspir: f32,
    fric_sample: f32,
    adsr_env: f32,
    env_scale: f32,
    cons_vel_env: f32,
    expressive: bool,
}

#[inline]
#[must_use]
fn synthesize_solo_sample(
    state: &mut FormantSingerState,
    profile: SingerVoiceProfile,
    inp: &SoloSampleInputs,
    cons: &ConsonantFrame,
) -> (f32, f32) {
    let next_phase = state.glottal_phase + inp.inst_f0 / inp.sr;
    if !state.lf_ready {
        state.lf_coeffs = FantLfCycleCoeffs::new(inp.oq, inp.tau);
        state.lf_ready = true;
    }
    if next_phase >= 1.0 {
        state.glottal_phase = next_phase - MissingFloatExt::floor(next_phase);
        state.lf_coeffs = FantLfCycleCoeffs::new(inp.oq, inp.tau);
        state.update_cycle_micro_variation(inp.expressive, inp.inst_f0);
    } else {
        state.glottal_phase = next_phase;
    }

    let (glottal_lf, open_gate) = state.lf_coeffs.eval(state.glottal_phase);
    let fund_sine = libm::sinf(state.glottal_phase * TAU);
    let voiced_env = inp.adsr_env * state.cycle_shimmer_gain;
    let voiced_src = (glottal_lf * 0.94 + fund_sine * 0.06) * cons.voiced_gain * voiced_env;

    // `KLGLOTT88` squared open-phase aspiration + unmuted `cons_vel_env` `/h/` & VOT `AH` drive.
    let open_sq = open_gate * open_gate;
    let (sync_air, upper_aspir) = if inp.breathiness > 0.0 {
        let air = inp.shaped_air
            * inp.breathiness
            * profile.air_scale
            * inp.soft_air_boost
            * open_sq
            * cons.voiced_gain;
        (air, air * 0.88 * inp.env_scale)
    } else {
        (0.0, 0.0)
    };
    let h_gate = (1.0 - 0.52 * cons.voiced_gain) + 0.52 * cons.voiced_gain * open_sq;
    let h_aspir =
        inp.glottal_aspir * cons.tract_aspirate * h_gate * inp.cons_vel_env * SOLO_AH_ASPIR_DRIVE;
    let aspir_exc = sync_air * 0.42 * inp.env_scale + h_aspir;

    let (freqs, bws, par_gains) = (
        state.smoothed_freqs,
        state.smoothed_bws,
        state.smoothed_par_gains,
    );
    let tract_out = state.tract_solo.process(
        TractExcitation {
            voiced: voiced_src,
            aspir: aspir_exc,
            upper_aspir,
            fric: inp.fric_sample,
        },
        inp.inst_f0,
        (&freqs, &bws, &par_gains),
        cons,
        (
            inp.tract_scale,
            inp.vel_gain,
            inp.breathiness,
            profile,
            inp.sr,
        ),
    );
    let direct_air = sync_air * voiced_env * SOLO_DIRECT_AIR_MIX;
    // Saturate only the voiced/breath tract path; mix clean unclipped frication outside `tanh`.
    let vowel_out = libm::tanhf((tract_out * SOLO_TRACT_MAKEUP_GAIN + direct_air) * 0.92) * 0.88;
    let mono = soft_limit_accumulated_sample(vowel_out + inp.fric_sample * SOLO_FRICATION_MIX);
    (mono, mono)
}

#[inline]
#[must_use]
fn compute_note_frame_envelope(
    spec: &NoteRenderSpec,
    local_sec: f32,
    global_sec: f32,
    (attack_sec, release_sec, attack_floor, release_floor): (f32, f32, f32, f32),
    expressive: bool,
) -> (f32, f32, f32) {
    let vel_gain = smoothed_cosine_ramp(
        local_sec,
        spec.vel_ramp_sec,
        spec.start_vel,
        spec.target_vel,
    );
    let attack_env = smoothed_cosine_ramp(local_sec, attack_sec, attack_floor, 1.0);
    let release_env = if local_sec > spec.dur_sec - release_sec && release_sec > 1.0e-5 {
        let rem = ((spec.dur_sec - local_sec) / release_sec).clamp(0.0, 1.0);
        release_floor + (1.0 - release_floor) * 0.5 * (1.0 - libm::cosf(rem * PI))
    } else {
        1.0
    };
    let breath_swell = if expressive {
        1.0 + 0.022 * libm::sinf(TAU * 1.35 * global_sec + 0.6)
    } else {
        1.0
    };
    let gate_env = attack_env * release_env;
    (vel_gain, gate_env * vel_gain, breath_swell)
}

#[inline]
#[must_use]
fn step_sung_note_frame(
    state: &mut FormantSingerState,
    config: &VoiceSynthConfig,
    spec: &NoteRenderSpec,
    profile: SingerVoiceProfile,
    (frame_idx, attack_sec, release_sec, attack_floor, release_floor): (usize, f32, f32, f32, f32),
    (tract_scale, breathiness, vibrato_st, sr): (f32, f32, f32, f32),
) -> (f32, f32, f32) {
    let is_choir = config.voice == VoicePreset::Choir;
    let expressive = config.voice != VoicePreset::Robot && !is_choir && vibrato_st > 1.0e-4;
    let local_sec = (frame_idx - spec.start_frame) as f32 / sr;
    let global_sec = frame_idx as f32 / sr;
    let (vel_gain, env_scale, breath_swell) = compute_note_frame_envelope(
        spec,
        local_sec,
        global_sec,
        (attack_sec, release_sec, attack_floor, release_floor),
        expressive,
    );
    let vowel_local_sec = (local_sec - spec.timing.onset_sec).max(0.0);
    let vowel_dur_sec = (spec.dur_sec - spec.timing.onset_sec).max(MIN_NOTE_DURATION_SEC);
    let (inst_f0, vib_shimmer) = compute_expressive_singing_f0(
        (
            vowel_local_sec,
            global_sec,
            vowel_dur_sec,
            spec.vib_offset_sec,
        ),
        (
            spec.start_hz,
            spec.target_hz,
            spec.glide_dur_sec,
            spec.enable_scoop && !is_choir,
        ),
        (
            if is_choir { 0.0 } else { vibrato_st },
            profile.vibrato_rate_hz,
            state.cycle_jitter_mult,
            expressive,
            sr,
        ),
    );
    let mut target = evaluate_coarticulated_target(local_sec, spec.timing, &spec.plan);
    if is_choir {
        target = soften_target_for_choir(target);
    } else if expressive && local_sec >= spec.timing.onset_sec {
        target.freqs_hz[0] *=
            1.0 + EXPRESSIVE_F1_MICRO_DEPTH * libm::sinf(TAU * 1.63 * global_sec + 0.35);
        target.freqs_hz[1] *=
            1.0 - EXPRESSIVE_F2_MICRO_DEPTH * libm::sinf(TAU * 2.17 * global_sec + 1.85);
    }
    for k in 0..NUM_TRACT_FORMANTS {
        state.smoothed_freqs[k] +=
            state.tract_alpha * (target.freqs_hz[k] * tract_scale - state.smoothed_freqs[k]);
        state.smoothed_bws[k] += state.tract_alpha * (target.bws_hz[k] - state.smoothed_bws[k]);
        state.smoothed_par_gains[k] +=
            state.tract_alpha * (target.parallel_gains[k] - state.smoothed_par_gains[k]);
    }
    let white = state.next_white();
    let cons = state.cons_synth.process_frame(
        local_sec,
        spec.timing,
        &spec.plan,
        target.nasal_coupling,
        (white, tract_scale, sr),
    );
    let cons_edge_guard =
        smoothed_cosine_ramp(local_sec, CONSONANT_EDGE_GUARD_SEC, attack_floor, 1.0)
            * if local_sec > spec.dur_sec - CONSONANT_EDGE_GUARD_SEC {
                let rem = ((spec.dur_sec - local_sec) / CONSONANT_EDGE_GUARD_SEC).clamp(0.0, 1.0);
                release_floor + (1.0 - release_floor) * 0.5 * (1.0 - libm::cosf(rem * PI))
            } else {
                1.0
            };
    let cons_vel_env = cons_edge_guard * (0.38 + 0.62 * vel_gain);
    let fric_sample = cons.frication_out * cons_vel_env;
    let freqs = state.smoothed_freqs;
    let (out_l, out_r) = if is_choir {
        let choir_white = core::array::from_fn(|_| state.next_white());
        let choir_params = ChoirFrameParams {
            base_hz: inst_f0,
            vib_time_sec: local_sec + spec.vib_offset_sec,
            total_dur_sec: spec.dur_sec + spec.vib_offset_sec,
            vibrato_st,
            local_sec,
            is_legato_in: spec.is_legato_in,
            tract_scale,
            f1_s: freqs[0],
            f2_s: freqs[1],
            f3_s: freqs[2],
            breathiness,
            adsr_env: env_scale,
            cons_vel_env,
            sr,
        };
        let (cl, cr) = step_choir_singers(
            &mut state.choir_singers,
            &mut state.choir_lp,
            choir_white,
            &choir_params,
            &cons,
        );
        let fric_mix = fric_sample * CHOIR_FRICATION_MIX;
        (
            soft_limit_accumulated_sample(cl + fric_mix),
            soft_limit_accumulated_sample(cr + fric_mix),
        )
    } else {
        let (oq, tau) = adapt_glottal_shape(
            profile,
            (
                inst_f0,
                vel_gain,
                breathiness,
                sr,
                cons.oq_boost + state.cycle_oq_delta,
            ),
            (
                vowel_local_sec,
                vowel_dur_sec,
                spec.is_legato_in,
                spec.is_legato_out,
            ),
        );
        let soft_air_boost =
            1.0 + 0.55 * (1.0 - vel_gain) + 0.30 * ((inst_f0 - 300.0) / 500.0).clamp(0.0, 1.0);
        let shaped_air = if breathiness > 0.0 {
            state.cons_synth.process_breath_air(white, tract_scale, sr)
        } else {
            0.0
        };
        let glottal_aspir = if cons.tract_aspirate > 1.0e-6 {
            state.cons_synth.process_glottal_aspiration(white, sr)
        } else {
            0.0
        };
        let inp = SoloSampleInputs {
            inst_f0,
            tract_scale,
            vel_gain,
            breathiness,
            sr,
            oq,
            tau,
            soft_air_boost,
            shaped_air,
            glottal_aspir,
            fric_sample,
            adsr_env: env_scale * breath_swell * vib_shimmer,
            env_scale,
            cons_vel_env,
            expressive,
        };
        synthesize_solo_sample(state, profile, &inp, &cons)
    };
    (out_l, out_r, vel_gain)
}

fn render_single_sung_note(
    state: &mut FormantSingerState,
    config: &VoiceSynthConfig,
    spec: &NoteRenderSpec,
    (tract_scale, breathiness, vibrato_st, sr): (f32, f32, f32, f32),
    left: &mut [f32],
    right: &mut [f32],
) -> f32 {
    let profile = singer_voice_profile(config.voice);
    let is_choir = config.voice == VoicePreset::Choir;
    let legato_floor = if is_choir {
        CHOIR_LEGATO_FLOOR
    } else {
        SOLO_LEGATO_FLOOR
    };
    let attack_floor = if spec.is_legato_in { legato_floor } else { 0.0 };
    let release_floor = if spec.is_legato_out && !spec.plan.unreleased_stop {
        legato_floor
    } else {
        0.0
    };
    let attack_sec = if is_choir {
        CHOIR_ATTACK_SEC.min(spec.dur_sec * 0.28)
    } else {
        SOLO_ATTACK_SEC.min(spec.dur_sec * 0.15)
    };
    let release_sec = if is_choir {
        CHOIR_RELEASE_SEC.min(spec.dur_sec * 0.30)
    } else {
        SOLO_RELEASE_SEC.min(spec.dur_sec * 0.18)
    };
    let mut end_vel = spec.target_vel;
    if !spec.is_legato_in {
        state.cons_synth = ConsonantSynthState::default();
        state.lf_ready = false;
        state.cycle_jitter_state = 0.0;
        state.cycle_shimmer_state = 0.0;
        state.cycle_oq_state = 0.0;
        state.cycle_jitter_mult = 1.0;
        state.cycle_shimmer_gain = 1.0;
        state.cycle_oq_delta = 0.0;
        let raw_onset = evaluate_coarticulated_target(0.0, spec.timing, &spec.plan);
        let onset_posture = if is_choir {
            state.choir_singers = init_choir_singers();
            state.choir_lp = (0.0, 0.0);
            soften_target_for_choir(raw_onset)
        } else {
            state.tract_solo = FiveFormantTract::default();
            raw_onset
        };
        for (sm, &tf) in state.smoothed_freqs.iter_mut().zip(&onset_posture.freqs_hz) {
            *sm = tf * tract_scale;
        }
        state.smoothed_bws = onset_posture.bws_hz;
        state.smoothed_par_gains = onset_posture.parallel_gains;
    }
    for frame_idx in spec.start_frame..spec.end_frame {
        let (out_l, out_r, vel_gain) = step_sung_note_frame(
            state,
            config,
            spec,
            profile,
            (
                frame_idx,
                attack_sec,
                release_sec,
                attack_floor,
                release_floor,
            ),
            (tract_scale, breathiness, vibrato_st, sr),
        );
        end_vel = vel_gain;
        left[frame_idx] += out_l.clamp(-PER_NOTE_PEAK_CLAMP, PER_NOTE_PEAK_CLAMP);
        right[frame_idx] += out_r.clamp(-PER_NOTE_PEAK_CLAMP, PER_NOTE_PEAK_CLAMP);
    }
    end_vel
}

#[must_use]
fn resolve_note_plan(
    active_syllable: &str,
    next_non_melisma: Option<&str>,
    raw_text: &str,
    default_vowel_str: &str,
    has_explicit_vowel: bool,
    is_japanese_phrase: bool,
) -> (FormantSyllablePlan, bool) {
    let lower_syl = active_syllable.to_ascii_lowercase();
    let pure_vowel =
        is_pure_vowel_symbol(&lower_syl) || (has_explicit_vowel && raw_text.is_empty());
    if pure_vowel {
        let v_tag = if is_pure_vowel_symbol(&lower_syl) {
            lower_syl.as_str()
        } else {
            default_vowel_str
        };
        return (
            FormantSyllablePlan::pure_vowel(resolve_named_five_formants(v_tag)),
            true,
        );
    }
    if is_japanese_phrase && let Some(mora) = parse_japanese_mora(active_syllable, next_non_melisma)
    {
        let next_first = next_non_melisma
            .and_then(|s| s.bytes().find(u8::is_ascii_alphabetic))
            .map(|b| b.to_ascii_lowercase());
        return (
            formant_plan_from_japanese_mora(mora, active_syllable, next_first),
            false,
        );
    }
    (analyze_formant_syllable(&lower_syl), false)
}

#[derive(Clone, Copy)]
struct NotePrepContext<'a> {
    active_syllable: &'a str,
    next_non_melisma: Option<&'a str>,
    default_vowel_str: &'a str,
    is_japanese_phrase: bool,
    prev_target_hz: Option<f32>,
    prev_end_sec: f32,
    prev_vel_gain: f32,
    vib_offset_sec: f32,
    vibrato_st: f32,
    sr: f32,
    total_frames: usize,
}

#[must_use]
fn prepare_note_render_spec(
    config: &VoiceSynthConfig,
    notes: &[SungSyllableNote],
    idx: usize,
    ctx: &NotePrepContext<'_>,
) -> NoteRenderSpec {
    let note = &notes[idx];
    let sr = ctx.sr;
    let total_frames = ctx.total_frames;
    let note_start_sec = if note.start_sec.is_finite() {
        note.start_sec.max(0.0)
    } else {
        0.0
    };
    let raw_dur_sec = if note.duration_sec.is_finite() {
        note.duration_sec.max(MIN_NOTE_DURATION_SEC)
    } else {
        MIN_NOTE_DURATION_SEC
    };
    let start_frame = (libm::roundf(note_start_sec * sr) as usize).min(total_frames);
    let raw_end_frame = (libm::roundf((note_start_sec + raw_dur_sec) * sr) as usize)
        .max(start_frame + 1)
        .min(total_frames);
    let next_is_contiguous = notes.get(idx + 1).is_some_and(|n| {
        n.start_sec.is_finite()
            && (n.start_sec.max(0.0) - (note_start_sec + raw_dur_sec)).abs() <= LEGATO_MAX_GAP_SEC
    });
    let end_frame = if next_is_contiguous && let Some(next_n) = notes.get(idx + 1) {
        let next_sf = (libm::roundf(next_n.start_sec.max(0.0) * sr) as usize).min(total_frames);
        if next_sf > start_frame {
            next_sf
        } else {
            raw_end_frame
        }
    } else {
        raw_end_frame
    };
    let dur_sec = ((end_frame.saturating_sub(start_frame) as f32) / sr).max(1.0 / sr);
    let raw_text = note.text.trim();
    let is_melisma = raw_text == "_";
    let target_hz = CONCERT_A4_HZ
        * libm::powf(
            2.0,
            (f32::from(note.midi_note) - CONCERT_A4_MIDI) / SEMITONES_PER_OCTAVE,
        );
    let is_contiguous_in = idx > 0
        && ctx.prev_end_sec >= 0.0
        && (note_start_sec - ctx.prev_end_sec).abs() <= LEGATO_MAX_GAP_SEC;
    let is_legato_in = is_contiguous_in;
    let next_is_melisma =
        next_is_contiguous && notes.get(idx + 1).is_some_and(|n| n.text.trim() == "_");
    let is_legato_out = next_is_contiguous;

    let (mut plan, pure_vowel) = resolve_note_plan(
        ctx.active_syllable,
        ctx.next_non_melisma,
        raw_text,
        ctx.default_vowel_str,
        config.vowel.is_some(),
        ctx.is_japanese_phrase,
    );
    let enable_onset = !(pure_vowel || (is_melisma && is_contiguous_in));
    let enable_coda = !next_is_melisma && !pure_vowel;
    if !enable_onset {
        plan.onset_glide = None;
    }
    if next_is_melisma {
        plan.offglide = None;
        plan.unreleased_stop = false;
        plan.coda_tap_scale = 1.0;
    }
    let timing = SyllableSegmentTiming::from_plan(&plan, dur_sec, enable_onset, enable_coda);

    let is_choir = config.voice == VoicePreset::Choir;
    let max_glide = if is_choir {
        CHOIR_GLIDE_SEC
    } else {
        LEGATO_PORTAMENTO_SEC
    };
    let glide_dur_sec = if is_legato_in && ctx.prev_target_hz.is_some() {
        max_glide.min(dur_sec * LEGATO_PORTAMENTO_MAX_FRAC)
    } else {
        0.0
    };
    let start_hz = if is_legato_in {
        ctx.prev_target_hz.unwrap_or(target_hz)
    } else {
        target_hz
    };
    let enable_scoop = !is_legato_in
        && config.voice != VoicePreset::Robot
        && ctx.vibrato_st > 1.0e-4
        && dur_sec >= PHRASE_SCOOP_MIN_NOTE_SEC;
    let target_vel = if note.velocity.is_finite() {
        note.velocity.clamp(MIN_VELOCITY_GAIN, MAX_VELOCITY_GAIN)
    } else {
        MAX_VELOCITY_GAIN
    };
    let start_vel = if is_legato_in && idx > 0 {
        ctx.prev_vel_gain
    } else {
        target_vel
    };
    let vel_ramp_sec = if is_legato_in && idx > 0 {
        LEGATO_VELOCITY_RAMP_SEC.min(dur_sec * LEGATO_VELOCITY_RAMP_MAX_NOTE_FRAC)
    } else {
        0.0
    };
    let effective_vib_offset = if is_legato_in && (is_melisma || is_choir) {
        ctx.vib_offset_sec
    } else {
        0.0
    };
    NoteRenderSpec {
        start_frame,
        end_frame,
        lead_frames: 0,
        dur_sec,
        start_hz,
        target_hz,
        glide_dur_sec,
        enable_scoop,
        is_legato_in,
        is_legato_out,
        start_vel,
        target_vel,
        vel_ramp_sec,
        vib_offset_sec: effective_vib_offset,
        plan,
        timing,
    }
}

/// Suppresses double stop releases across homorganic geminates (`"chug-ga"`, `"good day"`,
/// `"night time"`) and softens heterorganic preconsonantal coda stops (`"mid-night"`,
/// `"night light"`, `"dark night"`) to `0.42` while keeping phrase-final releases crisp (`1.0`).
fn apply_inter_syllable_coda_coarticulation(specs: &mut [NoteRenderSpec]) {
    for idx in 0..specs.len().saturating_sub(1) {
        if !specs[idx].is_legato_out
            || specs[idx].timing.coda_sec <= 0.0
            || specs[idx].plan.unreleased_stop
        {
            continue;
        }
        let Some(coda) = specs[idx].plan.coda else {
            continue;
        };
        if !matches!(
            coda.manner,
            ConsonantManner::PlosiveUnvoiced | ConsonantManner::PlosiveVoiced
        ) {
            continue;
        }
        let next = &specs[idx + 1];
        let Some(next_on) = next.plan.onset.filter(|_| next.timing.onset_sec > 0.0) else {
            continue;
        };
        let is_homorganic_geminate = coda.place == next_on.place
            && matches!(
                next_on.manner,
                ConsonantManner::PlosiveUnvoiced
                    | ConsonantManner::PlosiveVoiced
                    | ConsonantManner::Affricate
            );
        if is_homorganic_geminate {
            // Keep `is_legato_out` floor continuous into the following voiced/unvoiced onset while
            // silencing the redundant first stop burst (`coda_tap_scale = 0.0`).
            specs[idx].plan.coda_tap_scale = 0.0;
        } else {
            specs[idx].plan.coda_tap_scale = PRECONSONANTAL_CODA_TAP_SCALE;
        }
    }
}

/// Shifts onset consonants ahead of each scored beat so vowels open right on the beat, while
/// strictly preserving intentional inter-phrase breath rests (`gap_frames > 0`).
fn apply_pre_beat_onset_lead_in(specs: &mut [NoteRenderSpec], sr: f32) {
    for idx in 0..specs.len() {
        let want_lead_sec = specs[idx].timing.onset_sec;
        if want_lead_sec <= 1.0e-5 {
            continue;
        }
        let want_frames = libm::roundf(want_lead_sec * sr) as usize;
        let lead_frames = if idx == 0 {
            want_frames.min(specs[0].start_frame)
        } else {
            let prev_end = specs[idx - 1].end_frame;
            let gap_frames = specs[idx].start_frame.saturating_sub(prev_end);
            if gap_frames > 0 {
                want_frames.min(gap_frames.saturating_sub(1))
            } else {
                let prev = &specs[idx - 1];
                let min_prev_sec = prev.timing.onset_sec
                    + FORMANT_MIN_VOWEL_CORE_SEC
                    + prev.timing.coda_sec
                    + FORMANT_CODA_GUARD_SEC;
                let spare_sec = (prev.dur_sec - min_prev_sec).max(0.0);
                let max_borrow_sec = (prev.dur_sec * FORMANT_MAX_ONSET_BORROW_SHARE)
                    .min(FORMANT_MAX_ONSET_BORROW_SEC)
                    .min(spare_sec);
                let max_borrow_frames = (libm::roundf(max_borrow_sec * sr) as usize)
                    .min(prev.end_frame.saturating_sub(prev.start_frame + 1));
                let borrow = want_frames.min(max_borrow_frames);
                if borrow > 0 {
                    let borrow_sec = borrow as f32 / sr;
                    let prev_mut = &mut specs[idx - 1];
                    prev_mut.end_frame -= borrow;
                    prev_mut.dur_sec = (prev_mut.dur_sec - borrow_sec).max(MIN_NOTE_DURATION_SEC);
                    if prev_mut.timing.coda_sec > 0.0 {
                        prev_mut.timing.coda_start_sec = (prev_mut.timing.coda_start_sec
                            - borrow_sec)
                            .max(prev_mut.timing.onset_sec + FORMANT_MIN_VOWEL_CORE_SEC);
                    } else {
                        prev_mut.timing.coda_start_sec = prev_mut.dur_sec;
                    }
                }
                borrow
            }
        };

        if lead_frames > 0 {
            let lead_sec = lead_frames as f32 / sr;
            let cur = &mut specs[idx];
            cur.start_frame = cur.start_frame.saturating_sub(lead_frames);
            cur.lead_frames = lead_frames;
            cur.dur_sec += lead_sec;
            cur.timing.coda_start_sec += lead_sec;
        }
    }
}

/// Renders all notes directly at their target fundamental frequencies using the 6-singer
/// choral ensemble (`#choir`) or Klatt `formant_v6` cycle-cached Fant-LF singing engine.
pub(super) fn render_notes_with_formant_engine(
    config: &VoiceSynthConfig,
    notes: &[SungSyllableNote],
    sr: f32,
    left: &mut [f32],
    right: &mut [f32],
    slices: &mut Vec<(f32, f32)>,
    syllables: &mut Vec<String>,
) {
    let sr = if sr.is_finite() && sr > 0.0 {
        sr.max(MIN_SAFE_SR_HZ)
    } else {
        crate::constants::DEFAULT_SAMPLE_RATE
    };
    let total_frames = left.len().min(right.len());
    let inv_total = 1.0 / (total_frames.max(1) as f32);
    let is_choir = config.voice == VoicePreset::Choir;
    let raw_tract = effective_tract_scale(config);
    let tract_scale = if raw_tract.is_finite() {
        raw_tract.clamp(0.45, 2.25)
    } else {
        1.0
    };
    let raw_breath = config.breathiness_override.unwrap_or(config.breathiness);
    let breathiness = if raw_breath.is_finite() {
        raw_breath.clamp(0.0, MAX_BREATHINESS)
    } else {
        0.0
    };
    let vibrato_st = if config.vibrato_depth.is_finite() {
        config.vibrato_depth.clamp(0.0, MAX_VIBRATO_DEPTH_SEMITONES)
    } else {
        0.0
    };
    let default_vowel_str = config.vowel.as_deref().unwrap_or("aah");
    let raw_tokens: Vec<&str> = notes.iter().map(|n| n.text.trim()).collect();
    let is_japanese_phrase = should_use_japanese_formant_phonology(&raw_tokens);

    let init_target = resolve_named_five_formants(default_vowel_str);
    let mut state = FormantSingerState::new(init_target, tract_scale, is_choir, sr);
    let mut active_syllable = String::from(default_vowel_str);
    let mut active_next_non_melisma: Option<&str> = None;
    let mut prev_target_hz: Option<f32> = None;
    let mut prev_end_sec: f32 = -1.0;
    let mut prev_vel_gain: f32 = MAX_VELOCITY_GAIN;
    let mut vib_offset_sec: f32 = 0.0;

    let mut specs = Vec::with_capacity(notes.len());
    for (idx, note) in notes.iter().enumerate() {
        let raw_text = raw_tokens[idx];
        if raw_text != "_" && !raw_text.is_empty() {
            active_syllable = String::from(raw_text);
            active_next_non_melisma = raw_tokens[(idx + 1)..]
                .iter()
                .copied()
                .find(|&t| !t.is_empty() && t != "_");
        }
        syllables.push(if raw_text.is_empty() {
            active_syllable.clone()
        } else {
            String::from(raw_text)
        });
        let spec = prepare_note_render_spec(
            config,
            notes,
            idx,
            &NotePrepContext {
                active_syllable: &active_syllable,
                next_non_melisma: active_next_non_melisma,
                default_vowel_str,
                is_japanese_phrase,
                prev_target_hz,
                prev_end_sec,
                prev_vel_gain,
                vib_offset_sec,
                vibrato_st,
                sr,
                total_frames,
            },
        );
        prev_target_hz = Some(spec.target_hz);
        let safe_start = if note.start_sec.is_finite() {
            note.start_sec.max(0.0)
        } else {
            0.0
        };
        prev_end_sec = safe_start + spec.dur_sec;
        prev_vel_gain = spec.target_vel;
        vib_offset_sec = spec.vib_offset_sec + spec.dur_sec;
        specs.push(spec);
    }

    apply_pre_beat_onset_lead_in(&mut specs, sr);
    for idx in 0..specs.len() {
        let contig_in = idx > 0 && specs[idx - 1].end_frame == specs[idx].start_frame;
        let contig_out =
            idx + 1 < specs.len() && specs[idx].end_frame == specs[idx + 1].start_frame;
        specs[idx].is_legato_in = contig_in;
        specs[idx].is_legato_out = contig_out;
        specs[idx].dur_sec = ((specs[idx].end_frame.saturating_sub(specs[idx].start_frame) as f32)
            / sr)
            .max(1.0 / sr);
    }
    apply_inter_syllable_coda_coarticulation(&mut specs);

    let mut running_vel = MAX_VELOCITY_GAIN;
    for (idx, spec) in specs.iter_mut().enumerate() {
        if idx == 0 && spec.lead_frames > 0 && !is_choir {
            let pre_cycles = (spec.lead_frames as f64) * f64::from(spec.target_hz)
                / f64::from(sr.max(MIN_SAFE_SR_HZ));
            let frac = pre_cycles - libm::floor(pre_cycles);
            state.glottal_phase = if frac > 0.0 { (1.0 - frac) as f32 } else { 0.0 };
        }
        if spec.is_legato_in && idx > 0 {
            spec.start_vel = running_vel;
        }
        slices.push((
            spec.start_frame as f32 * inv_total,
            spec.end_frame as f32 * inv_total,
        ));
        running_vel = render_single_sung_note(
            &mut state,
            config,
            spec,
            (tract_scale, breathiness, vibrato_st, sr),
            left,
            right,
        );
    }

    remove_dc_slice_in_place(&mut left[..total_frames], sr);
    remove_dc_slice_in_place(&mut right[..total_frames], sr);
    for sample in &mut left[..total_frames] {
        *sample = soft_limit_accumulated_sample(*sample);
    }
    for sample in &mut right[..total_frames] {
        *sample = soft_limit_accumulated_sample(*sample);
    }
}

#[cfg(test)]
mod tests;
