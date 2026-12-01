#![cfg(feature = "std")]

use core::f32::consts::TAU;

#[test]
fn test_phase_wrapping_rem_euclid() {
    let mut phase: f32 = 0.0;

    // High positive phase increment (> 2*TAU)
    let high_inc = 5.0 * TAU + 1.0;
    phase = (phase + high_inc).rem_euclid(TAU);
    assert!(
        (0.0..TAU).contains(&phase),
        "Phase {phase} out of bounds [0, TAU)"
    );
    assert!((phase - 1.0).abs() < 1e-4);

    // Negative phase increment
    let neg_inc = -0.5;
    phase = (phase + neg_inc).rem_euclid(TAU);
    assert!(
        (0.0..TAU).contains(&phase),
        "Phase {phase} out of bounds [0, TAU)"
    );
    assert!((phase - (0.5)).abs() < 1e-4);
}
