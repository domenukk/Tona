use std::collections::HashMap;

use audio_engine::data_model::automation::AutomationLane;
use bevy::prelude::*;

#[derive(Debug, Clone, PartialEq, Reflect)]
#[reflect(Default)]
pub struct PianoRollNote {
    pub note: u8,
    pub start_beat: f64,
    pub duration_beats: f64,
    pub velocity: f32,
    pub probability: f32,
    pub ratchet_count: u8,
    pub ratchet_decay: f32,
    pub mpe_channel: u8,
    pub pressure: f32,
    pub slide: f32,
    pub pitch_bend: f32,
}

impl Default for PianoRollNote {
    fn default() -> Self {
        Self {
            note: 60,
            start_beat: 0.0,
            duration_beats: 1.0,
            velocity: 0.8,
            probability: 1.0,
            ratchet_count: 1,
            ratchet_decay: 0.5,
            mpe_channel: 1,
            pressure: 0.0,
            slide: 0.0,
            pitch_bend: 0.0,
        }
    }
}

#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct NoteView {
    pub index: usize,
}

#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct VelocityStalkView {
    pub index: usize,
}

#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct MpePressureStalkView {
    pub index: usize,
}

#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct MpeSlideStalkView {
    pub index: usize,
}

#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct MpePitchBendStalkView {
    pub index: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Reflect, Default)]
pub enum CcTool {
    #[default]
    Pencil,
    Line,
}

#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct PianoRollState {
    pub notes: Vec<PianoRollNote>,
    pub cc_lanes: HashMap<u8, AutomationLane<f32>>,
    pub active_cc_tool: CcTool,
    pub cc_line_start: Option<Vec2>,
    pub zoom_x: f32,
    pub zoom_y: f32,
    pub offset: Vec2,
    pub min_zoom_x: f32,
    pub max_zoom_x: f32,
    pub min_zoom_y: f32,
    pub max_zoom_y: f32,
    pub scale_root: u8,
    pub scale_type: String,
    pub scale_lock: bool,
    pub mpe_enabled: bool,
}

impl Default for PianoRollState {
    fn default() -> Self {
        let mut cc_lanes = HashMap::new();
        // Add a default CC1 lane for Mod Wheel
        cc_lanes.insert(1, AutomationLane::default());

        Self {
            notes: vec![
                PianoRollNote {
                    note: 60,
                    start_beat: 0.0,
                    duration_beats: 1.0,
                    velocity: 0.8,
                    probability: 0.9,
                    ratchet_count: 1,
                    ratchet_decay: 0.5,
                    mpe_channel: 1,
                    pressure: 0.5,
                    slide: 0.2,
                    pitch_bend: 0.0,
                },
                PianoRollNote {
                    note: 64,
                    start_beat: 1.0,
                    duration_beats: 1.0,
                    velocity: 0.7,
                    probability: 1.0,
                    ratchet_count: 2,
                    ratchet_decay: 0.8,
                    mpe_channel: 2,
                    pressure: 0.8,
                    slide: 0.5,
                    pitch_bend: 0.1,
                },
                PianoRollNote {
                    note: 67,
                    start_beat: 2.0,
                    duration_beats: 2.0,
                    velocity: 0.9,
                    probability: 0.5,
                    ratchet_count: 4,
                    ratchet_decay: 0.2,
                    mpe_channel: 3,
                    pressure: 0.3,
                    slide: 0.9,
                    pitch_bend: -0.2,
                },
            ],
            cc_lanes,
            active_cc_tool: CcTool::default(),
            cc_line_start: None,
            zoom_x: 100.0, // pixels per beat
            zoom_y: 20.0,  // pixels per note
            offset: Vec2::ZERO,
            min_zoom_x: 10.0,
            max_zoom_x: 500.0,
            min_zoom_y: 5.0,
            max_zoom_y: 50.0,
            scale_root: 0,
            scale_type: "Major".to_string(),
            scale_lock: false,
            mpe_enabled: false,
        }
    }
}

#[derive(Component, Debug)]
pub struct PianoRollContent;

#[derive(Component, Debug)]
pub struct NotesContainer;

#[derive(Component, Debug)]
pub struct PianoKeysContent;

#[derive(Component, Debug)]
pub struct VelocityStalksContent;

#[derive(Component, Debug)]
pub struct CcLaneContent;

#[derive(Component, Debug)]
pub struct PianoRollContainer;

#[derive(Component, Debug)]
pub struct CcLanesContainer;

#[derive(Component, Debug)]
pub struct MpeLaneMarker;

#[derive(Component, Debug)]
pub struct CcLaneMarker {
    pub cc_num: u8,
}
