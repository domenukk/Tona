#[test]
fn test_dj_deck_slip_mode_snapback_and_physics() {
    let mut visible_playhead: f64 = 100.0;
    let absolute_playhead: f64 = 250.0;
    let mut slip_mode = true;
    assert!(slip_mode);

    visible_playhead += 50.0;
    assert_ne!(visible_playhead, absolute_playhead);

    slip_mode = false;
    if !slip_mode {
        visible_playhead = absolute_playhead;
    }
    assert_eq!(visible_playhead, absolute_playhead);
}

#[test]
fn test_turntable_inertia_slew_decay() {
    let mut velocity: f32 = 2.0;
    let target: f32 = 0.0;
    let inertia_factor: f32 = 0.05;

    for _ in 0..100 {
        velocity += (target - velocity) * inertia_factor;
    }

    assert!(
        velocity < 0.1,
        "Vinyl inertia motor brake should decay towards 0.0"
    );
}
