use audio_engine::commands::AudioCommand;
use bevy::prelude::*;
use uuid::Uuid;

use crate::audio::backend::AudioBackend;

/// Fallback sample rate (Hz) used when decoded container metadata omits sample rate.
const DEFAULT_DECODE_SAMPLE_RATE_HZ: u32 = 44_100;

#[derive(Debug)]
pub struct WaveEditorPlugin;

impl Plugin for WaveEditorPlugin {
    fn build(&self, app: &mut App) {
        // Only run if we actually have an audio backend
        app.add_systems(Update, handle_sfz_drop);
    }
}

fn handle_sfz_drop(
    mut events: MessageReader<bevy::window::FileDragAndDrop>,
    audio_backend: Option<Res<AudioBackend>>,
    mut commands: Commands,
    interaction_state: Res<crate::ui::interaction::InteractionState>,
) {
    let Some(backend) = audio_backend else { return };

    for event in events.read() {
        if let bevy::window::FileDragAndDrop::DroppedFile { path_buf, .. } = event
            && path_buf
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("sfz"))
        {
            info!("Dropped SFZ File: {:?}", path_buf);

            let Some(zones_to_load) = load_sfz_zones(path_buf) else {
                continue;
            };

            info!(
                "Loaded SFZ with {} zones. Spawning Multisampler...",
                zones_to_load.len()
            );

            let target_node_id = crate::audio::graph::NodeId(Uuid::new_v4());
            let spawn_pos = interaction_state.cursor_world_pos;

            spawn_multisampler_node(&mut commands, target_node_id, spawn_pos);

            let sfz_msg = audio_engine::graph::GraphMessage::LoadSampleZones {
                zones: zones_to_load,
            };
            if let Err(e) = backend.command_sender.send(AudioCommand::SendNodeMessage(
                audio_engine::NodeId(target_node_id.0),
                sfz_msg,
            )) {
                error!("Failed to send LoadSampleZones message: {:?}", e);
            }
        }
    }
}

/// Builds a [`audio_engine::modules::sampler::SampleZone`] from a parsed SFZ region and decoded
/// interleaved PCM buffer, normalizing frame-indexed `offset`/`end`/`loop_start`/`loop_end`
/// bounds against `audio_data.len() / channels`.
#[must_use]
fn build_sample_zone_from_decoded(
    region: &audio_engine::sfz::SfzRegion,
    audio_data: Vec<f32>,
    channels: usize,
    sample_rate: usize,
) -> Option<audio_engine::modules::sampler::SampleZone> {
    let channel_count = match u32::try_from(channels) {
        Ok(count) if count > 0 => count,
        Ok(_) => {
            warn!("SFZ sample '{}' reported zero channels", region.sample);
            return None;
        }
        Err(err) => {
            warn!(
                error = %err,
                "SFZ sample '{}' reported out-of-range channel count {channels}",
                region.sample
            );
            return None;
        }
    };

    let total_frames = audio_data.len() / channels;
    let mut zone = region.to_sample_zone_with_frames(total_frames);
    zone.data = audio_engine::modules::sampler::SampleData::Ram(std::sync::Arc::new(audio_data));
    zone.channels = channel_count;
    zone.sample_rate = sample_rate as f32;
    Some(zone)
}

fn load_sfz_zones(
    path_buf: &std::path::PathBuf,
) -> Option<Vec<audio_engine::modules::sampler::SampleZone>> {
    let sfz_text = match std::fs::read_to_string(path_buf) {
        Ok(text) => text,
        Err(e) => {
            error!("Failed to read SFZ file {:?}: {}", path_buf, e);
            return None;
        }
    };

    let regions = audio_engine::sfz::SfzParser::parse(&sfz_text);
    let parent_dir = path_buf
        .parent()
        .unwrap_or_else(|| std::path::Path::new(""));
    let mut zones = Vec::new();

    for region in regions {
        let sample_path = parent_dir.join(&region.sample);
        if !sample_path.exists() {
            warn!("SFZ missing sample file: {:?}", sample_path);
            continue;
        }

        match decode_wav(&sample_path) {
            Ok((audio_data, channels, sample_rate)) => {
                if let Some(zone) =
                    build_sample_zone_from_decoded(&region, audio_data, channels, sample_rate)
                {
                    zones.push(zone);
                }
            }
            Err(e) => {
                error!("Failed to decode sample {:?}: {}", sample_path, e);
            }
        }
    }

    if zones.is_empty() {
        warn!("No valid samples loaded from SFZ.");
        return None;
    }

    Some(zones)
}

fn spawn_multisampler_node(
    commands: &mut Commands,
    target_node_id: crate::audio::graph::NodeId,
    spawn_pos: Vec2,
) {
    commands.queue(Box::new(move |world: &mut World| {
        let cmd = crate::ui::undo::AddNodeCommand::new(
            target_node_id,
            "Multisampler".to_string(),
            spawn_pos,
            None,
        );
        world.resource_scope(|world, mut stack: Mut<crate::ui::undo::UndoStack>| {
            stack.push(cmd, world);
        });
    }));
}

/// Helper to decode audio files into flat f32 vectors (interleaved) using symphonia
fn decode_wav(
    path: &std::path::Path,
) -> Result<(Vec<f32>, usize, usize), Box<dyn std::error::Error>> {
    use symphonia::core::{
        codecs::{
            CodecParameters,
            audio::{AudioDecoderOptions, CODEC_ID_NULL_AUDIO},
        },
        formats::{FormatOptions, probe::Hint},
        io::{MediaSourceStream, MediaSourceStreamOptions},
        meta::MetadataOptions,
    };

    let file = Box::new(std::fs::File::open(path)?);
    let mss = MediaSourceStream::new(file, MediaSourceStreamOptions::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| format!("Symphonia probe failed: {e:?}"))?;

    let audio_params = format
        .tracks()
        .iter()
        .find_map(|t| match &t.codec_params {
            Some(CodecParameters::Audio(params)) if params.codec != CODEC_ID_NULL_AUDIO => {
                Some(params.clone())
            }
            _ => None,
        })
        .ok_or("No default track finding")?;

    let sample_rate = audio_params
        .sample_rate
        .unwrap_or(DEFAULT_DECODE_SAMPLE_RATE_HZ) as usize;
    let channels = audio_params
        .channels
        .as_ref()
        .map_or(1, symphonia::core::audio::Channels::count);

    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&audio_params, &AudioDecoderOptions::default())
        .map_err(|e| format!("Symphonia decoder failed: {e:?}"))?;

    let mut audio_data = Vec::new();
    let mut packet_samples = Vec::<f32>::new();

    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(symphonia::core::errors::Error::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(e) => {
                bevy::log::warn!("Failed to read next packet from audio file: {e:?}");
                break;
            }
        };

        match decoder.decode(&packet) {
            Ok(audio_buf) => {
                audio_buf.copy_to_vec_interleaved(&mut packet_samples);
                audio_data.extend_from_slice(&packet_samples);
            }
            Err(symphonia::core::errors::Error::DecodeError(msg)) => {
                bevy::log::debug!("Skipping undecodable audio packet in {:?}: {msg}", path);
            }
            Err(e) => {
                bevy::log::warn!("Failed to decode audio packet: {e:?}");
                break;
            }
        }
    }

    Ok((audio_data, channels, sample_rate))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_sample_zone_normalizes_sfz_frame_bounds_and_rejects_zero_channels() {
        let regions = audio_engine::sfz::SfzParser::parse(
            "<region> sample=pad.wav offset=250 loop_start=500 loop_end=750",
        );
        assert_eq!(regions.len(), 1);
        let region = &regions[0];

        assert!(
            build_sample_zone_from_decoded(region, vec![0.0; 100], 0, 48_000).is_none(),
            "Zero channel count must be rejected without panicking"
        );

        // Stereo buffer with 2,000 interleaved samples => 1,000 frames.
        let zone = build_sample_zone_from_decoded(region, vec![0.0; 2_000], 2, 48_000)
            .expect("valid stereo sample zone");
        assert_eq!(zone.channels, 2);
        assert!((zone.offset - 0.25).abs() < 1e-4);
        assert!((zone.loop_start - 0.5).abs() < 1e-4);
        assert!((zone.loop_end - 0.75).abs() < 1e-4);
    }
}
