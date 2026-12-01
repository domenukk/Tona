use std::io::Cursor;

use symphonia::core::{
    codecs::{
        CodecParameters,
        audio::{AudioDecoderOptions, CODEC_ID_NULL_AUDIO},
    },
    errors::Error,
    formats::{FormatOptions, probe::Hint},
    io::{MediaSourceStream, MediaSourceStreamOptions},
    meta::MetadataOptions,
};

/// Decoded audio data.
#[derive(Debug, Clone)]
pub struct DecodedAudio {
    /// Interleaved audio samples (e.g. L, R, L, R...).
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    pub channels: u32,
}

/// Decodes raw audio bytes into interleaved `f32` samples.
///
/// # Errors
/// Returns an error if the audio data cannot be probed, decoded, or has no supported tracks.
pub fn decode_audio_bytes(
    data: &[u8],
    extension_hint: Option<&str>,
) -> Result<DecodedAudio, Box<dyn std::error::Error>> {
    let cursor = Cursor::new(data.to_vec()); // Clone needed because MSS takes ownership of Box<dyn MediaSource>
    let mss = MediaSourceStream::new(Box::new(cursor), MediaSourceStreamOptions::default());

    let mut hint = Hint::new();
    if let Some(ext) = extension_hint {
        hint.with_extension(ext);
    }
    decode_mss(mss, hint)
}

/// Decodes an audio file from disk into interleaved `f32` samples.
///
/// # Errors
/// Returns an error if the file cannot be opened, probed, or decoded.
pub fn decode_audio_file(
    path: &std::path::Path,
) -> Result<DecodedAudio, Box<dyn std::error::Error>> {
    let src = std::fs::File::open(path)?;
    let mss = MediaSourceStream::new(Box::new(src), MediaSourceStreamOptions::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    decode_mss(mss, hint)
}

fn decode_mss(
    mss: MediaSourceStream,
    hint: Hint,
) -> Result<DecodedAudio, Box<dyn std::error::Error>> {
    let meta_opts: MetadataOptions = MetadataOptions::default();
    let fmt_opts: FormatOptions = FormatOptions::default();

    let mut format = symphonia::default::get_probe().probe(&hint, mss, fmt_opts, meta_opts)?;

    let (track_id, audio_params) = format
        .tracks()
        .iter()
        .find_map(|t| match &t.codec_params {
            Some(CodecParameters::Audio(params)) if params.codec != CODEC_ID_NULL_AUDIO => {
                Some((t.id, params.clone()))
            }
            _ => None,
        })
        .ok_or("no supported audio tracks")?;

    let dec_opts = AudioDecoderOptions::default();
    let mut decoder =
        symphonia::default::get_codecs().make_audio_decoder(&audio_params, &dec_opts)?;

    let mut samples: Vec<f32> = Vec::new();
    let mut packet_samples: Vec<f32> = Vec::new();
    let mut sample_rate_opt = audio_params.sample_rate.filter(|&sr| sr > 0);
    let mut channels = audio_params
        .channels
        .as_ref()
        .map_or(0, |c| c.count() as u32);

    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(Error::IoError(ref e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                break;
            }
            Err(Error::IoError(e)) => return Err(Box::new(e)),
            Err(e) => return Err(Box::new(e)),
        };

        if packet.track_id != track_id {
            continue;
        }

        match decoder.decode(&packet) {
            Ok(sample_buf) => {
                if sample_rate_opt.is_none() {
                    let spec = sample_buf.spec();
                    sample_rate_opt = Some(spec.rate());
                    channels = spec.channels().count() as u32;
                }

                sample_buf.copy_to_vec_interleaved(&mut packet_samples);
                samples.extend_from_slice(&packet_samples);
            }
            Err(Error::DecodeError(_)) => (), // ignore decode errors in stream
            Err(e) => return Err(Box::new(e)),
        }
    }

    let sample_rate = sample_rate_opt.ok_or("decoded audio stream reported no sample rate")?;
    Ok(DecodedAudio {
        samples,
        sample_rate,
        channels,
    })
}
