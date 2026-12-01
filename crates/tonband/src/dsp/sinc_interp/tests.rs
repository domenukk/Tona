use super::*;

#[test]
fn test_sinc_table_dc_unity_across_all_256_phases() {
    for (phase, row) in SINC_TABLE_256X8.iter().enumerate() {
        let sum: f32 = row.iter().sum();
        assert!(
            (sum - 1.0).abs() < 1e-5,
            "Phase {phase} tap sum must be 1.0, got {sum}"
        );
    }
}

#[test]
fn test_bandlimited_sinc_table_dc_unity_and_exact_half_phase_symmetry() {
    for (tier, tier_table) in SINC_TABLE_BANDLIMITED.iter().enumerate() {
        for (phase, row) in tier_table.iter().enumerate() {
            let sum: f32 = row.iter().sum();
            assert!(
                (sum - 1.0).abs() < 1e-5,
                "Tier {tier} phase {phase} tap sum must be 1.0, got {sum}"
            );
            let (half_row, rev) = resolve_half_bandlimited_row(tier, phase);
            for (t, &expected) in row.iter().enumerate() {
                let got = tap_weight(half_row, t, rev);
                assert!(
                    (got - expected).abs() <= f32::EPSILON,
                    "Tier {tier} phase {phase} tap {t}: half={got} vs full={expected}"
                );
            }
        }
    }
}

#[test]
fn test_stereo_sinc_and_hermite_match_per_channel_strided() {
    let frames = 128usize;
    let mut stereo = Vec::with_capacity(frames * STEREO_CHANNELS);
    for i in 0..frames {
        stereo.push(crate::fast_math::sin_exact_f32((i as f32) * 0.13) * 0.8);
        stereo.push(crate::fast_math::cos_exact_f32((i as f32) * 0.21 + 0.7) * 0.6);
    }

    for idx in [0usize, 1, 2, 15, 42, 110, frames - 2, frames - 1] {
        for frac in [0.0f32, 0.125, 0.37, 0.5, 0.63, 0.89, 0.984_375] {
            for step in [0.85f32, 1.0, 1.25, 1.75, 2.5, 4.2] {
                let (sl, sr) = sinc_interp_bandlimited_stereo(&stereo, idx, frac, step);
                let ref_l =
                    sinc_interp_bandlimited_strided(&stereo, idx, frac, STEREO_CHANNELS, 0, step);
                let ref_r =
                    sinc_interp_bandlimited_strided(&stereo, idx, frac, STEREO_CHANNELS, 1, step);
                assert!(
                    (sl - ref_l).abs() < 1e-5 && (sr - ref_r).abs() < 1e-5,
                    "Stereo sinc mismatch at idx={idx}, frac={frac}, step={step}: ({sl}, {sr}) vs ({ref_l}, {ref_r})"
                );
            }

            let (hl, hr) = hermite_4pt_stereo(&stereo, idx, frac);
            let max_f = (frames - 1) as isize;
            let b = idx as isize;
            let get_ch = |off: isize, ch: usize| {
                stereo[(b + off).clamp(0, max_f) as usize * STEREO_CHANNELS + ch]
            };
            let ref_hl = crate::dsp::hermite_interp(
                get_ch(-1, 0),
                get_ch(0, 0),
                get_ch(1, 0),
                get_ch(2, 0),
                frac,
            );
            let ref_hr = crate::dsp::hermite_interp(
                get_ch(-1, 1),
                get_ch(0, 1),
                get_ch(1, 1),
                get_ch(2, 1),
                frac,
            );
            assert!(
                (hl - ref_hl).abs() < 1e-5 && (hr - ref_hr).abs() < 1e-5,
                "Stereo Hermite mismatch at idx={idx}, frac={frac}: ({hl}, {hr}) vs ({ref_hl}, {ref_hr})"
            );
        }
    }
}

#[test]
fn test_mipmapped_and_direct_sinc_eliminate_alias_at_plus_18_and_plus_24_semitones() {
    let sr = 48_000.0f64;
    let freq_hz = 9_000.0f64;
    let num_frames = 8192usize;
    let mut src = Vec::with_capacity(num_frames);
    let mut src_stereo = Vec::with_capacity(num_frames * STEREO_CHANNELS);
    for n in 0..num_frames {
        let phase = 2.0 * core::f64::consts::PI * freq_hz * (n as f64) / sr;
        let s = libm::sin(phase) as f32;
        src.push(s);
        src_stereo.push(s);
        src_stereo.push(-s);
    }

    let mip = MipMappedSampleBuffer::from_interleaved(&src, 1);
    for semitones in [18.0f64, 24.0f64] {
        let speed = libm::pow(2.0, semitones / 12.0);
        let out_len = 1024usize;
        let mut max_mip = 0.0f32;
        let mut max_direct = 0.0f32;
        for i in 128..(128 + out_len) {
            let pos = (i as f64) * speed;
            let s_mip = mip.sample_at(pos, 0, speed as f32);
            max_mip = max_mip.max(s_mip.abs());

            let idx = pos as usize;
            let frac = (pos - (idx as f64)) as f32;
            let (dl, dr) = sinc_interp_bandlimited_stereo(&src_stereo, idx, frac, speed as f32);
            max_direct = max_direct.max(dl.abs()).max(dr.abs());
        }

        let mip_db = 20.0 * libm::log10f(max_mip.max(1e-12));
        let direct_db = 20.0 * libm::log10f(max_direct.max(1e-12));
        assert!(
            mip_db < -65.0,
            "Expected MIP aliased foldback at +{semitones}st on 9kHz tone to be < -65 dBFS, got {mip_db:.2} dBFS"
        );
        assert!(
            direct_db < -60.0,
            "Expected direct LUT aliased foldback at +{semitones}st on 9kHz tone to be < -60 dBFS, got {direct_db:.2} dBFS"
        );
    }
}

#[test]
fn test_mipmapped_q32_matches_f64_boundary_and_handles_edge_inputs() {
    const FRAMES: usize = 256;
    let mut stereo = Vec::with_capacity(FRAMES * STEREO_CHANNELS);
    for i in 0..FRAMES {
        stereo.push(crate::fast_math::sin_exact_f32((i as f32) * 0.11) * 0.7);
        stereo.push(crate::fast_math::cos_exact_f32((i as f32) * 0.17) * 0.5);
    }
    let mip = MipMappedSampleBuffer::from_interleaved(&stereo, STEREO_CHANNELS);

    for speed in [0.5_f32, 1.5, 3.0, 6.0, 12.0] {
        for pos_f64 in [0.0_f64, 1.25, 37.625, 120.875, 250.125] {
            let pos_q32 = crate::fast_math::f64_to_u64_q32_32_soft_free(pos_f64);
            let (ql, qr) = mip.sample_stereo_at_q32(pos_q32, speed);
            let (fl, fr) = mip.sample_stereo_at(pos_f64, speed);
            assert_eq!(ql.to_bits(), fl.to_bits());
            assert_eq!(qr.to_bits(), fr.to_bits());
            let ml = mip.sample_at_q32(pos_q32, 0, speed);
            assert!((ml - ql).abs() < 1e-5);
        }
    }

    for bad_pos in [-10.0_f64, f64::NAN, f64::INFINITY] {
        let (l, r) = mip.sample_stereo_at(bad_pos, 2.5);
        assert!(l.is_finite() && r.is_finite());
    }
}

#[test]
fn test_extreme_indices_q32_max_and_empty_mip_buffer_never_overflow_or_wrap() {
    const FRAMES: usize = 64;
    const RAMP_MIN: f32 = -0.75;
    const RAMP_SPAN: f32 = 1.5;
    const END_TOL: f32 = 1e-4;
    const SPEEDS: [f32; 5] = [0.5, 1.0, 1.5, 2.5, 10.0];

    let mut mono = Vec::with_capacity(FRAMES);
    let mut stereo = Vec::with_capacity(FRAMES * STEREO_CHANNELS);
    for i in 0..FRAMES {
        let t = (i as f32) / ((FRAMES - 1) as f32);
        let l = RAMP_MIN + t * RAMP_SPAN;
        let r = -l;
        mono.push(l);
        stereo.push(l);
        stereo.push(r);
    }
    let last_l = mono[FRAMES - 1];
    let last_r = -last_l;

    let mip_mono = MipMappedSampleBuffer::from_mono(&mono);
    let mip_stereo = MipMappedSampleBuffer::from_interleaved(&stereo, STEREO_CHANNELS);

    for speed in SPEEDS {
        let level = MipMappedSampleBuffer::select_mip_level(speed.abs());
        let mono_level_frames = mip_mono.levels[level].len();
        let stereo_level_frames = mip_stereo.levels[level].len() / STEREO_CHANNELS;
        let mono_end_q32 =
            ((mono_level_frames - 1) as u64) << (crate::fast_math::Q32_SHIFT + (level as u32));
        let stereo_end_q32 =
            ((stereo_level_frames - 1) as u64) << (crate::fast_math::Q32_SHIFT + (level as u32));

        let m_max = mip_mono.sample_at_q32(u64::MAX, 0, speed);
        let m_end = mip_mono.sample_at_q32(mono_end_q32, 0, speed);
        assert!(
            m_max.is_finite(),
            "sample_at_q32(u64::MAX) non-finite at speed={speed}"
        );
        assert_eq!(
            m_max.to_bits(),
            m_end.to_bits(),
            "sample_at_q32(u64::MAX) must clamp to (level_frames - 1, frac = 0.0) at speed={speed}"
        );

        let (sl_max, sr_max) = mip_stereo.sample_stereo_at_q32(u64::MAX, speed);
        let (sl_end, sr_end) = mip_stereo.sample_stereo_at_q32(stereo_end_q32, speed);
        assert!(
            sl_max.is_finite() && sr_max.is_finite(),
            "sample_stereo_at_q32(u64::MAX) non-finite at speed={speed}"
        );
        assert_eq!(
            (sl_max.to_bits(), sr_max.to_bits()),
            (sl_end.to_bits(), sr_end.to_bits()),
            "sample_stereo_at_q32(u64::MAX) must clamp to (level_frames - 1, frac = 0.0) at speed={speed}"
        );
    }

    let inf_mono = mip_mono.sample_at(f64::INFINITY, 0, 1.0);
    assert!(
        inf_mono.is_finite() && (inf_mono - last_l).abs() < END_TOL,
        "sample_at(+Inf, 0, 1.0) expected {last_l}, got {inf_mono}"
    );

    let sign_flip_idx = (isize::MAX as usize) + 1;
    for bad_idx in [usize::MAX, sign_flip_idx] {
        let s_mono = sinc_interp_strided(&mono, bad_idx, 0.5, MONO_CHANNELS, 0);
        assert!(
            s_mono.is_finite() && (s_mono - last_l).abs() < END_TOL,
            "sinc_interp_strided(idx={bad_idx}) expected {last_l}, got {s_mono}"
        );
        let (ss_l, ss_r) = sinc_interp_strided_stereo(&stereo, bad_idx, 0.5);
        assert!(
            ss_l.is_finite()
                && ss_r.is_finite()
                && (ss_l - last_l).abs() < END_TOL
                && (ss_r - last_r).abs() < END_TOL,
            "sinc_interp_strided_stereo(idx={bad_idx}) expected ({last_l}, {last_r}), got ({ss_l}, {ss_r})"
        );
        let bm = sinc_interp_bandlimited_mono_with_tier(&mono, bad_idx, 0.5, 2);
        assert!(
            bm.is_finite() && (bm - last_l).abs() < END_TOL,
            "sinc_interp_bandlimited_mono_with_tier(idx={bad_idx}) expected {last_l}, got {bm}"
        );
        let (bs_l, bs_r) = sinc_interp_bandlimited_stereo(&stereo, bad_idx, 0.5, 1.5);
        assert!(
            bs_l.is_finite()
                && bs_r.is_finite()
                && (bs_l - last_l).abs() < END_TOL
                && (bs_r - last_r).abs() < END_TOL,
            "sinc_interp_bandlimited_stereo(idx={bad_idx}) expected ({last_l}, {last_r}), got ({bs_l}, {bs_r})"
        );
        let bstr = sinc_interp_bandlimited_strided(&stereo, bad_idx, 0.5, STEREO_CHANNELS, 0, 1.5);
        assert!(
            bstr.is_finite() && (bstr - last_l).abs() < END_TOL,
            "sinc_interp_bandlimited_strided(idx={bad_idx}) expected {last_l}, got {bstr}"
        );
        let (hl, hr) = hermite_4pt_stereo(&stereo, bad_idx, 0.5);
        assert!(
            hl.is_finite()
                && hr.is_finite()
                && (hl - last_l).abs() < END_TOL
                && (hr - last_r).abs() < END_TOL,
            "hermite_4pt_stereo(idx={bad_idx}) expected ({last_l}, {last_r}), got ({hl}, {hr})"
        );
    }

    let empty_buffers = [
        MipMappedSampleBuffer::from_mono(&[]),
        MipMappedSampleBuffer::from_interleaved(&[], STEREO_CHANNELS),
        MipMappedSampleBuffer::from_interleaved(&[0.5], STEREO_CHANNELS),
        MipMappedSampleBuffer {
            levels: [Vec::new(), Vec::new(), Vec::new(), Vec::new()],
            channels: 0,
        },
    ];
    for empty in &empty_buffers {
        assert_eq!(empty.sample_at_q32(0, 0, 1.0), 0.0);
        assert_eq!(empty.sample_at_q32(u64::MAX, 0, 2.5), 0.0);
        assert_eq!(empty.sample_stereo_at_q32(u64::MAX, 1.5), (0.0, 0.0));
        assert_eq!(empty.sample_at(f64::INFINITY, 0, 1.0), 0.0);
    }
}

#[test]
fn half_symmetric_sinc_tables_match_full_tables_bit_for_bit() {
    use crate::resample::{SINC_TABLE, streaming_resampler::SINC_TABLE_HALF};

    for (p, full_row) in SINC_TABLE.iter().enumerate() {
        for (t, &expected) in full_row.iter().enumerate() {
            let folded = if p <= 64 {
                SINC_TABLE_HALF[p][t]
            } else {
                SINC_TABLE_HALF[128 - p][63 - t]
            };
            if expected == 0.0 {
                assert_eq!(
                    folded, 0.0,
                    "SINC_TABLE_HALF zero tap at phase={p}, tap={t}"
                );
            } else {
                assert_eq!(
                    folded.to_bits(),
                    expected.to_bits(),
                    "SINC_TABLE_HALF mismatch at phase={p}, tap={t}"
                );
            }
        }
    }
    for (tier, tier_rows) in SINC_TABLE_BANDLIMITED.iter().enumerate() {
        for (p, full_row) in tier_rows.iter().enumerate() {
            let (row, rev) = resolve_half_bandlimited_row(tier, p);
            for (t, &expected) in full_row.iter().enumerate() {
                let folded = tap_weight(row, t, rev);
                if expected == 0.0 {
                    assert_eq!(
                        folded, 0.0,
                        "SINC_TABLE_BANDLIMITED_HALF zero tap at tier={tier}, phase={p}, tap={t}"
                    );
                } else {
                    assert_eq!(
                        folded.to_bits(),
                        expected.to_bits(),
                        "SINC_TABLE_BANDLIMITED_HALF mismatch at tier={tier}, phase={p}, tap={t}"
                    );
                }
            }
        }
    }
}
