pub mod history;
pub mod interaction;
mod keyboard_and_ime;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*, text::TextLayout};
pub use history::{
    MAX_TEXT_HISTORY_ENTRIES, TextEditHistory, TextInputClickTracker, TextSnapshot,
    next_word_boundary, prev_word_boundary, word_range_at,
};
pub use interaction::{
    PASSWORD_HIDE_LABEL, PASSWORD_SHOW_LABEL, TextInputPasswordToggle, TextInputSelectionMarker,
    VutClipboard, byte_index_from_local_x, compose_rendered_display_text,
    cursor_display_byte_index, cursor_display_char_count, pixel_x_for_byte_index,
    sync_text_input_a11y, sync_text_input_selection_highlight,
};
pub use keyboard_and_ime::{
    TextInputChildQueries, extract_keyboard_input_text, handle_text_input, handle_text_input_ime,
    update_text_input_cursor,
};

use crate::{
    Interaction,
    environment::VutEnvironment,
    focus::{FocusManager, TabIndex},
    signals::{OnChange, SignalCommandsExt},
    style::{HasModifier, Modifier},
    widget::Widget,
};

// Validation

/// Basic input validation modes for [`TextInput`].
#[derive(Debug, Clone, Copy)]
pub enum InputValidation {
    /// Accept any character.
    None,
    /// Optional leading `'-'`, digits, and at most one decimal point.
    Numeric,
    /// Optional leading `'-'` and digits (`0-9`).
    Integer,
    /// Only ASCII letters.
    Alpha,
    /// Only ASCII letters and digits.
    Alphanumeric,
    /// Limit the total length of the value.
    MaxLength(usize),
    /// Custom validation hook function.
    Custom(fn(&str) -> bool),
}

impl InputValidation {
    /// Returns `true` if `candidate` is acceptable under this validation rule.
    #[must_use]
    pub fn accepts(&self, candidate: &str) -> bool {
        match self {
            Self::None => true,
            Self::Numeric => {
                let rest = candidate.strip_prefix('-').unwrap_or(candidate);
                let mut seen_dot = false;
                for ch in rest.chars() {
                    if ch == '.' {
                        if seen_dot {
                            return false;
                        }
                        seen_dot = true;
                    } else if !ch.is_ascii_digit() {
                        return false;
                    }
                }
                true
            }
            Self::Integer => candidate
                .strip_prefix('-')
                .unwrap_or(candidate)
                .chars()
                .all(|c| c.is_ascii_digit()),
            Self::Alpha => candidate.chars().all(|c| c.is_ascii_alphabetic()),
            Self::Alphanumeric => candidate.chars().all(|c| c.is_ascii_alphanumeric()),
            Self::MaxLength(max) => candidate.len() <= *max,
            Self::Custom(f) => f(candidate),
        }
    }
}

impl PartialEq for InputValidation {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::None, Self::None)
            | (Self::Numeric, Self::Numeric)
            | (Self::Integer, Self::Integer)
            | (Self::Alpha, Self::Alpha)
            | (Self::Alphanumeric, Self::Alphanumeric) => true,
            (Self::MaxLength(a), Self::MaxLength(b)) => a == b,
            (Self::Custom(a), Self::Custom(b)) => (*a as usize) == (*b as usize),
            _ => false,
        }
    }
}
impl Eq for InputValidation {}

// State & markers

/// State for a text input widget.
#[derive(Component, Debug)]
pub struct TextInputState {
    /// The current string value of the input.
    pub value: String,
    /// The placeholder text displayed when the value is empty.
    pub placeholder: String,
    /// Optional character used to mask password input.
    pub password_mask: Option<char>,
    /// The current cursor position as a byte index.
    pub cursor_byte_index: usize,
    /// The current selection end position as a byte index, if text is selected.
    pub selection_byte_index: Option<usize>,
    /// Timer for blinking the cursor.
    pub blink_timer: Timer,
    /// Whether the cursor is currently visible (for blinking).
    pub show_cursor: bool,
    /// Validation rule applied to input changes.
    pub validation: InputValidation,
    /// Optional entity to bind the value to via signals.
    pub bind: Option<Entity>,
    /// Active IME preedit composition string (CJK, mobile predictive swipe keyboards, dead keys).
    pub ime_preedit: String,
}

/// Returns `true` when keyboard focus currently resides on any [`TextInputState`] entity.
///
/// Game and application shortcut systems can call this helper to suppress single-key bindings
/// (such as `WASD` locomotion or modal hotkeys) while the user types text.
#[must_use]
pub fn is_any_text_input_focused(
    focus_manager: Option<&FocusManager>,
    text_inputs: &Query<'_, '_, (), With<TextInputState>>,
) -> bool {
    focus_manager
        .and_then(|fm| fm.focused_entity)
        .is_some_and(|entity| text_inputs.contains(entity))
}

/// Snaps a byte index down to the nearest valid UTF-8 character boundary within `s`.
#[must_use]
pub fn snap_to_char_boundary(s: &str, idx: usize) -> usize {
    let mut clamped = idx.min(s.len());
    while clamped > 0 && !s.is_char_boundary(clamped) {
        clamped -= 1;
    }
    clamped
}

impl TextInputState {
    fn clamp_cursor_and_selection(&mut self) {
        self.cursor_byte_index = snap_to_char_boundary(&self.value, self.cursor_byte_index);
        if let Some(sel) = self.selection_byte_index {
            let snapped = snap_to_char_boundary(&self.value, sel);
            self.selection_byte_index = (snapped != self.cursor_byte_index).then_some(snapped);
        }
    }

    fn delete_selection(&mut self) -> bool {
        self.clamp_cursor_and_selection();
        if let Some(sel) = self.selection_byte_index {
            let start = self.cursor_byte_index.min(sel);
            let end = self.cursor_byte_index.max(sel);
            if start < end {
                self.value.drain(start..end);
                self.cursor_byte_index = start;
                self.selection_byte_index = None;
                return true;
            }
        }
        self.selection_byte_index = None;
        false
    }

    /// Formats the visible text value (applying password masking when configured).
    #[must_use]
    pub fn display_value(&self) -> String {
        if let Some(mask) = self.password_mask {
            mask.to_string().repeat(self.value.chars().count())
        } else {
            self.value.clone()
        }
    }
}

impl Default for TextInputState {
    fn default() -> Self {
        Self {
            value: String::new(),
            placeholder: String::new(),
            password_mask: None,
            cursor_byte_index: 0,
            selection_byte_index: None,
            blink_timer: Timer::from_seconds(1.0, TimerMode::Repeating),
            show_cursor: true,
            validation: InputValidation::None,
            bind: None,
            ime_preedit: String::new(),
        }
    }
}

/// Marker component for the text span displaying the value.
#[derive(Component, Debug)]
pub struct TextInputTextMarker;

/// Marker component for the visual cursor.
#[derive(Component, Debug)]
pub struct TextInputCursorMarker;

/// Marker component for the placeholder text span.
#[derive(Component, Debug)]
pub struct TextInputPlaceholderMarker;

// Widget definition

/// A text input widget.
#[derive(Debug)]
pub struct TextInput {
    /// Placeholder text displayed when the input is empty.
    pub placeholder: String,
    /// Initial value of the input.
    pub initial_value: String,
    /// Validation rule applied to input changes.
    pub validation: InputValidation,
    /// Optional character used to mask password input.
    pub password_mask: Option<char>,
    /// When `true` and `password_mask` is set, renders a `48 dp` show/hide visibility toggle button.
    pub show_password_toggle: bool,
    /// Optional entity to bind the value to via signals.
    pub bind: Option<Entity>,
    /// Optional key for persisting the state.
    pub state_key: Option<String>,
    /// Style modifier for the text input.
    pub modifier: Modifier,
}

impl Default for TextInput {
    fn default() -> Self {
        Self::new()
    }
}

impl TextInput {
    /// Creates a new `TextInput` with default settings.
    #[must_use]
    pub fn new() -> Self {
        Self {
            placeholder: "Type here...".into(),
            initial_value: String::new(),
            validation: InputValidation::None,
            password_mask: None,
            show_password_toggle: false,
            bind: None,
            state_key: None,
            modifier: Modifier::new()
                .width(Val::Percent(100.0))
                .padding(UiRect::axes(Val::Px(10.0), Val::Px(6.0)))
                .align_center()
                .a11y_role(crate::accessibility::A11yRole::TextField)
                .a11y_label("Type here..."),
        }
    }

    /// Sets the placeholder text.
    #[must_use]
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        let text: String = placeholder.into();
        self.placeholder.clone_from(&text);
        self.modifier = self.modifier.a11y_label(text);
        self
    }

    /// Sets the initial value.
    #[must_use]
    pub fn initial_value(mut self, value: impl Into<String>) -> Self {
        self.initial_value = value.into();
        self
    }

    /// Sets the validation rule.
    #[must_use]
    pub const fn validation(mut self, v: InputValidation) -> Self {
        self.validation = v;
        self
    }

    /// Sets the password mask character.
    #[must_use]
    pub const fn password_mask(mut self, mask: char) -> Self {
        self.password_mask = Some(mask);
        self
    }

    /// Enables a show/hide toggle button for password-masked inputs.
    #[must_use]
    pub const fn password_toggle(mut self, enabled: bool) -> Self {
        self.show_password_toggle = enabled;
        if enabled && self.password_mask.is_none() {
            self.password_mask = Some('*');
        }
        self
    }

    /// Binds the value to a signal.
    #[must_use]
    pub const fn bind(mut self, signal_entity: Entity) -> Self {
        self.bind = Some(signal_entity);
        self
    }

    /// Sets the state key for persistence.
    #[must_use]
    pub fn state_key(mut self, key: impl Into<String>) -> Self {
        self.state_key = Some(key.into());
        self
    }
}

impl HasModifier for TextInput {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

pub(super) fn sync_text_input_children(
    state: &TextInputState,
    children: &Children,
    text_query: &mut Query<'_, '_, &mut Text, With<TextInputTextMarker>>,
    placeholder_query: &mut Query<'_, '_, &mut Visibility, With<TextInputPlaceholderMarker>>,
) {
    let display = interaction::compose_rendered_display_text(state);
    let placeholder_vis = if state.value.is_empty() && state.ime_preedit.is_empty() {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    for child in children {
        if let Ok(mut text) = text_query.get_mut(*child) {
            (**text).clone_from(&display);
        }
        if let Ok(mut vis) = placeholder_query.get_mut(*child) {
            *vis = placeholder_vis;
        }
    }
}

fn attach_text_input_observers(
    cmd: &mut EntityCommands<'_>,
    widget_entity: Entity,
    bind_signal: Option<Entity>,
    state_key: Option<String>,
) {
    if let Some(key) = state_key {
        cmd.insert(crate::persistence::StateKey(key.clone()));
        cmd.observe(
            move |trigger: On<'_, '_, crate::persistence::PushStateKey>,
                  mut query: Query<'_, '_, (&mut TextInputState, &Children)>,
                  mut text_query: Query<'_, '_, &mut Text, With<TextInputTextMarker>>,
                  mut placeholder_query: Query<
                '_,
                '_,
                &mut Visibility,
                With<TextInputPlaceholderMarker>,
            >,
                  mut commands: Commands<'_, '_>| {
                if trigger.key != key {
                    return;
                }
                if let Ok((mut state, children)) = query.get_mut(widget_entity)
                    && let crate::persistence::SerializedValue::String(ref v) = trigger.value
                {
                    state.value.clone_from(v);
                    state.ime_preedit.clear();
                    state.cursor_byte_index = state.value.len();
                    state.selection_byte_index = None;
                    sync_text_input_children(
                        &state,
                        children,
                        &mut text_query,
                        &mut placeholder_query,
                    );
                    if let Some(sig) = bind_signal {
                        commands.set_signal(sig, state.value.clone());
                    }
                }
            },
        );
    }

    if let Some(sig) = bind_signal {
        attach_text_input_signal_observer(cmd, widget_entity, sig);
    }
}

fn attach_text_input_signal_observer(
    cmd: &mut EntityCommands<'_>,
    widget_entity: Entity,
    bind_signal: Entity,
) {
    cmd.commands().observe_signal_scoped(
        bind_signal,
        widget_entity,
        move |trigger: On<'_, '_, OnChange<String>>,
              mut query: Query<'_, '_, (&mut TextInputState, &Children)>,
              mut text_query: Query<'_, '_, &mut Text, With<TextInputTextMarker>>,
              mut placeholder_query: Query<
            '_,
            '_,
            &mut Visibility,
            With<TextInputPlaceholderMarker>,
        >| {
            if let Ok((mut state, children)) = query.get_mut(widget_entity) {
                state.value.clone_from(&trigger.new_value);
                state.cursor_byte_index =
                    snap_to_char_boundary(&state.value, state.cursor_byte_index);
                state.selection_byte_index = None;
                sync_text_input_children(&state, children, &mut text_query, &mut placeholder_query);
            }
        },
    );
}

fn spawn_text_input_children(
    p: &mut ChildSpawnerCommands<'_>,
    initial_value: &str,
    placeholder: &str,
    password_mask: Option<char>,
) {
    let show_placeholder = initial_value.is_empty();
    let display_text = if show_placeholder {
        String::new()
    } else if let Some(mask) = password_mask {
        mask.to_string().repeat(initial_value.chars().count())
    } else {
        initial_value.to_owned()
    };

    p.spawn((
        Text::new(display_text),
        TextFont {
            font_size: FontSize::Px(13.0),
            ..default()
        },
        TextLayout::no_wrap(),
        TextColor(Color::WHITE),
        crate::theme::ThemedColor::TextOnSurface,
        TextInputTextMarker,
        Pickable::IGNORE,
        bevy::ui::FocusPolicy::Pass,
    ));

    p.spawn((
        Text::new(placeholder.to_owned()),
        TextFont {
            font_size: FontSize::Px(13.0),
            ..default()
        },
        TextLayout::no_wrap(),
        TextColor(Color::srgba(1.0, 1.0, 1.0, 0.4)),
        crate::theme::ThemedColor::TextOnSurfaceVariant,
        TextInputPlaceholderMarker,
        Pickable::IGNORE,
        bevy::ui::FocusPolicy::Pass,
        if show_placeholder {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        },
    ));

    // Selection highlight rect (visual) — hidden until a non-empty selection range is active
    p.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(10.0),
            width: Val::Px(0.0),
            height: Val::Percent(76.0),
            display: Display::None,
            border_radius: BorderRadius::all(Val::Px(2.0)),
            ..default()
        },
        BackgroundColor(Color::srgba(0.25, 0.56, 0.96, 0.34)),
        TextInputSelectionMarker,
        Pickable::IGNORE,
    ));

    // Cursor node (visual) — hidden until this input receives focus
    p.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(5.0),
            width: Val::Px(2.0),
            height: Val::Percent(100.0),
            display: Display::None,
            ..default()
        },
        BackgroundColor(Color::WHITE),
        TextInputCursorMarker,
        Pickable::IGNORE,
    ));
}

fn spawn_password_toggle_button(
    p: &mut ChildSpawnerCommands<'_>,
    widget_entity: Entity,
    mask: char,
) {
    p.spawn((
        crate::Button,
        Node {
            position_type: PositionType::Absolute,
            right: Val::Px(4.0),
            min_width: Val::Px(28.0),
            min_height: Val::Px(28.0),
            padding: UiRect::axes(Val::Px(6.0), Val::Px(2.0)),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        },
        crate::touch::TouchTargetMinimum {
            pointer_min: Vec2::new(28.0, 28.0),
            touch_min: Vec2::splat(vut_core::MIN_TOUCH_TARGET_PX),
        },
        crate::theme::ThemedStyle {
            surface: Some(crate::theme::SurfaceRole::ContainerHigh),
            radius: Some(crate::theme::RadiusRole::Sm),
            force_borderless: true,
            ..default()
        },
        TextInputPasswordToggle {
            input: widget_entity,
            mask,
        },
        crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::ToggleButton)
            .label("Toggle password visibility")
            .toggled(vut_core::A11yToggled::False),
        crate::focus::next_auto_tab_index(),
    ))
    .with_children(|btn| {
        btn.spawn((
            Text::new(PASSWORD_SHOW_LABEL),
            TextFont {
                font_size: FontSize::Px(10.0),
                ..default()
            },
            crate::theme::ThemedStyle::text(
                vut_core::TextRole::Caption,
                crate::theme::InkRole::OnSurface,
            ),
            Pickable::IGNORE,
        ));
    })
    .observe(interaction::on_password_toggle_click);
}

impl Widget for TextInput {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let bind_signal = self.bind;
        let show_password_toggle = self.show_password_toggle;
        let password_mask = self.password_mask;

        let mut cmd = parent.spawn((
            Node {
                width: Val::Percent(100.0),
                min_height: Val::Px(36.0),
                align_items: AlignItems::Center,
                overflow: Overflow::clip(),
                padding: UiRect::axes(Val::Px(10.0), Val::Px(6.0)),
                border_radius: BorderRadius::all(Val::Px(6.0)),
                ..default()
            },
            crate::touch::TouchTargetMinimum {
                pointer_min: Vec2::new(120.0, 36.0),
                touch_min: Vec2::new(120.0, vut_core::MIN_TOUCH_TARGET_PX),
            },
            Interaction::default(),
            bevy::ui::RelativeCursorPosition::default(),
            TextInputState {
                value: self.initial_value.clone(),
                placeholder: self.placeholder.clone(),
                password_mask,
                cursor_byte_index: self.initial_value.len(),
                validation: self.validation,
                bind: bind_signal,
                ..default()
            },
            TabIndex(0),
            TextEditHistory::new(),
            TextInputClickTracker::default(),
            crate::theme::ThemedColor::BackgroundSurface,
            BackgroundColor(crate::theme::ThemeTokens::default().surface),
        ));

        let final_modifier = self.modifier.clone();
        final_modifier.apply(&mut cmd);

        let widget_entity = cmd.id();
        cmd.with_children(|p| {
            spawn_text_input_children(p, &self.initial_value, &self.placeholder, password_mask);
            if show_password_toggle && let Some(mask) = password_mask {
                spawn_password_toggle_button(p, widget_entity, mask);
            }
        });
        attach_text_input_observers(&mut cmd, widget_entity, bind_signal, self.state_key);
        cmd.observe(interaction::on_text_input_pointer_press);
        cmd.observe(interaction::on_text_input_pointer_drag);

        widget_entity
    }
}

// Systems

pub(super) fn paste_clipboard_into_text_input(
    state: &mut TextInputState,
    clipboard: Option<&mut VutClipboard>,
) -> bool {
    let Some(text) = clipboard.and_then(VutClipboard::get_text) else {
        return false;
    };
    let mut value_changed = false;
    state.delete_selection();
    for c in text.chars() {
        if c.is_control() {
            continue;
        }
        let mut candidate = state.value.clone();
        candidate.insert(state.cursor_byte_index, c);
        if state.validation.accepts(&candidate) {
            state.value = candidate;
            state.cursor_byte_index += c.len_utf8();
            value_changed = true;
        }
    }
    value_changed
}

pub(super) const fn update_selection_for_motion(state: &mut TextInputState, shift_held: bool) {
    if shift_held && state.selection_byte_index.is_none() {
        state.selection_byte_index = Some(state.cursor_byte_index);
    } else if !shift_held {
        state.selection_byte_index = None;
    }
}

#[cfg(test)]
mod tests {
    use core::time::Duration;

    use bevy::input::{
        ButtonState,
        keyboard::{Key, KeyboardInput},
    };

    use super::*;

    #[test]
    fn snap_to_char_boundary_handles_multibyte_utf8() {
        let s = "aé🎵b";
        // 'a' = [0..1], 'é' = [1..3], '🎵' = [3..7], 'b' = [7..8]
        assert_eq!(snap_to_char_boundary(s, 0), 0);
        assert_eq!(snap_to_char_boundary(s, 2), 1);
        assert_eq!(snap_to_char_boundary(s, 5), 3);
        assert_eq!(snap_to_char_boundary(s, 99), s.len());
    }

    #[test]
    fn backspace_and_delete_work_when_winit_sets_control_text_and_multibyte_cursor_is_safe() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<FocusManager>()
            .add_message::<KeyboardInput>()
            .add_systems(Update, handle_text_input);

        let text_child = app
            .world_mut()
            .spawn((Text::new("aé🎵"), TextInputTextMarker))
            .id();
        let input_entity = app
            .world_mut()
            .spawn(TextInputState {
                value: "aé🎵".to_owned(),
                // Deliberately mid-codepoint inside '🎵' (byte 5 of [3..7]) to verify snap safety.
                cursor_byte_index: 5,
                ..default()
            })
            .add_child(text_child)
            .id();
        app.world_mut()
            .resource_mut::<FocusManager>()
            .focused_entity = Some(input_entity);

        // Backspace with winit-populated control text "\u{0008}" should delete 'é' cleanly.
        let id1 = app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::Backspace,
            logical_key: Key::Backspace,
            text: Some("\u{0008}".into()),
            state: ButtonState::Pressed,
            window: Entity::PLACEHOLDER,
            repeat: false,
        });
        assert!(id1.is_some());
        app.update();
        let state = app.world().get::<TextInputState>(input_entity).unwrap();
        assert_eq!(state.value, "a🎵");
        assert_eq!(state.cursor_byte_index, 1);

        // Delete with winit-populated control text "\u{007f}" should delete '🎵' cleanly.
        let id2 = app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::Delete,
            logical_key: Key::Delete,
            text: Some("\u{007f}".into()),
            state: ButtonState::Pressed,
            window: Entity::PLACEHOLDER,
            repeat: false,
        });
        assert!(id2.is_some());
        app.update();
        let state = app.world().get::<TextInputState>(input_entity).unwrap();
        assert_eq!(state.value, "a");
        assert_eq!(state.cursor_byte_index, 1);
    }

    #[test]
    fn unfocused_text_input_cursor_does_not_churn_node_layout() {
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<FocusManager>()
            .add_systems(Update, update_text_input_cursor);

        let cursor = app
            .world_mut()
            .spawn((
                Node {
                    display: Display::None,
                    ..default()
                },
                BackgroundColor(Color::WHITE),
                TextInputCursorMarker,
            ))
            .id();
        app.world_mut()
            .spawn(TextInputState::default())
            .add_child(cursor);

        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(16));
        app.world_mut().clear_trackers();
        app.world_mut().run_schedule(Update);

        let cursor_node = app.world().entity(cursor).get_ref::<Node>().unwrap();
        assert!(
            !cursor_node.is_changed(),
            "Unfocused cursor already at Display::None must not mark Node as Changed"
        );
    }

    #[test]
    fn filtered_insert_preserves_selection_on_reject_and_accepts_valid_chars() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<FocusManager>()
            .add_message::<KeyboardInput>()
            .add_systems(Update, handle_text_input);

        let text_child = app
            .world_mut()
            .spawn((Text::new("42"), TextInputTextMarker))
            .id();
        let input_entity = app
            .world_mut()
            .spawn((
                TextInputState {
                    value: "42".to_owned(),
                    cursor_byte_index: 2,
                    selection_byte_index: Some(0),
                    validation: InputValidation::Integer,
                    ..default()
                },
                TextEditHistory::default(),
            ))
            .add_child(text_child)
            .id();
        app.world_mut()
            .resource_mut::<FocusManager>()
            .focused_entity = Some(input_entity);

        // Invalid character must not erase the selected value.
        assert!(
            app.world_mut()
                .write_message(KeyboardInput {
                    key_code: KeyCode::KeyA,
                    logical_key: Key::Character("a".into()),
                    text: Some("a".into()),
                    state: ButtonState::Pressed,
                    window: Entity::PLACEHOLDER,
                    repeat: false,
                })
                .is_some()
        );
        app.update();
        let state = app.world().get::<TextInputState>(input_entity).unwrap();
        assert_eq!(state.value, "42");
        assert_eq!(state.selection_byte_index, Some(0));

        // Mixed paste replaces selection with accepted digits only.
        assert!(
            app.world_mut()
                .write_message(KeyboardInput {
                    key_code: KeyCode::Digit1,
                    logical_key: Key::Character("x1y2z3".into()),
                    text: Some("x1y2z3".into()),
                    state: ButtonState::Pressed,
                    window: Entity::PLACEHOLDER,
                    repeat: false,
                })
                .is_some()
        );
        app.update();
        let state = app.world().get::<TextInputState>(input_entity).unwrap();
        assert_eq!(state.value, "123");
        assert_eq!(state.cursor_byte_index, 3);
        assert_eq!(state.selection_byte_index, None);
    }
}
