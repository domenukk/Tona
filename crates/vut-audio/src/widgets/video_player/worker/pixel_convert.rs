use std::borrow::Cow;

use yuv::{
    YuvGrayImage, YuvPlanarImage, YuvRange, YuvStandardMatrix, yuv400_to_rgba, yuv420_to_rgba,
    yuv422_to_rgba, yuv444_to_rgba,
};

pub const RGBA_CHANNELS: usize = 4;
pub const MAX_VIDEO_DIMENSION: u32 = 16_384;
pub const MAX_VIDEO_FRAME_PIXELS: u64 = 33_554_432;
const HD_MIN_WIDTH: u32 = 1280;
const HD_MIN_HEIGHT: u32 = 720;
const BIT_DEPTH_8: u8 = 8;
const BIT_DEPTH_10: u8 = 10;
const BIT_DEPTH_12: u8 = 12;
const MAX_U8_SAMPLE: u16 = 255;
const MAX_POOLED_RGBA_BUFFERS: usize = 16;

/// Reusable pool of packed `RGBA8` frame buffers to avoid repeated `mmap`/`munmap` churn.
#[derive(Debug, Default)]
pub struct RgbaBufferPool {
    free: Vec<Vec<u8>>,
}

impl RgbaBufferPool {
    /// Returns a buffer of length `len`, reusing a previously recycled allocation when available.
    pub fn checkout(&mut self, len: usize) -> Vec<u8> {
        if let Some(mut buf) = self.free.pop() {
            if buf.len() != len {
                buf.resize(len, 0);
            }
            return buf;
        }
        vec![0u8; len]
    }

    /// Returns a frame buffer to the pool up to the bounded slot limit.
    pub fn recycle(&mut self, buf: Vec<u8>) {
        if self.free.len() < MAX_POOLED_RGBA_BUFFERS && !buf.is_empty() {
            self.free.push(buf);
        }
    }
}

/// Byte layout for one raw `YUV4MPEG2` frame payload (`Y`, `U`, `V` concatenated).
#[derive(Clone, Copy, Debug)]
pub struct Y4mPlaneLayout {
    pub y_bytes: usize,
    pub uv_bytes: usize,
    pub total_bytes: usize,
    subsampling: ChromaSubsampling,
    bit_depth: u8,
    range: YuvRange,
}

/// Computes exact byte sizes for a `y4m` frame payload from its stream header parameters.
pub fn y4m_plane_layout(
    width: u32,
    height: u32,
    colorspace: y4m::Colorspace,
) -> Result<Y4mPlaneLayout, String> {
    let _rgba_len = validate_dimensions(width, height)?;
    let (subsampling, bit_depth, range) = match colorspace {
        y4m::Colorspace::Cmono => (ChromaSubsampling::Yuv400, BIT_DEPTH_8, YuvRange::Limited),
        y4m::Colorspace::Cmono12 => (ChromaSubsampling::Yuv400, BIT_DEPTH_12, YuvRange::Limited),
        y4m::Colorspace::C420 | y4m::Colorspace::C420paldv | y4m::Colorspace::C420mpeg2 => {
            (ChromaSubsampling::Yuv420, BIT_DEPTH_8, YuvRange::Limited)
        }
        y4m::Colorspace::C420jpeg => (ChromaSubsampling::Yuv420, BIT_DEPTH_8, YuvRange::Full),
        y4m::Colorspace::C420p10 => (ChromaSubsampling::Yuv420, BIT_DEPTH_10, YuvRange::Limited),
        y4m::Colorspace::C420p12 => (ChromaSubsampling::Yuv420, BIT_DEPTH_12, YuvRange::Limited),
        y4m::Colorspace::C422 => (ChromaSubsampling::Yuv422, BIT_DEPTH_8, YuvRange::Limited),
        y4m::Colorspace::C422p10 => (ChromaSubsampling::Yuv422, BIT_DEPTH_10, YuvRange::Limited),
        y4m::Colorspace::C422p12 => (ChromaSubsampling::Yuv422, BIT_DEPTH_12, YuvRange::Limited),
        y4m::Colorspace::C444 => (ChromaSubsampling::Yuv444, BIT_DEPTH_8, YuvRange::Limited),
        y4m::Colorspace::C444p10 => (ChromaSubsampling::Yuv444, BIT_DEPTH_10, YuvRange::Limited),
        y4m::Colorspace::C444p12 => (ChromaSubsampling::Yuv444, BIT_DEPTH_12, YuvRange::Limited),
        other => return Err(format!("Unsupported Y4M colorspace: {other:?}")),
    };
    let bytes_per_sample = if bit_depth > BIT_DEPTH_8 {
        2usize
    } else {
        1usize
    };
    let y_samples = (width as usize) * (height as usize);
    let uv_samples = match subsampling {
        ChromaSubsampling::Yuv400 => 0,
        ChromaSubsampling::Yuv420 => (width.div_ceil(2) as usize) * (height.div_ceil(2) as usize),
        ChromaSubsampling::Yuv422 => (width.div_ceil(2) as usize) * (height as usize),
        ChromaSubsampling::Yuv440 => (width as usize) * (height.div_ceil(2) as usize),
        ChromaSubsampling::Yuv444 => y_samples,
    };
    let y_bytes = y_samples
        .checked_mul(bytes_per_sample)
        .ok_or_else(|| "Y4M luma plane byte size overflow".to_string())?;
    let uv_bytes = uv_samples
        .checked_mul(bytes_per_sample)
        .ok_or_else(|| "Y4M chroma plane byte size overflow".to_string())?;
    let total_bytes = uv_bytes
        .checked_mul(2)
        .and_then(|uv_total| y_bytes.checked_add(uv_total))
        .ok_or_else(|| "Y4M total payload byte size overflow".to_string())?;
    Ok(Y4mPlaneLayout {
        y_bytes,
        uv_bytes,
        total_bytes,
        subsampling,
        bit_depth,
        range,
    })
}

/// Validates frame dimensions against zero-size and OOM limits, returning packed RGBA byte size.
pub fn validate_dimensions(width: u32, height: u32) -> Result<usize, String> {
    if width == 0 || height == 0 {
        return Err("Video has zero dimensions".to_string());
    }
    if width > MAX_VIDEO_DIMENSION || height > MAX_VIDEO_DIMENSION {
        return Err(format!(
            "Video dimensions {width}x{height} exceed limit {MAX_VIDEO_DIMENSION}"
        ));
    }
    let pixel_count = u64::from(width) * u64::from(height);
    if pixel_count > MAX_VIDEO_FRAME_PIXELS {
        return Err(format!(
            "Video frame pixel count {pixel_count} exceeds limit {MAX_VIDEO_FRAME_PIXELS}"
        ));
    }
    let px = usize::try_from(pixel_count)
        .map_err(|err| format!("Video pixel count overflow for {width}x{height}: {err}"))?;
    px.checked_mul(RGBA_CHANNELS)
        .ok_or_else(|| format!("Video frame byte size overflow for {width}x{height}"))
}

const fn default_yuv_matrix(width: u32, height: u32) -> YuvStandardMatrix {
    if width >= HD_MIN_WIDTH || height >= HD_MIN_HEIGHT {
        YuvStandardMatrix::Bt709
    } else {
        YuvStandardMatrix::Bt601
    }
}

fn rgba_stride_u32(width: u32) -> Result<u32, String> {
    width
        .checked_mul(RGBA_CHANNELS as u32)
        .ok_or_else(|| format!("RGBA stride overflow for width {width}"))
}

fn downshift_le_u16_bytes(
    bytes: &[u8],
    expected_samples: usize,
    bit_depth: u8,
) -> Result<Vec<u8>, String> {
    let shift = bit_depth
        .checked_sub(BIT_DEPTH_8)
        .ok_or_else(|| format!("Unsupported bit depth {bit_depth}"))?;
    let required_bytes = expected_samples
        .checked_mul(2)
        .ok_or_else(|| "Plane byte count overflow".to_string())?;
    if bytes.len() < required_bytes {
        return Err(format!(
            "Truncated {bit_depth}-bit plane: got {} bytes, need {required_bytes}",
            bytes.len()
        ));
    }
    let mut out = Vec::with_capacity(expected_samples);
    for &chunk in bytes[..required_bytes].as_chunks::<2>().0 {
        let sample = u16::from_le_bytes(chunk);
        out.push((sample >> shift).min(MAX_U8_SAMPLE) as u8);
    }
    Ok(out)
}

fn downshift_u16_slice(
    samples: &[u16],
    expected_samples: usize,
    bit_depth: u8,
) -> Result<Vec<u8>, String> {
    let shift = bit_depth
        .checked_sub(BIT_DEPTH_8)
        .ok_or_else(|| format!("Unsupported bit depth {bit_depth}"))?;
    if samples.len() < expected_samples {
        return Err(format!(
            "Truncated {bit_depth}-bit plane: got {} samples, need {expected_samples}",
            samples.len()
        ));
    }
    let mut out = Vec::with_capacity(expected_samples);
    for &sample in &samples[..expected_samples] {
        out.push((sample >> shift).min(MAX_U8_SAMPLE) as u8);
    }
    Ok(out)
}

fn pad_plane_if_needed(
    src: &[u8],
    src_w: usize,
    src_h: usize,
    dst_w: usize,
    dst_h: usize,
) -> Result<Cow<'_, [u8]>, String> {
    let src_len = src_w
        .checked_mul(src_h)
        .ok_or_else(|| "Source plane size overflow".to_string())?;
    if src.len() < src_len {
        return Err(format!(
            "Truncated plane: got {} bytes, need {src_len} ({src_w}x{src_h})",
            src.len()
        ));
    }
    if src_w == dst_w && src_h == dst_h {
        return Ok(Cow::Borrowed(&src[..src_len]));
    }
    if src_w == 0 || src_h == 0 {
        return Ok(Cow::Owned(vec![128u8; dst_w.saturating_mul(dst_h)]));
    }
    let dst_len = dst_w
        .checked_mul(dst_h)
        .ok_or_else(|| "Destination plane size overflow".to_string())?;
    let mut padded = vec![0u8; dst_len];
    for y in 0..dst_h {
        let sy = y.min(src_h - 1);
        let src_row = &src[sy * src_w..(sy + 1) * src_w];
        let dst_row = &mut padded[y * dst_w..(y + 1) * dst_w];
        let copy_w = src_w.min(dst_w);
        dst_row[..copy_w].copy_from_slice(&src_row[..copy_w]);
        if copy_w < dst_w {
            let edge = src_row[src_w - 1];
            dst_row[copy_w..].fill(edge);
        }
    }
    Ok(Cow::Owned(padded))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChromaSubsampling {
    Yuv400,
    Yuv420,
    Yuv422,
    Yuv440,
    Yuv444,
}

fn upsample_440_to_444(
    plane: &[u8],
    width: usize,
    uv_height: usize,
    height: usize,
) -> Result<Vec<u8>, String> {
    let src_len = width
        .checked_mul(uv_height)
        .ok_or_else(|| "YUV440 chroma plane overflow".to_string())?;
    if plane.len() < src_len || uv_height == 0 {
        return Err("Truncated YUV440 chroma plane".to_string());
    }
    let dst_len = width
        .checked_mul(height)
        .ok_or_else(|| "YUV444 chroma plane overflow".to_string())?;
    let mut out = vec![0u8; dst_len];
    for y in 0..height {
        let sy = (y / 2).min(uv_height - 1);
        out[y * width..(y + 1) * width].copy_from_slice(&plane[sy * width..(sy + 1) * width]);
    }
    Ok(out)
}

struct PlanarU8Frame<'a> {
    width: u32,
    height: u32,
    subsampling: ChromaSubsampling,
    y_plane: &'a [u8],
    u_plane: &'a [u8],
    v_plane: &'a [u8],
    range: YuvRange,
}

fn convert_planar_u8_to_rgba(
    src: &PlanarU8Frame<'_>,
    pool: &mut RgbaBufferPool,
) -> Result<Vec<u8>, String> {
    let (width, height, subsampling, y_plane, u_plane, v_plane, range) = (
        src.width,
        src.height,
        src.subsampling,
        src.y_plane,
        src.u_plane,
        src.v_plane,
        src.range,
    );
    let rgba_len = validate_dimensions(width, height)?;
    let rgba_stride = rgba_stride_u32(width)?;
    let matrix = default_yuv_matrix(width, height);
    let mut rgba = pool.checkout(rgba_len);

    match subsampling {
        ChromaSubsampling::Yuv400 => {
            let gray = YuvGrayImage {
                y_plane,
                y_stride: width,
                width,
                height,
            };
            yuv400_to_rgba(&gray, &mut rgba, rgba_stride, range, matrix)
                .map_err(|err| format!("YUV400->RGBA failed: {err:?}"))?;
        }
        ChromaSubsampling::Yuv420 => {
            let uv_stride = width.div_ceil(2);
            let planar = YuvPlanarImage {
                y_plane,
                y_stride: width,
                u_plane,
                u_stride: uv_stride,
                v_plane,
                v_stride: uv_stride,
                width,
                height,
            };
            yuv420_to_rgba(&planar, &mut rgba, rgba_stride, range, matrix)
                .map_err(|err| format!("YUV420->RGBA failed: {err:?}"))?;
        }
        ChromaSubsampling::Yuv422 => {
            let uv_stride = width.div_ceil(2);
            let planar = YuvPlanarImage {
                y_plane,
                y_stride: width,
                u_plane,
                u_stride: uv_stride,
                v_plane,
                v_stride: uv_stride,
                width,
                height,
            };
            yuv422_to_rgba(&planar, &mut rgba, rgba_stride, range, matrix)
                .map_err(|err| format!("YUV422->RGBA failed: {err:?}"))?;
        }
        ChromaSubsampling::Yuv440 => {
            let uv_h = height.div_ceil(2) as usize;
            let u_up = upsample_440_to_444(u_plane, width as usize, uv_h, height as usize)?;
            let v_up = upsample_440_to_444(v_plane, width as usize, uv_h, height as usize)?;
            let planar = YuvPlanarImage {
                y_plane,
                y_stride: width,
                u_plane: &u_up,
                u_stride: width,
                v_plane: &v_up,
                v_stride: width,
                width,
                height,
            };
            yuv444_to_rgba(&planar, &mut rgba, rgba_stride, range, matrix)
                .map_err(|err| format!("YUV440->RGBA failed: {err:?}"))?;
        }
        ChromaSubsampling::Yuv444 => {
            let planar = YuvPlanarImage {
                y_plane,
                y_stride: width,
                u_plane,
                u_stride: width,
                v_plane,
                v_stride: width,
                width,
                height,
            };
            yuv444_to_rgba(&planar, &mut rgba, rgba_stride, range, matrix)
                .map_err(|err| format!("YUV444->RGBA failed: {err:?}"))?;
        }
    }

    Ok(rgba)
}

type YuvPlanes<'a> = (Cow<'a, [u8]>, Cow<'a, [u8]>, Cow<'a, [u8]>);

/// Converts a decoded `rust_h264` frame into tightly packed `RGBA8` bytes using `pool`.
pub fn h264_frame_to_rgba(
    frame: &rust_h264::decoder::Frame,
    pool: &mut RgbaBufferPool,
) -> Result<Vec<u8>, String> {
    let _rgba_len = validate_dimensions(frame.width, frame.height)?;
    let y_samples = (frame.width as usize) * (frame.height as usize);
    let src_uv_w = frame.chroma_width() as usize;
    let src_uv_h = frame.chroma_height() as usize;
    let src_uv_samples = src_uv_w * src_uv_h;
    let dst_uv_w = frame.width.div_ceil(2) as usize;
    let (subsampling, dst_uv_h) = match frame.chroma_format {
        rust_h264::decoder::ChromaFormat::Yuv420 => {
            (ChromaSubsampling::Yuv420, frame.height.div_ceil(2) as usize)
        }
        rust_h264::decoder::ChromaFormat::Yuv422 => {
            (ChromaSubsampling::Yuv422, frame.height as usize)
        }
    };

    let (y_u8, u_raw, v_raw): YuvPlanes<'_> = if frame.bit_depth <= BIT_DEPTH_8 {
        if frame.y.len() < y_samples {
            return Err(format!(
                "Truncated H.264 luma plane: got {}, need {y_samples}",
                frame.y.len()
            ));
        }
        (
            Cow::Borrowed(&frame.y[..y_samples]),
            Cow::Borrowed(&frame.u),
            Cow::Borrowed(&frame.v),
        )
    } else {
        (
            Cow::Owned(downshift_le_u16_bytes(
                &frame.y,
                y_samples,
                frame.bit_depth,
            )?),
            Cow::Owned(downshift_le_u16_bytes(
                &frame.u,
                src_uv_samples,
                frame.bit_depth,
            )?),
            Cow::Owned(downshift_le_u16_bytes(
                &frame.v,
                src_uv_samples,
                frame.bit_depth,
            )?),
        )
    };

    let u_padded = pad_plane_if_needed(&u_raw, src_uv_w, src_uv_h, dst_uv_w, dst_uv_h)?;
    let v_padded = pad_plane_if_needed(&v_raw, src_uv_w, src_uv_h, dst_uv_w, dst_uv_h)?;

    convert_planar_u8_to_rgba(
        &PlanarU8Frame {
            width: frame.width,
            height: frame.height,
            subsampling,
            y_plane: &y_u8,
            u_plane: &u_padded,
            v_plane: &v_padded,
            range: YuvRange::Limited,
        },
        pool,
    )
}

fn vp9_plane_to_u8(
    plane: &vp9dec::PlaneData,
    expected: usize,
    bit_depth: u8,
) -> Result<Cow<'_, [u8]>, String> {
    match plane {
        vp9dec::PlaneData::U8(bytes) => {
            if bytes.len() < expected {
                return Err(format!(
                    "Truncated VP9 plane: got {}, need {expected}",
                    bytes.len()
                ));
            }
            Ok(Cow::Borrowed(&bytes[..expected]))
        }
        vp9dec::PlaneData::U16(samples) => Ok(Cow::Owned(downshift_u16_slice(
            samples, expected, bit_depth,
        )?)),
    }
}

fn y4m_plane_to_u8(raw: &[u8], expected: usize, bit_depth: u8) -> Result<Cow<'_, [u8]>, String> {
    if expected == 0 {
        return Ok(Cow::Borrowed(&[]));
    }
    if bit_depth == BIT_DEPTH_8 {
        if raw.len() < expected {
            return Err(format!(
                "Truncated Y4M plane: got {} bytes, need {expected}",
                raw.len()
            ));
        }
        Ok(Cow::Borrowed(&raw[..expected]))
    } else {
        Ok(Cow::Owned(downshift_le_u16_bytes(
            raw, expected, bit_depth,
        )?))
    }
}

/// Converts a decoded `vp9dec` frame into tightly packed `RGBA8` bytes using `pool`.
pub fn vp9_frame_to_rgba(
    frame: &vp9dec::Frame,
    pool: &mut RgbaBufferPool,
) -> Result<Vec<u8>, String> {
    let _rgba_len = validate_dimensions(frame.width, frame.height)?;
    let y_samples = (frame.width as usize) * (frame.height as usize);
    let subsampling = match (frame.subsampling_x, frame.subsampling_y) {
        (1, 1) => ChromaSubsampling::Yuv420,
        (1, 0) => ChromaSubsampling::Yuv422,
        (0, 1) => ChromaSubsampling::Yuv440,
        (0, 0) => ChromaSubsampling::Yuv444,
        (sx, sy) => return Err(format!("Unsupported VP9 subsampling ({sx}, {sy})")),
    };
    let uv_w = ((frame.width + frame.subsampling_x) >> frame.subsampling_x) as usize;
    let uv_h = ((frame.height + frame.subsampling_y) >> frame.subsampling_y) as usize;
    let uv_samples = uv_w * uv_h;

    let y_u8 = vp9_plane_to_u8(&frame.y, y_samples, frame.bit_depth)?;
    let u_u8 = vp9_plane_to_u8(&frame.u, uv_samples, frame.bit_depth)?;
    let v_u8 = vp9_plane_to_u8(&frame.v, uv_samples, frame.bit_depth)?;

    convert_planar_u8_to_rgba(
        &PlanarU8Frame {
            width: frame.width,
            height: frame.height,
            subsampling,
            y_plane: &y_u8,
            u_plane: &u_u8,
            v_plane: &v_u8,
            range: YuvRange::Limited,
        },
        pool,
    )
}

/// Converts a contiguous raw `YUV4MPEG2` frame payload (`Y + U + V`) into pooled `RGBA8` bytes.
pub fn y4m_raw_payload_to_rgba(
    width: u32,
    height: u32,
    layout: Y4mPlaneLayout,
    payload: &[u8],
    pool: &mut RgbaBufferPool,
) -> Result<Vec<u8>, String> {
    if payload.len() < layout.total_bytes {
        return Err(format!(
            "Truncated Y4M frame payload: got {} bytes, need {}",
            payload.len(),
            layout.total_bytes
        ));
    }
    let bytes_per_sample = if layout.bit_depth > BIT_DEPTH_8 {
        2usize
    } else {
        1usize
    };
    let y_samples = layout.y_bytes / bytes_per_sample;
    let uv_samples = layout.uv_bytes / bytes_per_sample;
    let y_raw = &payload[..layout.y_bytes];
    let u_end = layout.y_bytes + layout.uv_bytes;
    let u_raw = &payload[layout.y_bytes..u_end];
    let v_raw = &payload[u_end..layout.total_bytes];

    let y_u8 = y4m_plane_to_u8(y_raw, y_samples, layout.bit_depth)?;
    let u_u8 = y4m_plane_to_u8(u_raw, uv_samples, layout.bit_depth)?;
    let v_u8 = y4m_plane_to_u8(v_raw, uv_samples, layout.bit_depth)?;

    convert_planar_u8_to_rgba(
        &PlanarU8Frame {
            width,
            height,
            subsampling: layout.subsampling,
            y_plane: &y_u8,
            u_plane: &u_u8,
            v_plane: &v_u8,
            range: layout.range,
        },
        pool,
    )
}
