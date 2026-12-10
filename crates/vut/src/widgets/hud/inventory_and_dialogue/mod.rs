//! Game inventory grids, WCAG-AAA dialogue subtitles, and keybind recorders:
//! [`InventoryGrid`], [`SubtitleBox`] / [`SubtitleQueue`], and [`KeybindCapture`] / [`KeybindMap`].

mod subtitle;

use core::fmt::Write as _;

use bevy::{
    ecs::hierarchy::ChildSpawnerCommands,
    input::{ButtonState, keyboard::KeyboardInput},
    prelude::*,
};
use bevy_picking::prelude::PointerClick;
pub(in crate::widgets::hud) use subtitle::update_subtitle_box;
pub use subtitle::{SubtitleBox, SubtitleBoxMarker, SubtitleEntry, SubtitleQueue, SubtitleScale};
use vut_core::{A11yRole, IconGlyph, MIN_TOUCH_TARGET_PX, TextRole};

use crate::{
    Button, Interaction,
    accessibility::{A11yAnnouncer, A11yNode},
    environment::VutEnvironment,
    focus::{FocusActivate, FocusManager, next_auto_tab_index},
    style::{HasModifier, Modifier},
    surfaces::VutIconSurface,
    theme::{BorderRole, InkRole, RadiusRole, SurfaceRole, ThemedStyle},
    touch::TouchTargetMinimum,
    widget::Widget,
};

const INVENTORY_SLOT_BG_OCCUPIED: Color = Color::srgba(0.040, 0.050, 0.078, 0.84);
const INVENTORY_SLOT_BG_EMPTY: Color = Color::srgba(0.028, 0.036, 0.058, 0.56);
const INVENTORY_SLOT_HAIRLINE: Color = Color::srgba(0.84, 0.90, 0.98, 0.16);
const INVENTORY_SLOT_EMPTY_HAIRLINE: Color = Color::srgba(0.84, 0.90, 0.98, 0.09);
const INVENTORY_RARITY_BAR_H_PX: f32 = 3.0;

/// Visual item rarity tier for [`InventoryGrid`] slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ItemRarity {
    /// Standard grey/neutral slot border.
    #[default]
    Common,
    /// Uncommon green tint.
    Uncommon,
    /// Rare blue/primary tint.
    Rare,
    /// Epic violet/tertiary tint.
    Epic,
    /// Legendary amber/gold tint.
    Legendary,
}

impl ItemRarity {
    const fn accent_color(self) -> Color {
        match self {
            Self::Common => Color::srgba(0.62, 0.66, 0.72, 0.75),
            Self::Uncommon => Color::srgba(0.24, 0.78, 0.48, 0.92),
            Self::Rare => Color::srgba(0.24, 0.62, 0.98, 0.95),
            Self::Epic => Color::srgba(0.68, 0.42, 0.96, 0.95),
            Self::Legendary => Color::srgba(0.98, 0.72, 0.20, 0.98),
        }
    }
}

/// Single stackable item stored inside an [`InventoryGrid`] slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InventoryItem {
    /// Unique item ID.
    pub id: String,
    /// Display name.
    pub label: String,
    /// Vector icon glyph.
    pub icon: IconGlyph,
    /// Stack quantity (`1` hides stack count).
    pub stack_count: u16,
    /// Rarity tier.
    pub rarity: ItemRarity,
}

/// Message emitted whenever two inventory slots are moved or swapped.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct InventoryChanged {
    /// Grid entity.
    pub grid: Entity,
    /// Source slot index.
    pub from_slot: usize,
    /// Destination slot index.
    pub to_slot: usize,
}

/// Live state for [`InventoryGrid`].
#[derive(Component, Debug, Clone)]
pub struct InventoryGridState {
    /// Column count.
    pub cols: usize,
    /// Row count.
    pub rows: usize,
    /// Slot occupancy (`len == cols * rows`).
    pub slots: Vec<Option<InventoryItem>>,
    /// Active keyboard/gamepad cursor slot index.
    pub cursor_index: usize,
    /// Currently picked-up slot index awaiting drop/swap.
    pub picked_slot: Option<usize>,
}

impl InventoryGridState {
    /// Clicks or activates `slot`: picks up an occupied slot or moves/swaps into `slot`.
    pub fn interact_slot(&mut self, slot: usize) -> Option<(usize, usize)> {
        if slot >= self.slots.len() {
            return None;
        }
        self.cursor_index = slot;
        if let Some(src) = self.picked_slot.take() {
            if src != slot {
                self.slots.swap(src, slot);
                return Some((src, slot));
            }
        } else if self.slots.get(slot).is_some_and(Option::is_some) {
            self.picked_slot = Some(slot);
        }
        None
    }

    /// Moves the 2D cursor by `(dx, dy)` clamped inside the grid bounds.
    pub fn move_cursor(&mut self, dx: isize, dy: isize) {
        if self.cols == 0 || self.rows == 0 {
            return;
        }
        let r = self.cursor_index.div_euclid(self.cols);
        let c = self.cursor_index % self.cols;
        let nr = r.saturating_add_signed(dy).min(self.rows - 1);
        let nc = c.saturating_add_signed(dx).min(self.cols - 1);
        self.cursor_index = nr * self.cols + nc;
    }
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct InventorySlotNode {
    pub grid: Entity,
    pub index: usize,
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct InventorySlotIcon;

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct InventorySlotCount;

/// Game inventory grid (`cols × rows`) with rarity borders, stack badges, click pick/swap,
/// full keyboard/gamepad 2D grid cursor navigation, `48 dp` touch slots, and `A11yRole::Grid`.
#[derive(Debug)]
pub struct InventoryGrid {
    /// Accessible grid title.
    pub label: String,
    /// Columns.
    pub cols: usize,
    /// Rows.
    pub rows: usize,
    /// Initial slot entries (padded/truncated to `cols * rows`).
    pub items: Vec<Option<InventoryItem>>,
    /// Slot square size in logical px (`56 px` default).
    pub slot_size_px: f32,
    /// Style modifier.
    pub modifier: Modifier,
}

impl InventoryGrid {
    /// Creates an interactive `cols × rows` inventory grid.
    #[must_use]
    pub fn new(
        label: impl Into<String>,
        cols: usize,
        rows: usize,
        items: Vec<Option<InventoryItem>>,
    ) -> Self {
        Self {
            label: label.into(),
            cols: cols.max(1),
            rows: rows.max(1),
            items,
            slot_size_px: 56.0,
            modifier: Modifier::new(),
        }
    }
}

impl HasModifier for InventoryGrid {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_inventory_slot_click(
    trigger: On<'_, '_, PointerClick>,
    arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
    slots: Query<'_, '_, &InventorySlotNode>,
    mut grids: Query<'_, '_, &mut InventoryGridState>,
    mut out: MessageWriter<'_, InventoryChanged>,
) {
    if crate::touch::should_suppress_touch_click(
        trigger.pointer.id,
        trigger.entity,
        arena.as_deref(),
    ) {
        return;
    }
    if let Ok(slot) = slots.get(trigger.entity)
        && let Ok(mut st) = grids.get_mut(slot.grid)
        && let Some((from_slot, to_slot)) = st.interact_slot(slot.index)
    {
        out.write(InventoryChanged {
            grid: slot.grid,
            from_slot,
            to_slot,
        });
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_inventory_slot_activate(
    trigger: On<'_, '_, FocusActivate>,
    slots: Query<'_, '_, &InventorySlotNode>,
    mut grids: Query<'_, '_, &mut InventoryGridState>,
    mut out: MessageWriter<'_, InventoryChanged>,
) {
    if let Ok(slot) = slots.get(trigger.target)
        && let Ok(mut st) = grids.get_mut(slot.grid)
        && let Some((from_slot, to_slot)) = st.interact_slot(slot.index)
    {
        out.write(InventoryChanged {
            grid: slot.grid,
            from_slot,
            to_slot,
        });
    }
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct InventorySlotRarityBar;

#[derive(Component, Debug, Clone)]
pub(crate) struct InventoryGridParts {
    pub slots: Vec<(Entity, Entity, Entity, Entity)>,
}

fn spawn_inventory_slot(
    row: &mut ChildSpawnerCommands<'_>,
    grid_id: Entity,
    index: usize,
    slot_sz: f32,
    item_opt: Option<&InventoryItem>,
) -> (Entity, Entity, Entity, Entity) {
    let rarity_col = item_opt.map_or(Color::NONE, |it| it.rarity.accent_color());
    let has_item = item_opt.is_some();
    let label = item_opt.map_or_else(
        || format!("Empty slot {}", index + 1),
        |it| format!("{} x{}", it.label, it.stack_count),
    );
    let count_str = item_opt
        .filter(|it| it.stack_count > 1)
        .map_or_else(String::new, |it| format!("x{}", it.stack_count));

    let mut icon_ent = Entity::PLACEHOLDER;
    let mut count_ent = Entity::PLACEHOLDER;
    let mut rarity_ent = Entity::PLACEHOLDER;
    let slot_ent = row
        .spawn((
            Button,
            Node {
                width: Val::Px(slot_sz),
                height: Val::Px(slot_sz),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(4.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(if has_item {
                INVENTORY_SLOT_BG_OCCUPIED
            } else {
                INVENTORY_SLOT_BG_EMPTY
            }),
            BorderColor::all(if has_item {
                INVENTORY_SLOT_HAIRLINE
            } else {
                INVENTORY_SLOT_EMPTY_HAIRLINE
            }),
            TouchTargetMinimum {
                pointer_min: Vec2::splat(slot_sz),
                touch_min: Vec2::splat(slot_sz.max(MIN_TOUCH_TARGET_PX)),
            },
            Interaction::None,
            InventorySlotNode {
                grid: grid_id,
                index,
            },
            A11yNode::new(A11yRole::Cell).label(label),
            next_auto_tab_index(),
        ))
        .with_children(|cell| {
            // Crisp 3 px bottom rarity accent strip instead of loud neon 2 px box borders.
            rarity_ent = cell
                .spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(0.0),
                        right: Val::Px(0.0),
                        bottom: Val::Px(0.0),
                        height: Val::Px(INVENTORY_RARITY_BAR_H_PX),
                        ..default()
                    },
                    BackgroundColor(rarity_col),
                    InventorySlotRarityBar,
                    Pickable::IGNORE,
                ))
                .id();
            icon_ent = cell
                .spawn((
                    Node {
                        width: Val::Px(slot_sz * 0.44),
                        height: Val::Px(slot_sz * 0.44),
                        margin: UiRect::bottom(Val::Px(2.0)),
                        ..default()
                    },
                    VutIconSurface {
                        glyph: item_opt.map(|it| it.icon),
                        ink: InkRole::OnSurface,
                        color_override: None,
                        stroke: 0.12,
                        mirror_in_rtl: false,
                        opacity: 1.0,
                    },
                    InventorySlotIcon,
                    Pickable::IGNORE,
                ))
                .id();
            count_ent = cell
                .spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        right: Val::Px(5.0),
                        bottom: Val::Px(4.0),
                        ..default()
                    },
                    Text::new(count_str),
                    ThemedStyle::text(TextRole::Numeric, InkRole::OnSurface),
                    InventorySlotCount,
                    Pickable::IGNORE,
                ))
                .id();
        })
        .observe(on_inventory_slot_click)
        .observe(on_inventory_slot_activate)
        .id();
    (slot_ent, icon_ent, count_ent, rarity_ent)
}

impl Widget for InventoryGrid {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let total = self.cols * self.rows;
        let mut slots = self.items;
        slots.resize_with(total, || None);
        let slot_sz = self.slot_size_px.max(MIN_TOUCH_TARGET_PX);

        // Borderless clean grid prevents card-in-card clutter when placed in HUDs or loadout drawers.
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                ..default()
            },
            InventoryGridState {
                cols: self.cols,
                rows: self.rows,
                slots: slots.clone(),
                cursor_index: 0,
                picked_slot: None,
            },
            A11yNode::new(A11yRole::Grid).label(self.label),
            next_auto_tab_index(),
        ));
        self.modifier.apply(&mut cmd);
        let grid_id = cmd.id();

        let mut slot_parts = Vec::with_capacity(total);
        cmd.with_children(|col| {
            for r in 0..self.rows {
                col.spawn(Node {
                    flex_direction: FlexDirection::Row,
                    column_gap: Val::Px(6.0),
                    ..default()
                })
                .with_children(|row| {
                    for c in 0..self.cols {
                        let idx = r * self.cols + c;
                        let item_opt = slots.get(idx).and_then(Option::as_ref);
                        slot_parts.push(spawn_inventory_slot(row, grid_id, idx, slot_sz, item_opt));
                    }
                });
            }
        });
        cmd.insert(InventoryGridParts { slots: slot_parts });

        grid_id
    }
}

pub(crate) fn handle_inventory_keyboard(
    mut key_events: MessageReader<'_, '_, KeyboardInput>,
    focus_mgr: Option<Res<'_, FocusManager>>,
    mut grids: Query<'_, '_, (Entity, &mut InventoryGridState)>,
    mut out: MessageWriter<'_, InventoryChanged>,
) {
    let Some(focused) = focus_mgr.and_then(|fm| fm.focused_entity) else {
        key_events.clear();
        return;
    };
    let Ok((grid_id, mut st)) = grids.get_mut(focused) else {
        return;
    };
    for ev in key_events.read() {
        if ev.state != ButtonState::Pressed {
            continue;
        }
        match ev.key_code {
            KeyCode::ArrowLeft => st.move_cursor(-1, 0),
            KeyCode::ArrowRight => st.move_cursor(1, 0),
            KeyCode::ArrowUp => st.move_cursor(0, -1),
            KeyCode::ArrowDown => st.move_cursor(0, 1),
            KeyCode::Enter | KeyCode::Space => {
                let cur = st.cursor_index;
                if let Some((from_slot, to_slot)) = st.interact_slot(cur) {
                    out.write(InventoryChanged {
                        grid: grid_id,
                        from_slot,
                        to_slot,
                    });
                }
            }
            KeyCode::Escape => st.picked_slot = None,
            _ => {}
        }
    }
}

type InventorySlotQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut BackgroundColor,
        &'static mut BorderColor,
        &'static mut A11yNode,
    ),
    (With<InventorySlotNode>, Without<InventorySlotRarityBar>),
>;

pub(crate) fn sync_inventory_visuals(
    grids: Query<
        '_,
        '_,
        (&InventoryGridState, Option<&InventoryGridParts>),
        Changed<InventoryGridState>,
    >,
    mut slots: InventorySlotQuery<'_, '_>,
    mut rarity_bars: Query<
        '_,
        '_,
        &mut BackgroundColor,
        (With<InventorySlotRarityBar>, Without<InventorySlotNode>),
    >,
    mut icons: Query<'_, '_, &mut VutIconSurface, With<InventorySlotIcon>>,
    mut counts: Query<'_, '_, &mut Text, With<InventorySlotCount>>,
    mut scratch: Local<'_, (String, String)>,
) {
    let (label_buf, count_buf) = &mut *scratch;
    for (st, parts_opt) in &grids {
        let Some(parts) = parts_opt else {
            continue;
        };
        for (index, &(slot_ent, icon_ent, count_ent, rarity_ent)) in parts.slots.iter().enumerate()
        {
            let item = st.slots.get(index).and_then(Option::as_ref);
            let picked = st.picked_slot == Some(index);
            let focused_cur = st.cursor_index == index;
            if let Ok((mut bg, mut border, mut a11y)) = slots.get_mut(slot_ent) {
                let target_bg = BackgroundColor(if item.is_some() {
                    INVENTORY_SLOT_BG_OCCUPIED
                } else {
                    INVENTORY_SLOT_BG_EMPTY
                });
                if *bg.as_ref() != target_bg {
                    *bg = target_bg;
                }
                let col = if picked {
                    Color::srgba(1.0, 0.85, 0.25, 1.0)
                } else if focused_cur {
                    Color::srgba(0.32, 0.82, 0.96, 0.92)
                } else if item.is_some() {
                    INVENTORY_SLOT_HAIRLINE
                } else {
                    INVENTORY_SLOT_EMPTY_HAIRLINE
                };
                let next_border = BorderColor::all(col);
                if *border.as_ref() != next_border {
                    *border = next_border;
                }
                let next_sel = picked || focused_cur;
                label_buf.clear();
                let fmt_res = if let Some(it) = item {
                    write!(label_buf, "{} x{}", it.label, it.stack_count)
                } else {
                    write!(label_buf, "Empty slot {}", index + 1)
                };
                if let Err(err) = fmt_res {
                    tracing::warn!("InventoryGrid label formatting failed: {err}");
                }
                if a11y.as_ref().is_selected != next_sel
                    || a11y.as_ref().label.as_deref() != Some(label_buf.as_str())
                {
                    a11y.is_selected = next_sel;
                    a11y.label = Some(label_buf.clone());
                }
            }
            if let Ok(mut bar_bg) = rarity_bars.get_mut(rarity_ent) {
                let next_rarity =
                    BackgroundColor(item.map_or(Color::NONE, |it| it.rarity.accent_color()));
                if *bar_bg.as_ref() != next_rarity {
                    *bar_bg = next_rarity;
                }
            }
            if let Ok(mut surf) = icons.get_mut(icon_ent) {
                let next_glyph = item.map(|it| it.icon);
                if surf.as_ref().glyph != next_glyph {
                    surf.glyph = next_glyph;
                }
            }
            if let Ok(mut txt) = counts.get_mut(count_ent) {
                count_buf.clear();
                if let Some(it) = item
                    && it.stack_count > 1
                    && let Err(err) = write!(count_buf, "x{}", it.stack_count)
                {
                    tracing::warn!("InventoryGrid stack count formatting failed: {err}");
                }
                if txt.as_ref().0 != *count_buf {
                    txt.0.clone_from(count_buf);
                }
            }
        }
    }
}

/// Captured key or gamepad binding value for [`KeybindCapture`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum KeybindValue {
    /// No binding assigned.
    #[default]
    Unbound,
    /// Keyboard key binding.
    Key(KeyCode),
    /// Gamepad button name (e.g., `"South"`, `"RightTrigger"`).
    Gamepad(String),
}

const fn human_key_code_label(code: KeyCode) -> Option<&'static str> {
    Some(match code {
        KeyCode::KeyA => "A",
        KeyCode::KeyB => "B",
        KeyCode::KeyC => "C",
        KeyCode::KeyD => "D",
        KeyCode::KeyE => "E",
        KeyCode::KeyF => "F",
        KeyCode::KeyG => "G",
        KeyCode::KeyH => "H",
        KeyCode::KeyI => "I",
        KeyCode::KeyJ => "J",
        KeyCode::KeyK => "K",
        KeyCode::KeyL => "L",
        KeyCode::KeyM => "M",
        KeyCode::KeyN => "N",
        KeyCode::KeyO => "O",
        KeyCode::KeyP => "P",
        KeyCode::KeyQ => "Q",
        KeyCode::KeyR => "R",
        KeyCode::KeyS => "S",
        KeyCode::KeyT => "T",
        KeyCode::KeyU => "U",
        KeyCode::KeyV => "V",
        KeyCode::KeyW => "W",
        KeyCode::KeyX => "X",
        KeyCode::KeyY => "Y",
        KeyCode::KeyZ => "Z",
        KeyCode::Digit0 => "0",
        KeyCode::Digit1 => "1",
        KeyCode::Digit2 => "2",
        KeyCode::Digit3 => "3",
        KeyCode::Digit4 => "4",
        KeyCode::Digit5 => "5",
        KeyCode::Digit6 => "6",
        KeyCode::Digit7 => "7",
        KeyCode::Digit8 => "8",
        KeyCode::Digit9 => "9",
        KeyCode::Space => "Space",
        KeyCode::Enter => "Enter",
        KeyCode::Tab => "Tab",
        KeyCode::Escape => "Esc",
        KeyCode::Backspace => "Bksp",
        KeyCode::ShiftLeft => "L-Shift",
        KeyCode::ShiftRight => "R-Shift",
        KeyCode::ControlLeft => "L-Ctrl",
        KeyCode::ControlRight => "R-Ctrl",
        KeyCode::AltLeft => "L-Alt",
        KeyCode::AltRight => "R-Alt",
        KeyCode::ArrowUp => "Up",
        KeyCode::ArrowDown => "Down",
        KeyCode::ArrowLeft => "Left",
        KeyCode::ArrowRight => "Right",
        KeyCode::F1 => "F1",
        KeyCode::F2 => "F2",
        KeyCode::F3 => "F3",
        KeyCode::F4 => "F4",
        KeyCode::F5 => "F5",
        KeyCode::F6 => "F6",
        KeyCode::F7 => "F7",
        KeyCode::F8 => "F8",
        KeyCode::F9 => "F9",
        KeyCode::F10 => "F10",
        KeyCode::F11 => "F11",
        KeyCode::F12 => "F12",
        _ => return None,
    })
}

impl KeybindValue {
    /// Human-readable short binding label (zero heap allocation for standard keys).
    #[must_use]
    pub fn display_label(&self) -> alloc::borrow::Cow<'static, str> {
        match self {
            Self::Unbound => alloc::borrow::Cow::Borrowed("Unbound"),
            Self::Key(code) => human_key_code_label(*code).map_or_else(
                || alloc::borrow::Cow::Owned(format!("{code:?}")),
                alloc::borrow::Cow::Borrowed,
            ),
            Self::Gamepad(btn) => alloc::borrow::Cow::Owned(format!("Pad {btn}")),
        }
    }
}

/// Shared keybind registry supporting automatic conflict detection across actions.
#[derive(Resource, Debug, Default, Clone)]
pub struct KeybindMap {
    /// Action ID -> active [`KeybindValue`].
    pub bindings: Vec<(String, KeybindValue)>,
}

impl KeybindMap {
    /// Assigns `binding` to `action_id`, returning any conflicting other action ID that already uses it.
    pub fn assign(&mut self, action_id: &str, binding: KeybindValue) -> Option<String> {
        let conflict = if binding == KeybindValue::Unbound {
            None
        } else {
            self.bindings
                .iter()
                .find(|(id, val)| id != action_id && *val == binding)
                .map(|(id, _)| id.clone())
        };
        if let Some((_, slot)) = self.bindings.iter_mut().find(|(id, _)| id == action_id) {
            *slot = binding;
        } else {
            self.bindings.push((action_id.to_owned(), binding));
        }
        conflict
    }
}

/// Message emitted whenever a [`KeybindCapture`] records a new binding.
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct KeybindChanged {
    /// Capture button entity.
    pub entity: Entity,
    /// Action identifier.
    pub action_id: String,
    /// New binding value.
    pub binding: KeybindValue,
    /// Conflicting action ID, if another action shares the same binding.
    pub conflict: Option<String>,
}

/// Live state for [`KeybindCapture`].
#[derive(Component, Debug, Clone)]
pub struct KeybindCaptureState {
    /// Action identifier (e.g., `"jump"`, `"interact"`).
    pub action_id: String,
    /// Current binding.
    pub binding: KeybindValue,
    /// `true` while listening for the next key or gamepad button press.
    pub listening: bool,
    /// Optional conflicting action ID detected in [`KeybindMap`].
    pub conflict: Option<String>,
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct KeybindValueText;

/// Interactive press-any-key / gamepad [`KeybindCapture`] recorder with conflict detection
/// (`KeybindMap`), Escape cancellation, `48 dp` touch ergonomics, and live screen-reader prompts.
#[derive(Debug)]
pub struct KeybindCapture {
    /// Action identifier.
    pub action_id: String,
    /// Display action label (e.g., `"Interact"`).
    pub label: String,
    /// Initial binding.
    pub initial: KeybindValue,
    /// Optional reactive [`SizeGroupId`](crate::size_group::SizeGroupId) equalizing keycap pill widths across rows.
    pub badge_group: Option<crate::size_group::SizeGroupId>,
    /// Style modifier.
    pub modifier: Modifier,
}

impl KeybindCapture {
    /// Creates a keybind capture row for `action_id`.
    #[must_use]
    pub fn new(
        action_id: impl Into<String>,
        label: impl Into<String>,
        initial: KeybindValue,
    ) -> Self {
        Self {
            action_id: action_id.into(),
            label: label.into(),
            initial,
            badge_group: None,
            modifier: Modifier::new(),
        }
    }

    /// Reactively binds this row's keycap pill width to all sibling rows sharing `group`.
    #[must_use]
    pub const fn badge_size_group(mut self, group: crate::size_group::SizeGroupId) -> Self {
        self.badge_group = Some(group);
        self
    }
}

impl HasModifier for KeybindCapture {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

fn begin_listening(
    entity: Entity,
    captures: &mut Query<'_, '_, &mut KeybindCaptureState>,
    announcer: Option<&mut A11yAnnouncer>,
) {
    if let Ok(mut st) = captures.get_mut(entity) {
        st.listening = true;
        if let Some(a) = announcer {
            a.0.polite("Press any key or Escape to cancel");
        }
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_keybind_click(
    trigger: On<'_, '_, PointerClick>,
    arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
    mut captures: Query<'_, '_, &mut KeybindCaptureState>,
    mut announcer: Option<ResMut<'_, A11yAnnouncer>>,
) {
    if crate::touch::should_suppress_touch_click(
        trigger.pointer.id,
        trigger.entity,
        arena.as_deref(),
    ) {
        return;
    }
    begin_listening(trigger.entity, &mut captures, announcer.as_deref_mut());
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_keybind_activate(
    trigger: On<'_, '_, FocusActivate>,
    mut captures: Query<'_, '_, &mut KeybindCaptureState>,
    mut announcer: Option<ResMut<'_, A11yAnnouncer>>,
) {
    begin_listening(trigger.target, &mut captures, announcer.as_deref_mut());
}

impl Widget for KeybindCapture {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let val_str = self.initial.display_label();
        let badge_group = self.badge_group;
        let mut cmd = parent.spawn((
            Button,
            Node {
                flex_direction: FlexDirection::Row,
                width: Val::Percent(100.0),
                min_height: Val::Px(40.0),
                padding: UiRect::axes(Val::Px(12.0), Val::Px(6.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                column_gap: Val::Px(12.0),
                ..default()
            },
            TouchTargetMinimum {
                pointer_min: Vec2::new(140.0, 40.0),
                touch_min: Vec2::new(140.0, MIN_TOUCH_TARGET_PX),
            },
            Interaction::None,
            ThemedStyle {
                surface: Some(SurfaceRole::Container),
                border: Some(BorderRole::OutlineSubtle),
                radius: Some(RadiusRole::Md),
                interactive_state_layer: true,
                ..default()
            },
            KeybindCaptureState {
                action_id: self.action_id,
                binding: self.initial,
                listening: false,
                conflict: None,
            },
            A11yNode::new(A11yRole::Button)
                .label(self.label.clone())
                .value(val_str.as_ref()),
            next_auto_tab_index(),
        ));
        self.modifier.apply(&mut cmd);
        let capture_id = cmd.id();

        let mut val_text_ent = Entity::PLACEHOLDER;
        cmd.with_children(|row| {
            row.spawn((
                Text::new(self.label),
                ThemedStyle::text(TextRole::Label, InkRole::OnSurface),
                Pickable::IGNORE,
            ));
            let mut pill_cmd = row.spawn((
                Node {
                    padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                ThemedStyle {
                    surface: Some(SurfaceRole::Sunken),
                    border: Some(BorderRole::Outline),
                    radius: Some(RadiusRole::Sm),
                    ..default()
                },
                Pickable::IGNORE,
            ));
            if let Some(group) = badge_group {
                pill_cmd.insert(crate::size_group::SizeGroupMember::width(group));
            }
            pill_cmd.with_children(|pill| {
                val_text_ent = pill
                    .spawn((
                        Text::new(val_str.into_owned()),
                        ThemedStyle::text(TextRole::Caption, InkRole::Accent),
                        KeybindValueText,
                        Pickable::IGNORE,
                    ))
                    .id();
            });
        });
        cmd.insert(KeybindCaptureParts {
            value_text: val_text_ent,
        });

        cmd.observe(on_keybind_click).observe(on_keybind_activate);
        capture_id
    }
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct KeybindCaptureParts {
    pub value_text: Entity,
}

type KeybindCaptureQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut KeybindCaptureState,
        &'static mut ThemedStyle,
        &'static mut A11yNode,
        Option<&'static KeybindCaptureParts>,
    ),
>;

pub(crate) fn handle_keybind_capture_input(
    mut key_events: MessageReader<'_, '_, KeyboardInput>,
    mut map: ResMut<'_, KeybindMap>,
    mut captures: KeybindCaptureQuery<'_, '_>,
    mut texts: Query<'_, '_, &mut Text, With<KeybindValueText>>,
    mut out: MessageWriter<'_, KeybindChanged>,
    mut disp_buf: Local<'_, String>,
) {
    let pressed_key = key_events
        .read()
        .find(|ev| ev.state == ButtonState::Pressed)
        .map(|ev| ev.key_code);

    for (entity, mut st, mut style, mut a11y, parts_opt) in &mut captures {
        let listening_hit = st.as_ref().listening && pressed_key.is_some();
        if !listening_hit && !st.is_changed() {
            continue;
        }
        if let Some(code) = pressed_key
            && st.as_ref().listening
        {
            st.listening = false;
            if code != KeyCode::Escape {
                let next_val = if code == KeyCode::Backspace || code == KeyCode::Delete {
                    KeybindValue::Unbound
                } else {
                    KeybindValue::Key(code)
                };
                let conflict = map.assign(&st.action_id, next_val.clone());
                st.binding = next_val.clone();
                st.conflict.clone_from(&conflict);
                out.write(KeybindChanged {
                    entity,
                    action_id: st.action_id.clone(),
                    binding: next_val,
                    conflict,
                });
            }
        }

        let s = st.as_ref();
        disp_buf.clear();
        let fmt_res = if s.listening {
            disp_buf.push_str("Press key...");
            Ok(())
        } else if let Some(ref c) = s.conflict {
            write!(&mut *disp_buf, "{} (! {c})", s.binding.display_label())
        } else {
            disp_buf.push_str(s.binding.display_label().as_ref());
            Ok(())
        };
        if let Err(err) = fmt_res {
            tracing::warn!("KeybindCapture display formatting failed: {err}");
        }
        let target_border = Some(if s.listening {
            BorderRole::Primary
        } else if s.conflict.is_some() {
            BorderRole::Danger
        } else {
            BorderRole::OutlineSubtle
        });
        if style.as_ref().border != target_border {
            style.border = target_border;
        }
        if a11y.as_ref().value.as_deref() != Some(disp_buf.as_str()) {
            a11y.value = Some(disp_buf.clone());
        }
        if let Some(parts) = parts_opt
            && let Ok(mut txt) = texts.get_mut(parts.value_text)
            && txt.as_ref().0 != *disp_buf
        {
            txt.0.clone_from(&disp_buf);
        }
    }
}
