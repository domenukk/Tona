//! CC Lane widget for drawing and editing continuous controller automation curves.
//!
//! Provides lane selection, standard MIDI CC name labels, value curve editing,
//! and CRUD operations for CC events.

use bevy::prelude::*;
use vut::{
    builder::Column,
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    widget::Widget,
};

use crate::widgets::automation_curve::AutomationCurve;

/// Maximum valid MIDI CC number.
const MAX_CC_NUMBER: u8 = 127;

/// A single CC event at a specific tick position with a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CcEvent {
    /// Tick position within the lane.
    pub tick: u32,
    /// CC value (0–127).
    pub value: u8,
}

impl CcEvent {
    /// Creates a new CC event at the given tick with the given value.
    #[must_use]
    pub fn new(tick: u32, value: u8) -> Self {
        Self {
            tick,
            value: value.min(MAX_CC_NUMBER),
        }
    }
}

/// State for a collection of CC lanes, tracking which lanes are visible
/// and the events within each lane.
#[derive(Debug, Clone, Default)]
pub struct CcLaneSet {
    /// CC lanes keyed by CC number, each containing a sorted list of events.
    lanes: Vec<CcLaneData>,
    /// Currently selected lane index (into `lanes`), if any.
    selected: Option<usize>,
}

/// Data for a single CC lane.
#[derive(Debug, Clone)]
pub struct CcLaneData {
    /// The MIDI CC number for this lane (0–127).
    pub cc_number: u8,
    /// Whether this lane is visible/active.
    pub visible: bool,
    /// The CC events in this lane, sorted by tick.
    pub events: Vec<CcEvent>,
}

impl CcLaneData {
    /// Creates a new empty lane for the given CC number.
    #[must_use]
    pub const fn new(cc_number: u8) -> Self {
        Self {
            cc_number,
            visible: true,
            events: Vec::new(),
        }
    }
}

impl CcLaneSet {
    /// Creates an empty lane set.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            lanes: Vec::new(),
            selected: None,
        }
    }

    /// Adds a new lane for the given CC number. Returns the lane index.
    pub fn add_lane(&mut self, cc_number: u8) -> usize {
        let idx = self.lanes.len();
        self.lanes.push(CcLaneData::new(cc_number));
        idx
    }

    /// Removes the lane at `index`, adjusting the selection.
    /// Returns `true` if a lane was removed.
    pub fn remove_lane(&mut self, index: usize) -> bool {
        if index >= self.lanes.len() {
            return false;
        }
        self.lanes.remove(index);
        // Adjust selection
        match self.selected {
            Some(sel) if sel == index => self.selected = None,
            Some(sel) if sel > index => self.selected = Some(sel - 1),
            _ => {}
        }
        true
    }

    /// Selects the lane at `index`.
    pub const fn select(&mut self, index: usize) {
        if index < self.lanes.len() {
            self.selected = Some(index);
        }
    }

    /// Deselects the currently selected lane.
    pub const fn deselect(&mut self) {
        self.selected = None;
    }

    /// Returns the currently selected lane index, if any.
    #[must_use]
    pub const fn selected_index(&self) -> Option<usize> {
        self.selected
    }

    /// Returns a reference to the selected lane's data, if any.
    #[must_use]
    pub fn selected_lane(&self) -> Option<&CcLaneData> {
        self.selected.and_then(|i| self.lanes.get(i))
    }

    /// Returns the number of lanes.
    #[must_use]
    pub const fn lane_count(&self) -> usize {
        self.lanes.len()
    }

    /// Returns a reference to all lanes.
    #[must_use]
    pub fn lanes(&self) -> &[CcLaneData] {
        &self.lanes
    }

    /// Creates a CC event in the lane at `lane_index`.
    /// Inserts sorted by tick position.
    pub fn create_event(&mut self, lane_index: usize, event: CcEvent) -> bool {
        if let Some(lane) = self.lanes.get_mut(lane_index) {
            let pos = lane
                .events
                .binary_search_by_key(&event.tick, |e| e.tick)
                .unwrap_or_else(|p| p);
            lane.events.insert(pos, event);
            true
        } else {
            false
        }
    }

    /// Modifies the event at `event_index` in lane `lane_index` with a new value.
    pub fn modify_event(&mut self, lane_index: usize, event_index: usize, new_value: u8) -> bool {
        if let Some(lane) = self.lanes.get_mut(lane_index)
            && let Some(ev) = lane.events.get_mut(event_index)
        {
            ev.value = new_value.min(MAX_CC_NUMBER);
            return true;
        }
        false
    }

    /// Deletes the event at `event_index` from lane `lane_index`.
    pub fn delete_event(&mut self, lane_index: usize, event_index: usize) -> bool {
        if let Some(lane) = self.lanes.get_mut(lane_index)
            && event_index < lane.events.len()
        {
            lane.events.remove(event_index);
            return true;
        }
        false
    }
}

/// Returns the standard MIDI CC name for a given CC number.
#[must_use]
pub const fn cc_name(cc: u8) -> &'static str {
    match cc {
        0 => "Bank Select",
        1 => "Mod Wheel",
        2 => "Breath Controller",
        4 => "Foot Controller",
        5 => "Portamento Time",
        6 => "Data Entry MSB",
        7 => "Volume",
        8 => "Balance",
        10 => "Pan",
        11 => "Expression",
        12 => "Effect Ctrl 1",
        13 => "Effect Ctrl 2",
        16..=19 => "General Purpose",
        64 => "Sustain Pedal",
        65 => "Portamento On/Off",
        66 => "Sostenuto",
        67 => "Soft Pedal",
        68 => "Legato Footswitch",
        69 => "Hold 2",
        70 => "Sound Variation",
        71 => "Resonance",
        72 => "Release Time",
        73 => "Attack Time",
        74 => "Brightness",
        75 => "Decay Time",
        76 => "Vibrato Rate",
        77 => "Vibrato Depth",
        78 => "Vibrato Delay",
        91 => "Reverb Send",
        93 => "Chorus Send",
        120 => "All Sound Off",
        121 => "Reset All Ctrl",
        123 => "All Notes Off",
        _ => "Undefined",
    }
}

/// Formats a human-readable label for a CC lane header.
#[must_use]
pub fn cc_label(cc: u8) -> String {
    let name = cc_name(cc);
    if name == "Undefined" {
        format!("CC {cc}")
    } else {
        format!("CC {cc}: {name}")
    }
}

/// The CC Lane widget for drawing continuous controller curves.
#[derive(Debug)]
pub struct CCLane {
    pub modifier: Modifier,
    pub cc_number: u8,
}

impl CCLane {
    /// Creates a new CC Lane for the given CC number.
    #[must_use]
    pub const fn new(cc_number: u8) -> Self {
        Self {
            modifier: Modifier::new(),
            cc_number,
        }
    }
}

impl HasModifier for CCLane {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for CCLane {
    fn spawn(self, parent: &mut ChildSpawnerCommands, env: &VutEnvironment) -> Entity {
        let label = cc_label(self.cc_number);

        let col = Column::new().w(Val::Percent(100.0)).h(Val::Percent(100.0));

        // Add a title for the CC lane
        let title = vut::builder::Label::new(label).margin(UiRect::all(Val::Px(5.0)));

        let curve = AutomationCurve::new().flex_grow(1.0);

        let cc_lane_widget = col.children((title, curve));

        let mut cmd = parent.spawn(Node {
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..default()
        });
        self.modifier.apply(&mut cmd);

        cmd.with_children(|p| {
            cc_lane_widget.spawn(p, env);
        });

        cmd.id()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cc_name_known_controllers() {
        assert_eq!(cc_name(1), "Mod Wheel");
        assert_eq!(cc_name(7), "Volume");
        assert_eq!(cc_name(10), "Pan");
        assert_eq!(cc_name(11), "Expression");
        assert_eq!(cc_name(64), "Sustain Pedal");
        assert_eq!(cc_name(91), "Reverb Send");
        assert_eq!(cc_name(93), "Chorus Send");
        assert_eq!(cc_name(74), "Brightness");
    }

    #[test]
    fn test_cc_name_undefined() {
        assert_eq!(cc_name(3), "Undefined");
        assert_eq!(cc_name(127), "Undefined");
    }

    #[test]
    fn test_cc_label_formatting() {
        assert_eq!(cc_label(1), "CC 1: Mod Wheel");
        assert_eq!(cc_label(7), "CC 7: Volume");
        // Undefined CCs omit the name part
        assert_eq!(cc_label(3), "CC 3");
        assert_eq!(cc_label(127), "CC 127");
    }

    #[test]
    fn test_lane_set_add_and_select() {
        let mut set = CcLaneSet::new();
        assert_eq!(set.lane_count(), 0);
        assert!(set.selected_index().is_none());

        let idx0 = set.add_lane(1);
        let idx1 = set.add_lane(7);
        assert_eq!(idx0, 0);
        assert_eq!(idx1, 1);
        assert_eq!(set.lane_count(), 2);

        set.select(1);
        assert_eq!(set.selected_index(), Some(1));
        assert_eq!(set.selected_lane().unwrap().cc_number, 7);

        set.deselect();
        assert!(set.selected_index().is_none());
    }

    #[test]
    fn test_lane_set_remove_adjusts_selection() {
        let mut set = CcLaneSet::new();
        set.add_lane(1);
        set.add_lane(7);
        set.add_lane(10);
        set.select(2);

        // Remove lane before the selection → selection shifts down
        set.remove_lane(0);
        assert_eq!(set.selected_index(), Some(1));
        assert_eq!(set.lane_count(), 2);

        // Remove the selected lane → deselects
        set.remove_lane(1);
        assert!(set.selected_index().is_none());
    }

    #[test]
    fn test_lane_set_remove_out_of_bounds() {
        let mut set = CcLaneSet::new();
        assert!(!set.remove_lane(0));
        set.add_lane(1);
        assert!(!set.remove_lane(5));
    }

    #[test]
    fn test_cc_event_creation_and_crud() {
        let mut set = CcLaneSet::new();
        set.add_lane(11);

        // Create events out of order – they should be sorted by tick
        assert!(set.create_event(0, CcEvent::new(100, 64)));
        assert!(set.create_event(0, CcEvent::new(50, 32)));
        assert!(set.create_event(0, CcEvent::new(200, 100)));

        let events = &set.lanes()[0].events;
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].tick, 50);
        assert_eq!(events[1].tick, 100);
        assert_eq!(events[2].tick, 200);

        // Modify event
        assert!(set.modify_event(0, 1, 99));
        assert_eq!(set.lanes()[0].events[1].value, 99);

        // Modify with clamped value
        assert!(set.modify_event(0, 1, 200));
        assert_eq!(set.lanes()[0].events[1].value, 127);

        // Delete event
        assert!(set.delete_event(0, 0));
        assert_eq!(set.lanes()[0].events.len(), 2);
        assert_eq!(set.lanes()[0].events[0].tick, 100);
    }

    #[test]
    fn test_event_operations_invalid_indices() {
        let mut set = CcLaneSet::new();
        set.add_lane(1);

        // Operations on non-existent lane
        assert!(!set.create_event(5, CcEvent::new(0, 0)));
        assert!(!set.modify_event(5, 0, 0));
        assert!(!set.delete_event(5, 0));

        // Operations on non-existent event
        assert!(!set.modify_event(0, 0, 0));
        assert!(!set.delete_event(0, 0));
    }

    #[test]
    fn test_cc_event_value_clamping() {
        let ev = CcEvent::new(0, 255);
        assert_eq!(ev.value, 127);

        let ev = CcEvent::new(0, 0);
        assert_eq!(ev.value, 0);
    }

    #[test]
    fn test_select_out_of_bounds_ignored() {
        let mut set = CcLaneSet::new();
        set.add_lane(1);
        set.select(10); // out of bounds
        assert!(set.selected_index().is_none());
    }
}
