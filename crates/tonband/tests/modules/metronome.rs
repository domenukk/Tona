use tonband::metronome::{
    METRONOME_BEAT_FREQ_HZ, METRONOME_BEAT_RELATIVE_GAIN, METRONOME_DOWNBEAT_FREQ_HZ,
    MetronomeClickGenerator, SampleTransportClock, VALID_COUNT_IN_BARS, db_to_linear_gain,
};

const TEST_SAMPLE_RATE: f32 = 48_000.0;
const TEST_BPM: f64 = 120.0;
const SAMPLES_PER_BEAT_120_BPM: u64 = 24_000;
const GAIN_TOLERANCE: f32 = 1e-4;

#[test]
fn test_sample_transport_clock_bar_beat_sixteenth_and_time_formatting() {
    let mut clock = SampleTransportClock::with_4_4(TEST_SAMPLE_RATE, TEST_BPM);
    assert_eq!(clock.sample_pos(), 0);
    assert!((clock.sample_rate() - TEST_SAMPLE_RATE).abs() < f32::EPSILON);
    assert!((clock.bpm() - TEST_BPM).abs() < f64::EPSILON);
    assert_eq!(clock.meter(), (4, 4));
    assert_eq!(clock.bar_beat_sixteenth(), (1, 1, 1));
    assert_eq!(clock.format_bar_beat_sixteenth(), "1.1.1");
    assert_eq!(clock.format_mm_ss_ms(), "00:00.000");

    // Advance by 1 quarter-note beat (0.5 seconds at 120 BPM = 24,000 samples).
    let snap_beat2 = clock.advance_samples(SAMPLES_PER_BEAT_120_BPM);
    assert_eq!(snap_beat2.bar_beat_sixteenth, (1, 2, 1));
    assert_eq!(snap_beat2.format_bar_beat_sixteenth(), "1.2.1");
    assert_eq!(snap_beat2.format_mm_ss_ms(), "00:00.500");

    // Seek to beat 4.25 (Bar 2, Beat 1, Sixteenth 2).
    let snap_seek = clock.seek_beat(4.25);
    assert_eq!(snap_seek.bar_beat_sixteenth, (2, 1, 2));

    // Switch to 7/8 meter and verify 7 eighth-note beats per bar.
    clock.set_meter(7, 8);
    assert_eq!(clock.meter(), (7, 8));
    let samples_per_eighth =
        SampleTransportClock::samples_per_meter_beat(TEST_SAMPLE_RATE, TEST_BPM, 8) as u64;
    assert_eq!(samples_per_eighth, 12_000);
    let snap_7_8 = clock.seek_sample(samples_per_eighth * 7);
    assert_eq!(snap_7_8.bar_beat_sixteenth, (2, 1, 1));
}

#[test]
fn test_metronome_click_generator_downbeat_and_beat_synthesis() {
    const {
        assert!(METRONOME_DOWNBEAT_FREQ_HZ > METRONOME_BEAT_FREQ_HZ);
    }
    let mut click_gen = MetronomeClickGenerator::new(TEST_SAMPLE_RATE, TEST_BPM);
    assert!(click_gen.is_enabled());
    assert!((click_gen.linear_gain() - 1.0).abs() < GAIN_TOLERANCE);

    // Render Beat 1 (downbeat at sample 0).
    let mut block_downbeat = vec![0.0f32; 512];
    let count_downbeat = click_gen.render_block(0, &mut block_downbeat);
    assert_eq!(count_downbeat, 1);
    let ev0 = click_gen.last_block_events()[0];
    assert!(ev0.is_downbeat);
    assert!(!ev0.is_count_in);
    assert_eq!((ev0.bar, ev0.beat), (1, 1));
    let peak_downbeat = block_downbeat
        .iter()
        .fold(0.0f32, |acc, &s| acc.max(s.abs()));
    assert!((peak_downbeat - 1.0).abs() < 1e-3);

    // Render Beat 2 (normal beat at sample 24,000).
    let mut block_beat2 = vec![0.0f32; 512];
    let count_beat2 = click_gen.render_block(SAMPLES_PER_BEAT_120_BPM, &mut block_beat2);
    assert_eq!(count_beat2, 1);
    let ev1 = click_gen.last_block_events()[0];
    assert!(!ev1.is_downbeat);
    assert_eq!((ev1.bar, ev1.beat), (1, 2));
    let peak_beat2 = block_beat2.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()));
    assert!((peak_beat2 - METRONOME_BEAT_RELATIVE_GAIN).abs() < 1e-3);
    assert!(peak_downbeat > peak_beat2);

    // Additive stereo mixing preserves program audio while overlaying click.
    click_gen.reset();
    let mut left = vec![0.25f32; 256];
    let mut right = vec![-0.25f32; 256];
    let stereo_triggers = click_gen.mix_into_stereo(0, &mut left, &mut right);
    assert_eq!(stereo_triggers, 1);
    assert!((left[0] - 1.25).abs() < 1e-3);
    assert!((right[0] - 0.75).abs() < 1e-3);
}

#[test]
fn test_metronome_count_in_bars_and_mute_controls() {
    assert_eq!(VALID_COUNT_IN_BARS, [0, 1, 2, 4]);
    let mut click_gen =
        MetronomeClickGenerator::with_config(TEST_SAMPLE_RATE, TEST_BPM, 4, 4, -6.0, true, 1);
    assert_eq!(click_gen.count_in_bars(), 1);
    assert_eq!(click_gen.count_in_beats(), 4);
    let expected_count_in_samples = SAMPLES_PER_BEAT_120_BPM * 4;
    assert_eq!(
        click_gen.count_in_duration_samples(),
        expected_count_in_samples
    );
    assert!(click_gen.is_in_count_in(0));
    assert!(click_gen.is_in_count_in(expected_count_in_samples - 1));
    assert!(!click_gen.is_in_count_in(expected_count_in_samples));
    assert_eq!(
        click_gen.song_sample_pos(0),
        -(expected_count_in_samples as i64)
    );
    assert_eq!(click_gen.song_sample_pos(expected_count_in_samples), 0);
    assert!(click_gen.song_clock_snapshot(0).is_none());
    let song_start = click_gen
        .song_clock_snapshot(expected_count_in_samples)
        .expect("Song clock snapshot must exist after count-in");
    assert_eq!(song_start.bar_beat_sixteenth, (1, 1, 1));

    // Invalid count-in bar count (3) clamps to 4 and returns false.
    assert!(!click_gen.set_count_in_bars(3));
    assert_eq!(click_gen.count_in_bars(), 4);
    assert!(click_gen.set_count_in_bars(2));
    assert_eq!(click_gen.count_in_bars(), 2);

    // Gain dB scaling and mute toggle.
    let expected_gain = db_to_linear_gain(-6.0);
    assert!((click_gen.linear_gain() - expected_gain).abs() < GAIN_TOLERANCE);
    assert_eq!(db_to_linear_gain(-120.0), 0.0);

    click_gen.set_enabled(false);
    assert!(!click_gen.is_enabled());
    let mut muted_block = vec![1.0f32; 256];
    let muted_count = click_gen.render_next_block(&mut muted_block);
    assert_eq!(muted_count, 0);
    assert!(muted_block.iter().all(|&s| s == 0.0));
}
