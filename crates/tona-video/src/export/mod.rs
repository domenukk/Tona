//! Pure-Rust video container and image sequence exporters (`.y4m`, `.gif`, `.png`, `.mp4`).

mod mp4_mux;

use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};

use self::mp4_mux::{MIN_MP4_AUDIO_SAMPLE_RATE_HZ, mux_mp4_with_audio_spool};
pub use self::mp4_mux::{Mp4AudioSpool, Mp4VideoWriter};
use crate::pipeline::{RenderedVideoFrame, VideoError, VideoRenderConfig};

/// Output container format for video rendering.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VideoExportFormat {
    /// Uncompressed YUV4MPEG2 (`YUV420p` BT.709) stream (`.y4m`).
    Y4m,
    /// Animated 256-color paletted `.gif` file.
    Gif,
    /// Numbered `.png` frame directory or single `.png` snapshot.
    PngSequence,
    /// ISO Base Media File Format (`.mp4`) container.
    Mp4,
}

impl VideoExportFormat {
    /// Infers the export format from a target path's extension.
    #[must_use]
    pub fn from_path(path: &Path) -> Self {
        match path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("y4m") => Self::Y4m,
            Some("gif") => Self::Gif,
            Some("mp4" | "m4v" | "mov") => Self::Mp4,
            _ => Self::PngSequence,
        }
    }
}

/// Pure-Rust YUV4MPEG2 (`.y4m`) streaming video writer backed by the `y4m` crate.
pub struct Y4mVideoWriter<W: Write> {
    encoder: y4m::Encoder<W>,
    frames_written: u64,
}

impl<W: Write> std::fmt::Debug for Y4mVideoWriter<W> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Y4mVideoWriter")
            .field("frames_written", &self.frames_written)
            .finish_non_exhaustive()
    }
}

impl<W: Write> Y4mVideoWriter<W> {
    /// Creates a new `.y4m` encoder and immediately writes the `YUV4MPEG2` stream header.
    ///
    /// # Errors
    ///
    /// Returns [`VideoError`] if config validation or header writing fails.
    pub fn new(writer: W, config: VideoRenderConfig) -> Result<Self, VideoError> {
        config.validate()?;
        let (fps_num, fps_den) = fps_to_ratio(config.fps);
        let encoder = y4m::encode(
            config.width as usize,
            config.height as usize,
            y4m::Ratio::new(fps_num, fps_den),
        )
        .with_colorspace(y4m::Colorspace::C420)
        .write_header(writer)?;

        Ok(Self {
            encoder,
            frames_written: 0,
        })
    }

    /// Writes a rendered [`RenderedVideoFrame`]'s `YUV420p` planes into the `.y4m` stream.
    ///
    /// # Errors
    ///
    /// Returns [`VideoError::Y4m`] if the plane sizes do not match or an I/O error occurs.
    pub fn write_frame(&mut self, frame: &RenderedVideoFrame) -> Result<(), VideoError> {
        let y4m_frame = y4m::Frame::new([&frame.yuv420_y, &frame.yuv420_u, &frame.yuv420_v], None);
        self.encoder.write_frame(&y4m_frame)?;
        self.frames_written += 1;
        Ok(())
    }

    /// Returns the total number of frames written so far.
    #[must_use]
    pub const fn frames_written(&self) -> u64 {
        self.frames_written
    }
}

/// Pure-Rust animated `.gif` writer backed by the `gif` crate.
///
/// Frame durations use exact cumulative Bresenham centisecond scheduling
/// (`target_cs(i + 1) - emitted_cs`), producing repeating `[2, 1, 2]` delays at `60 FPS`
/// (`100 cs` exact per `60` frames, `0 cs` cumulative drift; note some legacy GIF viewers clamp
/// `1 cs` delays to `10 cs`), `[3, 4, 3]` at `30 FPS` (`200 cs` per `60` frames), and
/// `[4, 4, 5, 4, 4, 4]` at `24 FPS` (`250 cs` per `60` frames), keeping total timeline drift
/// strictly below `1 cs` across arbitrary-length renders.
pub struct GifVideoWriter<W: Write> {
    encoder: gif::Encoder<W>,
    width: u16,
    height: u16,
    fps_num: u128,
    fps_den: u128,
    emitted_cs: u64,
    scratch_rgba: Vec<u8>,
    frames_written: u64,
}

impl<W: Write> std::fmt::Debug for GifVideoWriter<W> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GifVideoWriter")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("fps_num", &self.fps_num)
            .field("fps_den", &self.fps_den)
            .field("emitted_cs", &self.emitted_cs)
            .field("frames_written", &self.frames_written)
            .finish_non_exhaustive()
    }
}

impl<W: Write> GifVideoWriter<W> {
    /// Creates a new animated `.gif` encoder with infinite loop repeat and exact cumulative
    /// centisecond frame timing.
    ///
    /// # Errors
    ///
    /// Returns [`VideoError`] if dimensions exceed `u16::MAX` or GIF header initialization fails.
    pub fn new(writer: W, config: VideoRenderConfig) -> Result<Self, VideoError> {
        config.validate()?;
        let width = u16::try_from(config.width).map_err(|err| {
            VideoError::InvalidConfig(format!(
                "GIF width {} exceeds u16::MAX ({err})",
                config.width
            ))
        })?;
        let height = u16::try_from(config.height).map_err(|err| {
            VideoError::InvalidConfig(format!(
                "GIF height {} exceeds u16::MAX ({err})",
                config.height
            ))
        })?;
        let (fps_num, fps_den) = fps_to_ratio(config.fps);
        let mut encoder = gif::Encoder::new(writer, width, height, &[])?;
        encoder.set_repeat(gif::Repeat::Infinite)?;
        Ok(Self {
            encoder,
            width,
            height,
            fps_num: (fps_num.max(1)) as u128,
            fps_den: (fps_den.max(1)) as u128,
            emitted_cs: 0,
            scratch_rgba: Vec::new(),
            frames_written: 0,
        })
    }

    /// Computes the next frame's exact Bresenham centisecond delay (`target_cs(i + 1) - emitted_cs`).
    #[inline]
    fn next_frame_delay_cs(&mut self) -> u16 {
        crate::gif_encoder::next_bresenham_gif_delay_cs(
            self.frames_written,
            self.fps_num,
            self.fps_den,
            &mut self.emitted_cs,
        )
    }

    /// Quantizes and writes a single `RGBA8` frame into the animated GIF stream.
    ///
    /// Applies a subtle $4\times 4$ Bayer ordered dither before `NeuQuant` palette learning
    /// to eliminate 8-bit to 256-color contour banding in dark HDR bloom gradients.
    ///
    /// # Errors
    ///
    /// Returns [`VideoError::Gif`] if encoding fails.
    pub fn write_frame(&mut self, frame: &RenderedVideoFrame) -> Result<(), VideoError> {
        const BAYER_4X4: [[i16; 4]; 4] = [
            [-7, 1, -5, 3],
            [5, -3, 7, -1],
            [-4, 4, -6, 2],
            [8, 0, 6, -2],
        ];
        const RGBA_STRIDE: usize = 4;
        const OPAQUE_ALPHA: u8 = 255;
        const NEUQUANT_SPEED: i32 = 3;

        let w = usize::from(self.width);
        let h = usize::from(self.height);
        self.scratch_rgba.clear();
        self.scratch_rgba.extend_from_slice(&frame.rgba8);
        for y in 0..h {
            let bayer_row = &BAYER_4X4[y & 3];
            let row_base = y * w * RGBA_STRIDE;
            for x in 0..w {
                let dither = bayer_row[x & 3] >> 2;
                let px = row_base + x * RGBA_STRIDE;
                if px + 3 < self.scratch_rgba.len() {
                    self.scratch_rgba[px] =
                        (i16::from(self.scratch_rgba[px]) + dither).clamp(0, 255) as u8;
                    self.scratch_rgba[px + 1] =
                        (i16::from(self.scratch_rgba[px + 1]) + dither).clamp(0, 255) as u8;
                    self.scratch_rgba[px + 2] =
                        (i16::from(self.scratch_rgba[px + 2]) + dither).clamp(0, 255) as u8;
                    self.scratch_rgba[px + 3] = OPAQUE_ALPHA;
                }
            }
        }
        let mut gif_frame = gif::Frame::from_rgba_speed(
            self.width,
            self.height,
            &mut self.scratch_rgba,
            NEUQUANT_SPEED,
        );
        gif_frame.delay = self.next_frame_delay_cs();
        self.encoder.write_frame(&gif_frame)?;
        self.frames_written += 1;
        Ok(())
    }

    /// Returns the total number of frames written so far.
    #[must_use]
    pub const fn frames_written(&self) -> u64 {
        self.frames_written
    }
}

/// Pure-Rust `.png` frame sequence writer backed by the `png` crate.
#[derive(Debug)]
pub struct PngSequenceWriter {
    base_path: PathBuf,
    single_file_mode: bool,
    frames_written: u64,
}

impl PngSequenceWriter {
    /// Creates a new PNG sequence writer targeting `base_path`.
    ///
    /// If `base_path` has a `.png` extension (`single_file_mode`), frames are written directly
    /// to `base_path` so the final rendered frame (after audio/waterfall warm-up) is saved at
    /// `base_path`. Otherwise `base_path` is treated as a directory containing `frame_000000.png`,
    /// `frame_000001.png`, etc.
    ///
    /// # Errors
    ///
    /// Returns [`VideoError::Io`] if creating the target directory fails.
    pub fn new(base_path: &Path) -> Result<Self, VideoError> {
        let single_file_mode = base_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("png"));
        if single_file_mode {
            if let Some(parent) = base_path.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent)?;
            }
        } else {
            fs::create_dir_all(base_path)?;
        }
        Ok(Self {
            base_path: base_path.to_path_buf(),
            single_file_mode,
            frames_written: 0,
        })
    }

    /// Writes a single `RGBA8` frame as an 8-bit RGBA PNG file.
    ///
    /// # Errors
    ///
    /// Returns [`VideoError`] if file creation or PNG encoding fails.
    pub fn write_frame(&mut self, frame: &RenderedVideoFrame) -> Result<PathBuf, VideoError> {
        let target_path = if self.single_file_mode {
            self.base_path.clone()
        } else {
            self.base_path
                .join(format!("frame_{:06}.png", self.frames_written))
        };

        let file = File::create(&target_path)?;
        let buf_writer = BufWriter::new(file);
        let mut encoder = png::Encoder::new(buf_writer, frame.width, frame.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&frame.rgba8)?;
        self.frames_written += 1;
        Ok(target_path)
    }

    /// Returns the total number of frames written so far.
    #[must_use]
    pub const fn frames_written(&self) -> u64 {
        self.frames_written
    }
}

/// Unified file-backed video exporter dispatching to `.y4m`, `.gif`, `.png`, or `.mp4`.
#[derive(Debug)]
pub enum VideoFileExporter {
    /// Streaming `.y4m` file writer.
    Y4m(Y4mVideoWriter<BufWriter<File>>),
    /// Animated `.gif` file writer.
    Gif(GifVideoWriter<BufWriter<File>>),
    /// Directory or single-file `.png` writer.
    Png(PngSequenceWriter),
    /// ISO Base Media File Format `.mp4` writer with constant-RAM streaming audio spool.
    Mp4 {
        /// Underlying pure-Rust H.264 MP4 container writer.
        writer: Mp4VideoWriter<BufWriter<File>>,
        /// Destination file path on disk.
        target_path: PathBuf,
        /// Optional RAII `.f32le` disk spool holding streamed stereo PCM for AAC muxing.
        audio_spool: Option<Mp4AudioSpool>,
    },
}

impl VideoFileExporter {
    /// Opens a file-backed video exporter for `path` and `config`.
    ///
    /// # Errors
    ///
    /// Returns [`VideoError`] if opening the target path or writing headers fails.
    pub fn from_path(path: &Path, config: VideoRenderConfig) -> Result<Self, VideoError> {
        let format = VideoExportFormat::from_path(path);
        if format != VideoExportFormat::PngSequence
            && let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        match format {
            VideoExportFormat::Y4m => {
                let file = BufWriter::new(File::create(path)?);
                Ok(Self::Y4m(Y4mVideoWriter::new(file, config)?))
            }
            VideoExportFormat::Gif => {
                let file = BufWriter::new(File::create(path)?);
                Ok(Self::Gif(GifVideoWriter::new(file, config)?))
            }
            VideoExportFormat::PngSequence => Ok(Self::Png(PngSequenceWriter::new(path)?)),
            VideoExportFormat::Mp4 => {
                let file = BufWriter::new(File::create(path)?);
                Ok(Self::Mp4 {
                    writer: Mp4VideoWriter::new(file, config)?,
                    target_path: path.to_path_buf(),
                    audio_spool: None,
                })
            }
        }
    }

    /// Returns `true` if this exporter consumes the `RGBA8` plane (`.gif`, `.png`).
    #[must_use]
    pub const fn needs_rgba(&self) -> bool {
        matches!(self, Self::Gif(_) | Self::Png(_))
    }

    /// Returns `true` if this exporter consumes the planar `YUV420p` planes (`.y4m`, `.mp4`).
    #[must_use]
    pub const fn needs_yuv420(&self) -> bool {
        matches!(self, Self::Y4m(_) | Self::Mp4 { .. })
    }

    /// Returns the active on-disk `.f32le` audio spool path when exporting `.mp4` with audio.
    #[must_use]
    pub fn audio_spool_path(&self) -> Option<&Path> {
        match self {
            Self::Mp4 {
                audio_spool: Some(spool),
                ..
            } => Some(spool.path()),
            _ => None,
        }
    }

    /// Streams one stereo PCM chunk (`left`, `right`, `sample_rate`) into the constant-RAM
    /// [`Mp4AudioSpool`] when targeting `.mp4`; returns `Ok(())` immediately for `.y4m`/`.gif`/`.png`.
    ///
    /// # Errors
    ///
    /// Returns [`VideoError`] if creating or writing the `.f32le` spool fails, or if `sample_rate`
    /// changes mid-stream.
    pub fn push_stereo_audio_chunk(
        &mut self,
        left: &[f32],
        right: &[f32],
        sample_rate: u32,
    ) -> Result<(), VideoError> {
        let Self::Mp4 {
            target_path,
            audio_spool,
            ..
        } = self
        else {
            return Ok(());
        };
        let n = left.len().min(right.len());
        if n == 0 {
            return Ok(());
        }
        let clamped_sr = sample_rate.max(MIN_MP4_AUDIO_SAMPLE_RATE_HZ);
        let spool = if let Some(existing) = audio_spool {
            if existing.sample_rate() != clamped_sr {
                return Err(VideoError::InvalidConfig(format!(
                    "MP4 audio spool sample rate changed mid-stream ({} Hz -> {clamped_sr} Hz)",
                    existing.sample_rate()
                )));
            }
            existing
        } else {
            let created = Mp4AudioSpool::create_unique_for(target_path, clamped_sr)?;
            audio_spool.insert(created)
        };
        spool.push_stereo_chunk(&left[..n], &right[..n])?;
        Ok(())
    }

    /// Replaces any attached stereo PCM audio with `(left, right, sample_rate)` by resetting and
    /// streaming into the constant-RAM [`Mp4AudioSpool`].
    pub fn attach_stereo_audio(&mut self, left: &[f32], right: &[f32], sample_rate: u32) {
        if let Self::Mp4 { audio_spool, .. } = self {
            *audio_spool = None;
            if let Err(err) = self.push_stereo_audio_chunk(left, right, sample_rate) {
                std::eprintln!(
                    "[tona_video] Warning: failed to spool attached stereo audio for MP4 mux: {err}"
                );
            }
        }
    }

    /// Writes a rendered frame to the active container or image sequence.
    ///
    /// # Errors
    ///
    /// Returns [`VideoError`] if encoding or writing fails.
    pub fn write_frame(&mut self, frame: &RenderedVideoFrame) -> Result<(), VideoError> {
        match self {
            Self::Y4m(w) => w.write_frame(frame),
            Self::Gif(w) => w.write_frame(frame),
            Self::Png(w) => {
                w.write_frame(frame)?;
                Ok(())
            }
            Self::Mp4 { writer, .. } => writer.write_frame(frame),
        }
    }

    /// Finalizes the video stream and returns the total number of frames written.
    ///
    /// When exporting `.mp4` with spooled stereo audio, muxes the rendered video stream and
    /// spooled audio into an H.264 (`yuv420p`) + 256 kbps stereo AAC `.mp4` with `+faststart`,
    /// unlinking the temporary `.f32le` spool unconditionally.
    ///
    /// # Errors
    ///
    /// Returns [`VideoError`] if flushing or writing the container trailer fails.
    pub fn finish(self) -> Result<u64, VideoError> {
        match self {
            Self::Y4m(w) => Ok(w.frames_written()),
            Self::Gif(w) => Ok(w.frames_written()),
            Self::Png(w) => Ok(w.frames_written()),
            Self::Mp4 {
                writer,
                target_path,
                audio_spool,
            } => {
                let frames = writer.finish()?;
                if let Some(spool) = audio_spool
                    && spool.frames_written() > 0
                    && frames > 0
                {
                    mux_mp4_with_audio_spool(&target_path, spool)?;
                }
                Ok(frames)
            }
        }
    }
}

fn fps_to_ratio(fps: f32) -> (usize, usize) {
    let rounded = fps.round();
    if (fps - 59.94).abs() < 0.005 {
        (60_000, 1001)
    } else if (fps - 29.97).abs() < 0.005 {
        (30_000, 1001)
    } else if (fps - 23.976).abs() < 0.005 {
        (24_000, 1001)
    } else if (fps - rounded).abs() < 1e-3 {
        ((rounded as usize).max(1), 1)
    } else {
        (((fps * 1000.0).round() as usize).max(1), 1000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_gif_frame_delays_cs(gif_bytes: &[u8]) -> Vec<u16> {
        let mut opts = gif::DecodeOptions::new();
        opts.set_color_output(gif::ColorOutput::Indexed);
        let mut decoder = opts.read_info(gif_bytes).expect("valid GIF header");
        let mut delays = Vec::new();
        while let Some(frame) = decoder
            .read_next_frame()
            .expect("valid GIF animation frame")
        {
            delays.push(frame.delay);
        }
        delays
    }

    fn make_solid_frame(width: u32, height: u32, idx: u8) -> RenderedVideoFrame {
        let pixel_count = (width as usize) * (height as usize);
        let mut rgba8 = vec![0_u8; pixel_count * 4];
        for px in 0..pixel_count {
            rgba8[px * 4] = idx.wrapping_mul(7);
            rgba8[px * 4 + 1] = idx.wrapping_mul(3);
            rgba8[px * 4 + 2] = 128;
            rgba8[px * 4 + 3] = 255;
        }
        let chroma_count = ((width / 2) as usize) * ((height / 2) as usize);
        RenderedVideoFrame {
            frame_index: u64::from(idx),
            width,
            height,
            rgba8,
            yuv420_y: vec![64_u8.wrapping_add(idx); pixel_count],
            yuv420_u: vec![128_u8; chroma_count],
            yuv420_v: vec![128_u8; chroma_count],
        }
    }

    #[test]
    fn test_gif_writer_exact_cumulative_timing_at_60_30_and_24_fps() {
        const FRAME_COUNT: usize = 60;
        const TEST_W: u32 = 8;
        const TEST_H: u32 = 8;

        for (fps, expected_total_cs) in [(60.0_f32, 100_u32), (30.0, 200), (24.0, 250)] {
            let config = VideoRenderConfig {
                width: TEST_W,
                height: TEST_H,
                fps,
                ..VideoRenderConfig::default()
            };
            let mut bytes = Vec::new();
            {
                let mut writer = GifVideoWriter::new(&mut bytes, config).expect("init GifWriter");
                for i in 0..FRAME_COUNT {
                    writer
                        .write_frame(&make_solid_frame(TEST_W, TEST_H, i as u8))
                        .expect("write GIF frame");
                }
                assert_eq!(writer.frames_written(), FRAME_COUNT as u64);
            }
            let delays = decode_gif_frame_delays_cs(&bytes);
            assert_eq!(delays.len(), FRAME_COUNT);
            assert!(
                delays.iter().all(|&d| d >= 1),
                "Every GIF frame delay must be >= 1 cs at {fps} FPS: {delays:?}"
            );
            let total_cs: u32 = delays.iter().map(|&d| u32::from(d)).sum();
            let drift_cs = (f64::from(total_cs) - f64::from(expected_total_cs)).abs();
            assert!(
                drift_cs < 1.0,
                "GIF timing drift at {fps} FPS over {FRAME_COUNT} frames: total={total_cs} cs vs expected={expected_total_cs} cs (drift={drift_cs} cs)"
            );
        }
    }

    struct ScopedTestDir(PathBuf);

    impl ScopedTestDir {
        fn new(label: &str) -> Self {
            static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let dir = std::env::temp_dir().join(format!(
                "tona_video_{label}_{}_{}",
                std::process::id(),
                SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).expect("create scoped test dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for ScopedTestDir {
        fn drop(&mut self) {
            if let Err(err) = fs::remove_dir_all(&self.0)
                && err.kind() != std::io::ErrorKind::NotFound
            {
                std::eprintln!("test dir cleanup note: {err}");
            }
        }
    }

    #[test]
    fn test_mp4_audio_spool_exclusive_clamping_and_raii_cleanup_on_drop_and_finish() {
        const SAMPLE_RATE: u32 = 48_000;
        let dir = ScopedTestDir::new("mp4_audio_spool");
        let target = dir.path().join("clip.mp4");

        // 1. Concurrent spools for the same target never collide, clamp samples, and unlink on drop.
        let spool_a_path;
        let spool_b_path;
        {
            let mut spool_a =
                Mp4AudioSpool::create_unique_for(&target, SAMPLE_RATE).expect("spool A");
            let mut spool_b =
                Mp4AudioSpool::create_unique_for(&target, SAMPLE_RATE).expect("spool B");
            assert_ne!(spool_a.path(), spool_b.path());
            spool_a_path = spool_a.path().to_path_buf();
            spool_b_path = spool_b.path().to_path_buf();

            spool_a
                .push_stereo_chunk(&[-1.5, 0.25, f32::NAN], &[1.75, -0.5, f32::INFINITY])
                .expect("write chunk A");
            spool_b
                .push_stereo_chunk(&[0.1; 600], &[-0.1; 600])
                .expect("write multi-block chunk B");
            assert_eq!(spool_a.frames_written(), 3);
            assert_eq!(spool_b.frames_written(), 600);

            spool_a.flush_and_close().expect("flush A");
            let raw = fs::read(&spool_a_path).expect("read spooled bytes");
            let decoded: Vec<f32> = raw
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect();
            assert_eq!(decoded, vec![-1.0, 1.0, 0.25, -0.5, 0.0, 0.0]);
        }
        assert!(
            !spool_a_path.exists() && !spool_b_path.exists(),
            "Mp4AudioSpool Drop must close and unlink all .f32le temp files"
        );

        // 2. VideoFileExporter cleans up spool on early Drop AND on normal finish(), and no-ops on Y4M.
        let cfg = VideoRenderConfig {
            width: 32,
            height: 32,
            fps: 10.0,
            ..VideoRenderConfig::default()
        };
        let y4m_path = dir.path().join("silent.y4m");
        let mut y4m_exp = VideoFileExporter::from_path(&y4m_path, cfg).expect("open y4m");
        y4m_exp
            .push_stereo_audio_chunk(&[0.2; 128], &[0.2; 128], SAMPLE_RATE)
            .expect("y4m audio chunk no-op");
        assert!(y4m_exp.audio_spool_path().is_none());

        let aborted_spool_path = {
            let mut mp4_abort = VideoFileExporter::from_path(&target, cfg).expect("open mp4");
            mp4_abort
                .push_stereo_audio_chunk(&[0.3; 256], &[-0.3; 256], SAMPLE_RATE)
                .expect("push mp4 audio");
            let p = mp4_abort
                .audio_spool_path()
                .expect("spool active")
                .to_path_buf();
            assert!(p.exists());
            p
        };
        assert!(
            !aborted_spool_path.exists(),
            "Aborted VideoFileExporter must unlink its .f32le spool on Drop"
        );

        let mut mp4_ok = VideoFileExporter::from_path(&target, cfg).expect("open mp4 finish");
        for idx in 0..3_u8 {
            mp4_ok
                .write_frame(&make_solid_frame(32, 32, idx))
                .expect("write mp4 frame");
        }
        for _ in 0..20 {
            mp4_ok
                .push_stereo_audio_chunk(&[0.2; 256], &[-0.2; 256], SAMPLE_RATE)
                .expect("stream mp4 audio chunk");
        }
        let finish_spool_path = mp4_ok
            .audio_spool_path()
            .expect("spool active")
            .to_path_buf();
        let written = mp4_ok.finish().expect("finish mp4");
        assert_eq!(written, 3);
        assert!(
            !finish_spool_path.exists(),
            "finish() must unlink .f32le spool"
        );
        assert!(fs::metadata(&target).expect("mp4 exists").len() > 64);
    }
}
