//! Pure-Rust H.264 Baseline `I_PCM` MP4 container writer and constant-RAM RAII `Mp4AudioSpool`.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufReader, BufWriter, Read, Seek, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use crate::pipeline::{RenderedVideoFrame, VideoError, VideoRenderConfig};

/// Minimum audio sample rate (Hz) accepted when spooling stereo PCM for MP4 muxing.
pub(super) const MIN_MP4_AUDIO_SAMPLE_RATE_HZ: u32 = 8_000;

/// Buffered writer capacity for [`Mp4AudioSpool`] (`64 KiB` constant RAM).
const AUDIO_SPOOL_BUF_BYTES: usize = 64 * 1024;

/// Stereo frames encoded per stack-buffer write in [`Mp4AudioSpool::push_stereo_chunk`].
const AUDIO_SPOOL_STACK_FRAMES: usize = 256;

/// Interleaved stereo channel count (`2`).
const STEREO_CHANNELS: usize = 2;

/// Bytes per IEEE-754 `f32` PCM sample (`4`).
const F32_SAMPLE_BYTES: usize = core::mem::size_of::<f32>();

/// Bytes per interleaved stereo `f32le` frame (`8`).
const STEREO_FRAME_BYTES: usize = STEREO_CHANNELS * F32_SAMPLE_BYTES;

/// Maximum `create_new` attempts before failing unique spool allocation.
const MAX_UNIQUE_SPOOL_ATTEMPTS: u32 = 1_024;

/// Fallback basename when a target path carries no file name component.
const DEFAULT_VIDEO_BASENAME: &str = "video";

/// File extension suffix used for collision-free raw stereo PCM spools.
const AUDIO_SPOOL_SUFFIX: &str = "f32le";

/// File extension suffix used for collision-free muxed MP4 staging files.
const MUX_TMP_SUFFIX: &str = "mux.mp4";

/// Clamp bounds for normalized floating-point audio samples.
const PCM_CLAMP_MIN: f32 = -1.0;
const PCM_CLAMP_MAX: f32 = 1.0;

/// MP4 container and video track timescale (`60_000` ticks/s).
const MP4_TIMESCALE: u32 = 60_000;
const MP4_MINOR_VERSION: u32 = 512;
const MP4_VIDEO_TRACK_ID: u32 = 1;
const MP4_AUDIO_TRACK_ID: u32 = 2;
const PURE_RUST_AAC_BITRATE_BPS: u32 = 256_000;
const PCM16_POSITIVE_SCALE: f32 = 32_767.0;
const PCM16_MIN_F32: f32 = -32_768.0;
const PCM16_MAX_F32: f32 = 32_767.0;
const ISO_BMFF_ATOM_HEADER_BYTES: u64 = 8;
const ISO_BMFF_EXT_SIZE_HEADER_BYTES: u64 = 16;
const ISO_BMFF_STSD_PREFIX_BYTES: u64 = 8;
const ISO_BMFF_MP4A_PREFIX_BYTES: u64 = 28;
/// Buggy 3-byte `SLConfigDescriptor` written by `mp4 0.14.0` (`write_desc(0x06, 0)` + `0x00`).
const BUGGY_MP4_SL_CONFIG_DESCRIPTOR: [u8; 3] = [0x06, 0x00, 0x00];
/// ISO/IEC 14496-1 compliant `SLConfigDescriptor` for MP4 files (`tag=0x06, len=1, predefined=2`).
const VALID_MP4_SL_CONFIG_DESCRIPTOR: [u8; 3] = [0x06, 0x01, 0x02];
const H264_MACROBLOCK_DIM: u32 = 16;
const H264_MACROBLOCK_LUMA: usize = 16;
const H264_MACROBLOCK_CHROMA: usize = 8;
const H264_BASELINE_PROFILE_IDC: u32 = 66;
const H264_BASELINE_CONSTRAINTS: u32 = 0xC0;
const H264_LEVEL_5_1_IDC: u32 = 51;
const H264_IPCM_MB_TYPE: u32 = 25;
const H264_I_SLICE_TYPE: u32 = 7;
const H264_SPS_NAL_HEADER: u8 = 0x67;
const H264_PPS_NAL_HEADER: u8 = 0x68;
const H264_IDR_NAL_HEADER: u8 = 0x65;
const H264_EMULATION_PREVENTION_BYTE: u8 = 0x03;

static NEXT_MP4_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Opens a new collision-free file with `O_EXCL` (`create_new(true)`) beside `target_path`.
fn create_exclusive_temp_file(target_path: &Path, suffix: &str) -> io::Result<(File, PathBuf)> {
    let parent = target_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let base_name = target_path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_VIDEO_BASENAME);
    let pid = std::process::id();
    for _ in 0..MAX_UNIQUE_SPOOL_ATTEMPTS {
        let seq = NEXT_MP4_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{base_name}.{pid}.{seq}.{suffix}"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((file, candidate)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!("exhausted unique temporary filenames for suffix '{suffix}'"),
    ))
}

/// Collision-free (`O_EXCL`), constant-RAM RAII disk spool for interleaved stereo `f32le` audio
/// muxed into `.mp4` containers on [`super::VideoFileExporter::finish`].
///
/// Closes its [`BufWriter<File>`] handle strictly before unlinking the backing file in [`Drop`]
/// so Windows and POSIX filesystems alike clean up reliably on normal completion and early errors.
#[derive(Debug)]
pub struct Mp4AudioSpool {
    writer: Option<BufWriter<File>>,
    path: PathBuf,
    sample_rate: u32,
    frames_written: u64,
}

impl Mp4AudioSpool {
    /// Creates a collision-free (`O_EXCL`) hidden `.f32le` audio spool file beside `target_path`.
    ///
    /// # Errors
    /// Returns [`io::Error`] if the parent directory is not writable or name allocation fails.
    pub fn create_unique_for(target_path: &Path, sample_rate: u32) -> io::Result<Self> {
        let (file, path) = create_exclusive_temp_file(target_path, AUDIO_SPOOL_SUFFIX)?;
        Ok(Self {
            writer: Some(BufWriter::with_capacity(AUDIO_SPOOL_BUF_BYTES, file)),
            path,
            sample_rate: sample_rate.max(MIN_MP4_AUDIO_SAMPLE_RATE_HZ),
            frames_written: 0,
        })
    }

    /// Path of the active `.f32le` spool file on disk.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Output audio sample rate in Hz recorded for this spool.
    #[must_use]
    pub const fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Total stereo frames streamed into this spool so far.
    #[must_use]
    pub const fn frames_written(&self) -> u64 {
        self.frames_written
    }

    /// Appends a planar stereo chunk as clamped little-endian `f32le` frames using a fixed stack
    /// buffer (zero heap allocations).
    ///
    /// # Errors
    /// Returns [`io::Error`] if the spool has already been closed or writing fails.
    pub fn push_stereo_chunk(&mut self, left: &[f32], right: &[f32]) -> io::Result<()> {
        let total = left.len().min(right.len());
        if total == 0 {
            return Ok(());
        }
        let writer = self
            .writer
            .as_mut()
            .ok_or_else(|| io::Error::other("MP4 audio spool already closed"))?;

        let mut stack_buf = [0_u8; AUDIO_SPOOL_STACK_FRAMES * STEREO_FRAME_BYTES];
        let mut offset = 0_usize;
        while offset < total {
            let step = (total - offset).min(AUDIO_SPOOL_STACK_FRAMES);
            for i in 0..step {
                let l = clamp_finite_pcm(left[offset + i]);
                let r = clamp_finite_pcm(right[offset + i]);
                let base = i * STEREO_FRAME_BYTES;
                stack_buf[base..base + F32_SAMPLE_BYTES].copy_from_slice(&l.to_le_bytes());
                stack_buf[base + F32_SAMPLE_BYTES..base + STEREO_FRAME_BYTES]
                    .copy_from_slice(&r.to_le_bytes());
            }
            writer.write_all(&stack_buf[..step * STEREO_FRAME_BYTES])?;
            offset += step;
        }
        self.frames_written = self.frames_written.saturating_add(total as u64);
        Ok(())
    }

    /// Flushes and closes the open file handle prior to external reading, retaining `self.path`
    /// so [`Drop`] still unlinks the temporary `.f32le` file when this struct goes out of scope.
    pub(super) fn flush_and_close(&mut self) -> io::Result<()> {
        if let Some(mut writer) = self.writer.take() {
            writer.flush()?;
        }
        Ok(())
    }
}

impl Drop for Mp4AudioSpool {
    fn drop(&mut self) {
        // Close the file handle strictly before unlinking for Windows file-lock compatibility.
        self.writer = None;
        if self.path.as_os_str().is_empty() {
            return;
        }
        let path = std::mem::take(&mut self.path);
        if let Err(err) = fs::remove_file(&path)
            && err.kind() != io::ErrorKind::NotFound
        {
            std::eprintln!(
                "[tona_video] Warning: could not remove temp audio spool {}: {err}",
                path.display()
            );
        }
    }
}

/// RAII guard for a collision-free temporary `.mux.mp4` file created via `O_EXCL`.
struct TempMuxFileGuard {
    path: PathBuf,
}

impl TempMuxFileGuard {
    fn create_unique_for(target_path: &Path) -> io::Result<Self> {
        // Reserve the unique path via `O_EXCL` and close the handle at block exit for Windows.
        let path = {
            let (_reserved, candidate) = create_exclusive_temp_file(target_path, MUX_TMP_SUFFIX)?;
            candidate
        };
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn commit_rename(mut self, target_path: &Path) -> io::Result<()> {
        fs::rename(&self.path, target_path)?;
        self.path.clear();
        Ok(())
    }
}

impl Drop for TempMuxFileGuard {
    fn drop(&mut self) {
        if self.path.as_os_str().is_empty() {
            return;
        }
        let path = std::mem::take(&mut self.path);
        if let Err(err) = fs::remove_file(&path)
            && err.kind() != io::ErrorKind::NotFound
        {
            std::eprintln!(
                "[tona_video] Warning: could not remove temp mux file {}: {err}",
                path.display()
            );
        }
    }
}

#[inline]
const fn clamp_finite_pcm(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(PCM_CLAMP_MIN, PCM_CLAMP_MAX)
    } else {
        0.0
    }
}

fn mp4_sample_freq_index(sample_rate: u32) -> Result<mp4::SampleFreqIndex, VideoError> {
    match sample_rate {
        96_000 => Ok(mp4::SampleFreqIndex::Freq96000),
        88_200 => Ok(mp4::SampleFreqIndex::Freq88200),
        64_000 => Ok(mp4::SampleFreqIndex::Freq64000),
        48_000 => Ok(mp4::SampleFreqIndex::Freq48000),
        44_100 => Ok(mp4::SampleFreqIndex::Freq44100),
        32_000 => Ok(mp4::SampleFreqIndex::Freq32000),
        24_000 => Ok(mp4::SampleFreqIndex::Freq24000),
        22_050 => Ok(mp4::SampleFreqIndex::Freq22050),
        16_000 => Ok(mp4::SampleFreqIndex::Freq16000),
        12_000 => Ok(mp4::SampleFreqIndex::Freq12000),
        11_025 => Ok(mp4::SampleFreqIndex::Freq11025),
        8_000 => Ok(mp4::SampleFreqIndex::Freq8000),
        7_350 => Ok(mp4::SampleFreqIndex::Freq7350),
        other => Err(VideoError::InvalidConfig(format!(
            "Unsupported AAC-LC sample rate {other} Hz for pure-Rust MP4 audio mux"
        ))),
    }
}

fn read_spool_chunk_bytes<R: Read>(reader: &mut R, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0_usize;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(filled)
}

fn write_adts_frame_as_mp4_sample<W: Write + Seek>(
    mp4_writer: &mut mp4::Mp4Writer<W>,
    adts_bytes: &[u8],
    aac_frame_index: &mut u64,
) -> Result<(), VideoError> {
    let (hdr, hdr_len) = oxideav_aac::adts::AdtsHeader::parse(adts_bytes).map_err(|err| {
        VideoError::InvalidConfig(format!("Pure-Rust AAC ADTS frame parse failed: {err:?}"))
    })?;
    let payload_end = hdr_len.saturating_add(hdr.payload_len());
    let Some(raw_au) = adts_bytes.get(hdr_len..payload_end) else {
        return Err(VideoError::InvalidConfig(String::from(
            "Pure-Rust AAC ADTS frame truncated before payload end",
        )));
    };
    let hop = oxideav_aac::encoder::FRAME_LEN as u32;
    let sample = mp4::Mp4Sample {
        start_time: *aac_frame_index * u64::from(hop),
        duration: hop,
        rendering_offset: 0,
        is_sync: true,
        bytes: mp4::Bytes::copy_from_slice(raw_au),
    };
    mp4_writer.write_sample(MP4_AUDIO_TRACK_ID, &sample)?;
    *aac_frame_index = aac_frame_index.saturating_add(1);
    Ok(())
}

fn patch_esds_sl_config_range(file: &mut File, start: u64, end: u64) -> io::Result<()> {
    let mut offset = start;
    let mut hdr = [0_u8; ISO_BMFF_ATOM_HEADER_BYTES as usize];
    while offset.saturating_add(ISO_BMFF_ATOM_HEADER_BYTES) <= end {
        let _pos = file.seek(io::SeekFrom::Start(offset))?;
        file.read_exact(&mut hdr)?;
        let raw_size = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
        let atom_type = [hdr[4], hdr[5], hdr[6], hdr[7]];
        let (atom_size, header_len) = match raw_size {
            0 => (end.saturating_sub(offset), ISO_BMFF_ATOM_HEADER_BYTES),
            1 => {
                if offset.saturating_add(ISO_BMFF_EXT_SIZE_HEADER_BYTES) > end {
                    break;
                }
                let mut ext = [0_u8; 8];
                file.read_exact(&mut ext)?;
                (u64::from_be_bytes(ext), ISO_BMFF_EXT_SIZE_HEADER_BYTES)
            }
            sz => (u64::from(sz), ISO_BMFF_ATOM_HEADER_BYTES),
        };
        if atom_size < header_len {
            break;
        }
        let atom_end = offset.saturating_add(atom_size).min(end);
        let body_start = offset.saturating_add(header_len);
        match &atom_type {
            b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" => {
                patch_esds_sl_config_range(file, body_start, atom_end)?;
            }
            b"stsd" => {
                let entries_start = body_start.saturating_add(ISO_BMFF_STSD_PREFIX_BYTES);
                if entries_start < atom_end {
                    patch_esds_sl_config_range(file, entries_start, atom_end)?;
                }
            }
            b"mp4a" => {
                let child_start = body_start.saturating_add(ISO_BMFF_MP4A_PREFIX_BYTES);
                if child_start < atom_end {
                    patch_esds_sl_config_range(file, child_start, atom_end)?;
                }
            }
            b"esds" if atom_end >= body_start.saturating_add(3) => {
                let tail_pos = atom_end - 3;
                let mut tail = [0_u8; 3];
                let _pos = file.seek(io::SeekFrom::Start(tail_pos))?;
                file.read_exact(&mut tail)?;
                if tail == BUGGY_MP4_SL_CONFIG_DESCRIPTOR {
                    let _pos = file.seek(io::SeekFrom::Start(tail_pos))?;
                    file.write_all(&VALID_MP4_SL_CONFIG_DESCRIPTOR)?;
                }
            }
            _ => {}
        }
        offset = atom_end;
    }
    Ok(())
}

/// Repairs `mp4 0.14.0`'s malformed 3-byte `SLConfigDescriptor` (`[0x06, 0x00, 0x00]`) inside
/// `moov/.../mp4a/esds` in place (`[0x06, 0x01, 0x02]`) while skipping `mdat` via `SeekFrom::Start`.
fn patch_mp4_esds_sl_config_in_place(mp4_path: &Path) -> io::Result<()> {
    let mut file = OpenOptions::new().read(true).write(true).open(mp4_path)?;
    let file_len = file.metadata()?.len();
    patch_esds_sl_config_range(&mut file, 0, file_len)?;
    file.flush()
}

/// Pure-Rust constant-RAM fallback MP4 muxer that remuxes the H.264 video track from
/// `video_mp4_path` alongside a real ISO/IEC 14496-3 AAC-LC audio track encoded from the raw
/// interleaved stereo `f32le` `spool_path` via `oxideav-aac`.
pub(super) fn mux_mp4_with_pure_rust_aac(
    video_mp4_path: &Path,
    spool_path: &Path,
    sample_rate: u32,
    out_mp4_path: &Path,
) -> Result<(), VideoError> {
    let freq_index = mp4_sample_freq_index(sample_rate)?;
    let in_file = File::open(video_mp4_path)?;
    let in_size = in_file.metadata()?.len();
    let mut reader = mp4::Mp4Reader::read_header(BufReader::new(in_file), in_size)?;

    let (width, height, video_timescale, video_sample_count, sps, pps) = {
        let track = reader.tracks().get(&MP4_VIDEO_TRACK_ID).ok_or_else(|| {
            VideoError::InvalidConfig(String::from("Source MP4 is missing video track 1"))
        })?;
        (
            track.width(),
            track.height(),
            track.timescale(),
            track.sample_count(),
            track.sequence_parameter_set()?.to_vec(),
            track.picture_parameter_set()?.to_vec(),
        )
    };

    let mp4_config = mp4::Mp4Config {
        major_brand: str::parse("isom")?,
        minor_version: MP4_MINOR_VERSION,
        compatible_brands: vec![
            str::parse("isom")?,
            str::parse("iso2")?,
            str::parse("avc1")?,
            str::parse("mp41")?,
        ],
        timescale: MP4_TIMESCALE,
    };
    let out_file = BufWriter::new(File::create(out_mp4_path)?);
    let mut mp4_writer = mp4::Mp4Writer::write_start(out_file, &mp4_config)?;
    mp4_writer.add_track(&mp4::TrackConfig {
        track_type: mp4::TrackType::Video,
        timescale: video_timescale,
        language: String::from("und"),
        media_conf: mp4::MediaConfig::AvcConfig(mp4::AvcConfig {
            width,
            height,
            seq_param_set: sps,
            pic_param_set: pps,
        }),
    })?;
    mp4_writer.add_track(&mp4::TrackConfig {
        track_type: mp4::TrackType::Audio,
        timescale: sample_rate,
        language: String::from("und"),
        media_conf: mp4::MediaConfig::AacConfig(mp4::AacConfig {
            bitrate: PURE_RUST_AAC_BITRATE_BPS,
            profile: mp4::AudioObjectType::AacLowComplexity,
            freq_index,
            chan_conf: mp4::ChannelConfig::Stereo,
        }),
    })?;

    for sample_id in 1..=video_sample_count {
        if let Some(sample) = reader.read_sample(MP4_VIDEO_TRACK_ID, sample_id)? {
            mp4_writer.write_sample(MP4_VIDEO_TRACK_ID, &sample)?;
        }
    }

    let mut encoder =
        oxideav_aac::encoder::StreamEncoder::new(oxideav_aac::encoder::EncoderConfig {
            sample_rate,
            channels: STEREO_CHANNELS as u8,
            bitrate: PURE_RUST_AAC_BITRATE_BPS,
        })
        .map_err(|err| {
            VideoError::InvalidConfig(format!("Pure-Rust AAC-LC encoder init failed: {err:?}"))
        })?;

    let hop_frames = oxideav_aac::encoder::FRAME_LEN;
    let mut raw_hop = vec![0_u8; hop_frames * STEREO_FRAME_BYTES];
    let mut pcm_i16 = Vec::with_capacity(hop_frames * STEREO_CHANNELS);
    let mut spool_reader = BufReader::with_capacity(AUDIO_SPOOL_BUF_BYTES, File::open(spool_path)?);
    let mut aac_frame_index = 0_u64;

    loop {
        let bytes_read = read_spool_chunk_bytes(&mut spool_reader, &mut raw_hop)?;
        let frames_read = bytes_read / STEREO_FRAME_BYTES;
        if frames_read == 0 {
            break;
        }
        pcm_i16.clear();
        for frame_bytes in raw_hop[..frames_read * STEREO_FRAME_BYTES]
            .as_chunks::<STEREO_FRAME_BYTES>()
            .0
        {
            let l = clamp_finite_pcm(f32::from_le_bytes([
                frame_bytes[0],
                frame_bytes[1],
                frame_bytes[2],
                frame_bytes[3],
            ]));
            let r = clamp_finite_pcm(f32::from_le_bytes([
                frame_bytes[4],
                frame_bytes[5],
                frame_bytes[6],
                frame_bytes[7],
            ]));
            pcm_i16.push(
                (l * PCM16_POSITIVE_SCALE)
                    .clamp(PCM16_MIN_F32, PCM16_MAX_F32)
                    .round() as i16,
            );
            pcm_i16.push(
                (r * PCM16_POSITIVE_SCALE)
                    .clamp(PCM16_MIN_F32, PCM16_MAX_F32)
                    .round() as i16,
            );
        }
        let adts_frame = encoder.encode_frame(&pcm_i16).map_err(|err| {
            VideoError::InvalidConfig(format!("Pure-Rust AAC-LC frame encode failed: {err:?}"))
        })?;
        write_adts_frame_as_mp4_sample(&mut mp4_writer, &adts_frame, &mut aac_frame_index)?;
        if frames_read < hop_frames {
            break;
        }
    }

    if aac_frame_index > 0 {
        let tail_adts = encoder.finish().map_err(|err| {
            VideoError::InvalidConfig(format!("Pure-Rust AAC-LC encoder finish failed: {err:?}"))
        })?;
        write_adts_frame_as_mp4_sample(&mut mp4_writer, &tail_adts, &mut aac_frame_index)?;
    }

    mp4_writer.write_end()?;
    drop(mp4_writer);
    patch_mp4_esds_sl_config_in_place(out_mp4_path)?;
    Ok(())
}

/// Flushes `spool` and muxes its raw stereo `f32le` stream into `target_path` as 256 kbps AAC.
///
/// Prefers `ffmpeg` when installed (additionally compressing lossless `I_PCM` H.264 to CRF-18
/// `+faststart`), and falls back automatically to [`mux_mp4_with_pure_rust_aac`] (`oxideav-aac` +
/// `mp4`) so MP4 exports with attached audio are never silently written mute.
pub(super) fn mux_mp4_with_audio_spool(
    target_path: &Path,
    mut spool: Mp4AudioSpool,
) -> Result<(), VideoError> {
    if spool.frames_written() == 0 {
        return Ok(());
    }
    spool.flush_and_close()?;

    let mux_guard = TempMuxFileGuard::create_unique_for(target_path)?;
    let sr_str = spool.sample_rate().to_string();
    let status_res = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-v",
            "error",
            "-i",
            &target_path.to_string_lossy(),
            "-f",
            "f32le",
            "-ar",
            &sr_str,
            "-ac",
            "2",
            "-i",
            &spool.path().to_string_lossy(),
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-c:v",
            "libx264",
            "-preset",
            "fast",
            "-crf",
            "18",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "256k",
            "-ar",
            &sr_str,
            "-movflags",
            "+faststart",
            "-shortest",
            "-f",
            "mp4",
            &mux_guard.path().to_string_lossy(),
        ])
        .stdin(std::process::Stdio::null())
        .status();

    match status_res {
        Ok(status) if status.success() => {
            mux_guard.commit_rename(target_path)?;
        }
        Ok(status) => {
            std::eprintln!(
                "[tona_video] Warning: ffmpeg audio+video mux exited with {status}; falling back to pure-Rust AAC-LC mux"
            );
            mux_mp4_with_pure_rust_aac(
                target_path,
                spool.path(),
                spool.sample_rate(),
                mux_guard.path(),
            )?;
            mux_guard.commit_rename(target_path)?;
        }
        Err(err) => {
            std::eprintln!(
                "[tona_video] Warning: ffmpeg not available for AAC audio mux ({err}); falling back to pure-Rust AAC-LC mux"
            );
            mux_mp4_with_pure_rust_aac(
                target_path,
                spool.path(),
                spool.sample_rate(),
                mux_guard.path(),
            )?;
            mux_guard.commit_rename(target_path)?;
        }
    }
    Ok(())
}

/// Bitstream writer for constructing ISO 14496-10 (H.264 / AVC) RBSP and EBSP NAL units.
struct H264BitWriter {
    bytes: Vec<u8>,
    cur_byte: u8,
    bits_used: u8,
}

impl H264BitWriter {
    fn with_capacity(cap: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(cap),
            cur_byte: 0,
            bits_used: 0,
        }
    }

    #[inline]
    fn write_bit(&mut self, bit: u8) {
        self.cur_byte = (self.cur_byte << 1) | (bit & 1);
        self.bits_used += 1;
        if self.bits_used == 8 {
            self.bytes.push(self.cur_byte);
            self.cur_byte = 0;
            self.bits_used = 0;
        }
    }

    #[inline]
    fn write_bits(&mut self, val: u32, count: u8) {
        for shift in (0..count).rev() {
            self.write_bit(((val >> shift) & 1) as u8);
        }
    }

    #[inline]
    fn write_ue(&mut self, val: u32) {
        let code = val.saturating_add(1);
        let bit_len = (u32::BITS - code.leading_zeros()) as u8;
        let leading_zeros = bit_len.saturating_sub(1);
        for _ in 0..leading_zeros {
            self.write_bit(0);
        }
        self.write_bits(code, bit_len);
    }

    #[inline]
    fn align_with_zeros(&mut self) {
        if self.bits_used > 0 {
            self.cur_byte <<= 8 - self.bits_used;
            self.bytes.push(self.cur_byte);
            self.cur_byte = 0;
            self.bits_used = 0;
        }
    }

    #[inline]
    fn push_aligned_byte(&mut self, b: u8) {
        debug_assert_eq!(self.bits_used, 0);
        self.bytes.push(b);
    }

    #[inline]
    fn push_aligned_slice(&mut self, src: &[u8]) {
        debug_assert_eq!(self.bits_used, 0);
        self.bytes.extend_from_slice(src);
    }

    fn finish_ebsp(mut self, nal_header: u8) -> Vec<u8> {
        self.write_bit(1);
        self.align_with_zeros();

        let mut ebsp = Vec::with_capacity(self.bytes.len() + 16);
        ebsp.push(nal_header);
        let mut zero_run = 0_u8;
        for b in self.bytes {
            if zero_run == 2 && b <= H264_EMULATION_PREVENTION_BYTE {
                ebsp.push(H264_EMULATION_PREVENTION_BYTE);
                zero_run = 0;
            }
            ebsp.push(b);
            if b == 0 {
                zero_run = zero_run.saturating_add(1);
            } else {
                zero_run = 0;
            }
        }
        ebsp
    }
}

fn build_h264_sps_pps(width: u32, height: u32) -> (Vec<u8>, Vec<u8>) {
    let mb_w = width.div_ceil(H264_MACROBLOCK_DIM);
    let mb_h = height.div_ceil(H264_MACROBLOCK_DIM);
    let crop_right = (mb_w * H264_MACROBLOCK_DIM - width) / 2;
    let crop_bottom = (mb_h * H264_MACROBLOCK_DIM - height) / 2;

    let mut sps = H264BitWriter::with_capacity(32);
    sps.write_bits(H264_BASELINE_PROFILE_IDC, 8);
    sps.write_bits(H264_BASELINE_CONSTRAINTS, 8);
    sps.write_bits(H264_LEVEL_5_1_IDC, 8);
    sps.write_ue(0);
    sps.write_ue(0);
    sps.write_ue(2);
    sps.write_ue(0);
    sps.write_bit(0);
    sps.write_ue(mb_w.saturating_sub(1));
    sps.write_ue(mb_h.saturating_sub(1));
    sps.write_bit(1);
    sps.write_bit(1);
    if crop_right > 0 || crop_bottom > 0 {
        sps.write_bit(1);
        sps.write_ue(0);
        sps.write_ue(crop_right);
        sps.write_ue(0);
        sps.write_ue(crop_bottom);
    } else {
        sps.write_bit(0);
    }
    sps.write_bit(0);
    let sps_nal = sps.finish_ebsp(H264_SPS_NAL_HEADER);

    let mut pps = H264BitWriter::with_capacity(16);
    pps.write_ue(0);
    pps.write_ue(0);
    pps.write_bit(0);
    pps.write_bit(0);
    pps.write_ue(0);
    pps.write_ue(0);
    pps.write_ue(0);
    pps.write_bit(0);
    pps.write_bits(0, 2);
    pps.write_ue(0);
    pps.write_ue(0);
    pps.write_ue(0);
    pps.write_bit(1);
    pps.write_bit(0);
    pps.write_bit(0);
    let pps_nal = pps.finish_ebsp(H264_PPS_NAL_HEADER);

    (sps_nal, pps_nal)
}

fn push_plane_macroblock(
    slice: &mut H264BitWriter,
    plane: &[u8],
    plane_w: usize,
    plane_h: usize,
    base_x: usize,
    base_y: usize,
    block_dim: usize,
) {
    let full_row = base_x + block_dim <= plane_w;
    for dy in 0..block_dim {
        let py = (base_y + dy).min(plane_h.saturating_sub(1));
        let row_off = py * plane_w;
        if full_row {
            slice.push_aligned_slice(&plane[row_off + base_x..row_off + base_x + block_dim]);
        } else {
            for dx in 0..block_dim {
                let px = (base_x + dx).min(plane_w.saturating_sub(1));
                slice.push_aligned_byte(plane[row_off + px]);
            }
        }
    }
}

fn encode_h264_ipcm_idr_avcc(frame: &RenderedVideoFrame, idr_pic_id: u32) -> Vec<u8> {
    let w = frame.width as usize;
    let h = frame.height as usize;
    let cw = w / 2;
    let ch = h / 2;
    let mb_w = w.div_ceil(H264_MACROBLOCK_LUMA);
    let mb_h = h.div_ceil(H264_MACROBLOCK_LUMA);

    let mut slice = H264BitWriter::with_capacity(mb_w * mb_h * 388 + 64);
    slice.write_ue(0);
    slice.write_ue(H264_I_SLICE_TYPE);
    slice.write_ue(0);
    slice.write_bits(0, 4);
    slice.write_ue(idr_pic_id & 0xFFFF);
    slice.write_bit(0);
    slice.write_bit(0);
    slice.write_ue(0);
    slice.write_ue(1);

    for mb_y in 0..mb_h {
        for mb_x in 0..mb_w {
            slice.write_ue(H264_IPCM_MB_TYPE);
            slice.align_with_zeros();
            push_plane_macroblock(
                &mut slice,
                &frame.yuv420_y,
                w,
                h,
                mb_x * H264_MACROBLOCK_LUMA,
                mb_y * H264_MACROBLOCK_LUMA,
                H264_MACROBLOCK_LUMA,
            );
            push_plane_macroblock(
                &mut slice,
                &frame.yuv420_u,
                cw,
                ch,
                mb_x * H264_MACROBLOCK_CHROMA,
                mb_y * H264_MACROBLOCK_CHROMA,
                H264_MACROBLOCK_CHROMA,
            );
            push_plane_macroblock(
                &mut slice,
                &frame.yuv420_v,
                cw,
                ch,
                mb_x * H264_MACROBLOCK_CHROMA,
                mb_y * H264_MACROBLOCK_CHROMA,
                H264_MACROBLOCK_CHROMA,
            );
        }
    }

    let ebsp = slice.finish_ebsp(H264_IDR_NAL_HEADER);
    let mut avcc = Vec::with_capacity(F32_SAMPLE_BYTES + ebsp.len());
    avcc.extend_from_slice(&(ebsp.len() as u32).to_be_bytes());
    avcc.extend_from_slice(&ebsp);
    avcc
}

/// Pure-Rust ISO Base Media File Format (`.mp4`) container writer backed by the `mp4` crate
/// and a lossless H.264 Baseline `I_PCM` macroblock encoder.
pub struct Mp4VideoWriter<W: Write + Seek> {
    writer: mp4::Mp4Writer<W>,
    track_id: u32,
    sample_duration: u32,
    frames_written: u64,
}

impl<W: Write + Seek> std::fmt::Debug for Mp4VideoWriter<W> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mp4VideoWriter")
            .field("track_id", &self.track_id)
            .field("sample_duration", &self.sample_duration)
            .field("frames_written", &self.frames_written)
            .finish_non_exhaustive()
    }
}

impl<W: Write + Seek> Mp4VideoWriter<W> {
    /// Initializes an `.mp4` container writer with a standards-compliant H.264 (`avc1`) video track.
    ///
    /// # Errors
    ///
    /// Returns [`VideoError`] if track creation or header initialization fails.
    pub fn new(writer: W, config: VideoRenderConfig) -> Result<Self, VideoError> {
        config.validate()?;
        let (seq_param_set, pic_param_set) = build_h264_sps_pps(config.width, config.height);
        let mp4_config = mp4::Mp4Config {
            major_brand: str::parse("isom")?,
            minor_version: MP4_MINOR_VERSION,
            compatible_brands: vec![
                str::parse("isom")?,
                str::parse("iso2")?,
                str::parse("avc1")?,
                str::parse("mp41")?,
            ],
            timescale: MP4_TIMESCALE,
        };
        let mut mp4_writer = mp4::Mp4Writer::write_start(writer, &mp4_config)?;
        let track_conf = mp4::TrackConfig {
            track_type: mp4::TrackType::Video,
            timescale: MP4_TIMESCALE,
            language: "und".to_owned(),
            media_conf: mp4::MediaConfig::AvcConfig(mp4::AvcConfig {
                width: config.width as u16,
                height: config.height as u16,
                seq_param_set,
                pic_param_set,
            }),
        };
        mp4_writer.add_track(&track_conf)?;
        let sample_duration = (((MP4_TIMESCALE as f32) / config.fps).round() as u32).max(1);
        Ok(Self {
            writer: mp4_writer,
            track_id: MP4_VIDEO_TRACK_ID,
            sample_duration,
            frames_written: 0,
        })
    }

    /// Encodes a rendered frame's `YUV420p` planes into a valid H.264 `I_PCM` IDR slice sample.
    ///
    /// # Errors
    ///
    /// Returns [`VideoError::Mp4`] if writing the sample fails.
    pub fn write_frame(&mut self, frame: &RenderedVideoFrame) -> Result<(), VideoError> {
        let payload = encode_h264_ipcm_idr_avcc(frame, self.frames_written as u32);
        let start_time = self.frames_written * u64::from(self.sample_duration);
        let sample = mp4::Mp4Sample {
            start_time,
            duration: self.sample_duration,
            rendering_offset: 0,
            is_sync: true,
            bytes: mp4::Bytes::from(payload),
        };
        self.writer.write_sample(self.track_id, &sample)?;
        self.frames_written += 1;
        Ok(())
    }

    /// Finalizes the `.mp4` `moov` atom and flushes the underlying writer.
    ///
    /// # Errors
    ///
    /// Returns [`VideoError::Mp4`] if finalizing the container fails.
    pub fn finish(mut self) -> Result<u64, VideoError> {
        self.writer.write_end()?;
        Ok(self.frames_written)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pure_rust_aac_mp4_mux_emits_decodable_video_and_audio_tracks() {
        let pid = std::process::id();
        let base_dir = std::env::temp_dir().join(format!("tona_video_pure_rust_aac_{pid}"));
        fs::create_dir_all(&base_dir).expect("create temp test dir");
        let raw_mp4 = base_dir.join("video_only.mp4");
        let muxed_mp4 = base_dir.join("muxed_av.mp4");

        let width = 32_u32;
        let height = 32_u32;
        let fps = 30.0_f32;
        let config = VideoRenderConfig {
            width,
            height,
            fps,
            ..VideoRenderConfig::default()
        };
        let mut video_writer = Mp4VideoWriter::new(
            BufWriter::new(File::create(&raw_mp4).expect("raw mp4")),
            config,
        )
        .expect("init Mp4VideoWriter");
        let y_len = (width * height) as usize;
        let uv_len = ((width / 2) * (height / 2)) as usize;
        for idx in 0..4_u8 {
            let frame = RenderedVideoFrame {
                frame_index: u64::from(idx),
                width,
                height,
                rgba8: Vec::new(),
                yuv420_y: vec![80_u8.wrapping_add(idx * 16); y_len],
                yuv420_u: vec![128_u8; uv_len],
                yuv420_v: vec![128_u8; uv_len],
            };
            video_writer.write_frame(&frame).expect("write video frame");
        }
        assert_eq!(video_writer.finish().expect("finish raw mp4"), 4);

        let sr = 48_000_u32;
        let total_audio_frames = 4_096_usize;
        let mut left = Vec::with_capacity(total_audio_frames);
        let mut right = Vec::with_capacity(total_audio_frames);
        for f in 0..total_audio_frames {
            let phase = core::f32::consts::TAU * 440.0 * (f as f32) / (sr as f32);
            left.push(phase.sin() * 0.6);
            right.push(phase.cos() * 0.6);
        }
        let mut spool = Mp4AudioSpool::create_unique_for(&muxed_mp4, sr).expect("create spool");
        spool
            .push_stereo_chunk(&left, &right)
            .expect("push stereo chunk");
        spool.flush_and_close().expect("flush spool");

        mux_mp4_with_pure_rust_aac(&raw_mp4, spool.path(), sr, &muxed_mp4)
            .expect("pure-Rust AAC MP4 mux must succeed without ffmpeg");

        let mux_file = File::open(&muxed_mp4).expect("open muxed mp4");
        let mux_len = mux_file.metadata().expect("metadata").len();
        let reader =
            mp4::Mp4Reader::read_header(BufReader::new(mux_file), mux_len).expect("parse MP4");
        assert_eq!(reader.tracks().len(), 2, "Expected video + AAC audio track");
        let v_track = reader
            .tracks()
            .get(&MP4_VIDEO_TRACK_ID)
            .expect("video track");
        assert_eq!(v_track.track_type().expect("v type"), mp4::TrackType::Video);
        assert_eq!(v_track.sample_count(), 4);
        let a_track = reader
            .tracks()
            .get(&MP4_AUDIO_TRACK_ID)
            .expect("audio track");
        assert_eq!(a_track.track_type().expect("a type"), mp4::TrackType::Audio);
        assert_eq!(a_track.timescale(), sr);
        assert_eq!(
            a_track.sample_count(),
            5,
            "4x1024 input hops + 1 finish flush hop = 5 AAC access units"
        );

        let decoded =
            audio_engine::io::AudioFileReader::open(muxed_mp4.to_str().expect("utf8 path"))
                .expect("Symphonia must decode pure-Rust muxed AAC-LC track inside MP4");
        assert_eq!(decoded.sample_rate, sr);
        assert_eq!(decoded.channels, 2);
        let pcm = decoded.into_samples();
        let peak = pcm.iter().copied().map(f32::abs).fold(0.0_f32, f32::max);
        assert!(
            peak > 0.2,
            "Decoded pure-Rust AAC-LC MP4 audio must be audible, got peak={peak}"
        );

        // Unsupported AAC sample rate must fail loudly instead of silently dropping audio.
        let bad_mp4 = base_dir.join("bad_sr.mp4");
        assert!(mux_mp4_with_pure_rust_aac(&raw_mp4, spool.path(), 12_345, &bad_mp4).is_err());

        drop(spool);
        fs::remove_dir_all(&base_dir).expect("remove temp test dir");
    }
}
