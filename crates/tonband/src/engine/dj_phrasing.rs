use crate::dsp::beat_detector::{BeatGrid, Phrase, PhraseSection};

#[derive(Debug)]
pub struct DjPhrasing;

impl DjPhrasing {
    /// Offline analyzer that classifies transient energy evolution to label track sections
    /// (Intro, Build, Drop, Break, Outro) and write them to the `BeatGrid` struct.
    pub fn analyze_phrases(audio: &[f32], _sample_rate: f32, grid: &mut BeatGrid) {
        let mut phrases = alloc::vec::Vec::new();
        if grid.downbeats.is_empty() {
            return;
        }

        let beats_per_bar = 4;
        let bars_per_phrase = 16;
        let downbeats_per_phrase = beats_per_bar * bars_per_phrase;

        let num_downbeats = grid.downbeats.len();

        for chunk_start in (0..num_downbeats).step_by(downbeats_per_phrase) {
            let chunk_end = (chunk_start + downbeats_per_phrase).min(num_downbeats);
            if chunk_end == chunk_start {
                break;
            }

            let start_sample = grid.downbeats[chunk_start];
            // approximate end sample
            let end_sample = if chunk_end < num_downbeats {
                grid.downbeats[chunk_end]
            } else {
                audio.len()
            };

            let block = &audio[start_sample..end_sample.min(audio.len())];
            let mut energy = 0.0;
            for &s in block {
                energy += s * s;
            }
            let avg_energy = if block.is_empty() {
                0.0
            } else {
                energy / block.len() as f32
            };

            let section = if chunk_start == 0 {
                PhraseSection::Intro
            } else if chunk_start >= num_downbeats.saturating_sub(downbeats_per_phrase) {
                PhraseSection::Outro
            } else if avg_energy > 0.5 {
                PhraseSection::Drop
            } else if avg_energy > 0.3 {
                PhraseSection::Build
            } else {
                PhraseSection::Break
            };

            phrases.push(Phrase {
                start_downbeat_idx: chunk_start,
                section,
            });
        }
        grid.phrases = phrases;
    }

    /// Returns the ideal transition cue point (in beats from track start)
    /// for a phrase-locked crossfade.
    ///
    /// Finds the nearest upcoming 8-bar (32-beat) phrase boundary at or after
    /// `current_beat`. If the grid has no downbeats or the current position is
    /// past the last phrase, returns `None`.
    ///
    /// # Arguments
    /// * `grid` — The analysed beat grid with downbeat positions.
    /// * `current_beat` — The current playback position in beats.
    /// * `bpm` — Beats per minute (used to convert sample positions to beats).
    /// * `sample_rate` — Audio sample rate in Hz.
    #[must_use]
    pub fn ideal_transition_cue(
        grid: &BeatGrid,
        current_beat: f64,
        bpm: f64,
        sample_rate: f64,
    ) -> Option<f64> {
        /// Number of beats in an 8-bar phrase (4 beats/bar × 8 bars).
        const BEATS_PER_PHRASE: f64 = 32.0;

        if grid.downbeats.is_empty() || bpm <= 0.0 || sample_rate <= 0.0 {
            return None;
        }

        let samples_per_beat = sample_rate * 60.0 / bpm;

        // Find the first downbeat that is at or after current_beat and
        // falls on an 8-bar phrase boundary (every 32nd beat from the start).
        for (idx, &sample_pos) in grid.downbeats.iter().enumerate() {
            let beat_pos = sample_pos as f64 / samples_per_beat;
            if beat_pos < current_beat {
                continue;
            }
            // Check if this downbeat index is a phrase boundary
            // (every 32nd downbeat from the start).
            if idx % BEATS_PER_PHRASE as usize == 0 {
                return Some(beat_pos);
            }
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    #[test]
    fn test_analyze_phrases() {
        // Create downbeats that allow exactly 4 phrases (Intro, 2x middle, Outro)
        // 4 phrases * 64 downbeats_per_phrase = 256 downbeats.
        let num_downbeats = 256;
        let mut downbeats = alloc::vec::Vec::with_capacity(num_downbeats);
        for i in 0..num_downbeats {
            downbeats.push(i * 100); // 100 samples per downbeat
        }

        let mut grid = BeatGrid {
            downbeats,
            bpm: 120.0,
            phrases: vec![],
            confidence: 0.0,
            tempo_map: vec![],
        };

        let mut audio = alloc::vec::Vec::new();
        audio.resize(256 * 100, 0.0);

        // Phrase 0: Intro (0..64) -> handled by chunk_start == 0
        // Phrase 1: Drop (64..128) -> we inject high energy
        for sample in &mut audio[6400..12800] {
            *sample = 0.8; // squared = 0.64 > 0.5
        }

        // Phrase 2: Build (128..192) -> we inject medium energy
        for sample in &mut audio[12800..19200] {
            *sample = 0.6; // squared = 0.36 > 0.3
        }

        // Phrase 3: Outro (192..256) -> handled by the end condition

        DjPhrasing::analyze_phrases(&audio, 44100.0, &mut grid);

        assert_eq!(grid.phrases.len(), 4);
        assert_eq!(grid.phrases[0].section, PhraseSection::Intro);
        assert_eq!(grid.phrases[1].section, PhraseSection::Drop);
        assert_eq!(grid.phrases[2].section, PhraseSection::Build);
        assert_eq!(grid.phrases[3].section, PhraseSection::Outro);
    }

    #[test]
    fn test_analyze_phrases_break() {
        // Test Break phrase: low energy in the middle
        let num_downbeats = 192; // 3 phrases
        let mut downbeats = alloc::vec::Vec::with_capacity(num_downbeats);
        for i in 0..num_downbeats {
            downbeats.push(i * 10);
        }

        let mut grid = BeatGrid {
            downbeats,
            bpm: 120.0,
            phrases: vec![],
            confidence: 0.0,
            tempo_map: vec![],
        };

        let audio = vec![0.1; 1920]; // 0.1 squared = 0.01 (Break)

        DjPhrasing::analyze_phrases(&audio, 44100.0, &mut grid);

        assert_eq!(grid.phrases.len(), 3);
        assert_eq!(grid.phrases[0].section, PhraseSection::Intro);
        assert_eq!(grid.phrases[1].section, PhraseSection::Break);
        assert_eq!(grid.phrases[2].section, PhraseSection::Outro);
    }

    #[test]
    fn test_ideal_transition_cue_finds_next_phrase_boundary() {
        // 128 downbeats at 100 samples apart → BPM = 44100*60/100 = 26460.
        let sample_rate = 44100.0;
        let num_downbeats = 128;
        let samples_per_beat = 100;
        let bpm = sample_rate * 60.0 / samples_per_beat as f64;

        let downbeats: alloc::vec::Vec<usize> =
            (0..num_downbeats).map(|i| i * samples_per_beat).collect();
        let grid = BeatGrid {
            downbeats,
            bpm: bpm as f32,
            ..Default::default()
        };

        // At beat 0, the first phrase boundary is at index 0 → beat 0.0
        let cue = DjPhrasing::ideal_transition_cue(&grid, 0.0, bpm, sample_rate);
        assert!(cue.is_some(), "Should find a transition cue");
        assert!(
            (cue.unwrap() - 0.0).abs() < 0.01,
            "First cue should be at beat 0"
        );

        // At beat 1.0, next phrase boundary is at index 32 → beat 32.0
        let cue = DjPhrasing::ideal_transition_cue(&grid, 1.0, bpm, sample_rate);
        assert!(cue.is_some(), "Should find next phrase boundary");
        assert!(
            (cue.unwrap() - 32.0).abs() < 0.01,
            "Next phrase boundary should be at beat 32, got {}",
            cue.unwrap()
        );

        // At beat 33.0, next phrase boundary is at index 64 → beat 64.0
        let cue = DjPhrasing::ideal_transition_cue(&grid, 33.0, bpm, sample_rate);
        assert!(cue.is_some());
        assert!(
            (cue.unwrap() - 64.0).abs() < 0.01,
            "Expected beat 64, got {}",
            cue.unwrap()
        );
    }

    #[test]
    fn test_ideal_transition_cue_empty_grid() {
        let grid = BeatGrid::default();
        assert!(DjPhrasing::ideal_transition_cue(&grid, 0.0, 120.0, 44100.0).is_none());
    }

    #[test]
    fn test_ideal_transition_cue_past_end() {
        let downbeats: alloc::vec::Vec<usize> = (0..32).map(|i| i * 100).collect();
        let grid = BeatGrid {
            downbeats,
            bpm: 120.0,
            ..Default::default()
        };
        // Current beat is way past all downbeats
        assert!(DjPhrasing::ideal_transition_cue(&grid, 99999.0, 120.0, 44100.0).is_none());
    }

    #[test]
    fn test_ideal_transition_cue_invalid_bpm() {
        let downbeats: alloc::vec::Vec<usize> = (0..64).map(|i| i * 100).collect();
        let grid = BeatGrid {
            downbeats,
            bpm: 120.0,
            ..Default::default()
        };
        assert!(DjPhrasing::ideal_transition_cue(&grid, 0.0, 0.0, 44100.0).is_none());
        assert!(DjPhrasing::ideal_transition_cue(&grid, 0.0, -1.0, 44100.0).is_none());
        assert!(DjPhrasing::ideal_transition_cue(&grid, 0.0, 120.0, 0.0).is_none());
    }
}
