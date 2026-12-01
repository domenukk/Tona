//! Tag search system widget for dynamic tag extraction, filtering, and tag cloud display.
//!
//! Supports extracting tags from file metadata, search filtering, and a tag cloud
//! where tag size is proportional to frequency.

use bevy::{ecs::hierarchy::ChildSpawnerCommands, platform::collections::HashMap, prelude::*};

use crate::{environment::VutEnvironment, widget::Widget};

/// A single tag with metadata.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Tag {
    /// The tag label.
    pub label: String,
}

impl Tag {
    /// Creates a new tag from a label string.
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
        }
    }
}

/// Represents a tag with its frequency count for display in a tag cloud.
#[derive(Debug, Clone, PartialEq)]
pub struct TagCloudEntry {
    /// The tag label.
    pub label: String,
    /// Number of times this tag appears.
    pub count: usize,
    /// Relative font size (1.0 = base, scales up with frequency).
    pub relative_size: f32,
}

#[derive(Debug, Clone)]
struct TagRecord {
    count: usize,
    lower: String,
}

/// Manages a collection of tags with frequency tracking and search/filter capabilities.
///
/// Uses `bevy::platform::collections::HashMap` (`hashbrown` + `foldhash`) for `O(1)` updates
/// and lookups with precomputed lowercase search keys, while sorting all query outputs
/// deterministically by `(count DESC, label ASC)`.
#[derive(Debug, Clone, Default)]
pub struct TagStore {
    /// Map of tag label to occurrence count and cached lowercase search key.
    tag_counts: HashMap<String, TagRecord>,
    /// Current search/filter query (lowercased).
    search_query: String,
}

impl TagStore {
    /// Creates an empty tag store.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            tag_counts: HashMap::new(),
            search_query: String::new(),
        }
    }

    /// Adds a tag (incrementing its count if it already exists).
    pub fn add_tag(&mut self, label: impl Into<String>) {
        let label = label.into();
        if let Some(rec) = self.tag_counts.get_mut(&label) {
            rec.count += 1;
        } else {
            let lower = label.to_lowercase();
            self.tag_counts.insert(label, TagRecord { count: 1, lower });
        }
    }

    /// Removes a tag entirely from the store.
    /// Returns `true` if the tag existed.
    pub fn remove_tag(&mut self, label: &str) -> bool {
        self.tag_counts.remove(label).is_some()
    }

    /// Decrements the count of a tag. Removes it if count reaches zero.
    pub fn decrement_tag(&mut self, label: &str) -> bool {
        if let Some(rec) = self.tag_counts.get_mut(label) {
            rec.count = rec.count.saturating_sub(1);
            if rec.count == 0 {
                self.tag_counts.remove(label);
            }
            true
        } else {
            false
        }
    }

    /// Returns the count of a specific tag.
    #[must_use]
    pub fn tag_count(&self, label: &str) -> usize {
        self.tag_counts.get(label).map_or(0, |r| r.count)
    }

    /// Returns the total number of unique tags.
    #[must_use]
    pub fn unique_tag_count(&self) -> usize {
        self.tag_counts.len()
    }

    /// Sets the search/filter query.
    pub fn set_search_query(&mut self, query: impl Into<String>) {
        let q = query.into();
        if q.bytes().all(|b| !b.is_ascii_uppercase() && b.is_ascii()) {
            self.search_query = q;
        } else {
            self.search_query = q.to_lowercase();
        }
    }

    /// Returns the current search query.
    #[must_use]
    pub fn search_query(&self) -> &str {
        &self.search_query
    }

    /// Returns all tags matching the current search query, sorted by count descending.
    #[must_use]
    pub fn filtered_tags(&self) -> Vec<Tag> {
        let mut tags: Vec<(&String, usize)> = Vec::with_capacity(self.tag_counts.len());
        let query = self.search_query.as_str();
        if query.is_empty() {
            for (label, rec) in &self.tag_counts {
                tags.push((label, rec.count));
            }
        } else {
            for (label, rec) in &self.tag_counts {
                if rec.lower.contains(query) {
                    tags.push((label, rec.count));
                }
            }
        }
        // Sort by count descending, then by label ascending for stability.
        tags.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        tags.into_iter()
            .map(|(label, _)| Tag::new(label.clone()))
            .collect()
    }

    /// Returns all tags as tag cloud entries with relative sizes.
    /// Size ranges from `min_size` to `max_size` based on frequency.
    #[must_use]
    pub fn tag_cloud(&self, min_size: f32, max_size: f32) -> Vec<TagCloudEntry> {
        if self.tag_counts.is_empty() {
            return Vec::new();
        }

        let mut min_count = usize::MAX;
        let mut max_count = 0usize;
        for rec in self.tag_counts.values() {
            min_count = min_count.min(rec.count);
            max_count = max_count.max(rec.count);
        }
        let range = count_delta_to_f32(max_count - min_count);
        let inv_range = if range > 0.0 { 1.0 / range } else { 0.0 };
        let size_span = max_size - min_size;
        let query = self.search_query.as_str();

        let mut entries = Vec::with_capacity(self.tag_counts.len());
        for (label, rec) in &self.tag_counts {
            if !query.is_empty() && !rec.lower.contains(query) {
                continue;
            }
            let normalized = if range > 0.0 {
                count_delta_to_f32(rec.count - min_count) * inv_range
            } else {
                0.5
            };
            entries.push(TagCloudEntry {
                label: label.clone(),
                count: rec.count,
                relative_size: min_size + normalized * size_span,
            });
        }

        entries.sort_unstable_by(|a, b| b.count.cmp(&a.count).then_with(|| a.label.cmp(&b.label)));
        entries
    }

    /// Extracts tags from a metadata string. Tags are separated by commas or semicolons.
    pub fn extract_tags_from_metadata(&mut self, metadata: &str) {
        for part in metadata.split([',', ';']) {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(rec) = self.tag_counts.get_mut(trimmed) {
                rec.count += 1;
            } else {
                let lower = trimmed.to_lowercase();
                self.tag_counts
                    .insert(String::from(trimmed), TagRecord { count: 1, lower });
            }
        }
    }

    /// Returns all unique tag labels sorted alphabetically.
    #[must_use]
    pub fn all_labels_sorted(&self) -> Vec<String> {
        let mut labels: Vec<_> = self.tag_counts.keys().cloned().collect();
        labels.sort_unstable();
        labels
    }
}

#[inline]
fn count_delta_to_f32(delta: usize) -> f32 {
    let [b0, b1, b2, b3, ..] = delta.to_le_bytes();
    let lo = f32::from(u16::from_le_bytes([b0, b1]));
    let hi = f32::from(u16::from_le_bytes([b2, b3]));
    lo + hi * 65_536.0
}

/// The tag search system UI widget.
#[derive(Debug, Default)]
pub struct TagSearchSystemWidget;

impl TagSearchSystemWidget {
    /// Creates a new instance.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl Widget for TagSearchSystemWidget {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        parent
            .spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    padding: UiRect::all(Val::Px(10.0)),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.18, 0.18, 0.18)),
                crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::List)
                    .label("Tag Search System"),
            ))
            .with_children(|p| {
                p.spawn((
                    Text::new("Tag & Search System"),
                    TextColor(Color::WHITE),
                    Node {
                        margin: UiRect::bottom(Val::Px(10.0)),
                        ..default()
                    },
                ));
                let tags = vec!["Drums", "Synth", "Bass", "Vocal", "FX", "Loops"];
                p.spawn((Node {
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    width: Val::Percent(100.0),
                    ..default()
                },))
                    .with_children(|f| {
                        for tag in tags {
                            f.spawn((
                                Node {
                                    padding: UiRect::all(Val::Px(5.0)),
                                    margin: UiRect::all(Val::Px(3.0)),
                                    ..default()
                                },
                                crate::accessibility::A11yNode::new(
                                    crate::accessibility::A11yRole::ListItem,
                                )
                                .label(tag),
                                crate::touch::TouchTargetMinimum {
                                    pointer_min: Vec2::new(36.0, 26.0),
                                    touch_min: Vec2::splat(vut_core::MIN_TOUCH_TARGET_PX),
                                },
                                BackgroundColor(Color::srgb(0.3, 0.4, 0.5)),
                            ))
                            .with_children(|t| {
                                t.spawn((Text::new(tag), TextColor(Color::WHITE)));
                            });
                        }
                    });
            })
            .id()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_add_and_count_tags() {
        let mut store = TagStore::new();
        store.add_tag("Drums");
        store.add_tag("Drums");
        store.add_tag("Bass");

        assert_eq!(store.tag_count("Drums"), 2);
        assert_eq!(store.tag_count("Bass"), 1);
        assert_eq!(store.tag_count("Vocal"), 0);
        assert_eq!(store.unique_tag_count(), 2);
    }

    #[test]
    fn test_remove_tag() {
        let mut store = TagStore::new();
        store.add_tag("FX");
        store.add_tag("FX");

        assert!(store.remove_tag("FX"));
        assert_eq!(store.unique_tag_count(), 0);
        assert!(!store.remove_tag("FX")); // Already removed
    }

    #[test]
    fn test_decrement_tag() {
        let mut store = TagStore::new();
        store.add_tag("Loops");
        store.add_tag("Loops");
        store.add_tag("Loops");

        assert!(store.decrement_tag("Loops"));
        assert_eq!(store.tag_count("Loops"), 2);

        assert!(store.decrement_tag("Loops"));
        assert!(store.decrement_tag("Loops"));
        assert_eq!(store.tag_count("Loops"), 0);
        assert_eq!(store.unique_tag_count(), 0);

        // Decrement non-existent
        assert!(!store.decrement_tag("Loops"));
    }

    #[test]
    fn test_search_filtering() {
        let mut store = TagStore::new();
        store.add_tag("Drums");
        store.add_tag("DrumKit");
        store.add_tag("Bass");
        store.add_tag("Synth");

        store.set_search_query("drum");
        let results = store.filtered_tags();
        assert_eq!(results.len(), 2);
        assert!(
            results
                .iter()
                .all(|t| t.label.to_lowercase().contains("drum"))
        );

        store.set_search_query("");
        assert_eq!(store.filtered_tags().len(), 4);
    }

    #[test]
    fn test_tag_cloud_sizes() {
        let mut store = TagStore::new();
        store.add_tag("Popular");
        store.add_tag("Popular");
        store.add_tag("Popular");
        store.add_tag("Popular");
        store.add_tag("Rare");

        let cloud = store.tag_cloud(10.0, 30.0);
        assert_eq!(cloud.len(), 2);

        // Most popular should have max size
        let popular = cloud.iter().find(|e| e.label == "Popular").unwrap();
        assert!((popular.relative_size - 30.0).abs() < f32::EPSILON);
        assert_eq!(popular.count, 4);

        // Least popular should have min size
        let rare = cloud.iter().find(|e| e.label == "Rare").unwrap();
        assert!((rare.relative_size - 10.0).abs() < f32::EPSILON);
        assert_eq!(rare.count, 1);
    }

    #[test]
    fn test_tag_cloud_empty() {
        let store = TagStore::new();
        assert_eq!(store.tag_cloud(10.0, 30.0).len(), 0);
    }

    #[test]
    fn test_tag_cloud_single_entry() {
        let mut store = TagStore::new();
        store.add_tag("Solo");
        let cloud = store.tag_cloud(10.0, 30.0);
        assert_eq!(cloud.len(), 1);
        // Single entry gets midpoint size
        assert!((cloud[0].relative_size - 20.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_extract_tags_from_metadata() {
        let mut store = TagStore::new();
        store.extract_tags_from_metadata("Drums, Bass; Synth, FX");

        assert_eq!(store.unique_tag_count(), 4);
        assert_eq!(store.tag_count("Drums"), 1);
        assert_eq!(store.tag_count("Bass"), 1);
        assert_eq!(store.tag_count("Synth"), 1);
        assert_eq!(store.tag_count("FX"), 1);
    }

    #[test]
    fn test_extract_tags_handles_whitespace() {
        let mut store = TagStore::new();
        store.extract_tags_from_metadata("  Drums  ,  , Bass ;; Vocal  ");

        assert_eq!(store.unique_tag_count(), 3);
        assert_eq!(store.tag_count("Drums"), 1);
        assert_eq!(store.tag_count("Bass"), 1);
        assert_eq!(store.tag_count("Vocal"), 1);
    }

    #[test]
    fn test_all_labels_sorted() {
        let mut store = TagStore::new();
        store.add_tag("Zebra");
        store.add_tag("Alpha");
        store.add_tag("Middle");

        let sorted = store.all_labels_sorted();
        assert_eq!(sorted, vec!["Alpha", "Middle", "Zebra"]);
    }

    #[test]
    fn test_filtered_tags_sorted_by_count() {
        let mut store = TagStore::new();
        store.add_tag("A");
        store.add_tag("B");
        store.add_tag("B");
        store.add_tag("C");
        store.add_tag("C");
        store.add_tag("C");

        let filtered = store.filtered_tags();
        assert_eq!(filtered[0].label, "C");
        assert_eq!(filtered[1].label, "B");
        assert_eq!(filtered[2].label, "A");
    }

    #[test]
    fn test_tag_cloud_respects_filter() {
        let mut store = TagStore::new();
        store.add_tag("DrumLoop");
        store.add_tag("BassLoop");
        store.add_tag("Synth");

        store.set_search_query("loop");
        let cloud = store.tag_cloud(10.0, 30.0);
        assert_eq!(cloud.len(), 2);
        assert!(
            cloud
                .iter()
                .all(|e| e.label.to_lowercase().contains("loop"))
        );
    }
}
