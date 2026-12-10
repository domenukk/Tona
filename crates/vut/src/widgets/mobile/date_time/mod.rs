//! Pure-Rust Gregorian calendar [`DatePicker`] and wall-clock [`TimePicker`] backed by `vut-core`.

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use bevy_picking::prelude::PointerClick;
use vut_core::{
    A11yRole, CALENDAR_GRID_CELLS, CivilDate, CivilTime, ClockFormat, MIN_TOUCH_TARGET_PX,
    TextRole, WEEKDAY_SHORT_NAMES, build_month_grid,
};

use crate::{
    Button, Interaction,
    accessibility::A11yNode,
    environment::VutEnvironment,
    focus::next_auto_tab_index,
    signals::SignalCommandsExt,
    style::{HasModifier, Modifier},
    theme::{BorderRole, InkRole, RadiusRole, SurfaceRole, ThemedStyle},
    touch::TouchTargetMinimum,
    widget::Widget,
};

/// Message emitted when a user selects a date inside [`DatePicker`].
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateSelected {
    /// Picker entity.
    pub picker: Entity,
    /// Selected Gregorian civil date.
    pub date: CivilDate,
}

/// Live state for [`DatePicker`].
#[derive(Component, Debug, Clone, Copy)]
pub struct DatePickerState {
    /// Currently selected date.
    pub selected: CivilDate,
    /// Currently displayed calendar year.
    pub view_year: i32,
    /// Currently displayed calendar month (`1..=12`).
    pub view_month: u8,
    /// Optional minimum selectable date.
    pub min_date: Option<CivilDate>,
    /// Optional maximum selectable date.
    pub max_date: Option<CivilDate>,
    /// Optional bound `Signal<CivilDate>`.
    pub bind: Option<Entity>,
}

impl DatePickerState {
    /// Shifts the visible month by `delta_months`.
    pub fn shift_month(&mut self, delta_months: i32) {
        let shifted = CivilDate::new(self.view_year, self.view_month, 1).add_months(delta_months);
        self.view_year = shifted.year;
        self.view_month = shifted.month;
    }

    /// Selects `date` clamped to `[min_date, max_date]`.
    pub fn select(&mut self, date: CivilDate) -> CivilDate {
        let clamped = date.clamped(self.min_date, self.max_date);
        self.selected = clamped;
        self.view_year = clamped.year;
        self.view_month = clamped.month;
        clamped
    }
}

#[derive(Component, Debug, Clone, Copy)]
struct DatePickerMonthBtn {
    picker: Entity,
    delta_months: i32,
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct DatePickerMonthLabel {
    pub picker: Entity,
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct DatePickerDayCell {
    pub picker: Entity,
    pub slot: usize,
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct DatePickerDayText {
    pub picker: Entity,
    pub slot: usize,
}

/// Pure-Rust Gregorian calendar [`DatePicker`] backed by `#![no_std]` `vut_core::CivilDate`
/// (`A11yRole::Grid` + `Cell`, `48 dp` touch ergonomics, month navigation, min/max clamping).
#[derive(Debug)]
pub struct DatePicker {
    /// Accessible label.
    pub label: String,
    /// Initial selected date.
    pub initial: CivilDate,
    /// Optional minimum date bound.
    pub min_date: Option<CivilDate>,
    /// Optional maximum date bound.
    pub max_date: Option<CivilDate>,
    /// Optional bound `Signal<CivilDate>`.
    pub bind: Option<Entity>,
    /// Style modifier.
    pub modifier: Modifier,
}

impl DatePicker {
    /// Creates a new calendar date picker initialized to `initial`.
    #[must_use]
    pub fn new(label: impl Into<String>, initial: CivilDate) -> Self {
        Self {
            label: label.into(),
            initial,
            min_date: None,
            max_date: None,
            bind: None,
            modifier: Modifier::new(),
        }
    }

    /// Clamps selectable dates between optional `min` and `max`.
    #[must_use]
    pub const fn bounds(mut self, min: Option<CivilDate>, max: Option<CivilDate>) -> Self {
        self.min_date = min;
        self.max_date = max;
        self
    }

    /// Binds selected date to a `Signal<CivilDate>`.
    #[must_use]
    pub const fn bind(mut self, signal: Entity) -> Self {
        self.bind = Some(signal);
        self
    }
}

impl HasModifier for DatePicker {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_date_month_click(
    trigger: On<'_, '_, PointerClick>,
    arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
    btns: Query<'_, '_, &DatePickerMonthBtn>,
    mut pickers: Query<'_, '_, &mut DatePickerState>,
) {
    if crate::touch::should_suppress_touch_click(
        trigger.pointer.id,
        trigger.entity,
        arena.as_deref(),
    ) {
        return;
    }
    if let Ok(b) = btns.get(trigger.entity)
        && let Ok(mut st) = pickers.get_mut(b.picker)
    {
        st.shift_month(b.delta_months);
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_date_day_click(
    trigger: On<'_, '_, PointerClick>,
    arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
    cells: Query<'_, '_, &DatePickerDayCell>,
    mut pickers: Query<'_, '_, (&mut DatePickerState, &mut A11yNode)>,
    mut out: MessageWriter<'_, DateSelected>,
    mut commands: Commands<'_, '_>,
) {
    if crate::touch::should_suppress_touch_click(
        trigger.pointer.id,
        trigger.entity,
        arena.as_deref(),
    ) {
        return;
    }
    let Ok(cell) = cells.get(trigger.entity) else {
        return;
    };
    let Ok((mut st, mut a11y)) = pickers.get_mut(cell.picker) else {
        return;
    };
    let grid = build_month_grid(st.view_year, st.view_month);
    if let Some(entry) = grid.get(cell.slot) {
        let chosen = st.select(entry.date);
        a11y.value = Some(chosen.format_iso());
        if let Some(sig) = st.bind {
            commands.set_signal(sig, chosen);
        }
        out.write(DateSelected {
            picker: cell.picker,
            date: chosen,
        });
    }
}

fn spawn_date_picker_grid(
    col: &mut ChildSpawnerCommands<'_>,
    picker_id: Entity,
    initial: CivilDate,
    grid: &[vut_core::CalendarCell],
) {
    for row_idx in 0..6usize {
        col.spawn(Node {
            flex_direction: FlexDirection::Row,
            width: Val::Percent(100.0),
            justify_content: JustifyContent::SpaceBetween,
            column_gap: Val::Px(2.0),
            ..default()
        })
        .with_children(|row| {
            for col_idx in 0..7usize {
                let slot = row_idx * 7 + col_idx;
                let cell = grid.get(slot).copied().unwrap_or(vut_core::CalendarCell {
                    date: initial,
                    in_current_month: true,
                });
                let is_sel = cell.date == initial;
                let surface = if is_sel {
                    SurfaceRole::Primary
                } else {
                    SurfaceRole::Transparent
                };
                let ink = if is_sel {
                    InkRole::OnPrimary
                } else if cell.in_current_month {
                    InkRole::OnSurface
                } else {
                    InkRole::OnSurfaceSubtle
                };
                row.spawn((
                    Button,
                    Node {
                        flex_grow: 1.0,
                        height: Val::Px(30.0),
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                    TouchTargetMinimum {
                        pointer_min: Vec2::new(30.0, 30.0),
                        touch_min: Vec2::new(36.0, MIN_TOUCH_TARGET_PX),
                    },
                    Interaction::None,
                    ThemedStyle {
                        surface: Some(surface),
                        radius: Some(RadiusRole::Full),
                        interactive_state_layer: true,
                        force_borderless: true,
                        ..default()
                    },
                    DatePickerDayCell {
                        picker: picker_id,
                        slot,
                    },
                    A11yNode::new(A11yRole::Cell)
                        .label(cell.date.format_iso())
                        .selected(is_sel),
                    next_auto_tab_index(),
                ))
                .with_children(|btn| {
                    btn.spawn((
                        Text::new(cell.date.day.to_string()),
                        ThemedStyle::text(TextRole::Numeric, ink),
                        DatePickerDayText {
                            picker: picker_id,
                            slot,
                        },
                        Pickable::IGNORE,
                    ));
                })
                .observe(on_date_day_click);
            }
        });
    }
}

impl Widget for DatePicker {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let initial = self.initial.clamped(self.min_date, self.max_date);
        let grid = build_month_grid(initial.year, initial.month);
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Px(280.0),
                padding: UiRect::all(Val::Px(12.0)),
                row_gap: Val::Px(8.0),
                ..default()
            },
            ThemedStyle {
                surface: Some(SurfaceRole::Container),
                border: Some(BorderRole::OutlineSubtle),
                radius: Some(RadiusRole::Lg),
                ..default()
            },
            DatePickerState {
                selected: initial,
                view_year: initial.year,
                view_month: initial.month,
                min_date: self.min_date,
                max_date: self.max_date,
                bind: self.bind,
            },
            A11yNode::new(A11yRole::Grid)
                .label(self.label)
                .value(initial.format_iso()),
        ));
        self.modifier.apply(&mut cmd);
        let picker_id = cmd.id();

        cmd.with_children(|col| {
            col.spawn(Node {
                flex_direction: FlexDirection::Row,
                width: Val::Percent(100.0),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|hdr| {
                spawn_month_nav_btn(
                    hdr,
                    picker_id,
                    -1,
                    vut_core::IconGlyph::ChevronLeft,
                    "Previous month",
                );
                hdr.spawn((
                    Text::new(format!("{} {}", initial.month_name(), initial.year)),
                    ThemedStyle::text(TextRole::Label, InkRole::OnSurface),
                    DatePickerMonthLabel { picker: picker_id },
                    Pickable::IGNORE,
                ));
                spawn_month_nav_btn(
                    hdr,
                    picker_id,
                    1,
                    vut_core::IconGlyph::ChevronRight,
                    "Next month",
                );
            });

            col.spawn(Node {
                flex_direction: FlexDirection::Row,
                width: Val::Percent(100.0),
                justify_content: JustifyContent::SpaceBetween,
                ..default()
            })
            .with_children(|wk| {
                for wd in WEEKDAY_SHORT_NAMES {
                    wk.spawn((
                        Node {
                            flex_grow: 1.0,
                            justify_content: JustifyContent::Center,
                            ..default()
                        },
                        Pickable::IGNORE,
                    ))
                    .with_children(|c| {
                        c.spawn((
                            Text::new(wd),
                            ThemedStyle::text(TextRole::Caption, InkRole::OnSurfaceMuted),
                            Pickable::IGNORE,
                        ));
                    });
                }
            });

            spawn_date_picker_grid(col, picker_id, initial, &grid);
        });

        picker_id
    }
}

fn spawn_month_nav_btn(
    hdr: &mut ChildSpawnerCommands<'_>,
    picker: Entity,
    delta_months: i32,
    glyph: vut_core::IconGlyph,
    label: &'static str,
) {
    hdr.spawn((
        Button,
        Node {
            width: Val::Px(28.0),
            height: Val::Px(28.0),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        },
        TouchTargetMinimum {
            pointer_min: Vec2::splat(28.0),
            touch_min: Vec2::splat(MIN_TOUCH_TARGET_PX),
        },
        ThemedStyle {
            surface: Some(SurfaceRole::ContainerHigh),
            radius: Some(RadiusRole::Full),
            interactive_state_layer: true,
            force_borderless: true,
            ..default()
        },
        DatePickerMonthBtn {
            picker,
            delta_months,
        },
        A11yNode::new(A11yRole::Button).label(label),
        next_auto_tab_index(),
    ))
    .with_children(|b| {
        b.spawn((
            Node {
                width: Val::Px(13.0),
                height: Val::Px(13.0),
                ..default()
            },
            crate::surfaces::VutIconSurface {
                glyph: Some(glyph),
                ink: InkRole::OnSurface,
                color_override: None,
                stroke: 0.14,
                mirror_in_rtl: true,
                opacity: 1.0,
            },
            Pickable::IGNORE,
        ));
    })
    .observe(on_date_month_click);
}

pub(crate) fn sync_date_picker_visuals(
    pickers: Query<'_, '_, (Entity, &DatePickerState), Changed<DatePickerState>>,
    mut hdr_texts: Query<'_, '_, (&DatePickerMonthLabel, &mut Text), Without<DatePickerDayText>>,
    mut cells: Query<
        '_,
        '_,
        (&DatePickerDayCell, &mut ThemedStyle, &mut A11yNode),
        Without<DatePickerDayText>,
    >,
    mut day_texts: Query<'_, '_, (&DatePickerDayText, &mut Text, &mut ThemedStyle)>,
) {
    for (picker_id, st) in &pickers {
        let grid = build_month_grid(st.view_year, st.view_month);
        let hdr_str = format!("{} {}", vut_core::month_name(st.view_month), st.view_year);
        for (h, mut t) in &mut hdr_texts {
            if h.picker == picker_id && **t != hdr_str {
                (**t).clone_from(&hdr_str);
            }
        }
        for (cell, mut style, mut a11y) in &mut cells {
            if cell.picker != picker_id || cell.slot >= CALENDAR_GRID_CELLS {
                continue;
            }
            if let Some(entry) = grid.get(cell.slot) {
                let sel = entry.date == st.selected;
                let next_surf = Some(if sel {
                    SurfaceRole::Primary
                } else {
                    SurfaceRole::Transparent
                });
                if style.as_ref().surface != next_surf {
                    style.surface = next_surf;
                }
                let iso = entry.date.format_iso();
                if a11y.as_ref().is_selected != sel
                    || a11y.as_ref().label.as_deref() != Some(iso.as_str())
                {
                    a11y.is_selected = sel;
                    a11y.label = Some(iso);
                }
            }
        }
        for (dt, mut text, mut style) in &mut day_texts {
            if dt.picker != picker_id || dt.slot >= CALENDAR_GRID_CELLS {
                continue;
            }
            if let Some(entry) = grid.get(dt.slot) {
                let day_s = entry.date.day.to_string();
                if text.as_ref().0 != day_s {
                    text.0 = day_s;
                }
                let sel = entry.date == st.selected;
                let next_ink = Some(if sel {
                    InkRole::OnPrimary
                } else if entry.in_current_month {
                    InkRole::OnSurface
                } else {
                    InkRole::OnSurfaceSubtle
                });
                if style.as_ref().ink != next_ink {
                    style.ink = next_ink;
                }
            }
        }
    }
}

/// Message emitted whenever [`TimePicker`] changes its selected time.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeSelected {
    /// Picker entity.
    pub picker: Entity,
    /// Updated civil wall-clock time.
    pub time: CivilTime,
}

/// Live state for [`TimePicker`].
#[derive(Component, Debug, Clone, Copy)]
pub struct TimePickerState {
    /// Selected wall-clock time.
    pub time: CivilTime,
    /// Display format (`Hour24` or `Hour12`).
    pub format: ClockFormat,
    /// Minute step increment (`1` or `5` or `15`).
    pub minute_step: i32,
    /// Optional bound `Signal<CivilTime>`.
    pub bind: Option<Entity>,
}

#[derive(Component, Debug, Clone, Copy)]
enum TimePickerAction {
    Hour(i32),
    Minute(i32),
    ToggleMeridiem,
}

#[derive(Component, Debug, Clone, Copy)]
struct TimePickerBtn {
    picker: Entity,
    action: TimePickerAction,
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct TimePickerReadout {
    pub picker: Entity,
}

/// Accessible wall-clock [`TimePicker`] supporting 12-hour and 24-hour clocks (`vut_core::CivilTime`).
#[derive(Debug)]
pub struct TimePicker {
    /// Accessible label.
    pub label: String,
    /// Initial time.
    pub initial: CivilTime,
    /// 12-hour or 24-hour clock format.
    pub format: ClockFormat,
    /// Minute increment step (`5` default).
    pub minute_step: i32,
    /// Optional bound `Signal<CivilTime>`.
    pub bind: Option<Entity>,
    /// Style modifier.
    pub modifier: Modifier,
}

impl TimePicker {
    /// Creates a new time picker initialized to `initial`.
    #[must_use]
    pub fn new(label: impl Into<String>, initial: CivilTime) -> Self {
        Self {
            label: label.into(),
            initial,
            format: ClockFormat::Hour24,
            minute_step: 5,
            bind: None,
            modifier: Modifier::new(),
        }
    }

    /// Sets clock display format (`Hour12` or `Hour24`).
    #[must_use]
    pub const fn format(mut self, format: ClockFormat) -> Self {
        self.format = format;
        self
    }

    /// Sets minute step increment (`1..=30`).
    #[must_use]
    pub fn minute_step(mut self, step: i32) -> Self {
        self.minute_step = step.clamp(1, 30);
        self
    }

    /// Binds to a `Signal<CivilTime>`.
    #[must_use]
    pub const fn bind(mut self, signal: Entity) -> Self {
        self.bind = Some(signal);
        self
    }
}

impl HasModifier for TimePicker {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_time_picker_click(
    trigger: On<'_, '_, PointerClick>,
    arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
    btns: Query<'_, '_, &TimePickerBtn>,
    mut pickers: Query<'_, '_, (&mut TimePickerState, &mut A11yNode)>,
    mut out: MessageWriter<'_, TimeSelected>,
    mut commands: Commands<'_, '_>,
) {
    if crate::touch::should_suppress_touch_click(
        trigger.pointer.id,
        trigger.entity,
        arena.as_deref(),
    ) {
        return;
    }
    let Ok(btn) = btns.get(trigger.entity) else {
        return;
    };
    let Ok((mut st, mut a11y)) = pickers.get_mut(btn.picker) else {
        return;
    };
    st.time = match btn.action {
        TimePickerAction::Hour(d) => st.time.step_hour(d),
        TimePickerAction::Minute(d) => st.time.step_minute(d),
        TimePickerAction::ToggleMeridiem => st.time.toggle_meridiem(),
    };
    a11y.value = Some(st.time.format_display(st.format));
    if let Some(sig) = st.bind {
        commands.set_signal(sig, st.time);
    }
    out.write(TimeSelected {
        picker: btn.picker,
        time: st.time,
    });
}

impl Widget for TimePicker {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let initial_str = self.initial.format_display(self.format);
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(8.0),
                padding: UiRect::axes(Val::Px(12.0), Val::Px(8.0)),
                ..default()
            },
            ThemedStyle {
                surface: Some(SurfaceRole::Container),
                border: Some(BorderRole::OutlineSubtle),
                radius: Some(RadiusRole::Lg),
                ..default()
            },
            TimePickerState {
                time: self.initial,
                format: self.format,
                minute_step: self.minute_step,
                bind: self.bind,
            },
            A11yNode::new(A11yRole::Group)
                .label(self.label)
                .value(initial_str.clone()),
        ));
        self.modifier.apply(&mut cmd);
        let picker_id = cmd.id();

        cmd.with_children(|row| {
            spawn_time_btn(
                row,
                picker_id,
                TimePickerAction::Hour(-1),
                "-h",
                "Previous hour",
            );
            spawn_time_btn(row, picker_id, TimePickerAction::Hour(1), "+h", "Next hour");
            row.spawn((
                Text::new(initial_str),
                ThemedStyle::text(TextRole::Numeric, InkRole::OnSurface),
                TimePickerReadout { picker: picker_id },
                Pickable::IGNORE,
            ));
            spawn_time_btn(
                row,
                picker_id,
                TimePickerAction::Minute(-self.minute_step),
                "-m",
                "Previous minute",
            );
            spawn_time_btn(
                row,
                picker_id,
                TimePickerAction::Minute(self.minute_step),
                "+m",
                "Next minute",
            );
            if self.format == ClockFormat::Hour12 {
                spawn_time_btn(
                    row,
                    picker_id,
                    TimePickerAction::ToggleMeridiem,
                    "AM/PM",
                    "Toggle AM or PM",
                );
            }
        });

        picker_id
    }
}

fn spawn_time_btn(
    row: &mut ChildSpawnerCommands<'_>,
    picker: Entity,
    action: TimePickerAction,
    glyph: &'static str,
    label: &'static str,
) {
    row.spawn((
        Button,
        Node {
            min_width: Val::Px(28.0),
            height: Val::Px(28.0),
            padding: UiRect::axes(Val::Px(6.0), Val::Px(2.0)),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        },
        TouchTargetMinimum {
            pointer_min: Vec2::splat(28.0),
            touch_min: Vec2::splat(MIN_TOUCH_TARGET_PX),
        },
        ThemedStyle {
            surface: Some(SurfaceRole::ContainerHigh),
            radius: Some(RadiusRole::Sm),
            force_borderless: true,
            ..default()
        },
        TimePickerBtn { picker, action },
        A11yNode::new(A11yRole::SpinButton).label(label),
        next_auto_tab_index(),
    ))
    .with_children(|b| {
        b.spawn((
            Text::new(glyph),
            ThemedStyle::text(TextRole::Caption, InkRole::OnSurface),
            Pickable::IGNORE,
        ));
    })
    .observe(on_time_picker_click);
}

pub(crate) fn sync_time_picker_visuals(
    pickers: Query<'_, '_, (Entity, &TimePickerState), Changed<TimePickerState>>,
    mut readouts: Query<'_, '_, (&TimePickerReadout, &mut Text)>,
) {
    for (id, st) in &pickers {
        let formatted = st.time.format_display(st.format);
        for (r, mut t) in &mut readouts {
            if r.picker == id && **t != formatted {
                (**t).clone_from(&formatted);
            }
        }
    }
}
