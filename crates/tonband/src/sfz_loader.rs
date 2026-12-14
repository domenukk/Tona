//! SFZ file loader — parses `.sfz` instrument files and loads referenced samples.

use alloc::{sync::Arc, vec::Vec};
use std::{
    collections::HashMap,
    io::{Error, ErrorKind},
    path::{Path, PathBuf},
};

use crate::{
    io::AudioFileReader,
    modules::sampler::{SampleData, SampleZone, SampleZoneArticulation},
    sfz::{SfzParser, SfzRegion},
};

#[cfg(all(feature = "symphonia-web", feature = "super-nodes"))]
fn build_sample_zone_and_articulation(
    region: &SfzRegion,
    data: Arc<Vec<f32>>,
    channels: u16,
    sample_rate: u32,
) -> std::io::Result<(SampleZone, SampleZoneArticulation)> {
    if channels == 0 {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "Audio sample has zero channels",
        ));
    }
    let total_frames = data.len() / usize::from(channels);
    let (mut zone, articulation) = region.to_sample_zone_and_articulation(total_frames);
    zone.data = SampleData::Ram(data);
    zone.channels = u32::from(channels);
    zone.sample_rate = sample_rate as f32;
    Ok((zone, articulation))
}

#[derive(Debug)]
#[cfg(all(feature = "symphonia-web", feature = "super-nodes"))]
pub struct SfzLoader;

#[cfg(all(feature = "symphonia-web", feature = "super-nodes"))]
impl SfzLoader {
    /// Loads an SFZ file and all referenced samples along with their companion
    /// [`SampleZoneArticulation`] metadata (round-robin sequence and choke groups),
    /// deduplicating decoded PCM buffers across regions referencing the same file.
    ///
    /// # Errors
    /// Returns an error if the SFZ file cannot be read, or if any sample fails to load.
    pub fn load_with_articulations<P: AsRef<Path>>(
        path: P,
    ) -> std::io::Result<Vec<(SampleZone, SampleZoneArticulation)>> {
        let path = path.as_ref();
        let sfz_text = std::fs::read_to_string(path)?;

        let resolver = |include_path: &str| {
            let parent = path.parent()?;
            let full_path = parent.join(include_path);
            match std::fs::read_to_string(&full_path) {
                Ok(text) => Some(text),
                Err(err) => {
                    crate::logging::debug!("SFZ include '{}' skipped: {err}", full_path.display());
                    None
                }
            }
        };

        let regions = SfzParser::parse_with_resolver(&sfz_text, resolver);
        let mut zones = Vec::with_capacity(regions.len());
        let mut decoded_cache: HashMap<PathBuf, (Arc<Vec<f32>>, u16, u32)> = HashMap::new();

        let parent = path.parent().unwrap_or_else(|| Path::new(""));

        for region in regions {
            if region.sample.is_empty() || region.sample.contains('\0') {
                continue;
            }
            let sample_path = parent.join(&region.sample);
            let (data, channels, sample_rate) =
                if let Some(cached) = decoded_cache.get(&sample_path) {
                    (Arc::clone(&cached.0), cached.1, cached.2)
                } else {
                    let sample_path_str = sample_path
                        .to_str()
                        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "Invalid sample path"))?;
                    let reader = AudioFileReader::open(sample_path_str)?;
                    let entry = (Arc::new(reader.data), reader.channels, reader.sample_rate);
                    decoded_cache.insert(sample_path, (Arc::clone(&entry.0), entry.1, entry.2));
                    entry
                };
            zones.push(build_sample_zone_and_articulation(
                &region,
                data,
                channels,
                sample_rate,
            )?);
        }

        Ok(zones)
    }

    /// Loads an SFZ file and all referenced samples.
    ///
    /// # Errors
    /// Returns an error if the SFZ file cannot be read, or if any sample fails to load.
    pub fn load<P: AsRef<Path>>(path: P) -> std::io::Result<Vec<SampleZone>> {
        Ok(Self::load_with_articulations(path)?
            .into_iter()
            .map(|(zone, _)| zone)
            .collect())
    }
}

#[cfg(all(test, feature = "symphonia-web", feature = "super-nodes"))]
mod tests {
    use super::*;

    #[test]
    fn test_build_sample_zone_rejects_zero_channels_and_normalizes_bounds() -> std::io::Result<()> {
        let region = SfzRegion {
            offset: Some(250),
            end: Some(750),
            loop_start: Some(300),
            loop_end: Some(700),
            seq_length: Some(4),
            seq_position: Some(3),
            group: Some(1),
            off_by: Some(1),
            ..SfzRegion::default()
        };

        match build_sample_zone_and_articulation(&region, Arc::new(vec![0.0; 1000]), 0, 48_000) {
            Ok(unexpected) => {
                return Err(Error::other(alloc::format!(
                    "zero-channel audio must return InvalidData, got {unexpected:?}"
                )));
            }
            Err(err) => assert_eq!(err.kind(), ErrorKind::InvalidData),
        }

        let (zone, art) =
            build_sample_zone_and_articulation(&region, Arc::new(vec![0.0; 2_000]), 2, 48_000)?;
        assert_eq!(zone.channels, 2);
        assert!((zone.offset - 0.25).abs() < 1e-6);
        assert!((zone.end - 0.75).abs() < 1e-6);
        assert!((zone.loop_start - 0.30).abs() < 1e-6);
        assert!((zone.loop_end - 0.70).abs() < 1e-6);
        assert_eq!(art.seq_length, 4);
        assert_eq!(art.seq_position, 2);
        assert_eq!(art.exclusive_group, Some(1));
        assert_eq!(art.off_by, Some(1));
        Ok(())
    }
}
