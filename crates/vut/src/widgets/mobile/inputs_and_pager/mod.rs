//! Mobile & hybrid inputs: [`TextArea`], [`SearchBar`], and [`Stepper`].

use bevy::{
    ecs::hierarchy::ChildSpawnerCommands,
    input::{ButtonState, keyboard::KeyboardInput},
    prelude::*,
};
use bevy_picking::prelude::{PointerClick, PointerPress};
use vut_core::{A11yRole, IconGlyph, MIN_TOUCH_TARGET_PX, TextRole};

use crate::{
    Button, Interaction,
    accessibility::A11yNode,
    environment::VutEnvironment,
    focus::{FocusActivate, FocusManager, FocusStepValue, next_auto_tab_index, set_focus},
    signals::SignalCommandsExt,
    style::{HasModifier, Modifier},
    surfaces::VutIconSurface,
    theme::{BorderRole, InkRole, RadiusRole, SurfaceRole, ThemedStyle},
    touch::TouchTargetMinimum,
    widget::Widget,
    widgets::text_input::{VutClipboard, snap_to_char_boundary},
};

/// Message emitted when `Shift+Enter` submits a [`TextArea`].
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct TextAreaSubmitted {
    /// `TextArea` entity.
    pub target: Entity,
    /// Full multiline content.
    pub value: String,
}

/// Live multiline state for [`TextArea`].
#[derive(Component, Debug, Clone)]
pub struct TextAreaState {
    /// Multiline text value.
    pub value: String,
    /// Placeholder shown when empty.
    pub placeholder: String,
    /// Caret byte offset.
    pub cursor_byte: usize,
    /// Active IME preedit buffer.
    pub ime_preedit: String,
    /// Optional bound `Signal<String>`.
    pub bind: Option<Entity>,
}

impl TextAreaState {
    /// Inserts `s` at `cursor_byte` safely on a UTF-8 boundary.
    pub fn insert_str(&mut self, s: &str) {
        let idx = snap_to_char_boundary(&self.value, self.cursor_byte);
        self.value.insert_str(idx, s);
        self.cursor_byte = idx + s.len();
    }

    /// Removes one UTF-8 character before `cursor_byte`.
    pub fn backspace(&mut self) -> bool {
        let idx = snap_to_char_boundary(&self.value, self.cursor_byte);
        if idx == 0 {
            return false;
        }
        let prev = snap_to_char_boundary(&self.value, idx - 1);
        self.value.remove(prev);
        self.cursor_byte = prev;
        true
    }

    /// Moves `cursor_byte` vertically by `delta_lines` (`-1` = up, `+1` = down).
    pub fn move_line(&mut self, delta_lines: isize) {
        let idx = snap_to_char_boundary(&self.value, self.cursor_byte);
        let mut line_starts = vec![0usize];
        for (i, ch) in self.value.char_indices() {
            if ch == '\n' {
                line_starts.push(i + 1);
            }
        }
        let cur_line = line_starts.partition_point(|&s| s <= idx).saturating_sub(1);
        let cur_start = line_starts.get(cur_line).map_or(0, |&s| s);
        let col_chars = self
            .value
            .get(cur_start..idx)
            .map_or(0, |s| s.chars().count());
        let target_line = cur_line
            .saturating_add_signed(delta_lines)
            .min(line_starts.len().saturating_sub(1));
        let target_start = line_starts.get(target_line).map_or(0, |&s| s);
        let target_end = line_starts
            .get(target_line + 1)
            .map_or(self.value.len(), |&next_s| next_s.saturating_sub(1));
        let slice = self.value.get(target_start..target_end).unwrap_or("");
        let offset = slice
            .char_indices()
            .nth(col_chars)
            .map_or(slice.len(), |(b, _)| b);
        self.cursor_byte = target_start + offset;
    }
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct TextAreaDisplayText {
    pub owner: Entity,
}

/// Accessible multi-line text area with Enter newline, `Shift+Enter` submit, vertical scrolling,
/// IME composition, and portable clipboard support.
#[derive(Debug)]
pub struct TextArea {
    /// Accessible label.
    pub label: String,
    /// Placeholder text.
    pub placeholder: String,
    /// Initial multiline text.
    pub initial_value: String,
    /// Minimum height in logical px (`96 px` default).
    pub min_height_px: f32,
    /// Optional bound `Signal<String>`.
    pub bind: Option<Entity>,
    /// Style modifier.
    pub modifier: Modifier,
}

impl TextArea {
    /// Creates a new multi-line text area.
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            placeholder: "Write notes...".to_owned(),
            initial_value: String::new(),
            min_height_px: 96.0,
            bind: None,
            modifier: Modifier::new(),
        }
    }

    /// Sets placeholder text.
    #[must_use]
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.placeholder = text.into();
        self
    }

    /// Sets initial text value.
    #[must_use]
    pub fn initial_value(mut self, value: impl Into<String>) -> Self {
        self.initial_value = value.into();
        self
    }

    /// Binds to a `Signal<String>`.
    #[must_use]
    pub const fn bind(mut self, signal: Entity) -> Self {
        self.bind = Some(signal);
        self
    }
}

impl HasModifier for TextArea {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_text_area_press(
    trigger: On<'_, '_, PointerPress>,
    mut focus_mgr: Option<ResMut<'_, FocusManager>>,
    mut commands: Commands<'_, '_>,
) {
    if let Some(ref mut fm) = focus_mgr {
        set_focus(fm, &mut commands, trigger.entity);
    }
}

impl Widget for TextArea {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let initial_display = if self.initial_value.is_empty() {
            self.placeholder.clone()
        } else {
            self.initial_value.clone()
        };
        let initial_ink = if self.initial_value.is_empty() {
            InkRole::OnSurfaceMuted
        } else {
            InkRole::OnSurface
        };
        let mut cmd = parent.spawn((
            Node {
                width: Val::Percent(100.0),
                min_height: Val::Px(self.min_height_px),
                padding: UiRect::all(Val::Px(12.0)),
                overflow: Overflow::scroll_y(),
                flex_direction: FlexDirection::Column,
                ..default()
            },
            TouchTargetMinimum {
                pointer_min: Vec2::new(140.0, self.min_height_px),
                touch_min: Vec2::new(140.0, self.min_height_px.max(MIN_TOUCH_TARGET_PX)),
            },
            Interaction::None,
            ThemedStyle {
                surface: Some(SurfaceRole::Sunken),
                border: Some(BorderRole::Outline),
                radius: Some(RadiusRole::Md),
                ..default()
            },
            TextAreaState {
                cursor_byte: self.initial_value.len(),
                value: self.initial_value.clone(),
                placeholder: self.placeholder,
                ime_preedit: String::new(),
                bind: self.bind,
            },
            A11yNode::new(A11yRole::MultilineTextField)
                .label(self.label)
                .value(self.initial_value),
            crate::widgets::text_input::TextEditHistory::new(),
            next_auto_tab_index(),
        ));
        self.modifier.apply(&mut cmd);
        let owner = cmd.id();
        cmd.with_children(|inner| {
            inner.spawn((
                Text::new(initial_display),
                ThemedStyle::text(TextRole::BodySm, initial_ink),
                TextAreaDisplayText { owner },
                Pickable::IGNORE,
            ));
        });
        cmd.observe(on_text_area_press);
        owner
    }
}

#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct TextAreaInputEvents<'w, 's> {
    key_events: MessageReader<'w, 's, KeyboardInput>,
    ime_events: MessageReader<'w, 's, Ime>,
    keys: Res<'w, ButtonInput<KeyCode>>,
    focus_mgr: Res<'w, FocusManager>,
}

type TextAreaEditQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut TextAreaState,
        Option<&'static mut crate::widgets::text_input::TextEditHistory>,
        &'static mut A11yNode,
    ),
>;

pub(crate) fn handle_text_area_input(
    mut evs: TextAreaInputEvents<'_, '_>,
    mut clipboard: Option<ResMut<'_, VutClipboard>>,
    mut areas: TextAreaEditQuery<'_, '_>,
    mut submit_out: MessageWriter<'_, TextAreaSubmitted>,
    mut commands: Commands<'_, '_>,
) {
    let Some(focused) = evs.focus_mgr.focused_entity else {
        evs.key_events.clear();
        evs.ime_events.clear();
        return;
    };
    let Ok((mut st, mut history_opt, mut a11y)) = areas.get_mut(focused) else {
        evs.key_events.clear();
        evs.ime_events.clear();
        return;
    };
    let shift = evs
        .keys
        .any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let primary_mod = crate::touch::is_primary_shortcut_modifier(&evs.keys);
    let mut changed = false;

    for ev in evs.key_events.read() {
        if ev.state != ButtonState::Pressed {
            continue;
        }
        match ev.key_code {
            KeyCode::Enter if shift => {
                submit_out.write(TextAreaSubmitted {
                    target: focused,
                    value: st.value.clone(),
                });
            }
            KeyCode::Enter => {
                if let Some(h) = history_opt.as_deref_mut() {
                    h.record(&st.value, st.cursor_byte, None);
                }
                st.insert_str("\n");
                changed = true;
            }
            KeyCode::Backspace => {
                let before_val = st.value.clone();
                let before_cur = st.cursor_byte;
                if st.backspace() {
                    if let Some(h) = history_opt.as_deref_mut() {
                        h.record(&before_val, before_cur, None);
                    }
                    changed = true;
                }
            }
            KeyCode::ArrowUp => st.move_line(-1),
            KeyCode::ArrowDown => st.move_line(1),
            KeyCode::ArrowLeft if primary_mod => {
                st.cursor_byte =
                    crate::widgets::text_input::prev_word_boundary(&st.value, st.cursor_byte);
            }
            KeyCode::ArrowRight if primary_mod => {
                st.cursor_byte =
                    crate::widgets::text_input::next_word_boundary(&st.value, st.cursor_byte);
            }
            KeyCode::ArrowLeft => {
                if st.cursor_byte > 0 {
                    st.cursor_byte = snap_to_char_boundary(&st.value, st.cursor_byte - 1);
                }
            }
            KeyCode::ArrowRight => {
                if st.cursor_byte < st.value.len() {
                    let next = st
                        .value
                        .get(st.cursor_byte..)
                        .and_then(|s| s.chars().next())
                        .map_or(0, char::len_utf8);
                    st.cursor_byte = (st.cursor_byte + next).min(st.value.len());
                }
            }
            KeyCode::KeyC if primary_mod => {
                if let Some(ref mut cb) = clipboard {
                    cb.set_text(st.value.clone());
                }
            }
            KeyCode::KeyX if primary_mod && !st.value.is_empty() => {
                if let Some(h) = history_opt.as_deref_mut() {
                    h.record(&st.value, st.cursor_byte, None);
                }
                if let Some(ref mut cb) = clipboard {
                    cb.set_text(st.value.clone());
                }
                st.value.clear();
                st.cursor_byte = 0;
                changed = true;
            }
            KeyCode::KeyV if primary_mod => {
                if let Some(text) = clipboard.as_deref_mut().and_then(VutClipboard::get_text) {
                    if let Some(h) = history_opt.as_deref_mut() {
                        h.record(&st.value, st.cursor_byte, None);
                    }
                    st.insert_str(&text);
                    changed = true;
                }
            }
            KeyCode::KeyZ if primary_mod && shift => {
                if let Some(snap) = history_opt
                    .as_deref_mut()
                    .and_then(|h| h.redo(&st.value, st.cursor_byte, None))
                {
                    st.value = snap.value;
                    st.cursor_byte = snap_to_char_boundary(&st.value, snap.cursor_byte);
                    changed = true;
                }
            }
            KeyCode::KeyZ if primary_mod => {
                if let Some(snap) = history_opt
                    .as_deref_mut()
                    .and_then(|h| h.undo(&st.value, st.cursor_byte, None))
                {
                    st.value = snap.value;
                    st.cursor_byte = snap_to_char_boundary(&st.value, snap.cursor_byte);
                    changed = true;
                }
            }
            KeyCode::KeyY if primary_mod => {
                if let Some(snap) = history_opt
                    .as_deref_mut()
                    .and_then(|h| h.redo(&st.value, st.cursor_byte, None))
                {
                    st.value = snap.value;
                    st.cursor_byte = snap_to_char_boundary(&st.value, snap.cursor_byte);
                    changed = true;
                }
            }
            _ => {
                if !primary_mod
                    && let Some(ref txt) = ev.text
                    && !txt.chars().all(char::is_control)
                {
                    if let Some(h) = history_opt.as_deref_mut() {
                        h.record(&st.value, st.cursor_byte, None);
                    }
                    st.insert_str(txt);
                    changed = true;
                }
            }
        }
    }

    for ime in evs.ime_events.read() {
        match ime {
            Ime::Preedit { value, .. } => st.ime_preedit.clone_from(value),
            Ime::Commit { value, .. } => {
                if let Some(h) = history_opt.as_deref_mut() {
                    h.record(&st.value, st.cursor_byte, None);
                }
                st.ime_preedit.clear();
                st.insert_str(value);
                changed = true;
            }
            Ime::Disabled { .. } => st.ime_preedit.clear(),
            Ime::Enabled { .. } => {}
        }
    }

    if changed {
        a11y.value = Some(st.value.clone());
        if let Some(sig) = st.bind {
            commands.set_signal(sig, st.value.clone());
        }
    }
}

pub(crate) fn sync_text_area_visuals(
    areas: Query<'_, '_, (Entity, &TextAreaState), Changed<TextAreaState>>,
    mut texts: Query<'_, '_, (&TextAreaDisplayText, &mut Text, &mut ThemedStyle)>,
) {
    for (owner, st) in &areas {
        let is_empty = st.value.is_empty() && st.ime_preedit.is_empty();
        let next = if is_empty {
            st.placeholder.clone()
        } else {
            format!("{}{}", st.value, st.ime_preedit)
        };
        let ink = if is_empty {
            InkRole::OnSurfaceMuted
        } else {
            InkRole::OnSurface
        };
        let target_ink = Some(ink);
        for (marker, mut text, mut style) in &mut texts {
            if marker.owner == owner {
                if text.as_ref().0 != next {
                    text.0.clone_from(&next);
                }
                if style.as_ref().ink != target_ink {
                    style.ink = target_ink;
                }
            }
        }
    }
}

/// Message emitted whenever a [`SearchBar`] query updates or clears.
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct SearchBarChanged {
    /// Search bar entity.
    pub search_bar: Entity,
    /// Updated search query.
    pub query: String,
}

/// Live state for [`SearchBar`].
#[derive(Component, Debug, Clone)]
pub struct SearchBarState {
    /// Current query string.
    pub query: String,
    /// Placeholder prompt.
    pub placeholder: String,
    /// Optional bound `Signal<String>`.
    pub bind: Option<Entity>,
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct SearchBarDisplayText {
    pub owner: Entity,
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct SearchBarClearButton {
    pub owner: Entity,
}

/// Mobile & desktop search bar with leading search icon, live keyboard/IME query entry,
/// and animated trailing clear (`×`) button (`48 dp` touch ergonomics, `A11yRole::SearchBox`).
#[derive(Debug)]
pub struct SearchBar {
    /// Placeholder text (`"Search..."` default).
    pub placeholder: String,
    /// Initial query string.
    pub initial_query: String,
    /// Optional bound `Signal<String>`.
    pub bind: Option<Entity>,
    /// Style modifier.
    pub modifier: Modifier,
}

impl Default for SearchBar {
    fn default() -> Self {
        Self::new()
    }
}

impl SearchBar {
    /// Creates a new search bar.
    #[must_use]
    pub fn new() -> Self {
        Self {
            placeholder: "Search...".to_owned(),
            initial_query: String::new(),
            bind: None,
            modifier: Modifier::new(),
        }
    }

    /// Sets placeholder prompt text.
    #[must_use]
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.placeholder = text.into();
        self
    }

    /// Sets initial query text.
    #[must_use]
    pub fn initial_query(mut self, query: impl Into<String>) -> Self {
        self.initial_query = query.into();
        self
    }

    /// Binds to a `Signal<String>`.
    #[must_use]
    pub const fn bind(mut self, signal: Entity) -> Self {
        self.bind = Some(signal);
        self
    }
}

impl HasModifier for SearchBar {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_search_bar_press(
    trigger: On<'_, '_, PointerPress>,
    mut focus_mgr: Option<ResMut<'_, FocusManager>>,
    mut commands: Commands<'_, '_>,
) {
    if let Some(ref mut fm) = focus_mgr {
        set_focus(fm, &mut commands, trigger.entity);
    }
}

fn clear_search_bar(
    owner: Entity,
    bars: &mut Query<'_, '_, (&mut SearchBarState, &mut A11yNode)>,
    out: &mut MessageWriter<'_, SearchBarChanged>,
    commands: &mut Commands<'_, '_>,
) {
    if let Ok((mut st, mut a11y)) = bars.get_mut(owner)
        && !st.query.is_empty()
    {
        st.query.clear();
        a11y.value = Some(String::new());
        if let Some(sig) = st.bind {
            commands.set_signal(sig, String::new());
        }
        out.write(SearchBarChanged {
            search_bar: owner,
            query: String::new(),
        });
    }
}

fn on_search_clear_click(
    mut trigger: On<'_, '_, PointerClick>,
    arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
    btns: Query<'_, '_, &SearchBarClearButton>,
    mut bars: Query<'_, '_, (&mut SearchBarState, &mut A11yNode)>,
    mut out: MessageWriter<'_, SearchBarChanged>,
    mut commands: Commands<'_, '_>,
) {
    if crate::touch::should_suppress_touch_click(
        trigger.pointer.id,
        trigger.entity,
        arena.as_deref(),
    ) {
        return;
    }
    trigger.propagate(false);
    if let Ok(b) = btns.get(trigger.entity) {
        clear_search_bar(b.owner, &mut bars, &mut out, &mut commands);
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_search_clear_activate(
    trigger: On<'_, '_, FocusActivate>,
    btns: Query<'_, '_, &SearchBarClearButton>,
    mut bars: Query<'_, '_, (&mut SearchBarState, &mut A11yNode)>,
    mut out: MessageWriter<'_, SearchBarChanged>,
    mut commands: Commands<'_, '_>,
) {
    if let Ok(b) = btns.get(trigger.target) {
        clear_search_bar(b.owner, &mut bars, &mut out, &mut commands);
    }
}

fn spawn_search_clear_btn(row: &mut ChildSpawnerCommands<'_>, owner: Entity, is_empty: bool) {
    row.spawn((
        Button,
        Node {
            width: Val::Px(26.0),
            height: Val::Px(26.0),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            display: if is_empty {
                Display::None
            } else {
                Display::Flex
            },
            ..default()
        },
        TouchTargetMinimum {
            pointer_min: Vec2::splat(26.0),
            touch_min: Vec2::splat(MIN_TOUCH_TARGET_PX),
        },
        ThemedStyle {
            surface: Some(SurfaceRole::ContainerHigh),
            radius: Some(RadiusRole::Full),
            force_borderless: true,
            ..default()
        },
        SearchBarClearButton { owner },
        A11yNode::new(A11yRole::Button).label("Clear search"),
        next_auto_tab_index(),
    ))
    .with_children(|btn| {
        btn.spawn((
            Node {
                width: Val::Px(12.0),
                height: Val::Px(12.0),
                ..default()
            },
            VutIconSurface {
                glyph: Some(IconGlyph::Close),
                ink: InkRole::OnSurfaceMuted,
                color_override: None,
                stroke: 0.14,
                mirror_in_rtl: false,
                opacity: 1.0,
            },
            Pickable::IGNORE,
        ));
    })
    .observe(on_search_clear_click)
    .observe(on_search_clear_activate);
}

impl Widget for SearchBar {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let is_empty = self.initial_query.is_empty();
        let display = if is_empty {
            self.placeholder.clone()
        } else {
            self.initial_query.clone()
        };
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Row,
                width: Val::Percent(100.0),
                min_height: Val::Px(42.0),
                padding: UiRect::axes(Val::Px(12.0), Val::Px(6.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                column_gap: Val::Px(8.0),
                ..default()
            },
            TouchTargetMinimum {
                pointer_min: Vec2::new(140.0, 42.0),
                touch_min: Vec2::new(140.0, MIN_TOUCH_TARGET_PX),
            },
            Interaction::None,
            ThemedStyle {
                surface: Some(SurfaceRole::Sunken),
                border: Some(BorderRole::OutlineSubtle),
                radius: Some(RadiusRole::Full),
                ..default()
            },
            SearchBarState {
                query: self.initial_query.clone(),
                placeholder: self.placeholder.clone(),
                bind: self.bind,
            },
            A11yNode::new(A11yRole::SearchBox)
                .label(self.placeholder)
                .value(self.initial_query),
            next_auto_tab_index(),
        ));
        self.modifier.apply(&mut cmd);
        let owner = cmd.id();

        cmd.with_children(|row| {
            row.spawn(Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(8.0),
                flex_grow: 1.0,
                ..default()
            })
            .with_children(|lead| {
                lead.spawn((
                    Node {
                        width: Val::Px(16.0),
                        height: Val::Px(16.0),
                        flex_shrink: 0.0,
                        ..default()
                    },
                    VutIconSurface {
                        glyph: Some(IconGlyph::Search),
                        ink: InkRole::OnSurfaceMuted,
                        color_override: None,
                        stroke: 0.13,
                        mirror_in_rtl: false,
                        opacity: 1.0,
                    },
                    Pickable::IGNORE,
                ));
                lead.spawn((
                    Text::new(display),
                    ThemedStyle::text(
                        TextRole::BodySm,
                        if is_empty {
                            InkRole::OnSurfaceMuted
                        } else {
                            InkRole::OnSurface
                        },
                    ),
                    SearchBarDisplayText { owner },
                    Pickable::IGNORE,
                ));
            });

            spawn_search_clear_btn(row, owner, is_empty);
        });

        cmd.observe(on_search_bar_press);
        owner
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub(crate) fn handle_search_bar_input(
    mut key_events: MessageReader<'_, '_, KeyboardInput>,
    focus_mgr: Res<'_, FocusManager>,
    mut bars: Query<'_, '_, (&mut SearchBarState, &mut A11yNode)>,
    mut out: MessageWriter<'_, SearchBarChanged>,
    mut commands: Commands<'_, '_>,
) {
    let Some(focused) = focus_mgr.focused_entity else {
        key_events.clear();
        return;
    };
    let Ok((mut st, mut a11y)) = bars.get_mut(focused) else {
        key_events.clear();
        return;
    };
    let mut changed = false;
    for ev in key_events.read() {
        if ev.state != ButtonState::Pressed {
            continue;
        }
        match ev.key_code {
            KeyCode::Backspace => {
                if st.query.pop().is_some() {
                    changed = true;
                }
            }
            KeyCode::Escape => {
                if !st.query.is_empty() {
                    st.query.clear();
                    changed = true;
                }
            }
            _ => {
                if let Some(ref txt) = ev.text {
                    for c in txt.chars().filter(|c| !c.is_control()) {
                        st.query.push(c);
                        changed = true;
                    }
                }
            }
        }
    }
    if changed {
        a11y.value = Some(st.query.clone());
        if let Some(sig) = st.bind {
            commands.set_signal(sig, st.query.clone());
        }
        out.write(SearchBarChanged {
            search_bar: focused,
            query: st.query.clone(),
        });
    }
}

pub(crate) fn sync_search_bar_visuals(
    bars: Query<'_, '_, (Entity, &SearchBarState), Changed<SearchBarState>>,
    mut texts: Query<'_, '_, (&SearchBarDisplayText, &mut Text, &mut ThemedStyle)>,
    mut clears: Query<'_, '_, (&SearchBarClearButton, &mut Node)>,
) {
    for (owner, st) in &bars {
        let is_empty = st.query.is_empty();
        let next = if is_empty {
            st.placeholder.clone()
        } else {
            st.query.clone()
        };
        let ink = if is_empty {
            InkRole::OnSurfaceMuted
        } else {
            InkRole::OnSurface
        };
        let target_ink = Some(ink);
        for (m, mut t, mut style) in &mut texts {
            if m.owner == owner {
                if t.as_ref().0 != next {
                    t.0.clone_from(&next);
                }
                if style.as_ref().ink != target_ink {
                    style.ink = target_ink;
                }
            }
        }
        let target_disp = if is_empty {
            Display::None
        } else {
            Display::Flex
        };
        for (btn, mut node) in &mut clears {
            if btn.owner == owner && node.as_ref().display != target_disp {
                node.display = target_disp;
            }
        }
    }
}

/// Message emitted whenever a [`Stepper`] numeric value changes.
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct StepperChanged {
    /// Stepper entity.
    pub stepper: Entity,
    /// Updated clamped numeric value.
    pub value: f32,
}

/// Live state for [`Stepper`] / numeric spin button (`- [42] +`).
#[derive(Component, Debug, Clone, Copy)]
pub struct StepperState {
    /// Current value.
    pub value: f32,
    /// Minimum bound.
    pub min: f32,
    /// Maximum bound.
    pub max: f32,
    /// Step increment per click or arrow press.
    pub step: f32,
    /// Decimal display precision (`0` for integers).
    pub decimals: u8,
    /// Optional bound `Signal<f32>`.
    pub bind: Option<Entity>,
}

impl StepperState {
    /// Applies `steps` increments clamped to `[min, max]`; returns `true` if value changed.
    pub fn apply_delta(&mut self, steps: f32) -> bool {
        let next = (self.value + self.step * steps).clamp(self.min, self.max);
        if (next - self.value).abs() > 1e-5 {
            self.value = next;
            true
        } else {
            false
        }
    }

    /// Formats the current numeric value cleanly.
    #[must_use]
    pub fn format_value(self) -> String {
        format!("{:.*}", usize::from(self.decimals), self.value)
    }
}

#[derive(Component, Debug, Clone, Copy)]
struct StepperButton {
    stepper: Entity,
    delta: f32,
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct StepperValueText {
    pub stepper: Entity,
}

/// Accessible numeric stepper (`- [value] +`, `A11yRole::SpinButton`, `48 dp` buttons).
#[derive(Debug)]
pub struct Stepper {
    /// Accessible label.
    pub label: String,
    /// Initial value.
    pub initial: f32,
    /// Minimum value.
    pub min: f32,
    /// Maximum value.
    pub max: f32,
    /// Step increment.
    pub step: f32,
    /// Decimal digits to show (`0` default).
    pub decimals: u8,
    /// Optional bound `Signal<f32>`.
    pub bind: Option<Entity>,
    /// Style modifier.
    pub modifier: Modifier,
}

impl Stepper {
    /// Creates a new numeric stepper (`min..=max`, `step`, `initial`).
    #[must_use]
    pub fn new(label: impl Into<String>, min: f32, max: f32, initial: f32) -> Self {
        let lo = min.min(max);
        let hi = max.max(min);
        Self {
            label: label.into(),
            initial: initial.clamp(lo, hi),
            min: lo,
            max: hi,
            step: 1.0,
            decimals: 0,
            bind: None,
            modifier: Modifier::new(),
        }
    }

    /// Sets step increment.
    #[must_use]
    pub const fn step(mut self, step: f32) -> Self {
        self.step = step.abs().max(1e-4);
        self
    }

    /// Sets display decimal places.
    #[must_use]
    pub const fn decimals(mut self, decimals: u8) -> Self {
        self.decimals = decimals;
        self
    }

    /// Binds to a `Signal<f32>`.
    #[must_use]
    pub const fn bind(mut self, signal: Entity) -> Self {
        self.bind = Some(signal);
        self
    }
}

impl HasModifier for Stepper {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

fn step_stepper(
    stepper_id: Entity,
    delta: f32,
    steppers: &mut Query<'_, '_, (&mut StepperState, &mut A11yNode)>,
    out: &mut MessageWriter<'_, StepperChanged>,
    commands: &mut Commands<'_, '_>,
) {
    if let Ok((mut st, mut a11y)) = steppers.get_mut(stepper_id)
        && st.apply_delta(delta)
    {
        a11y.value_now = Some(st.value);
        a11y.value = Some(st.format_value());
        if let Some(sig) = st.bind {
            commands.set_signal(sig, st.value);
        }
        out.write(StepperChanged {
            stepper: stepper_id,
            value: st.value,
        });
    }
}

fn on_stepper_btn_click(
    mut trigger: On<'_, '_, PointerClick>,
    arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
    btns: Query<'_, '_, &StepperButton>,
    mut steppers: Query<'_, '_, (&mut StepperState, &mut A11yNode)>,
    focus_mgr: Option<ResMut<'_, FocusManager>>,
    mut out: MessageWriter<'_, StepperChanged>,
    mut commands: Commands<'_, '_>,
) {
    if crate::touch::should_suppress_touch_click(
        trigger.pointer.id,
        trigger.entity,
        arena.as_deref(),
    ) {
        return;
    }
    trigger.propagate(false);
    if let Ok(b) = btns.get(trigger.entity) {
        if let Some(mut fm) = focus_mgr {
            crate::focus::set_focus_from_pointer(&mut fm, &mut commands, b.stepper);
        }
        step_stepper(b.stepper, b.delta, &mut steppers, &mut out, &mut commands);
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_stepper_btn_activate(
    trigger: On<'_, '_, FocusActivate>,
    btns: Query<'_, '_, &StepperButton>,
    mut steppers: Query<'_, '_, (&mut StepperState, &mut A11yNode)>,
    mut out: MessageWriter<'_, StepperChanged>,
    mut commands: Commands<'_, '_>,
) {
    if let Ok(b) = btns.get(trigger.target) {
        step_stepper(b.stepper, b.delta, &mut steppers, &mut out, &mut commands);
    }
}

impl Widget for Stepper {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let state = StepperState {
            value: self.initial,
            min: self.min,
            max: self.max,
            step: self.step,
            decimals: self.decimals,
            bind: self.bind,
        };
        let initial_txt = state.format_value();
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(6.0),
                padding: UiRect::all(Val::Px(3.0)),
                ..default()
            },
            ThemedStyle {
                surface: Some(SurfaceRole::Container),
                border: Some(BorderRole::OutlineSubtle),
                radius: Some(RadiusRole::Full),
                ..default()
            },
            state,
            A11yNode::new(A11yRole::SpinButton)
                .label(self.label)
                .value(initial_txt.clone())
                .range(self.min, self.max, self.initial),
            next_auto_tab_index(),
        ));
        self.modifier.apply(&mut cmd);
        let stepper_id = cmd.id();

        cmd.with_children(|row| {
            spawn_stepper_btn(row, stepper_id, -1.0, "-", "Decrease");
            row.spawn((
                Node {
                    min_width: Val::Px(44.0),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                Pickable::IGNORE,
            ))
            .with_children(|val_box| {
                val_box.spawn((
                    Text::new(initial_txt),
                    ThemedStyle::text(TextRole::Numeric, InkRole::OnSurface),
                    StepperValueText {
                        stepper: stepper_id,
                    },
                    Pickable::IGNORE,
                ));
            });
            spawn_stepper_btn(row, stepper_id, 1.0, "+", "Increase");
        });

        stepper_id
    }
}

fn spawn_stepper_btn(
    row: &mut ChildSpawnerCommands<'_>,
    stepper: Entity,
    delta: f32,
    glyph: &'static str,
    label: &'static str,
) {
    row.spawn((
        Button,
        Node {
            width: Val::Px(32.0),
            height: Val::Px(32.0),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        },
        TouchTargetMinimum {
            pointer_min: Vec2::splat(32.0),
            touch_min: Vec2::splat(MIN_TOUCH_TARGET_PX),
        },
        Interaction::None,
        ThemedStyle {
            surface: Some(SurfaceRole::ContainerHigh),
            radius: Some(RadiusRole::Full),
            interactive_state_layer: true,
            force_borderless: true,
            ..default()
        },
        StepperButton { stepper, delta },
        A11yNode::new(A11yRole::Button).label(label),
        next_auto_tab_index(),
    ))
    .with_children(|b| {
        b.spawn((
            Text::new(glyph),
            ThemedStyle::text(TextRole::Label, InkRole::OnSurface),
            Pickable::IGNORE,
        ));
    })
    .observe(on_stepper_btn_click)
    .observe(on_stepper_btn_activate);
}

pub(crate) fn handle_stepper_focus_steps(
    mut steps: MessageReader<'_, '_, FocusStepValue>,
    mut steppers: Query<'_, '_, (&mut StepperState, &mut A11yNode)>,
    mut out: MessageWriter<'_, StepperChanged>,
    mut commands: Commands<'_, '_>,
) {
    for ev in steps.read() {
        step_stepper(ev.target, ev.delta, &mut steppers, &mut out, &mut commands);
    }
}

pub(crate) fn sync_stepper_visuals(
    steppers: Query<'_, '_, (Entity, &StepperState), Changed<StepperState>>,
    mut texts: Query<'_, '_, (&StepperValueText, &mut Text)>,
) {
    for (id, st) in &steppers {
        let formatted = st.format_value();
        for (m, mut t) in &mut texts {
            if m.stepper == id && **t != formatted {
                (**t).clone_from(&formatted);
            }
        }
    }
}
