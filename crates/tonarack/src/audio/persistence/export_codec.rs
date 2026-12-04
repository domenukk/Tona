//! Codec extension/MIME normalization, in-memory offline rendering, and stems `.zip` packaging.

use std::io::{Cursor, Seek, Write};

use audio_engine::{
    io::{AudioIoError, AudioSeek, AudioWrite, ExportFormat, ExportOptions, SeekFrom},
    offline_renderer::OfflineRenderContext,
};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use super::save::sanitize_download_stem;

/// Canonical audio file extensions matching [`ExportFormat`].
pub const EXT_WAV: &str = "wav";
pub const EXT_FLAC: &str = "flac";
pub const EXT_OGG: &str = "ogg";
pub const EXT_MP3: &str = "mp3";
pub const EXT_AIFF: &str = "aiff";
pub const EXT_AIF: &str = "aif";
pub const EXT_AAC: &str = "aac";
pub const EXT_ZIP: &str = "zip";

/// Canonical MIME types for offline audio and stems archive downloads.
pub const MIME_WAV: &str = "audio/wav";
pub const MIME_FLAC: &str = "audio/flac";
pub const MIME_OGG: &str = "audio/ogg";
pub const MIME_MP3: &str = "audio/mpeg";
pub const MIME_AIFF: &str = "audio/aiff";
pub const MIME_AAC: &str = "audio/aac";
pub const MIME_ZIP: &str = "application/zip";

const KNOWN_AUDIO_EXTENSIONS: [&str; 7] = [
    EXT_WAV, EXT_FLAC, EXT_OGG, EXT_MP3, EXT_AIFF, EXT_AIF, EXT_AAC,
];

/// Adapter allowing `audio_engine` offline encoders to write into a borrowed `Cursor<Vec<u8>>`.
struct SharedCursorWriter<'a>(&'a mut Cursor<Vec<u8>>);

impl AudioWrite for SharedCursorWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> Result<usize, AudioIoError> {
        self.0.write(buf).map_err(AudioIoError::Io)
    }

    fn flush(&mut self) -> Result<(), AudioIoError> {
        self.0.flush().map_err(AudioIoError::Io)
    }
}

impl AudioSeek for SharedCursorWriter<'_> {
    fn seek(&mut self, pos: SeekFrom) -> Result<u64, AudioIoError> {
        let std_pos = match pos {
            SeekFrom::Start(offset) => std::io::SeekFrom::Start(offset),
            SeekFrom::End(offset) => std::io::SeekFrom::End(offset),
            SeekFrom::Current(offset) => std::io::SeekFrom::Current(offset),
        };
        self.0.seek(std_pos).map_err(AudioIoError::Io)
    }
}

/// Returns the canonical lowercase file extension for `format`.
#[must_use]
pub const fn export_format_extension(format: ExportFormat) -> &'static str {
    match format {
        ExportFormat::Wav => EXT_WAV,
        ExportFormat::Flac => EXT_FLAC,
        ExportFormat::Ogg => EXT_OGG,
        ExportFormat::Mp3 => EXT_MP3,
        ExportFormat::Aiff => EXT_AIFF,
        ExportFormat::Aac => EXT_AAC,
    }
}

/// Returns the canonical MIME type for `format`.
#[must_use]
pub const fn export_format_mime(format: ExportFormat) -> &'static str {
    match format {
        ExportFormat::Wav => MIME_WAV,
        ExportFormat::Flac => MIME_FLAC,
        ExportFormat::Ogg => MIME_OGG,
        ExportFormat::Mp3 => MIME_MP3,
        ExportFormat::Aiff => MIME_AIFF,
        ExportFormat::Aac => MIME_AAC,
    }
}

/// Normalizes `raw_path` so its extension and returned MIME type strictly match `format`.
///
/// Any conflicting audio extension (`.wav`, `.flac`, `.ogg`, `.mp3`, `.aiff`, `.aif`, `.aac`)
/// is replaced with `export_format_extension(format)`.
#[must_use]
pub fn normalize_export_filename_and_mime(
    raw_path: &str,
    default_stem: &str,
    format: ExportFormat,
) -> (String, &'static str) {
    let ext = export_format_extension(format);
    let mime = export_format_mime(format);
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return (format!("{default_stem}.{ext}"), mime);
    }

    let last_sep = trimmed.rfind(['/', '\\']);
    let stem_base = if let Some(dot_idx) = trimmed.rfind('.')
        && last_sep.is_none_or(|sep| dot_idx > sep)
    {
        let existing_ext = &trimmed[dot_idx + 1..];
        let is_known_audio = KNOWN_AUDIO_EXTENSIONS
            .iter()
            .any(|known| existing_ext.eq_ignore_ascii_case(known));
        if is_known_audio {
            &trimmed[..dot_idx]
        } else {
            trimmed
        }
    } else {
        trimmed
    };

    let clean_base = if stem_base.trim().is_empty() {
        default_stem
    } else {
        stem_base
    };
    (format!("{clean_base}.{ext}"), mime)
}

/// Normalizes a stems archive path or directory label into a safe `<stem>.zip` filename.
#[must_use]
pub fn normalize_stems_zip_filename(raw_dir_or_name: &str, default_stem: &str) -> String {
    let trimmed = raw_dir_or_name.trim().trim_end_matches(['/', '\\']);
    let leaf = trimmed.rsplit(['/', '\\']).next().map_or("", str::trim);
    let without_zip = if leaf.len() > EXT_ZIP.len() + 1
        && leaf[leaf.len() - (EXT_ZIP.len() + 1)..].eq_ignore_ascii_case(&format!(".{EXT_ZIP}"))
    {
        &leaf[..leaf.len() - (EXT_ZIP.len() + 1)]
    } else {
        leaf
    };
    let stem = if without_zip.is_empty() {
        sanitize_download_stem(default_stem)
    } else {
        sanitize_download_stem(without_zip)
    };
    format!("{stem}.{EXT_ZIP}")
}

/// Renders offline audio into an in-memory byte buffer using `audio_engine`'s full encoder
/// pipeline (honoring `format`, `bit_depth`, `dither_type`, `sample_rate`, and `tail_length_seconds`).
///
/// # Errors
/// Returns [`AudioIoError`] if encoding fails or the requested codec is unsupported on this target.
pub fn render_offline_to_bytes<F: FnMut(f32)>(
    renderer: &mut OfflineRenderContext,
    duration_secs: f64,
    options: ExportOptions,
    on_progress: F,
) -> Result<Vec<u8>, AudioIoError> {
    let mut cursor = Cursor::new(Vec::new());
    renderer.render_to_writer_with_progress(
        SharedCursorWriter(&mut cursor),
        duration_secs,
        options,
        on_progress,
    )?;
    Ok(cursor.into_inner())
}

/// Packs rendered stem files into an in-memory `.zip` archive.
///
/// Uses `Stored` for pre-compressed codecs (`FLAC`/`OGG`/`MP3`/`AAC`) and `Deflated` for
/// uncompressed PCM (`WAV`/`AIFF`).
///
/// # Errors
/// Returns an error string if writing any archive entry or finalizing the ZIP fails.
pub fn pack_stems_zip_archive(
    stems: &[(String, Vec<u8>)],
    format: ExportFormat,
) -> Result<Vec<u8>, String> {
    let method = match format {
        ExportFormat::Flac | ExportFormat::Ogg | ExportFormat::Mp3 | ExportFormat::Aac => {
            CompressionMethod::Stored
        }
        ExportFormat::Wav | ExportFormat::Aiff => CompressionMethod::Deflated,
    };
    let file_opts = SimpleFileOptions::default().compression_method(method);
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in stems {
        writer
            .start_file(name, file_opts)
            .map_err(|err| format!("Failed starting ZIP entry '{name}': {err}"))?;
        writer
            .write_all(bytes)
            .map_err(|err| format!("Failed writing ZIP entry '{name}': {err}"))?;
    }
    let cursor = writer
        .finish()
        .map_err(|err| format!("Failed finalizing stems ZIP archive: {err}"))?;
    Ok(cursor.into_inner())
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use audio_engine::io::{BitDepth, DitherType};

    use super::*;

    #[test]
    fn normalize_export_filename_and_mime_aligns_extension_and_mime() {
        assert_eq!(
            normalize_export_filename_and_mime("tona_export.mp3", "tona_export", ExportFormat::Wav),
            ("tona_export.wav".to_string(), MIME_WAV)
        );
        assert_eq!(
            normalize_export_filename_and_mime("track.FLAC", "tona_export", ExportFormat::Wav),
            ("track.wav".to_string(), MIME_WAV)
        );
        assert_eq!(
            normalize_export_filename_and_mime("dir/mix.wav", "tona_export", ExportFormat::Flac),
            ("dir/mix.flac".to_string(), MIME_FLAC)
        );
        assert_eq!(
            normalize_export_filename_and_mime("my_song", "tona_export", ExportFormat::Ogg),
            ("my_song.ogg".to_string(), MIME_OGG)
        );
        assert_eq!(
            normalize_export_filename_and_mime("   ", "tona_export", ExportFormat::Wav),
            ("tona_export.wav".to_string(), MIME_WAV)
        );
    }

    #[test]
    fn normalize_stems_zip_filename_sanitizes_and_ensures_zip_ext() {
        assert_eq!(
            normalize_stems_zip_filename("tona_stems", "tona_stems"),
            "tona_stems.zip"
        );
        assert_eq!(
            normalize_stems_zip_filename("/tmp/My Cool Patch.ZIP", "tona_stems"),
            "My_Cool_Patch.zip"
        );
        assert_eq!(
            normalize_stems_zip_filename("  ", "Bass Face"),
            "Bass_Face.zip"
        );
    }

    #[test]
    fn render_offline_to_bytes_honors_wav_bit_depths_flac_and_ogg() {
        for (bit_depth, expected_fmt_tag, expected_bits) in [
            (BitDepth::Pcm16, 1u16, 16u16),
            (BitDepth::Pcm24, 1u16, 24u16),
            (BitDepth::Float32, 3u16, 32u16),
        ] {
            let mut renderer = OfflineRenderContext::new(48_000.0, 2);
            let options = ExportOptions {
                format: ExportFormat::Wav,
                bit_depth,
                dither_type: DitherType::Tpdf,
                tail_length_seconds: 0.0,
                start_seconds: 0.0,
                sample_rate: Some(48_000),
            };
            let bytes = render_offline_to_bytes(&mut renderer, 0.05, options, |_| {})
                .expect("WAV render must succeed");
            assert!(
                bytes.len() > 44,
                "WAV output must include header and frames"
            );
            assert_eq!(&bytes[0..4], b"RIFF");
            assert_eq!(&bytes[8..12], b"WAVE");
            let fmt_tag = u16::from_le_bytes([bytes[20], bytes[21]]);
            let bits = u16::from_le_bytes([bytes[34], bytes[35]]);
            assert_eq!(
                fmt_tag, expected_fmt_tag,
                "WAV format tag mismatch for {bit_depth:?}"
            );
            assert_eq!(
                bits, expected_bits,
                "WAV bits_per_sample mismatch for {bit_depth:?}"
            );
        }

        let mut flac_renderer = OfflineRenderContext::new(48_000.0, 2);
        let flac_bytes = render_offline_to_bytes(
            &mut flac_renderer,
            0.05,
            ExportOptions {
                format: ExportFormat::Flac,
                bit_depth: BitDepth::Pcm24,
                dither_type: DitherType::Tpdf,
                tail_length_seconds: 0.0,
                start_seconds: 0.0,
                sample_rate: Some(48_000),
            },
            |_| {},
        )
        .expect("FLAC render must succeed");
        assert!(
            flac_bytes.starts_with(b"fLaC"),
            "FLAC output must start with fLaC"
        );

        let mut ogg_renderer = OfflineRenderContext::new(48_000.0, 2);
        let ogg_bytes = render_offline_to_bytes(
            &mut ogg_renderer,
            0.05,
            ExportOptions {
                format: ExportFormat::Ogg,
                bit_depth: BitDepth::Pcm16,
                dither_type: DitherType::Tpdf,
                tail_length_seconds: 0.0,
                start_seconds: 0.0,
                sample_rate: Some(48_000),
            },
            |_| {},
        )
        .expect("OGG render must succeed");
        assert!(
            ogg_bytes.starts_with(b"OggS"),
            "OGG output must start with OggS"
        );
    }

    #[test]
    fn pack_stems_zip_archive_roundtrips_all_entries() {
        let stems = vec![
            ("stem_0.wav".to_string(), b"RIFF_STEM_0".to_vec()),
            ("stem_1.wav".to_string(), b"RIFF_STEM_1_LONGER".to_vec()),
        ];
        let zip_bytes =
            pack_stems_zip_archive(&stems, ExportFormat::Wav).expect("ZIP packing must succeed");
        let mut archive =
            zip::ZipArchive::new(Cursor::new(zip_bytes)).expect("ZIP archive must open");
        assert_eq!(archive.len(), 2);
        for (expected_name, expected_data) in &stems {
            let mut entry = archive.by_name(expected_name).expect("entry must exist");
            let mut actual = Vec::new();
            let read_len = entry
                .read_to_end(&mut actual)
                .expect("entry bytes must read");
            assert_eq!(read_len, expected_data.len());
            assert_eq!(&actual, expected_data);
        }
    }
}
