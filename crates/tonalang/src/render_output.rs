//! Incremental audio file output for offline renders.
//!
//! [`EncodedAudioSink`] picks the codec from the output file extension and accepts stereo
//! chunks as they are rendered, so long renders stream to disk without holding the whole
//! master in memory. [`MasterSpool`] streams a raw master to disk for two-pass mastering;
//! [`SpooledMaster::replay_through`] feeds it through the engine's
//! [`LoudnessFinalizer`].

use std::{
    fs::{File, OpenOptions},
    io::{self, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
    vec::Vec,
};

#[cfg(feature = "mp3")]
use audio_engine::io::Mp3Writer;
use audio_engine::{
    io::{AudioIoError, BitDepth, DitherType, FlacWriter, OggWriter, WavWriter},
    modules::loudness_finalizer::LoudnessFinalizer,
};

use crate::analysis::streaming::{StreamingMasterMeter, StreamingMeterReport};

/// Interleaved channel count of every rendered master.
const STEREO_CHANNELS: u16 = 2;
/// Audio-time interval between streaming render progress reports.
const PROGRESS_REPORT_INTERVAL_SECS: f64 = 60.0;
/// Bytes per spooled `f32` sample.
const SPOOL_SAMPLE_BYTES: usize = core::mem::size_of::<f32>();
/// Write buffer size of a spool (bytes).
const SPOOL_BUFFER_BYTES: usize = 1 << 20;
/// Frames read back from a spool per replay chunk.
const REPLAY_CHUNK_FRAMES: usize = 65_536;
/// Maximum `create_new` attempts when allocating a collision-free spool file.
const MAX_UNIQUE_SPOOL_ATTEMPTS: u32 = 1_024;
const DEFAULT_SPOOL_BASENAME: &str = "master";
const SPOOL_FILE_SUFFIX: &str = "tona_spool";

static NEXT_UNIQUE_SPOOL_SEQ: AtomicU64 = AtomicU64::new(0);

/// Output container / codec, selected from the file extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncodedAudioFormat {
    /// 16-bit PCM WAV with TPDF dither (default for unknown extensions).
    Wav,
    /// Lossless 16-bit FLAC with TPDF dither.
    Flac,
    /// 320 kbps CBR MP3 (requires the opt-in `mp3` Cargo feature).
    Mp3,
    /// Lossless 16-bit Ogg-FLAC (Ogg-encapsulated FLAC v1.0) with TPDF dither.
    Ogg,
}

impl EncodedAudioFormat {
    /// Format for `path`'s extension (case-insensitive); WAV when the extension is unknown.
    #[must_use]
    pub fn from_path(path: &Path) -> Self {
        let extension = path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase);
        match extension.as_deref() {
            Some("flac") => Self::Flac,
            Some("mp3") => Self::Mp3,
            Some("ogg") => Self::Ogg,
            _ => Self::Wav,
        }
    }

    /// Human-readable codec description for CLI output (legacy 16-bit default).
    #[must_use]
    pub const fn description(self) -> &'static str {
        self.description_for_bit_depth(BitDepth::Pcm16)
    }

    /// Human-readable codec description reflecting the active [`BitDepth`].
    #[must_use]
    pub const fn description_for_bit_depth(self, bit_depth: BitDepth) -> &'static str {
        match (self, bit_depth) {
            (Self::Wav, BitDepth::Pcm16) => "Linear PCM WAV (16-bit, TPDF dither)",
            (Self::Wav, BitDepth::Pcm24) => "Linear PCM WAV (24-bit Hi-Def, TPDF dither)",
            (Self::Wav, BitDepth::Float32) => "IEEE 754 Float WAV (32-bit float)",
            (Self::Flac, BitDepth::Pcm16) => "Lossless FLAC (16-bit, TPDF dither)",
            (Self::Flac, BitDepth::Pcm24 | BitDepth::Float32) => {
                "Lossless FLAC (24-bit Hi-Def, TPDF dither)"
            }
            (Self::Mp3, _) => "MP3 (320 kbps CBR, Best Quality LAME)",
            (Self::Ogg, _) => "Lossless Ogg-FLAC (16-bit, TPDF dither)",
        }
    }
}

/// Parses a CLI `--bit-depth` token (`"16"`, `"24"`, `"32f"`, `"f32"`, `"float"`) into [`BitDepth`].
#[must_use]
pub fn parse_render_bit_depth(raw: &str) -> Option<BitDepth> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "16" | "16bit" | "pcm16" | "s16" => Some(BitDepth::Pcm16),
        "24" | "24bit" | "pcm24" | "s24" => Some(BitDepth::Pcm24),
        "32f" | "f32" | "float" | "float32" | "32" => Some(BitDepth::Float32),
        _ => None,
    }
}

/// Error raised while encoding a render to disk.
#[derive(Debug)]
pub enum RenderOutputError {
    /// The output file could not be created.
    Create(std::io::Error),
    /// The encoder rejected its configuration.
    Init(EncodedAudioFormat, AudioIoError),
    /// Encoding or writing a chunk failed.
    Write(EncodedAudioFormat, AudioIoError),
    /// Flushing trailing frames / patching headers failed.
    Finalize(EncodedAudioFormat, AudioIoError),
    /// `.mp3` export was requested without enabling the opt-in `mp3` Cargo feature.
    Mp3FeatureDisabled,
}

impl core::fmt::Display for RenderOutputError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Create(err) => write!(f, "cannot create output file: {err}"),
            Self::Init(format, err) => write!(f, "{format:?} encoder init failed: {err:?}"),
            Self::Write(format, err) => write!(f, "{format:?} write failed: {err:?}"),
            Self::Finalize(format, err) => write!(f, "{format:?} finalize failed: {err:?}"),
            Self::Mp3FeatureDisabled => write!(
                f,
                "MP3 export requires the opt-in `mp3` Cargo feature (LGPL-3.0-or-later LAME encoder); rebuild with `--features mp3` or render to `.wav`, `.flac`, or `.ogg`"
            ),
        }
    }
}

impl std::error::Error for RenderOutputError {}

impl EncodedAudioFormat {
    /// Returns `Err(RenderOutputError::Mp3FeatureDisabled)` when `self` is [`Self::Mp3`] and the
    /// opt-in `mp3` Cargo feature is disabled.
    ///
    /// # Errors
    ///
    /// Fails with [`RenderOutputError::Mp3FeatureDisabled`] when `.mp3` export is unavailable.
    pub const fn ensure_enabled(self) -> Result<(), RenderOutputError> {
        #[cfg(not(feature = "mp3"))]
        if matches!(self, Self::Mp3) {
            return Err(RenderOutputError::Mp3FeatureDisabled);
        }
        Ok(())
    }
}

#[derive(Debug)]
enum Encoder {
    Wav(WavWriter<File>),
    Flac(FlacWriter<File>),
    #[cfg(feature = "mp3")]
    Mp3(Mp3Writer<File>),
    Ogg(OggWriter<File>),
}

/// Streaming stereo encoder writing a render to disk chunk by chunk.
#[derive(Debug)]
pub struct EncodedAudioSink {
    format: EncodedAudioFormat,
    bit_depth: BitDepth,
    encoder: Encoder,
    interleaved: Vec<f32>,
    frames_written: u64,
}

impl EncodedAudioSink {
    /// Creates `path` and a 16-bit encoder for its extension (legacy convenience constructor).
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be created or the encoder rejects the configuration.
    pub fn create(path: &Path, sample_rate: u32) -> Result<Self, RenderOutputError> {
        Self::create_with_bit_depth(path, sample_rate, BitDepth::Pcm16)
    }

    /// Creates `path` and an encoder for its extension using `bit_depth` (`16`/`24`/`32f` for WAV,
    /// `16`/`24` lossless integer for FLAC).
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be created or the encoder rejects the configuration.
    pub fn create_with_bit_depth(
        path: &Path,
        sample_rate: u32,
        bit_depth: BitDepth,
    ) -> Result<Self, RenderOutputError> {
        let format = EncodedAudioFormat::from_path(path);
        format.ensure_enabled()?;
        let file = File::create(path).map_err(RenderOutputError::Create)?;
        let init = |err| RenderOutputError::Init(format, err);
        let dither = match bit_depth {
            BitDepth::Float32 => DitherType::None,
            BitDepth::Pcm16 | BitDepth::Pcm24 => DitherType::Tpdf,
        };
        let encoder = match format {
            EncodedAudioFormat::Wav => Encoder::Wav(
                WavWriter::new(file, sample_rate, STEREO_CHANNELS, dither, bit_depth)
                    .map_err(init)?,
            ),
            EncodedAudioFormat::Flac => Encoder::Flac(
                FlacWriter::new_with_bit_depth(
                    file,
                    sample_rate,
                    STEREO_CHANNELS,
                    DitherType::Tpdf,
                    bit_depth,
                )
                .map_err(init)?,
            ),
            #[cfg(feature = "mp3")]
            EncodedAudioFormat::Mp3 => {
                Encoder::Mp3(Mp3Writer::new(file, sample_rate, STEREO_CHANNELS).map_err(init)?)
            }
            #[cfg(not(feature = "mp3"))]
            EncodedAudioFormat::Mp3 => return Err(RenderOutputError::Mp3FeatureDisabled),
            EncodedAudioFormat::Ogg => Encoder::Ogg(
                OggWriter::new(file, sample_rate, STEREO_CHANNELS, DitherType::Tpdf)
                    .map_err(init)?,
            ),
        };
        Ok(Self {
            format,
            bit_depth,
            encoder,
            interleaved: Vec::new(),
            frames_written: 0,
        })
    }

    /// Codec in use.
    #[must_use]
    pub const fn format(&self) -> EncodedAudioFormat {
        self.format
    }

    /// Active PCM/float bit depth.
    #[must_use]
    pub const fn bit_depth(&self) -> BitDepth {
        self.bit_depth
    }

    /// Human-readable codec and bit-depth description.
    #[must_use]
    pub const fn codec_description(&self) -> &'static str {
        self.format.description_for_bit_depth(self.bit_depth)
    }

    /// Stereo frames written so far.
    #[must_use]
    pub const fn frames_written(&self) -> u64 {
        self.frames_written
    }

    /// Encodes one stereo chunk.
    ///
    /// # Errors
    ///
    /// Fails when the encoder or the underlying file write fails.
    pub fn write_stereo(&mut self, left: &[f32], right: &[f32]) -> Result<(), RenderOutputError> {
        self.interleaved.clear();
        self.interleaved.reserve(left.len() * 2);
        for (&l, &r) in left.iter().zip(right) {
            self.interleaved.push(l);
            self.interleaved.push(r);
        }
        let samples = self.interleaved.as_slice();
        let written = match &mut self.encoder {
            Encoder::Wav(writer) => writer.write_samples(samples),
            Encoder::Flac(writer) => writer.write_samples(samples),
            #[cfg(feature = "mp3")]
            Encoder::Mp3(writer) => writer.write_samples(samples),
            Encoder::Ogg(writer) => writer.write_samples(samples),
        };
        written.map_err(|err| RenderOutputError::Write(self.format, err))?;
        self.frames_written += left.len().min(right.len()) as u64;
        Ok(())
    }

    /// Flushes buffered frames and finalizes headers.
    ///
    /// # Errors
    ///
    /// Fails when flushing or header patching fails.
    pub fn finalize(mut self) -> Result<u64, RenderOutputError> {
        let finalized = match &mut self.encoder {
            Encoder::Wav(writer) => writer.finalize(),
            Encoder::Flac(writer) => writer.finalize(),
            #[cfg(feature = "mp3")]
            Encoder::Mp3(writer) => writer.finalize(),
            Encoder::Ogg(writer) => writer.finalize(),
        };
        finalized.map_err(|err| RenderOutputError::Finalize(self.format, err))?;
        Ok(self.frames_written)
    }
}

/// Error raised while replaying a [`SpooledMaster`].
#[derive(Debug)]
pub enum ReplayError<E> {
    /// Reading the spool failed.
    Spool(io::Error),
    /// The sink rejected a chunk.
    Sink(E),
}

impl<E: core::fmt::Display> core::fmt::Display for ReplayError<E> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Spool(err) => write!(f, "reading the master spool failed: {err}"),
            Self::Sink(err) => write!(f, "writing the finalized master failed: {err}"),
        }
    }
}

impl<E: core::fmt::Debug + core::fmt::Display> std::error::Error for ReplayError<E> {}

/// Raw interleaved stereo `f32` master streamed to disk: the first pass of a two-pass
/// master, so the second pass can process a programme of any length in constant memory.
///
/// Unlinks its partial spool file automatically on [`Drop`] unless promoted into a
/// [`SpooledMaster`] via [`Self::finish`].
#[derive(Debug)]
pub struct MasterSpool {
    writer: Option<BufWriter<File>>,
    path: PathBuf,
    frames: u64,
    bytes: Vec<u8>,
}

impl MasterSpool {
    /// Creates (or truncates) the spool file at `path`.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be created.
    pub fn create(path: &Path) -> io::Result<Self> {
        let file = File::create(path)?;
        Ok(Self {
            writer: Some(BufWriter::with_capacity(SPOOL_BUFFER_BYTES, file)),
            path: path.to_path_buf(),
            frames: 0,
            bytes: Vec::new(),
        })
    }

    /// Creates a collision-free (`O_EXCL` / `create_new`) hidden spool file alongside
    /// `target_path`, incorporating the full filename, process ID, and an atomic sequence number
    /// so concurrent renders (for example `song.wav` and `song.flac` in the same folder) never
    /// clobber each other.
    ///
    /// # Errors
    ///
    /// Fails when the parent directory is not writable or all candidate names are exhausted.
    pub fn create_unique_for(target_path: &Path) -> io::Result<Self> {
        let parent = target_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let base_name = target_path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_SPOOL_BASENAME);
        let pid = std::process::id();
        for _ in 0..MAX_UNIQUE_SPOOL_ATTEMPTS {
            let seq = NEXT_UNIQUE_SPOOL_SEQ.fetch_add(1, Ordering::Relaxed);
            let candidate = parent.join(format!(".{base_name}.{pid}.{seq}.{SPOOL_FILE_SUFFIX}"));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(file) => {
                    return Ok(Self {
                        writer: Some(BufWriter::with_capacity(SPOOL_BUFFER_BYTES, file)),
                        path: candidate,
                        frames: 0,
                        bytes: Vec::new(),
                    });
                }
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "exhausted unique master spool filenames",
        ))
    }

    /// Path of the active spool file on disk.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends one stereo chunk.
    ///
    /// # Errors
    ///
    /// Fails when the write fails.
    pub fn write_stereo(&mut self, left: &[f32], right: &[f32]) -> io::Result<()> {
        let writer = self
            .writer
            .as_mut()
            .ok_or_else(|| io::Error::other("master spool already closed"))?;
        self.bytes.clear();
        self.bytes
            .reserve(left.len() * usize::from(STEREO_CHANNELS) * SPOOL_SAMPLE_BYTES);
        for (&l, &r) in left.iter().zip(right) {
            self.bytes.extend_from_slice(&l.to_le_bytes());
            self.bytes.extend_from_slice(&r.to_le_bytes());
        }
        writer.write_all(&self.bytes)?;
        self.frames += left.len().min(right.len()) as u64;
        Ok(())
    }

    /// Stereo frames spooled so far.
    #[must_use]
    pub const fn frames(&self) -> u64 {
        self.frames
    }

    /// Flushes the spool and hands it over for replay.
    ///
    /// # Errors
    ///
    /// Fails when flushing fails (leaving `Drop` to unlink the incomplete spool).
    pub fn finish(mut self) -> io::Result<SpooledMaster> {
        if let Some(mut writer) = self.writer.take() {
            writer.flush()?;
        }
        Ok(SpooledMaster {
            path: core::mem::take(&mut self.path),
            frames: self.frames,
        })
    }
}

impl Drop for MasterSpool {
    fn drop(&mut self) {
        drop(self.writer.take());
        if self.path.as_os_str().is_empty() {
            return;
        }
        let path = core::mem::take(&mut self.path);
        if let Err(err) = std::fs::remove_file(&path)
            && err.kind() != io::ErrorKind::NotFound
        {
            eprintln!(
                "warning: could not remove partial master spool {}: {err}",
                path.display()
            );
        }
    }
}

/// A completed spool; deleted from disk when dropped.
#[derive(Debug)]
pub struct SpooledMaster {
    path: PathBuf,
    frames: u64,
}

impl SpooledMaster {
    /// Spooled stereo frames.
    #[must_use]
    pub const fn frames(&self) -> u64 {
        self.frames
    }

    /// Streams the spool through `finalizer` and hands every finished interleaved stereo
    /// chunk to `sink`; returns the frames delivered (always the spooled frame count).
    ///
    /// # Errors
    ///
    /// Fails when the spool cannot be read or the sink rejects a chunk.
    pub fn replay_through<E>(
        &self,
        finalizer: &mut LoudnessFinalizer,
        mut sink: impl FnMut(&[f32]) -> Result<(), E>,
    ) -> Result<u64, ReplayError<E>> {
        let channels = usize::from(STEREO_CHANNELS);
        let mut reader = BufReader::new(File::open(&self.path).map_err(ReplayError::Spool)?);
        let mut bytes = vec![0_u8; REPLAY_CHUNK_FRAMES * channels * SPOOL_SAMPLE_BYTES];
        let mut chunk = Vec::with_capacity(REPLAY_CHUNK_FRAMES * channels);
        let mut delivered = 0_u64;
        let mut remaining = self.frames;
        while remaining > 0 {
            let frames = remaining.min(REPLAY_CHUNK_FRAMES as u64) as usize;
            let chunk_bytes = &mut bytes[..frames * channels * SPOOL_SAMPLE_BYTES];
            reader.read_exact(chunk_bytes).map_err(ReplayError::Spool)?;
            chunk.clear();
            chunk.extend(
                chunk_bytes
                    .as_chunks::<SPOOL_SAMPLE_BYTES>()
                    .0
                    .iter()
                    .map(|sample| f32::from_le_bytes(*sample)),
            );
            let finished = finalizer.process(&mut chunk);
            delivered += (finished.len() / channels) as u64;
            sink(finished).map_err(ReplayError::Sink)?;
            remaining -= frames as u64;
        }
        let tail = finalizer.finish();
        delivered += (tail.len() / channels) as u64;
        sink(tail).map_err(ReplayError::Sink)?;
        Ok(delivered)
    }
}

impl Drop for SpooledMaster {
    fn drop(&mut self) {
        if let Err(err) = std::fs::remove_file(&self.path) {
            eprintln!(
                "warning: could not remove master spool {}: {err}",
                self.path.display()
            );
        }
    }
}

/// Rendered stereo master retained in memory for the full `--analyze` report.
#[derive(Debug, Default)]
pub struct RetainedMaster {
    /// Planar left-channel samples.
    pub left: Vec<f32>,
    /// Planar right-channel samples.
    pub right: Vec<f32>,
}

/// Everything produced while rendering and encoding one master.
#[derive(Debug)]
pub struct RenderOutcome {
    /// Total stereo frames written.
    pub frames: u64,
    /// Integrated/short-term/peak streaming meter report.
    pub levels: StreamingMeterReport,
    /// Optional planar master retained for `--analyze`.
    pub retained: Option<RetainedMaster>,
}

/// Where a [`MasterWriter`] stores the rendered master.
pub trait MasterDestination: Sized {
    /// What the destination yields once every frame is written.
    type Finished;

    /// Appends one planar stereo chunk.
    ///
    /// # Errors
    /// Returns a human-readable error message when writing fails.
    fn write_stereo(&mut self, left: &[f32], right: &[f32]) -> Result<(), String>;
    /// Total stereo frames written so far.
    fn frames_written(&self) -> u64;
    /// Flushes and finalizes the destination.
    ///
    /// # Errors
    /// Returns a human-readable error message when finalization fails.
    fn finish(self) -> Result<Self::Finished, String>;
}

impl MasterDestination for EncodedAudioSink {
    type Finished = u64;

    fn write_stereo(&mut self, left: &[f32], right: &[f32]) -> Result<(), String> {
        Self::write_stereo(self, left, right).map_err(|err: RenderOutputError| err.to_string())
    }

    fn frames_written(&self) -> u64 {
        Self::frames_written(self)
    }

    fn finish(self) -> Result<u64, String> {
        self.finalize().map_err(|err| err.to_string())
    }
}

impl MasterDestination for MasterSpool {
    type Finished = SpooledMaster;

    fn write_stereo(&mut self, left: &[f32], right: &[f32]) -> Result<(), String> {
        Self::write_stereo(self, left, right)
            .map_err(|err| format!("writing the loudness spool failed: {err}"))
    }

    fn frames_written(&self) -> u64 {
        self.frames()
    }

    fn finish(self) -> Result<SpooledMaster, String> {
        Self::finish(self).map_err(|err| format!("flushing the loudness spool failed: {err}"))
    }
}

/// Feeds rendered chunks to a destination, the streaming meter, and (optionally) the retained
/// master, reporting progress on long renders.
#[derive(Debug)]
pub struct MasterWriter<D> {
    destination: D,
    meter: StreamingMasterMeter,
    retained: Option<RetainedMaster>,
    planar: RetainedMaster,
    sample_rate: f64,
    next_progress_secs: f64,
    total_secs: f64,
    started: Instant,
}

impl<D: MasterDestination> MasterWriter<D> {
    /// Creates a streaming master writer for `destination`.
    #[must_use]
    pub fn new(destination: D, sample_rate: f32, total_secs: f32, retain: bool) -> Self {
        Self {
            destination,
            meter: StreamingMasterMeter::new(sample_rate),
            retained: retain.then(RetainedMaster::default),
            planar: RetainedMaster::default(),
            sample_rate: f64::from(sample_rate),
            next_progress_secs: PROGRESS_REPORT_INTERVAL_SECS,
            total_secs: f64::from(total_secs),
            started: Instant::now(),
        }
    }

    /// Pushes one planar stereo chunk into the meter, optional retained buffer, and destination.
    ///
    /// # Errors
    /// Returns an error string if writing to `destination` fails.
    pub fn push(&mut self, left: &[f32], right: &[f32]) -> Result<(), String> {
        self.meter.push(left, right);
        if let Some(retained) = self.retained.as_mut() {
            retained.left.extend_from_slice(left);
            retained.right.extend_from_slice(right);
        }
        self.destination.write_stereo(left, right)?;
        let rendered_secs = self.destination.frames_written() as f64 / self.sample_rate;
        if rendered_secs >= self.next_progress_secs {
            let elapsed = self.started.elapsed().as_secs_f64().max(f64::EPSILON);
            eprintln!(
                "  ... {rendered_secs:.0}/{:.0} s rendered ({:.1}x realtime)",
                self.total_secs,
                rendered_secs / elapsed
            );
            self.next_progress_secs += PROGRESS_REPORT_INTERVAL_SECS;
        }
        Ok(())
    }

    /// De-interleaves and pushes an interleaved stereo chunk.
    ///
    /// # Errors
    /// Returns an error string if writing to `destination` fails.
    pub fn push_interleaved(&mut self, interleaved: &[f32]) -> Result<(), String> {
        let mut planar = core::mem::take(&mut self.planar);
        planar.left.clear();
        planar.right.clear();
        for [left, right] in interleaved.as_chunks::<{ STEREO_CHANNELS as usize }>().0 {
            planar.left.push(*left);
            planar.right.push(*right);
        }
        let pushed = self.push(&planar.left, &planar.right);
        self.planar = planar;
        pushed
    }

    /// Finalizes the destination and returns it with the master meter report.
    ///
    /// # Errors
    /// Returns an error string if finalizing `destination` fails.
    pub fn finish(
        self,
    ) -> Result<(D::Finished, StreamingMeterReport, Option<RetainedMaster>), String> {
        let levels = self.meter.report();
        let finished = self.destination.finish()?;
        Ok((finished, levels, self.retained))
    }
}

impl MasterWriter<EncodedAudioSink> {
    /// Finalizes an encoded master sink into a [`RenderOutcome`].
    ///
    /// # Errors
    /// Returns an error string if finalizing the encoder fails.
    pub fn finish_outcome(self) -> Result<RenderOutcome, String> {
        let (frames, levels, retained) = self.finish()?;
        Ok(RenderOutcome {
            frames,
            levels,
            retained,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_SAMPLE_RATE: u32 = 44_100;
    const WAV_HEADER_BYTES: u64 = 44;
    const PCM16_BYTES_PER_STEREO_FRAME: u64 = 4;

    #[test]
    fn format_follows_extension_case_insensitively() {
        assert_eq!(
            EncodedAudioFormat::from_path(Path::new("a.FLAC")),
            EncodedAudioFormat::Flac
        );
        assert_eq!(
            EncodedAudioFormat::from_path(Path::new("a.mp3")),
            EncodedAudioFormat::Mp3
        );
        assert_eq!(
            EncodedAudioFormat::from_path(Path::new("a.ogg")),
            EncodedAudioFormat::Ogg
        );
        assert_eq!(
            EncodedAudioFormat::from_path(Path::new("a")),
            EncodedAudioFormat::Wav
        );
    }

    #[test]
    fn chunked_wav_output_has_every_frame() {
        const CHUNKS: usize = 7;
        const CHUNK_FRAMES: usize = 1_000;
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("streamed.wav");
        let mut sink = EncodedAudioSink::create(&path, TEST_SAMPLE_RATE).expect("sink");
        let chunk = vec![0.25_f32; CHUNK_FRAMES];
        for _ in 0..CHUNKS {
            sink.write_stereo(&chunk, &chunk).expect("write");
        }
        let frames = sink.finalize().expect("finalize");
        assert_eq!(frames, (CHUNKS * CHUNK_FRAMES) as u64);
        let bytes = std::fs::metadata(&path).expect("metadata").len();
        assert_eq!(
            bytes,
            WAV_HEADER_BYTES + frames * PCM16_BYTES_PER_STEREO_FRAME
        );
    }

    // Default-feature `mp3`-disabled CLI & sink behavior (zero orphan files on `-o` and
    // `--export-melody`, plus lossless FLAC `--listen` excerpts) is executed end-to-end by
    // `release_licenses_and_readmes_test::default_feature_tona_render_cli_roundtrip` against
    // an un-unified `cargo build -p tonalang --bin tona-render` binary, because `[dev-dependencies]`
    // in this crate unify `mp3` across in-crate `#[test]` targets.
    #[test]
    fn ogg_description_documents_lossless_ogg_flac() {
        assert_eq!(
            EncodedAudioFormat::Ogg.description(),
            "Lossless Ogg-FLAC (16-bit, TPDF dither)"
        );
        let msg = RenderOutputError::Mp3FeatureDisabled.to_string();
        assert!(msg.contains("--features mp3"));
        assert!(msg.contains(".wav") && msg.contains(".flac") && msg.contains(".ogg"));
    }

    const SPOOL_TONE_HZ: f32 = 220.0;
    const SPOOL_TONE_AMPLITUDE: f32 = 0.1;
    const SPOOL_FRAMES: usize = 150_000;
    const SPOOL_WRITE_CHUNK_FRAMES: usize = 10_000;
    const SPOOL_GAIN_DB: f32 = 6.0;
    const SPOOL_SAMPLE_TOLERANCE: f32 = 1e-5;

    fn spool_tone(dir: &Path) -> (SpooledMaster, Vec<f32>) {
        let signal: Vec<f32> = (0..SPOOL_FRAMES)
            .map(|i| {
                SPOOL_TONE_AMPLITUDE
                    * (core::f32::consts::TAU * SPOOL_TONE_HZ * i as f32 / TEST_SAMPLE_RATE as f32)
                        .sin()
            })
            .collect();
        let mut spool = MasterSpool::create(&dir.join("master.f32")).expect("create spool");
        for chunk in signal.chunks(SPOOL_WRITE_CHUNK_FRAMES) {
            spool.write_stereo(chunk, chunk).expect("write spool");
        }
        assert_eq!(spool.frames(), SPOOL_FRAMES as u64);
        (spool.finish().expect("finish spool"), signal)
    }

    #[test]
    fn spool_replays_through_finalizer_sample_aligned() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (spooled, signal) = spool_tone(dir.path());
        let mut finalizer = LoudnessFinalizer::new(
            TEST_SAMPLE_RATE as f32,
            usize::from(STEREO_CHANNELS),
            SPOOL_GAIN_DB,
        );
        let mut replayed = Vec::new();
        let frames = spooled
            .replay_through(&mut finalizer, |chunk| {
                replayed.extend_from_slice(chunk);
                Ok::<(), io::Error>(())
            })
            .expect("replay");
        assert_eq!(frames, SPOOL_FRAMES as u64);
        assert_eq!(replayed.len(), SPOOL_FRAMES * usize::from(STEREO_CHANNELS));
        let linear_gain = 10_f32.powf(SPOOL_GAIN_DB / 20.0);
        for (index, (frame, &input)) in replayed
            .as_chunks::<{ STEREO_CHANNELS as usize }>()
            .0
            .iter()
            .zip(&signal)
            .enumerate()
        {
            for &sample in frame {
                assert!(
                    (sample - input * linear_gain).abs() < SPOOL_SAMPLE_TOLERANCE,
                    "frame {index}: {sample} vs {input}"
                );
            }
        }
    }

    #[test]
    fn spool_file_is_removed_after_use() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (spooled, _) = spool_tone(dir.path());
        let path = spooled.path.clone();
        assert!(path.exists());
        drop(spooled);
        assert!(!path.exists());
    }

    #[test]
    fn replay_stops_at_the_first_sink_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (spooled, _) = spool_tone(dir.path());
        let mut finalizer =
            LoudnessFinalizer::new(TEST_SAMPLE_RATE as f32, usize::from(STEREO_CHANNELS), 0.0);
        let outcome = spooled.replay_through(&mut finalizer, |_| Err("disk full"));
        assert!(
            matches!(outcome, Err(ReplayError::Sink("disk full"))),
            "{outcome:?}"
        );
    }
}
