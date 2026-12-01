//! Stem export widget for selecting tracks and exporting them in various formats.
//!
//! Provides track selection checkboxes, format/quality options (WAV, MP3, FLAC),
//! a progress indicator, and cancel functionality.

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use bevy_picking::prelude::PointerClick;
use tracing::info;
use vut::{Button, environment::VutEnvironment, widget::Widget};

/// Supported export audio formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Wav,
    Mp3,
    Flac,
}

impl ExportFormat {
    /// Returns the file extension for this format.
    #[must_use]
    pub const fn extension(&self) -> &'static str {
        match self {
            Self::Wav => "wav",
            Self::Mp3 => "mp3",
            Self::Flac => "flac",
        }
    }

    /// Returns the display name for this format.
    #[must_use]
    pub const fn display_name(&self) -> &'static str {
        match self {
            Self::Wav => "WAV",
            Self::Mp3 => "MP3",
            Self::Flac => "FLAC",
        }
    }
}

/// Supported bit depth options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BitDepth {
    Bit16,
    Bit24,
    Bit32Float,
}

impl BitDepth {
    /// Returns the display label.
    #[must_use]
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Bit16 => "16-bit",
            Self::Bit24 => "24-bit",
            Self::Bit32Float => "32-bit float",
        }
    }
}

/// Supported sample rate options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleRate {
    Hz44100,
    Hz48000,
    Hz96000,
}

impl SampleRate {
    /// Returns the numeric sample rate.
    #[must_use]
    pub const fn hz(&self) -> u32 {
        match self {
            Self::Hz44100 => 44100,
            Self::Hz48000 => 48000,
            Self::Hz96000 => 96000,
        }
    }

    /// Returns the display label.
    #[must_use]
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Hz44100 => "44.1 kHz",
            Self::Hz48000 => "48 kHz",
            Self::Hz96000 => "96 kHz",
        }
    }
}

/// A track available for stem export.
#[derive(Debug, Clone)]
pub struct ExportTrack {
    /// Track identifier.
    pub id: u32,
    /// Display name.
    pub name: String,
    /// Whether this track is selected for export.
    pub selected: bool,
}

impl ExportTrack {
    /// Creates a new export track entry.
    #[must_use]
    pub fn new(id: u32, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            selected: false,
        }
    }
}

/// Configuration and state for a stem export session.
#[derive(Debug, Clone)]
pub struct StemExportState {
    /// Tracks available for export.
    pub tracks: Vec<ExportTrack>,
    /// The chosen export format.
    pub format: ExportFormat,
    /// Bit depth setting.
    pub bit_depth: BitDepth,
    /// Sample rate setting.
    pub sample_rate: SampleRate,
    /// Export progress from 0.0 to 100.0.
    pub progress: f32,
    /// Whether an export is currently in progress.
    pub exporting: bool,
    /// Whether a cancel was requested.
    pub cancel_requested: bool,
}

impl Default for StemExportState {
    fn default() -> Self {
        Self {
            tracks: Vec::new(),
            format: ExportFormat::Wav,
            bit_depth: BitDepth::Bit24,
            sample_rate: SampleRate::Hz48000,
            progress: 0.0,
            exporting: false,
            cancel_requested: false,
        }
    }
}

impl StemExportState {
    /// Creates a new stem export state with the given tracks.
    #[must_use]
    pub fn with_tracks(tracks: Vec<ExportTrack>) -> Self {
        Self {
            tracks,
            ..Default::default()
        }
    }

    /// Toggles the selection of a track by id. Returns the new selection state,
    /// or `None` if the track was not found.
    pub fn toggle_track(&mut self, track_id: u32) -> Option<bool> {
        if let Some(track) = self.tracks.iter_mut().find(|t| t.id == track_id) {
            track.selected = !track.selected;
            Some(track.selected)
        } else {
            None
        }
    }

    /// Selects all tracks.
    pub fn select_all(&mut self) {
        for track in &mut self.tracks {
            track.selected = true;
        }
    }

    /// Deselects all tracks.
    pub fn deselect_all(&mut self) {
        for track in &mut self.tracks {
            track.selected = false;
        }
    }

    /// Returns the number of selected tracks.
    #[must_use]
    pub fn selected_count(&self) -> usize {
        self.tracks.iter().filter(|t| t.selected).count()
    }

    /// Returns the selected track IDs.
    #[must_use]
    pub fn selected_track_ids(&self) -> Vec<u32> {
        self.tracks
            .iter()
            .filter(|t| t.selected)
            .map(|t| t.id)
            .collect()
    }

    /// Sets the export format.
    pub const fn set_format(&mut self, format: ExportFormat) {
        self.format = format;
    }

    /// Sets the bit depth.
    pub const fn set_bit_depth(&mut self, bit_depth: BitDepth) {
        self.bit_depth = bit_depth;
    }

    /// Sets the sample rate.
    pub const fn set_sample_rate(&mut self, sample_rate: SampleRate) {
        self.sample_rate = sample_rate;
    }

    /// Updates the export progress. Clamps to 0.0–100.0.
    pub const fn update_progress(&mut self, progress: f32) {
        self.progress = progress.clamp(0.0, 100.0);
    }

    /// Starts the export process if not already running.
    /// Returns `false` if no tracks are selected.
    pub fn start_export(&mut self) -> bool {
        if self.selected_count() == 0 {
            return false;
        }
        self.exporting = true;
        self.cancel_requested = false;
        self.progress = 0.0;
        true
    }

    /// Requests cancellation of the current export.
    pub const fn request_cancel(&mut self) {
        if self.exporting {
            self.cancel_requested = true;
            self.exporting = false;
        }
    }

    /// Returns whether the export is complete (progress >= 100.0 while exporting).
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.exporting && self.progress >= 100.0
    }
}

/// Event triggered to export all stems.
#[derive(bevy::prelude::Message, Event, Debug, Clone, Reflect)]
pub struct StemExport;

#[derive(Debug, Default)]
pub struct StemExportWidget;

impl StemExportWidget {
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl Widget for StemExportWidget {
    fn spawn(self, parent: &mut ChildSpawnerCommands, _env: &VutEnvironment) -> Entity {
        parent
            .spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    padding: UiRect::all(Val::Px(15.0)),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.12, 0.12, 0.12)),
            ))
            .with_children(|p| {
                p.spawn((
                    Text::new("Stem Export"),
                    TextFont {
                        font_size: bevy::text::FontSize::Px(20.0),
                        ..default()
                    },
                    TextColor(Color::WHITE),
                    Node {
                        margin: UiRect::bottom(Val::Px(15.0)),
                        ..default()
                    },
                ));
                p.spawn((
                    Button,
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(40.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.2, 0.6, 0.2)),
                ))
                .observe(|_trigger: On<PointerClick>, mut commands: Commands| {
                    info!("Stem Export requested");
                    commands.trigger(StemExport);
                })
                .with_children(|btn| {
                    btn.spawn((Text::new("Export Selected Stems"), TextColor(Color::WHITE)));
                });
            })
            .id()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_tracks() -> Vec<ExportTrack> {
        vec![
            ExportTrack::new(1, "Drums"),
            ExportTrack::new(2, "Bass"),
            ExportTrack::new(3, "Vocal"),
        ]
    }

    #[test]
    fn test_track_selection_toggle() {
        let mut state = StemExportState::with_tracks(sample_tracks());
        assert_eq!(state.selected_count(), 0);

        assert_eq!(state.toggle_track(1), Some(true));
        assert_eq!(state.selected_count(), 1);

        assert_eq!(state.toggle_track(1), Some(false));
        assert_eq!(state.selected_count(), 0);

        // Non-existent track
        assert!(state.toggle_track(99).is_none());
    }

    #[test]
    fn test_select_all_deselect_all() {
        let mut state = StemExportState::with_tracks(sample_tracks());

        state.select_all();
        assert_eq!(state.selected_count(), 3);
        assert_eq!(state.selected_track_ids(), vec![1, 2, 3]);

        state.deselect_all();
        assert_eq!(state.selected_count(), 0);
    }

    #[test]
    fn test_format_change() {
        let mut state = StemExportState::default();
        assert_eq!(state.format, ExportFormat::Wav);

        state.set_format(ExportFormat::Mp3);
        assert_eq!(state.format, ExportFormat::Mp3);
        assert_eq!(state.format.extension(), "mp3");
        assert_eq!(state.format.display_name(), "MP3");

        state.set_format(ExportFormat::Flac);
        assert_eq!(state.format.extension(), "flac");
    }

    #[test]
    fn test_bit_depth_and_sample_rate() {
        let mut state = StemExportState::default();
        assert_eq!(state.bit_depth, BitDepth::Bit24);
        assert_eq!(state.sample_rate, SampleRate::Hz48000);

        state.set_bit_depth(BitDepth::Bit32Float);
        assert_eq!(state.bit_depth.label(), "32-bit float");

        state.set_sample_rate(SampleRate::Hz96000);
        assert_eq!(state.sample_rate.hz(), 96000);
        assert_eq!(state.sample_rate.label(), "96 kHz");
    }

    #[test]
    fn test_progress_update_and_clamping() {
        let mut state = StemExportState::default();
        state.update_progress(50.0);
        assert!((state.progress - 50.0).abs() < f32::EPSILON);

        state.update_progress(150.0);
        assert!((state.progress - 100.0).abs() < f32::EPSILON);

        state.update_progress(-10.0);
        assert!((state.progress - 0.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_start_export_requires_selection() {
        let mut state = StemExportState::with_tracks(sample_tracks());
        // No tracks selected → cannot start
        assert!(!state.start_export());
        assert!(!state.exporting);

        state.toggle_track(1);
        assert!(state.start_export());
        assert!(state.exporting);
        assert!((state.progress - 0.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_cancel_export() {
        let mut state = StemExportState::with_tracks(sample_tracks());
        state.select_all();
        state.start_export();
        state.update_progress(50.0);

        state.request_cancel();
        assert!(!state.exporting);
        assert!(state.cancel_requested);
    }

    #[test]
    fn test_is_complete() {
        let mut state = StemExportState::with_tracks(sample_tracks());
        state.select_all();
        state.start_export();

        assert!(!state.is_complete());
        state.update_progress(100.0);
        assert!(state.is_complete());
    }

    #[test]
    fn test_export_format_display() {
        assert_eq!(ExportFormat::Wav.display_name(), "WAV");
        assert_eq!(ExportFormat::Wav.extension(), "wav");
        assert_eq!(ExportFormat::Flac.display_name(), "FLAC");
    }

    #[test]
    fn test_sample_rate_hz() {
        assert_eq!(SampleRate::Hz44100.hz(), 44100);
        assert_eq!(SampleRate::Hz48000.hz(), 48000);
        assert_eq!(SampleRate::Hz96000.hz(), 96000);
    }

    #[test]
    fn test_bit_depth_labels() {
        assert_eq!(BitDepth::Bit16.label(), "16-bit");
        assert_eq!(BitDepth::Bit24.label(), "24-bit");
        assert_eq!(BitDepth::Bit32Float.label(), "32-bit float");
    }
}
