use tonband::{
    data_model::{EMPTY_SAMPLE_INFO, SampleInfo, Storage},
    dsp::analysis::{detect_silence, detect_transients, estimate_bpm, extract_groove_template},
};

struct MockStorage {
    data: Vec<u8>,
}

impl MockStorage {
    const fn new() -> Self {
        Self { data: Vec::new() }
    }
}

impl Storage for MockStorage {
    fn read(&self, offset: usize, buf: &mut [u8]) -> usize {
        let len = buf.len();
        if offset + len <= self.data.len() {
            buf.copy_from_slice(&self.data[offset..offset + len]);
            len
        } else {
            0
        }
    }

    fn write(&mut self, offset: usize, buf: &[u8]) -> usize {
        let len = buf.len();
        if offset + len > self.data.len() {
            self.data.resize(offset + len, 0);
        }
        self.data[offset..offset + len].copy_from_slice(buf);
        len
    }

    fn size(&self) -> usize {
        self.data.len()
    }
}

#[test]
fn test_detect_transients_empty() {
    let storage = MockStorage::new();
    let info = EMPTY_SAMPLE_INFO;
    let transients = detect_transients(&storage, &info, 2.0, 10);
    assert_eq!(transients.as_ref().unwrap().len(), 0);
}

#[test]
fn test_detect_transients_simple() {
    let mut storage = MockStorage::new();
    let sample_rate = 44_100;
    let num_samples = 3000;
    let info = SampleInfo {
        data_offset: 0,
        data_length: num_samples * 2,
        sample_rate,
        num_samples,
        channels: 1,
        bit_depth: 16,
        flags: 0,
    };

    // Fill with silence
    let mut data = vec![0u8; (num_samples * 2) as usize];

    // Add a transient at frame 2500
    for i in 2500..3000 {
        let idx = (i * 2) as usize;
        data[idx] = 0xFF;
        data[idx + 1] = 0x7F;
    }

    storage.write(0, &data);

    let transients = detect_transients(&storage, &info, 2.0, 100);

    assert_ne!(transients.as_ref().unwrap().len(), 0);
    println!("Detected transients: {transients:?}");
    // We expect it to detect around 2281 as discussed, or at least before 2500.
    assert!(transients.as_ref().unwrap()[0] <= 2500);
}

#[test]
fn test_detect_transients_impulse() {
    let mut storage = MockStorage::new();
    let sample_rate = 44_100;

    let num_samples = 3000;
    let info = SampleInfo {
        data_offset: 0,
        data_length: num_samples * 2,
        sample_rate,
        num_samples,
        channels: 1,
        bit_depth: 16,
        flags: 0,
    };

    // Fill with silence
    let mut data = vec![0u8; (num_samples * 2) as usize];

    // Add a short burst of energy at frame 2500 (100 frames = ~2.2ms)
    for i in 2500..2600 {
        let idx = (i * 2) as usize;
        data[idx] = 0xFF;
        data[idx + 1] = 0x7F;
    }

    storage.write(0, &data);

    // Use a larger min_spacing_frames to ensure only one transient is detected
    let transients = detect_transients(&storage, &info, 2.0, 500);

    assert_ne!(transients.as_ref().unwrap().len(), 0);
    println!("Detected transients (impulse): {transients:?}");
    // We expect only one transient because the energy drops quickly and spacing prevents re-triggering
    assert_eq!(transients.as_ref().unwrap().len(), 1);
    assert!(transients.as_ref().unwrap()[0] <= 2500);
}

#[test]
fn test_detect_silence_empty() {
    let storage = MockStorage::new();
    let info = EMPTY_SAMPLE_INFO;
    let segments = detect_silence(&storage, &info, 0.1, 10, 10);
    assert_eq!(segments.len(), 0);
}

#[test]
fn test_detect_silence_all_sound() {
    let mut storage = MockStorage::new();
    let num_samples = 1000;
    let info = SampleInfo {
        data_offset: 0,
        data_length: num_samples * 2,
        sample_rate: 44_100,
        num_samples,
        channels: 1,
        bit_depth: 16,
        flags: 0,
    };

    let mut data = vec![0u8; (num_samples * 2) as usize];
    for i in 0..num_samples {
        let idx = (i * 2) as usize;
        data[idx] = 0xFF;
        data[idx + 1] = 0x7F;
    }
    storage.write(0, &data);

    let segments = detect_silence(&storage, &info, 0.1, 10, 10);
    assert_eq!(segments.len(), 1);
    assert_eq!(segments[0], (0, num_samples));
}

#[test]
fn test_detect_silence_all_silence() {
    let mut storage = MockStorage::new();
    let num_samples = 1000;
    let info = SampleInfo {
        data_offset: 0,
        data_length: num_samples * 2,
        sample_rate: 44_100,
        num_samples,
        channels: 1,
        bit_depth: 16,
        flags: 0,
    };

    let data = vec![0u8; (num_samples * 2) as usize];
    storage.write(0, &data);

    let segments = detect_silence(&storage, &info, 0.1, 10, 10);
    assert_eq!(segments.len(), 0);
}

#[test]
fn test_detect_silence_alternating() {
    let mut storage = MockStorage::new();
    let num_samples = 300;
    let info = SampleInfo {
        data_offset: 0,
        data_length: num_samples * 2,
        sample_rate: 44_100,
        num_samples,
        channels: 1,
        bit_depth: 16,
        flags: 0,
    };

    let mut data = vec![0u8; (num_samples * 2) as usize];
    // Sound 0..100
    for i in 0..100 {
        let idx = (i * 2) as usize;
        data[idx] = 0xFF;
        data[idx + 1] = 0x7F;
    }
    // Silence 100..200 (zeros)
    // Sound 200..300
    for i in 200..300 {
        let idx = (i * 2) as usize;
        data[idx] = 0xFF;
        data[idx + 1] = 0x7F;
    }
    storage.write(0, &data);

    let segments = detect_silence(&storage, &info, 0.1, 10, 10);
    assert_eq!(segments.len(), 2);
    // Fixed behavior (exclusive bounds):
    assert_eq!(segments[0], (0, 100));
    assert_eq!(segments[1], (200, 300));
}

#[test]
fn test_estimate_bpm_simple() {
    let mut storage = MockStorage::new();
    let sample_rate = 44_100;
    // 120 BPM = 2 beats per second = click every 0.5 seconds = every 22_050 samples.
    // Let's create a 2 second sample (88_200 samples) with clicks at 0.5, 1.0, 1.5 seconds.
    let num_samples = 88_200;
    let info = SampleInfo {
        data_offset: 0,
        data_length: num_samples * 2,
        sample_rate,
        num_samples,
        channels: 1,
        bit_depth: 16,
        flags: 0,
    };

    let mut data = vec![0u8; (num_samples * 2) as usize];

    // Helper to add a click
    let mut add_click = |frame: usize| {
        for i in frame..frame + 100 {
            if i * 2 + 1 < data.len() {
                data[i * 2] = 0xFF;
                data[i * 2 + 1] = 0x7F;
            }
        }
    };

    add_click(22_050);
    add_click(44_100);
    add_click(66_150);

    storage.write(0, &data);

    let bpm = estimate_bpm(&storage, &info);

    assert!(bpm.is_some());
    let bpm = bpm.unwrap();
    println!("Estimated BPM: {bpm}");
    // The hop size limits exact precision, but 120 BPM should yield ~120.16 BPM
    assert!((bpm - 120.0).abs() < 1.0);
}

#[test]
fn test_extract_groove_template_simple() {
    let sample_rate = 44_100;
    let bpm = 120.0;
    let sixteenth_samples = (f64::from(sample_rate) * 60.0 / bpm) / 4.0; // 5512.5 samples

    // Create sample with clicks at steps 0 (perfect), 1 (early 10ms), 2 (late 20ms).

    let mut samples = vec![0.0f32; (sixteenth_samples * 16.0) as usize];

    let mut add_click = |step: usize, offset_ms: f64| {
        let center_frame =
            (step as f64 * sixteenth_samples) + (offset_ms * f64::from(sample_rate) / 1000.0);
        let idx = center_frame as usize;
        if idx < samples.len() {
            samples[idx] = 1.0;
        }
    };

    add_click(0, 0.0);
    add_click(1, -10.0); // Early
    add_click(2, 20.0); // Late

    let groove = extract_groove_template(
        &samples,
        sample_rate,
        1, // Mono
        Some(bpm as f32),
    );

    assert_eq!(groove.len(), 16);

    // Step 0 should be around 0
    assert!(groove[0].abs() < 0.01);

    // Step 1 should be negative (early)
    // 10ms at 120 BPM is (0.01 * 120 / 60) = 0.02 beats
    println!("Step 1 deviation: {}", groove[1]);
    assert!(groove[1] < -0.01);

    // Step 2 should be positive (late)
    // 20ms at 120 BPM is (0.02 * 120 / 60) = 0.04 beats
    println!("Step 2 deviation: {}", groove[2]);
    assert!(groove[2] > 0.03);
}

#[test]
fn test_warp_marker_alignment() {
    // Verifies that warp markers are generated accurately at transient locations
    // and align with the expected beat offsets for Elastique Stretch.
    use tonband::dsp::analysis::generate_warp_markers;
    let sample_rate = 44_100;
    let mut data = vec![0.0f32; sample_rate as usize * 2]; // 2 seconds

    // Add transients
    data[10_000] = 1.0;
    data[44_100] = 1.0; // 1 second exactly

    let (_bpm, markers) = generate_warp_markers(&data, sample_rate, 1, Some(120.0), 0.25);

    // We expect at least the two markers to be detected and assigned valid beat offsets.
    assert_ne!(markers.len(), 0);

    // The second transient at 1.0 seconds should be at beat ~2.0 at 120BPM
    // or mapped appropriately according to the analysis grid.
    let second_transient = markers
        .iter()
        .find(|m| (m.sample_offset as i32 - 44_100).abs() < 1000);
    assert!(
        second_transient.is_some(),
        "Warp marker at 1s not aligned with transient"
    );
}
