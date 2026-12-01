use std::io::Write;

/// Size of the SHM header in bytes (`#[repr(C)]` `ShmHeader` = 16 bytes).
pub const SHM_HEADER_SIZE: usize = 16;

/// Reserved byte region at the tail of the SHM mapping for staging serialized
/// plugin state blobs (`4 MiB`).
///
/// Matches `audio_engine::shm::SHM_STATE_RESERVED_SIZE` (Single Source of Truth
/// across `audio_engine` and all out-of-process host daemons).
pub const SHM_STATE_RESERVED_SIZE: usize = 4 * 1024 * 1024;

/// Size of a single `f32` sample in bytes.
pub const F32_BYTES: usize = std::mem::size_of::<f32>();

/// Maximum number of audio channels a host daemon processes in a single block.
///
/// Matches the pre-allocated scratch buffers in the daemons; requests exceeding
/// this are rejected by [`validate_process_bounds`].
pub const MAX_CHANNELS: usize = 16;

/// Maximum number of frames a host daemon processes in a single block.
///
/// Matches the pre-allocated scratch buffers in the daemons; requests exceeding
/// this are rejected by [`validate_process_bounds`].
pub const MAX_FRAMES: usize = 8192;

/// Validates the geometry of a `PROCESS` request against the shared-memory
/// region and the daemon's fixed scratch-buffer limits.
///
/// Returns `Some(byte_len)` — the number of audio bytes in the block
/// (`frames * channels * F32_BYTES`) — when the request is non-degenerate and
/// lies fully within `[SHM_HEADER_SIZE, mmap_len)`, or `None` when it must be
/// rejected. All arithmetic is overflow-checked, so malformed input can never
/// wrap or panic.
#[must_use]
pub fn validate_process_bounds(
    offset: usize,
    frames: usize,
    channels: usize,
    mmap_len: usize,
) -> Option<usize> {
    let byte_len = frames.checked_mul(channels)?.checked_mul(F32_BYTES)?;
    let in_bounds = offset >= SHM_HEADER_SIZE
        && (1..=MAX_CHANNELS).contains(&channels)
        && (1..=MAX_FRAMES).contains(&frames)
        && offset
            .checked_add(byte_len)
            .is_some_and(|end| end <= mmap_len);
    in_bounds.then_some(byte_len)
}

/// Advances a shared-memory ring-buffer tail after writing `written_bytes`
/// beginning at absolute `offset`.
///
/// The returned tail is relative to the data region (i.e. excluding the leading
/// [`SHM_HEADER_SIZE`] header) and wraps around the data capacity.
///
/// # Panics
///
/// Panics if `mmap_len <= SHM_HEADER_SIZE` (no data region) or if
/// `offset < SHM_HEADER_SIZE`. Callers must validate bounds first, e.g. via
/// [`validate_process_bounds`].
#[must_use]
pub fn advance_ring_tail(offset: usize, written_bytes: usize, mmap_len: usize) -> usize {
    debug_assert!(mmap_len > SHM_HEADER_SIZE, "mmap has no data region");
    debug_assert!(offset >= SHM_HEADER_SIZE, "offset lies inside the header");
    let data_capacity = mmap_len - SHM_HEADER_SIZE;
    (offset - SHM_HEADER_SIZE + written_bytes) % data_capacity
}

/// Validates that a non-empty byte range `[offset, offset + len)` starts at or
/// after [`SHM_HEADER_SIZE`] and lies fully within a shared-memory region of
/// `mmap_len` bytes, using overflow-checked arithmetic.
#[must_use]
pub fn validate_state_bounds(offset: usize, len: usize, mmap_len: usize) -> bool {
    len > 0
        && offset >= SHM_HEADER_SIZE
        && offset.checked_add(len).is_some_and(|end| end <= mmap_len)
}

/// Shared I/O helper for daemon processes that communicate with the parent
/// over a stdout pipe.
///
/// Wraps a `Write` implementor and provides `write_response` (write + flush),
/// `write_part` (write only), and `flush` methods. Any I/O failure is treated
/// as a broken pipe and the process exits immediately.
#[derive(Debug)]
pub struct DaemonIo<W: Write> {
    writer: W,
    daemon_name: &'static str,
}

impl<W: Write> DaemonIo<W> {
    /// Create a new `DaemonIo` wrapping the given writer.
    #[must_use]
    pub const fn new(writer: W, daemon_name: &'static str) -> Self {
        Self {
            writer,
            daemon_name,
        }
    }

    /// Write `data` and flush. Exits on failure.
    pub fn write_response(&mut self, data: &[u8]) {
        if let Err(err) = self
            .writer
            .write_all(data)
            .and_then(|()| self.writer.flush())
        {
            eprintln!(
                "{} daemon: stdout broken ({err}), parent likely dead. Exiting.",
                self.daemon_name
            );
            std::process::exit(1);
        }
    }

    /// Write `data` without flushing (caller will flush separately). Exits on failure.
    pub fn write_part(&mut self, data: &[u8]) {
        if let Err(err) = self.writer.write_all(data) {
            eprintln!(
                "{} daemon: stdout broken ({err}), parent likely dead. Exiting.",
                self.daemon_name
            );
            std::process::exit(1);
        }
    }

    /// Flush the writer. Exits on failure.
    pub fn flush(&mut self) {
        if let Err(err) = self.writer.flush() {
            eprintln!(
                "{} daemon: stdout flush failed ({err}). Exiting.",
                self.daemon_name
            );
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_shm_constants() {
        assert_eq!(SHM_HEADER_SIZE, 16);
        assert_eq!(SHM_STATE_RESERVED_SIZE, 4 * 1024 * 1024);
        assert_eq!(F32_BYTES, std::mem::size_of::<f32>());
    }

    #[test]
    fn test_write_response() {
        let mut buf = Vec::new();
        {
            let mut dio = DaemonIo::new(&mut buf, "test");
            dio.write_response(b"hello");
        }
        assert_eq!(buf, b"hello");
    }

    #[test]
    fn test_write_part_then_flush() {
        let mut buf = Vec::new();
        {
            let mut dio = DaemonIo::new(&mut buf, "test");
            dio.write_part(b"part1");
            dio.write_part(b"part2");
            dio.flush();
        }
        assert_eq!(buf, b"part1part2");
    }

    const BIG_MMAP: usize = 8 * 1024 * 1024;

    #[test]
    fn constants_match_scratch_limits() {
        assert_eq!(MAX_CHANNELS, 16);
        assert_eq!(MAX_FRAMES, 8192);
    }

    #[test]
    fn process_bounds_accepts_valid_block() {
        let byte_len = validate_process_bounds(SHM_HEADER_SIZE, 128, 2, BIG_MMAP);
        assert_eq!(byte_len, Some(128 * 2 * F32_BYTES));
    }

    #[test]
    fn process_bounds_accepts_exact_fit() {
        let (frames, channels) = (4, 2);
        let byte_len = frames * channels * F32_BYTES;
        let mmap_len = SHM_HEADER_SIZE + byte_len;
        assert_eq!(
            validate_process_bounds(SHM_HEADER_SIZE, frames, channels, mmap_len),
            Some(byte_len),
            "end == mmap_len must be accepted (exclusive upper bound)"
        );
    }

    #[test]
    fn process_bounds_rejects_degenerate_geometry() {
        assert_eq!(
            validate_process_bounds(SHM_HEADER_SIZE, 0, 2, BIG_MMAP),
            None
        );
        assert_eq!(
            validate_process_bounds(SHM_HEADER_SIZE, 128, 0, BIG_MMAP),
            None
        );
        assert_eq!(
            validate_process_bounds(SHM_HEADER_SIZE, 128, MAX_CHANNELS + 1, BIG_MMAP),
            None
        );
        assert_eq!(
            validate_process_bounds(SHM_HEADER_SIZE, MAX_FRAMES + 1, 2, BIG_MMAP),
            None
        );
    }

    #[test]
    fn process_bounds_rejects_out_of_region() {
        // Offset inside the reserved header is rejected.
        assert_eq!(validate_process_bounds(0, 128, 2, BIG_MMAP), None);
        // Block that would run past the mmap is rejected.
        assert_eq!(validate_process_bounds(SHM_HEADER_SIZE, 128, 2, 100), None);
    }

    #[test]
    fn process_bounds_rejects_overflow_without_wrapping() {
        assert_eq!(
            validate_process_bounds(SHM_HEADER_SIZE, usize::MAX, 2, usize::MAX),
            None
        );
        assert_eq!(validate_process_bounds(usize::MAX, 1, 1, usize::MAX), None);
    }

    #[test]
    fn ring_tail_wraps_around_data_capacity() {
        let mmap_len = SHM_HEADER_SIZE + 1000;
        assert_eq!(advance_ring_tail(SHM_HEADER_SIZE, 200, mmap_len), 200);
        assert_eq!(advance_ring_tail(SHM_HEADER_SIZE, 1000, mmap_len), 0);
        assert_eq!(advance_ring_tail(SHM_HEADER_SIZE, 1200, mmap_len), 200);
    }

    #[test]
    fn ring_tail_accounts_for_starting_offset() {
        let mmap_len = SHM_HEADER_SIZE + 1000;
        assert_eq!(advance_ring_tail(SHM_HEADER_SIZE + 100, 50, mmap_len), 150);
    }

    #[test]
    fn state_bounds_validate_range() {
        assert!(
            !validate_state_bounds(0, 100, 100),
            "offset 0 overlaps SHM header and must be rejected"
        );
        assert!(
            !validate_state_bounds(SHM_HEADER_SIZE - 1, 8, 100),
            "offset < SHM_HEADER_SIZE must be rejected"
        );
        assert!(
            !validate_state_bounds(SHM_HEADER_SIZE, 0, 100),
            "zero-length state range must be rejected"
        );
        assert!(validate_state_bounds(SHM_HEADER_SIZE, 84, 100));
        assert!(!validate_state_bounds(50, 51, 100));
        assert!(!validate_state_bounds(usize::MAX, 1, 100));
        assert!(!validate_state_bounds(
            SHM_HEADER_SIZE,
            usize::MAX,
            usize::MAX
        ));
    }
}
