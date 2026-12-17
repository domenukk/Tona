//! Gate R & zero-RT-allocation integration suite for `tonband::game_audio` primitives.
//!
//! Covers all 7 upstreamed game-audio DSP modules (`stereo_convolution`, `swar_aux_bus`,
//! `simd_filters`, `psola_engine`, `speech_envelope`, `contact_foley`, `room_acoustics`) with
//! strict `AuditAllocator` + `RealTimeGuard` verification proving `0` audio-thread allocations AND
//! `0` audio-thread deallocations under multi-threaded test execution.

#![cfg(feature = "std")]

use core::f64::consts::TAU;
use std::alloc::System;

use fast_rands::{Rand, StdRand};
#[cfg(feature = "convolution-ir")]
use tonband::game_audio::{
    STEREO_CONV_CROSSFADE_MS, STEREO_CONV_DEFAULT_SAMPLE_RATE_HZ, STEREO_CONV_PARTITION_FRAMES,
    StereoConvolutionCrossfader, StereoImpulseResponse, StereoIrPreset, StereoPartitionedReverb,
    StereoPresetBank, synthesize_stereo_ir,
};
#[cfg(target_has_atomic = "64")]
use tonband::game_audio::{
    SWAR_AUX_BLOCK_FRAMES, SWAR_AUX_RING_FRAMES, SwarAuxSendState, SwarStereoAuxBus,
    pack_stereo_q22, unpack_stereo_q22,
};
use tonband::{
    dsp::{
        biquad::{BiquadCoeffs, Df2tBiquadState},
        filter::{BUTTERWORTH_Q, FilterType, LiteSvf},
        spatial_acoustics::SpatialPosition3D,
    },
    fast_math::fast_tanh,
    game_audio::{
        AcousticPortal, CONTACT_LOOP_TARGET_PEAK, ContactFoleyTracker, ContactManifoldInput,
        ContactMotionKind, ContactPairKey, ContactSurfaceProfile, ContactTextureKind,
        DEFAULT_STEREO_WIDTH_DIMENSION_MIX, EngineDamageState, PSOLA_DEFAULT_SAMPLE_RATE_HZ,
        PSOLA_OUTPUT_CEILING, ProximityDominanceMixer, ProximityEmitterInput, ProximityMixConfig,
        ProximityMixOutput, PsolaDriveParams, PsolaEnginePreset, PsolaEngineSynth,
        SPEECH_ATTACK_TAU_SECS, STEREO_MASTER_DEFAULT_SAMPLE_RATE_HZ, SimdSvf4, SpeechBandAnalyzer,
        SpeechViseme, StereoEllipticalMonoizer, StereoMasterStage, TrackingNotchBank4,
        clamped_portal_anchor, classify_contact_motion, classify_speech_viseme,
        combine_occlusion_lowpass_hz, compute_diffraction_lowpass_hz, compute_warped_stereo_pan,
        evaluate_portal_diffraction, fast_tanh_f32x4, fast_tanh_pade76, project_mouth_shapes,
        soft_knee_limit_f32x4, synthesize_contact_texture_loop,
    },
    safety::{AuditAllocator, RealTimeGuard},
};
use wide::f32x4;

#[global_allocator]
static ALLOC: AuditAllocator<System> = AuditAllocator(System);

fn next_bipolar(rng: &mut StdRand) -> f32 {
    let raw = rng.next() >> 40;
    ((raw as f32) * (1.0 / 16_777_216.0)) * 2.0 - 1.0
}

fn subbass_correlation(interleaved: &[f32], sr: f64) -> f64 {
    let alpha = 1.0 - (-TAU * 120.0 / sr).exp();
    let (mut lp_l, mut lp_r, mut sl2, mut sr2, mut slr) = (0.0_f64, 0.0, 0.0, 0.0, 0.0);
    for &[l, r] in interleaved.as_chunks::<2>().0 {
        lp_l += alpha * (f64::from(l) - lp_l);
        lp_r += alpha * (f64::from(r) - lp_r);
        sl2 += lp_l * lp_l;
        sr2 += lp_r * lp_r;
        slr += lp_l * lp_r;
    }
    let denom = (sl2 * sr2).sqrt();
    if denom > 1.0e-12 { slr / denom } else { 1.0 }
}

// ── 1. Stereo Partitioned Convolution & Crossfader ───────────────────────────

#[cfg(feature = "convolution-ir")]
#[test]
fn stereo_convolution_matches_direct_time_domain_and_handles_192khz_and_32_partition_wrap() {
    let tap_idx = STEREO_CONV_PARTITION_FRAMES + 137;
    let mut left_ir = vec![0.0_f32; STEREO_CONV_PARTITION_FRAMES * 2];
    let mut right_ir = vec![0.0_f32; STEREO_CONV_PARTITION_FRAMES * 2];
    left_ir[19] = 0.45;
    left_ir[tap_idx] = -0.35;
    right_ir[41] = -0.50;
    right_ir[tap_idx + 11] = 0.25;
    let custom_ir = StereoImpulseResponse {
        left: left_ir.clone(),
        right: right_ir.clone(),
        sample_rate_hz: STEREO_CONV_DEFAULT_SAMPLE_RATE_HZ,
        partition_count: 2,
    };
    let mut rev =
        StereoPartitionedReverb::new(StereoIrPreset::Cabin, STEREO_CONV_DEFAULT_SAMPLE_RATE_HZ);
    rev.load_impulse_response(StereoIrPreset::Cabin, &custom_ir);
    rev.set_wet_mix(1.0);

    let frames = STEREO_CONV_PARTITION_FRAMES * 5;
    let mut rng = StdRand::with_seed(0xC047_0101);
    let dry_l: Vec<f32> = (0..frames).map(|_| next_bipolar(&mut rng) * 0.5).collect();
    let dry_r: Vec<f32> = (0..frames).map(|_| next_bipolar(&mut rng) * 0.5).collect();
    let mut wet_l = vec![0.0_f32; frames];
    let mut wet_r = vec![0.0_f32; frames];

    let bank_48 = StereoPresetBank::for_sample_rate(STEREO_CONV_DEFAULT_SAMPLE_RATE_HZ);
    let rt_guard = RealTimeGuard::new();
    rev.process_block_stereo(&dry_l, &dry_r, &mut wet_l, &mut wet_r);
    // H6: Swapping out a single-owner custom IR returns the displaced `Arc` for off-RT drop.
    let displaced = rev.set_preset_from_bank(&bank_48, StereoIrPreset::Alley);
    drop(rt_guard);
    assert!(displaced.is_some());
    drop(displaced);

    let mut max_err = 0.0_f32;
    for n in STEREO_CONV_PARTITION_FRAMES..frames {
        let src_n = n - STEREO_CONV_PARTITION_FRAMES;
        let mut ref_l = 0.0_f32;
        let mut ref_r = 0.0_f32;
        for (k, (&hl, &hr)) in left_ir.iter().zip(&right_ir).enumerate() {
            if src_n >= k {
                ref_l += dry_l[src_n - k] * hl;
                ref_r += dry_r[src_n - k] * hr;
            }
        }
        max_err = max_err
            .max((wet_l[n] - ref_l).abs())
            .max((wet_r[n] - ref_r).abs());
    }
    assert!(
        max_err < 1.0e-4,
        "stereo partitioned OLA diverged from direct convolution: max_err={max_err}"
    );

    // 192 kHz Cabin scales partitions 4 -> 16, damping scales with sample rate, and final sample == 0.
    assert_eq!(
        StereoIrPreset::Cabin.partition_count_for_sample_rate(48_000.0),
        4
    );
    assert_eq!(
        StereoIrPreset::Cabin.partition_count_for_sample_rate(192_000.0),
        16
    );
    let cabin_192 = synthesize_stereo_ir(StereoIrPreset::Cabin, 192_000.0);
    assert_eq!(cabin_192.partition_count, 16);
    assert_eq!(cabin_192.left.last().copied(), Some(0.0));
    assert_eq!(cabin_192.right.last().copied(), Some(0.0));
    assert!(
        StereoIrPreset::Tunnel.damping_alpha_for_sample_rate(192_000.0)
            < StereoIrPreset::Tunnel.damping_alpha_for_sample_rate(48_000.0) * 0.4
    );

    // 32-partition Cathedral ring wraparound remains finite and sustained.
    let mut cathedral = StereoPartitionedReverb::new(
        StereoIrPreset::Cathedral,
        STEREO_CONV_DEFAULT_SAMPLE_RATE_HZ,
    );
    cathedral.set_wet_mix(1.0);
    let wrap_frames = STEREO_CONV_PARTITION_FRAMES * 40;
    let mut in_wrap = vec![0.0_f32; wrap_frames];
    in_wrap[0] = 1.0;
    let mut out_l = vec![0.0_f32; wrap_frames];
    let mut out_r = vec![0.0_f32; wrap_frames];
    let rt_wrap = RealTimeGuard::new();
    cathedral.process_block_stereo(&in_wrap, &in_wrap, &mut out_l, &mut out_r);
    drop(rt_wrap);
    assert!(out_l.iter().all(|v| v.is_finite()) && out_r.iter().all(|v| v.is_finite()));
    let peak_late = out_l[STEREO_CONV_PARTITION_FRAMES * 20..]
        .iter()
        .fold(0.0_f32, |acc, &v| acc.max(v.abs()));
    assert!(
        peak_late > 1.0e-4,
        "expected sustained 32-partition cathedral tail"
    );
}

#[cfg(feature = "convolution-ir")]
#[test]
fn stereo_convolution_crossfader_zero_ghost_tails_mid_fade_continuity_and_zero_rt_allocs() {
    let mut xf = StereoConvolutionCrossfader::new(
        STEREO_CONV_DEFAULT_SAMPLE_RATE_HZ,
        STEREO_CONV_CROSSFADE_MS,
    );
    let block = 512_usize;
    let impulse_l = {
        let mut v = vec![0.0_f32; block];
        v[0] = 0.9;
        v[17] = -0.7;
        v
    };
    let impulse_r = impulse_l.clone();
    let silence = vec![0.0_f32; block];
    let mut out_l = vec![0.0_f32; block];
    let mut out_r = vec![0.0_f32; block];

    let rt_guard = RealTimeGuard::new();

    // 1. Round-trip Tunnel -> None -> Tunnel leaks zero ghost tail on re-entry.
    xf.snap_to_preset_with_wet_mix(Some(StereoIrPreset::Tunnel), 0.75);
    xf.process_block_stereo(&impulse_l, &impulse_r, &mut out_l, &mut out_r);
    xf.set_target_preset_with_wet_mix(None, 0.0);
    let wet_after_none = xf.wet_mix();
    for _ in 0..8 {
        xf.process_block_stereo(&silence, &silence, &mut out_l, &mut out_r);
    }
    xf.set_target_preset_with_wet_mix(Some(StereoIrPreset::Tunnel), 0.75);
    xf.process_block_stereo(&silence, &silence, &mut out_l, &mut out_r);
    let ghost_peak = out_l
        .iter()
        .chain(&out_r)
        .fold(0.0_f32, |acc, &v| acc.max(v.abs()));

    // 2. H5: Settled `wet_mix == 0.0` bypass resets active slot so raising wet later emits 0.0 ghost tail.
    xf.snap_to_preset_with_wet_mix(Some(StereoIrPreset::Tunnel), 0.80);
    xf.process_block_stereo(&impulse_l, &impulse_r, &mut out_l, &mut out_r);
    xf.set_wet_mix(0.0);
    for _ in 0..24 {
        xf.process_block_stereo(&silence, &silence, &mut out_l, &mut out_r);
    }
    let settled_zero = xf.is_settled_bypass();
    xf.set_wet_mix(0.80);
    xf.process_block_stereo(&silence, &silence, &mut out_l, &mut out_r);
    let wet_zero_resurrect_peak = out_l
        .iter()
        .chain(&out_r)
        .fold(0.0_f32, |acc, &v| acc.max(v.abs()));

    // 3. Rapid < 45 ms mid-fade re-trigger preserves outgoing tail.
    xf.snap_to_preset_with_wet_mix(Some(StereoIrPreset::Tunnel), 0.80);
    xf.process_block_stereo(&impulse_l, &impulse_r, &mut out_l, &mut out_r);
    xf.process_block_stereo(&impulse_l, &impulse_r, &mut out_l, &mut out_r);
    xf.set_target_preset_with_wet_mix(None, 0.0);
    let short_step = 480_usize;
    xf.process_block_stereo(
        &silence[..short_step],
        &silence[..short_step],
        &mut out_l[..short_step],
        &mut out_r[..short_step],
    );
    let pre_peak = out_l[..short_step]
        .iter()
        .fold(0.0_f32, |acc, &v| acc.max(v.abs()));
    xf.set_target_preset_with_wet_mix(Some(StereoIrPreset::Cabin), 0.65);
    xf.process_block_stereo(
        &silence[..short_step],
        &silence[..short_step],
        &mut out_l[..short_step],
        &mut out_r[..short_step],
    );
    let post_peak = out_l[..short_step]
        .iter()
        .fold(0.0_f32, |acc, &v| acc.max(v.abs()));

    // 4. Cycle all 4 presets live with zero allocations/deallocations.
    for preset in StereoIrPreset::ALL {
        xf.set_target_preset_with_wet_mix(Some(preset), 0.5);
        xf.process_block_stereo(&impulse_l, &impulse_r, &mut out_l, &mut out_r);
    }
    drop(rt_guard);

    assert_eq!(wet_after_none, 0.0, "H5: target=None must update wet_mix()");
    assert_eq!(ghost_peak, 0.0, "stale FDL ghost tail leaked on re-entry");
    assert!(
        settled_zero,
        "H5: expected settled bypass at wet_mix == 0.0"
    );
    assert_eq!(
        wet_zero_resurrect_peak, 0.0,
        "H5: frozen FDL tail resurrected after wet_mix == 0.0 bypass"
    );
    assert!(
        pre_peak > 1.0e-3 && post_peak > pre_peak * 0.20,
        "rapid <45 ms re-trigger dropped active outgoing tail: pre={pre_peak}, post={post_peak}"
    );
}

// ── 2. SWAR Q9.22 Wait-Free Stereo Aux Bus ───────────────────────────────────

#[cfg(target_has_atomic = "64")]
#[test]
fn swar_aux_bus_255_voice_overflow_immunity_resampling_and_zero_rt_allocs() {
    // 1. 255 simultaneous full-scale voices sum cleanly without signed L->R carry bleed.
    let mut acc = 0_i64;
    for _ in 0..255 {
        acc = acc.wrapping_add(pack_stereo_q22(1.0, -1.0));
    }
    let (ul, ur) = unpack_stereo_q22(acc);
    assert!((ul - 255.0).abs() < 1.0e-3 && (ur + 255.0).abs() < 1.0e-3);

    // 2. H2: Extra detach_consumer never underflows to usize::MAX.
    let bus = SwarStereoAuxBus::new();
    assert_eq!(bus.detach_consumer(), 0);
    assert!(!bus.has_active_consumer());
    bus.attach_consumer();
    assert!(bus.has_active_consumer());

    // 3. H1 & M9: Linear ramp pushed at 0.5x produces exact interpolated waveform with zero
    // duplication of block[0] and continuous boundary crossing into block 2.
    let mut send_state = SwarAuxSendState::default();
    let mut blk1 = vec![0.0_f32; SWAR_AUX_BLOCK_FRAMES * 2];
    let mut blk2 = vec![0.0_f32; SWAR_AUX_BLOCK_FRAMES * 2];
    for i in 0..SWAR_AUX_BLOCK_FRAMES {
        blk1[i * 2] = (i as f32) * 0.01;
        blk1[i * 2 + 1] = -(i as f32) * 0.005;
        let j = i + SWAR_AUX_BLOCK_FRAMES;
        blk2[i * 2] = (j as f32) * 0.01;
        blk2[i * 2 + 1] = -(j as f32) * 0.005;
    }
    let mut drained = [[0.0_f32; SWAR_AUX_BLOCK_FRAMES * 2]; 6];

    let rt_guard = RealTimeGuard::new();
    let written_b1 = bus.push_stereo_scaled(&mut send_state, &blk1, 0.5);
    let written_b2 = bus.push_stereo_scaled(&mut send_state, &blk2, 0.5);
    // Anchor lead is 2 blocks (128 frames), so blocks 2..5 contain our interpolated ramp.
    for slot in &mut drained {
        bus.pop_block_into(slot);
    }

    // 4. C1: Backpressure budget == 0 leaves `state` untouched and returns 0.
    let mut bp_state = SwarAuxSendState::default();
    let big = [0.25_f32; 512];
    let mut total_bp_written = 0_usize;
    for _ in 0..30 {
        total_bp_written += bus.push_stereo_scaled(&mut bp_state, &big, 1.0);
    }
    let state_before_full = bp_state;
    let zero_written = bus.push_stereo_scaled(&mut bp_state, &big, 0.5);

    let gen_before = bus.reset_generation();
    bus.clear_ring();
    let gen_after = bus.reset_generation();
    drop(rt_guard);

    // Block 1 emits 0.0, 0.5, ..., 63.0 (127 frames); block 2 emits -0.5, 0.0, ..., 63.0 (128 frames).
    assert_eq!(written_b1, SWAR_AUX_BLOCK_FRAMES * 2 - 1);
    assert_eq!(written_b2, SWAR_AUX_BLOCK_FRAMES * 2);
    // Verify exact non-zero interpolated samples in block 2 (anchor lead = 2 blocks).
    assert!(
        (drained[2][0] - 0.0).abs() < 1.0e-5,
        "frame 0 = {}",
        drained[2][0]
    );
    assert!(
        (drained[2][2] - 0.005).abs() < 1.0e-5,
        "H1: frame 1 must interpolate 0.5*(blk1[0]+blk1[1])=0.005, got {}",
        drained[2][2]
    );
    assert!(
        (drained[2][4] - 0.010).abs() < 1.0e-5,
        "frame 2 = {}",
        drained[2][4]
    );
    // Verify block 1 -> block 2 boundary sample at output index 127 (= drained[3][126]) = 63.5 * 0.01 = 0.635.
    assert!(
        (drained[3][126] - 0.635).abs() < 1.0e-4,
        "H1: boundary frame 127 must interpolate 0.5*(blk1[63]+blk2[0])=0.635, got {}",
        drained[3][126]
    );
    assert!(total_bp_written < SWAR_AUX_RING_FRAMES);
    assert_eq!(zero_written, 0, "C1: budget == 0 must return 0");
    assert_eq!(
        bp_state.cursor, state_before_full.cursor,
        "C1: budget == 0 must not mutate state"
    );
    assert_eq!(gen_after, gen_before + 1);
    assert_eq!(bus.detach_consumer(), 0);
    assert!(!bus.has_active_consumer());
}

// ── 3. SIMD Filters, Monotonic Padé [7/6] Tanh, Monoizer & Tracking Notch ───

#[test]
fn simd_filters_match_scalar_reference_and_enforce_stereo_mastering_invariants() {
    // 1. fast_tanh_f32x4 strict monotonicity, bit-exact parity with fast_tanh_pade76, NaN->0.
    let mut prev = -2.0_f32;
    let mut max_err_exact = 0.0_f32;
    let mut max_err_scalar = 0.0_f32;
    for step in -2_000_i16..=2_000 {
        let x = f32::from(step) * 0.005;
        let y = fast_tanh_f32x4(f32x4::splat(x)).to_array()[0];
        let y_scalar = fast_tanh_pade76(x);
        assert!(y >= prev, "fast_tanh_f32x4 non-monotonic at x={x}");
        assert!((y - y_scalar).abs() < 1.0e-6);
        prev = y;
        max_err_exact = max_err_exact.max((y - x.tanh()).abs());
        max_err_scalar = max_err_scalar.max((y - fast_tanh(x)).abs());
    }
    assert!(max_err_exact < 1.0e-4, "max_err_exact={max_err_exact}");
    assert!(max_err_scalar < 2.0e-4, "max_err_scalar={max_err_scalar}");
    assert_eq!(fast_tanh_f32x4(f32x4::splat(5.0)).to_array()[0], 1.0);
    assert_eq!(fast_tanh_f32x4(f32x4::splat(-5.0)).to_array()[0], -1.0);
    assert_eq!(
        fast_tanh_f32x4(f32x4::from_array([
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            0.0
        ]))
        .to_array(),
        [0.0, 0.0, 0.0, 0.0]
    );

    // M4: Huge finite inputs (f32::MAX) asymptote to knee_start + headroom, never dropping to knee_start.
    let headroom = 0.96_f32 - 0.85_f32;
    let lim = soft_knee_limit_f32x4(
        f32x4::from_array([0.5, -0.5, f32::MAX, -f32::MAX]),
        0.85,
        headroom,
        headroom.recip(),
    )
    .to_array();
    assert_eq!(lim[0], 0.5);
    assert_eq!(lim[1], -0.5);
    assert!(
        lim[2] > 0.955 && lim[2] <= 0.96,
        "M4 huge input lim={}",
        lim[2]
    );
    assert!(
        lim[3] < -0.955 && lim[3] >= -0.96,
        "M4 huge neg lim={}",
        lim[3]
    );

    // 2. SimdSvf4 parity vs 4x scalar LiteSvf within 1e-5.
    let cutoffs = [220.0_f32, 245.0, 920.0, 985.0];
    let qs = [BUTTERWORTH_Q, BUTTERWORTH_Q, 0.72, 0.72];
    let sr = STEREO_MASTER_DEFAULT_SAMPLE_RATE_HZ;
    let mut simd = SimdSvf4::default();
    simd.set_all_lanes_q(cutoffs, qs, sr);
    let mut scalar: [LiteSvf; 4] = core::array::from_fn(|i| {
        let mut s = LiteSvf::default();
        s.set_svf_q(cutoffs[i], qs[i], FilterType::Lowpass, sr);
        s
    });
    let mut rng = StdRand::with_seed(0x517C_C1B7);
    let mut max_diff = 0.0_f32;
    let rt_svf = RealTimeGuard::new();
    for _ in 0..2_048 {
        let wl = next_bipolar(&mut rng);
        let wr = next_bipolar(&mut rng);
        let (lp, bp) = simd.process_lp_bp(f32x4::from_array([wl, wr, wl, wr]));
        let lp_a = lp.to_array();
        let bp_a = bp.to_array();
        let s0 = scalar[0].process_lowpass(wl, scalar[0].a1, scalar[0].a2, scalar[0].a3);
        let s1 = scalar[1].process_lowpass(wr, scalar[1].a1, scalar[1].a2, scalar[1].a3);
        let s2 = scalar[2].process_bandpass(wl, scalar[2].a1, scalar[2].a2, scalar[2].a3);
        let s3 = scalar[3].process_bandpass(wr, scalar[3].a1, scalar[3].a2, scalar[3].a3);
        max_diff = max_diff
            .max((lp_a[0] - s0).abs())
            .max((lp_a[1] - s1).abs())
            .max((bp_a[2] - s2).abs())
            .max((bp_a[3] - s3).abs());
    }
    drop(rt_svf);
    assert!(
        max_diff < 1.0e-5,
        "SimdSvf4 diverged from scalar LiteSvf: {max_diff}"
    );

    // 3. StereoEllipticalMonoizer anchors uncorrelated dual-noise sub-bass >= 0.85.
    let frames = 48_000_usize;
    let mut buf = vec![0.0_f32; frames * 2];
    let mut rng_l = StdRand::with_seed(0x1234_5678_9ABC_DEF0);
    let mut rng_r = StdRand::with_seed(0xFEDC_BA98_7654_3210);
    let (mut pink_l, mut pink_r) = (0.0_f32, 0.0_f32);
    for pair in buf.as_chunks_mut::<2>().0 {
        let wl = next_bipolar(&mut rng_l);
        let wr = next_bipolar(&mut rng_r);
        pink_l += 0.04 * (wl - pink_l);
        pink_r += 0.04 * (wr - pink_r);
        pair[0] = pink_l + 0.15 * wl;
        pair[1] = pink_r + 0.15 * wr;
    }
    let raw_sub = subbass_correlation(&buf, 48_000.0);
    assert!(raw_sub.abs() < 0.15, "raw_sub={raw_sub:.4}");
    let mut monoizer = StereoEllipticalMonoizer::new(sr);
    let mut stage = StereoMasterStage::new(sr, DEFAULT_STEREO_WIDTH_DIMENSION_MIX);
    let mut notch = TrackingNotchBank4::new(sr, 2.2);
    notch.set_freqs_hz([452.0, 883.0, 1_594.0, 2_760.0]);

    let rt_master = RealTimeGuard::new();
    monoizer.process_stereo_interleaved(&mut buf);
    drop(rt_master);
    let sub_corr = subbass_correlation(&buf, 48_000.0);
    assert!(
        sub_corr >= 0.85,
        "elliptical monoizer sub-bass correlation={sub_corr:.4} (raw_sub={raw_sub:.4})"
    );

    // 4. StereoMasterStage widens collapsed mono above 255 Hz while keeping sub-bass locked,
    // and H7: bypassing with width_mix == 0.0 clears diffuser ring (zero stale burst on re-enable).
    let mut mono_buf = vec![0.0_f32; frames * 2];
    for (i, pair) in mono_buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let t = (i as f64) / 48_000.0;
        let s = (0.30 * (TAU * 75.0 * t).sin() + 0.25 * (TAU * 620.0 * t).sin()) as f32;
        pair[0] = s;
        pair[1] = s;
    }
    let mut silence_buf = vec![0.0_f32; 2_048 * 2];
    let mut reenable_buf = vec![0.0_f32; 1_024 * 2];
    let rt_stage = RealTimeGuard::new();
    stage.process_stereo_interleaved(&mut mono_buf);
    stage.process_stereo_interleaved_with_width(&mut silence_buf, 0.0);
    stage.process_stereo_interleaved_with_width(
        &mut reenable_buf,
        DEFAULT_STEREO_WIDTH_DIMENSION_MIX,
    );
    drop(rt_stage);
    assert!(subbass_correlation(&mono_buf, 48_000.0) >= 0.90);
    let stale_diffuser_peak = reenable_buf
        .iter()
        .fold(0.0_f32, |acc, &v| acc.max(v.abs()));
    assert!(
        stale_diffuser_peak < 1.0e-3,
        "H7: stale diffuser audio leaked after width_mix == 0 bypass: {stale_diffuser_peak}"
    );
    let side_energy: f64 = mono_buf
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[l, r]| {
            let s = 0.5 * (f64::from(l) - f64::from(r));
            s * s
        })
        .sum();
    assert!(
        side_energy > 1.0,
        "StereoMasterStage failed to widen >255 Hz mono"
    );

    // 5. H7: 192 kHz DC blocker preserves 50 Hz sub-bass (< 1.5 dB attenuation).
    let mut mono_192 = StereoEllipticalMonoizer::new(192_000.0);
    let mut sub50 = vec![0.0_f32; 19_200 * 2];
    for (i, pair) in sub50.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let s = (TAU * 50.0 * (i as f64) / 192_000.0).sin() as f32;
        pair[0] = s;
        pair[1] = s;
    }
    let pre50: f64 = sub50[19_200..]
        .iter()
        .map(|&s| f64::from(s) * f64::from(s))
        .sum();
    mono_192.process_stereo_interleaved(&mut sub50);
    let post50: f64 = sub50[19_200..]
        .iter()
        .map(|&s| f64::from(s) * f64::from(s))
        .sum();
    let loss50_db = 10.0 * (post50 / pre50.max(1.0e-18)).max(1.0e-12).log10();
    assert!(
        loss50_db > -1.5,
        "H7: 192 kHz DC blocker attenuated 50 Hz by {loss50_db:.2} dB"
    );

    // 6. TrackingNotchBank4 suppresses all 4 narrowband tones by >25 dB.
    let mut tones = vec![0.0_f32; 9_600 * 2];
    for (i, pair) in tones.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let t = (i as f64) / 48_000.0;
        let s = (0.25 * (TAU * 452.0 * t).sin()
            + 0.25 * (TAU * 883.0 * t).sin()
            + 0.25 * (TAU * 1_594.0 * t).sin()
            + 0.25 * (TAU * 2_760.0 * t).sin()) as f32;
        pair[0] = s;
        pair[1] = s;
    }
    let pre_e: f64 = tones[4_800..]
        .iter()
        .map(|&s| f64::from(s) * f64::from(s))
        .sum();
    let rt_notch = RealTimeGuard::new();
    notch.process_stereo_interleaved(&mut tones);
    drop(rt_notch);
    let post_e: f64 = tones[4_800..]
        .iter()
        .map(|&s| f64::from(s) * f64::from(s))
        .sum();
    let atten_db = 10.0 * (post_e / pre_e.max(1.0e-18)).max(1.0e-12).log10();
    assert!(
        atten_db < -25.0,
        "TrackingNotchBank4 atten_db={atten_db:.2}"
    );
}

// ── 4. PSOLA Formant-Preserving Engine Synthesizer ───────────────────────────

#[test]
fn psola_engine_odd_block_matches_frame_parity_respects_wrecked_mute_and_zero_rt_allocs() {
    let mut synth_block =
        PsolaEngineSynth::from_preset(PsolaEnginePreset::ExoticV10, PSOLA_DEFAULT_SAMPLE_RATE_HZ);
    let mut synth_frame =
        PsolaEngineSynth::from_preset(PsolaEnginePreset::ExoticV10, PSOLA_DEFAULT_SAMPLE_RATE_HZ);
    let drive = PsolaDriveParams {
        rpm_norm: 0.78,
        throttle: 0.90,
        load_factor: 0.85,
        damage: EngineDamageState::Healthy,
        gain: 0.85,
    };
    let len = 515_usize;
    let mut blk_l = vec![0.0_f32; len];
    let mut blk_r = vec![0.0_f32; len];
    let mut frm_l = vec![0.0_f32; len];
    let mut frm_r = vec![0.0_f32; len];

    let rt_guard = RealTimeGuard::new();
    synth_block.render_stereo_block(drive, &mut blk_l, &mut blk_r);
    for i in 0..len {
        let (l, r) = synth_frame.render_stereo_frame(drive);
        frm_l[i] = l;
        frm_r[i] = r;
    }
    let active_after = synth_block.active_grain_count();
    let wrecked = synth_block.render_stereo_frame(PsolaDriveParams {
        damage: EngineDamageState::Wrecked,
        ..drive
    });
    let active_after_wrecked = synth_block.active_grain_count();
    drop(rt_guard);

    let max_diff = blk_l
        .iter()
        .zip(&frm_l)
        .chain(blk_r.iter().zip(&frm_r))
        .fold(0.0_f32, |acc, (&a, &b)| acc.max((a - b).abs()));
    let peak = blk_l
        .iter()
        .chain(&blk_r)
        .fold(0.0_f32, |acc, &v| acc.max(v.abs()));
    // M6: Unified Padé [7/6] tanh yields < 1e-6 parity between block SIMD and scalar frame.
    assert!(
        max_diff < 1.0e-6,
        "M6: PSOLA block vs frame parity diff={max_diff}"
    );
    assert!(peak > 0.05 && peak <= PSOLA_OUTPUT_CEILING, "peak={peak}");
    assert!(active_after > 0, "expected active PSOLA overlap grains");
    assert_eq!(wrecked, (0.0, 0.0));
    assert_eq!(
        active_after_wrecked, 0,
        "M6: Wrecked must clear active grains"
    );
}

// ── 5. 4-Band SIMD Speech Spectral Envelope ──────────────────────────────────

#[test]
fn speech_band_analyzer_matches_scalar_biquad_cascade_classifies_visemes_and_zero_rt_allocs() {
    let sr = 48_000.0_f32;
    let frames = 2_048_usize;
    let low_tone: Vec<f32> = (0..frames)
        .map(|i| 0.45 * ((TAU * 240.0 * (i as f64) / f64::from(sr)).sin() as f32))
        .collect();
    let presence_tone: Vec<f32> = (0..frames)
        .map(|i| 0.45 * ((TAU * 2_800.0 * (i as f64) / f64::from(sr)).sin() as f32))
        .collect();
    let sib_tone: Vec<f32> = (0..frames)
        .map(|i| 0.45 * ((TAU * 4_330.0 * (i as f64) / f64::from(sr)).sin() as f32))
        .collect();
    let nan_block = vec![f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.25];

    // M9: Compute exact scalar reference via Df2tBiquadState and assert tight parity with env_low.low!
    let low_coeffs = BiquadCoeffs::bandpass(sr, 240.0, 0.85);
    let mut s0 = Df2tBiquadState::new();
    let mut s1 = Df2tBiquadState::new();
    let mut sq_sum = 0.0_f64;
    for &x in &low_tone {
        let m = s0.process(x, &low_coeffs);
        let y = s1.process(m, &low_coeffs);
        sq_sum += f64::from(y) * f64::from(y);
    }
    let ref_rms = (sq_sum / (frames as f64)).sqrt() as f32;
    let ref_x = ref_rms * 3.4;
    let ref_norm = (ref_x / (1.0 + ref_x * 0.65)).clamp(0.0, 1.0);
    let block_dt = (frames as f32) / sr;
    let ref_expected_low = ref_norm * (1.0 - (-block_dt / SPEECH_ATTACK_TAU_SECS).exp());

    let mut analyzer = SpeechBandAnalyzer::new(sr);
    let rt_guard = RealTimeGuard::new();
    let env_low = analyzer.analyze_block(&low_tone, 1);
    analyzer.reset();
    let env_split = analyzer.analyze_two_slices(&low_tone[..777], &low_tone[777..], 2);
    analyzer.reset();
    let env_presence = analyzer.analyze_block(&presence_tone, 3);
    analyzer.reset();
    let env_sib = analyzer.analyze_block(&sib_tone, 4);
    let env_nan = analyzer.analyze_block(&nan_block, 5);
    let env_decayed = analyzer.decay_silence(1.0, 6);
    drop(rt_guard);

    assert!(
        (env_low.low - ref_expected_low).abs() < 2.0e-3,
        "M9: SIMD SpeechBandAnalyzer diverged from scalar Df2tBiquadState: simd={}, ref={}",
        env_low.low,
        ref_expected_low
    );
    assert!((env_low.low - env_split.low).abs() < 1.0e-5);
    assert!(env_low.low > env_low.high * 4.0 && env_low.active);
    // M7: Presence band (2800 Hz) is live on SpeechEnvelopeSnapshot.
    assert!(env_presence.presence > env_presence.low * 4.0);
    assert!(env_sib.high > env_sib.low * 4.0);
    assert!(env_nan.energy.is_finite() && env_nan.low.is_finite());
    assert!(env_decayed.energy < env_nan.energy);
    assert_eq!(classify_speech_viseme(0.0, 0.0, 0.0), SpeechViseme::Silence);
    assert_eq!(classify_speech_viseme(0.1, 0.1, 0.6), SpeechViseme::Fv);
    assert_eq!(classify_speech_viseme(0.65, 0.1, 0.05), SpeechViseme::Oh);
    assert!(project_mouth_shapes(0.7, 0.4, 0.1).jaw_open > 0.5);
}

// ── 6. Physics Contact Scrape/Roll Foley & Seamless Texture Synthesis ────────

#[test]
fn contact_foley_separates_slip_vs_roll_holds_hysteresis_and_synthesizes_seamless_loops() {
    let up = SpatialPosition3D::new(0.0, 1.0, 0.0);
    let zero = SpatialPosition3D::new(0.0, 0.0, 0.0);
    let scrape_in = ContactManifoldInput {
        pair_key: ContactPairKey::new(10, 20),
        position: SpatialPosition3D::new(3.0, 0.0, 0.0),
        normal: up,
        rel_lin_vel: SpatialPosition3D::new(6.0, 0.0, 0.0),
        rel_ang_vel: zero,
        lever_arm_m: 0.4,
        normal_impulse_ns: 24.0,
        surface: ContactSurfaceProfile::default(),
    };
    let roll_in = ContactManifoldInput {
        pair_key: ContactPairKey::new(20, 30),
        position: SpatialPosition3D::new(5.0, 0.0, 0.0),
        normal: up,
        rel_lin_vel: zero,
        rel_ang_vel: SpatialPosition3D::new(0.0, 0.0, 8.0),
        lever_arm_m: 0.4,
        normal_impulse_ns: 24.0,
        surface: ContactSurfaceProfile::default(),
    };
    let rest_in = ContactManifoldInput {
        rel_lin_vel: zero,
        rel_ang_vel: zero,
        ..scrape_in
    };
    let overflow_in = ContactManifoldInput {
        normal: SpatialPosition3D::new(1.0e20, 1.0e20, 0.0),
        rel_lin_vel: SpatialPosition3D::new(1.0e20, 0.0, 0.0),
        ..scrape_in
    };

    let mut tracker = ContactFoleyTracker::new();
    let rt_guard = RealTimeGuard::new();
    let m_scrape = classify_contact_motion(scrape_in);
    let m_roll = classify_contact_motion(roll_in);
    let m_rest = classify_contact_motion(rest_in);
    let m_overflow = classify_contact_motion(overflow_in);
    tracker.begin_tick();
    let ingested = tracker.ingest(scrape_in);
    // H9: dt == 0.0 must NOT snap attack from 0.0 to target!
    let snap_zero_dt = tracker.advance(0.0);
    let snap_active = tracker.advance(0.05);
    tracker.begin_tick();
    let snap_held = tracker.advance(0.05);
    let mut last_snap = snap_held;
    for _ in 0..30 {
        tracker.begin_tick();
        last_snap = tracker.advance(0.05);
    }
    let is_idle_after = tracker.is_idle();
    drop(rt_guard);

    assert_eq!(ingested.kind, ContactMotionKind::Scraping);
    assert_eq!(m_scrape.kind, ContactMotionKind::Scraping);
    assert_eq!(m_roll.kind, ContactMotionKind::Rolling);
    assert_eq!(m_rest.kind, ContactMotionKind::Silent);
    assert_eq!(
        m_overflow.kind,
        ContactMotionKind::Silent,
        "M8: overflowing norm/vel must return Silent"
    );
    assert_eq!(
        snap_zero_dt.scrape_intensity, 0.0,
        "H9: dt == 0.0 must not snap attack"
    );
    assert_eq!(snap_active.dominant_kind, ContactMotionKind::Scraping);
    assert!(snap_held.scrape_intensity > 0.1);
    assert_eq!(last_snap.active_pair_count, 0);
    assert!(is_idle_after);

    let loop_pcm = synthesize_contact_texture_loop(ContactTextureKind::Scrape, 48_000.0, 4_096);
    assert_eq!(loop_pcm.len(), 4_096 * 2);
    let peak = loop_pcm.iter().fold(0.0_f32, |acc, &v| acc.max(v.abs()));
    assert!(
        (peak - CONTACT_LOOP_TARGET_PEAK).abs() < 1.0e-3,
        "peak={peak}"
    );
}

// ── 7. Multi-Portal UTD Diffraction & Single-Winner Proximity Dominance ─────

#[test]
fn room_acoustics_portal_diffraction_and_proximity_dominance_zero_rt_allocs() {
    let lp_straight = compute_diffraction_lowpass_hz(0.0, 1.0);
    let lp_corner = compute_diffraction_lowpass_hz(core::f32::consts::FRAC_PI_2, 1.3);
    let lp_hairpin = compute_diffraction_lowpass_hz(core::f32::consts::PI, 2.0);
    assert!(lp_straight > lp_corner && lp_corner > lp_hairpin);
    assert!(combine_occlusion_lowpass_hz(-15.0, lp_straight, 0.0) < lp_straight);

    // M1: Asymmetric straight-through wide portal yields exact zero-bend ray intersection & NaN safety.
    let wide_portal = AcousticPortal {
        center: SpatialPosition3D::new(0.0, 1.6, 0.0),
        outward_normal: SpatialPosition3D::new(0.0, 0.0, 1.0),
        clear_width_m: 10.0,
        clear_height_m: 4.0,
    };
    let anchor_asym = clamped_portal_anchor(
        &wide_portal,
        SpatialPosition3D::new(0.0, 1.6, 1.0),
        SpatialPosition3D::new(10.0, 1.6, -9.0),
    );
    assert!(
        (anchor_asym.x - 1.0).abs() < 1.0e-4,
        "M1: exact ray-plane intersection expected x=1.0, got {}",
        anchor_asym.x
    );
    let anchor_nan = clamped_portal_anchor(
        &wide_portal,
        SpatialPosition3D::new(f32::NAN, 0.0, 0.0),
        SpatialPosition3D::new(1.0, 1.0, 1.0),
    );
    assert!(anchor_nan.x.is_finite() && anchor_nan.y.is_finite() && anchor_nan.z.is_finite());

    let listener = SpatialPosition3D::new(0.0, 1.6, 0.0);
    let emitter = SpatialPosition3D::new(10.0, 1.6, -10.0);
    let portals = [
        AcousticPortal {
            center: SpatialPosition3D::new(10.0, 1.6, 0.0),
            outward_normal: SpatialPosition3D::new(0.0, 0.0, 1.0),
            clear_width_m: 2.0,
            clear_height_m: 2.5,
        },
        AcousticPortal {
            center: SpatialPosition3D::new(-12.0, 1.6, 0.0),
            outward_normal: SpatialPosition3D::new(0.0, 0.0, 1.0),
            clear_width_m: 2.0,
            clear_height_m: 2.5,
        },
    ];
    let mut mixer = ProximityDominanceMixer::with_capacity(ProximityMixConfig::default(), 64, 16);
    let mut out: Vec<ProximityMixOutput> = Vec::with_capacity(8);
    let sources = [
        ProximityEmitterInput {
            source_id: 1,
            position: SpatialPosition3D::new(20.0, 0.0, 0.0),
            velocity: SpatialPosition3D::new(-10.0, 0.0, 0.0),
            base_gain: 1.0,
            ref_distance_m: 10.0,
            max_radius_m: 120.0,
            doppler_scale: 1.0,
            is_exterior: false,
        },
        ProximityEmitterInput {
            source_id: 2,
            position: SpatialPosition3D::new(5.0, 0.0, 0.0),
            velocity: SpatialPosition3D::new(0.0, 0.0, 0.0),
            base_gain: 1.0,
            ref_distance_m: 10.0,
            max_radius_m: 120.0,
            doppler_scale: 1.0,
            is_exterior: false,
        },
        ProximityEmitterInput {
            source_id: 3,
            position: SpatialPosition3D::new(40.0, 0.0, 0.0),
            velocity: SpatialPosition3D::new(0.0, 0.0, 0.0),
            base_gain: 1.0,
            ref_distance_m: 10.0,
            max_radius_m: 120.0,
            doppler_scale: 1.0,
            is_exterior: false,
        },
    ];
    // H3: Sparse source_id >= 64 with quiet base_gain converges without RT allocs!
    let sparse_quiet = [ProximityEmitterInput {
        source_id: 128,
        position: SpatialPosition3D::new(5.0, 0.0, 0.0),
        velocity: SpatialPosition3D::new(0.0, 0.0, 0.0),
        base_gain: 0.0005,
        ref_distance_m: 10.0,
        max_radius_m: 120.0,
        doppler_scale: 0.0,
        is_exterior: false,
    }];

    let rt_guard = RealTimeGuard::new();
    let best_portal = evaluate_portal_diffraction(listener, emitter, &portals, |_, _| false);
    let pan_right = compute_warped_stereo_pan(SpatialPosition3D::new(1.0, 0.0, 0.0), 0.0, 5.0);

    // H4: dt_secs == 0.0 must hold smoothed gain at 0.0 without snapping.
    mixer.evaluate_into(
        SpatialPosition3D::new(0.0, 0.0, 0.0),
        SpatialPosition3D::new(0.0, 0.0, 0.0),
        0.0,
        0.0,
        &sources,
        &mut out,
    );
    let gain_at_zero_dt = out[0].smoothed_linear_gain;

    mixer.evaluate_into(
        SpatialPosition3D::new(0.0, 0.0, 0.0),
        SpatialPosition3D::new(0.0, 0.0, 0.0),
        0.0,
        0.016,
        &sources,
        &mut out,
    );
    let winner = mixer.primary_winner_id();
    let rank0_id = out[0].source_id;
    let rank0_muted = out[0].muted;
    let rank1_id = out[1].source_id;
    let rank1_doppler = out[1].doppler_pitch;
    let rank2_muted = out[2].muted;

    // H3: Quiet sparse emitter (id = 128) converges across multiple ticks with 0 RT allocs.
    let mut sparse_gain = 0.0_f32;
    for _ in 0..80 {
        mixer.evaluate_into(
            SpatialPosition3D::new(0.0, 0.0, 0.0),
            SpatialPosition3D::new(0.0, 0.0, 0.0),
            0.0,
            0.016,
            &sparse_quiet,
            &mut out,
        );
        sparse_gain = out[0].smoothed_linear_gain;
    }
    drop(rt_guard);

    let Some(diff) = best_portal else {
        assert!(best_portal.is_some(), "expected winning open portal");
        return;
    };
    assert!(diff.waypoint.x > 0.0 && diff.diffraction_db <= 0.0 && diff.path_delay_secs > 0.0);
    assert!(pan_right > 0.95);
    assert_eq!(gain_at_zero_dt, 0.0, "H4: dt == 0.0 must not snap gain");
    assert_eq!(winner, Some(2));
    assert_eq!(rank0_id, 2);
    assert!(!rank0_muted);
    assert_eq!(rank1_id, 1);
    assert!(
        rank1_doppler > 1.01,
        "approaching source must shift pitch up"
    );
    assert!(
        rank2_muted,
        "rank >= 2 must be muted by Single-Winner Dominance"
    );
    assert!(
        sparse_gain > 0.0004,
        "H3: quiet sparse overflow emitter failed to converge: {sparse_gain}"
    );
}
