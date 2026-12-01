use std::{collections::VecDeque, fs::File, io::Read, path::Path};

use tracing::debug;

use super::{
    DEFAULT_DURATION_FRAMES,
    mp4_mkv::{MatroskaStream, Mp4Stream},
    pixel_convert::{
        MAX_VIDEO_DIMENSION, MAX_VIDEO_FRAME_PIXELS, RgbaBufferPool, h264_frame_to_rgba,
        vp9_frame_to_rgba,
    },
    simple_formats::{AnnexBH264Stream, GifStream, IvfVp9Stream, Y4mStream},
};

pub const DEFAULT_WORKER_FPS: f64 = 24.0;
const HEADER_PROBE_BYTES: usize = 12;
const FTYP_OFFSET: usize = 4;
const FTYP_END: usize = 8;
const FTYP_MAGIC: &[u8] = b"ftyp";
const EBML_MAGIC: &[u8] = &[0x1A, 0x45, 0xDF, 0xA3];
const IVF_MAGIC: &[u8] = b"DKIF";
pub const IVF_VP9_FOURCC: [u8; 4] = *b"VP90";
const Y4M_MAGIC: &[u8] = b"YUV4MPEG2";
const GIF87A_MAGIC: &[u8] = b"GIF87a";
const GIF89A_MAGIC: &[u8] = b"GIF89a";
const ANNEX_B_START_4: &[u8] = &[0x00, 0x00, 0x00, 0x01];
const ANNEX_B_START_3: &[u8] = &[0x00, 0x00, 0x01];
pub const MKV_CODEC_H264: &str = "V_MPEG4/ISO/AVC";
pub const MKV_CODEC_VP9: &str = "V_VP9";
pub const NANOS_PER_SEC: f64 = 1_000_000_000.0;
pub const CENTISECONDS_PER_SEC: f64 = 100.0;
pub const DEFAULT_GIF_DELAY_CS: u64 = 10;
const MAX_IN_MEMORY_FILE_BYTES: u64 = 256 * 1024 * 1024;
pub const AVCC_LENGTH_MASK: u8 = 0x03;

const EXT_MP4: &str = "mp4";
const EXT_M4V: &str = "m4v";
const EXT_MOV: &str = "mov";
const EXT_MKV: &str = "mkv";
const EXT_WEBM: &str = "webm";
const EXT_IVF: &str = "ivf";
const EXT_Y4M: &str = "y4m";
const EXT_GIF: &str = "gif";
const EXT_H264: &str = "h264";
const EXT_264: &str = "264";

/// Probed stream metadata published to [`super::VideoData`].
#[derive(Clone, Copy, Debug)]
pub struct VideoStreamMetadata {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration_frames: u32,
}

/// One decoded `RGBA8` frame paired with its zero-based timeline frame index.
#[derive(Debug)]
pub struct DecodedRgbaFrame {
    pub frame_index: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ContainerFormat {
    Mp4,
    Matroska,
    Ivf,
    Y4m,
    Gif,
    AnnexBH264,
}

fn detect_container_format(path: &Path) -> Result<ContainerFormat, String> {
    let mut file = File::open(path).map_err(|err| format!("Failed to open video: {err}"))?;
    let mut header = [0u8; HEADER_PROBE_BYTES];
    let n = file
        .read(&mut header)
        .map_err(|err| format!("Failed to probe video header: {err}"))?;
    let slice = &header[..n];

    if slice.len() >= FTYP_END && &slice[FTYP_OFFSET..FTYP_END] == FTYP_MAGIC {
        return Ok(ContainerFormat::Mp4);
    }
    if slice.starts_with(EBML_MAGIC) {
        return Ok(ContainerFormat::Matroska);
    }
    if slice.starts_with(IVF_MAGIC) {
        return Ok(ContainerFormat::Ivf);
    }
    if slice.starts_with(Y4M_MAGIC) {
        return Ok(ContainerFormat::Y4m);
    }
    if slice.starts_with(GIF87A_MAGIC) || slice.starts_with(GIF89A_MAGIC) {
        return Ok(ContainerFormat::Gif);
    }
    if slice.starts_with(ANNEX_B_START_4) || slice.starts_with(ANNEX_B_START_3) {
        return Ok(ContainerFormat::AnnexBH264);
    }

    let ext = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some(EXT_MP4 | EXT_M4V | EXT_MOV) => Ok(ContainerFormat::Mp4),
        Some(EXT_MKV | EXT_WEBM) => Ok(ContainerFormat::Matroska),
        Some(EXT_IVF) => Ok(ContainerFormat::Ivf),
        Some(EXT_Y4M) => Ok(ContainerFormat::Y4m),
        Some(EXT_GIF) => Ok(ContainerFormat::Gif),
        Some(EXT_H264 | EXT_264) => Ok(ContainerFormat::AnnexBH264),
        _ => Err(format!(
            "Unsupported video container format for '{}'",
            path.display()
        )),
    }
}

const VP9_FRAME_MARKER_EXPECTED: u8 = 0b10;
const VP9_PROFILE_HIGH_3: u8 = 3;

/// Returns whether a VP9 packet begins with a non-existing-frame uncompressed keyframe header.
pub const fn is_vp9_keyframe_packet(packet: &[u8]) -> bool {
    let Some(&first) = packet.first() else {
        return false;
    };
    let marker = (first >> 6) & 0b11;
    if marker != VP9_FRAME_MARKER_EXPECTED {
        return false;
    }
    let profile_low = (first >> 5) & 1;
    let profile_high = (first >> 4) & 1;
    let profile = (profile_high << 1) | profile_low;
    let (show_existing, frame_type) = if profile == VP9_PROFILE_HIGH_3 {
        ((first >> 2) & 1, (first >> 1) & 1)
    } else {
        ((first >> 3) & 1, (first >> 2) & 1)
    };
    show_existing == 0 && frame_type == 0
}

pub fn make_vp9_decoder() -> vp9dec::Decoder {
    vp9dec::Decoder::with_limits(vp9dec::DecoderLimits {
        max_luma_samples: MAX_VIDEO_FRAME_PIXELS,
        max_width: MAX_VIDEO_DIMENSION,
        max_height: MAX_VIDEO_DIMENSION,
    })
}

pub fn read_bounded_file(path: &Path) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|err| format!("Failed to open video: {err}"))?;
    let meta = file
        .metadata()
        .map_err(|err| format!("Failed to read video metadata: {err}"))?;
    if meta.len() > MAX_IN_MEMORY_FILE_BYTES {
        return Err(format!(
            "Video file exceeds in-memory limit ({} > {MAX_IN_MEMORY_FILE_BYTES} bytes)",
            meta.len()
        ));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    let mut limited = file.take(MAX_IN_MEMORY_FILE_BYTES);
    limited
        .read_to_end(&mut bytes)
        .map_err(|err| format!("Failed to read video file: {err}"))?;
    Ok(bytes)
}

const H264_CHROMA_400: u32 = 0;
const H264_CHROMA_420: u32 = 1;
const H264_CHROMA_422: u32 = 2;
const H264_BIT_DEPTH_8: u32 = 8;
const H264_BIT_DEPTH_10: u32 = 10;

pub fn validate_h264_sps_nal(
    nal: &rust_h264::nal::NalUnit<'_>,
) -> Result<rust_h264::nal::SpsInfo, String> {
    let info = rust_h264::nal::parse_sps_info(nal)
        .map_err(|err| format!("Unsupported or invalid H.264 SPS: {err:?}"))?;
    if !matches!(
        info.chroma_format,
        H264_CHROMA_400 | H264_CHROMA_420 | H264_CHROMA_422
    ) {
        return Err(format!(
            "Unsupported H.264 chroma_format_idc={} (only 4:0:0, 4:2:0, and 4:2:2 are supported)",
            info.chroma_format
        ));
    }
    if !matches!(info.bit_depth_luma, H264_BIT_DEPTH_8 | H264_BIT_DEPTH_10)
        || info.bit_depth_chroma != info.bit_depth_luma
    {
        return Err(format!(
            "Unsupported H.264 bit depth luma={}/chroma={} (only 8-bit and 10-bit matching depths are supported)",
            info.bit_depth_luma, info.bit_depth_chroma
        ));
    }
    Ok(info)
}

fn feed_raw_nal_with_start_code(
    decoder: &mut rust_h264::decoder::OrderedDecoder,
    raw_nal: &[u8],
) -> Result<(), String> {
    let mut framed = Vec::with_capacity(ANNEX_B_START_4.len() + raw_nal.len());
    framed.extend_from_slice(ANNEX_B_START_4);
    framed.extend_from_slice(raw_nal);
    for nal in rust_h264::nal::parse_annex_b(&framed) {
        if nal.nal_unit_type == rust_h264::nal::NalUnitType::Sps {
            let _info = validate_h264_sps_nal(&nal)?;
        }
        decoder
            .decode_nal(&nal)
            .map_err(|err| format!("Unsupported or invalid H.264 parameter set: {err:?}"))?;
    }
    Ok(())
}

pub fn new_h264_decoder_with_params(
    sps_list: &[Vec<u8>],
    pps_list: &[Vec<u8>],
) -> Result<rust_h264::decoder::OrderedDecoder, String> {
    let mut decoder = rust_h264::decoder::OrderedDecoder::new();
    for sps in sps_list {
        feed_raw_nal_with_start_code(&mut decoder, sps)?;
    }
    for pps in pps_list {
        feed_raw_nal_with_start_code(&mut decoder, pps)?;
    }
    Ok(decoder)
}

pub fn new_h264_decoder_from_avcc_record(
    codec_private: &[u8],
) -> Result<(rust_h264::decoder::OrderedDecoder, usize), String> {
    let mut decoder = rust_h264::decoder::OrderedDecoder::new();
    let config = rust_h264::nal::parse_avcc_config(codec_private)
        .map_err(|err| format!("Invalid H.264 avcC codec private data: {err}"))?;
    for sps in &config.sps_nals {
        let _info = validate_h264_sps_nal(sps)?;
        decoder
            .decode_nal(sps)
            .map_err(|err| format!("Unsupported or invalid H.264 avcC SPS: {err:?}"))?;
    }
    for pps in &config.pps_nals {
        decoder
            .decode_nal(pps)
            .map_err(|err| format!("Unsupported or invalid H.264 avcC PPS: {err:?}"))?;
    }
    Ok((decoder, config.length_size))
}

pub fn recycle_pending_frames(pending: &mut VecDeque<DecodedRgbaFrame>, pool: &mut RgbaBufferPool) {
    while let Some(frame) = pending.pop_front() {
        pool.recycle(frame.rgba);
    }
}

pub fn push_decoded_h264_frames(
    frames: Vec<rust_h264::decoder::Frame>,
    min_emit_frame: u32,
    emit_frame_index: &mut u32,
    pending: &mut VecDeque<DecodedRgbaFrame>,
    pool: &mut RgbaBufferPool,
) {
    for frame in frames {
        let index = *emit_frame_index;
        *emit_frame_index = emit_frame_index.saturating_add(1);
        if index < min_emit_frame {
            continue;
        }
        match h264_frame_to_rgba(&frame, pool) {
            Ok(rgba) => pending.push_back(DecodedRgbaFrame {
                frame_index: index,
                rgba,
            }),
            Err(err) => debug!("Skipping H.264 frame {index} conversion error: {err}"),
        }
    }
}

pub fn push_decoded_vp9_chunk(
    decoder: &mut vp9dec::Decoder,
    chunk: &[u8],
    min_emit_frame: u32,
    emit_frame_index: &mut u32,
    pending: &mut VecDeque<DecodedRgbaFrame>,
    pool: &mut RgbaBufferPool,
) {
    match decoder.decode_frame(chunk) {
        Ok(decoded_list) => {
            for item in decoded_list {
                if let Some(frame) = item.frame {
                    let index = *emit_frame_index;
                    *emit_frame_index = emit_frame_index.saturating_add(1);
                    if index < min_emit_frame {
                        continue;
                    }
                    match vp9_frame_to_rgba(&frame, pool) {
                        Ok(rgba) => pending.push_back(DecodedRgbaFrame {
                            frame_index: index,
                            rgba,
                        }),
                        Err(err) => debug!("Skipping VP9 frame {index} conversion error: {err}"),
                    }
                }
            }
        }
        Err(err) => debug!("Skipping undecodable VP9 packet: {err:?}"),
    }
}

pub fn sanitize_fps(fps: f64) -> f64 {
    if fps.is_finite() && fps > 0.0 {
        fps
    } else {
        DEFAULT_WORKER_FPS
    }
}

pub fn duration_frames_from_seconds(seconds: f64, fps: f64) -> u32 {
    let raw = seconds * fps;
    if raw.is_finite() && raw > 0.0 {
        (raw.round() as u32).max(1)
    } else {
        DEFAULT_DURATION_FRAMES
    }
}

/// Pure-Rust container and codec decoder backend for [`super::video_worker`].
pub enum VideoDecoderBackend {
    Mp4(Box<Mp4Stream>),
    Matroska(Box<MatroskaStream>),
    IvfVp9(Box<IvfVp9Stream>),
    Y4m(Box<Y4mStream>),
    Gif(Box<GifStream>),
    AnnexBH264(Box<AnnexBH264Stream>),
}

impl VideoDecoderBackend {
    /// Opens a supported video file using pure-Rust demuxers and software decoders.
    pub fn open(path: &Path) -> Result<(Self, VideoStreamMetadata), String> {
        match detect_container_format(path)? {
            ContainerFormat::Mp4 => {
                let (stream, meta) = Mp4Stream::open(path)?;
                Ok((Self::Mp4(Box::new(stream)), meta))
            }
            ContainerFormat::Matroska => {
                let (stream, meta) = MatroskaStream::open(path)?;
                Ok((Self::Matroska(Box::new(stream)), meta))
            }
            ContainerFormat::Ivf => {
                let (stream, meta) = IvfVp9Stream::open(path)?;
                Ok((Self::IvfVp9(Box::new(stream)), meta))
            }
            ContainerFormat::Y4m => {
                let (stream, meta) = Y4mStream::open(path)?;
                Ok((Self::Y4m(Box::new(stream)), meta))
            }
            ContainerFormat::Gif => {
                let (stream, meta) = GifStream::open(path)?;
                Ok((Self::Gif(Box::new(stream)), meta))
            }
            ContainerFormat::AnnexBH264 => {
                let (stream, meta) = AnnexBH264Stream::open(path)?;
                Ok((Self::AnnexBH264(Box::new(stream)), meta))
            }
        }
    }

    /// Resets the decoder to the nearest keyframe at or before `target_frame`.
    pub fn seek(&mut self, target_frame: u32, pool: &mut RgbaBufferPool) -> Result<(), String> {
        match self {
            Self::Mp4(stream) => stream.seek(target_frame, pool),
            Self::Matroska(stream) => stream.seek(target_frame, pool),
            Self::IvfVp9(stream) => {
                stream.seek(target_frame, pool);
                Ok(())
            }
            Self::Y4m(stream) => stream.seek(target_frame),
            Self::Gif(stream) => stream.seek(),
            Self::AnnexBH264(stream) => stream.seek(target_frame, pool),
        }
    }

    /// Decodes the next display-ordered `RGBA8` frame at or after `min_emit_frame`.
    ///
    /// Pre-roll frames strictly below `min_emit_frame` update reference state without running
    /// YUV→RGBA conversion or allocating output buffers.
    pub fn next_frame(
        &mut self,
        min_emit_frame: u32,
        pool: &mut RgbaBufferPool,
    ) -> Option<DecodedRgbaFrame> {
        match self {
            Self::Mp4(stream) => stream.next_frame(min_emit_frame, pool),
            Self::Matroska(stream) => stream.next_frame(min_emit_frame, pool),
            Self::IvfVp9(stream) => stream.next_frame(min_emit_frame, pool),
            Self::Y4m(stream) => stream.next_frame(min_emit_frame, pool),
            Self::Gif(stream) => stream.next_frame(min_emit_frame, pool),
            Self::AnnexBH264(stream) => stream.next_frame(min_emit_frame, pool),
        }
    }
}
