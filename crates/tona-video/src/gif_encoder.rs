//! Exact Bresenham animated `GIF89a` timing scheduler and binary stream inspector (`M40.4`).

use std::collections::BTreeSet;

use crate::pipeline::VideoError;

const GIF89A_HEADER: &[u8; 6] = b"GIF89a";
const GIF87A_HEADER: &[u8; 6] = b"GIF87a";
const GIF_LOGICAL_SCREEN_END: usize = 13;
const GIF_EXTENSION_INTRODUCER: u8 = 0x21;
const GIF_GRAPHIC_CONTROL_LABEL: u8 = 0xF9;
const GIF_IMAGE_DESCRIPTOR: u8 = 0x2C;
const GIF_TRAILER: u8 = 0x3B;
const GIF_CENTISECS_PER_SEC: f64 = 100.0;
const GIF_CENTISECS_PER_SEC_U128: u128 = 100;
const MIN_GIF_FRAME_DELAY_CS: u16 = 1;
const FNV1A_64_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_64_PRIME: u64 = 0x0100_0000_01b3;

/// Structural, frame-timing, and visual-diversity summary decoded from an animated `GIF89a` stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gif89aTimingSummary {
    /// Logical screen width in pixels.
    pub width: u16,
    /// Logical screen height in pixels.
    pub height: u16,
    /// Number of decoded image frames (`0x2C` image descriptors).
    pub frame_count: usize,
    /// Per-frame Graphic Control Extension delays in centiseconds (`1 cs = 10 ms`).
    pub frame_delays_cs: Vec<u16>,
    /// Exact sum of all frame delays in centiseconds.
    pub total_delay_cs: u64,
    /// Number of distinct per-frame LZW image payload digests (verifies real motion / reactivity).
    pub distinct_frame_hashes: usize,
    /// Whether the stream embeds a `NETSCAPE2.0` infinite-loop application extension.
    pub has_loop_extension: bool,
}

impl Gif89aTimingSummary {
    /// Returns the total playback duration in seconds derived from summed GCE centisecond delays.
    #[must_use]
    pub fn total_duration_seconds(&self) -> f64 {
        (self.total_delay_cs as f64) / GIF_CENTISECS_PER_SEC
    }
}

/// Computes the next frame's exact cumulative Bresenham `GIF89a` delay in centiseconds from
/// rational FPS (`fps_num / fps_den`), keeping total duration drift strictly within `<= 1 cs`.
#[inline]
#[must_use]
pub fn next_bresenham_gif_delay_cs(
    frames_written: u64,
    fps_num: u128,
    fps_den: u128,
    emitted_cs: &mut u64,
) -> u16 {
    let safe_num = fps_num.max(1);
    let next_index = u128::from(frames_written) + 1;
    let numerator = next_index
        .saturating_mul(GIF_CENTISECS_PER_SEC_U128)
        .saturating_mul(fps_den.max(1));
    let target_cs = numerator.saturating_add(safe_num / 2) / safe_num;
    let raw_delta = target_cs.saturating_sub(u128::from(*emitted_cs));
    let delay_cs = raw_delta.clamp(u128::from(MIN_GIF_FRAME_DELAY_CS), u128::from(u16::MAX)) as u16;
    *emitted_cs = emitted_cs.saturating_add(u64::from(delay_cs));
    delay_cs
}

fn read_gif_sub_blocks_digest(bytes: &[u8], pos: &mut usize) -> Result<u64, VideoError> {
    let mut hash = FNV1A_64_OFFSET;
    loop {
        let Some(&block_len) = bytes.get(*pos) else {
            return Err(VideoError::InvalidConfig(String::from(
                "Truncated GIF data sub-block length",
            )));
        };
        *pos += 1;
        if block_len == 0 {
            return Ok(hash);
        }
        let next = pos.saturating_add(usize::from(block_len));
        if next > bytes.len() {
            return Err(VideoError::InvalidConfig(String::from(
                "Truncated GIF data sub-block payload",
            )));
        }
        for &b in &bytes[*pos..next] {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(FNV1A_64_PRIME);
        }
        *pos = next;
    }
}

/// Parses and validates a `GIF89a` byte stream, returning its exact frame count, summed GCE
/// centisecond delays, and distinct encoded frame payload count.
///
/// # Errors
///
/// Returns [`VideoError::InvalidConfig`] if the header, color tables, sub-blocks, or `0x3B`
/// trailer are malformed or truncated.
pub fn inspect_gif89a_bytes(bytes: &[u8]) -> Result<Gif89aTimingSummary, VideoError> {
    if bytes.len() < GIF_LOGICAL_SCREEN_END + 1 {
        return Err(VideoError::InvalidConfig(String::from(
            "GIF stream shorter than logical screen descriptor",
        )));
    }
    if &bytes[..6] != GIF89A_HEADER && &bytes[..6] != GIF87A_HEADER {
        return Err(VideoError::InvalidConfig(String::from(
            "Missing GIF89a header signature",
        )));
    }
    if bytes.last().copied() != Some(GIF_TRAILER) {
        return Err(VideoError::InvalidConfig(String::from(
            "Missing GIF89a 0x3B trailer byte",
        )));
    }
    let width = u16::from_le_bytes([bytes[6], bytes[7]]);
    let height = u16::from_le_bytes([bytes[8], bytes[9]]);
    let packed = bytes[10];
    let mut pos = GIF_LOGICAL_SCREEN_END;
    if (packed & 0x80) != 0 {
        let gct_entries = 1_usize << (usize::from(packed & 0x07) + 1);
        pos = pos.saturating_add(gct_entries * 3);
        if pos > bytes.len() {
            return Err(VideoError::InvalidConfig(String::from(
                "Truncated GIF global color table",
            )));
        }
    }

    let mut frame_count = 0usize;
    let mut pending_delay_cs = 0_u16;
    let mut frame_delays_cs = Vec::new();
    let mut frame_digests = BTreeSet::new();
    let mut has_loop_extension = false;

    while pos < bytes.len() {
        let sentinel = bytes[pos];
        pos += 1;
        match sentinel {
            GIF_TRAILER => break,
            GIF_EXTENSION_INTRODUCER => {
                let Some(&label) = bytes.get(pos) else {
                    return Err(VideoError::InvalidConfig(String::from(
                        "Truncated GIF extension label",
                    )));
                };
                pos += 1;
                if label == GIF_GRAPHIC_CONTROL_LABEL {
                    if pos + 6 > bytes.len() || bytes[pos] != 4 {
                        return Err(VideoError::InvalidConfig(String::from(
                            "Malformed GIF Graphic Control Extension block",
                        )));
                    }
                    pending_delay_cs = u16::from_le_bytes([bytes[pos + 2], bytes[pos + 3]]);
                    pos += 6;
                } else {
                    if label == 0xFF
                        && pos + 12 <= bytes.len()
                        && bytes[pos] == 11
                        && &bytes[pos + 1..pos + 12] == b"NETSCAPE2.0"
                    {
                        has_loop_extension = true;
                    }
                    read_gif_sub_blocks_digest(bytes, &mut pos)?;
                }
            }
            GIF_IMAGE_DESCRIPTOR => {
                if pos + 9 > bytes.len() {
                    return Err(VideoError::InvalidConfig(String::from(
                        "Truncated GIF image descriptor",
                    )));
                }
                let img_packed = bytes[pos + 8];
                pos += 9;
                let mut lct_digest = FNV1A_64_OFFSET;
                if (img_packed & 0x80) != 0 {
                    let lct_entries = 1_usize << (usize::from(img_packed & 0x07) + 1);
                    let lct_end = pos.saturating_add(lct_entries * 3);
                    if lct_end > bytes.len() {
                        return Err(VideoError::InvalidConfig(String::from(
                            "Truncated GIF local color table",
                        )));
                    }
                    for &b in &bytes[pos..lct_end] {
                        lct_digest ^= u64::from(b);
                        lct_digest = lct_digest.wrapping_mul(FNV1A_64_PRIME);
                    }
                    pos = lct_end;
                }
                if pos >= bytes.len() {
                    return Err(VideoError::InvalidConfig(String::from(
                        "Missing LZW minimum code size in GIF frame",
                    )));
                }
                pos += 1;
                let lzw_digest = read_gif_sub_blocks_digest(bytes, &mut pos)?;
                frame_digests.insert(lct_digest.rotate_left(13) ^ lzw_digest);
                frame_count += 1;
                frame_delays_cs.push(core::mem::take(&mut pending_delay_cs));
            }
            other => {
                return Err(VideoError::InvalidConfig(format!(
                    "Unexpected GIF block introducer 0x{other:02X} at byte {}",
                    pos - 1
                )));
            }
        }
    }

    let total_delay_cs: u64 = frame_delays_cs.iter().map(|&d| u64::from(d)).sum();
    Ok(Gif89aTimingSummary {
        width,
        height,
        frame_count,
        frame_delays_cs,
        total_delay_cs,
        distinct_frame_hashes: frame_digests.len(),
        has_loop_extension,
    })
}
