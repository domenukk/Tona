#[cfg(feature = "symphonia-web")]
use symphonia::core::codecs::{
    CodecParameters,
    audio::{AudioDecoderOptions, CODEC_ID_NULL_AUDIO},
};
#[cfg(feature = "symphonia-web")]
use symphonia::core::errors::Error;
#[cfg(feature = "symphonia-web")]
use symphonia::core::formats::FormatOptions;
#[cfg(all(feature = "symphonia-web", feature = "std"))]
use symphonia::core::formats::probe::Hint;
#[cfg(all(feature = "symphonia-web", feature = "std"))]
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
#[cfg(all(feature = "symphonia-web", feature = "std"))]
use symphonia::core::meta::MetadataOptions;

#[cfg(feature = "symphonia-web")]
#[derive(Debug)]
pub struct DecodedAudio {
    pub sample_rate: u32,
    pub channels: usize,
    /// Interleaved audio samples
    pub samples: alloc::vec::Vec<f32>,
}

/// Decodes an audio file at `path` into interleaved f32 samples using Symphonia.
///
/// # Errors
/// Returns an error string if the file cannot be opened, the format cannot be
/// probed, no supported audio track is found, or the decoder cannot be created.
#[cfg(all(feature = "symphonia-web", feature = "std"))]
pub fn decode_audio_file(path: &str) -> Result<DecodedAudio, alloc::string::String> {
    use alloc::{boxed::Box, string::ToString};
    use std::fs::File;
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());

    let mut hint = Hint::new();
    let path_ext = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str());
    if let Some(ext) = path_ext {
        hint.with_extension(ext);
    }

    let meta_opts = MetadataOptions::default();
    let fmt_opts = FormatOptions::default();

    let mut format = symphonia::default::get_probe()
        .probe(&hint, mss, fmt_opts, meta_opts)
        .map_err(|e| e.to_string())?;

    let (track_id, audio_params) = format
        .tracks()
        .iter()
        .find_map(|t| match &t.codec_params {
            Some(CodecParameters::Audio(params)) if params.codec != CODEC_ID_NULL_AUDIO => {
                Some((t.id, params.clone()))
            }
            _ => None,
        })
        .ok_or("No supported audio track found")?;

    let dec_opts = AudioDecoderOptions::default();
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&audio_params, &dec_opts)
        .map_err(|e| e.to_string())?;

    let sample_rate = audio_params.sample_rate.unwrap_or(44100);
    let channels = audio_params
        .channels
        .as_ref()
        .map_or(2, symphonia::core::audio::Channels::count);

    let mut samples = alloc::vec::Vec::new();
    let mut packet_samples = alloc::vec::Vec::<f32>::new();

    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(Error::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(Error::IoError(err)) if err.kind() == std::io::ErrorKind::UnexpectedEof => {
                break;
            }
            Err(err) => {
                crate::logging::warn!("DJ decoder next_packet error: {err:?}");
                break;
            }
        };

        if packet.track_id != track_id {
            continue;
        }

        match decoder.decode(&packet) {
            Ok(decoded) => {
                decoded.copy_to_vec_interleaved(&mut packet_samples);
                samples.extend_from_slice(&packet_samples);
            }
            Err(Error::DecodeError(_)) => {}
            Err(_e) => break,
        }
    }

    Ok(DecodedAudio {
        sample_rate,
        channels,
        samples,
    })
}
