//! Codec-free RIFF/WAVE layout parser and positional `pread` PCM streamer.

use alloc::vec::Vec;
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

use super::{
    StreamOpenError,
    pool::{DECODE_CHUNK_FRAMES, SeekableAudioSource, SourceReadStatus},
};
use crate::{
    dsp::simd::convert::{
        F32_FROM_I8, convert_i16_to_f32, convert_i24_packed_to_f32, convert_i32_to_f32,
    },
    spooling::{QueuedStreamFrame, StreamMetadata},
};

const RIFF_MAGIC: &[u8; 4] = b"RIFF";
const WAVE_MAGIC: &[u8; 4] = b"WAVE";
const FMT_CHUNK_ID: &[u8; 4] = b"fmt ";
const DATA_CHUNK_ID: &[u8; 4] = b"data";

const RIFF_HEADER_BYTES: usize = 12;
const CHUNK_HEADER_BYTES: usize = 8;
const MIN_FMT_CHUNK_BYTES: usize = 16;
const EXTENSIBLE_FMT_MIN_BYTES: usize = 40;
const EXTENSIBLE_SUBFORMAT_OFFSET: usize = 24;
const EXTENSIBLE_GUID_TAIL_OFFSET: usize = 26;
const MAX_FMT_CHUNK_BYTES: u32 = 65_536;

const WAV_FORMAT_PCM: u16 = 1;
const WAV_FORMAT_IEEE_FLOAT: u16 = 3;
const WAV_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

/// Standard trailing 14 bytes of `KSDATAFORMAT_SUBTYPE_PCM` / `KSDATAFORMAT_SUBTYPE_IEEE_FLOAT`.
const WAV_EXTENSIBLE_GUID_TAIL: [u8; 14] = [
    0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
];

const MAX_WAV_CHANNELS: u16 = 64;
const MAX_WAV_SAMPLE_RATE: u32 = 768_000;
const PCM_U8_SIGN_FLIP_MASK: u8 = 0x80;
const BITS_PER_BYTE: u16 = 8;
const BYTES_PER_U8: usize = 1;
const BYTES_PER_I16: usize = 2;
const BYTES_PER_I24: usize = 3;
const BYTES_PER_I32: usize = 4;
const BYTES_PER_F32: usize = 4;

/// Supported uncompressed RIFF/WAVE sample encodings for O(1) positional streaming.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WavSampleEncoding {
    /// Unsigned 8-bit integer PCM (`0..=255`, centered at `128`).
    PcmU8,
    /// Signed 16-bit little-endian integer PCM.
    PcmI16,
    /// Packed signed 24-bit little-endian integer PCM (`3` bytes/sample).
    PcmI24,
    /// Signed 32-bit little-endian integer PCM.
    PcmI32,
    /// 32-bit little-endian IEEE 754 floating-point PCM.
    Float32,
}

impl WavSampleEncoding {
    /// Returns the byte width of one sample in this encoding.
    #[inline]
    #[must_use]
    pub const fn bytes_per_sample(self) -> usize {
        match self {
            Self::PcmU8 => BYTES_PER_U8,
            Self::PcmI16 => BYTES_PER_I16,
            Self::PcmI24 => BYTES_PER_I24,
            Self::PcmI32 => BYTES_PER_I32,
            Self::Float32 => BYTES_PER_F32,
        }
    }

    /// Returns the bit depth of one sample in this encoding.
    #[inline]
    #[must_use]
    pub const fn bits_per_sample(self) -> u16 {
        (self.bytes_per_sample() as u16) * BITS_PER_BYTE
    }
}

/// On-disk byte geometry of an uncompressed PCM or IEEE Float32 RIFF/WAVE stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WavPcmLayout {
    /// Absolute byte offset of the first sample byte in the `data` chunk.
    pub data_offset: u64,
    /// Clamped byte length of the `data` chunk payload present on disk.
    pub data_len: u64,
    /// Number of interleaved audio channels.
    pub channels: u16,
    /// Native sample rate in Hz.
    pub sample_rate: u32,
    /// Byte stride between consecutive interleaved audio frames.
    pub block_align: u16,
    /// Uncompressed sample encoding.
    pub encoding: WavSampleEncoding,
}

impl WavPcmLayout {
    /// Returns the total number of complete audio frames available in the `data` chunk.
    #[inline]
    #[must_use]
    pub const fn total_frames(&self) -> u64 {
        let align = self.block_align as u64;
        match self.data_len.checked_div(align) {
            Some(frames) => frames,
            None => 0,
        }
    }

    /// Returns the expected packed byte width per frame (`channels * bytes_per_sample`).
    #[inline]
    #[must_use]
    pub const fn packed_frame_bytes(&self) -> usize {
        (self.channels as usize) * self.encoding.bytes_per_sample()
    }
}

/// Parses the RIFF/WAVE chunk table at `path` for uncompressed PCM / IEEE Float32 audio.
///
/// Supports arbitrary intervening chunks (`JUNK`, `LIST`, `fact`, `bext`, `smpl`, etc.)
/// with RIFF word-alignment padding, PCM 8/16/24/32-bit integer, IEEE 32-bit float, and
/// `WAVE_FORMAT_EXTENSIBLE` (`0xFFFE`) via its `SubFormat` GUID.
///
/// # Errors
/// Returns [`StreamOpenError::Io`] if the file cannot be opened/read, or
/// [`StreamOpenError::InvalidWav`] if the file is not uncompressed RIFF/WAVE PCM.
pub fn parse_wav_pcm_layout(path: &Path) -> Result<WavPcmLayout, StreamOpenError> {
    let mut file = File::open(path).map_err(StreamOpenError::Io)?;
    parse_wav_pcm_layout_from_file(&mut file)
}

#[derive(Debug, Clone, Copy)]
struct ParsedFmt {
    channels: u16,
    sample_rate: u32,
    block_align: u16,
    encoding: WavSampleEncoding,
}

pub(crate) fn parse_wav_pcm_layout_from_file(
    file: &mut File,
) -> Result<WavPcmLayout, StreamOpenError> {
    let file_len = file.metadata().map_err(StreamOpenError::Io)?.len();
    let mut riff = [0u8; RIFF_HEADER_BYTES];
    match file.read_exact(&mut riff) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => {
            return Err(StreamOpenError::InvalidWav("file shorter than RIFF header"));
        }
        Err(err) => return Err(StreamOpenError::Io(err)),
    }

    if &riff[0..4] != RIFF_MAGIC || &riff[8..12] != WAVE_MAGIC {
        return Err(StreamOpenError::InvalidWav("not a RIFF/WAVE file"));
    }

    let mut fmt: Option<ParsedFmt> = None;
    let mut data_span: Option<(u64, u64)> = None;

    loop {
        let mut header = [0u8; CHUNK_HEADER_BYTES];
        match file.read_exact(&mut header) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(err) => return Err(StreamOpenError::Io(err)),
        }
        let chunk_id = [header[0], header[1], header[2], header[3]];
        let chunk_size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
        let pad_byte = u64::from(chunk_size & 1);

        if &chunk_id == FMT_CHUNK_ID {
            fmt = Some(read_fmt_chunk(file, chunk_size)?);
            if pad_byte != 0 {
                let _pos = file
                    .seek(SeekFrom::Current(1))
                    .map_err(StreamOpenError::Io)?;
            }
            if data_span.is_some() {
                break;
            }
        } else if &chunk_id == DATA_CHUNK_ID {
            let offset = file.stream_position().map_err(StreamOpenError::Io)?;
            let clamped_len = u64::from(chunk_size).min(file_len.saturating_sub(offset));
            data_span = Some((offset, clamped_len));
            if fmt.is_some() {
                break;
            }
            let skip = u64::from(chunk_size).saturating_add(pad_byte);
            let next_pos = offset.saturating_add(skip);
            let _pos = file
                .seek(SeekFrom::Start(next_pos))
                .map_err(StreamOpenError::Io)?;
        } else {
            let offset = file.stream_position().map_err(StreamOpenError::Io)?;
            let skip = u64::from(chunk_size).saturating_add(pad_byte);
            let next_pos = offset.saturating_add(skip);
            if next_pos > file_len {
                break;
            }
            let _pos = file
                .seek(SeekFrom::Start(next_pos))
                .map_err(StreamOpenError::Io)?;
        }
    }

    let parsed_fmt = fmt.ok_or(StreamOpenError::InvalidWav("WAV file missing fmt chunk"))?;
    let (data_offset, data_len) =
        data_span.ok_or(StreamOpenError::InvalidWav("WAV file missing data chunk"))?;

    Ok(WavPcmLayout {
        data_offset,
        data_len,
        channels: parsed_fmt.channels,
        sample_rate: parsed_fmt.sample_rate,
        block_align: parsed_fmt.block_align,
        encoding: parsed_fmt.encoding,
    })
}

fn read_fmt_chunk(file: &mut File, chunk_size: u32) -> Result<ParsedFmt, StreamOpenError> {
    if (chunk_size as usize) < MIN_FMT_CHUNK_BYTES {
        return Err(StreamOpenError::InvalidWav("WAV fmt chunk too short"));
    }
    if chunk_size > MAX_FMT_CHUNK_BYTES {
        return Err(StreamOpenError::InvalidWav(
            "WAV fmt chunk exceeds maximum size",
        ));
    }

    let mut fmt_buf = alloc::vec![0u8; chunk_size as usize];
    match file.read_exact(&mut fmt_buf) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => {
            return Err(StreamOpenError::InvalidWav("truncated WAV fmt chunk"));
        }
        Err(err) => return Err(StreamOpenError::Io(err)),
    }

    let raw_tag = u16::from_le_bytes([fmt_buf[0], fmt_buf[1]]);
    let channels = u16::from_le_bytes([fmt_buf[2], fmt_buf[3]]);
    let sample_rate = u32::from_le_bytes([fmt_buf[4], fmt_buf[5], fmt_buf[6], fmt_buf[7]]);
    let block_align = u16::from_le_bytes([fmt_buf[12], fmt_buf[13]]);
    let bits_per_sample = u16::from_le_bytes([fmt_buf[14], fmt_buf[15]]);

    let effective_tag = if raw_tag == WAV_FORMAT_EXTENSIBLE {
        if fmt_buf.len() < EXTENSIBLE_FMT_MIN_BYTES {
            return Err(StreamOpenError::InvalidWav(
                "WAVE_FORMAT_EXTENSIBLE fmt chunk shorter than 40 bytes",
            ));
        }
        let guid_tail = &fmt_buf[EXTENSIBLE_GUID_TAIL_OFFSET..EXTENSIBLE_GUID_TAIL_OFFSET + 14];
        if guid_tail != WAV_EXTENSIBLE_GUID_TAIL {
            return Err(StreamOpenError::InvalidWav(
                "unsupported WAVE_FORMAT_EXTENSIBLE SubFormat GUID",
            ));
        }
        u16::from_le_bytes([
            fmt_buf[EXTENSIBLE_SUBFORMAT_OFFSET],
            fmt_buf[EXTENSIBLE_SUBFORMAT_OFFSET + 1],
        ])
    } else {
        raw_tag
    };

    let encoding = match (effective_tag, bits_per_sample) {
        (WAV_FORMAT_PCM, 8) => WavSampleEncoding::PcmU8,
        (WAV_FORMAT_PCM, 16) => WavSampleEncoding::PcmI16,
        (WAV_FORMAT_PCM, 24) => WavSampleEncoding::PcmI24,
        (WAV_FORMAT_PCM, 32) => WavSampleEncoding::PcmI32,
        (WAV_FORMAT_IEEE_FLOAT, 32) => WavSampleEncoding::Float32,
        _ => {
            return Err(StreamOpenError::InvalidWav(
                "unsupported WAV codec or bit depth for direct PCM streaming",
            ));
        }
    };

    if channels == 0 || channels > MAX_WAV_CHANNELS {
        return Err(StreamOpenError::InvalidMetadata(
            "invalid WAV channel count",
        ));
    }
    if sample_rate == 0 || sample_rate > MAX_WAV_SAMPLE_RATE {
        return Err(StreamOpenError::InvalidMetadata("invalid WAV sample rate"));
    }

    let min_block_align = channels.saturating_mul(encoding.bytes_per_sample() as u16);
    let resolved_block_align = if block_align == 0 {
        min_block_align
    } else if block_align < min_block_align {
        return Err(StreamOpenError::InvalidWav(
            "WAV block_align smaller than channels * bytes_per_sample",
        ));
    } else {
        block_align
    };

    Ok(ParsedFmt {
        channels,
        sample_rate,
        block_align: resolved_block_align,
        encoding,
    })
}

/// Positional exact read using `pread` on Unix and `seek_read` on Windows without mutating
/// the shared OS file offset.
#[cfg(unix)]
pub(crate) fn read_exact_at(file: &File, offset: u64, buf: &mut [u8]) -> io::Result<()> {
    use std::os::unix::fs::FileExt;
    file.read_exact_at(buf, offset)
}

#[cfg(windows)]
pub(crate) fn read_exact_at(file: &File, offset: u64, buf: &mut [u8]) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    let mut done = 0usize;
    while done < buf.len() {
        let pos = offset.saturating_add(done as u64);
        match file.seek_read(&mut buf[done..], pos) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "unexpected EOF during positional WAV read",
                ));
            }
            Ok(n) => done += n,
            // Interrupted positional reads are retried by the enclosing loop.
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn read_exact_at(file: &File, offset: u64, buf: &mut [u8]) -> io::Result<()> {
    let mut cloned = file.try_clone()?;
    let _pos = cloned.seek(SeekFrom::Start(offset))?;
    cloned.read_exact(buf)
}

/// O(1)-seekable uncompressed WAV source backed by positional file I/O and SIMD PCM converters.
#[derive(Debug)]
pub(crate) struct WavSeekableSource {
    file: File,
    layout: WavPcmLayout,
    next_frame: u64,
    raw_bytes: Vec<u8>,
    packed_bytes: Vec<u8>,
    i16_scratch: Vec<i16>,
    i32_scratch: Vec<i32>,
    f32_scratch: Vec<f32>,
}

impl WavSeekableSource {
    pub(crate) fn open(path: &Path) -> Result<Self, StreamOpenError> {
        let mut file = File::open(path).map_err(StreamOpenError::Io)?;
        let layout = parse_wav_pcm_layout_from_file(&mut file)?;
        Ok(Self {
            file,
            layout,
            next_frame: 0,
            raw_bytes: Vec::new(),
            packed_bytes: Vec::new(),
            i16_scratch: Vec::new(),
            i32_scratch: Vec::new(),
            f32_scratch: Vec::new(),
        })
    }

    fn decode_packed_bytes_to_f32(&mut self, packed: &[u8], sample_count: usize) {
        self.f32_scratch.resize(sample_count, 0.0);
        match self.layout.encoding {
            WavSampleEncoding::PcmU8 => {
                for (&byte, dst) in packed.iter().zip(self.f32_scratch.iter_mut()) {
                    let signed = (byte ^ PCM_U8_SIGN_FLIP_MASK) as i8;
                    *dst = f32::from(signed) * F32_FROM_I8;
                }
            }
            WavSampleEncoding::PcmI16 => {
                self.i16_scratch.clear();
                self.i16_scratch.reserve(sample_count);
                for chunk in packed.as_chunks::<BYTES_PER_I16>().0 {
                    self.i16_scratch.push(i16::from_le_bytes(*chunk));
                }
                convert_i16_to_f32(&self.i16_scratch, &mut self.f32_scratch);
            }
            WavSampleEncoding::PcmI24 => {
                convert_i24_packed_to_f32(packed, &mut self.f32_scratch);
            }
            WavSampleEncoding::PcmI32 => {
                self.i32_scratch.clear();
                self.i32_scratch.reserve(sample_count);
                for chunk in packed.as_chunks::<BYTES_PER_I32>().0 {
                    self.i32_scratch.push(i32::from_le_bytes(*chunk));
                }
                convert_i32_to_f32(&self.i32_scratch, &mut self.f32_scratch);
            }
            WavSampleEncoding::Float32 => {
                for (chunk, dst) in packed
                    .as_chunks::<BYTES_PER_F32>()
                    .0
                    .iter()
                    .zip(self.f32_scratch.iter_mut())
                {
                    *dst = f32::from_le_bytes(*chunk);
                }
            }
        }
    }
}

impl SeekableAudioSource for WavSeekableSource {
    fn metadata(&self) -> StreamMetadata {
        StreamMetadata {
            total_frames: Some(self.layout.total_frames()),
            sample_rate: self.layout.sample_rate,
            channels: self.layout.channels,
        }
    }

    fn seek_to_frame(&mut self, target_frame: u64) -> Result<(), StreamOpenError> {
        self.next_frame = target_frame.min(self.layout.total_frames());
        Ok(())
    }

    fn read_frames(
        &mut self,
        max_frames: usize,
        generation: u32,
        out: &mut Vec<QueuedStreamFrame>,
    ) -> Result<SourceReadStatus, StreamOpenError> {
        let total = self.layout.total_frames();
        if self.next_frame >= total || max_frames == 0 {
            return Ok(SourceReadStatus::Eof);
        }

        let remaining = total.saturating_sub(self.next_frame);
        let frames_to_read = (max_frames.min(DECODE_CHUNK_FRAMES) as u64).min(remaining) as usize;
        if frames_to_read == 0 {
            return Ok(SourceReadStatus::Eof);
        }

        let block_align = usize::from(self.layout.block_align);
        let byte_len = frames_to_read.saturating_mul(block_align);
        let file_offset = self
            .layout
            .data_offset
            .saturating_add(self.next_frame.saturating_mul(block_align as u64));

        self.raw_bytes.resize(byte_len, 0);
        read_exact_at(&self.file, file_offset, &mut self.raw_bytes).map_err(StreamOpenError::Io)?;

        let channels = usize::from(self.layout.channels);
        let sample_count = frames_to_read.saturating_mul(channels);
        let packed_frame_bytes = self.layout.packed_frame_bytes();

        if block_align == packed_frame_bytes {
            let mut raw = core::mem::take(&mut self.raw_bytes);
            self.decode_packed_bytes_to_f32(&raw, sample_count);
            raw.clear();
            self.raw_bytes = raw;
        } else {
            self.packed_bytes.clear();
            self.packed_bytes
                .reserve(frames_to_read.saturating_mul(packed_frame_bytes));
            for frame_bytes in self.raw_bytes.chunks_exact(block_align) {
                self.packed_bytes
                    .extend_from_slice(&frame_bytes[..packed_frame_bytes]);
            }
            let mut packed = core::mem::take(&mut self.packed_bytes);
            self.decode_packed_bytes_to_f32(&packed, sample_count);
            packed.clear();
            self.packed_bytes = packed;
        }

        let start_frame = self.next_frame;
        out.reserve(frames_to_read);
        if channels == 1 {
            for (i, &sample) in self.f32_scratch.iter().take(frames_to_read).enumerate() {
                out.push(QueuedStreamFrame::mono(
                    start_frame.saturating_add(i as u64),
                    generation,
                    sample,
                ));
            }
        } else {
            for (i, frame_samples) in self
                .f32_scratch
                .chunks_exact(channels)
                .take(frames_to_read)
                .enumerate()
            {
                out.push(QueuedStreamFrame::stereo(
                    start_frame.saturating_add(i as u64),
                    generation,
                    frame_samples[0],
                    frame_samples[1],
                ));
            }
        }

        self.next_frame = self.next_frame.saturating_add(frames_to_read as u64);
        if self.next_frame >= total {
            Ok(SourceReadStatus::Eof)
        } else {
            Ok(SourceReadStatus::FramesRead)
        }
    }
}
