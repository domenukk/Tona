//! Live performance state machine and follow action evaluation (`SPEC.md` §16).

extern crate alloc;

use alloc::{
    string::{String, ToString},
    vec::Vec,
};
use core::fmt;

use fast_rands::{Rand as _, RomuDuoJrRand};
use hashbrown::HashMap;
use serde::{Deserialize, Serialize};

use crate::{
    ast::{FollowTarget, LiveBlock},
    evaluator::{Evaluator, values::Environment},
};

/// Default deterministic RNG seed for [`FollowAction::Random`] selection (`M39.7`).
pub const DEFAULT_LIVE_FOLLOW_RNG_SEED: u64 = 0x5649_4245_4C49_5645;

const FOLLOW_LABEL_NEXT: &str = "next";
const FOLLOW_LABEL_REPEAT: &str = "repeat";
const FOLLOW_LABEL_RANDOM: &str = "random";
const FOLLOW_LABEL_FIRST: &str = "first";
const FOLLOW_LABEL_STOP: &str = "stop";
const FOLLOW_LABEL_BACK: &str = "back";

/// Strongly-typed follow action executed at a clip or section loop boundary (`SPEC.md` §16.1, `M39.7`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FollowAction {
    /// Advance to the next declared section in file order.
    Next,
    /// Repeat the current clip/section continuously from its start.
    Repeat,
    /// Choose a section pseudo-randomly via deterministic `fast_rands` RNG.
    Random,
    /// Jump back to the first declared section.
    First,
    /// Launch a specific named section (`#section`).
    Section(String),
    /// Stop playback on the active clip/scene.
    Stop,
    /// Return playback to the `song { }` arrangement timeline.
    Back,
}

impl FollowAction {
    /// Converts a parsed AST [`FollowTarget`] into a distinct [`FollowAction`].
    #[must_use]
    pub fn from_target(target: &FollowTarget) -> Self {
        match target {
            FollowTarget::Next => Self::Next,
            FollowTarget::Stop => Self::Stop,
            FollowTarget::Back => Self::Back,
            FollowTarget::Section(raw) => Self::from_token(raw),
        }
    }

    /// Parses a single target token (`"next"`, `"repeat"`, `"random"`, `"first"`, `"stop"`,
    /// `"back"`, or `"#section"`) into a [`FollowAction`].
    #[must_use]
    pub fn from_token(raw: &str) -> Self {
        let trimmed = raw.trim();
        let has_hash = trimmed.starts_with('#');
        let clean = trimmed.trim_start_matches('#').trim();
        if clean.is_empty() {
            return Self::Repeat;
        }
        if !has_hash {
            if clean.eq_ignore_ascii_case("next") {
                return Self::Next;
            }
            if clean.eq_ignore_ascii_case("repeat")
                || clean.eq_ignore_ascii_case("loop")
                || clean.eq_ignore_ascii_case("again")
            {
                return Self::Repeat;
            }
            if clean.eq_ignore_ascii_case("random") || clean.eq_ignore_ascii_case("any") {
                return Self::Random;
            }
            if clean.eq_ignore_ascii_case("first") {
                return Self::First;
            }
            if clean.eq_ignore_ascii_case("stop") {
                return Self::Stop;
            }
            if clean.eq_ignore_ascii_case("back") || clean.eq_ignore_ascii_case("arrangement") {
                return Self::Back;
            }
        }
        Self::Section(clean.to_string())
    }

    /// Parses a follow-action clause such as `"Next"`, `"Repeat"`, `"Random"`, `"First"`,
    /// `"then random"`, or `"x2 then #drop"` into `(repeats, FollowAction)`.
    #[must_use]
    pub fn parse_clause(raw: &str) -> (u32, Self) {
        let tokens: Vec<&str> = raw.split_whitespace().collect();
        if tokens.is_empty() {
            return (1, Self::Repeat);
        }
        let mut repeats: u32 = 1;
        let mut cursor = 0usize;
        if let Some(first) = tokens.first()
            && (first.starts_with('x') || first.starts_with('X'))
            && first.len() > 1
            && let Ok(parsed_rep) = first[1..].parse::<u32>()
        {
            repeats = parsed_rep.max(1);
            cursor = 1;
        }
        if tokens
            .get(cursor)
            .is_some_and(|tok| tok.eq_ignore_ascii_case("then"))
        {
            cursor += 1;
        }
        let target_tok = tokens.get(cursor).copied().unwrap_or(FOLLOW_LABEL_REPEAT);
        (repeats, Self::from_token(target_tok))
    }

    /// Returns the canonical `Tona` `live { }` target spelling (`next`, `repeat`, `random`,
    /// `first`, `stop`, `back`, or `#section`).
    #[must_use]
    pub fn script_target(&self) -> String {
        match self {
            Self::Next => String::from(FOLLOW_LABEL_NEXT),
            Self::Repeat => String::from(FOLLOW_LABEL_REPEAT),
            Self::Random => String::from(FOLLOW_LABEL_RANDOM),
            Self::First => String::from(FOLLOW_LABEL_FIRST),
            Self::Stop => String::from(FOLLOW_LABEL_STOP),
            Self::Back => String::from(FOLLOW_LABEL_BACK),
            Self::Section(sec) => alloc::format!("#{}", sec.trim_start_matches('#')),
        }
    }
}

impl fmt::Display for FollowAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Next => f.write_str(FOLLOW_LABEL_NEXT),
            Self::Repeat => f.write_str(FOLLOW_LABEL_REPEAT),
            Self::Random => f.write_str(FOLLOW_LABEL_RANDOM),
            Self::First => f.write_str(FOLLOW_LABEL_FIRST),
            Self::Stop => f.write_str(FOLLOW_LABEL_STOP),
            Self::Back => f.write_str(FOLLOW_LABEL_BACK),
            Self::Section(sec) => write!(f, "#{}", sec.trim_start_matches('#')),
        }
    }
}

/// Playback status of a live performance session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LivePlaybackStatus {
    /// Actively playing a section in live/session mode.
    PlayingSection(String),
    /// Playback is stopped.
    Stopped,
    /// Playback has returned to following the arrangement timeline.
    TimelineArrangement,
}

/// Transition outcome evaluated at the end of a section iteration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveTransition {
    /// Section has no follow action or loops infinitely.
    Loop(String),
    /// Section repeats another time before the follow action triggers.
    Repeat {
        /// Section that is repeating.
        section: String,
        /// 1-based repetition index that just completed.
        current_repeat: u32,
        /// Total target repetitions configured on the row.
        total_repeats: u32,
    },
    /// A new section was launched by the follow action.
    LaunchSection(String),
    /// Live playback stopped (`then stop`).
    Stop,
    /// Live playback returned to the song timeline (`then back`).
    ReturnToArrangement,
}

/// Pure state machine executing `live { }` block follow action transitions.
#[derive(Debug, Clone)]
pub struct LiveStateMachine {
    /// Evaluated `live { }` block AST.
    pub live_block: LiveBlock,
    /// Section names in file declaration order.
    pub declared_sections: Vec<String>,
    /// Currently playing section name, if any.
    pub active_section: Option<String>,
    /// Number of completed repetitions for the current section.
    pub repeat_count: u32,
    /// Current playback status.
    pub status: LivePlaybackStatus,
    /// Meter in beats per bar (default 4.0).
    pub beats_per_bar: f64,
    /// Runtime per-section follow-action overrides (`lowercase_section -> (repeats, FollowAction)`).
    overrides: HashMap<String, (u32, FollowAction)>,
    /// Deterministic `fast_rands` RNG for [`FollowAction::Random`].
    rng: RomuDuoJrRand,
}

impl LiveStateMachine {
    /// Creates a new live state machine for a parsed [`LiveBlock`] and declared sections.
    #[must_use]
    pub fn new(live_block: LiveBlock, declared_sections: Vec<String>) -> Self {
        Self::with_seed(live_block, declared_sections, DEFAULT_LIVE_FOLLOW_RNG_SEED)
    }

    /// Creates a new live state machine with an explicit deterministic `fast_rands` RNG seed.
    #[must_use]
    pub fn with_seed(live_block: LiveBlock, declared_sections: Vec<String>, seed: u64) -> Self {
        Self {
            live_block,
            declared_sections,
            active_section: None,
            repeat_count: 0,
            status: LivePlaybackStatus::Stopped,
            beats_per_bar: 4.0,
            overrides: HashMap::new(),
            rng: RomuDuoJrRand::with_seed(seed | 1),
        }
    }

    /// Resets the deterministic RNG seed used for [`FollowAction::Random`].
    pub fn set_rng_seed(&mut self, seed: u64) {
        self.rng = RomuDuoJrRand::with_seed(seed | 1);
    }

    /// Sets the meter for quantization calculations.
    pub fn set_beats_per_bar(&mut self, beats_per_bar: f64) {
        if beats_per_bar > 0.0 {
            self.beats_per_bar = beats_per_bar;
        }
    }

    /// Installs or replaces a runtime follow-action override for `section`.
    pub fn set_follow_action_override(
        &mut self,
        section: &str,
        action: FollowAction,
        repeats: u32,
    ) {
        let key = section.trim().trim_start_matches('#').to_ascii_lowercase();
        if !key.is_empty() {
            self.overrides.insert(key, (repeats.max(1), action));
        }
    }

    /// Resolves the active `(repeats, FollowAction)` for `section`, checking runtime overrides first.
    #[must_use]
    pub fn resolve_follow_action(&self, section: &str) -> Option<(u32, FollowAction)> {
        let key = section.trim().trim_start_matches('#').to_ascii_lowercase();
        if let Some((rep, act)) = self.overrides.get(&key) {
            return Some((*rep, act.clone()));
        }
        self.live_block
            .find_row(&key)
            .map(|row| (row.repeats.max(1), FollowAction::from_target(&row.then)))
    }

    /// Launches playback of a specified section.
    pub fn launch_section(&mut self, section: &str) {
        let clean = section.trim_start_matches('#').to_string();
        self.active_section = Some(clean.clone());
        self.repeat_count = 0;
        self.status = LivePlaybackStatus::PlayingSection(clean);
    }

    /// Stops live playback.
    pub fn stop(&mut self) {
        self.active_section = None;
        self.repeat_count = 0;
        self.status = LivePlaybackStatus::Stopped;
    }

    /// Transitions back to the arrangement timeline.
    pub fn return_to_arrangement(&mut self) {
        self.active_section = None;
        self.repeat_count = 0;
        self.status = LivePlaybackStatus::TimelineArrangement;
    }

    /// Evaluates the next follow-action transition when a section iteration ends.
    pub fn on_section_iteration_end(&mut self) -> LiveTransition {
        let Some(current) = self.active_section.clone() else {
            return LiveTransition::Stop;
        };

        let Some((total_repeats, action)) = self.resolve_follow_action(&current) else {
            // SPEC §16.1: A section without a row loops until you launch something else.
            return LiveTransition::Loop(current);
        };

        self.repeat_count += 1;
        let clamped_repeats = total_repeats.max(1);

        if self.repeat_count < clamped_repeats {
            return LiveTransition::Repeat {
                section: current,
                current_repeat: self.repeat_count,
                total_repeats: clamped_repeats,
            };
        }

        // Repetitions finished; trigger the distinct follow action
        match action {
            FollowAction::Repeat => {
                self.repeat_count = 0;
                self.status = LivePlaybackStatus::PlayingSection(current.clone());
                LiveTransition::Loop(current)
            }
            FollowAction::First => {
                if let Some(first_sec) = self.declared_sections.first().cloned() {
                    self.launch_section(&first_sec);
                    LiveTransition::LaunchSection(first_sec)
                } else {
                    self.stop();
                    LiveTransition::Stop
                }
            }
            FollowAction::Random => {
                let len = self.declared_sections.len();
                if len == 0 {
                    self.stop();
                    return LiveTransition::Stop;
                }
                let picked_idx = (self.rng.next() as usize) % len;
                let chosen = self.declared_sections[picked_idx].clone();
                self.launch_section(&chosen);
                LiveTransition::LaunchSection(chosen)
            }
            FollowAction::Section(target) => {
                let target_clean = target.trim_start_matches('#').to_string();
                self.launch_section(&target_clean);
                LiveTransition::LaunchSection(target_clean)
            }
            FollowAction::Stop => {
                self.stop();
                LiveTransition::Stop
            }
            FollowAction::Back => {
                self.return_to_arrangement();
                LiveTransition::ReturnToArrangement
            }
            FollowAction::Next => {
                let current_idx = self
                    .declared_sections
                    .iter()
                    .position(|s| s.eq_ignore_ascii_case(&current));
                if let Some(idx) = current_idx
                    && idx + 1 < self.declared_sections.len()
                {
                    let next_sec = self.declared_sections[idx + 1].clone();
                    self.launch_section(&next_sec);
                    return LiveTransition::LaunchSection(next_sec);
                }
                // When reached the end of declared sections, stop
                self.stop();
                LiveTransition::Stop
            }
        }
    }

    /// Returns the launch quantization in beats for the current meter.
    #[must_use]
    pub fn launch_quantization_beats(&self) -> f64 {
        self.live_block
            .launch_quantization_beats(self.beats_per_bar)
    }
}

impl Evaluator {
    /// Returns a reference to the evaluated `live { }` block, if present.
    #[must_use]
    pub const fn live_block(&self) -> Option<&LiveBlock> {
        self.live_block.as_ref()
    }

    /// Records the evaluated `live { }` block AST.
    pub(crate) fn eval_live_block(&mut self, block: &LiveBlock, _env: &mut Environment) {
        self.live_block = Some(block.clone());
    }

    /// Constructs a [`LiveStateMachine`] from the evaluated `live { }` block, if present.
    #[must_use]
    pub fn live_state_machine(&self) -> Option<LiveStateMachine> {
        let block = self.live_block.as_ref()?.clone();
        let sections: Vec<String> = if self.recorded_sections.is_empty() {
            self.arrangement_order
                .iter()
                .map(|(name, _)| name.clone())
                .collect()
        } else {
            let mut ordered: Vec<(&String, f64)> = self
                .recorded_sections
                .iter()
                .filter(|(name, _)| !name.starts_with("__"))
                .map(|(name, &(start_beat, _))| {
                    let order_key = self
                        .section_time_scales
                        .get(&alloc::format!("__decl_order_{name}"))
                        .copied()
                        .unwrap_or(start_beat);
                    (name, order_key)
                })
                .collect();
            ordered.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(b.0)));
            ordered.into_iter().map(|(name, _)| name.clone()).collect()
        };
        let mut sm = LiveStateMachine::new(block, sections);
        sm.set_beats_per_bar(self.beats_per_bar);
        Some(sm)
    }
}
