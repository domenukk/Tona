use alloc::{vec, vec::Vec};

use super::*;

struct Lcg(u64);

impl Lcg {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_f32(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        let unit = (z >> 40) as f32 / (1u32 << 24) as f32;
        unit * 2.0 - 1.0
    }
}

fn random_vec(len: usize, seed: u64) -> Vec<f32> {
    let mut rng = Lcg::new(seed);
    (0..len).map(|_| rng.next_f32()).collect()
}

const LENGTHS: [usize; 7] = [1, 7, 8, 15, 19, 64, 1000];
const TOL: f32 = 1e-5;

#[test]
fn mix_accumulate_dispatcher_matches_scalar() {
    for &len in &LENGTHS {
        let src = random_vec(len, 0x1234 + len as u64);
        let base = random_vec(len, 0xABCD + len as u64);
        let gain = 0.75;

        let mut got = base.clone();
        mix_accumulate(&mut got, &src, gain);

        let mut expected = base;
        mix_accumulate_scalar(&mut expected, &src, gain);

        for (g, e) in got.iter().zip(&expected) {
            assert!(
                (g - e).abs() < TOL,
                "mix_accumulate mismatch at len {len}: {g} vs {e}"
            );
        }
    }
}

#[test]
fn scale_dispatcher_matches_scalar() {
    for &len in &LENGTHS {
        let base = random_vec(len, 0x5555 + len as u64);
        let gain = -1.3;

        let mut got = base.clone();
        scale(&mut got, gain);

        let mut expected = base;
        scale_scalar(&mut expected, gain);

        for (g, e) in got.iter().zip(&expected) {
            assert!(
                (g - e).abs() < TOL,
                "scale mismatch at len {len}: {g} vs {e}"
            );
        }
    }
}

#[test]
fn peak_abs_dispatcher_matches_scalar() {
    for &len in &LENGTHS {
        let buf = random_vec(len, 0x9999 + len as u64);
        let got = peak_abs(&buf);
        let expected = peak_abs_scalar(&buf);
        assert!(
            (got - expected).abs() < TOL,
            "peak_abs mismatch at len {len}: {got} vs {expected}"
        );
    }
}

#[test]
fn mix_accumulate_stereo_dispatcher_matches_scalar() {
    for &len in &LENGTHS {
        let src = random_vec(len * 2, 0x1111 + len as u64);
        let base = random_vec(len * 2, 0x2222 + len as u64);
        let gain_l = 0.6;
        let gain_r = -0.8;

        let mut got = base.clone();
        mix_accumulate_stereo(&mut got, &src, gain_l, gain_r);

        let mut expected = base;
        mix_accumulate_stereo_scalar(&mut expected, &src, gain_l, gain_r);

        for (g, e) in got.iter().zip(&expected) {
            assert!(
                (g - e).abs() < TOL,
                "mix_accumulate_stereo mismatch at len {len}: {g} vs {e}"
            );
        }
    }
}

#[test]
fn scale_stereo_dispatcher_matches_scalar() {
    for &len in &LENGTHS {
        let base = random_vec(len * 2, 0x3333 + len as u64);
        let gain_l = 1.25;
        let gain_r = 0.35;

        let mut got = base.clone();
        scale_stereo(&mut got, gain_l, gain_r);

        let mut expected = base;
        scale_stereo_scalar(&mut expected, gain_l, gain_r);

        for (g, e) in got.iter().zip(&expected) {
            assert!(
                (g - e).abs() < TOL,
                "scale_stereo mismatch at len {len}: {g} vs {e}"
            );
        }
    }
}

#[test]
fn mix_accumulate_mono_to_stereo_dispatcher_matches_scalar() {
    for &len in &LENGTHS {
        let src_mono = random_vec(len, 0x4444 + len as u64);
        let base = random_vec(len * 2, 0x5555 + len as u64);
        let gain_l = 0.7;
        let gain_r = 0.9;

        let mut got = base.clone();
        mix_accumulate_mono_to_stereo(&mut got, &src_mono, gain_l, gain_r);

        let mut expected = base;
        mix_accumulate_mono_to_stereo_scalar(&mut expected, &src_mono, gain_l, gain_r);

        for (g, e) in got.iter().zip(&expected) {
            assert!(
                (g - e).abs() < TOL,
                "mix_accumulate_mono_to_stereo mismatch at len {len}: {g} vs {e}"
            );
        }
    }
}

#[test]
fn mix_accumulate_envelope_dispatcher_matches_scalar() {
    for &len in &LENGTHS {
        let src = random_vec(len, 0x5678 + len as u64);
        let env = random_vec(len, 0x9ABC + len as u64);
        let base = random_vec(len, 0xDEF0 + len as u64);
        let gain = 0.85;

        let mut got = base.clone();
        mix_accumulate_envelope(&mut got, &src, gain, &env);

        let mut expected = base;
        mix_accumulate_envelope_scalar(&mut expected, &src, gain, &env);

        for (g, e) in got.iter().zip(&expected) {
            assert!(
                (g - e).abs() < TOL,
                "mix_accumulate_envelope mismatch at len {len}: {g} vs {e}"
            );
        }
    }
}

#[test]
fn mix_accumulate_stereo_envelope_dispatcher_matches_scalar() {
    for &len in &LENGTHS {
        let src = random_vec(len * 2, 0x3333 + len as u64);
        let env = random_vec(len, 0x4444 + len as u64);
        let base = random_vec(len * 2, 0x5555 + len as u64);
        let gain_l = 0.7;
        let gain_r = -0.6;

        let mut got = base.clone();
        mix_accumulate_stereo_envelope(&mut got, &src, gain_l, gain_r, &env);

        let mut expected = base;
        mix_accumulate_stereo_envelope_scalar(&mut expected, &src, gain_l, gain_r, &env);

        for (g, e) in got.iter().zip(&expected) {
            assert!(
                (g - e).abs() < TOL,
                "mix_accumulate_stereo_envelope mismatch at len {len}: {g} vs {e}"
            );
        }
    }
}

#[test]
fn mix_accumulate_mono_to_stereo_envelope_dispatcher_matches_scalar() {
    for &len in &LENGTHS {
        let src_mono = random_vec(len, 0x6666 + len as u64);
        let env = random_vec(len, 0x7777 + len as u64);
        let base = random_vec(len * 2, 0x8888 + len as u64);
        let gain_l = 0.45;
        let gain_r = 0.95;

        let mut got = base.clone();
        mix_accumulate_mono_to_stereo_envelope(&mut got, &src_mono, gain_l, gain_r, &env);

        let mut expected = base;
        mix_accumulate_mono_to_stereo_envelope_scalar(
            &mut expected,
            &src_mono,
            gain_l,
            gain_r,
            &env,
        );

        for (g, e) in got.iter().zip(&expected) {
            assert!(
                (g - e).abs() < TOL,
                "mix_accumulate_mono_to_stereo_envelope mismatch at len {len}: {g} vs {e}"
            );
        }
    }
}

#[test]
fn peak_abs_empty_is_zero() {
    assert_eq!(peak_abs(&[]), 0.0);
    assert_eq!(peak_abs_scalar(&[]), 0.0);
}

#[test]
fn scale_empty_does_not_panic() {
    let mut empty: Vec<f32> = Vec::new();
    scale(&mut empty, 2.0);
    assert_eq!(empty.len(), 0);
}

#[test]
fn mix_accumulate_empty_and_mismatched_lengths() {
    let mut empty: Vec<f32> = Vec::new();
    mix_accumulate(&mut empty, &[1.0, 2.0], 1.0);
    assert_eq!(empty.len(), 0);

    let mut dest = vec![1.0, 2.0, 3.0, 4.0, 5.0];
    let src = vec![1.0, 1.0];
    mix_accumulate(&mut dest, &src, 2.0);
    assert!((dest[0] - 3.0).abs() < TOL);
    assert!((dest[1] - 4.0).abs() < TOL);
    assert!((dest[2] - 3.0).abs() < TOL);
    assert!((dest[3] - 4.0).abs() < TOL);
    assert!((dest[4] - 5.0).abs() < TOL);

    let mut short_dest = vec![10.0, 20.0];
    let long_src = vec![1.0, 1.0, 1.0, 1.0, 1.0];
    mix_accumulate(&mut short_dest, &long_src, 1.0);
    assert_eq!(short_dest.len(), 2);
    assert!((short_dest[0] - 11.0).abs() < TOL);
    assert!((short_dest[1] - 21.0).abs() < TOL);
}

#[test]
fn peak_abs_finds_max_magnitude_including_remainder() {
    let mut buf = random_vec(19, 0x2020)
        .iter()
        .map(|v| v * 0.1)
        .collect::<Vec<_>>();
    buf[17] = -0.95;
    let got = peak_abs(&buf);
    assert!((got - 0.95).abs() < TOL, "expected 0.95, got {got}");
}

#[test]
fn scale_by_zero_zeroes_buffer() {
    let mut buf = random_vec(37, 0x3131);
    scale(&mut buf, 0.0);
    assert!(buf.iter().all(|&x| x == 0.0));
}

#[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
#[test]
fn avx2_kernels_match_scalar_when_available() {
    if !std::is_x86_feature_detected!("avx2") {
        return;
    }
    for &len in &LENGTHS {
        let src = random_vec(len * 2, 0x7777 + len as u64);
        let base = random_vec(len * 2, 0x8888 + len as u64);
        let gain = 0.5;

        // mix_accumulate
        let mut got = base.clone();
        let mut expected = base.clone();
        // SAFETY: Target feature AVX2 is verified at the top of the test via `is_x86_feature_detected!("avx2")`.
        // Buffers `got` and `src` are freshly allocated `Vec<f32>` instances of identical length `len * 2` with disjoint memory.
        unsafe { mix_accumulate_avx2(&mut got, &src, gain) };
        mix_accumulate_scalar(&mut expected, &src, gain);
        for (g, e) in got.iter().zip(&expected) {
            assert!((g - e).abs() < TOL, "avx2 mix mismatch at len {len}");
        }

        // scale
        let mut got = base.clone();
        let mut expected = base.clone();
        // SAFETY: Target feature AVX2 is verified at the top of the test via `is_x86_feature_detected!("avx2")`.
        // Buffer `got` is a freshly allocated `Vec<f32>` with valid memory.
        unsafe { scale_avx2(&mut got, gain) };
        scale_scalar(&mut expected, gain);
        for (g, e) in got.iter().zip(&expected) {
            assert!((g - e).abs() < TOL, "avx2 scale mismatch at len {len}");
        }

        // peak_abs
        // SAFETY: Target feature AVX2 is verified at the top of the test via `is_x86_feature_detected!("avx2")`.
        // Buffer `base` is a valid `Vec<f32>` slice.
        let got = unsafe { peak_abs_avx2(&base) };
        let expected = peak_abs_scalar(&base);
        assert!(
            (got - expected).abs() < TOL,
            "avx2 peak mismatch at len {len}"
        );

        // mix_accumulate_stereo
        let mut got = base.clone();
        let mut expected = base.clone();
        // SAFETY: Target feature AVX2 is verified at the top of the test via `is_x86_feature_detected!("avx2")`.
        // Buffers `got` and `src` are freshly allocated stereo `Vec<f32>` instances with disjoint memory.
        unsafe { mix_accumulate_stereo_avx2(&mut got, &src, 0.4, -0.6) };
        mix_accumulate_stereo_scalar(&mut expected, &src, 0.4, -0.6);
        for (g, e) in got.iter().zip(&expected) {
            assert!((g - e).abs() < TOL, "avx2 stereo mix mismatch at len {len}");
        }

        // scale_stereo
        let mut got = base.clone();
        let mut expected = base.clone();
        // SAFETY: Target feature AVX2 is verified at the top of the test via `is_x86_feature_detected!("avx2")`.
        // Buffer `got` is a freshly allocated stereo `Vec<f32>`.
        unsafe { scale_stereo_avx2(&mut got, 0.4, 1.6) };
        scale_stereo_scalar(&mut expected, 0.4, 1.6);
        for (g, e) in got.iter().zip(&expected) {
            assert!(
                (g - e).abs() < TOL,
                "avx2 stereo scale mismatch at len {len}"
            );
        }

        // mix_accumulate_mono_to_stereo
        let src_mono = random_vec(len, 0x9999 + len as u64);
        let mut got = base.clone();
        let mut expected = base.clone();
        // SAFETY: Target feature AVX2 is verified at the top of the test via `is_x86_feature_detected!("avx2")`.
        // `got` has length `len * 2` and `src_mono` has length `len` with disjoint memory.
        unsafe { mix_accumulate_mono_to_stereo_avx2(&mut got, &src_mono, 0.5, 0.8) };
        mix_accumulate_mono_to_stereo_scalar(&mut expected, &src_mono, 0.5, 0.8);
        for (g, e) in got.iter().zip(&expected) {
            assert!(
                (g - e).abs() < TOL,
                "avx2 mono-to-stereo mismatch at len {len}"
            );
        }

        // mix_accumulate_envelope
        let env = random_vec(len * 2, 0xAAAA + len as u64);
        let mut got = base.clone();
        let mut expected = base.clone();
        // SAFETY: In-bounds test slices with valid AVX2 feature target.
        unsafe { mix_accumulate_envelope_avx2(&mut got, &src, gain, &env) };
        mix_accumulate_envelope_scalar(&mut expected, &src, gain, &env);
        for (g, e) in got.iter().zip(&expected) {
            assert!(
                (g - e).abs() < TOL,
                "avx2 envelope mix mismatch at len {len}"
            );
        }

        // mix_accumulate_stereo_envelope
        let env_stereo = random_vec(len, 0xBBBB + len as u64);
        let mut got = base.clone();
        let mut expected = base.clone();
        // SAFETY: In-bounds test slices with valid AVX2 feature target.
        unsafe { mix_accumulate_stereo_envelope_avx2(&mut got, &src, 0.4, -0.6, &env_stereo) };
        mix_accumulate_stereo_envelope_scalar(&mut expected, &src, 0.4, -0.6, &env_stereo);
        for (g, e) in got.iter().zip(&expected) {
            assert!(
                (g - e).abs() < TOL,
                "avx2 stereo envelope mix mismatch at len {len}"
            );
        }

        // mix_accumulate_mono_to_stereo_envelope
        let mut got = base.clone();
        let mut expected = base;
        // SAFETY: In-bounds test slices with valid AVX2 feature target.
        unsafe {
            mix_accumulate_mono_to_stereo_envelope_avx2(&mut got, &src_mono, 0.5, 0.8, &env_stereo);
        };
        mix_accumulate_mono_to_stereo_envelope_scalar(
            &mut expected,
            &src_mono,
            0.5,
            0.8,
            &env_stereo,
        );
        for (g, e) in got.iter().zip(&expected) {
            assert!(
                (g - e).abs() < TOL,
                "avx2 mono-to-stereo envelope mismatch at len {len}"
            );
        }
    }
}

const FUZZ_LENGTHS: [usize; 17] = [
    0, 1, 2, 3, 7, 8, 9, 15, 16, 17, 31, 63, 64, 65, 100, 1000, 4096,
];

fn close(a: f32, b: f32) -> bool {
    if a == b {
        return true;
    }
    if a.is_nan() || b.is_nan() {
        return a.is_nan() && b.is_nan();
    }
    let diff = (a - b).abs();
    diff <= TOL || diff <= TOL * a.abs().max(b.abs())
}

fn wide_vec(len: usize, seed: u64) -> Vec<f32> {
    random_vec(len, seed).iter().map(|v| v * 1.0e6).collect()
}

#[test]
fn peak_abs_ignores_nan_like_scalar() {
    let mut buf = vec![0.01f32; 16];
    buf[0] = 5.0;
    buf[8] = f32::NAN;
    assert!(
        close(peak_abs(&buf), peak_abs_scalar(&buf)),
        "peak_abs diverges from scalar for NaN: {} vs {}",
        peak_abs(&buf),
        peak_abs_scalar(&buf)
    );
    assert!((peak_abs(&buf) - 5.0).abs() < TOL);
}

#[test]
fn peak_abs_nan_position_sweep_matches_scalar() {
    for &len in &[16usize, 17, 24, 32, 64, 100] {
        for pos in 0..len {
            let mut buf = vec![0.01f32; len];
            buf[0] = 5.0;
            buf[pos] = f32::NAN;
            assert!(
                close(peak_abs(&buf), peak_abs_scalar(&buf)),
                "nan sweep len={len} pos={pos}: {} vs {}",
                peak_abs(&buf),
                peak_abs_scalar(&buf)
            );
        }
    }
}

#[test]
fn peak_abs_inf_matches_scalar() {
    for &len in &[8usize, 9, 16, 17, 100] {
        let mut buf = random_vec(len, 0x5000 + len as u64);
        buf[len / 2] = f32::INFINITY;
        assert!(
            close(peak_abs(&buf), peak_abs_scalar(&buf)),
            "inf len={len}"
        );
        assert!(peak_abs(&buf).is_infinite());

        let mut nbuf = random_vec(len, 0x5500 + len as u64);
        nbuf[len / 2] = f32::NEG_INFINITY;
        assert!(
            close(peak_abs(&nbuf), peak_abs_scalar(&nbuf)),
            "neg inf len={len}"
        );
        assert!(peak_abs(&nbuf).is_infinite());
    }
}

#[test]
fn peak_abs_signed_zero_matches_scalar() {
    let buf = vec![-0.0f32, 0.0, -0.0, 0.0, -0.0, 0.0, -0.0, 0.0, -0.0];
    assert_eq!(peak_abs(&buf), 0.0);
    assert!(close(peak_abs(&buf), peak_abs_scalar(&buf)));
}

#[test]
fn fuzz_dispatchers_match_scalar_reference() {
    let gains = [0.0f32, 1.0, -1.0, 0.5, -1.3, 0.75, 12_345.678, -0.000_123];
    for &len in &FUZZ_LENGTHS {
        for (gi, &gain) in gains.iter().enumerate() {
            for wide in [false, true] {
                let seed = len as u64 * 131 + gi as u64;
                let src = if wide {
                    wide_vec(len, 0x1000 + seed)
                } else {
                    random_vec(len, 0x1000 + seed)
                };
                let base = if wide {
                    wide_vec(len, 0x2000 + seed)
                } else {
                    random_vec(len, 0x2000 + seed)
                };

                // mix_accumulate
                let mut got = base.clone();
                mix_accumulate(&mut got, &src, gain);
                let mut exp = base.clone();
                mix_accumulate_scalar(&mut exp, &src, gain);
                for (g, e) in got.iter().zip(&exp) {
                    assert!(close(*g, *e), "mix len={len} gain={gain}: {g} vs {e}");
                }

                // scale
                let mut got = base.clone();
                scale(&mut got, gain);
                let mut exp = base.clone();
                scale_scalar(&mut exp, gain);
                for (g, e) in got.iter().zip(&exp) {
                    assert!(close(*g, *e), "scale len={len} gain={gain}: {g} vs {e}");
                }

                // peak_abs
                let got = peak_abs(&base);
                let exp = peak_abs_scalar(&base);
                assert!(close(got, exp), "peak len={len}: {got} vs {exp}");

                // mix_accumulate_envelope
                let env = if wide {
                    wide_vec(len, 0x3000 + seed)
                } else {
                    random_vec(len, 0x3000 + seed)
                };
                let mut got = base.clone();
                mix_accumulate_envelope(&mut got, &src, gain, &env);
                let mut exp = base.clone();
                mix_accumulate_envelope_scalar(&mut exp, &src, gain, &env);
                for (g, e) in got.iter().zip(&exp) {
                    assert!(close(*g, *e), "mix_env len={len} gain={gain}: {g} vs {e}");
                }

                // mix_accumulate_stereo_envelope
                let env_stereo = if wide {
                    wide_vec(len / 2, 0x4000 + seed)
                } else {
                    random_vec(len / 2, 0x4000 + seed)
                };
                let mut got = base.clone();
                mix_accumulate_stereo_envelope(&mut got, &src, gain, -gain, &env_stereo);
                let mut exp = base.clone();
                mix_accumulate_stereo_envelope_scalar(&mut exp, &src, gain, -gain, &env_stereo);
                for (g, e) in got.iter().zip(&exp) {
                    assert!(
                        close(*g, *e),
                        "mix_stereo_env len={len} gain={gain}: {g} vs {e}"
                    );
                }

                // mix_accumulate_mono_to_stereo_envelope
                let src_mono = if wide {
                    wide_vec(len / 2, 0x5000 + seed)
                } else {
                    random_vec(len / 2, 0x5000 + seed)
                };
                let mut got = base.clone();
                mix_accumulate_mono_to_stereo_envelope(
                    &mut got,
                    &src_mono,
                    gain,
                    -gain,
                    &env_stereo,
                );
                let mut exp = base;
                mix_accumulate_mono_to_stereo_envelope_scalar(
                    &mut exp,
                    &src_mono,
                    gain,
                    -gain,
                    &env_stereo,
                );
                for (g, e) in got.iter().zip(&exp) {
                    assert!(
                        close(*g, *e),
                        "mix_mono_to_stereo_env len={len} gain={gain}: {g} vs {e}"
                    );
                }
            }
        }
    }
}

#[test]
fn fuzz_special_values_match_scalar_reference() {
    let specials = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.0f32, 0.0];
    for &len in &FUZZ_LENGTHS {
        if len == 0 {
            continue;
        }
        for (si, &sv) in specials.iter().enumerate() {
            for pos in [0usize, len / 2, len - 1] {
                let seed = len as u64 + si as u64 + pos as u64;

                let mut buf = random_vec(len, 0x4000 + seed);
                buf[pos] = sv;
                assert!(
                    close(peak_abs(&buf), peak_abs_scalar(&buf)),
                    "peak special len={len} sv={sv} pos={pos}"
                );

                let mut got = buf.clone();
                scale(&mut got, 2.0);
                let mut exp = buf.clone();
                scale_scalar(&mut exp, 2.0);
                for (g, e) in got.iter().zip(&exp) {
                    assert!(close(*g, *e), "scale special len={len} sv={sv} pos={pos}");
                }

                let mut got = random_vec(len, 0x7000 + seed);
                let mut exp = got.clone();
                let mut src = random_vec(len, 0x8000 + seed);
                src[pos] = sv;
                mix_accumulate(&mut got, &src, 0.5);
                mix_accumulate_scalar(&mut exp, &src, 0.5);
                for (g, e) in got.iter().zip(&exp) {
                    assert!(close(*g, *e), "mix special len={len} sv={sv} pos={pos}");
                }
            }
        }
    }
}
