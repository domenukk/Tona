use tonband::{
    data_model::{EMPTY_SAMPLE_INFO, SampleInfo, Storage},
    dsp::visualization::{get_waveform_overview, read_preview, read_sample_frame},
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
fn test_read_sample_frame_mono() {
    let mut storage = MockStorage::new();
    let info = SampleInfo {
        data_offset: 0,
        data_length: 4,
        sample_rate: 44_100,
        num_samples: 2,
        channels: 1,
        bit_depth: 16,
        flags: 0,
    };

    let mut data = Vec::new();
    data.extend_from_slice(&1000i16.to_le_bytes());
    data.extend_from_slice(&2000i16.to_le_bytes());
    storage.write(0, &data);

    let (l, r) = read_sample_frame(&storage, &info, 0);
    assert_eq!(l, 1000);
    assert_eq!(r, 1000);

    let (l, r) = read_sample_frame(&storage, &info, 1);
    assert_eq!(l, 2000);
    assert_eq!(r, 2000);
}

#[test]
fn test_read_sample_frame_stereo() {
    let mut storage = MockStorage::new();
    let info = SampleInfo {
        data_offset: 0,
        data_length: 8,
        sample_rate: 44_100,
        num_samples: 2,
        channels: 2,
        bit_depth: 16,
        flags: 0,
    };

    let mut data = Vec::new();
    data.extend_from_slice(&1000i16.to_le_bytes());
    data.extend_from_slice(&1500i16.to_le_bytes());
    data.extend_from_slice(&2000i16.to_le_bytes());
    data.extend_from_slice(&2500i16.to_le_bytes());
    storage.write(0, &data);

    let (l, r) = read_sample_frame(&storage, &info, 0);
    assert_eq!(l, 1000);
    assert_eq!(r, 1500);

    let (l, r) = read_sample_frame(&storage, &info, 1);
    assert_eq!(l, 2000);
    assert_eq!(r, 2500);
}

#[test]
fn test_get_waveform_overview_empty() {
    let storage = MockStorage::new();
    let info = EMPTY_SAMPLE_INFO;
    let mut points = vec![0.0; 10];
    get_waveform_overview(&storage, &info, &mut points);
    // Should return early and leave points as 0.0
    for p in points {
        assert_eq!(p, 0.0);
    }
}

#[test]
fn test_get_waveform_overview_simple() {
    let mut storage = MockStorage::new();
    let info = SampleInfo {
        data_offset: 0,
        data_length: 400,
        sample_rate: 44_100,
        num_samples: 100,
        channels: 2,
        bit_depth: 16,
        flags: 0,
    };

    // Fill storage with some data
    let mut data = Vec::new();
    for i in 0..100 {
        data.extend_from_slice(&(i as i16).to_le_bytes()); // L
        data.extend_from_slice(&(i as i16).to_le_bytes()); // R
    }
    storage.write(0, &data);

    let mut points = vec![0.0; 10];
    get_waveform_overview(&storage, &info, &mut points);

    for (i, &p) in points.iter().enumerate() {
        let expected_frame = i * 10;
        let expected_val = expected_frame as f32 / 32_768.0;
        assert_eq!(p, expected_val);
    }
}

#[test]
fn test_read_preview_identical_to_overview() {
    let mut storage = MockStorage::new();
    let info = SampleInfo {
        data_offset: 0,
        data_length: 400,
        sample_rate: 44_100,
        num_samples: 100,
        channels: 2,
        bit_depth: 16,
        flags: 0,
    };

    let mut data = Vec::new();
    for i in 0..100 {
        data.extend_from_slice(&(i as i16).to_le_bytes());
        data.extend_from_slice(&(i as i16).to_le_bytes());
    }
    storage.write(0, &data);

    let mut points_overview = vec![0.0; 10];
    let mut points_preview = vec![0.0; 10];

    get_waveform_overview(&storage, &info, &mut points_overview);
    read_preview(&storage, &info, &mut points_preview);

    assert_eq!(points_overview, points_preview);
}
