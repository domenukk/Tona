//! Compressed-format seekable audio source using Symphonia's accurate `FormatReader::seek`.

use alloc::{boxed::Box, format, vec::Vec};
use std::{fs::File, io::ErrorKind, path::Path};

use symphonia::core::{
    codecs::{
        CodecParameters,
        audio::{AudioDecoder, AudioDecoderOptions},
    },
    errors::{Error as SymphoniaError, SeekErrorKind},
    formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType, probe::Hint},
    io::{MediaSourceStream, MediaSourceStreamOptions},
    meta::MetadataOptions,
    units::{Duration as SymphoniaDuration, TimeBase, Timestamp},
};

use super::{
    StreamOpenError,
    pool::{SeekableAudioSource, SourceReadStatus},
};
use crate::spooling::{QueuedStreamFrame, StreamMetadata};

const MAX_DECODE_ERROR_RETRIES_PER_READ: usize = 32;

/// Compressed-format seekable stream source (FLAC, Ogg, MP3, AAC, MP4, AIFF, etc.).
///
/// Uses `FormatReader::seek(SeekMode::Accurate, SeekTo::Timestamp { ts, track_id })`
/// followed by `AudioDecoder::reset()` and skips only the intra-packet remainder,
/// avoiding O(N) decode-from-zero seek penalties.
pub(crate) struct SymphoniaSeekableSource {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    start_ts: Timestamp,
    time_base: Option<TimeBase>,
    sample_rate: u32,
    channels: u16,
    total_frames: Option<u64>,
    next_emit_frame: u64,
    at_eof: bool,
    interleaved_scratch: Vec<f32>,
}

impl core::fmt::Debug for SymphoniaSeekableSource {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SymphoniaSeekableSource")
            .field("track_id", &self.track_id)
            .field("sample_rate", &self.sample_rate)
            .field("channels", &self.channels)
            .field("total_frames", &self.total_frames)
            .field("next_emit_frame", &self.next_emit_frame)
            .field("at_eof", &self.at_eof)
            .finish_non_exhaustive()
    }
}

impl SymphoniaSeekableSource {
    pub(crate) fn open(path: &Path) -> Result<Self, StreamOpenError> {
        let file = Box::new(File::open(path).map_err(StreamOpenError::Io)?);
        let mss = MediaSourceStream::new(file, MediaSourceStreamOptions::default());

        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }

        let format = symphonia::default::get_probe()
            .probe(
                &hint,
                mss,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(|err| StreamOpenError::UnsupportedFormat(format!("probe failed: {err}")))?;

        let track = format
            .default_track(TrackType::Audio)
            .ok_or_else(|| {
                StreamOpenError::UnsupportedFormat(alloc::string::String::from(
                    "container has no default audio track",
                ))
            })?
            .clone();

        let audio_params = track
            .codec_params
            .as_ref()
            .and_then(CodecParameters::audio)
            .cloned()
            .ok_or(StreamOpenError::InvalidMetadata(
                "track missing audio codec parameters",
            ))?;

        let sample_rate = audio_params
            .sample_rate
            .ok_or(StreamOpenError::InvalidMetadata(
                "audio track missing sample rate",
            ))?;
        if sample_rate == 0 {
            return Err(StreamOpenError::InvalidMetadata(
                "audio track has zero sample rate",
            ));
        }

        let channel_count = audio_params
            .channels
            .as_ref()
            .map(symphonia::core::audio::Channels::count)
            .ok_or(StreamOpenError::InvalidMetadata(
                "audio track missing channel layout",
            ))?;
        let channels = u16::try_from(channel_count)
            .map_err(|_overflow| StreamOpenError::InvalidMetadata("channel count exceeds u16"))?;
        if channels == 0 {
            return Err(StreamOpenError::InvalidMetadata(
                "audio track has zero channels",
            ));
        }

        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(&audio_params, &AudioDecoderOptions::default())
            .map_err(|err| {
                StreamOpenError::UnsupportedFormat(format!("audio decoder init failed: {err}"))
            })?;

        let total_frames = track.num_frames.or_else(|| {
            track
                .duration
                .map(|dur| ticks_to_frames(dur.get(), track.time_base, sample_rate))
        });

        Ok(Self {
            format,
            decoder,
            track_id: track.id,
            start_ts: track.start_ts,
            time_base: track.time_base,
            sample_rate,
            channels,
            total_frames,
            next_emit_frame: 0,
            at_eof: false,
            interleaved_scratch: Vec::new(),
        })
    }

    #[must_use]
    fn frame_to_timestamp(&self, frame: u64) -> Timestamp {
        let ticks = frames_to_ticks(frame, self.time_base, self.sample_rate);
        self.start_ts.saturating_add(SymphoniaDuration::new(ticks))
    }

    #[must_use]
    fn timestamp_to_frame(&self, ts: Timestamp) -> u64 {
        let rel_ticks = ts.get().saturating_sub(self.start_ts.get()).max(0) as u64;
        ticks_to_frames(rel_ticks, self.time_base, self.sample_rate)
    }
}

#[must_use]
fn frames_to_ticks(frame: u64, time_base: Option<TimeBase>, sample_rate: u32) -> u64 {
    match time_base {
        Some(tb) => {
            let num = u128::from(frame).saturating_mul(u128::from(tb.denom.get()));
            let den = u128::from(sample_rate)
                .saturating_mul(u128::from(tb.numer.get()))
                .max(1);
            (num / den).min(i64::MAX as u128) as u64
        }
        None => frame,
    }
}

#[must_use]
fn ticks_to_frames(ticks: u64, time_base: Option<TimeBase>, sample_rate: u32) -> u64 {
    match time_base {
        Some(tb) => {
            let num = u128::from(ticks)
                .saturating_mul(u128::from(sample_rate))
                .saturating_mul(u128::from(tb.numer.get()));
            let den = u128::from(tb.denom.get()).max(1);
            (num / den).min(u64::MAX as u128) as u64
        }
        None => ticks,
    }
}

impl SeekableAudioSource for SymphoniaSeekableSource {
    fn metadata(&self) -> StreamMetadata {
        StreamMetadata {
            total_frames: self.total_frames,
            sample_rate: self.sample_rate,
            channels: self.channels,
        }
    }

    fn seek_to_frame(&mut self, target_frame: u64) -> Result<(), StreamOpenError> {
        if self.total_frames.is_some_and(|total| target_frame >= total) {
            self.next_emit_frame = target_frame;
            self.at_eof = true;
            return Ok(());
        }

        let ts = self.frame_to_timestamp(target_frame);
        match self.format.seek(
            SeekMode::Accurate,
            SeekTo::Timestamp {
                ts,
                track_id: self.track_id,
            },
        ) {
            Ok(_seeked_to) => {
                self.decoder.reset();
                self.next_emit_frame = target_frame;
                self.at_eof = false;
                Ok(())
            }
            Err(SymphoniaError::SeekError(SeekErrorKind::OutOfRange)) => {
                self.next_emit_frame = target_frame;
                self.at_eof = true;
                Ok(())
            }
            Err(err) => Err(StreamOpenError::UnsupportedFormat(format!(
                "symphonia seek failed at frame {target_frame}: {err}"
            ))),
        }
    }

    fn read_frames(
        &mut self,
        max_frames: usize,
        generation: u32,
        out: &mut Vec<QueuedStreamFrame>,
    ) -> Result<SourceReadStatus, StreamOpenError> {
        if self.at_eof || max_frames == 0 {
            return Ok(SourceReadStatus::Eof);
        }

        let mut decode_errors = 0usize;
        while out.is_empty() {
            let packet = match self.format.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => {
                    self.at_eof = true;
                    return Ok(SourceReadStatus::Eof);
                }
                Err(SymphoniaError::IoError(err)) if err.kind() == ErrorKind::UnexpectedEof => {
                    self.at_eof = true;
                    return Ok(SourceReadStatus::Eof);
                }
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(err) => {
                    return Err(StreamOpenError::UnsupportedFormat(format!(
                        "symphonia next_packet error: {err}"
                    )));
                }
            };

            if packet.track_id != self.track_id {
                continue;
            }

            let packet_start_frame = self.timestamp_to_frame(packet.pts);
            match self.decoder.decode(&packet) {
                Ok(audio_buf) => {
                    let decoded_frames = audio_buf.frames();
                    if decoded_frames == 0 {
                        continue;
                    }
                    let packet_end_frame = packet_start_frame.saturating_add(decoded_frames as u64);
                    if packet_end_frame <= self.next_emit_frame {
                        continue;
                    }

                    audio_buf.copy_to_vec_interleaved(&mut self.interleaved_scratch);
                    let skip_frames =
                        self.next_emit_frame.saturating_sub(packet_start_frame) as usize;
                    let channels = usize::from(self.channels);
                    let emit_count = decoded_frames.saturating_sub(skip_frames);
                    out.reserve(emit_count);

                    let start_emit = self.next_emit_frame;
                    if channels == 1 {
                        for (rel, &sample) in self
                            .interleaved_scratch
                            .iter()
                            .skip(skip_frames)
                            .take(emit_count)
                            .enumerate()
                        {
                            out.push(QueuedStreamFrame::mono(
                                start_emit.saturating_add(rel as u64),
                                generation,
                                sample,
                            ));
                        }
                    } else {
                        for (rel, frame_samples) in self
                            .interleaved_scratch
                            .chunks_exact(channels)
                            .skip(skip_frames)
                            .take(emit_count)
                            .enumerate()
                        {
                            out.push(QueuedStreamFrame::stereo(
                                start_emit.saturating_add(rel as u64),
                                generation,
                                frame_samples[0],
                                frame_samples[1],
                            ));
                        }
                    }
                    self.next_emit_frame = self.next_emit_frame.saturating_add(emit_count as u64);
                }
                Err(SymphoniaError::DecodeError(msg)) => {
                    crate::logging::warn!("SymphoniaSeekableSource decode error (skipping): {msg}");
                    decode_errors += 1;
                    if decode_errors >= MAX_DECODE_ERROR_RETRIES_PER_READ {
                        self.at_eof = true;
                        return Ok(SourceReadStatus::Eof);
                    }
                }
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset();
                }
                Err(err) => {
                    return Err(StreamOpenError::UnsupportedFormat(format!(
                        "symphonia decode failure: {err}"
                    )));
                }
            }
        }

        if self
            .total_frames
            .is_some_and(|total| self.next_emit_frame >= total)
        {
            self.at_eof = true;
            Ok(SourceReadStatus::Eof)
        } else {
            Ok(SourceReadStatus::FramesRead)
        }
    }
}
