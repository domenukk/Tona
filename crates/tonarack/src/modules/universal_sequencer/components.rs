use bevy::prelude::*;

// --- UI Components ---

// --- UI Components ---

/// `SequencerViewMode` enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SequencerViewMode {
    #[default]
    Gate,
    Velocity,
    Pitch,
    Duration,
    Probability,
    Ratchet,
    Nudge,
    CV1,
    CV2,
    Jump,
    Reverse,
}

impl SequencerViewMode {
    /// `label(&self)` function.
    #[must_use]
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Gate => "GATE",
            Self::Velocity => "VEL",
            Self::Pitch => "PITCH",
            Self::Duration => "DUR",
            Self::Probability => "PROB",
            Self::Ratchet => "RATCH",
            Self::Nudge => "NUDGE",
            Self::CV1 => "CV1",
            Self::CV2 => "CV2",
            Self::Jump => "JUMP",
            Self::Reverse => "REV",
        }
    }
}

/// `SequencerStepButton` struct.
#[derive(Component, Debug, Clone)]
pub struct SequencerStepButton {
    /// The `track`.
    pub track: usize,
    /// The `step`.
    pub step: usize,
}

/// `SequencerStepFill` struct.
#[derive(Component, Debug, Clone, Copy)]
pub struct SequencerStepFill;

/// Grid settings for the sequencer display.
#[derive(Component, Debug, Clone, Default)]
pub struct SequencerGridSettings {
    /// Number of steps currently visible/editable.
    pub step_count: usize,
}

/// `SequencerLengthButton` struct.
#[derive(Component, Debug, Clone)]
pub struct SequencerLengthButton {
    /// The `length`.
    pub length: usize,
}

/// `SequencerPatternButton` struct.
#[derive(Component, Debug, Clone)]
pub struct SequencerPatternButton {
    /// The `index`.
    pub index: usize,
}

/// `SequencerViewModeButton` struct.
#[derive(Component, Debug, Clone)]
pub struct SequencerViewModeButton {
    /// `e` module.
    pub mode: SequencerViewMode,
}

/// `SequencerPlayButton` struct.
#[derive(Component, Debug, Clone)]
pub struct SequencerPlayButton;

/// `PlayButtonLabel` struct.
#[derive(Component, Debug, Clone)]
pub struct PlayButtonLabel;

/// `SequencerClearButton` struct.
#[derive(Component, Debug, Clone)]
pub struct SequencerClearButton;

/// `SequencerTrackButton` struct.
#[derive(Component, Debug, Clone)]
pub struct SequencerTrackButton {
    /// The `index`.
    pub index: usize,
}

/// `SequencerAutomationLane` struct.
#[derive(Component, Debug, Clone)]
pub struct SequencerAutomationLane;

/// `SequencerAutomationBar` struct.
#[derive(Component, Debug, Clone)]
pub struct SequencerAutomationBar {
    /// The `step`.
    pub step: usize,
}

/// `SequencerArpModeButton` struct.
#[derive(Component, Debug, Clone)]
pub struct SequencerArpModeButton {
    /// The `track`.
    pub track: usize,
}

/// `SequencerEuclideanGenerateButton` struct.
#[derive(Component, Debug, Clone)]
pub struct SequencerEuclideanGenerateButton {
    /// The `track`.
    pub track: usize,
}

/// `SequencerMutateButton` struct.
#[derive(Component, Debug, Clone)]
pub struct SequencerMutateButton {
    /// The `track`.
    pub track: usize,
}

/// `SequencerPlaybackDirectionButton` struct.
#[derive(Component, Debug, Clone)]
pub struct SequencerPlaybackDirectionButton {
    /// The `track`.
    pub track: usize,
}

#[derive(Component, Debug)]
pub struct SequencerRoot;

/// UI-specific state for the sequencer (e.g. current edit mode).
#[derive(Component, Clone, PartialEq, Eq, Debug, Default)]
pub struct SequencerUIState {
    /// The property currently being edited in the step grid.
    pub view_mode: SequencerViewMode,
}

#[derive(Component, Debug)]
pub struct SequencerGrid;

#[derive(Component, Debug)]
/// Container for dynamic output ports.
pub struct SequencerPortsContainer;

/// State to track the number of dynamic output ports.
///
/// For `SequencerNode`, this tracks generically "`midi_out_N`" ports.
/// We used to separate drum/synth, now we just assume N outputs = N tracks.
#[derive(Component, Debug, Default)]
pub struct UniversalSequencerPortState {
    /// The `output_count`.
    pub output_count: usize,
    /// The `cv1_connected`.
    pub cv1_connected: std::collections::HashSet<isize>,
    /// The `cv2_active`.
    pub cv2_active: std::collections::HashSet<isize>,
    /// Exact names of connected output pins (incl. legacy aliases) so that a
    /// matching UI port is spawned for every wire endpoint.
    pub connected_pins: std::collections::HashSet<String>,
}

/// `SequencerBpmDisplay` struct.
#[derive(Component, Debug)]
pub struct SequencerBpmDisplay;

#[derive(Component, Debug)]
pub struct SequencerBpmArrow {
    pub increment: bool,
}

#[derive(Component, Debug)]
pub struct BpmInputBuffer(pub String);

#[derive(Component, Debug)]
pub struct BpmValueLabel;

/// `BpmInteractionState` struct.
#[derive(Resource, Default, Debug)]
pub struct BpmInteractionState {
    pub dragging: Option<Entity>,
    pub start_val: f32,
    pub accumulated_drag: f32,
}

/// `StepInteractionState` struct.
#[derive(Resource, Default, Debug)]
pub struct StepInteractionState {
    /// The `dragging_step`.
    pub dragging_step: Option<(Entity, usize, usize)>, // Entity, Track, Step
    /// The `start_val`.
    pub start_val: f32, // Depends on mode: Velocity(0-1), Pitch(Float), Duration(Float)
    /// The `accumulated_drag`.
    pub accumulated_drag: f32,
}

/// Minimum number of track rows shown in [`SequencerCompactOverview`] (1:1 with initial `midi_out_0`).
pub const MIN_COMPACT_TRACK_ROWS: usize = 1;
/// Maximum number of pre-spawned track rows in [`SequencerCompactOverview`].
pub const MAX_COMPACT_TRACK_ROWS: usize = 8;

/// Compact mini step-matrix container shown when `Universal Sequencer` is collapsed.
#[derive(Component, Debug, Default)]
pub struct SequencerCompactOverview;

/// Dynamic row container inside [`SequencerCompactOverview`] revealed as tracks are wired.
#[derive(Component, Debug, Clone, Copy)]
pub struct SequencerCompactTrackRow {
    /// Zero-based compact track row index (`0..MAX_COMPACT_TRACK_ROWS`).
    pub track: usize,
}

/// Individual mini step LED cell inside [`SequencerCompactOverview`].
#[derive(Component, Debug, Clone, Copy)]
pub struct SequencerCompactStepCell {
    pub track: usize,
    pub step: usize,
}

/// Interactive groove/swing rotary control inside the sequencer transport strip.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct SequencerGrooveKnob;

/// Numeric value readout text paired with [`SequencerGrooveKnob`].
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct SequencerGrooveValueLabel;

/// Drag state for the sequencer groove/swing control.
#[derive(Resource, Default, Debug)]
pub struct GrooveInteractionState {
    /// Active dragged groove knob entity, if any.
    pub dragging: Option<Entity>,
    /// Starting groove amount (`0.0..=1.0`) when the drag began.
    pub start_val: f32,
    /// Accumulated vertical drag delta in pixels.
    pub accumulated_drag: f32,
}
