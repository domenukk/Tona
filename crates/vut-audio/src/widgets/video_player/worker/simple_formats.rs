use std::{
    collections::VecDeque,
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::Path,
};

use tracing::debug;

use super::{
    DEFAULT_DURATION_FRAMES,
    containers::{
        CENTISECONDS_PER_SEC, DEFAULT_GIF_DELAY_CS, DEFAULT_WORKER_FPS, DecodedRgbaFrame,
        IVF_VP9_FOURCC, VideoStreamMetadata, is_vp9_keyframe_packet, make_vp9_decoder,
        push_decoded_h264_frames, push_decoded_vp9_chunk, read_bounded_file,
        recycle_pending_frames, sanitize_fps, validate_h264_sps_nal,
    },
    pixel_convert::{
        RGBA_CHANNELS, RgbaBufferPool, Y4mPlaneLayout, validate_dimensions, y4m_plane_layout,
        y4m_raw_payload_to_rgba,
    },
};

const Y4M_FRAME_PREFIX: &[u8] = b"FRAME";
const Y4M_STANDARD_FRAME_HEADER: &[u8] = b"FRAME\n";
const Y4M_MAX_FRAME_HEADER_BYTES: usize = 4096;
const ANNEX_B_MIN_START_CODE: usize = 3;
const ANNEX_B_LONG_START_CODE: usize = 4;
const NEWLINE_BYTE: u8 = b'\n';

pub struct IvfVp9Stream {
    data: Vec<u8>,
    packet_ranges: Vec<(usize, usize)>,
    keyframe_indices: Vec<usize>,
    decoder: Box<vp9dec::Decoder>,
    next_packet_idx: usize,
    emit_frame_index: u32,
    pending: VecDeque<DecodedRgbaFrame>,
}

impl IvfVp9Stream {
    pub fn open(path: &Path) -> Result<(Self, VideoStreamMetadata), String> {
        let data = read_bounded_file(path)?;
        let base_ptr = data.as_ptr() as usize;
        let reader = vp9dec::ivf::IvfReader::new(&data)
            .map_err(|err| format!("Failed to parse IVF header: {err:?}"))?;
        let header = reader.header().clone();
        if header.fourcc != IVF_VP9_FOURCC {
            return Err(format!(
                "Unsupported IVF codec FourCC {:?} (expected VP90)",
                header.fourcc
            ));
        }
        let width = u32::from(header.width);
        let height = u32::from(header.height);
        let _rgba_len = validate_dimensions(width, height)?;
        let fps = if header.timebase_numerator > 0 && header.timebase_denominator > 0 {
            sanitize_fps(
                f64::from(header.timebase_denominator) / f64::from(header.timebase_numerator),
            )
        } else {
            DEFAULT_WORKER_FPS
        };
        let mut packet_ranges = Vec::with_capacity(header.frame_count as usize);
        let mut keyframe_indices = Vec::new();
        for pkt_res in reader {
            match pkt_res {
                Ok(pkt) => {
                    let pkt_idx = packet_ranges.len();
                    if pkt_idx == 0 || is_vp9_keyframe_packet(pkt.data) {
                        keyframe_indices.push(pkt_idx);
                    }
                    let start = (pkt.data.as_ptr() as usize).saturating_sub(base_ptr);
                    let end = start.saturating_add(pkt.data.len()).min(data.len());
                    packet_ranges.push((start, end));
                }
                Err(err) => {
                    debug!("Stopping IVF packet index at error: {err:?}");
                    break;
                }
            }
        }
        let duration_frames = if !packet_ranges.is_empty() {
            packet_ranges.len() as u32
        } else if header.frame_count > 0 {
            header.frame_count
        } else {
            DEFAULT_DURATION_FRAMES
        };
        Ok((
            Self {
                data,
                packet_ranges,
                keyframe_indices,
                decoder: Box::new(make_vp9_decoder()),
                next_packet_idx: 0,
                emit_frame_index: 0,
                pending: VecDeque::new(),
            },
            VideoStreamMetadata {
                width,
                height,
                fps,
                duration_frames,
            },
        ))
    }

    pub fn seek(&mut self, target_frame: u32, pool: &mut RgbaBufferPool) {
        let target_idx = target_frame as usize;
        let kf_pos = self
            .keyframe_indices
            .partition_point(|&kf| kf <= target_idx);
        let start_idx = if kf_pos == 0 {
            0
        } else {
            self.keyframe_indices[kf_pos - 1]
        };
        *self.decoder = make_vp9_decoder();
        recycle_pending_frames(&mut self.pending, pool);
        self.next_packet_idx = start_idx;
        self.emit_frame_index = start_idx as u32;
    }

    pub fn next_frame(
        &mut self,
        min_emit_frame: u32,
        pool: &mut RgbaBufferPool,
    ) -> Option<DecodedRgbaFrame> {
        loop {
            if let Some(frame) = self.pending.pop_front() {
                if frame.frame_index < min_emit_frame {
                    pool.recycle(frame.rgba);
                    continue;
                }
                return Some(frame);
            }
            let &(start, end) = self.packet_ranges.get(self.next_packet_idx)?;
            self.next_packet_idx += 1;
            push_decoded_vp9_chunk(
                &mut self.decoder,
                &self.data[start..end],
                min_emit_frame,
                &mut self.emit_frame_index,
                &mut self.pending,
                pool,
            );
        }
    }
}

enum Y4mIndex {
    Uniform {
        data_offset: u64,
        stride: u64,
        frame_count: u32,
    },
    Indexed {
        frame_offsets: Vec<u64>,
    },
}

impl Y4mIndex {
    const fn frame_count(&self) -> u32 {
        match self {
            Self::Uniform { frame_count, .. } => *frame_count,
            Self::Indexed { frame_offsets } => frame_offsets.len() as u32,
        }
    }

    fn offset_for(&self, frame_index: u32) -> Option<u64> {
        match self {
            Self::Uniform {
                data_offset,
                stride,
                frame_count,
            } => {
                if frame_index < *frame_count {
                    data_offset.checked_add(u64::from(frame_index).checked_mul(*stride)?)
                } else {
                    None
                }
            }
            Self::Indexed { frame_offsets } => frame_offsets.get(frame_index as usize).copied(),
        }
    }
}

fn try_uniform_y4m_index(
    reader: &mut BufReader<File>,
    data_offset: u64,
    file_len: u64,
    payload_bytes: u64,
) -> Result<Option<Y4mIndex>, String> {
    let header_len = Y4M_STANDARD_FRAME_HEADER.len() as u64;
    let Some(stride) = header_len.checked_add(payload_bytes) else {
        return Ok(None);
    };
    let Some(body_bytes) = file_len.checked_sub(data_offset) else {
        return Ok(None);
    };
    if stride == 0 || body_bytes < stride || !body_bytes.is_multiple_of(stride) {
        return Ok(None);
    }
    let count_u64 = body_bytes / stride;
    let frame_count = match u32::try_from(count_u64) {
        Ok(count) => count,
        Err(err) => {
            debug!("Y4M frame count {count_u64} exceeds u32: {err}");
            return Ok(None);
        }
    };

    let mut probe = [0u8; Y4M_STANDARD_FRAME_HEADER.len()];
    reader
        .seek(SeekFrom::Start(data_offset))
        .map_err(|err| format!("Failed to seek Y4M first frame: {err}"))?;
    if reader.read_exact(&mut probe).is_err() || probe != Y4M_STANDARD_FRAME_HEADER {
        return Ok(None);
    }
    if frame_count > 1 {
        let last_offset = data_offset + (count_u64 - 1) * stride;
        reader
            .seek(SeekFrom::Start(last_offset))
            .map_err(|err| format!("Failed to seek Y4M last frame: {err}"))?;
        if reader.read_exact(&mut probe).is_err() || probe != Y4M_STANDARD_FRAME_HEADER {
            return Ok(None);
        }
    }
    reader
        .seek(SeekFrom::Start(data_offset))
        .map_err(|err| format!("Failed to rewind Y4M stream: {err}"))?;
    Ok(Some(Y4mIndex::Uniform {
        data_offset,
        stride,
        frame_count,
    }))
}

fn scan_y4m_frame_offsets(
    reader: &mut BufReader<File>,
    data_offset: u64,
    file_len: u64,
    payload_bytes: u64,
) -> Result<Y4mIndex, String> {
    reader
        .seek(SeekFrom::Start(data_offset))
        .map_err(|err| format!("Failed to seek Y4M start: {err}"))?;
    let payload_i64 =
        i64::try_from(payload_bytes).map_err(|err| format!("Y4M frame size overflow: {err}"))?;
    let mut frame_offsets = Vec::new();
    let mut header_line = Vec::with_capacity(64);
    loop {
        let frame_start = reader
            .stream_position()
            .map_err(|err| format!("Failed to query Y4M offset: {err}"))?;
        if frame_start >= file_len {
            break;
        }
        header_line.clear();
        let read_len = reader
            .read_until(NEWLINE_BYTE, &mut header_line)
            .map_err(|err| format!("Failed reading Y4M frame header: {err}"))?;
        if read_len == 0
            || read_len > Y4M_MAX_FRAME_HEADER_BYTES
            || !header_line.starts_with(Y4M_FRAME_PREFIX)
        {
            break;
        }
        let payload_end = frame_start
            .saturating_add(read_len as u64)
            .saturating_add(payload_bytes);
        if payload_end > file_len {
            break;
        }
        frame_offsets.push(frame_start);
        reader
            .seek(SeekFrom::Current(payload_i64))
            .map_err(|err| format!("Failed skipping Y4M frame payload: {err}"))?;
    }
    reader
        .seek(SeekFrom::Start(data_offset))
        .map_err(|err| format!("Failed rewinding Y4M stream: {err}"))?;
    Ok(Y4mIndex::Indexed { frame_offsets })
}

pub struct Y4mStream {
    reader: BufReader<File>,
    index: Y4mIndex,
    width: u32,
    height: u32,
    layout: Y4mPlaneLayout,
    header_line: Vec<u8>,
    raw_payload: Vec<u8>,
    emit_frame_index: u32,
}

impl Y4mStream {
    pub fn open(path: &Path) -> Result<(Self, VideoStreamMetadata), String> {
        let file = File::open(path).map_err(|err| format!("Failed to open Y4M: {err}"))?;
        let file_len = file
            .metadata()
            .map_err(|err| format!("Failed to stat Y4M: {err}"))?
            .len();
        let mut reader = BufReader::new(file);
        let (width, height, fps, colorspace) = {
            let header_dec = y4m::Decoder::new(&mut reader)
                .map_err(|err| format!("Failed to parse Y4M header: {err}"))?;
            let w = u32::try_from(header_dec.get_width())
                .map_err(|err| format!("Invalid Y4M width: {err}"))?;
            let h = u32::try_from(header_dec.get_height())
                .map_err(|err| format!("Invalid Y4M height: {err}"))?;
            let rate = header_dec.get_framerate();
            let fps_val = if rate.num > 0 && rate.den > 0 {
                sanitize_fps((rate.num as f64) / (rate.den as f64))
            } else {
                DEFAULT_WORKER_FPS
            };
            (w, h, fps_val, header_dec.get_colorspace())
        };
        let layout = y4m_plane_layout(width, height, colorspace)?;
        let data_offset = reader
            .stream_position()
            .map_err(|err| format!("Failed to read Y4M data offset: {err}"))?;
        let payload_u64 = layout.total_bytes as u64;
        let index = match try_uniform_y4m_index(&mut reader, data_offset, file_len, payload_u64)? {
            Some(uniform) => uniform,
            None => scan_y4m_frame_offsets(&mut reader, data_offset, file_len, payload_u64)?,
        };
        let duration_frames = index.frame_count().max(1);
        Ok((
            Self {
                reader,
                index,
                width,
                height,
                layout,
                header_line: Vec::with_capacity(64),
                raw_payload: vec![0u8; layout.total_bytes],
                emit_frame_index: 0,
            },
            VideoStreamMetadata {
                width,
                height,
                fps,
                duration_frames,
            },
        ))
    }

    pub fn seek(&mut self, target_frame: u32) -> Result<(), String> {
        let count = self.index.frame_count();
        if count == 0 {
            self.emit_frame_index = 0;
            return Ok(());
        }
        let clamped = target_frame.min(count.saturating_sub(1));
        if let Some(offset) = self.index.offset_for(clamped) {
            self.reader
                .seek(SeekFrom::Start(offset))
                .map_err(|err| format!("Failed seeking Y4M frame {clamped}: {err}"))?;
            self.emit_frame_index = clamped;
        }
        Ok(())
    }

    pub fn next_frame(
        &mut self,
        min_emit_frame: u32,
        pool: &mut RgbaBufferPool,
    ) -> Option<DecodedRgbaFrame> {
        if self.emit_frame_index < min_emit_frame
            && let Err(err) = self.seek(min_emit_frame)
        {
            debug!("Y4M fast-forward seek failed: {err}");
        }
        if self.emit_frame_index >= self.index.frame_count() {
            return None;
        }
        self.header_line.clear();
        let read_len = match self.reader.read_until(NEWLINE_BYTE, &mut self.header_line) {
            Ok(n) => n,
            Err(err) => {
                debug!("Y4M header read error at {}: {err}", self.emit_frame_index);
                return None;
            }
        };
        if read_len == 0 || !self.header_line.starts_with(Y4M_FRAME_PREFIX) {
            return None;
        }
        if let Err(err) = self.reader.read_exact(&mut self.raw_payload) {
            debug!("Y4M payload read error at {}: {err}", self.emit_frame_index);
            return None;
        }
        let index = self.emit_frame_index;
        self.emit_frame_index = self.emit_frame_index.saturating_add(1);
        match y4m_raw_payload_to_rgba(
            self.width,
            self.height,
            self.layout,
            &self.raw_payload,
            pool,
        ) {
            Ok(rgba) => Some(DecodedRgbaFrame {
                frame_index: index,
                rgba,
            }),
            Err(err) => {
                debug!("Y4M frame {index} conversion error: {err}");
                None
            }
        }
    }
}

pub struct GifStream {
    decoder: Option<gif::Decoder<File>>,
    width: usize,
    height: usize,
    canvas: Vec<u8>,
    previous_canvas: Vec<u8>,
    pending_dispose: gif::DisposalMethod,
    prev_rect: (usize, usize, usize, usize),
    emit_frame_index: u32,
}

impl GifStream {
    fn create_decoder(file: File, skip_decoding: bool) -> Result<gif::Decoder<File>, String> {
        let mut opts = gif::DecodeOptions::new();
        opts.set_color_output(gif::ColorOutput::RGBA);
        opts.skip_frame_decoding(skip_decoding);
        opts.read_info(file)
            .map_err(|err| format!("Failed to parse GIF header: {err}"))
    }

    pub fn open(path: &Path) -> Result<(Self, VideoStreamMetadata), String> {
        let file = File::open(path).map_err(|err| format!("Failed to open GIF: {err}"))?;
        let mut probe = Self::create_decoder(file, true)?;
        let width = u32::from(probe.width());
        let height = u32::from(probe.height());
        let canvas_len = validate_dimensions(width, height)?;

        let mut frame_count = 0u32;
        let mut total_delay_cs = 0u64;
        loop {
            match probe.next_frame_info() {
                Ok(Some(frame_info)) => {
                    frame_count = frame_count.saturating_add(1);
                    let delay = if frame_info.delay == 0 {
                        DEFAULT_GIF_DELAY_CS
                    } else {
                        u64::from(frame_info.delay)
                    };
                    total_delay_cs = total_delay_cs.saturating_add(delay);
                }
                Ok(None) => break,
                Err(err) => {
                    debug!("GIF metadata probe stopped at frame {frame_count}: {err}");
                    break;
                }
            }
        }
        let duration_frames = frame_count.max(1);
        let fps = if total_delay_cs > 0 && frame_count > 0 {
            sanitize_fps(f64::from(frame_count) / ((total_delay_cs as f64) / CENTISECONDS_PER_SEC))
        } else {
            DEFAULT_WORKER_FPS
        };

        let mut file = probe.into_inner().into_inner();
        file.seek(SeekFrom::Start(0))
            .map_err(|err| format!("Failed to rewind GIF file: {err}"))?;
        let decoder = Self::create_decoder(file, false)?;
        Ok((
            Self {
                decoder: Some(decoder),
                width: width as usize,
                height: height as usize,
                canvas: vec![0u8; canvas_len],
                previous_canvas: vec![0u8; canvas_len],
                pending_dispose: gif::DisposalMethod::Any,
                prev_rect: (0, 0, 0, 0),
                emit_frame_index: 0,
            },
            VideoStreamMetadata {
                width,
                height,
                fps,
                duration_frames,
            },
        ))
    }

    pub fn seek(&mut self) -> Result<(), String> {
        let existing = self
            .decoder
            .take()
            .ok_or_else(|| "GIF decoder handle missing on seek".to_string())?;
        let mut file = existing.into_inner().into_inner();
        file.seek(SeekFrom::Start(0))
            .map_err(|err| format!("Failed to rewind GIF file: {err}"))?;
        self.decoder = Some(Self::create_decoder(file, false)?);
        self.canvas.fill(0);
        self.previous_canvas.fill(0);
        self.pending_dispose = gif::DisposalMethod::Any;
        self.prev_rect = (0, 0, 0, 0);
        self.emit_frame_index = 0;
        Ok(())
    }

    fn apply_pending_disposal(&mut self) {
        match self.pending_dispose {
            gif::DisposalMethod::Background => {
                let (left, top, fw, fh) = self.prev_rect;
                for y in top..top.saturating_add(fh).min(self.height) {
                    let row_start = (y * self.width + left) * RGBA_CHANNELS;
                    let row_end =
                        (y * self.width + left.saturating_add(fw).min(self.width)) * RGBA_CHANNELS;
                    if row_end <= self.canvas.len() {
                        self.canvas[row_start..row_end].fill(0);
                    }
                }
            }
            gif::DisposalMethod::Previous => {
                self.canvas.copy_from_slice(&self.previous_canvas);
            }
            gif::DisposalMethod::Any | gif::DisposalMethod::Keep => {}
        }
    }

    pub fn next_frame(
        &mut self,
        min_emit_frame: u32,
        pool: &mut RgbaBufferPool,
    ) -> Option<DecodedRgbaFrame> {
        loop {
            self.apply_pending_disposal();
            let decoder = self.decoder.as_mut()?;
            let frame = match decoder.read_next_frame() {
                Ok(Some(frame)) => frame,
                Ok(None) => return None,
                Err(err) => {
                    debug!("GIF read error at frame {}: {err}", self.emit_frame_index);
                    return None;
                }
            };
            if frame.dispose == gif::DisposalMethod::Previous {
                self.previous_canvas.copy_from_slice(&self.canvas);
            }
            let left = usize::from(frame.left);
            let top = usize::from(frame.top);
            let fw = usize::from(frame.width);
            let fh = usize::from(frame.height);
            for sy in 0..fh {
                let dy = top.saturating_add(sy);
                if dy >= self.height {
                    break;
                }
                for sx in 0..fw {
                    let dx = left.saturating_add(sx);
                    if dx >= self.width {
                        break;
                    }
                    let src_idx = (sy * fw + sx) * RGBA_CHANNELS;
                    let dst_idx = (dy * self.width + dx) * RGBA_CHANNELS;
                    if src_idx + RGBA_CHANNELS <= frame.buffer.len()
                        && dst_idx + RGBA_CHANNELS <= self.canvas.len()
                        && frame.buffer[src_idx + 3] != 0
                    {
                        self.canvas[dst_idx..dst_idx + RGBA_CHANNELS]
                            .copy_from_slice(&frame.buffer[src_idx..src_idx + RGBA_CHANNELS]);
                    }
                }
            }
            self.pending_dispose = frame.dispose;
            self.prev_rect = (left, top, fw, fh);
            let index = self.emit_frame_index;
            self.emit_frame_index = self.emit_frame_index.saturating_add(1);
            if index < min_emit_frame {
                continue;
            }
            let mut rgba = pool.checkout(self.canvas.len());
            rgba.copy_from_slice(&self.canvas);
            return Some(DecodedRgbaFrame {
                frame_index: index,
                rgba,
            });
        }
    }
}

/// Scans an Annex-B bitstream once and returns `(start, end)` byte spans including start codes.
fn index_annex_b_nal_ranges(data: &[u8]) -> Vec<(usize, usize)> {
    let mut starts = Vec::new();
    let len = data.len();
    let mut i = 0usize;
    while i + ANNEX_B_MIN_START_CODE <= len {
        if data[i] == 0 && data[i + 1] == 0 {
            if data[i + 2] == 1 {
                starts.push(i);
                i += ANNEX_B_MIN_START_CODE;
                continue;
            }
            if i + ANNEX_B_LONG_START_CODE <= len && data[i + 2] == 0 && data[i + 3] == 1 {
                starts.push(i);
                i += ANNEX_B_LONG_START_CODE;
                continue;
            }
        }
        i += 1;
    }
    let mut ranges = Vec::with_capacity(starts.len());
    for (idx, &start) in starts.iter().enumerate() {
        let end = starts.get(idx + 1).copied().unwrap_or(len);
        if end > start {
            ranges.push((start, end));
        }
    }
    ranges
}

struct AnnexBKeyframe {
    frame_index: u32,
    nal_index: usize,
    param_ranges: Vec<(usize, usize)>,
}

pub struct AnnexBH264Stream {
    data: Vec<u8>,
    nal_ranges: Vec<(usize, usize)>,
    idr_keyframes: Vec<AnnexBKeyframe>,
    next_nal_idx: usize,
    decoder: Box<rust_h264::decoder::OrderedDecoder>,
    emit_frame_index: u32,
    flushed: bool,
    pending: VecDeque<DecodedRgbaFrame>,
}

impl AnnexBH264Stream {
    pub fn open(path: &Path) -> Result<(Self, VideoStreamMetadata), String> {
        let data = read_bounded_file(path)?;
        let nal_ranges = index_annex_b_nal_ranges(&data);
        let mut sps_dims: Option<(u32, u32)> = None;
        let mut probe_decoder = rust_h264::decoder::Decoder::new();
        let mut slice_count = 0u32;
        let mut active_params: Vec<(usize, usize)> = Vec::new();
        let mut idr_keyframes: Vec<AnnexBKeyframe> = Vec::new();

        for (nal_index, &(start, end)) in nal_ranges.iter().enumerate() {
            let parsed = rust_h264::nal::parse_annex_b(&data[start..end]);
            let Some(nal) = parsed.first() else {
                continue;
            };
            match nal.nal_unit_type {
                rust_h264::nal::NalUnitType::Sps => {
                    let info = validate_h264_sps_nal(nal)?;
                    if sps_dims.is_none() {
                        probe_decoder.decode_nal(nal).map_err(|err| {
                            format!("Unsupported or invalid Annex-B H.264 SPS: {err:?}")
                        })?;
                        sps_dims = Some((info.width, info.height));
                    }
                    active_params.push((start, end));
                }
                rust_h264::nal::NalUnitType::Pps => {
                    active_params.push((start, end));
                }
                rust_h264::nal::NalUnitType::SliceIdr => {
                    idr_keyframes.push(AnnexBKeyframe {
                        frame_index: slice_count,
                        nal_index,
                        param_ranges: active_params.clone(),
                    });
                    slice_count = slice_count.saturating_add(1);
                }
                rust_h264::nal::NalUnitType::Slice => {
                    slice_count = slice_count.saturating_add(1);
                }
                _ => {}
            }
        }
        let Some((width, height)) = sps_dims else {
            return Err("No valid H.264 SPS NAL unit found in Annex-B stream".to_string());
        };
        let _rgba_len = validate_dimensions(width, height)?;
        let fps = sanitize_fps(probe_decoder.frame_rate_f64().unwrap_or(DEFAULT_WORKER_FPS));
        let duration_frames = slice_count.max(1);
        Ok((
            Self {
                data,
                nal_ranges,
                idr_keyframes,
                next_nal_idx: 0,
                decoder: Box::new(rust_h264::decoder::OrderedDecoder::new()),
                emit_frame_index: 0,
                flushed: false,
                pending: VecDeque::new(),
            },
            VideoStreamMetadata {
                width,
                height,
                fps,
                duration_frames,
            },
        ))
    }

    pub fn seek(&mut self, target_frame: u32, pool: &mut RgbaBufferPool) -> Result<(), String> {
        let mut decoder = rust_h264::decoder::OrderedDecoder::new();
        let pos = self
            .idr_keyframes
            .partition_point(|kf| kf.frame_index <= target_frame);
        let (start_nal, start_frame) = if pos == 0 {
            (0usize, 0u32)
        } else {
            let kf = &self.idr_keyframes[pos - 1];
            for &(ps, pe) in &kf.param_ranges {
                for nal in rust_h264::nal::parse_annex_b(&self.data[ps..pe]) {
                    decoder.decode_nal(&nal).map_err(|err| {
                        format!("Failed restoring Annex-B H.264 parameter set on seek: {err:?}")
                    })?;
                }
            }
            (kf.nal_index, kf.frame_index)
        };
        *self.decoder = decoder;
        recycle_pending_frames(&mut self.pending, pool);
        self.next_nal_idx = start_nal;
        self.emit_frame_index = start_frame;
        self.flushed = false;
        Ok(())
    }

    pub fn next_frame(
        &mut self,
        min_emit_frame: u32,
        pool: &mut RgbaBufferPool,
    ) -> Option<DecodedRgbaFrame> {
        loop {
            if let Some(frame) = self.pending.pop_front() {
                if frame.frame_index < min_emit_frame {
                    pool.recycle(frame.rgba);
                    continue;
                }
                return Some(frame);
            }
            let Some(&(start, end)) = self.nal_ranges.get(self.next_nal_idx) else {
                if self.flushed {
                    return None;
                }
                self.flushed = true;
                let flushed_frames = self.decoder.flush();
                push_decoded_h264_frames(
                    flushed_frames,
                    min_emit_frame,
                    &mut self.emit_frame_index,
                    &mut self.pending,
                    pool,
                );
                continue;
            };
            self.next_nal_idx += 1;
            for nal in rust_h264::nal::parse_annex_b(&self.data[start..end]) {
                match self.decoder.decode_nal(&nal) {
                    Ok(frames) => {
                        push_decoded_h264_frames(
                            frames,
                            min_emit_frame,
                            &mut self.emit_frame_index,
                            &mut self.pending,
                            pool,
                        );
                    }
                    Err(err) => debug!("Skipping Annex-B H.264 NAL error: {err:?}"),
                }
            }
        }
    }
}
