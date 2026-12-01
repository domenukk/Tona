use std::{collections::VecDeque, fs::File, io::BufReader, path::Path};

use tracing::debug;

use super::{
    DEFAULT_DURATION_FRAMES,
    containers::{
        AVCC_LENGTH_MASK, DEFAULT_WORKER_FPS, DecodedRgbaFrame, MKV_CODEC_H264, MKV_CODEC_VP9,
        NANOS_PER_SEC, VideoStreamMetadata, duration_frames_from_seconds, is_vp9_keyframe_packet,
        make_vp9_decoder, new_h264_decoder_from_avcc_record, new_h264_decoder_with_params,
        push_decoded_h264_frames, push_decoded_vp9_chunk, recycle_pending_frames, sanitize_fps,
    },
    pixel_convert::{RgbaBufferPool, validate_dimensions},
};

enum Mp4Codec {
    H264 {
        decoder: Box<rust_h264::decoder::OrderedDecoder>,
        length_size: usize,
        sps_list: Vec<Vec<u8>>,
        pps_list: Vec<Vec<u8>>,
    },
    Vp9 {
        decoder: Box<vp9dec::Decoder>,
    },
}

pub struct Mp4Stream {
    reader: mp4::Mp4Reader<BufReader<File>>,
    track_id: u32,
    sample_count: u32,
    sync_samples: Option<Vec<u32>>,
    codec: Mp4Codec,
    next_sample_id: u32,
    emit_frame_index: u32,
    flushed: bool,
    pending: VecDeque<DecodedRgbaFrame>,
}

impl Mp4Stream {
    pub fn open(path: &Path) -> Result<(Self, VideoStreamMetadata), String> {
        let file = File::open(path).map_err(|err| format!("Failed to open MP4: {err}"))?;
        let file_size = file
            .metadata()
            .map_err(|err| format!("Failed to stat MP4: {err}"))?
            .len();
        let reader = mp4::Mp4Reader::read_header(BufReader::new(file), file_size)
            .map_err(|err| format!("Failed to parse MP4 header: {err}"))?;

        let mut selected: Option<(u32, mp4::MediaType, u32, u32, f64, u32)> = None;
        let mut track_ids: Vec<u32> = reader.tracks().keys().copied().collect();
        track_ids.sort_unstable();
        for tid in track_ids {
            let Some(track) = reader.tracks().get(&tid) else {
                continue;
            };
            let track_type = match track.track_type() {
                Ok(kind) => kind,
                Err(err) => {
                    debug!("Skipping MP4 track {tid} with unreadable track type: {err}");
                    continue;
                }
            };
            if track_type != mp4::TrackType::Video {
                continue;
            }
            let media_type = match track.media_type() {
                Ok(kind) => kind,
                Err(err) => {
                    debug!("Skipping MP4 track {tid} with unreadable media type: {err}");
                    continue;
                }
            };
            if matches!(media_type, mp4::MediaType::H264 | mp4::MediaType::VP9) {
                let width = u32::from(track.width());
                let height = u32::from(track.height());
                let sample_count = track.sample_count();
                let dur_secs = track.duration().as_secs_f64();
                let raw_fps = track.frame_rate();
                let fps = if raw_fps.is_finite() && raw_fps > 0.0 {
                    raw_fps
                } else if dur_secs > 0.0 && sample_count > 0 {
                    f64::from(sample_count) / dur_secs
                } else {
                    DEFAULT_WORKER_FPS
                };
                selected = Some((
                    tid,
                    media_type,
                    width,
                    height,
                    sanitize_fps(fps),
                    sample_count,
                ));
                break;
            }
        }

        let Some((track_id, media_type, width, height, fps, sample_count)) = selected else {
            return Err("No supported H.264 or VP9 video track found in MP4".to_string());
        };
        let _rgba_len = validate_dimensions(width, height)?;

        let track = reader
            .tracks()
            .get(&track_id)
            .ok_or_else(|| "MP4 video track disappeared".to_string())?;
        let sync_samples = track.trak.mdia.minf.stbl.stss.as_ref().map(|stss| {
            let mut entries = stss.entries.clone();
            entries.sort_unstable();
            entries
        });

        let codec = match media_type {
            mp4::MediaType::H264 => {
                let avc1 = track
                    .trak
                    .mdia
                    .minf
                    .stbl
                    .stsd
                    .avc1
                    .as_ref()
                    .ok_or_else(|| "MP4 H.264 track missing avc1/avcC box".to_string())?;
                let length_size =
                    usize::from(avc1.avcc.length_size_minus_one & AVCC_LENGTH_MASK) + 1;
                let sps_list: Vec<Vec<u8>> = avc1
                    .avcc
                    .sequence_parameter_sets
                    .iter()
                    .map(|nal| nal.bytes.clone())
                    .collect();
                let pps_list: Vec<Vec<u8>> = avc1
                    .avcc
                    .picture_parameter_sets
                    .iter()
                    .map(|nal| nal.bytes.clone())
                    .collect();
                let decoder = new_h264_decoder_with_params(&sps_list, &pps_list)?;
                Mp4Codec::H264 {
                    decoder: Box::new(decoder),
                    length_size,
                    sps_list,
                    pps_list,
                }
            }
            mp4::MediaType::VP9 => Mp4Codec::Vp9 {
                decoder: Box::new(make_vp9_decoder()),
            },
            other => return Err(format!("Unsupported MP4 video codec: {other}")),
        };

        let duration_frames = if sample_count > 0 {
            sample_count
        } else {
            DEFAULT_DURATION_FRAMES
        };
        let meta = VideoStreamMetadata {
            width,
            height,
            fps,
            duration_frames,
        };
        Ok((
            Self {
                reader,
                track_id,
                sample_count,
                sync_samples,
                codec,
                next_sample_id: 1,
                emit_frame_index: 0,
                flushed: false,
                pending: VecDeque::new(),
            },
            meta,
        ))
    }

    pub fn seek(&mut self, target_frame: u32, pool: &mut RgbaBufferPool) -> Result<(), String> {
        let clamped_one_based = target_frame.saturating_add(1).min(self.sample_count.max(1));
        let keyframe_id = match &self.sync_samples {
            Some(entries) if !entries.is_empty() => {
                let pos = entries.partition_point(|&entry| entry <= clamped_one_based);
                if pos == 0 { 1 } else { entries[pos - 1] }
            }
            _ => clamped_one_based,
        };

        match &mut self.codec {
            Mp4Codec::H264 {
                decoder,
                sps_list,
                pps_list,
                ..
            } => {
                **decoder = new_h264_decoder_with_params(sps_list, pps_list)?;
            }
            Mp4Codec::Vp9 { decoder } => {
                **decoder = make_vp9_decoder();
            }
        }
        recycle_pending_frames(&mut self.pending, pool);
        self.next_sample_id = keyframe_id;
        self.emit_frame_index = keyframe_id.saturating_sub(1);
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
            if self.next_sample_id > self.sample_count {
                if self.flushed {
                    return None;
                }
                self.flushed = true;
                if let Mp4Codec::H264 { decoder, .. } = &mut self.codec {
                    let flushed_frames = decoder.flush();
                    push_decoded_h264_frames(
                        flushed_frames,
                        min_emit_frame,
                        &mut self.emit_frame_index,
                        &mut self.pending,
                        pool,
                    );
                }
                continue;
            }

            let sample_id = self.next_sample_id;
            self.next_sample_id = self.next_sample_id.saturating_add(1);
            let sample = match self.reader.read_sample(self.track_id, sample_id) {
                Ok(Some(sample)) => sample,
                Ok(None) => continue,
                Err(err) => {
                    debug!("Failed reading MP4 sample {sample_id}: {err}");
                    continue;
                }
            };

            match &mut self.codec {
                Mp4Codec::H264 {
                    decoder,
                    length_size,
                    ..
                } => {
                    for nal in rust_h264::nal::parse_avcc(&sample.bytes, *length_size) {
                        match decoder.decode_nal(&nal) {
                            Ok(frames) => push_decoded_h264_frames(
                                frames,
                                min_emit_frame,
                                &mut self.emit_frame_index,
                                &mut self.pending,
                                pool,
                            ),
                            Err(err) => debug!("Skipping MP4 H.264 NAL error: {err:?}"),
                        }
                    }
                }
                Mp4Codec::Vp9 { decoder } => {
                    push_decoded_vp9_chunk(
                        decoder,
                        &sample.bytes,
                        min_emit_frame,
                        &mut self.emit_frame_index,
                        &mut self.pending,
                        pool,
                    );
                }
            }
        }
    }
}

enum MatroskaCodec {
    H264 {
        decoder: Box<rust_h264::decoder::OrderedDecoder>,
        length_size: usize,
        codec_private: Vec<u8>,
    },
    Vp9 {
        decoder: Box<vp9dec::Decoder>,
    },
}

pub struct MatroskaStream {
    mkv: matroska_demuxer::MatroskaFile<BufReader<File>>,
    track_number: u64,
    timestamp_scale_ns: f64,
    fps: f64,
    codec: MatroskaCodec,
    raw_frame: matroska_demuxer::Frame,
    keyframe_timestamps: Vec<u64>,
    emit_frame_index: u32,
    synced_timestamp: bool,
    flushed: bool,
    pending: VecDeque<DecodedRgbaFrame>,
}

impl MatroskaStream {
    pub fn open(path: &Path) -> Result<(Self, VideoStreamMetadata), String> {
        let file =
            File::open(path).map_err(|err| format!("Failed to open Matroska/WebM: {err}"))?;
        let mkv = matroska_demuxer::MatroskaFile::open(BufReader::new(file))
            .map_err(|err| format!("Failed to parse Matroska/WebM header: {err}"))?;

        let timestamp_scale_ns = mkv.info().timestamp_scale().get() as f64;
        let selected = mkv
            .tracks()
            .iter()
            .find(|track| {
                track.track_type() == matroska_demuxer::TrackType::Video
                    && matches!(track.codec_id(), MKV_CODEC_H264 | MKV_CODEC_VP9)
            })
            .ok_or_else(|| {
                "No supported H.264 or VP9 video track found in Matroska/WebM".to_string()
            })?;

        let track_number = selected.track_number().get();
        let video = selected
            .video()
            .ok_or_else(|| "Matroska/WebM video track missing Video metadata".to_string())?;
        let width = u32::try_from(video.pixel_width().get())
            .map_err(|err| format!("Invalid Matroska video width: {err}"))?;
        let height = u32::try_from(video.pixel_height().get())
            .map_err(|err| format!("Invalid Matroska video height: {err}"))?;
        let _rgba_len = validate_dimensions(width, height)?;

        let fps = sanitize_fps(
            selected
                .default_duration()
                .map_or(DEFAULT_WORKER_FPS, |ns| NANOS_PER_SEC / (ns.get() as f64)),
        );
        let duration_frames = mkv
            .info()
            .duration()
            .map_or(DEFAULT_DURATION_FRAMES, |ticks| {
                let secs = ticks * timestamp_scale_ns / NANOS_PER_SEC;
                duration_frames_from_seconds(secs, fps)
            });

        let codec = match selected.codec_id() {
            MKV_CODEC_H264 => {
                let codec_private = selected
                    .codec_private()
                    .map_or_else(Vec::new, <[u8]>::to_vec);
                let (decoder, length_size) = if codec_private.is_empty() {
                    (rust_h264::decoder::OrderedDecoder::new(), 4)
                } else {
                    new_h264_decoder_from_avcc_record(&codec_private)?
                };
                MatroskaCodec::H264 {
                    decoder: Box::new(decoder),
                    length_size,
                    codec_private,
                }
            }
            MKV_CODEC_VP9 => MatroskaCodec::Vp9 {
                decoder: Box::new(make_vp9_decoder()),
            },
            other => return Err(format!("Unsupported Matroska video codec: {other}")),
        };

        let meta = VideoStreamMetadata {
            width,
            height,
            fps,
            duration_frames,
        };
        Ok((
            Self {
                mkv,
                track_number,
                timestamp_scale_ns,
                fps,
                codec,
                raw_frame: matroska_demuxer::Frame::default(),
                keyframe_timestamps: vec![0],
                emit_frame_index: 0,
                synced_timestamp: false,
                flushed: false,
                pending: VecDeque::new(),
            },
            meta,
        ))
    }

    fn record_keyframe_timestamp(&mut self, ts: u64) {
        if let Err(insert_at) = self.keyframe_timestamps.binary_search(&ts) {
            self.keyframe_timestamps.insert(insert_at, ts);
        }
    }

    pub fn seek(&mut self, target_frame: u32, pool: &mut RgbaBufferPool) -> Result<(), String> {
        let target_secs = f64::from(target_frame) / self.fps;
        let target_ticks =
            ((target_secs * NANOS_PER_SEC) / self.timestamp_scale_ns).max(0.0) as u64;
        // `matroska_demuxer::MatroskaFile::seek` narrow-phase stops at the first block >= ts,
        // which can skip past the cluster's keyframe onto an undecodable inter frame. Seek to
        // the latest known keyframe timestamp <= target_ticks so the reset decoder starts on an
        // intra/IDR frame.
        let kf_pos = self
            .keyframe_timestamps
            .partition_point(|&ts| ts <= target_ticks);
        let seek_ticks = if kf_pos == 0 {
            0
        } else {
            self.keyframe_timestamps[kf_pos - 1]
        };
        self.mkv
            .seek(seek_ticks)
            .map_err(|err| format!("Failed to seek Matroska/WebM: {err}"))?;
        match &mut self.codec {
            MatroskaCodec::H264 {
                decoder,
                length_size,
                codec_private,
            } => {
                if codec_private.is_empty() {
                    **decoder = rust_h264::decoder::OrderedDecoder::new();
                } else {
                    let (rebuilt, new_len_size) = new_h264_decoder_from_avcc_record(codec_private)?;
                    **decoder = rebuilt;
                    *length_size = new_len_size;
                }
            }
            MatroskaCodec::Vp9 { decoder } => {
                **decoder = make_vp9_decoder();
            }
        }
        recycle_pending_frames(&mut self.pending, pool);
        let start_frame =
            ((seek_ticks as f64) * self.timestamp_scale_ns / NANOS_PER_SEC * self.fps).round();
        self.emit_frame_index = if start_frame.is_finite() && start_frame >= 0.0 {
            start_frame as u32
        } else {
            0
        };
        self.synced_timestamp = false;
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
            let has_packet = match self.mkv.next_frame(&mut self.raw_frame) {
                Ok(more) => more,
                Err(err) => {
                    debug!("Matroska/WebM packet read ended with error: {err}");
                    false
                }
            };
            if !has_packet {
                if self.flushed {
                    return None;
                }
                self.flushed = true;
                if let MatroskaCodec::H264 { decoder, .. } = &mut self.codec {
                    let flushed_frames = decoder.flush();
                    push_decoded_h264_frames(
                        flushed_frames,
                        min_emit_frame,
                        &mut self.emit_frame_index,
                        &mut self.pending,
                        pool,
                    );
                }
                continue;
            }
            if self.raw_frame.track != self.track_number {
                continue;
            }
            let is_kf = self.raw_frame.is_keyframe == Some(true)
                || matches!(&self.codec, MatroskaCodec::Vp9 { .. })
                    && is_vp9_keyframe_packet(&self.raw_frame.data);
            if is_kf {
                let ts = self.raw_frame.timestamp;
                self.record_keyframe_timestamp(ts);
            }
            if !self.synced_timestamp {
                let secs =
                    (self.raw_frame.timestamp as f64) * self.timestamp_scale_ns / NANOS_PER_SEC;
                let frame_from_ts = (secs * self.fps).round();
                if frame_from_ts.is_finite() && frame_from_ts >= 0.0 {
                    self.emit_frame_index = frame_from_ts as u32;
                }
                self.synced_timestamp = true;
            }
            match &mut self.codec {
                MatroskaCodec::H264 {
                    decoder,
                    length_size,
                    codec_private,
                } => {
                    let nals = if codec_private.is_empty() {
                        rust_h264::nal::parse_annex_b(&self.raw_frame.data)
                    } else {
                        rust_h264::nal::parse_avcc(&self.raw_frame.data, *length_size)
                    };
                    let mut saw_idr = false;
                    for nal in nals {
                        if nal.nal_unit_type == rust_h264::nal::NalUnitType::SliceIdr {
                            saw_idr = true;
                        }
                        match decoder.decode_nal(&nal) {
                            Ok(frames) => push_decoded_h264_frames(
                                frames,
                                min_emit_frame,
                                &mut self.emit_frame_index,
                                &mut self.pending,
                                pool,
                            ),
                            Err(err) => debug!("Skipping Matroska H.264 NAL error: {err:?}"),
                        }
                    }
                    if saw_idr {
                        let ts = self.raw_frame.timestamp;
                        self.record_keyframe_timestamp(ts);
                    }
                }
                MatroskaCodec::Vp9 { decoder } => {
                    push_decoded_vp9_chunk(
                        decoder,
                        &self.raw_frame.data,
                        min_emit_frame,
                        &mut self.emit_frame_index,
                        &mut self.pending,
                        pool,
                    );
                }
            }
        }
    }
}
