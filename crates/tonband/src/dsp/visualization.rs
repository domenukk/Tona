use crate::data_model::{SampleInfo, Storage};

/// Read a single frame (left, right) from storage
pub fn read_sample_frame(storage: &dyn Storage, info: &SampleInfo, frame: u32) -> (i16, i16) {
    if frame >= info.num_samples || info.channels == 0 {
        return (0, 0);
    }
    if info.channels == 1 {
        // Mono: read one sample, duplicate to both channels
        let offset = info.data_offset as usize + (frame as usize * 2);
        let mut buf = [0u8; 2];
        storage.read(offset, &mut buf);
        let sample = i16::from_le_bytes(buf);
        (sample, sample)
    } else {
        // Stereo or more: read first two channels
        let bytes_per_frame = info.channels as usize * 2;
        let offset = info.data_offset as usize + (frame as usize * bytes_per_frame);
        let mut buf = [0u8; 4];
        storage.read(offset, &mut buf);
        let left = i16::from_le_bytes([buf[0], buf[1]]);
        let right = i16::from_le_bytes([buf[2], buf[3]]);
        (left, right)
    }
}

/// Generate an overview (downsampled) of a sample for visualization
pub fn get_waveform_overview(storage: &dyn Storage, info: &SampleInfo, points: &mut [f32]) {
    if info.is_empty() || points.is_empty() {
        return;
    }

    let num_frames = info.num_samples;
    let points_len = points.len();

    // Use u64 for intermediate calculation to avoid overflow with long samples
    for (i, point) in points.iter_mut().enumerate() {
        let frame_idx = (i as u64 * u64::from(num_frames) / points_len as u64) as u32;
        let (l, r) = read_sample_frame(storage, info, frame_idx);
        // Average of channels, normalized to f32
        *point = (f32::from(l) + f32::from(r)) / (2.0 * -crate::constants::PCM16_MIN);
    }
}

/// Read a downsampled preview of the sample data (for visualization)
pub fn read_preview(storage: &dyn Storage, info: &SampleInfo, target: &mut [f32]) {
    get_waveform_overview(storage, info, target);
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;

    /// A simple in-memory storage for testing.
    struct MemStorage {
        data: Vec<u8>,
    }

    impl MemStorage {
        fn new(size: usize) -> Self {
            Self {
                data: vec![0u8; size],
            }
        }
    }

    impl Storage for MemStorage {
        fn read(&self, offset: usize, buf: &mut [u8]) -> usize {
            let end = (offset + buf.len()).min(self.data.len());
            let n = end.saturating_sub(offset);
            buf[..n].copy_from_slice(&self.data[offset..offset + n]);
            n
        }
        fn write(&mut self, offset: usize, buf: &[u8]) -> usize {
            let end = (offset + buf.len()).min(self.data.len());
            let n = end.saturating_sub(offset);
            self.data[offset..offset + n].copy_from_slice(&buf[..n]);
            n
        }
        fn size(&self) -> usize {
            self.data.len()
        }
    }

    #[test]
    fn test_read_sample_frame_empty_returns_zero() {
        let storage = MemStorage::new(1024);
        let info = SampleInfo {
            num_samples: 0,
            channels: 2,
            ..SampleInfo::default()
        };
        let (l, r) = read_sample_frame(&storage, &info, 0);
        assert_eq!(l, 0);
        assert_eq!(r, 0);
    }

    #[test]
    fn test_read_sample_frame_mono() {
        let mut storage = MemStorage::new(1024);
        // Write a mono sample at offset 0
        let sample_val: i16 = 1234;
        let bytes = sample_val.to_le_bytes();
        storage.data[0] = bytes[0];
        storage.data[1] = bytes[1];

        let info = SampleInfo {
            data_offset: 0,
            num_samples: 1,
            channels: 1,
            ..SampleInfo::default()
        };
        let (l, r) = read_sample_frame(&storage, &info, 0);
        assert_eq!(l, 1234);
        assert_eq!(r, 1234); // mono duplicates to both channels
    }

    #[test]
    fn test_get_waveform_overview_empty() {
        let storage = MemStorage::new(1024);
        let info = SampleInfo::default(); // is_empty() == true
        let mut points = [0.0_f32; 10];
        get_waveform_overview(&storage, &info, &mut points);
        // All points should remain 0 since info is empty
        for &p in &points {
            assert_eq!(p, 0.0);
        }
    }

    #[test]
    fn test_get_waveform_overview_produces_values() {
        let mut storage = MemStorage::new(4096);
        // Write some stereo samples: each frame = 4 bytes (2 channels × 2 bytes)
        let num_frames = 100_u32;
        for i in 0..num_frames as usize {
            let val = (i as i16) * 100;
            let bytes = val.to_le_bytes();
            let offset = i * 4;
            // Left channel
            storage.data[offset] = bytes[0];
            storage.data[offset + 1] = bytes[1];
            // Right channel (same value)
            storage.data[offset + 2] = bytes[0];
            storage.data[offset + 3] = bytes[1];
        }

        let info = SampleInfo {
            data_offset: 0,
            data_length: num_frames * 4,
            num_samples: num_frames,
            channels: 2,
            ..SampleInfo::default()
        };

        let mut points = [0.0_f32; 10];
        get_waveform_overview(&storage, &info, &mut points);

        // Later points should have higher values since our test data ramps up
        assert!(
            points[9].abs() > points[0].abs(),
            "later points should be larger: p[0]={}, p[9]={}",
            points[0],
            points[9]
        );
    }

    #[test]
    fn test_read_sample_frame_stereo() {
        let mut storage = MemStorage::new(1024);
        // Write a stereo frame at offset 0: L=1000, R=-500
        let left_val: i16 = 1000;
        let right_val: i16 = -500;
        let l_bytes = left_val.to_le_bytes();
        let r_bytes = right_val.to_le_bytes();
        storage.data[0] = l_bytes[0];
        storage.data[1] = l_bytes[1];
        storage.data[2] = r_bytes[0];
        storage.data[3] = r_bytes[1];

        let info = SampleInfo {
            data_offset: 0,
            num_samples: 1,
            channels: 2,
            ..SampleInfo::default()
        };

        let (l, r) = read_sample_frame(&storage, &info, 0);
        assert_eq!(l, 1000);
        assert_eq!(r, -500);
    }
}
