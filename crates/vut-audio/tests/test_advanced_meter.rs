use vut::signals::{Signal, SignalCommandsExt};
use vut_audio::widgets::advanced_meter::{AdvancedMeter, AdvancedMeterState, MeterData};

#[test]
fn test_advanced_meter_creation_and_binding() {
    let mut harness = vut_audio::new_audio_test_harness();

    let signal_entity = harness
        .app
        .world_mut()
        .spawn(Signal::new(MeterData::default()))
        .id();

    let meter = AdvancedMeter::new().bind(signal_entity);
    harness.spawn(meter);

    let state_entities = harness.query_entities::<AdvancedMeterState>();
    assert_eq!(state_entities.len(), 1);

    let meter_data = MeterData {
        l_peak: 0.8,
        r_peak: 0.7,
        l_true_peak: 0.9,
        r_true_peak: 0.85,
        l_rms: 0.5,
        r_rms: 0.45,
        lufs_momentary: -14.0,
        lufs_short_term: -12.0,
        lufs_integrated: -10.0,
    };

    harness
        .app
        .world_mut()
        .commands()
        .set_signal(signal_entity, meter_data);

    // Let the signal propagate
    harness.tick(2);

    let state = harness.get::<AdvancedMeterState>(state_entities[0]);
    assert_eq!(state.data.l_peak, 0.8);
    assert_eq!(state.data.lufs_integrated, -10.0);
}

#[test]
fn test_linear_to_db_normalized() {
    use vut_audio::widgets::advanced_meter::linear_to_db_normalized;

    // 0.0 or near zero maps to 0.0
    assert_eq!(linear_to_db_normalized(0.0, -60.0, 0.0), 0.0);

    // 1.0 (0 dB) maps to 1.0
    assert!((linear_to_db_normalized(1.0, -60.0, 0.0) - 1.0).abs() < 1e-5);

    // 0.1 (-20 dB) maps to (-20 - -60)/60 = 40/60 = 0.6666...
    let norm = linear_to_db_normalized(0.1, -60.0, 0.0);
    assert!((norm - (2.0 / 3.0)).abs() < 1e-4);
}

#[test]
fn test_peak_hold_decay_and_timer() {
    use vut_audio::widgets::advanced_meter::update_peak_hold;

    let mut peak_hold = 0.0;
    let mut timer = 0.0;

    // Peak rises to 0.9
    update_peak_hold(0.9, &mut peak_hold, &mut timer, 0.016);
    assert_eq!(peak_hold, 0.9);
    assert_eq!(timer, 1.5);

    // During hold period (1.5s), peak_hold stays at 0.9 even if current peak drops to 0.2
    update_peak_hold(0.2, &mut peak_hold, &mut timer, 1.0);
    assert_eq!(peak_hold, 0.9);
    assert!((timer - 0.5).abs() < 1e-4);

    // After timer reaches 0, peak_hold decays downwards
    update_peak_hold(0.2, &mut peak_hold, &mut timer, 0.6); // timer drops from 0.5 to 0.0
    assert_eq!(timer, 0.0);

    // Continuous decay
    update_peak_hold(0.2, &mut peak_hold, &mut timer, 0.2); // decays by 0.5 * 0.2 = 0.1
    assert!((peak_hold - 0.8).abs() < 1e-4);
}
