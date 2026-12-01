//! Pure `#![no_std]` accessibility data model and `accesskit::Node` projection.
//!
//! Includes user preferences (`prefers-reduced-motion`, `prefers-reduced-transparency`,
//! `high_contrast`, `text_scale`) and bounded live-region announcer queues.

use alloc::{collections::VecDeque, string::String};

use serde::{Deserialize, Serialize};

const MAX_ANNOUNCEMENT_QUEUE: usize = 32;

/// Semantic WAI-ARIA role covering mobile, desktop, web, studio, and game UI widgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum A11yRole {
    /// Push action button.
    Button,
    /// Stateful toggle button.
    ToggleButton,
    /// Tri-state checkbox.
    Checkbox,
    /// On/off toggle switch.
    Switch,
    /// Continuous or stepped range slider.
    Slider,
    /// Numeric stepper / spinbutton.
    SpinButton,
    /// Single-line text entry.
    TextField,
    /// Multiline text editor.
    MultilineTextField,
    /// Search input field.
    SearchBox,
    /// Combo/select trigger.
    ComboBox,
    /// Selectable list box popup.
    ListBox,
    /// Single selectable option inside a list box.
    ListBoxOption,
    /// Radio group container.
    RadioGroup,
    /// Single radio option.
    RadioButton,
    /// Read-only text label.
    StaticText,
    /// Section heading.
    Heading,
    /// Scrollable viewport.
    ScrollView,
    /// Tab strip container.
    TabList,
    /// Single tab trigger.
    Tab,
    /// Tab panel body.
    TabPanel,
    /// Determinate or indeterminate progress indicator.
    ProgressBar,
    /// Bounded gauge or game resource meter (health, stamina, shield).
    Meter,
    /// Non-interrupting status indicator (compass, connection, HUD state).
    Status,
    /// Modal or non-modal dialog.
    Dialog,
    /// Urgent alert dialog.
    AlertDialog,
    /// Live status / toast banner.
    Alert,
    /// Navigation landmark.
    Navigation,
    /// Action toolbar (`AppBar`, editor ribbon).
    Toolbar,
    /// Pop-up menu container.
    Menu,
    /// Menu action row.
    MenuItem,
    /// Tooltip surface.
    Tooltip,
    /// Decorative or informative image.
    Image,
    /// Generic semantic group.
    Group,
    /// List or virtualized list container.
    List,
    /// Row inside a list.
    ListItem,
    /// Hierarchical tree view.
    Tree,
    /// Expandable row in a tree view.
    TreeItem,
    /// Data table.
    Table,
    /// Interactive 2D grid (calendar, inventory grid).
    Grid,
    /// Table or grid row.
    Row,
    /// Table or grid cell.
    Cell,
    /// Column header cell.
    ColumnHeader,
    /// Visual divider or resizable split-pane handle.
    Separator,
    /// Presentational / generic container.
    #[default]
    None,
}

impl A11yRole {
    /// Maps this semantic role directly onto the canonical `accesskit::Role`.
    #[must_use]
    pub const fn to_accesskit(self) -> accesskit::Role {
        match self {
            Self::Button | Self::ToggleButton => accesskit::Role::Button,
            Self::Checkbox => accesskit::Role::CheckBox,
            Self::Switch => accesskit::Role::Switch,
            Self::Slider => accesskit::Role::Slider,
            Self::SpinButton => accesskit::Role::SpinButton,
            Self::TextField => accesskit::Role::TextInput,
            Self::MultilineTextField => accesskit::Role::MultilineTextInput,
            Self::SearchBox => accesskit::Role::SearchInput,
            Self::ComboBox => accesskit::Role::ComboBox,
            Self::ListBox => accesskit::Role::ListBox,
            Self::ListBoxOption => accesskit::Role::ListBoxOption,
            Self::RadioGroup => accesskit::Role::RadioGroup,
            Self::RadioButton => accesskit::Role::RadioButton,
            Self::StaticText => accesskit::Role::Label,
            Self::Heading => accesskit::Role::Heading,
            Self::ScrollView => accesskit::Role::ScrollView,
            Self::TabList => accesskit::Role::TabList,
            Self::Tab => accesskit::Role::Tab,
            Self::TabPanel => accesskit::Role::TabPanel,
            Self::ProgressBar => accesskit::Role::ProgressIndicator,
            Self::Meter => accesskit::Role::Meter,
            Self::Status => accesskit::Role::Status,
            Self::Dialog => accesskit::Role::Dialog,
            Self::AlertDialog => accesskit::Role::AlertDialog,
            Self::Alert => accesskit::Role::Alert,
            Self::Navigation => accesskit::Role::Navigation,
            Self::Toolbar => accesskit::Role::Toolbar,
            Self::Menu => accesskit::Role::Menu,
            Self::MenuItem => accesskit::Role::MenuItem,
            Self::Tooltip => accesskit::Role::Tooltip,
            Self::Image => accesskit::Role::Image,
            Self::Group => accesskit::Role::Group,
            Self::List => accesskit::Role::List,
            Self::ListItem => accesskit::Role::ListItem,
            Self::Tree => accesskit::Role::Tree,
            Self::TreeItem => accesskit::Role::TreeItem,
            Self::Table => accesskit::Role::Table,
            Self::Grid => accesskit::Role::Grid,
            Self::Row => accesskit::Role::Row,
            Self::Cell => accesskit::Role::Cell,
            Self::ColumnHeader => accesskit::Role::ColumnHeader,
            Self::Separator => accesskit::Role::Splitter,
            Self::None => accesskit::Role::GenericContainer,
        }
    }
}

/// Tri-state toggle value for checkboxes, switches, and toggle buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum A11yToggled {
    /// Unchecked / off.
    False,
    /// Checked / on.
    True,
    /// Indeterminate / mixed selection.
    Mixed,
}

impl A11yToggled {
    /// Converts into `accesskit::Toggled`.
    #[must_use]
    pub const fn to_accesskit(self) -> accesskit::Toggled {
        match self {
            Self::False => accesskit::Toggled::False,
            Self::True => accesskit::Toggled::True,
            Self::Mixed => accesskit::Toggled::Mixed,
        }
    }
}

/// Live-region screen-reader interruption priority.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum A11yLivePriority {
    /// Not a live region.
    #[default]
    Off,
    /// Announced when the screen reader finishes its current utterance (toasts, counts).
    Polite,
    /// Interrupts immediately (urgent errors, countdowns, alerts).
    Assertive,
}

impl A11yLivePriority {
    /// Converts into `accesskit::Live`.
    #[must_use]
    pub const fn to_accesskit(self) -> accesskit::Live {
        match self {
            Self::Off => accesskit::Live::Off,
            Self::Polite => accesskit::Live::Polite,
            Self::Assertive => accesskit::Live::Assertive,
        }
    }
}

/// Compact 1-byte accessibility state flags for [`A11yNodeData`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct A11yNodeFlags(pub u8);

impl A11yNodeFlags {
    /// No flags set.
    pub const NONE: Self = Self(0);
    /// Marks node hidden from assistive technology (`aria-hidden`).
    pub const HIDDEN: Self = Self(1 << 0);
    /// Marks control disabled (`aria-disabled`).
    pub const DISABLED: Self = Self(1 << 1);
    /// Marks control read-only.
    pub const READ_ONLY: Self = Self(1 << 2);
    /// Marks form field invalid (`aria-invalid`).
    pub const INVALID: Self = Self(1 << 3);
    /// Marks item selected (`aria-selected`).
    pub const SELECTED: Self = Self(1 << 4);
    /// Marks dialog/sheet modal (`aria-modal`).
    pub const MODAL: Self = Self(1 << 5);

    /// Returns `true` if all bits in `flag` are set.
    #[must_use]
    pub const fn contains(self, flag: Self) -> bool {
        (self.0 & flag.0) == flag.0
    }

    /// Returns a copy with `flag` set or cleared according to `enabled`.
    #[must_use]
    pub const fn with(self, flag: Self, enabled: bool) -> Self {
        if enabled {
            Self(self.0 | flag.0)
        } else {
            Self(self.0 & !flag.0)
        }
    }

    /// Sets or clears `flag` in place.
    pub const fn set(&mut self, flag: Self, enabled: bool) {
        *self = self.with(flag, enabled);
    }
}

/// Pure `#![no_std]` accessibility metadata projected live onto `accesskit::Node`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct A11yNodeData {
    /// Semantic role.
    pub role: A11yRole,
    /// Accessible label (`aria-label`).
    pub label: Option<String>,
    /// Human-readable value text (`aria-valuetext` / current text value).
    pub value: Option<String>,
    /// Secondary hint or helper description (`aria-description`).
    pub hint: Option<String>,
    /// Compact boolean state flags (`HIDDEN`, `DISABLED`, `READ_ONLY`, `INVALID`, `SELECTED`, `MODAL`).
    pub flags: A11yNodeFlags,
    /// Tri-state toggle value for switches/checkboxes/toggle buttons.
    pub toggled: Option<A11yToggled>,
    /// Expanded state for disclosure/combobox/tree controls.
    pub is_expanded: Option<bool>,
    /// Minimum numeric range bound.
    pub value_min: Option<f32>,
    /// Maximum numeric range bound.
    pub value_max: Option<f32>,
    /// Current numeric value.
    pub value_now: Option<f32>,
    /// Numeric increment step.
    pub value_step: Option<f32>,
    /// 1-based position in a virtualized list/table/tabset (`aria-posinset`).
    pub position_in_set: Option<usize>,
    /// Total count of items in a virtualized list/table/tabset (`aria-setsize`).
    pub size_of_set: Option<usize>,
    /// Live-region politeness for dynamic announcements.
    pub live: A11yLivePriority,
}

/// Borrowed projection view of [`A11yNodeData`] enabling zero-double-clone `accesskit::Node`
/// construction directly from Bevy ECS components.
#[derive(Debug, Clone, Copy)]
pub struct A11yNodeRef<'a> {
    /// Semantic role.
    pub role: A11yRole,
    /// Accessible label (`aria-label`).
    pub label: Option<&'a str>,
    /// Human-readable value text (`aria-valuetext` / current text value).
    pub value: Option<&'a str>,
    /// Secondary hint or helper description (`aria-description`).
    pub hint: Option<&'a str>,
    /// Compact boolean state flags (`HIDDEN`, `DISABLED`, `READ_ONLY`, `INVALID`, `SELECTED`, `MODAL`).
    pub flags: A11yNodeFlags,
    /// Tri-state toggle value for switches/checkboxes/toggle buttons.
    pub toggled: Option<A11yToggled>,
    /// Expanded state for disclosure/combobox/tree controls.
    pub is_expanded: Option<bool>,
    /// Minimum numeric range bound.
    pub value_min: Option<f32>,
    /// Maximum numeric range bound.
    pub value_max: Option<f32>,
    /// Current numeric value.
    pub value_now: Option<f32>,
    /// Numeric increment step.
    pub value_step: Option<f32>,
    /// 1-based position in a virtualized list/table/tabset (`aria-posinset`).
    pub position_in_set: Option<usize>,
    /// Total count of items in a virtualized list/table/tabset (`aria-setsize`).
    pub size_of_set: Option<usize>,
    /// Live-region politeness for dynamic announcements.
    pub live: A11yLivePriority,
}

impl A11yNodeRef<'_> {
    /// Projects this borrowed metadata directly into an `accesskit::Node` without intermediate clones.
    #[must_use]
    pub fn to_accesskit_node(&self) -> accesskit::Node {
        let mut node = accesskit::Node::new(self.role.to_accesskit());
        if let Some(lbl) = self.label {
            node.set_label(lbl);
        }
        if let Some(val) = self.value {
            node.set_value(val);
        }
        if let Some(desc) = self.hint {
            node.set_description(desc);
        }
        if self.flags.contains(A11yNodeFlags::HIDDEN) {
            node.set_hidden();
        }
        if self.flags.contains(A11yNodeFlags::DISABLED) {
            node.set_disabled();
        }
        if self.flags.contains(A11yNodeFlags::READ_ONLY) {
            node.set_read_only();
        }
        if self.flags.contains(A11yNodeFlags::INVALID) {
            node.set_invalid(accesskit::Invalid::True);
        }
        if self.flags.contains(A11yNodeFlags::SELECTED) {
            node.set_selected(true);
        }
        if self.flags.contains(A11yNodeFlags::MODAL) {
            node.set_modal();
        }
        if let Some(tog) = self.toggled {
            node.set_toggled(tog.to_accesskit());
        }
        if let Some(exp) = self.is_expanded {
            node.set_expanded(exp);
        }
        if let Some(min) = self.value_min {
            node.set_min_numeric_value(f64::from(min));
        }
        if let Some(max) = self.value_max {
            node.set_max_numeric_value(f64::from(max));
        }
        if let Some(now) = self.value_now {
            node.set_numeric_value(f64::from(now));
        }
        if let Some(step) = self.value_step {
            node.set_numeric_value_step(f64::from(step));
        }
        if let Some(pos) = self.position_in_set {
            node.set_position_in_set(pos);
        }
        if let Some(sz) = self.size_of_set {
            node.set_size_of_set(sz);
        }
        if self.live != A11yLivePriority::Off {
            node.set_live(self.live.to_accesskit());
        }

        // Advertise standard interactive AccessKit actions when enabled.
        if !self.flags.contains(A11yNodeFlags::DISABLED)
            && !self.flags.contains(A11yNodeFlags::HIDDEN)
        {
            match self.role {
                A11yRole::Button
                | A11yRole::ToggleButton
                | A11yRole::Checkbox
                | A11yRole::Switch
                | A11yRole::Tab
                | A11yRole::RadioButton
                | A11yRole::MenuItem => {
                    node.add_action(accesskit::Action::Focus);
                    node.add_action(accesskit::Action::Click);
                }
                A11yRole::Slider | A11yRole::SpinButton => {
                    node.add_action(accesskit::Action::Focus);
                    node.add_action(accesskit::Action::Increment);
                    node.add_action(accesskit::Action::Decrement);
                    node.add_action(accesskit::Action::SetValue);
                }
                A11yRole::TextField | A11yRole::MultilineTextField | A11yRole::SearchBox => {
                    node.add_action(accesskit::Action::Focus);
                    node.add_action(accesskit::Action::SetValue);
                    node.add_action(accesskit::Action::SetTextSelection);
                }
                A11yRole::ComboBox | A11yRole::TreeItem => {
                    node.add_action(accesskit::Action::Focus);
                    node.add_action(accesskit::Action::Click);
                    if self.is_expanded == Some(true) {
                        node.add_action(accesskit::Action::Collapse);
                    } else {
                        node.add_action(accesskit::Action::Expand);
                    }
                }
                A11yRole::ScrollView | A11yRole::List => {
                    node.add_action(accesskit::Action::ScrollUp);
                    node.add_action(accesskit::Action::ScrollDown);
                    node.add_action(accesskit::Action::ScrollLeft);
                    node.add_action(accesskit::Action::ScrollRight);
                }
                _ => {}
            }
        }
        node
    }
}

impl A11yNodeData {
    /// Creates an empty node with `role`.
    #[must_use]
    pub fn new(role: A11yRole) -> Self {
        Self {
            role,
            ..Self::default()
        }
    }

    /// Projects this metadata directly into a complete `accesskit::Node` with supported actions.
    #[must_use]
    pub fn to_accesskit_node(&self) -> accesskit::Node {
        A11yNodeRef {
            role: self.role,
            label: self.label.as_deref(),
            value: self.value.as_deref(),
            hint: self.hint.as_deref(),
            flags: self.flags,
            toggled: self.toggled,
            is_expanded: self.is_expanded,
            value_min: self.value_min,
            value_max: self.value_max,
            value_now: self.value_now,
            value_step: self.value_step,
            position_in_set: self.position_in_set,
            size_of_set: self.size_of_set,
            live: self.live,
        }
        .to_accesskit_node()
    }
}

/// Optional color-vision simulation/compensation hint for accessibility verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ColorVisionMode {
    /// Standard trichromatic rendering.
    #[default]
    Standard,
    /// Deuteranopia-safe high-distinction accents.
    DeuteranopiaSafe,
    /// Protanopia-safe high-distinction accents.
    ProtanopiaSafe,
    /// Tritanopia-safe high-distinction accents.
    TritanopiaSafe,
}

/// Policy controlling when the focus indicator ring is visible.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FocusRingVisibility {
    /// Show focus ring on keyboard/gamepad focus (`:focus-visible`).
    #[default]
    FocusVisible,
    /// Always show focus ring even on mouse/pointer clicks.
    Always,
}

/// Global user/OS accessibility preferences driving motion, glass, contrast, and text scaling.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct A11yPreferences {
    /// Mirrors OS/Web `prefers-reduced-motion`.
    pub reduced_motion: bool,
    /// Mirrors OS/Web `prefers-reduced-transparency` (swaps glass blur to high-contrast opaque).
    pub reduced_transparency: bool,
    /// Mirrors OS/Web `prefers-contrast: more` / forced high-contrast mode.
    pub high_contrast: bool,
    /// Independent font scaling multiplier in `[0.75, 2.0]` (WCAG 1.4.4 `200%` text reflow).
    pub text_scale: f32,
    /// Focus indicator visibility policy (`FocusVisible` vs `Always`).
    pub focus_ring_visibility: FocusRingVisibility,
    /// Color-vision accommodation mode.
    pub color_vision: ColorVisionMode,
}

impl Default for A11yPreferences {
    fn default() -> Self {
        Self {
            reduced_motion: false,
            reduced_transparency: false,
            high_contrast: false,
            text_scale: 1.0,
            focus_ring_visibility: FocusRingVisibility::FocusVisible,
            color_vision: ColorVisionMode::Standard,
        }
    }
}

/// Queued live-region announcement for screen readers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct A11yAnnouncement {
    /// Text spoken by assistive technology.
    pub text: String,
    /// Politeness level.
    pub priority: A11yLivePriority,
}

/// Bounded queue of live-region announcements drained by the host accessibility bridge.
#[derive(Debug, Clone, Default)]
pub struct A11yAnnouncementQueue {
    items: VecDeque<A11yAnnouncement>,
}

impl A11yAnnouncementQueue {
    /// Pushes a polite announcement.
    pub fn polite(&mut self, text: impl Into<String>) {
        self.push(text.into(), A11yLivePriority::Polite);
    }

    /// Pushes an assertive interruption announcement.
    pub fn assertive(&mut self, text: impl Into<String>) {
        self.push(text.into(), A11yLivePriority::Assertive);
    }

    fn push(&mut self, text: String, priority: A11yLivePriority) {
        if self.items.len() >= MAX_ANNOUNCEMENT_QUEUE {
            self.items.pop_front();
        }
        self.items.push_back(A11yAnnouncement { text, priority });
    }

    /// Pops the next queued announcement.
    pub fn pop(&mut self) -> Option<A11yAnnouncement> {
        self.items.pop_front()
    }

    /// Number of pending announcements.
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Returns `true` when empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accesskit_projection_populates_range_actions_and_virtual_positions() {
        let mut data = A11yNodeData::new(A11yRole::Slider);
        data.label = Some(String::from("Master Volume"));
        data.value_min = Some(0.0);
        data.value_max = Some(100.0);
        data.value_now = Some(64.0);
        data.value_step = Some(1.0);
        data.position_in_set = Some(2);
        data.size_of_set = Some(8);
        let ak = data.to_accesskit_node();
        assert_eq!(ak.role(), accesskit::Role::Slider);
        assert_eq!(ak.label(), Some("Master Volume"));
        assert_eq!(ak.numeric_value(), Some(64.0));
        assert!(ak.supports_action(accesskit::Action::Increment));
        assert!(ak.supports_action(accesskit::Action::SetValue));
        assert_eq!(ak.position_in_set(), Some(2));
        assert_eq!(ak.size_of_set(), Some(8));
    }
}
