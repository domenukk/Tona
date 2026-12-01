use tonarack::audio::dsp::DelayLine;

#[test]
fn test_delay_line_block_processing() {
    let mut delay = DelayLine::new(100);
    delay.set_delay(10.0);

    let input: Vec<f32> = (0..20).map(|i| i as f32 + 1.0).collect();
    let mut output = vec![0.0; 20];

    delay.process_block(&input, &mut output);

    for (i, &val) in output.iter().enumerate().take(10) {
        assert_eq!(val, 0.0, "Index {i} should be 0.0");
    }
    for i in 10..20 {
        assert_eq!(
            output[i],
            input[i - 10],
            "Index {i} should be input[{}]",
            i - 10
        );
    }

    // Test 2: In-Place Processing
    let mut buffer = input.clone(); // [1..20]

    // So output should be [11, 12...20, 1, 2...10].

    let input = buffer.clone();
    let mut output = vec![0.0; input.len()];
    delay.process_block(&input, &mut output);
    buffer = output;

    for (i, &val) in buffer.iter().enumerate().take(10) {
        assert_eq!(val, (i + 11) as f32, "Index {i} mismatch");
    }
    for (i, &val) in buffer.iter().enumerate().skip(10).take(10) {
        assert_eq!(val, (i - 10 + 1) as f32, "Index {i} mismatch");
    }
}
#[test]
fn test_delay_line_wrapping() {
    let mut delay = DelayLine::new(10); // Small buffer to force wrap
    delay.set_delay(2.0);

    // Write 5
    let input = vec![1.0, 2.0, 3.0, 4.0, 5.0];
    let mut output = vec![0.0; 5];
    delay.process_block(&input, &mut output);

    assert_eq!(output, vec![0.0, 0.0, 1.0, 2.0, 3.0]);

    // Write 8 (Wraps 5 -> 13 -> 3)
    let input = vec![11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 17.0, 18.0];
    let mut output = vec![0.0; 8];
    delay.process_block(&input, &mut output);

    assert_eq!(output, vec![4.0, 5.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0]);
}
