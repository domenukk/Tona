use alloc::{string::String, vec::Vec};

/// Maximum storage size — computed to encompass the full layout
/// (header + sample table + sample data + retro ring buffer).
pub const STORAGE_SIZE: usize = RETRO_RING_OFFSET + RETRO_RING_SIZE;

/// Storage header size
pub const HEADER_SIZE: usize = 64;

/// Sample table entry size
pub const SAMPLE_ENTRY_SIZE: usize = 32;

/// Maximum number of samples (one per pad)
pub const MAX_SAMPLES: usize = 128;

/// Sample table total size
pub const SAMPLE_TABLE_SIZE: usize = MAX_SAMPLES * SAMPLE_ENTRY_SIZE;

/// Offset where sample data begins
pub const SAMPLE_DATA_OFFSET: usize = HEADER_SIZE + SAMPLE_TABLE_SIZE;

/// Per-pad recording capacity in frames (stereo i16 = 4 bytes/frame)
pub const MAX_RECORDING_FRAMES: usize = 512 * 1024;

/// Offset where the retroactive audio ring buffer lives (after all pad sample slots).
/// `MAX_SAMPLES` pads × `MAX_RECORDING_FRAMES` frames × 4 bytes/frame.
pub const RETRO_RING_OFFSET: usize = SAMPLE_DATA_OFFSET + (MAX_SAMPLES * MAX_RECORDING_FRAMES * 4);

/// Ring buffer duration in seconds
pub const RETRO_RING_DURATION_SECS: usize = 40;

/// Ring buffer size in bytes: 40 seconds × 44100 Hz × 4 bytes/frame (stereo i16)
pub const RETRO_RING_SIZE: usize =
    RETRO_RING_DURATION_SECS * (crate::constants::DEFAULT_SAMPLE_RATE as usize) * 4;

/// Magic number for the storage format
pub const MAGIC: [u8; 4] = *b"SMP1";

/// Storage format version
pub const VERSION: u16 = 1;

/// File information returned by a directory listing
#[derive(Clone, Debug)]
pub struct FileInfo {
    pub name: String,
    pub size: usize,
    pub is_dir: bool,
}

/// Trait for reading from storage (SPI flash or memory buffer)
pub trait Storage: Send + Sync {
    /// Read bytes from storage at the given offset
    fn read(&self, offset: usize, buf: &mut [u8]) -> usize;

    /// Read bytes from storage at the given offset (alias for read)
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> usize {
        // NOLINT: an offset exceeding usize (only reachable on 32-bit targets) cannot address any real storage; the else branch returns 0 bytes read, the correct saturating behavior.
        if let Ok(offset_usize) = usize::try_from(offset) {
            self.read(offset_usize, buf)
        } else {
            0
        }
    }

    /// Write bytes to storage at the given offset
    /// Returns the number of bytes written
    fn write(&mut self, offset: usize, buf: &[u8]) -> usize;

    /// Write bytes to storage at the given offset (alias for write)
    fn write_at(&mut self, offset: u64, buf: &[u8]) -> usize {
        // NOLINT: an offset exceeding usize (only reachable on 32-bit targets) cannot address any real storage; the else branch returns 0 bytes written, the correct saturating behavior.
        if let Ok(offset_usize) = usize::try_from(offset) {
            self.write(offset_usize, buf)
        } else {
            0
        }
    }

    /// Get total storage size
    fn size(&self) -> usize;

    /// List files in a directory
    fn list_dir(&mut self, _path: &str) -> Vec<FileInfo> {
        Vec::new() // Default empty implementation
    }

    /// Open a file for subsequent read/write operations
    /// Returns true if successful
    fn open_file(&mut self, _path: &str) -> bool {
        false // Default empty implementation
    }

    /// Create a new file for writing
    /// Returns true if successful
    fn create_file(&mut self, _path: &str) -> bool {
        false // Default empty implementation
    }

    /// Delete a file
    /// Returns true if successful
    fn delete_file(&mut self, _path: &str) -> bool {
        false // Default empty implementation
    }

    /// Create a directory
    /// Returns true if successful
    fn create_dir(&mut self, _path: &str) -> bool {
        false // Default empty implementation
    }

    /// Rename or move a file
    /// Returns true if successful
    fn rename_file(&mut self, _old_path: &str, _new_path: &str) -> bool {
        false // Default empty implementation
    }

    /// Read a u16 (little-endian)
    fn read_u16(&self, offset: usize) -> u16 {
        let mut buf = [0u8; 2];
        self.read(offset, &mut buf);
        u16::from_le_bytes(buf)
    }

    /// Read a u32 (little-endian)
    fn read_u32(&self, offset: usize) -> u32 {
        let mut buf = [0u8; 4];
        self.read(offset, &mut buf);
        u32::from_le_bytes(buf)
    }

    /// Read a single byte
    fn read_u8(&self, offset: usize) -> u8 {
        let mut buf = [0u8; 1];
        self.read(offset, &mut buf);
        buf[0]
    }

    /// Write a u32 (little-endian)
    fn write_u32(&mut self, offset: usize, val: u32) {
        self.write(offset, &val.to_le_bytes());
    }

    /// Write a u16 (little-endian)
    fn write_u16(&mut self, offset: usize, val: u16) {
        self.write(offset, &val.to_le_bytes());
    }

    /// Write a single byte
    fn write_u8(&mut self, offset: usize, val: u8) {
        self.write(offset, &[val]);
    }

    /// Read application state (e.g. from STATE.BIN)
    fn read_state(&self) -> Option<Vec<u8>> {
        None
    }
}

/// Sample metadata stored in the sample table
#[derive(Clone, Copy, Debug, Default)]
pub struct SampleInfo {
    /// Offset in storage where sample data begins
    pub data_offset: u32,
    /// Length of sample data in bytes
    pub data_length: u32,
    /// Sample rate in Hz
    pub sample_rate: u32,
    /// Number of audio samples (frames)
    pub num_samples: u32,
    /// Number of channels (1 = mono, 2 = stereo)
    pub channels: u8,
    /// Bit depth (always 16 for now)
    pub bit_depth: u8,
    /// Flags (reserved)
    pub flags: u16,
}

/// Constant for an empty sample info
pub const EMPTY_SAMPLE_INFO: SampleInfo = SampleInfo {
    data_offset: 0,
    data_length: 0,
    sample_rate: 0,
    num_samples: 0,
    channels: 0,
    bit_depth: 0,
    flags: 0,
};

impl SampleInfo {
    /// Check if this sample slot is empty
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.data_length == 0
    }

    /// Read sample info from storage
    #[must_use]
    pub fn from_storage<S: Storage + ?Sized>(storage: &S, index: usize) -> Self {
        if index >= MAX_SAMPLES {
            return Self::default();
        }

        let offset = HEADER_SIZE + index * SAMPLE_ENTRY_SIZE;

        Self {
            data_offset: storage.read_u32(offset),
            data_length: storage.read_u32(offset + 4),
            sample_rate: storage.read_u32(offset + 8),
            num_samples: storage.read_u32(offset + 12),
            channels: storage.read_u8(offset + 16),
            bit_depth: storage.read_u8(offset + 17),
            flags: storage.read_u16(offset + 18),
        }
    }
}

/// Validates storage header
#[must_use]
pub fn validate_header<S: Storage + ?Sized>(storage: &S) -> bool {
    let mut magic = [0u8; 4];
    storage.read(0, &mut magic);

    if magic != MAGIC {
        return false;
    }

    let version = storage.read_u16(4);
    version == VERSION
}

/// Get number of samples from header
#[must_use]
pub fn get_sample_count<S: Storage + ?Sized>(storage: &S) -> u16 {
    storage.read_u16(6)
}
