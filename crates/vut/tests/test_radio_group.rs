use vut::{
    testing::VutTestHarness,
    widgets::radio_group::{RadioGroup, RadioGroupState},
};

#[test]
fn test_radio_group_creation() {
    let mut harness = VutTestHarness::new_full();
    let bind_sig = harness.create_signal(0_usize);

    let rg = RadioGroup::new("Test RG", &["A", "B", "C"])
        .start_index(1)
        .bind(bind_sig);

    let rg_entity = harness.spawn(rg);

    let state = harness.get::<RadioGroupState>(rg_entity);
    assert_eq!(state.selected_index, 1);
    assert_eq!(state.num_options, 3);
}
