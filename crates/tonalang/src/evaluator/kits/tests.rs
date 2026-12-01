use super::{presets::DEFAULT_PRESET, *};

/// Values in a `space` send that target the engine reverb `decay` parameter, either
/// directly (`decay`) or via the `room` alias.
fn decay_targets(space: &[(&str, f64)]) -> Vec<f64> {
    space
        .iter()
        .filter(|(p, _)| *p == PARAM_DECAY || *p == PARAM_ROOM)
        .map(|(_, v)| *v)
        .collect()
}

#[test]
fn every_kit_space_send_has_a_single_in_range_decay() {
    // Each preset must emit exactly ONE decay-affecting value in the engine's
    // [0, 0.999) range. Emitting two (e.g. a `room` alias AND an out-of-range ms
    // `decay`) makes both collide on the same engine parameter and, because they were
    // applied while walking a HashMap, rendered non-deterministically.
    let mut all: Vec<(&[&str], &KitPreset)> = KIT_ALIASES.to_vec();
    all.push((&["<default>"], &DEFAULT_PRESET));
    for (aliases, preset) in all {
        let decays = decay_targets(preset.sends.space);
        assert_eq!(
            decays.len(),
            1,
            "kit {aliases:?} must emit exactly one reverb-decay value, got {decays:?}"
        );
        assert!(
            (0.0..0.999).contains(&decays[0]),
            "kit {:?} reverb decay {} out of [0, 0.999)",
            aliases,
            decays[0]
        );
    }
}

#[test]
fn previously_colliding_kits_have_distinct_decays() {
    // The four kits that used to carry a room+ms-decay collision must now compile to
    // distinct, in-range reverb decays.
    let values = [
        decay_targets(TECHNO_PRESET.sends.space),
        decay_targets(SYNTHWAVE_PRESET.sends.space),
        decay_targets(JAZZ_PRESET.sends.space),
        decay_targets(DEFAULT_PRESET.sends.space),
    ];
    let decays: Vec<f64> = values
        .iter()
        .map(|v| {
            assert_eq!(v.len(), 1, "expected a single decay value, got {v:?}");
            v[0]
        })
        .collect();
    for (i, a) in decays.iter().enumerate() {
        assert!(*a < 0.999, "kit decay {a} must be < 0.999");
        for b in decays.iter().skip(i + 1) {
            assert!(
                (a - b).abs() > f64::EPSILON,
                "kit decays must be distinct, got {decays:?}"
            );
        }
    }
}
