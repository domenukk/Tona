//! Binary Write-Ahead Log (WAL) with CRC32 framing and torn-tail quarantine.

use std::{
    fs::{self, File, OpenOptions},
    io::{Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

use serde::{Deserialize, Serialize};
use tona_studio_protocol::{
    ids::{ClientSeq, OpId, Rev},
    intent::StudioIntent,
};

use crate::{atomic::atomic_write_durable, error::StoreError};

/// Magic identifier for Vibe WAL frames (`b"VWAL"`).
pub const WAL_MAGIC: [u8; 4] = *b"VWAL";

/// Format version 1 for WAL frames.
pub const WAL_VERSION_1: u16 = 1;

/// Fixed-size header byte length:
/// - magic: 4 bytes
/// - version: 2 bytes
/// - length: 4 bytes
/// - crc32: 4 bytes
pub const WAL_HEADER_SIZE: usize = 14;

/// Committed operation log record stored in the WAL.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpLogRecord {
    /// Monotonic operation ID.
    pub op_id: OpId,
    /// Revision stamped by this commit.
    pub rev: Rev,
    /// Client sequence ID for idempotency and ACK tracking.
    pub client_seq: Option<ClientSeq>,
    /// Domain mutation intent.
    pub intent: StudioIntent,
    /// Optional unified diff or patch text.
    pub patch: Option<String>,
    /// Commit timestamp in milliseconds since Unix epoch.
    pub timestamp_ms: u64,
}

impl OpLogRecord {
    /// Constructs a new [`OpLogRecord`].
    #[must_use]
    pub const fn new(
        op_id: OpId,
        rev: Rev,
        client_seq: Option<ClientSeq>,
        intent: StudioIntent,
        patch: Option<String>,
        timestamp_ms: u64,
    ) -> Self {
        Self {
            op_id,
            rev,
            client_seq,
            intent,
            patch,
            timestamp_ms,
        }
    }
}

/// Outcome of recovering and inspecting a WAL log segment.
#[derive(Debug, Clone, PartialEq)]
pub struct WalRecoveryResult {
    /// Ordered list of valid records recovered from the log.
    pub records: Vec<OpLogRecord>,
    /// True if a torn tail or corrupt frame was detected and truncated.
    pub torn_tail_detected: bool,
    /// Number of corrupt bytes moved to quarantine.
    pub quarantined_bytes: usize,
    /// Path to the quarantined binary artifact if quarantine was triggered.
    pub quarantine_path: Option<PathBuf>,
    /// Description of the corruption or torn tail reason.
    pub reason: Option<String>,
}

/// Manages append-only durable writes to a framed WAL file.
#[derive(Debug)]
pub struct WalLog {
    file: File,
    path: PathBuf,
}

impl WalLog {
    /// Opens or creates a WAL log file without prior recovery.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the file cannot be opened.
    pub fn open_or_create(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let path_buf = path.as_ref().to_path_buf();
        if let Some(parent) = path_buf.parent() {
            fs::create_dir_all(parent)?;
        }

        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path_buf)?;

        file.seek(SeekFrom::End(0))?;

        Ok(Self {
            file,
            path: path_buf,
        })
    }

    /// Recovers an existing WAL segment (or creates a new one), truncating any torn tail
    /// and quarantining corrupted bytes, then prepares the handle for append.
    ///
    /// # Errors
    /// Returns [`StoreError`] if recovery, truncation, or file opening fails.
    pub fn recover_and_open(
        wal_path: impl AsRef<Path>,
        quarantine_dir: impl AsRef<Path>,
    ) -> Result<(Self, WalRecoveryResult), StoreError> {
        let wal_path_ref = wal_path.as_ref();
        let quarantine_dir_ref = quarantine_dir.as_ref();

        let recovery = recover_wal_file(wal_path_ref, quarantine_dir_ref)?;

        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(wal_path_ref)?;

        file.seek(SeekFrom::End(0))?;

        let log = Self {
            file,
            path: wal_path_ref.to_path_buf(),
        };

        Ok((log, recovery))
    }

    /// Appends an [`OpLogRecord`] to the log file and durably commits via `sync_data()`.
    ///
    /// # Errors
    /// Returns [`StoreError`] if serialization, write, or `sync_data()` fails.
    pub fn append(&mut self, record: &OpLogRecord) -> Result<u64, StoreError> {
        let payload = postcard::to_allocvec(record)?;
        let payload_len = u32::try_from(payload.len())
            .map_err(|err| StoreError::Other(format!("Payload length exceeds u32 limit: {err}")))?;

        let mut hasher = crc32fast::Hasher::new();
        hasher.update(&payload);
        let crc = hasher.finalize();

        let mut frame = Vec::with_capacity(WAL_HEADER_SIZE + payload.len());
        frame.extend_from_slice(&WAL_MAGIC);
        frame.extend_from_slice(&WAL_VERSION_1.to_le_bytes());
        frame.extend_from_slice(&payload_len.to_le_bytes());
        frame.extend_from_slice(&crc.to_le_bytes());
        frame.extend_from_slice(&payload);

        self.file.write_all(&frame)?;
        self.file.sync_data()?;

        let position = self.file.stream_position()?;
        Ok(position)
    }

    /// Explicitly syncs file data to disk.
    ///
    /// # Errors
    /// Returns [`StoreError`] on I/O failure.
    pub fn sync(&mut self) -> Result<(), StoreError> {
        self.file.sync_data()?;
        Ok(())
    }

    /// Returns the path to this WAL file.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Parses a raw WAL byte slice into valid [`OpLogRecord`] frames, the byte offset of the last valid frame,
/// and an optional corruption/torn-tail reason string if trailing bytes are invalid.
#[must_use]
pub fn parse_wal_frames(data: &[u8]) -> (Vec<OpLogRecord>, usize, Option<String>) {
    let total_len = data.len();
    let mut offset: usize = 0;
    let mut valid_records = Vec::new();
    let mut detected_reason: Option<String> = None;

    while offset < total_len {
        let remaining = total_len - offset;
        if remaining < WAL_HEADER_SIZE {
            detected_reason = Some(format!(
                "Incomplete frame header at offset {offset}: {remaining} bytes remaining, expected {WAL_HEADER_SIZE}"
            ));
            break;
        }

        let magic: [u8; 4] = [
            data[offset],
            data[offset + 1],
            data[offset + 2],
            data[offset + 3],
        ];
        if magic != WAL_MAGIC {
            detected_reason = Some(format!(
                "Invalid magic at offset {offset}: expected {WAL_MAGIC:?}, found {magic:?}"
            ));
            break;
        }

        let version = u16::from_le_bytes([data[offset + 4], data[offset + 5]]);
        if version != WAL_VERSION_1 {
            detected_reason = Some(format!(
                "Unsupported WAL version {version} at offset {offset}"
            ));
            break;
        }

        let payload_len = u32::from_le_bytes([
            data[offset + 6],
            data[offset + 7],
            data[offset + 8],
            data[offset + 9],
        ]) as usize;

        let expected_crc = u32::from_le_bytes([
            data[offset + 10],
            data[offset + 11],
            data[offset + 12],
            data[offset + 13],
        ]);

        let frame_total = WAL_HEADER_SIZE.saturating_add(payload_len);
        if remaining < frame_total {
            detected_reason = Some(format!(
                "Incomplete payload at offset {offset}: frame requires {frame_total} bytes, only {remaining} available"
            ));
            break;
        }

        let payload_slice = &data[offset + WAL_HEADER_SIZE..offset + frame_total];

        let mut hasher = crc32fast::Hasher::new();
        hasher.update(payload_slice);
        let computed_crc = hasher.finalize();

        if computed_crc != expected_crc {
            detected_reason = Some(format!(
                "CRC32 checksum mismatch at offset {offset}: header={expected_crc:#x}, computed={computed_crc:#x}"
            ));
            break;
        }

        match postcard::from_bytes::<OpLogRecord>(payload_slice) {
            Ok(record) => {
                valid_records.push(record);
                offset += frame_total;
            }
            Err(err) => {
                detected_reason = Some(format!(
                    "Postcard deserialization failed at offset {offset}: {err}"
                ));
                break;
            }
        }
    }

    (valid_records, offset, detected_reason)
}

/// Inspects a WAL segment file, extracts all valid frames, truncates any torn tail,
/// and archives torn trailing bytes into `quarantine/` and `.tona/corrupt/`.
///
/// # Errors
/// Returns [`StoreError`] on I/O or quarantine failure.
pub fn recover_wal_file(
    wal_path: &Path,
    quarantine_dir: &Path,
) -> Result<WalRecoveryResult, StoreError> {
    if !wal_path.exists() {
        return Ok(WalRecoveryResult {
            records: Vec::new(),
            torn_tail_detected: false,
            quarantined_bytes: 0,
            quarantine_path: None,
            reason: None,
        });
    }

    let data = fs::read(wal_path)?;
    let total_len = data.len();
    let (valid_records, offset, detected_reason) = parse_wal_frames(&data);

    if offset < total_len {
        let torn_bytes = &data[offset..];
        let torn_len = torn_bytes.len();
        let reason_str = detected_reason.unwrap_or_else(|| {
            format!("Trailing {torn_len} unrecognized bytes at offset {offset}")
        });

        // Truncate the file to remove the torn tail.
        {
            let truncate_file = OpenOptions::new().write(true).open(wal_path)?;
            let valid_offset_u64 = u64::try_from(offset)
                .map_err(|err| StoreError::Other(format!("Offset exceeds u64 limit: {err}")))?;
            truncate_file.set_len(valid_offset_u64)?;
            truncate_file.sync_all()?;
        }

        // Quarantine the torn bytes and write a reason file.
        fs::create_dir_all(quarantine_dir)?;
        let timestamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |dur| dur.as_millis());

        let segment_stem = wal_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("wal");

        let bin_name = format!("torn_tail_{timestamp}_{segment_stem}.bin");
        let reason_name = format!("torn_tail_{timestamp}_{segment_stem}.reason");
        let bin_path = quarantine_dir.join(&bin_name);
        let reason_path = quarantine_dir.join(&reason_name);

        atomic_write_durable(&bin_path, torn_bytes)?;

        let reason_content = format!(
            "Quarantine Reason: {reason_str}\nTimestamp: {timestamp}\nSource: {}\nOffset: {offset}\nCorrupt Bytes: {torn_len}\n",
            wal_path.display()
        );
        atomic_write_durable(&reason_path, reason_content.as_bytes())?;

        if let Some(project_root) = quarantine_dir.parent() {
            let dot_tona_corrupt = project_root.join(".tona").join("corrupt");
            fs::create_dir_all(&dot_tona_corrupt)?;
            atomic_write_durable(dot_tona_corrupt.join(&bin_name), torn_bytes)?;
            atomic_write_durable(
                dot_tona_corrupt.join(&reason_name),
                reason_content.as_bytes(),
            )?;
        }

        Ok(WalRecoveryResult {
            records: valid_records,
            torn_tail_detected: true,
            quarantined_bytes: torn_len,
            quarantine_path: Some(bin_path),
            reason: Some(reason_str),
        })
    } else {
        Ok(WalRecoveryResult {
            records: valid_records,
            torn_tail_detected: false,
            quarantined_bytes: 0,
            quarantine_path: None,
            reason: None,
        })
    }
}
