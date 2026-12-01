//! `ML.85` Quantitative DSP Optimality Suite — Synthesis Voices, Drums & Vocal DSP Realism:
//! 1. `PolySynth` true equal-power stereo unison (`Side/Mid >= 0.28`, `corr >= +0.40`,
//!    `mono_loss < 1.5 dB`, `spread = 0` centered mono `max |L - R| < 1e-6`).
//! 2. `PolySynth` deterministic per-voice `slop` (`0.0` identical vs `0.6` bounded repeatable
//!    micro-variation across sequential and chord voices).
//! 3. `PolySynth` analytical 2-sample `PolyBLEP` `osc_sync` (harmonic enrichment + alias/click
//!    suppression vs naive sync) and linear `fm_amount` (sideband enrichment + zero DC drift).
//! 4. `PolySynth` zero-alloc 2× driven nonlinear filter oversampling (reduced high-frequency
//!    foldback aliasing on high-frequency driven sweeps vs naive 1× stepping).
//! 5. `HatSynth` continuous monotonic `tone` (`0.1 < 0.3 < 0.5 < 0.7 < 0.9` centroid, `< 3.5 dB`
//!    adjacent `0.05` step delta, `6.4–15 kHz` air shimmer) + deterministic `analog_drift` across
//!    `DrumMachine` and discrete `KickSynth` / `SnareSynth` / `HiHatSynth` / `ClapSynth`.
//! 6. `Voice` TD-PSOLA full `0.0..=2.0` st vibrato excursion scaling (`0.0 < 0.2 < 1.0 < 1.8 < 2.0`)
//!    + upward `+7 st` LP-PSOLA formant spectral-envelope preservation vs uncompensated shift.

#![cfg(all(feature = "all_modules", feature = "fundsp-drums", feature = "std"))]

use std::path::PathBuf;

use tonband::{
    buffer_pool::{AudioBufferPool, PooledBuffer, TEST_MUTEX, set_allow_pool_expansion},
    dsp::{
        drums::{DEFAULT_PADS, DrumModel, DrumVoice, HatSynth},
        filter_diode::{DiodeLadderCoeffs, DiodeLadderKernel},
        vocal_synth::{
            VoicePreset, VoiceSynthModel,
            sung_syllables::{SungSyllableNote, VoiceSynthConfig, synthesize_sung_phrase},
        },
    },
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataBatch, DataValue, GraphNode, ProcessContext},
    modules::{
        ModuleRegistry,
        drum_circuits::{
            clap_synth::ClapSynthNode, hihat_synth::HiHatSynthNode, kick_synth::KickSynthNode,
            snare_synth::SnareSynthNode,
        },
        drum_machine::{
            DrumMachineNode, NOTE_CLAP, NOTE_CLOSED_HAT_1, NOTE_KICK, NOTE_SNARE, NOTE_TAMBOURINE,
            PAD_IDX_TAMBOURINE,
        },
        names::{
            MODULE_CLAP_SYNTH, MODULE_DRUM_MACHINE, MODULE_HIHAT_SYNTH, MODULE_KICK_SYNTH,
            MODULE_POLY_SYNTH, MODULE_SNARE_SYNTH,
        },
        poly_synth::{OscillatorVoice, PolySynthFilterType, PolySynthNode, PolySynthPatch},
    },
    pitch_detection::{DEFAULT_YIN_THRESHOLD, detect_pitch_yin},
};

const SR_48K: f32 = 48_000.0;
const SR_44K1: f32 = 44_100.0;
const VOCAL_SR_24K: f32 = 24_000.0;
const BLOCK_256: usize = 256;
const STEREO_CH: usize = 2;

fn render_polysynth_stereo(
    node: &mut PolySynthNode,
    notes: &[u8],
    blocks: usize,
) -> (Vec<f32>, Vec<f32>) {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_48K, STEREO_CH, u64::MAX);
    for &note in notes {
        node.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 0.85,
            },
        });
    }
    let total = blocks * BLOCK_256;
    let mut left = Vec::with_capacity(total);
    let mut right = Vec::with_capacity(total);
    for _ in 0..blocks {
        let inputs = node.create_input_batch(&mut pool);
        let out = node.process_buffer(inputs, BLOCK_256, &mut pool, &ctx);
        let buf = out[0].as_audio().expect("PolySynth stereo output");
        for frame in buf.as_raw().as_chunks::<STEREO_CH>().0 {
            left.push(frame[0]);
            right.push(frame[1]);
        }
        out.return_to_pool(&mut pool);
    }
    (left, right)
}

fn measure_stereo_metrics(left: &[f32], right: &[f32]) -> (f64, f64, f64, f32) {
    let mut mid_sq = 0.0_f64;
    let mut side_sq = 0.0_f64;
    let mut l_sq = 0.0_f64;
    let mut r_sq = 0.0_f64;
    let mut lr_dot = 0.0_f64;
    let mut max_diff = 0.0_f32;
    for (&l, &r) in left.iter().zip(right) {
        assert!(l.is_finite() && r.is_finite());
        let lf = f64::from(l);
        let rf = f64::from(r);
        let mid = f64::midpoint(lf, rf);
        let side = 0.5 * (lf - rf);
        mid_sq += mid * mid;
        side_sq += side * side;
        l_sq += lf * lf;
        r_sq += rf * rf;
        lr_dot += lf * rf;
        max_diff = max_diff.max((l - r).abs());
    }
    let n = left.len().max(1) as f64;
    let mid_rms = (mid_sq / n).sqrt();
    let side_rms = (side_sq / n).sqrt();
    let stereo_rms = (f64::midpoint(l_sq, r_sq) / n).sqrt();
    let corr = lr_dot / (l_sq * r_sq).sqrt().max(1e-18);
    let mono_loss_db = 20.0 * (stereo_rms / mid_rms.max(1e-18)).log10();
    (side_rms / mid_rms.max(1e-18), corr, mono_loss_db, max_diff)
}

fn dft_bin_power(sig: &[f32], freq_hz: f32, sr: f32) -> f64 {
    let n = sig.len();
    let nf = n as f64;
    let (mut re, mut im) = (0.0_f64, 0.0_f64);
    for (i, &x) in sig.iter().enumerate() {
        let hann = 0.5 * (1.0 - (core::f64::consts::TAU * (i as f64) / nf).cos());
        let ph = core::f64::consts::TAU * f64::from(freq_hz) * (i as f64) / f64::from(sr);
        re += f64::from(x) * hann * ph.cos();
        im -= f64::from(x) * hann * ph.sin();
    }
    (re * re + im * im) / (nf * nf)
}

#[test]
fn ml85_polysynth_true_stereo_unison_width_correlation_and_mono_fold() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    // 1. Sustained solo saw AND chord with conjugate VintageEnsemble unison=0.65 (>= 0.14 pre-FX Side/Mid per ML.103),
    //    plus FestivalSupersaw (#supersaw) wide 6-copy unison (>= 0.28 Side/Mid).
    for notes in [&[60_u8][..], &[60_u8, 64, 67][..]] {
        let mut node = PolySynthNode::new(16);
        node.activate_impl(f64::from(SR_48K), BLOCK_256);
        node.set_parameter_impl("waveform", DataValue::Control(PolySynthPatch::Saw.to_f32()));
        node.set_parameter_impl("sustain", DataValue::Control(0.9));
        node.set_parameter_impl("unison", DataValue::Control(0.65));
        node.set_parameter_impl("detune", DataValue::Control(0.35));
        node.set_parameter_impl("spread", DataValue::Control(0.80));
        let (l, r) = render_polysynth_stereo(&mut node, notes, 48);
        let skip = 8 * BLOCK_256;
        let (side_mid, corr, mono_loss_db, _) = measure_stereo_metrics(&l[skip..], &r[skip..]);
        assert!(
            side_mid >= 0.14,
            "notes={notes:?}: VintageEnsemble Side/Mid RMS ratio {side_mid:.4} must be >= 0.14"
        );
        assert!(
            corr >= 0.40,
            "notes={notes:?}: L/R Pearson correlation {corr:.4} must be >= +0.40"
        );
        assert!(
            mono_loss_db < 1.5,
            "notes={notes:?}: mono fold RMS loss {mono_loss_db:.4} dB must be < 1.5 dB"
        );
    }

    let mut supersaw_node = PolySynthNode::new(16);
    supersaw_node.activate_impl(f64::from(SR_48K), BLOCK_256);
    supersaw_node.set_parameter_impl(
        "waveform",
        DataValue::Control(PolySynthPatch::Supersaw.to_f32()),
    );
    supersaw_node.set_parameter_impl("sustain", DataValue::Control(0.9));
    supersaw_node.set_parameter_impl("unison", DataValue::Control(0.65));
    supersaw_node.set_parameter_impl("spread", DataValue::Control(0.80));
    let (l_ss, r_ss) = render_polysynth_stereo(&mut supersaw_node, &[60, 64, 67], 48);
    let (sm_ss, corr_ss, loss_ss, _) = measure_stereo_metrics(&l_ss[2048..], &r_ss[2048..]);
    assert!(
        sm_ss >= 0.28 && corr_ss >= 0.40 && loss_ss < 1.5,
        "FestivalSupersaw (#supersaw) must provide >= 0.28 Side/Mid width: sm={sm_ss:.3}, corr={corr_ss:.3}, loss={loss_ss:.3}dB"
    );

    // 2. Stereo unison activates even when `spread` was NOT explicitly toggled (default spread=1.0)
    let mut implicit_spread_node = PolySynthNode::new(16);
    implicit_spread_node.activate_impl(f64::from(SR_48K), BLOCK_256);
    implicit_spread_node.set_parameter_impl("waveform", DataValue::Control(0.0));
    implicit_spread_node.set_parameter_impl("sustain", DataValue::Control(0.9));
    implicit_spread_node.set_parameter_impl("keyboard_pan", DataValue::Control(0.0));
    implicit_spread_node.set_parameter_impl("unison", DataValue::Control(0.65));
    let (li, ri) = render_polysynth_stereo(&mut implicit_spread_node, &[64], 96);
    let (sm_imp, corr_imp, loss_imp, _) = measure_stereo_metrics(&li[2048..], &ri[2048..]);
    assert!(
        sm_imp >= 0.14 && corr_imp >= 0.40 && loss_imp < 1.5,
        "Implicit default spread=1.0 with unison=0.65 must activate true stereo unison: sm={sm_imp:.3}, corr={corr_imp:.3}, loss={loss_imp:.3}dB"
    );

    // 3. spread = 0.0 (with centered pan) produces exact centered mono |L - R| < 1e-6
    let mut mono_node = PolySynthNode::new(16);
    mono_node.activate_impl(f64::from(SR_48K), BLOCK_256);
    mono_node.set_parameter_impl("waveform", DataValue::Control(0.0));
    mono_node.set_parameter_impl("unison", DataValue::Control(0.65));
    mono_node.set_parameter_impl("detune", DataValue::Control(0.35));
    mono_node.set_parameter_impl("pan", DataValue::Control(0.0));
    mono_node.set_parameter_impl("spread", DataValue::Control(0.0));
    let (lm, rm) = render_polysynth_stereo(&mut mono_node, &[60, 67, 72], 24);
    let (_, _, _, max_lr_diff) = measure_stereo_metrics(&lm, &rm);
    assert!(
        max_lr_diff < 1.0e-6,
        "spread=0.0 with centered pan must yield |L - R| < 1e-6, got {max_lr_diff:e}"
    );
    set_allow_pool_expansion(false);
}

#[test]
fn ml85_polysynth_slop_zero_identity_and_deterministic_micro_variation() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    let reg = ModuleRegistry::default();
    let slop_def = reg
        .get_parameter_definition(MODULE_POLY_SYNTH, "slop")
        .expect("MODULE_POLY_SYNTH must expose `slop`");
    assert_eq!(
        (slop_def.min, slop_def.max, slop_def.default),
        (0.0, 1.0, 0.0)
    );

    let render_sequential_notes = |slop_val: f32| -> [Vec<f32>; 4] {
        let mut node = PolySynthNode::new(8);
        node.activate_impl(f64::from(SR_48K), BLOCK_256);
        node.set_parameter_impl("waveform", DataValue::Control(PolySynthPatch::Saw.to_f32()));
        node.set_parameter_impl("cutoff", DataValue::Control(2_400.0));
        node.set_parameter_impl("attack", DataValue::Control(0.002));
        node.set_parameter_impl("decay", DataValue::Control(0.10));
        node.set_parameter_impl("sustain", DataValue::Control(0.85));
        node.set_parameter_impl("release", DataValue::Control(0.02));
        node.set_parameter_impl("slop", DataValue::Control(slop_val));
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(SR_48K, STEREO_CH, u64::MAX);

        let mut hit_waves = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        for hit_out in &mut hit_waves {
            node.handle_midi_event_impl(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 0.9,
                },
            });
            for blk in 0..64 {
                if blk == 24 {
                    node.handle_midi_event_impl(TimedMidiEvent {
                        timing: 0,
                        event: MidiEvent::NoteOff {
                            channel: 0,
                            note: 60,
                            velocity: 0.0,
                        },
                    });
                }
                let inputs = node.create_input_batch(&mut pool);
                let out = node.process_buffer(inputs, BLOCK_256, &mut pool, &ctx);
                let raw = out[0].as_audio().expect("audio").as_raw();
                if blk < 24 {
                    for f in raw.as_chunks::<STEREO_CH>().0 {
                        hit_out.push(f[0]);
                    }
                }
                out.return_to_pool(&mut pool);
            }
            node.dc_x = [0.0; 2];
            node.dc_y = [0.0; 2];
            node.lp_out = [[0.0; 2]; 2];
        }
        hit_waves
    };

    let clean = render_sequential_notes(0.0);
    assert_eq!(
        clean[0], clean[1],
        "At slop = 0.0, consecutive isolated notes must be bit-identical"
    );

    let slop_run1 = render_sequential_notes(0.6);
    let slop_run2 = render_sequential_notes(0.6);
    assert_eq!(
        slop_run1, slop_run2,
        "slop = 0.6 must be 100% deterministic across runs"
    );
    let mut max_diff_rms = 0.0_f64;
    for i in 0..slop_run1.len() {
        for j in (i + 1)..slop_run1.len() {
            let d = (slop_run1[i]
                .iter()
                .zip(&slop_run1[j])
                .map(|(a, b)| f64::from(a - b).powi(2))
                .sum::<f64>()
                / slop_run1[i].len() as f64)
                .sqrt();
            max_diff_rms = max_diff_rms.max(d);
        }
    }
    assert!(
        max_diff_rms > 0.01,
        "slop = 0.6 must introduce organic per-trigger micro-variation, got max_diff_rms={max_diff_rms:.6}"
    );
    set_allow_pool_expansion(false);
}

fn render_polysynth_mono_note(patch: PolySynthPatch, note: u8, sync: f32, fm: f32) -> Vec<f32> {
    let mut node = PolySynthNode::new(4);
    node.activate_impl(f64::from(SR_48K), BLOCK_256);
    node.set_parameter_impl("waveform", DataValue::Control(patch.to_f32()));
    node.set_parameter_impl("cutoff", DataValue::Control(20_000.0));
    node.set_parameter_impl("sustain", DataValue::Control(1.0));
    node.set_parameter_impl("spread", DataValue::Control(0.0));
    node.set_parameter_impl("osc_sync", DataValue::Control(sync));
    node.set_parameter_impl("fm_amount", DataValue::Control(fm));
    let (l, _) = render_polysynth_stereo(&mut node, &[note], 40);
    l
}

#[test]
fn ml85_polysynth_polyblep_osc_sync_enriches_harmonics_without_naive_aliasing() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    let reg = ModuleRegistry::default();
    let def = reg
        .get_parameter_definition(MODULE_POLY_SYNTH, "osc_sync")
        .expect("parameter registered");
    assert_eq!((def.min, def.max, def.default), (0.0, 1.0, 0.0));

    let sine_no_sync = render_polysynth_mono_note(PolySynthPatch::Sine, 57, 0.0, 0.0);
    let sine_synced = render_polysynth_mono_note(PolySynthPatch::Sine, 57, 0.58, 0.0);
    let upper_harm_clean: f64 = (2..=8)
        .map(|h| dft_bin_power(&sine_no_sync[2048..], 220.0 * (h as f32), SR_48K))
        .sum();
    let upper_harm_sync: f64 = (2..=8)
        .map(|h| dft_bin_power(&sine_synced[2048..], 220.0 * (h as f32), SR_48K))
        .sum();
    assert!(
        upper_harm_sync > upper_harm_clean * 100.0,
        "osc_sync=0.58 must strongly enrich upper harmonics: sync={upper_harm_sync:e} vs clean={upper_harm_clean:e}"
    );

    // Compare high-register PolyBLEP hard sync (G#5 = 830.61 Hz, inharmonic wrt 48 kHz) against naive staircase hard sync
    let f0_hi = 440.0 * 2.0_f32.powf((80.0 - 69.0) / 12.0);
    let synced_hi = render_polysynth_mono_note(PolySynthPatch::Saw, 80, 0.62, 0.0);
    let win_hi = &synced_hi[2048..10240];
    let mut naive_hi = vec![0.0_f32; win_hi.len()];
    let (mut m_ph, mut s_ph) = (0.0_f32, 0.0_f32);
    let m_dt = f0_hi / SR_48K;
    let s_dt = m_dt * (1.0 + 3.0 * 0.62);
    for slot in &mut naive_hi {
        m_ph += m_dt;
        if m_ph >= 1.0 {
            m_ph -= 1.0;
            s_ph = 0.0;
        } else {
            s_ph = (s_ph + s_dt).fract();
        }
        *slot = 2.0 * s_ph - 1.0;
    }
    let alias_freqs = [290.0_f32, 410.0, 530.0, 670.0];
    let blep_alias_rel: f64 = alias_freqs
        .iter()
        .map(|&f| dft_bin_power(win_hi, f, SR_48K))
        .sum::<f64>()
        / dft_bin_power(win_hi, f0_hi, SR_48K).max(1e-18);
    let naive_alias_rel: f64 = alias_freqs
        .iter()
        .map(|&f| dft_bin_power(&naive_hi, f, SR_48K))
        .sum::<f64>()
        / dft_bin_power(&naive_hi, f0_hi, SR_48K).max(1e-18);
    assert!(
        blep_alias_rel * 2.5 < naive_alias_rel,
        "PolyBLEP hard sync must suppress sub-fundamental foldback aliasing vs naive sync: blep={blep_alias_rel:e} vs naive={naive_alias_rel:e}"
    );
    set_allow_pool_expansion(false);
}

#[test]
fn ml85_polysynth_linear_fm_cross_mod_sidebands_without_pitch_drift_or_dc() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    let reg = ModuleRegistry::default();
    let def = reg
        .get_parameter_definition(MODULE_POLY_SYNTH, "fm_amount")
        .expect("parameter registered");
    assert_eq!((def.min, def.max, def.default), (0.0, 1.0, 0.0));

    let fm_clean = render_polysynth_mono_note(PolySynthPatch::Sine, 69, 0.0, 0.0);
    let fm_mod = render_polysynth_mono_note(PolySynthPatch::Sine, 69, 0.0, 0.55);
    let sb_clean: f64 = [880.0_f32, 1320.0, 1760.0, 2200.0]
        .into_iter()
        .map(|f| dft_bin_power(&fm_clean[2048..], f, SR_48K))
        .sum();
    let sb_mod: f64 = [880.0_f32, 1320.0, 1760.0, 2200.0]
        .into_iter()
        .map(|f| dft_bin_power(&fm_mod[2048..], f, SR_48K))
        .sum();
    let dc_mean = (fm_mod[2048..].iter().map(|&x| f64::from(x)).sum::<f64>()
        / (fm_mod.len() - 2048) as f64)
        .abs();
    let yin_f0 = detect_pitch_yin(
        &fm_mod[2048..8192],
        SR_48K,
        200.0,
        800.0,
        DEFAULT_YIN_THRESHOLD,
    )
    .expect("FM modulated carrier must retain clear fundamental pitch");
    let cents_drift = (1200.0 * (yin_f0 / 440.0).log2()).abs();
    assert!(
        sb_mod > sb_clean * 1_000.0,
        "fm_amount=0.55 must generate strong harmonic sidebands: mod={sb_mod:e} vs clean={sb_clean:e}"
    );
    assert!(dc_mean < 2.0e-3, "FM cross-mod DC mean {dc_mean:e} >= 2e-3");
    assert!(
        cents_drift < 8.0,
        "Linear FM must not drift carrier pitch: detected {yin_f0:.2} Hz ({cents_drift:.2} cents)"
    );
    set_allow_pool_expansion(false);
}

#[test]
fn ml85_polysynth_2x_driven_nonlinear_filter_oversampling_reduces_foldback_aliasing() {
    // High-frequency sine (6_700 Hz at 48 kHz): odd saturation harmonics 9*6700 = 60_300 Hz -> folds
    // to 12_300 Hz? Even clearer: 7*6700 = 46_900 -> folds to 1_100 Hz; 9*6700 = 60_300 -> 12_300 Hz!
    const N: usize = 8_192;
    const F_IN_HZ: f32 = 6_700.0;
    const FC_HZ: f32 = 8_200.0;
    const RES: f32 = 0.72;
    const TIMBRE_DRIVE: f32 = 0.85;

    let mut v_os = OscillatorVoice::new(PolySynthPatch::Saw, F_IN_HZ, 0.95, SR_48K);
    v_os.filter_type = PolySynthFilterType::Diode;
    v_os.cutoff = FC_HZ;
    v_os.resonance = RES;
    v_os.timbre = TIMBRE_DRIVE;

    let mut out_2x = vec![0.0_f32; N];
    let mut in_buf = vec![0.0_f32; N];
    for (i, slot) in in_buf.iter_mut().enumerate() {
        *slot = (core::f32::consts::TAU * F_IN_HZ * (i as f32) / SR_48K).sin();
    }
    for blk in (0..N).step_by(8) {
        let mut chunk: [f32; 8] = in_buf[blk..blk + 8].try_into().expect("8-lane slice");
        let fcs = [FC_HZ; 8];
        v_os.filter_and_saturate_block_8_mono(&mut chunk, &fcs, TIMBRE_DRIVE);
        out_2x[blk..blk + 8].copy_from_slice(&chunk);
    }

    // Reference naive 1× Diode ladder + post-saturation at identical drive
    let mut kernel_1x = DiodeLadderKernel::new();
    let in_drive = 1.0 + 1.8 * TIMBRE_DRIVE;
    let coeffs_1x =
        DiodeLadderCoeffs::from_normalized_resonance(FC_HZ, RES, in_drive, 0.25, SR_48K);
    let out_norm = 4.0 / (1.0 + 0.55 * TIMBRE_DRIVE);
    let mut out_1x = vec![0.0_f32; N];
    for i in 0..N {
        let y = kernel_1x.process_sample(in_buf[i] * 0.25, &coeffs_1x) * out_norm;
        out_1x[i] = tonband::dsp::soft_clip(y * 1.25 * (1.0 + 1.2 * TIMBRE_DRIVE) * 0.5) * 1.3;
    }

    let w_2x = &out_2x[1024..];
    let w_1x = &out_1x[1024..];
    // 7 * 6700 = 46_900 Hz folds to |48_000 - 46_900| = 1_100 Hz; 5 * 6700 = 33_500 Hz folds to 14_500 Hz
    let alias_2x = (dft_bin_power(w_2x, 1_100.0, SR_48K) + dft_bin_power(w_2x, 14_500.0, SR_48K))
        / dft_bin_power(w_2x, F_IN_HZ, SR_48K).max(1e-18);
    let alias_1x = (dft_bin_power(w_1x, 1_100.0, SR_48K) + dft_bin_power(w_1x, 14_500.0, SR_48K))
        / dft_bin_power(w_1x, F_IN_HZ, SR_48K).max(1e-18);
    assert!(
        alias_2x * 2.5 < alias_1x,
        "2× driven nonlinear filter oversampling must reduce foldback alias ratio vs 1×: 2x={alias_2x:e} vs 1x={alias_1x:e}"
    );
}

fn hat_centroid_and_air(samples: &[f32], sr: f32) -> (f64, f64, f64) {
    let sum_sq: f64 = samples.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
    let rms_db = 10.0 * (sum_sq / (samples.len().max(1) as f64)).max(1e-18).log10();
    let mut weighted_f = 0.0_f64;
    let mut tot_p = 0.0_f64;
    let mut air_p = 0.0_f64;
    for bin_hz in (250..20_000).step_by(250) {
        let f = bin_hz as f32;
        let p = dft_bin_power(samples, f, sr);
        weighted_f += f64::from(f) * p;
        tot_p += p;
        if (6_400..=15_000).contains(&bin_hz) {
            air_p += p;
        }
    }
    (
        weighted_f / tot_p.max(1e-18),
        air_p / tot_p.max(1e-18),
        rms_db,
    )
}

#[test]
fn ml85_hat_synth_continuous_monotonic_tone_and_drum_analog_drift() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    // 1. HatSynth continuous monotonic `tone` (`[0.1, 0.3, 0.5, 0.7, 0.9]` + `< 3.5 dB` per `0.05` step + `6.4-15 kHz` air)
    for is_closed in [true, false] {
        let mut prev_rms_db: Option<f64> = None;
        for step in 0..=20 {
            let tone = (step as f32) * 0.05;
            let mut hat = HatSynth::new(SR_44K1, is_closed);
            hat.noise.set_seed(0x1234_5678);
            hat.trigger();
            let buf: Vec<f32> = (0..4096)
                .map(|_| hat.process_with_tone(0.5, 0.4, 0.2, tone))
                .collect();
            let (_, _, rms_db) = hat_centroid_and_air(&buf, SR_44K1);
            if let Some(prev) = prev_rms_db {
                let delta_db = (rms_db - prev).abs();
                assert!(
                    delta_db < 3.5,
                    "HatSynth(closed={is_closed}) adjacent 0.05 tone step at {tone:.2} jumped {delta_db:.2} dB (>= 3.5 dB)"
                );
            }
            prev_rms_db = Some(rms_db);
        }

        let probe_tones = [0.1_f32, 0.3, 0.5, 0.7, 0.9];
        let mut centroids = Vec::with_capacity(probe_tones.len());
        let mut air_at_09 = 0.0_f64;
        for &tone in &probe_tones {
            let mut hat = HatSynth::new(SR_44K1, is_closed);
            hat.noise.set_seed(0x1234_5678);
            hat.trigger();
            let buf: Vec<f32> = (0..4096)
                .map(|_| hat.process_with_tone(0.5, 0.4, 0.2, tone))
                .collect();
            let (cent, air_share, _) = hat_centroid_and_air(&buf, SR_44K1);
            centroids.push(cent);
            if (tone - 0.9).abs() < 1e-4 {
                air_at_09 = air_share;
            }
        }
        for w in centroids.windows(2) {
            assert!(
                w[1] > w[0],
                "HatSynth(closed={is_closed}) spectral centroid must increase monotonically across [0.1..0.9]: {centroids:?}"
            );
        }
        assert!(
            air_at_09 >= 0.20,
            "HatSynth(closed={is_closed}) at tone=0.9 must have crisp 6.4-15 kHz air shimmer (got share={air_at_09:.3})"
        );
    }

    // 2. Registry & `analog_drift` (`0.0` bit-identical vs `0.6` organic variance) across all 5 drum modules
    let reg = ModuleRegistry::default();
    for mod_name in [
        MODULE_DRUM_MACHINE,
        MODULE_KICK_SYNTH,
        MODULE_SNARE_SYNTH,
        MODULE_HIHAT_SYNTH,
        MODULE_CLAP_SYNTH,
    ] {
        let def = reg
            .get_parameter_definition(mod_name, "analog_drift")
            .unwrap_or_else(|| panic!("{mod_name} must expose `analog_drift`"));
        assert_eq!((def.min, def.max, def.default), (0.0, 1.0, 0.0));
    }

    assert_drum_machine_drift_invariants();
    assert_discrete_drum_circuits_drift_invariants();
    set_allow_pool_expansion(false);
}

fn assert_drum_machine_drift_invariants() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_48K, STEREO_CH, u64::MAX);
    for &note in &[NOTE_KICK, NOTE_SNARE, NOTE_CLOSED_HAT_1, NOTE_CLAP] {
        for &drift in &[0.0_f32, 0.6] {
            let mut dm = DrumMachineNode::new();
            dm.activate_impl(f64::from(SR_48K), BLOCK_256);
            dm.set_parameter_impl("analog_drift", DataValue::Control(drift));
            let mut hits = [Vec::new(), Vec::new()];
            for hit_vec in &mut hits {
                let midi = PooledBuffer::new(vec![TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 9,
                        note,
                        velocity: 0.9,
                    },
                }]);
                for blk in 0..1024 {
                    let batch = if blk == 0 {
                        DataBatch::new(vec![DataValue::Midi(midi.clone())])
                    } else {
                        DataBatch::default()
                    };
                    let out = dm.process_buffer(batch, BLOCK_256, &mut pool, &ctx);
                    if blk < 16 {
                        hit_vec.extend_from_slice(out[0].as_audio().expect("audio").as_raw());
                    }
                    out.return_to_pool(&mut pool);
                    if blk >= 16 && dm.active_voices_impl() == 0 {
                        break;
                    }
                }
            }
            if drift == 0.0 {
                assert_eq!(
                    hits[0], hits[1],
                    "DrumMachine note {note} at analog_drift=0.0 must render bit-identical consecutive hits"
                );
            } else {
                assert_ne!(
                    hits[0], hits[1],
                    "DrumMachine note {note} at analog_drift=0.6 must vary across consecutive hits"
                );
            }
        }
    }
}

fn assert_discrete_drum_circuits_drift_invariants() {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_44K1, 1, u64::MAX);
    let mut nodes: [Box<dyn GraphNode>; 4] = [
        Box::new(KickSynthNode::default()),
        Box::new(SnareSynthNode::default()),
        Box::new(HiHatSynthNode::default()),
        Box::new(ClapSynthNode::default()),
    ];
    for node in &mut nodes {
        node.activate(f64::from(SR_44K1), BLOCK_256);
        for &drift in &[0.0_f32, 0.6] {
            node.reset();
            node.set_parameter("analog_drift", DataValue::Control(drift));
            let num_inputs = node.definition().inputs.len();
            let mut hits = [Vec::new(), Vec::new()];
            for hit in &mut hits {
                for blk in 0..800 {
                    let ports: Vec<DataValue> = (0..num_inputs)
                        .map(|idx| {
                            if idx == 0 {
                                DataValue::Control(if blk == 0 { 0.9 } else { 0.0 })
                            } else {
                                DataValue::None
                            }
                        })
                        .collect();
                    let batch = DataBatch::new(ports);
                    let out = node.process_buffer(batch, BLOCK_256, &mut pool, &ctx);
                    if blk < 12 {
                        hit.extend_from_slice(out[0].as_audio().expect("audio").as_raw());
                    }
                    out.return_to_pool(&mut pool);
                }
            }
            let name = node.definition().name;
            if drift == 0.0 {
                assert_eq!(
                    hits[0], hits[1],
                    "{name} at analog_drift=0.0 must render bit-identical consecutive hits"
                );
            } else {
                assert_ne!(
                    hits[0], hits[1],
                    "{name} at analog_drift=0.6 must vary organically across consecutive hits"
                );
            }
        }
    }
}

struct TempCachedVowelWav(PathBuf);
impl Drop for TempCachedVowelWav {
    fn drop(&mut self) {
        if self.0.exists() {
            std::fs::remove_file(&self.0).expect("cleanup temp vocal cache wav");
        }
    }
}

fn resolve_default_flm_cache_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("FLM_VOICE_CACHE_DIR")
        && !dir.is_empty()
    {
        return PathBuf::from(dir);
    }
    if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("tona/flm_voice_cache");
    }
    if let Some(home) = std::env::var_os("HOME")
        && !home.is_empty()
    {
        return PathBuf::from(home).join(".cache/tona/flm_voice_cache");
    }
    PathBuf::from("target/flm_voice_cache")
}

fn seed_pocket_tts_vowel_wav(
    lyric_token: &str,
    base_midi: u8,
    f0_hz: f32,
    formants: &[(f32, f32)],
) -> TempCachedVowelWav {
    let dir = resolve_default_flm_cache_dir();
    std::fs::create_dir_all(&dir).expect("create vocal cache dir");
    let wav_path = dir.join(tonband::dsp::vocal_synth::pocket_tts_cache_wav_filename(
        VoicePreset::Nova,
        lyric_token,
        base_midi,
    ));

    let n = (0.48 * VOCAL_SR_24K) as usize;
    let mut pcm = vec![0.0_f32; n];
    for h in 1..=56_u32 {
        let f = (h as f32) * f0_hz;
        if f >= 5_000.0 {
            break;
        }
        let (mut re, mut im) = (1.0_f32, 0.0_f32);
        for &(fc, bw) in formants {
            let r = f / fc;
            let d = f * bw / (fc * fc);
            let a = 1.0 - r * r;
            let den = a * a + d * d;
            let (nr, ni) = (re * a + im * d, im * a - re * d);
            re = nr / den;
            im = ni / den;
        }
        let amp = re.hypot(im) / (h as f32);
        let ph = im.atan2(re) - 0.30 * (h as f32);
        for (i, s) in pcm.iter_mut().enumerate() {
            let t = (i as f32) / VOCAL_SR_24K;
            *s += amp * (core::f32::consts::TAU * f * t + ph).cos();
        }
    }
    let pk = pcm.iter().fold(1e-9_f32, |m, &x| m.max(x.abs()));
    let fade = (0.02 * VOCAL_SR_24K) as usize;
    let mut bytes = Vec::with_capacity(44 + n * 2);
    let data_bytes = (n * 2) as u32;
    let sr_u32 = VOCAL_SR_24K as u32;
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&sr_u32.to_le_bytes());
    bytes.extend_from_slice(&(sr_u32 * 2).to_le_bytes());
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&16_u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_bytes.to_le_bytes());
    for (i, &x) in pcm.iter().enumerate() {
        let edge = i.min(n - 1 - i);
        let w = if edge < fade {
            0.5 * (1.0 - (core::f32::consts::PI * (edge as f32) / (fade as f32)).cos())
        } else {
            1.0
        };
        let norm = (x / pk * 0.65 * w).clamp(-0.99, 0.99);
        let s16 = (norm * 32_767.0).round() as i16;
        bytes.extend_from_slice(&s16.to_le_bytes());
    }
    std::fs::write(&wav_path, bytes).expect("write cached vowel wav");
    TempCachedVowelWav(wav_path)
}

fn measure_short_yin_p2p_st(mono: &[f32], sr: f32) -> f32 {
    let start = (0.22 * sr) as usize;
    let end = ((0.78 * sr) as usize).min(mono.len());
    let win = 480_usize;
    let hop = 120_usize;
    let mut f0s = Vec::new();
    let mut pos = start;
    while pos + win <= end {
        if let Some(f0) = detect_pitch_yin(
            &mono[pos..pos + win],
            sr,
            240.0,
            720.0,
            DEFAULT_YIN_THRESHOLD,
        ) {
            f0s.push(f0);
        }
        pos += hop;
    }
    assert!(f0s.len() >= 16, "expected >=16 pitched YIN frames");
    let lo = f0s.iter().copied().fold(f32::MAX, f32::min);
    let hi = f0s.iter().copied().fold(0.0_f32, f32::max);
    12.0 * (hi / lo).log2()
}

#[test]
fn ml85_td_psola_full_2st_vibrato_excursion_scales_monotonically() {
    let vowel_a = [(800.0_f32, 80.0_f32), (1_200.0, 100.0), (2_500.0, 150.0)];
    let _guard_a = seed_pocket_tts_vowel_wav("ml85viba", 60, 195.0, &vowel_a);

    let depths = [0.0_f32, 0.2, 1.0, 1.8, 2.0];
    let mut p2p_st = Vec::with_capacity(depths.len());
    for &vib in &depths {
        let cfg = VoiceSynthConfig {
            voice: VoicePreset::Nova,
            model: VoiceSynthModel::PocketTts,
            vibrato_depth: vib,
            text: String::from("ml85viba"),
            sample_rate: VOCAL_SR_24K,
            base_midi: 60,
            ..VoiceSynthConfig::default()
        };
        let notes = [SungSyllableNote {
            text: String::from("ml85viba"),
            midi_note: 69,
            start_sec: 0.0,
            duration_sec: 0.90,
            velocity: 1.0,
        }];
        let out = synthesize_sung_phrase(&cfg, &notes, 0.90, VOCAL_SR_24K);
        let mono: Vec<f32> = out
            .left
            .iter()
            .zip(&out.right)
            .map(|(&l, &r)| f32::midpoint(l, r))
            .collect();
        p2p_st.push(measure_short_yin_p2p_st(&mono, VOCAL_SR_24K));
    }
    for w in p2p_st.windows(2) {
        assert!(
            w[1] > w[0],
            "TD-PSOLA vibrato F0 peak-to-peak excursion must increase monotonically across [0.0, 0.2, 1.0, 1.8, 2.0]: {p2p_st:?}"
        );
    }
    assert!(
        p2p_st[3] > 2.4 && p2p_st[4] > p2p_st[2] * 1.45,
        "TD-PSOLA vibrato at 1.8..2.0 st must reach full excursion without hidden clamp: {p2p_st:?}"
    );
}

#[test]
fn ml85_td_psola_upward_7st_preserves_vowel_spectral_envelope() {
    let vowel_o = [(450.0_f32, 70.0_f32), (850.0, 90.0), (2_400.0, 140.0)];
    let src_f0 = 440.0 * 2.0_f32.powf((55.0 - 69.0) / 12.0); // G3 = 196.0 Hz
    let dst_midi = 62_u8; // D4 = +7 semitones (293.66 Hz)
    let dst_f0 = 440.0 * 2.0_f32.powf((f32::from(dst_midi) - 69.0) / 12.0);
    let _guard_o = seed_pocket_tts_vowel_wav("ml85formo", 60, src_f0, &vowel_o);

    let cfg = VoiceSynthConfig {
        voice: VoicePreset::Nova,
        model: VoiceSynthModel::PocketTts,
        vibrato_depth: 0.0,
        formant_shift: 0.0,
        formant_shift_semitones: 0.0,
        text: String::from("ml85formo"),
        sample_rate: VOCAL_SR_24K,
        base_midi: 60,
        ..VoiceSynthConfig::default()
    };
    let notes = [SungSyllableNote {
        text: String::from("ml85formo"),
        midi_note: dst_midi,
        start_sec: 0.0,
        duration_sec: 0.70,
        velocity: 1.0,
    }];
    let out_o = synthesize_sung_phrase(&cfg, &notes, 0.70, VOCAL_SR_24K);
    let mono_o: Vec<f32> = out_o
        .left
        .iter()
        .zip(&out_o.right)
        .map(|(&l, &r)| f32::midpoint(l, r))
        .collect();
    let win = &mono_o[(0.25 * VOCAL_SR_24K) as usize..(0.55 * VOCAL_SR_24K) as usize];

    let env_at = |f: f32| -> f64 {
        let m: f64 = vowel_o
            .iter()
            .map(|&(fc, bw)| {
                let r = f64::from(f / fc);
                let d = f64::from(f * bw / (fc * fc));
                1.0 / ((1.0 - r * r).powi(2) + d * d).sqrt()
            })
            .product();
        20.0 * (m / f64::from(f / src_f0)).max(1e-9).log10()
    };
    let ratio = dst_f0 / src_f0;
    let mut psola_db = Vec::new();
    let mut true_db = Vec::new();
    let mut uncomp_db = Vec::new();
    for h in 1..=10_u32 {
        let f = (h as f32) * dst_f0;
        psola_db.push(10.0 * dft_bin_power(win, f, VOCAL_SR_24K).max(1e-18).log10());
        true_db.push(env_at(f));
        uncomp_db.push(env_at(f / ratio));
    }
    let zero_mean = |v: &[f64]| -> Vec<f64> {
        let m = v.iter().sum::<f64>() / (v.len() as f64);
        v.iter().map(|&x| x - m).collect()
    };
    let (p_z, t_z, u_z) = (
        zero_mean(&psola_db),
        zero_mean(&true_db),
        zero_mean(&uncomp_db),
    );
    let err_psola = (p_z
        .iter()
        .zip(&t_z)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        / p_z.len() as f64)
        .sqrt();
    let err_uncomp = (u_z
        .iter()
        .zip(&t_z)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        / u_z.len() as f64)
        .sqrt();
    assert!(
        err_psola < 3.5 && err_psola * 3.0 < err_uncomp,
        "Upward +7 st TD-PSOLA formant envelope error ({err_psola:.2} dB) must stay < 3.5 dB and >3x better than uncompensated shift ({err_uncomp:.2} dB)\n  p_z={p_z:.1?}\n  t_z={t_z:.1?}"
    );
}

#[test]
fn ml85_dedicated_shaker_guiro_tambourine_models_and_pure_hat_tone_continuity() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    assert_eq!(DrumModel::COUNT, 14);
    assert_eq!(DrumModel::Shaker as u8, 11);
    assert_eq!(DrumModel::Guiro as u8, 12);
    assert_eq!(DrumModel::Tambourine as u8, 13);
    assert_eq!(
        DEFAULT_PADS[PAD_IDX_TAMBOURINE].model,
        DrumModel::Tambourine
    );

    let render_model = |model: DrumModel, tone: f32| -> Vec<f32> {
        let mut v = DrumVoice::new(model, SR_48K);
        v.set_noise_seed(0x4D4C_3835);
        v.trigger();
        (0..8_192)
            .map(|_| v.process(0.5, 0.5, 1.0, 1.0, 0.4, tone))
            .collect()
    };

    let shaker = render_model(DrumModel::Shaker, 0.5);
    let guiro = render_model(DrumModel::Guiro, 0.5);
    let tambourine = render_model(DrumModel::Tambourine, 0.5);
    let open_hat = render_model(DrumModel::OpenHat, 0.5);

    let (cent_shaker, _, rms_shaker) = hat_centroid_and_air(&shaker, SR_48K);
    let (cent_guiro, _, rms_guiro) = hat_centroid_and_air(&guiro, SR_48K);
    let (cent_tamb, air_tamb, rms_tamb) = hat_centroid_and_air(&tambourine, SR_48K);

    assert!(rms_shaker > -36.0 && rms_guiro > -36.0 && rms_tamb > -36.0);
    assert!(
        cent_guiro < cent_shaker && cent_shaker < cent_tamb && air_tamb > 0.25,
        "Expected woody Guiro ({cent_guiro:.0} Hz) < crisp Shaker ({cent_shaker:.0} Hz) < shimmering Tambourine ({cent_tamb:.0} Hz, air={air_tamb:.2})"
    );
    for (a, b) in [
        (&shaker, &guiro),
        (&guiro, &tambourine),
        (&tambourine, &open_hat),
    ] {
        let diff_sq: f64 = a.iter().zip(b).map(|(x, y)| f64::from(x - y).powi(2)).sum();
        assert!((diff_sq / a.len() as f64).sqrt() > 0.01);
    }

    for model in [DrumModel::Shaker, DrumModel::Guiro, DrumModel::Tambourine] {
        let (c_lo, _, _) = hat_centroid_and_air(&render_model(model, 0.15), SR_48K);
        let (c_hi, _, _) = hat_centroid_and_air(&render_model(model, 0.90), SR_48K);
        assert!(
            c_hi > c_lo + 400.0,
            "{model:?} centroid must rise across tone 0.15 -> 0.90 ({c_lo:.0} -> {c_hi:.0} Hz)"
        );
    }

    // Default pad 14 (NOTE_TAMBOURINE) renders dedicated Tambourine model cleanly through DrumMachineNode
    let mut dm = DrumMachineNode::new();
    dm.activate_impl(f64::from(SR_48K), BLOCK_256);
    assert_eq!(
        dm.get_parameter_impl("pad14_model")
            .and_then(|v| v.as_control()),
        Some(DrumModel::Tambourine as u8 as f32)
    );
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_48K, STEREO_CH, u64::MAX);
    let midi = PooledBuffer::new(vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 9,
            note: NOTE_TAMBOURINE,
            velocity: 0.9,
        },
    }]);
    let out = dm.process_buffer(
        DataBatch::new(vec![DataValue::Midi(midi)]),
        BLOCK_256,
        &mut pool,
        &ctx,
    );
    let raw = out[0].as_audio().expect("DrumMachine audio").as_raw();
    assert!(raw.iter().all(|s| s.is_finite()) && raw.iter().any(|s| s.abs() > 0.01));
    out.return_to_pool(&mut pool);
    set_allow_pool_expansion(false);
}
