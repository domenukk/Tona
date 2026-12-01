#[test]
fn test_dirty_buffer_silence() {
    use tonarack::audio::backend::AudioThreadState;

    let (monitor_tx, _) = crossbeam_channel::unbounded();
    let mut state = AudioThreadState::new(2, 44100.0).with_monitor(monitor_tx);

    // No nodes spawned, so output should be silent.
    // We provide a DIRTY buffer (non-zero).

    // Create a dummy receiver
    let (_, cmd_receiver) = crossbeam_channel::unbounded();

    // Test 1: Dirty buffer -> Silence (Correct behavior: overwrite/clear)
    let mut output_dirty = vec![0.5f32; 256];
    state.process(&mut output_dirty, None, &cmd_receiver);
    let mut max_dirty = 0.0f32;
    for &s in &output_dirty {
        max_dirty = max_dirty.max(s.abs());
    }
    assert!(
        max_dirty < 0.0001,
        "Output should be silent EVEN with dirty buffer! Max: {max_dirty}"
    );

    // Test 2: Clean buffer -> Silence
    let mut output_clean = vec![0.0f32; 256];
    state.process(&mut output_clean, None, &cmd_receiver);
    let mut max_clean = 0.0f32;
    for &s in &output_clean {
        max_clean = max_clean.max(s.abs());
    }
    assert!(
        max_clean < 0.0001,
        "Output should be silent with clean buffer! Max: {max_clean}"
    );
}
