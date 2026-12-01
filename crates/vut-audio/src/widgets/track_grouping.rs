//! Track grouping widget for organizing tracks into collapsible folder groups.
//!
//! Supports nested groups, solo/mute propagation to children, and
//! collapse/expand toggling.

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut::{environment::VutEnvironment, widget::Widget, widgets::machined_button::MachinedButton};

/// Unique identifier for a track within the grouping system.
pub type TrackId = u32;

/// Represents a single track that can be assigned to a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupedTrack {
    /// Unique track identifier.
    pub id: TrackId,
    /// Display name of the track.
    pub name: String,
}

impl GroupedTrack {
    /// Creates a new grouped track with the given id and name.
    #[must_use]
    pub fn new(id: TrackId, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
        }
    }
}

/// A group of tracks that can be collapsed, muted, or soloed together.
#[derive(Debug, Clone)]
pub struct TrackGroup {
    /// Display name of the group.
    pub name: String,
    /// Whether the group is currently collapsed in the UI.
    pub collapsed: bool,
    /// Whether the group is muted (propagates to children).
    pub muted: bool,
    /// Whether the group is soloed (propagates to children).
    pub soloed: bool,
    /// Track IDs belonging to this group.
    pub track_ids: Vec<TrackId>,
    /// Nested sub-group indices (indexes into the parent `TrackGroupManager::groups`).
    pub child_group_indices: Vec<usize>,
}

impl TrackGroup {
    /// Creates a new empty track group.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            collapsed: false,
            muted: false,
            soloed: false,
            track_ids: Vec::new(),
            child_group_indices: Vec::new(),
        }
    }
}

/// Manages a collection of track groups with nesting support.
#[derive(Debug, Clone, Default)]
pub struct TrackGroupManager {
    /// All groups in the manager.
    pub groups: Vec<TrackGroup>,
}

impl TrackGroupManager {
    /// Creates an empty group manager.
    #[must_use]
    pub const fn new() -> Self {
        Self { groups: Vec::new() }
    }

    /// Creates a new group and returns its index.
    pub fn create_group(&mut self, name: impl Into<String>) -> usize {
        let idx = self.groups.len();
        self.groups.push(TrackGroup::new(name));
        idx
    }

    /// Deletes the group at `index`. Returns `true` if successfully removed.
    /// Also removes this group from any parent group's `child_group_indices`.
    pub fn delete_group(&mut self, index: usize) -> bool {
        if index >= self.groups.len() {
            return false;
        }
        self.groups.remove(index);
        // Fix up child_group_indices across all remaining groups
        for group in &mut self.groups {
            group.child_group_indices.retain(|&i| i != index);
            for ci in &mut group.child_group_indices {
                if *ci > index {
                    *ci -= 1;
                }
            }
        }
        true
    }

    /// Returns the number of groups.
    #[must_use]
    pub const fn group_count(&self) -> usize {
        self.groups.len()
    }

    /// Adds a track to the group at `group_index`.
    pub fn add_track_to_group(&mut self, group_index: usize, track_id: TrackId) -> bool {
        if let Some(group) = self.groups.get_mut(group_index) {
            if !group.track_ids.contains(&track_id) {
                group.track_ids.push(track_id);
            }
            true
        } else {
            false
        }
    }

    /// Removes a track from the group at `group_index`.
    pub fn remove_track_from_group(&mut self, group_index: usize, track_id: TrackId) -> bool {
        if let Some(group) = self.groups.get_mut(group_index) {
            let before = group.track_ids.len();
            group.track_ids.retain(|&id| id != track_id);
            group.track_ids.len() < before
        } else {
            false
        }
    }

    fn has_descendant(&self, ancestor_index: usize, target_index: usize) -> bool {
        let mut visited = vec![false; self.groups.len()];
        let mut stack = alloc::vec![ancestor_index];
        while let Some(cur) = stack.pop() {
            if cur >= self.groups.len() || visited[cur] {
                continue;
            }
            visited[cur] = true;
            for &child in &self.groups[cur].child_group_indices {
                if child == target_index {
                    return true;
                }
                stack.push(child);
            }
        }
        false
    }

    fn group_or_ancestor_matches(
        &self,
        group_index: usize,
        pred: impl Fn(&TrackGroup) -> bool,
    ) -> bool {
        let mut visited = vec![false; self.groups.len()];
        let mut stack = alloc::vec![group_index];
        while let Some(cur) = stack.pop() {
            if cur >= self.groups.len() || visited[cur] {
                continue;
            }
            visited[cur] = true;
            if pred(&self.groups[cur]) {
                return true;
            }
            for (parent_idx, group) in self.groups.iter().enumerate() {
                if group.child_group_indices.contains(&cur) && !visited[parent_idx] {
                    stack.push(parent_idx);
                }
            }
        }
        false
    }

    /// Nests `child_index` as a sub-group of `parent_index`, rejecting self-nesting and cycles.
    pub fn nest_group(&mut self, parent_index: usize, child_index: usize) -> bool {
        if parent_index >= self.groups.len()
            || child_index >= self.groups.len()
            || parent_index == child_index
            || self.has_descendant(child_index, parent_index)
        {
            return false;
        }
        let children = &mut self.groups[parent_index].child_group_indices;
        if !children.contains(&child_index) {
            children.push(child_index);
        }
        true
    }

    /// Toggles mute on the group at `group_index`.
    /// Returns the new mute state, or `None` if the index is invalid.
    pub fn toggle_mute(&mut self, group_index: usize) -> Option<bool> {
        if let Some(group) = self.groups.get_mut(group_index) {
            group.muted = !group.muted;
            Some(group.muted)
        } else {
            None
        }
    }

    /// Toggles solo on the group at `group_index`.
    pub fn toggle_solo(&mut self, group_index: usize) -> Option<bool> {
        if let Some(group) = self.groups.get_mut(group_index) {
            group.soloed = !group.soloed;
            Some(group.soloed)
        } else {
            None
        }
    }

    /// Toggles collapse on the group at `group_index`.
    pub fn toggle_collapse(&mut self, group_index: usize) -> Option<bool> {
        if let Some(group) = self.groups.get_mut(group_index) {
            group.collapsed = !group.collapsed;
            Some(group.collapsed)
        } else {
            None
        }
    }

    /// Checks whether a track is effectively muted, considering group hierarchy.
    /// A track is muted if its immediate group or any ancestor group is muted.
    #[must_use]
    pub fn is_track_muted(&self, track_id: TrackId) -> bool {
        self.groups.iter().enumerate().any(|(idx, g)| {
            g.track_ids.contains(&track_id) && self.group_or_ancestor_matches(idx, |grp| grp.muted)
        })
    }

    /// Checks whether a track is effectively soloed, considering group hierarchy.
    #[must_use]
    pub fn is_track_soloed(&self, track_id: TrackId) -> bool {
        self.groups.iter().enumerate().any(|(idx, g)| {
            g.track_ids.contains(&track_id) && self.group_or_ancestor_matches(idx, |grp| grp.soloed)
        })
    }

    /// Returns the list of visible track IDs for a group (empty if collapsed).
    #[must_use]
    pub fn visible_tracks(&self, group_index: usize) -> Vec<TrackId> {
        match self.groups.get(group_index) {
            Some(group) if !group.collapsed => group.track_ids.clone(),
            _ => Vec::new(),
        }
    }
}

/// A widget to assign tracks to Groups or VCAs.
#[derive(Debug, Default)]
pub struct TrackGrouping {
    pub current_target: String,
}

impl TrackGrouping {
    #[must_use]
    pub fn new(current_target: impl Into<String>) -> Self {
        Self {
            current_target: current_target.into(),
        }
    }
}

impl Widget for TrackGrouping {
    fn spawn(self, parent: &mut ChildSpawnerCommands, env: &VutEnvironment) -> Entity {
        parent
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    margin: UiRect::vertical(Val::Px(4.0)),
                    ..default()
                },
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
                Transform::default(),
                GlobalTransform::default(),
            ))
            .with_children(|p| {
                // For now, we represent the output routing as a button.
                // Clicking it could open a portal/menu to select Group 1, Group 2, VCA 1, Master, etc.
                MachinedButton::new(&self.current_target).spawn(p, env);
            })
            .id()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_create_and_delete_groups() {
        let mut mgr = TrackGroupManager::new();
        assert_eq!(mgr.group_count(), 0);

        let g0 = mgr.create_group("Drums");
        let g1 = mgr.create_group("Strings");
        assert_eq!(g0, 0);
        assert_eq!(g1, 1);
        assert_eq!(mgr.group_count(), 2);

        assert!(mgr.delete_group(0));
        assert_eq!(mgr.group_count(), 1);
        assert_eq!(mgr.groups[0].name, "Strings");

        // Out-of-bounds delete
        assert!(!mgr.delete_group(10));
    }

    #[test]
    fn test_add_remove_tracks() {
        let mut mgr = TrackGroupManager::new();
        let g = mgr.create_group("Winds");

        assert!(mgr.add_track_to_group(g, 1));
        assert!(mgr.add_track_to_group(g, 2));
        assert!(mgr.add_track_to_group(g, 3));
        assert_eq!(mgr.groups[g].track_ids, vec![1, 2, 3]);

        // No duplicate add
        assert!(mgr.add_track_to_group(g, 2));
        assert_eq!(mgr.groups[g].track_ids, vec![1, 2, 3]);

        // Remove
        assert!(mgr.remove_track_from_group(g, 2));
        assert_eq!(mgr.groups[g].track_ids, vec![1, 3]);

        // Remove non-existent track
        assert!(!mgr.remove_track_from_group(g, 99));

        // Invalid group
        assert!(!mgr.add_track_to_group(99, 1));
        assert!(!mgr.remove_track_from_group(99, 1));
    }

    #[test]
    fn test_solo_mute_propagation() {
        let mut mgr = TrackGroupManager::new();
        let g = mgr.create_group("Brass");
        mgr.add_track_to_group(g, 10);
        mgr.add_track_to_group(g, 11);

        assert!(!mgr.is_track_muted(10));
        assert!(!mgr.is_track_soloed(10));

        mgr.toggle_mute(g);
        assert!(mgr.is_track_muted(10));
        assert!(mgr.is_track_muted(11));

        mgr.toggle_mute(g);
        assert!(!mgr.is_track_muted(10));

        mgr.toggle_solo(g);
        assert!(mgr.is_track_soloed(10));
        assert!(mgr.is_track_soloed(11));
    }

    #[test]
    fn test_collapse_hides_tracks() {
        let mut mgr = TrackGroupManager::new();
        let g = mgr.create_group("Percussion");
        mgr.add_track_to_group(g, 20);
        mgr.add_track_to_group(g, 21);

        assert_eq!(mgr.visible_tracks(g), vec![20, 21]);

        mgr.toggle_collapse(g);
        assert_eq!(mgr.visible_tracks(g).len(), 0);

        mgr.toggle_collapse(g);
        assert_eq!(mgr.visible_tracks(g), vec![20, 21]);
    }

    #[test]
    fn test_nest_group() {
        let mut mgr = TrackGroupManager::new();
        let parent = mgr.create_group("Orchestra");
        let child = mgr.create_group("Woodwinds");
        let grandchild = mgr.create_group("Flutes");
        mgr.add_track_to_group(grandchild, 42);

        assert!(mgr.nest_group(parent, child));
        assert!(mgr.nest_group(child, grandchild));
        assert_eq!(mgr.groups[parent].child_group_indices, vec![child]);

        // Cannot nest to self or create a cycle (child -> parent, grandchild -> parent)
        assert!(!mgr.nest_group(parent, parent));
        assert!(!mgr.nest_group(child, parent));
        assert!(!mgr.nest_group(grandchild, parent));

        // Duplicate nest is idempotent
        assert!(mgr.nest_group(parent, child));
        assert_eq!(mgr.groups[parent].child_group_indices, vec![child]);

        // Muting or soloing ancestor group propagates to nested tracks
        assert!(!mgr.is_track_muted(42));
        assert!(!mgr.is_track_soloed(42));
        mgr.toggle_mute(parent);
        assert!(mgr.is_track_muted(42));
        mgr.toggle_mute(parent);
        assert!(!mgr.is_track_muted(42));

        mgr.toggle_solo(parent);
        assert!(mgr.is_track_soloed(42));
    }

    #[test]
    fn test_delete_group_fixes_child_indices() {
        let mut mgr = TrackGroupManager::new();
        let g0 = mgr.create_group("A");
        let g1 = mgr.create_group("B");
        let g2 = mgr.create_group("C");

        mgr.nest_group(g0, g2); // A has child C (index 2)
        assert_eq!(mgr.groups[g0].child_group_indices, vec![2]);

        // Delete B (index 1) → C shifts from 2 to 1
        mgr.delete_group(g1);
        assert_eq!(mgr.groups[g0].child_group_indices, vec![1]);
    }

    #[test]
    fn test_toggle_invalid_index() {
        let mut mgr = TrackGroupManager::new();
        assert!(mgr.toggle_mute(0).is_none());
        assert!(mgr.toggle_solo(0).is_none());
        assert!(mgr.toggle_collapse(0).is_none());
    }

    #[test]
    fn test_grouped_track_new() {
        let t = GroupedTrack::new(42, "Lead Vocal");
        assert_eq!(t.id, 42);
        assert_eq!(t.name, "Lead Vocal");
    }
}
