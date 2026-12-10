//! Indexed Seekable `.tona` V3 Container (`TonaBundleIndex` TOC), `TonaBundleReader` & Zero-Extraction Sample Slice Streaming (`Track AN.1`).

#[cfg(not(feature = "std"))]
extern crate std;

use alloc::{collections::BTreeMap, format, string::String, vec, vec::Vec};
#[cfg(any(feature = "pack-archive", not(unix)))]
use std::io::Read as _;

#[cfg(feature = "pack-archive")]
use ruzstd::decoding::StreamingDecoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{TonaWorkspace, compute_sha256_bytes_hex};

/// Magic 6-byte header for seekable `.tona` version 3 project bundles (`b"TONA\0\x03"`).
pub const TONA_BUNDLE_MAGIC_V3: &[u8; 6] = b"TONA\0\x03";

/// RFC 8878 Zstandard frame magic number (`0xFD2FB528` in little-endian: `[0x28, 0xB5, 0x2F, 0xFD]`).
pub const ZSTD_FRAME_MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];

/// Fixed size in bytes of the `.tona` V3 binary file header (`0x00..0x40`).
pub const TONA_BUNDLE_V3_HEADER_SIZE: usize = 64;

/// Maximum decompressed byte length accepted for a single `ZstdText` entry (`16 MiB`).
pub const MAX_BUNDLE_TEXT_BYTES: usize = 16 * 1024 * 1024;

const TONA_BUNDLE_V3_VERSION: u16 = 3;
const INLINE_OVERVIEW_BUCKET_COUNT: usize = 64;
#[cfg(all(
    feature = "pack-archive",
    not(any(target_arch = "wasm32", target_os = "ios"))
))]
const DEFAULT_ZSTD_COMPRESSION_LEVEL: i32 = 3;

/// Compression format applied to an individual chunk in a `.tona` V3 container (`Track AN.1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TonaBundleCompression {
    UncompressedPcm,
    ZstdText,
    LosslessFlac24,
}

/// Single entry in the uncompressed `.tona` V3 Table of Contents (`TOC`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TonaBundleTocEntry {
    pub name: String,
    pub sha256_hex: String,
    pub byte_offset: u64,
    pub byte_len: u64,
    pub compression: TonaBundleCompression,
    pub inline_overview_peaks: Vec<(f32, f32)>,
}

/// Uncompressed fixed-offset Table of Contents (`TOC`) stored immediately after the 64-byte V3 header.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TonaBundleIndex {
    pub entries: Vec<TonaBundleTocEntry>,
    pub root_hash_hex: String,
}

struct RawBundleChunk {
    name: String,
    sha256_hex: String,
    stored_bytes: Vec<u8>,
    compression: TonaBundleCompression,
    inline_overview_peaks: Vec<(f32, f32)>,
}

#[cfg(all(
    feature = "pack-archive",
    not(any(target_arch = "wasm32", target_os = "ios"))
))]
fn compress_text_chunk(raw_utf8: &[u8]) -> Result<Vec<u8>, String> {
    zstd::stream::encode_all(raw_utf8, DEFAULT_ZSTD_COMPRESSION_LEVEL)
        .map_err(|e| format!("Failed to compress ZstdText chunk: {e}"))
}

#[cfg(all(
    feature = "pack-archive",
    any(target_arch = "wasm32", target_os = "ios")
))]
fn compress_text_chunk(raw_utf8: &[u8]) -> Result<Vec<u8>, String> {
    const MAX_ZSTD_BLOCK_SIZE: usize = 128 * 1024;
    let total_len = u32::try_from(raw_utf8.len())
        .map_err(|e| format!("ZstdText chunk exceeds 4 GiB Zstd frame limit: {e}"))?;
    let mut out = Vec::with_capacity(14 + raw_utf8.len());
    out.extend_from_slice(&ZSTD_FRAME_MAGIC);
    // Frame_Header_Descriptor: FCS_Field_Size=2 (4 bytes, bits 7..6 = 0b10), Single_Segment_Flag=1 (bit 5 = 1) -> 0xA0
    out.push(0xA0);
    out.extend_from_slice(&total_len.to_le_bytes());
    if raw_utf8.is_empty() {
        out.extend_from_slice(&[0x01, 0x00, 0x00]);
        return Ok(out);
    }
    let chunks: Vec<&[u8]> = raw_utf8.chunks(MAX_ZSTD_BLOCK_SIZE).collect();
    for (idx, chunk) in chunks.iter().enumerate() {
        let is_last = u32::from(idx + 1 == chunks.len());
        // Block_Header: Last_Block (bit 0) | Block_Type=0 (Raw_Block, bits 2..1) | (Block_Size << 3)
        let block_header = is_last | ((chunk.len() as u32) << 3);
        let bh_bytes = block_header.to_le_bytes();
        out.extend_from_slice(&bh_bytes[..3]);
        out.extend_from_slice(chunk);
    }
    Ok(out)
}

#[cfg(not(feature = "pack-archive"))]
fn compress_text_chunk(raw_utf8: &[u8]) -> Result<Vec<u8>, String> {
    _ = raw_utf8;
    Err(String::from(
        "Zstd `.tona` v3 bundle compression requires the `pack-archive` Cargo feature",
    ))
}

fn decompress_text_chunk(compressed: &[u8]) -> Result<Vec<u8>, String> {
    #[cfg(feature = "pack-archive")]
    {
        let decoder = StreamingDecoder::new(compressed)
            .map_err(|e| format!("Failed to initialize Zstd decoder for ZstdText chunk: {e}"))?;
        let cap_limit = (MAX_BUNDLE_TEXT_BYTES as u64).saturating_add(1);
        let mut out = Vec::new();
        decoder
            .take(cap_limit)
            .read_to_end(&mut out)
            .map_err(|e| format!("Failed to decompress ZstdText chunk: {e}"))?;
        if out.len() > MAX_BUNDLE_TEXT_BYTES {
            return Err(format!(
                "Decompressed ZstdText chunk exceeds maximum allowed size of {MAX_BUNDLE_TEXT_BYTES} bytes"
            ));
        }
        Ok(out)
    }
    #[cfg(not(feature = "pack-archive"))]
    {
        _ = compressed;
        Err(String::from(
            "Zstd `.tona` v3 bundle decompression requires the `pack-archive` Cargo feature",
        ))
    }
}

/// Zero-copy borrowed `.tona` V3 reader and OS `pread` / `FileExt::read_exact_at` streamer (`Track AN.1`).
#[derive(Debug, Clone)]
pub struct TonaBundleReader<'a> {
    pub bytes: &'a [u8],
    pub index: TonaBundleIndex,
}

impl<'a> TonaBundleReader<'a> {
    /// Opens a `.tona` V3 container by parsing only its 64-byte header and TOC (`< 5 ms`, 0 sample unpacking).
    /// # Errors
    /// Returns an error string if the header or TOC is malformed.
    pub fn open(bytes: &'a [u8]) -> Result<Self, String> {
        let index = SeekableTonaBundle::parse_toc_only(bytes)?;
        Ok(Self { bytes, index })
    }

    /// Returns a zero-copy `&'a [u8]` slice of an uncompressed sample entry at `[byte_offset .. byte_offset + len]`.
    /// # Errors
    /// Returns an error string if the entry is not found or the slice exceeds entry/buffer bounds.
    pub fn read_sample_slice(
        &self,
        sample_name_or_hash: &str,
        byte_offset: usize,
        len: usize,
    ) -> Result<&'a [u8], String> {
        let entry = self
            .index
            .entries
            .iter()
            .find(|e| {
                e.name == sample_name_or_hash
                    || e.sha256_hex == sample_name_or_hash
                    || e.name.ends_with(sample_name_or_hash)
            })
            .ok_or_else(|| format!("Entry '{sample_name_or_hash}' not found in .tona V3 TOC"))?;

        let entry_len = usize::try_from(entry.byte_len).map_err(|err| {
            format!("Entry '{sample_name_or_hash}' length overflows usize: {err}")
        })?;
        let slice_end = byte_offset
            .checked_add(len)
            .ok_or_else(|| format!("Slice offset {byte_offset} + {len} overflows usize"))?;
        if slice_end > entry_len {
            return Err(format!(
                "Slice [{byte_offset}..{slice_end}] exceeds entry length ({entry_len})"
            ));
        }
        let base_off = usize::try_from(entry.byte_offset).map_err(|err| {
            format!("Entry '{sample_name_or_hash}' offset overflows usize: {err}")
        })?;
        let abs_start = base_off
            .checked_add(byte_offset)
            .ok_or_else(|| String::from("Bundle absolute start offset overflows usize"))?;
        let abs_end = abs_start
            .checked_add(len)
            .ok_or_else(|| String::from("Bundle absolute end offset overflows usize"))?;
        if abs_end > self.bytes.len() {
            return Err(format!(
                "Slice [{abs_start}..{abs_end}] exceeds buffer length"
            ));
        }
        Ok(&self.bytes[abs_start..abs_end])
    }

    /// Decompresses and returns a UTF-8 `.tona` or `project.json` text entry from the bundle.
    /// # Errors
    /// Returns an error string if the entry is missing, exceeds [`MAX_BUNDLE_TEXT_BYTES`], or fails decompression.
    pub fn read_text_entry(&self, name: &str) -> Result<String, String> {
        let entry = self
            .index
            .entries
            .iter()
            .find(|e| e.name == name || e.name.ends_with(name))
            .ok_or_else(|| format!("Text entry '{name}' not found in .tona V3 TOC"))?;
        let entry_len = usize::try_from(entry.byte_len)
            .map_err(|err| format!("Text entry '{name}' compressed size overflows usize: {err}"))?;
        let raw_slice = self.read_sample_slice(&entry.name, 0, entry_len)?;
        let decoded = match entry.compression {
            TonaBundleCompression::ZstdText => decompress_text_chunk(raw_slice)?,
            TonaBundleCompression::UncompressedPcm | TonaBundleCompression::LosslessFlac24 => {
                if raw_slice.len() > MAX_BUNDLE_TEXT_BYTES {
                    return Err(format!(
                        "Text entry '{name}' exceeds maximum allowed size of {MAX_BUNDLE_TEXT_BYTES} bytes"
                    ));
                }
                raw_slice.to_vec()
            }
        };
        String::from_utf8(decoded).map_err(|e| format!("Invalid UTF-8 in '{name}': {e}"))
    }

    /// Reads an exact byte range `[byte_offset .. byte_offset + len]` from an OS file descriptor (`pread` on Unix).
    /// # Errors
    /// Returns an error string if the positioned file read fails.
    pub fn read_file_slice(
        file: &std::fs::File,
        byte_offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, String> {
        let mut buf = vec![0u8; len];
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileExt as _;
            file.read_exact_at(&mut buf, byte_offset)
                .map_err(|e| format!("pread failed at offset {byte_offset} (len={len}): {e}"))?;
        }
        #[cfg(not(unix))]
        {
            use std::io::{Seek as _, SeekFrom};
            let mut cloned = file
                .try_clone()
                .map_err(|e| format!("Failed to clone file handle: {e}"))?;
            cloned
                .seek(SeekFrom::Start(byte_offset))
                .map_err(|e| format!("Seek failed at {byte_offset}: {e}"))?;
            cloned
                .read_exact(&mut buf)
                .map_err(|e| format!("Read failed at {byte_offset}: {e}"))?;
        }
        Ok(buf)
    }
}

/// Zero-extraction indexed `.tona` V3 container packager and random-access slice reader (`Track AN.1`).
#[derive(Debug, Default, Clone, Copy)]
pub struct SeekableTonaBundle;

/// Magic 4-byte FLAC stream header (`b"fLaC"`).
const FLAC_STREAM_MAGIC: &[u8; 4] = b"fLaC";

#[must_use]
fn sample_chunk_compression(name: &str, bytes: &[u8]) -> TonaBundleCompression {
    let has_flac_ext = name
        .rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("flac"));
    if has_flac_ext || bytes.starts_with(FLAC_STREAM_MAGIC) {
        TonaBundleCompression::LosslessFlac24
    } else {
        TonaBundleCompression::UncompressedPcm
    }
}

impl SeekableTonaBundle {
    /// Packages a [`TonaWorkspace`] and its `samples` into an indexed `.tona` V3 container.
    /// # Errors
    /// Returns an error string if manifest or TOC JSON serialization fails.
    pub fn package_v3(
        workspace: &TonaWorkspace,
        samples: &BTreeMap<String, Vec<u8>>,
    ) -> Result<Vec<u8>, String> {
        Self::package_v3_with_patches(workspace, &BTreeMap::new(), samples)
    }

    /// Packages a [`TonaWorkspace`], optional sidecar `patch_files` (`patches/*.tonarack.json`),
    /// and binary `samples` (including `frozen/*.flac`, tagged [`TonaBundleCompression::LosslessFlac24`])
    /// into an indexed `.tona` V3 container.
    ///
    /// # Errors
    /// Returns an error string if manifest, Zstd text compression, or TOC JSON serialization fails.
    pub fn package_v3_with_patches(
        workspace: &TonaWorkspace,
        patch_files: &BTreeMap<String, String>,
        samples: &BTreeMap<String, Vec<u8>>,
    ) -> Result<Vec<u8>, String> {
        let mut raw_chunks: Vec<RawBundleChunk> = Vec::new();
        let manifest_bytes = serde_json::to_vec(&workspace.manifest)
            .map_err(|e| format!("Failed to serialize project.json for .tona V3: {e}"))?;
        let mut text_sources: Vec<(String, &[u8])> =
            Vec::with_capacity(2 + workspace.track_sources.len() + patch_files.len());
        text_sources.push((
            String::from("main.tona"),
            workspace.master_source.as_bytes(),
        ));

        for (track_id, track_src) in &workspace.track_sources {
            let rel_path = workspace
                .manifest
                .tracks
                .iter()
                .find(|t| &t.id == track_id)
                .map_or_else(
                    || format!("tracks/{track_id}.tona"),
                    |t| t.source_file.clone(),
                );
            text_sources.push((rel_path, track_src.as_bytes()));
        }
        for (patch_path, patch_json) in patch_files {
            text_sources.push((patch_path.clone(), patch_json.as_bytes()));
        }
        text_sources.push((String::from("project.json"), &manifest_bytes));

        for (name, text_bytes) in text_sources {
            let stored_bytes = compress_text_chunk(text_bytes)?;
            raw_chunks.push(RawBundleChunk {
                name,
                sha256_hex: compute_sha256_bytes_hex(text_bytes),
                stored_bytes,
                compression: TonaBundleCompression::ZstdText,
                inline_overview_peaks: Vec::new(),
            });
        }

        for (sample_name, sample_bytes) in samples {
            let overview =
                compute_inline_overview_peaks(sample_bytes, INLINE_OVERVIEW_BUCKET_COUNT);
            let compression = sample_chunk_compression(sample_name, sample_bytes);
            raw_chunks.push(RawBundleChunk {
                name: sample_name.clone(),
                sha256_hex: compute_sha256_bytes_hex(sample_bytes),
                stored_bytes: sample_bytes.clone(),
                compression,
                inline_overview_peaks: overview,
            });
        }

        let mut root_hasher = Sha256::new();
        let mut rel_entries: Vec<(TonaBundleTocEntry, u64)> = Vec::with_capacity(raw_chunks.len());
        let mut running_rel_offset: u64 = 0;

        for chunk in &raw_chunks {
            root_hasher.update(chunk.name.as_bytes());
            root_hasher.update(b":");
            root_hasher.update(chunk.sha256_hex.as_bytes());
            root_hasher.update(b";");
            let byte_len = chunk.stored_bytes.len() as u64;
            rel_entries.push((
                TonaBundleTocEntry {
                    name: chunk.name.clone(),
                    sha256_hex: chunk.sha256_hex.clone(),
                    byte_offset: running_rel_offset,
                    byte_len,
                    compression: chunk.compression,
                    inline_overview_peaks: chunk.inline_overview_peaks.clone(),
                },
                running_rel_offset,
            ));
            running_rel_offset = running_rel_offset.saturating_add(byte_len);
        }

        let root_digest = root_hasher.finalize();
        let mut root_hash_bytes = [0u8; 32];
        root_hash_bytes.copy_from_slice(&root_digest);
        let root_hash_hex = compute_sha256_bytes_hex(&root_hash_bytes);

        let toc_offset = TONA_BUNDLE_V3_HEADER_SIZE as u64;
        let mut index = TonaBundleIndex {
            entries: rel_entries.iter().map(|(e, _)| e.clone()).collect(),
            root_hash_hex,
        };

        let mut toc_bytes = serde_json::to_vec(&index)
            .map_err(|e| format!("Failed to serialize initial TonaBundleIndex: {e}"))?;
        for _ in 0..4 {
            let payload_start = toc_offset.saturating_add(toc_bytes.len() as u64);
            for (entry, (_, rel_off)) in index.entries.iter_mut().zip(rel_entries.iter()) {
                entry.byte_offset = payload_start.saturating_add(*rel_off);
            }
            let next_toc = serde_json::to_vec(&index)
                .map_err(|e| format!("Failed to serialize TonaBundleIndex: {e}"))?;
            if next_toc.len() == toc_bytes.len() {
                toc_bytes = next_toc;
                break;
            }
            toc_bytes = next_toc;
        }

        let toc_len = toc_bytes.len() as u64;
        let payload_start = toc_offset.saturating_add(toc_len);
        for (entry, (_, rel_off)) in index.entries.iter_mut().zip(rel_entries.iter()) {
            entry.byte_offset = payload_start.saturating_add(*rel_off);
        }
        let mut final_toc_bytes = serde_json::to_vec(&index)
            .map_err(|e| format!("Failed to serialize final TonaBundleIndex: {e}"))?;
        while (final_toc_bytes.len() as u64) < toc_len {
            final_toc_bytes.push(b' ');
        }
        let final_toc_len = final_toc_bytes.len() as u64;

        let total_size =
            TONA_BUNDLE_V3_HEADER_SIZE + final_toc_bytes.len() + (running_rel_offset as usize);
        let mut out = Vec::with_capacity(total_size);

        let mut header = [0u8; TONA_BUNDLE_V3_HEADER_SIZE];
        header[0..6].copy_from_slice(TONA_BUNDLE_MAGIC_V3);
        header[6..8].copy_from_slice(&TONA_BUNDLE_V3_VERSION.to_le_bytes());
        header[8..16].copy_from_slice(&toc_offset.to_le_bytes());
        header[16..24].copy_from_slice(&final_toc_len.to_le_bytes());
        header[24..56].copy_from_slice(&root_hash_bytes);

        out.extend_from_slice(&header);
        out.extend_from_slice(&final_toc_bytes);
        for chunk in raw_chunks {
            out.extend_from_slice(&chunk.stored_bytes);
        }
        Ok(out)
    }

    /// Reads ONLY the 64-byte header and uncompressed JSON TOC without touching sample payloads.
    /// # Errors
    /// Returns an error string if the header magic, version, or TOC JSON is invalid.
    pub fn parse_toc_only(bundle_bytes: &[u8]) -> Result<TonaBundleIndex, String> {
        if bundle_bytes.len() < TONA_BUNDLE_V3_HEADER_SIZE {
            return Err(format!(
                "Buffer too short for .tona V3 header ({})",
                bundle_bytes.len()
            ));
        }
        if &bundle_bytes[0..6] != TONA_BUNDLE_MAGIC_V3 {
            return Err(String::from("Invalid .tona V3 magic header"));
        }
        let version = u16::from_le_bytes([bundle_bytes[6], bundle_bytes[7]]);
        if version != TONA_BUNDLE_V3_VERSION {
            return Err(format!("Unsupported .tona container version: {version}"));
        }
        let mut offset_buf = [0u8; 8];
        offset_buf.copy_from_slice(&bundle_bytes[8..16]);
        let toc_offset = u64::from_le_bytes(offset_buf) as usize;

        let mut len_buf = [0u8; 8];
        len_buf.copy_from_slice(&bundle_bytes[16..24]);
        let toc_len = u64::from_le_bytes(len_buf) as usize;

        let toc_end = toc_offset.saturating_add(toc_len);
        if toc_offset < TONA_BUNDLE_V3_HEADER_SIZE || toc_end > bundle_bytes.len() {
            return Err(format!(
                "Invalid .tona V3 TOC bounds: {toc_offset}..{toc_end}"
            ));
        }
        serde_json::from_slice(&bundle_bytes[toc_offset..toc_end])
            .map_err(|e| format!("Corrupt .tona V3 TOC JSON: {e}"))
    }

    /// Slices `bundle_bytes[entry_start + slice_offset .. entry_start + slice_offset + slice_len]` in $O(1)$.
    /// # Errors
    /// Returns an error string if the entry is not found or the requested byte range is out of bounds.
    pub fn read_sample_slice(
        bundle_bytes: &[u8],
        entry_name_or_hash: &str,
        slice_offset: usize,
        slice_len: usize,
    ) -> Result<Vec<u8>, String> {
        let reader = TonaBundleReader::open(bundle_bytes)?;
        Ok(reader
            .read_sample_slice(entry_name_or_hash, slice_offset, slice_len)?
            .to_vec())
    }
}

fn compute_inline_overview_peaks(sample_bytes: &[u8], bucket_count: usize) -> Vec<(f32, f32)> {
    if sample_bytes.is_empty() || bucket_count == 0 {
        return Vec::new();
    }
    let num_buckets = bucket_count.min(sample_bytes.len());
    let chunk_size = (sample_bytes.len() / num_buckets).max(1);
    let mut peaks = Vec::with_capacity(num_buckets);
    for bucket_idx in 0..num_buckets {
        let start = bucket_idx * chunk_size;
        let end = if bucket_idx + 1 == num_buckets {
            sample_bytes.len()
        } else {
            (start + chunk_size).min(sample_bytes.len())
        };
        let slice = &sample_bytes[start..end];
        let mut min_v = 1.0_f32;
        let mut max_v = -1.0_f32;
        for &b in slice.iter().step_by(4.max(slice.len() / 64).max(1)) {
            let norm = (f32::from(b) - 128.0) / 128.0;
            min_v = min_v.min(norm);
            max_v = max_v.max(norm);
        }
        peaks.push((min_v, max_v));
    }
    peaks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_seekable_tona_bundle_toc_header_and_zero_extraction_slice_read() {
        let mut ws = TonaWorkspace::new_starter("Mobile Stream V3", 128.0);
        ws.upsert_track(
            "01_drums",
            "Drums",
            "#00E5FF",
            r#"let kick = DrumMachine { type: #kick }
kick.four();
kick > out;
"#,
        );
        ws.upsert_track(
            "02_bass",
            "Bass",
            "#7C4DFF",
            r#"let sub = PolySynth { waveform: #saw, cutoff: 420.hz }
sub > out;
"#,
        );

        let sample_size = 1_048_576_usize;
        let sample_blob: Vec<u8> = (0..sample_size)
            .map(|i| ((i.wrapping_mul(131).wrapping_add(17)) & 0xFF) as u8)
            .collect();
        let expected_sample_sha = compute_sha256_bytes_hex(&sample_blob);

        let mut samples = BTreeMap::new();
        samples.insert(
            String::from("samples/vocal_take_24bit.pcm"),
            sample_blob.clone(),
        );

        let bundle_bytes = SeekableTonaBundle::package_v3(&ws, &samples).expect("Package .tona V3");
        assert!(bundle_bytes.len() > sample_size + TONA_BUNDLE_V3_HEADER_SIZE);
        assert_eq!(&bundle_bytes[0..6], TONA_BUNDLE_MAGIC_V3);

        let mut len_buf = [0u8; 8];
        len_buf.copy_from_slice(&bundle_bytes[16..24]);
        let toc_len = u64::from_le_bytes(len_buf) as usize;
        let header_and_toc_only = &bundle_bytes[..TONA_BUNDLE_V3_HEADER_SIZE + toc_len];
        assert!(header_and_toc_only.len() < 4_096);

        let toc = SeekableTonaBundle::parse_toc_only(header_and_toc_only).expect("Parse TOC only");
        assert_eq!(toc.entries.len(), 5);
        let sample_entry = toc
            .entries
            .iter()
            .find(|e| e.name == "samples/vocal_take_24bit.pcm")
            .expect("Sample entry");
        assert_eq!(sample_entry.sha256_hex, expected_sample_sha);

        let reader = TonaBundleReader::open(&bundle_bytes).expect("Open TonaBundleReader");
        let main_raw_zstd = reader
            .read_sample_slice("main.tona", 0, 4)
            .expect("Read first 4 bytes of compressed main.tona");
        assert_eq!(
            main_raw_zstd, &ZSTD_FRAME_MAGIC,
            "ZstdText chunk must start with RFC 8878 Zstandard frame magic 0xFD2FB528"
        );
        #[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
        {
            let main_entry = toc
                .entries
                .iter()
                .find(|e| e.name == "main.tona")
                .expect("main.tona entry");
            let full_zstd_slice = reader
                .read_sample_slice("main.tona", 0, main_entry.byte_len as usize)
                .expect("Full main.tona Zstd slice");
            let decoded_by_libzstd = zstd::stream::decode_all(full_zstd_slice)
                .expect("Compliant libzstd decoder must decode ZstdText chunk");
            assert_eq!(decoded_by_libzstd, ws.master_source.as_bytes());
        }
        assert_eq!(
            reader
                .read_text_entry("main.tona")
                .expect("Decompress main.tona"),
            ws.master_source
        );

        let slice_offset = 65_536_usize;
        let slice_len = 4_096_usize;
        let zero_copy_slice = reader
            .read_sample_slice("samples/vocal_take_24bit.pcm", slice_offset, slice_len)
            .expect("Zero-copy slice by name");
        assert_eq!(
            zero_copy_slice,
            &sample_blob[slice_offset..slice_offset + slice_len]
        );

        let slice_by_hash = SeekableTonaBundle::read_sample_slice(
            &bundle_bytes,
            &expected_sample_sha,
            slice_offset,
            slice_len,
        )
        .expect("Slice by sha256_hex");
        assert_eq!(slice_by_hash.as_slice(), zero_copy_slice);
    }
}
