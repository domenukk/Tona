use super::types::{SampleData, SampleZone};

#[derive(Debug)]
pub struct SampleLookupContext<'a> {
    pub block_valid: &'a mut bool,
    pub block_start: &'a mut u32,
    pub block_buf: &'a mut alloc::vec::Vec<f32>,
    pub byte_buf: &'a mut alloc::vec::Vec<u8>,
    pub stream_idx: Option<usize>,
    pub rolling_cache: &'a [f32],
    pub cache_write_pos: u64,
}

#[must_use]
pub fn get_sample_flex(
    ctx: SampleLookupContext,
    zone: &SampleZone,
    pos: u64,
    sample_ch: usize,
    _storage: Option<&spin::Mutex<dyn crate::data_model::storage::Storage>>,
) -> f32 {
    let f_u32 = (pos >> 32) as u32;
    match &zone.data {
        SampleData::Ram(arc) => {
            let channels = zone.channels as usize;
            if channels == 0 {
                return 0.0;
            }
            let safe_ch = sample_ch.min(channels.saturating_sub(1));
            let limit = (arc.len() / channels).saturating_sub(1);
            let safe_idx = (f_u32 as usize).min(limit);
            let final_idx = safe_idx * channels + safe_ch;
            arc.get(final_idx).copied().unwrap_or(0.0)
        }
        SampleData::Disk(_info) => {
            if ctx.stream_idx.is_some() && !ctx.rolling_cache.is_empty() {
                let channels = zone.channels as usize;
                let frame_idx = pos >> 32;
                let absolute_idx = frame_idx * (channels as u64) + (sample_ch as u64);
                let earliest_valid = ctx
                    .cache_write_pos
                    .saturating_sub(ctx.rolling_cache.len() as u64);

                if absolute_idx >= earliest_valid && absolute_idx < ctx.cache_write_pos {
                    return ctx.rolling_cache
                        [(absolute_idx % ctx.rolling_cache.len() as u64) as usize];
                }
                return 0.0;
            }

            0.0
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::{sync::Arc, vec::Vec};

    use super::*;

    #[test]
    fn test_get_sample_flex_ram_mono() {
        let data = Arc::new(alloc::vec![0.1, 0.2, 0.3, 0.4]);
        let zone = SampleZone {
            data: SampleData::Ram(data),
            channels: 1,
            sample_rate: 44100.0,
            root_note: 60,
            note_range: (0, 127),
            velocity_range: (0.0, 1.0),
            loop_mode: crate::graph::LoopMode::Off,
            loop_start: 0.0,
            loop_end: 1.0,
            offset: 0.0,
            end: 1.0,
            tune_cents: 0,
            attenuation_db: 0.0,
            ampeg_attack: None,
            ampeg_decay: None,
            ampeg_sustain: None,
            ampeg_release: None,
            base_bpm: None,
            pan: 0.0,
            layer: 0,
            loop_crossfade_samples: 0,
        };

        let mut block_valid = false;
        let mut block_start = 0;
        let mut block_buf = Vec::new();
        let mut byte_buf = Vec::new();

        assert_eq!(
            get_sample_flex(
                SampleLookupContext {
                    block_valid: &mut block_valid,
                    block_start: &mut block_start,
                    block_buf: &mut block_buf,
                    byte_buf: &mut byte_buf,
                    stream_idx: None,
                    rolling_cache: &[],
                    cache_write_pos: 0,
                },
                &zone,
                0_u64 << 32,
                0,
                None
            ),
            0.1
        );
        assert_eq!(
            get_sample_flex(
                SampleLookupContext {
                    block_valid: &mut block_valid,
                    block_start: &mut block_start,
                    block_buf: &mut block_buf,
                    byte_buf: &mut byte_buf,
                    stream_idx: None,
                    rolling_cache: &[],
                    cache_write_pos: 0,
                },
                &zone,
                1_u64 << 32,
                0,
                None
            ),
            0.2
        );
        assert_eq!(
            get_sample_flex(
                SampleLookupContext {
                    block_valid: &mut block_valid,
                    block_start: &mut block_start,
                    block_buf: &mut block_buf,
                    byte_buf: &mut byte_buf,
                    stream_idx: None,
                    rolling_cache: &[],
                    cache_write_pos: 0,
                },
                &zone,
                3_u64 << 32,
                0,
                None
            ),
            0.4
        );
        assert_eq!(
            get_sample_flex(
                SampleLookupContext {
                    block_valid: &mut block_valid,
                    block_start: &mut block_start,
                    block_buf: &mut block_buf,
                    byte_buf: &mut byte_buf,
                    stream_idx: None,
                    rolling_cache: &[],
                    cache_write_pos: 0,
                },
                &zone,
                4_u64 << 32,
                0,
                None
            ),
            0.4
        ); // Clamped to limit
    }

    #[test]
    fn test_get_sample_flex_disk_mono() {
        let mut block_valid = false;
        let mut block_start = 0;
        let mut block_buf = Vec::new();
        let mut byte_buf = Vec::new();

        let zone = SampleZone {
            data: SampleData::Disk(crate::data_model::storage::SampleInfo {
                data_offset: 0,
                data_length: 6,
                sample_rate: 44100,
                num_samples: 3,
                channels: 1,
                bit_depth: 16,
                flags: 0,
            }),
            channels: 1,
            sample_rate: 44100.0,
            root_note: 60,
            note_range: (0, 127),
            velocity_range: (0.0, 1.0),
            loop_mode: crate::graph::LoopMode::Off,
            loop_start: 0.0,
            loop_end: 1.0,
            offset: 0.0,
            end: 1.0,
            tune_cents: 0,
            attenuation_db: 0.0,
            ampeg_attack: None,
            ampeg_decay: None,
            ampeg_sustain: None,
            ampeg_release: None,
            base_bpm: None,
            pan: 0.0,
            layer: 0,
            loop_crossfade_samples: 0,
        };

        let rolling_cache = [0.0, 1000.0 / 32768.0, 2000.0 / 32768.0];

        // Test that it returns cached values
        assert_eq!(
            get_sample_flex(
                SampleLookupContext {
                    block_valid: &mut block_valid,
                    block_start: &mut block_start,
                    block_buf: &mut block_buf,
                    byte_buf: &mut byte_buf,
                    stream_idx: Some(0),
                    rolling_cache: &rolling_cache,
                    cache_write_pos: 3,
                },
                &zone,
                1_u64 << 32,
                0,
                None
            ),
            1000.0 / 32768.0
        );

        // Test that it returns 0.0 for out of cache range
        assert_eq!(
            get_sample_flex(
                SampleLookupContext {
                    block_valid: &mut block_valid,
                    block_start: &mut block_start,
                    block_buf: &mut block_buf,
                    byte_buf: &mut byte_buf,
                    stream_idx: Some(0),
                    rolling_cache: &rolling_cache,
                    cache_write_pos: 3,
                },
                &zone,
                3_u64 << 32, // absolute_idx = 3, which is >= cache_write_pos (3)
                0,
                None
            ),
            0.0
        );
    }
}
