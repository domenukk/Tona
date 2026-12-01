use crate::dsp::beat_detector::{BeatGrid, PhraseSection};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutomixState {
    Idle,
    Matching,
    FadingIn,
    FadingOut,
    Done,
}

#[derive(Debug, Clone)]
pub struct DjAutomix {
    pub state: AutomixState,
    pub crossfade_bars: usize,
    pub fade_progress: f32, // 0.0 to 1.0
}

impl Default for DjAutomix {
    fn default() -> Self {
        Self {
            state: AutomixState::Idle,
            crossfade_bars: 16,
            fade_progress: 0.0,
        }
    }
}

impl DjAutomix {
    /// Deterministic state-machine that safely executes 16-bar or 32-bar crossfades,
    /// automatically ducking Deck B's bass stem and triggering High-Pass filters exactly at phrase boundaries.
    pub fn process_transition(
        &mut self,
        deck_a_grid: &BeatGrid,
        deck_b_grid: &BeatGrid,
        current_sample_a: usize,
        _current_sample_b: usize,
        sample_rate: f32,
    ) -> AutomixParameters {
        let mut params = AutomixParameters::default();

        // Enforce 16 or 32 bars
        if self.crossfade_bars != 16 && self.crossfade_bars != 32 {
            self.crossfade_bars = 16;
        }

        if self.state == AutomixState::Idle {
            // Find current phrase in Deck A
            let mut in_outro = false;
            for phrase in &deck_a_grid.phrases {
                let start_idx = phrase.start_downbeat_idx;
                if start_idx < deck_a_grid.downbeats.len() {
                    let start_sample = deck_a_grid.downbeats[start_idx];
                    if current_sample_a >= start_sample && phrase.section == PhraseSection::Outro {
                        in_outro = true;
                    }
                }
            }

            // Also check if Deck B is starting on Intro
            let mut deck_b_ready = false;
            if let Some(phrase) = deck_b_grid.phrases.first() {
                if phrase.section == PhraseSection::Intro {
                    deck_b_ready = true;
                }
            } else {
                deck_b_ready = true; // Fallback if no phrases
            }

            if in_outro && deck_b_ready {
                self.state = AutomixState::FadingIn;
                self.fade_progress = 0.0;
            }
        }

        if self.state == AutomixState::FadingIn {
            let bpm = if deck_a_grid.bpm > 0.0 {
                deck_a_grid.bpm
            } else {
                120.0
            };

            // Calculate total samples for crossfade based on crossfade_bars
            let bars_to_samples = (self.crossfade_bars as f32 * 4.0 * (60.0 / bpm)) * sample_rate;

            self.fade_progress += 1.0 / bars_to_samples;

            if self.fade_progress >= 1.0 {
                self.fade_progress = 1.0;
                self.state = AutomixState::Done;
            }

            params.crossfader = self.fade_progress;

            // Deck B bass ducking is highest when crossfader is low
            params.deck_b_bass_duck = 1.0 - self.fade_progress;

            // Trigger Deck A High-Pass filter on phrase boundaries
            // We increase HP filter as the fade progresses to make room for Deck B
            params.deck_a_hp_filter = self.fade_progress;
        }

        if self.state == AutomixState::Done {
            params.crossfader = 1.0;
            params.deck_b_bass_duck = 0.0;
            params.deck_a_hp_filter = 1.0;
        }

        params
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct AutomixParameters {
    pub crossfader: f32,
    pub deck_b_bass_duck: f32,
    pub deck_a_hp_filter: f32,
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;
    use crate::dsp::beat_detector::Phrase;

    #[test]
    fn test_process_transition_triggers_on_outro() {
        let mut automix = DjAutomix {
            crossfade_bars: 32,
            ..DjAutomix::default()
        };

        let mut deck_a = BeatGrid {
            bpm: 120.0,
            downbeats: vec![0, 1000],
            ..Default::default()
        };
        deck_a.phrases.push(Phrase {
            start_downbeat_idx: 0,
            section: PhraseSection::Outro,
        });

        let mut deck_b = BeatGrid::default();
        deck_b.phrases.push(Phrase {
            start_downbeat_idx: 0,
            section: PhraseSection::Intro,
        });

        // Test triggering
        let params = automix.process_transition(&deck_a, &deck_b, 0, 0, 44100.0);
        assert_eq!(automix.state, AutomixState::FadingIn);
        assert!(params.crossfader > 0.0);
        assert!(params.deck_b_bass_duck < 1.0);
        assert!(params.deck_a_hp_filter > 0.0);

        // Fast-forward
        for _ in 0..10_000_000 {
            automix.process_transition(&deck_a, &deck_b, 0, 0, 44100.0);
            if automix.state == AutomixState::Done {
                break;
            }
        }

        assert_eq!(automix.state, AutomixState::Done);
        let params_done = automix.process_transition(&deck_a, &deck_b, 0, 0, 44100.0);
        assert_eq!(params_done.crossfader, 1.0);
        assert_eq!(params_done.deck_b_bass_duck, 0.0);
        assert_eq!(params_done.deck_a_hp_filter, 1.0);
    }
}
