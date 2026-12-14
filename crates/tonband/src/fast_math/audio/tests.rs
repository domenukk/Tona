use super::*;

// ── MIDI note to frequency ───────────────────────────────────────────

#[test]
fn test_midi_note_a4_is_440hz() {
    let freq = midi_note_to_freq(69);
    assert!(
        (freq - 440.0).abs() < 0.01,
        "A4 (MIDI 69) should be 440 Hz, got {freq}"
    );
}

#[test]
fn test_midi_note_middle_c() {
    let freq = midi_note_to_freq(60);
    assert!(
        (freq - 261.626).abs() < 0.1,
        "Middle C (MIDI 60) should be ~261.63 Hz, got {freq}"
    );
}

#[test]
fn test_midi_note_boundary_values() {
    // MIDI 0 → lowest note
    let low = midi_note_to_freq(0);
    assert!(
        low > 8.0 && low < 9.0,
        "MIDI 0 should be ~8.18 Hz, got {low}"
    );
    // MIDI 127 → highest note
    let high = midi_note_to_freq(127);
    assert!(
        high > 12000.0 && high < 13000.0,
        "MIDI 127 should be ~12544 Hz, got {high}"
    );
}

// ── Fractional MIDI interpolation ────────────────────────────────────

#[test]
fn test_midi_note_f32_integer_matches_table() {
    let table_val = midi_note_to_freq(69);
    let interp_val = midi_note_to_freq_f32(69.0);
    assert!(
        (table_val - interp_val).abs() < 0.001,
        "Integer note should match table: table={table_val}, interp={interp_val}"
    );
}

#[test]
fn test_midi_note_f32_clamping() {
    // Values out of range should be clamped, not panic
    let below = midi_note_to_freq_f32(-10.0);
    let above = midi_note_to_freq_f32(200.0);
    assert!(below > 0.0, "Clamped below should be positive: {below}");
    assert!(above > 0.0, "Clamped above should be positive: {above}");
    // Clamped to note 127
    let at_127 = midi_note_to_freq_f32(127.0);
    assert!((above - at_127).abs() < 0.01);
}

// ── Semitone ratio ───────────────────────────────────────────────────

#[test]
fn test_semitone_ratio_octave() {
    // 12 semitones = 1 octave = frequency ratio of 2.0
    let ratio = semitone_ratio(12.0);
    assert!(
        (ratio - 2.0).abs() < 0.01,
        "12 semitones should give ratio ~2.0, got {ratio}"
    );
}

#[test]
fn test_semitone_ratio_zero_is_unity() {
    let ratio = semitone_ratio(0.0);
    assert!(
        (ratio - 1.0).abs() < 0.001,
        "0 semitones should give ratio ~1.0, got {ratio}"
    );
}

// ── dB conversion ────────────────────────────────────────────────────

#[test]
fn test_db_to_linear_zero_db_is_unity() {
    let gain = db_to_linear(0.0);
    assert!(
        (gain - 1.0).abs() < 0.01,
        "0 dB should be unity gain, got {gain}"
    );
}

#[test]
fn test_db_to_linear_plus_6db() {
    // +6 dB ≈ 2× gain
    let gain = db_to_linear(6.0);
    assert!((gain - 2.0).abs() < 0.1, "+6 dB should be ~2.0, got {gain}");
}

#[test]
fn test_linear_to_db_round_trip() {
    let db_in = -12.0_f32;
    let linear = db_to_linear(db_in);
    let db_out = fast_linear_to_db(linear);
    assert!(
        (db_in - db_out).abs() < 0.5,
        "round-trip -12 dB: got {db_out}"
    );
}

#[test]
fn test_linear_to_db_zero_is_neg_infinity() {
    let db = fast_linear_to_db(0.0);
    assert!(
        db.is_infinite() && db < 0.0,
        "log(0) should be -inf, got {db}"
    );
}

#[test]
fn test_phase_u64_to_unit_f32_monotonicity_and_strict_unit_bounds() {
    assert_eq!(phase_u64_to_unit_f32(0), 0.0);
    assert_eq!(phase_u64_to_unit_f32(1_u64 << 63), 0.5);
    assert_eq!(phase_u64_to_unit_f32(1_u64 << 62), 0.25);
    let max_val = phase_u64_to_unit_f32(u64::MAX);
    assert!(
        max_val < 1.0 && max_val > 0.999_999_8,
        "phase_u64_to_unit_f32(u64::MAX) must stay strictly < 1.0, got {max_val:.9}"
    );

    let mut prev = 0.0_f32;
    let step = u64::MAX / 4096;
    let mut acc = 0_u64;
    for _ in 0..4096 {
        let cur = phase_u64_to_unit_f32(acc);
        assert!(
            cur >= prev && cur < 1.0,
            "phase_u64_to_unit_f32 must be monotonic in [0, 1): prev={prev}, cur={cur}"
        );
        prev = cur;
        acc = acc.wrapping_add(step);
    }

    let sr = 48_000.0_f32;
    let inc = hz_to_phase_inc_u64(480.0, 1.0 / sr);
    let approx_cycles = (inc as f64) / 18_446_744_073_709_551_616.0;
    assert!(
        (approx_cycles - 0.01).abs() < 1e-7,
        "480 Hz @ 48 kHz should give ~0.01 cycle inc, got {approx_cycles}"
    );
    assert_eq!(hz_to_phase_inc_u64(-10.0, 1.0 / sr), 0);
    assert_eq!(hz_to_phase_inc_u64(f32::NAN, 1.0 / sr), 0);

    let scale = SampleRatePhaseScale::from_sample_rate(sr);
    let exact_inc = scale.hz_to_inc_u64(440.73);
    let horizon = 14_400_000_u64;
    let wrapped_u64 = exact_inc.wrapping_mul(horizon);
    let got_unit = (wrapped_u64 as f64) / 18_446_744_073_709_551_616.0;
    let ref_unit = ((horizon as f64) * f64::from(440.73_f32) / f64::from(sr)).fract();
    let diff = (got_unit - ref_unit).abs();
    let circ_deg = diff.min(1.0 - diff) * 360.0;
    assert!(
        circ_deg < 0.001,
        "SampleRatePhaseScale 300s drift must be < 0.001 deg, got {circ_deg:.6} deg"
    );
    assert_eq!(positive_f64_to_f32(48_000.0), 48_000.0_f32);
    assert_eq!(positive_f64_to_f32(44_100.0), 44_100.0_f32);
    assert_eq!(positive_f64_to_f32(-5.0), 0.0_f32);
}

#[test]
fn test_f64_to_f32_soft_free_bit_exact_and_sample_rate_helpers() {
    let cases: [f64; 34] = [
        0.0,
        -0.0,
        1.0,
        -1.0,
        44_100.0,
        48_000.0,
        96_000.0,
        192_000.0,
        -48_000.0,
        core::f64::consts::PI,
        -core::f64::consts::E,
        1.0 / 3.0,
        // Tie-to-even rounding (even LSB stays, odd LSB rounds up)
        f64::from_bits(0x3FF0_0000_1000_0000),
        f64::from_bits(0x3FF0_0000_3000_0000),
        f64::from_bits(0x3FF0_0000_1000_0001),
        f64::from_bits(0xBFF0_0000_1000_0000),
        f64::from_bits(0xBFF0_0000_3000_0000),
        // Mantissa carry into exponent and max-normal overflow to ±inf
        f64::from(f32::MAX),
        f64::from(f32::MAX) + f64::from_bits((1023 + 127 - 24) << 52),
        f64::from(f32::MAX) * 2.0,
        -f64::from(f32::MAX) * 2.0,
        1.0e300,
        -1.0e300,
        // Subnormals, boundary to MIN_POSITIVE, and tie-to-even at 2^-150
        f64::from(f32::MIN_POSITIVE),
        f64::from(f32::MIN_POSITIVE) * 0.5,
        f64::from(f32::MIN_POSITIVE) - f64::from_bits((1023 - 150) << 52),
        f64::from(f32::from_bits(1)),
        f64::from_bits((1023 - 150) << 52), // exact 2^-150 -> ties to even 0.0
        f64::from_bits(((1023 - 150) << 52) | 1), // > 2^-150 -> rounds up to min subnormal
        f64::from_bits(((1023 - 149) << 52) | (1_u64 << 51)), // 1.5 * 2^-149 -> ties to even 2
        -f64::from(f32::from_bits(1)),
        1.0e-300,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ];
    for x in cases {
        let got = f64_to_f32_soft_free(x);
        let expected = x as f32;
        assert_eq!(
            got.to_bits(),
            expected.to_bits(),
            "f64_to_f32_soft_free mismatch for {x:e} (0x{:016x}): got 0x{:08x}, expected 0x{:08x}",
            x.to_bits(),
            got.to_bits(),
            expected.to_bits()
        );
    }

    // NaN preservation (quiet bit set, sign preserved)
    let qnan = f64_to_f32_soft_free(f64::NAN);
    assert!(qnan.is_nan());
    assert_eq!(qnan.to_bits(), (f64::NAN as f32).to_bits());
    let neg_nan = f64_to_f32_soft_free(-f64::NAN);
    assert!(neg_nan.is_nan());
    assert_eq!(neg_nan.to_bits(), ((-f64::NAN) as f32).to_bits());
    let snan = f64_to_f32_soft_free(f64::from_bits(0x7FF0_0000_0000_0001));
    assert!(snan.is_nan());

    // sample_rate_f32 and sample_rate_f32_or fallback contracts
    assert_eq!(sample_rate_f32(44_100.0), 44_100.0_f32);
    assert_eq!(sample_rate_f32(48_000.0), 48_000.0_f32);
    assert_eq!(sample_rate_f32(96_000.0), 96_000.0_f32);
    assert_eq!(sample_rate_f32(192_000.0), 192_000.0_f32);
    assert_eq!(sample_rate_f32(0.0), 44_100.0_f32);
    assert_eq!(sample_rate_f32(-48_000.0), 44_100.0_f32);
    assert_eq!(sample_rate_f32(f64::NAN), 44_100.0_f32);
    assert_eq!(sample_rate_f32(f64::INFINITY), 44_100.0_f32);
    assert_eq!(sample_rate_f32_or(48_000.0, 44_100.0), 48_000.0_f32);
    assert_eq!(sample_rate_f32_or(0.5, 44_100.0), 44_100.0_f32);
    assert_eq!(sample_rate_f32_or(-1.0, 1.0), 1.0_f32);
}
