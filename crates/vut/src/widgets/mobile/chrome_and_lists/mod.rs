//! Mobile & hybrid navigation chrome and list rows: [`AppBar`], [`ListTile`], and [`PullToRefreshBar`].

use alloc::borrow::Cow;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use bevy_picking::prelude::PointerClick;
use vut_core::{A11yRole, CornerEdges, IconGlyph, MIN_TOUCH_TARGET_PX, TextRole};

use crate::{
    Button, Interaction,
    accessibility::A11yNode,
    environment::VutEnvironment,
    focus::{FocusActivate, next_auto_tab_index},
    responsive::SafeAreaNode,
    scroll::{PullToRefreshPhase, PullToRefreshState},
    style::{HasModifier, Modifier},
    surfaces::VutIconSurface,
    theme::{BorderRole, InkRole, RadiusRole, SurfaceRole, ThemedStyle},
    touch::TouchTargetMinimum,
    widget::{Widget, WidgetTuple},
};

const APP_BAR_HEIGHT_PX: f32 = 56.0;
const APP_BAR_ICON_PX: f32 = 18.0;
const LIST_TILE_MIN_H_PX: f32 = 52.0;

/// Message emitted when the leading back/menu button of an [`AppBar`] is activated.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppBarBackPressed {
    /// App bar entity.
    pub app_bar: Entity,
}

#[derive(Component, Debug, Clone, Copy)]
struct AppBarBackButton {
    app_bar: Entity,
}

/// Mobile & hybrid top navigation bar with top safe-area inset, optional back button,
/// title/subtitle, and trailing action widgets.
#[derive(Debug)]
pub struct AppBar<T: WidgetTuple = ()> {
    /// Primary bar title.
    pub title: String,
    /// Optional secondary subtitle line.
    pub subtitle: Option<String>,
    /// Optional leading icon (e.g., `IconGlyph::ChevronLeft` for back navigation).
    pub leading_icon: Option<IconGlyph>,
    /// Accessible label for the leading button.
    pub leading_label: String,
    /// Enables frosted glass backdrop instead of flat surface + bottom hairline.
    pub frosted: bool,
    /// Trailing action widgets.
    pub trailing: T,
    /// Style modifier.
    pub modifier: Modifier,
}

impl AppBar<()> {
    /// Creates a new top app bar with `title`.
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            subtitle: None,
            leading_icon: None,
            leading_label: "Back".to_owned(),
            frosted: false,
            trailing: (),
            modifier: Modifier::new(),
        }
    }
}

impl<T: WidgetTuple> AppBar<T> {
    /// Sets an optional subtitle beneath the title.
    #[must_use]
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    /// Enables a `48 dp` leading back button (`IconGlyph::ChevronLeft`).
    #[must_use]
    pub fn with_back_button(mut self) -> Self {
        self.leading_icon = Some(IconGlyph::ChevronLeft);
        self.leading_label.clear();
        self.leading_label.push_str("Back");
        self
    }

    /// Sets a custom leading action icon and accessible label.
    #[must_use]
    pub fn leading(mut self, icon: IconGlyph, label: impl Into<String>) -> Self {
        self.leading_icon = Some(icon);
        self.leading_label = label.into();
        self
    }

    /// Enables frosted glass chrome (`true`) vs flat surface (`false`).
    #[must_use]
    pub const fn frosted(mut self, frosted: bool) -> Self {
        self.frosted = frosted;
        self
    }

    /// Attaches trailing action widgets on the end side of the app bar.
    #[must_use]
    pub fn trailing<T2: WidgetTuple>(self, trailing: T2) -> AppBar<T2> {
        AppBar {
            title: self.title,
            subtitle: self.subtitle,
            leading_icon: self.leading_icon,
            leading_label: self.leading_label,
            frosted: self.frosted,
            trailing,
            modifier: self.modifier,
        }
    }
}

impl<T: WidgetTuple> HasModifier for AppBar<T> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_app_bar_back_click(
    trigger: On<'_, '_, PointerClick>,
    arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
    btns: Query<'_, '_, &AppBarBackButton>,
    mut out: MessageWriter<'_, AppBarBackPressed>,
) {
    if crate::touch::should_suppress_touch_click(
        trigger.pointer.id,
        trigger.entity,
        arena.as_deref(),
    ) {
        return;
    }
    if let Ok(btn) = btns.get(trigger.entity) {
        out.write(AppBarBackPressed {
            app_bar: btn.app_bar,
        });
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_app_bar_back_activate(
    trigger: On<'_, '_, FocusActivate>,
    btns: Query<'_, '_, &AppBarBackButton>,
    mut out: MessageWriter<'_, AppBarBackPressed>,
) {
    if let Ok(btn) = btns.get(trigger.target) {
        out.write(AppBarBackPressed {
            app_bar: btn.app_bar,
        });
    }
}

fn spawn_app_bar_leading_btn(
    left: &mut ChildSpawnerCommands<'_>,
    app_bar: Entity,
    icon: IconGlyph,
    label: String,
) {
    left.spawn((
        Button,
        Node {
            width: Val::Px(36.0),
            height: Val::Px(36.0),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        },
        TouchTargetMinimum {
            pointer_min: Vec2::splat(36.0),
            touch_min: Vec2::splat(MIN_TOUCH_TARGET_PX),
        },
        ThemedStyle {
            surface: Some(SurfaceRole::Transparent),
            radius: Some(RadiusRole::Full),
            interactive_state_layer: true,
            force_borderless: true,
            ..default()
        },
        AppBarBackButton { app_bar },
        A11yNode::new(A11yRole::Button).label(label),
        next_auto_tab_index(),
    ))
    .with_children(|btn| {
        btn.spawn((
            Node {
                width: Val::Px(APP_BAR_ICON_PX),
                height: Val::Px(APP_BAR_ICON_PX),
                ..default()
            },
            VutIconSurface {
                glyph: Some(icon),
                ink: InkRole::OnSurface,
                color_override: None,
                stroke: 0.12,
                mirror_in_rtl: true,
                opacity: 1.0,
            },
            Pickable::IGNORE,
        ));
    })
    .observe(on_app_bar_back_click)
    .observe(on_app_bar_back_activate);
}

impl<T: WidgetTuple> Widget for AppBar<T> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let style = if self.frosted {
            ThemedStyle {
                corner_edges: CornerEdges::None,
                ..ThemedStyle::glass(2)
            }
        } else {
            ThemedStyle {
                surface: Some(SurfaceRole::Container),
                border: Some(BorderRole::OutlineSubtle),
                corner_edges: CornerEdges::None,
                ..default()
            }
        };

        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Row,
                width: Val::Percent(100.0),
                min_height: Val::Px(APP_BAR_HEIGHT_PX),
                padding: UiRect::axes(Val::Px(12.0), Val::Px(8.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                column_gap: Val::Px(10.0),
                ..default()
            },
            SafeAreaNode {
                base_padding: 12.0,
                avoid_keyboard: false,
            },
            style,
            A11yNode::new(A11yRole::Toolbar).label(self.title.clone()),
        ));
        #[cfg(feature = "glass")]
        if self.frosted {
            cmd.insert(crate::surfaces::GlassSurface::frosted(2));
        }
        self.modifier.apply(&mut cmd);
        let app_bar = cmd.id();

        cmd.with_children(|bar| {
            bar.spawn(Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(8.0),
                flex_grow: 1.0,
                ..default()
            })
            .with_children(|left| {
                if let Some(icon) = self.leading_icon {
                    spawn_app_bar_leading_btn(left, app_bar, icon, self.leading_label);
                }

                left.spawn(Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(1.0),
                    ..default()
                })
                .with_children(|titles| {
                    titles.spawn((
                        Text::new(self.title),
                        ThemedStyle::text(TextRole::Title, InkRole::OnSurface),
                        Pickable::IGNORE,
                    ));
                    if let Some(sub) = self.subtitle {
                        titles.spawn((
                            Text::new(sub),
                            ThemedStyle::text(TextRole::Caption, InkRole::OnSurfaceMuted),
                            Pickable::IGNORE,
                        ));
                    }
                });
            });

            bar.spawn(Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(10.0),
                margin: UiRect::right(Val::Px(4.0)),
                ..default()
            })
            .with_children(|right| {
                self.trailing.spawn_all(right, env);
            });
        });

        app_bar
    }
}

/// Trailing indicator shown on the end side of a [`ListTile`] / settings row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ListTileTrailing {
    /// No trailing ornament.
    #[default]
    None,
    /// Disclosure chevron (mirrors automatically in RTL).
    Chevron,
    /// Secondary value readout plus disclosure chevron (e.g., `"English >"`).
    ValueWithChevron(String),
    /// Plain trailing status or value text.
    Value(String),
    /// Compact pill badge (e.g., `"3"` or `"New"`).
    Badge(String),
}

/// Message emitted when a [`ListTile`] / settings row is tapped or keyboard-activated.
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct ListTileActivated {
    /// Activated list tile entity.
    pub tile: Entity,
    /// Identifier string configured on the tile.
    pub id: String,
}

#[derive(Component, Debug, Clone)]
struct ListTileMarker {
    id: String,
}

/// Standard mobile & desktop settings row (`>= 48 dp` touch ergonomics, leading icon,
/// title + subtitle, trailing value/chevron/badge, RTL-aware).
#[derive(Debug)]
pub struct ListTile {
    /// Action identifier emitted in [`ListTileActivated`] (borrows static literals with zero heap allocation).
    pub id: Cow<'static, str>,
    /// Primary row title (borrows static literals with zero heap allocation).
    pub title: Cow<'static, str>,
    /// Optional muted subtitle (borrows static literals with zero heap allocation).
    pub subtitle: Option<Cow<'static, str>>,
    /// Optional leading vector icon.
    pub icon: Option<IconGlyph>,
    /// Trailing accessory.
    pub trailing: ListTileTrailing,
    /// Style modifier.
    pub modifier: Modifier,
}

impl ListTile {
    /// Creates a new interactive list tile / settings row.
    #[must_use]
    pub fn new(id: impl Into<Cow<'static, str>>, title: impl Into<Cow<'static, str>>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            subtitle: None,
            icon: None,
            trailing: ListTileTrailing::None,
            modifier: Modifier::new(),
        }
    }

    /// Sets an optional secondary subtitle line.
    #[must_use]
    pub fn subtitle(mut self, subtitle: impl Into<Cow<'static, str>>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    /// Sets an optional leading icon.
    #[must_use]
    pub const fn icon(mut self, icon: IconGlyph) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Configures the trailing ornament (chevron, value, or pill badge).
    #[must_use]
    pub fn trailing(mut self, trailing: ListTileTrailing) -> Self {
        self.trailing = trailing;
        self
    }
}

impl HasModifier for ListTile {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_list_tile_click(
    trigger: On<'_, '_, PointerClick>,
    tiles: Query<'_, '_, &ListTileMarker>,
    arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
    mut out: MessageWriter<'_, ListTileActivated>,
) {
    if crate::touch::should_suppress_touch_click(
        trigger.pointer.id,
        trigger.entity,
        arena.as_deref(),
    ) {
        return;
    }
    if let Ok(m) = tiles.get(trigger.entity) {
        out.write(ListTileActivated {
            tile: trigger.entity,
            id: m.id.clone(),
        });
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_list_tile_activate(
    trigger: On<'_, '_, FocusActivate>,
    tiles: Query<'_, '_, &ListTileMarker>,
    mut out: MessageWriter<'_, ListTileActivated>,
) {
    if let Ok(m) = tiles.get(trigger.target) {
        out.write(ListTileActivated {
            tile: trigger.target,
            id: m.id.clone(),
        });
    }
}

fn spawn_list_tile_trailing(row: &mut ChildSpawnerCommands<'_>, trailing: ListTileTrailing) {
    match trailing {
        ListTileTrailing::None => {}
        ListTileTrailing::Chevron => {
            spawn_chevron(row);
        }
        ListTileTrailing::Value(val) => {
            row.spawn((
                Text::new(val),
                ThemedStyle::text(TextRole::BodySm, InkRole::OnSurfaceMuted),
                Pickable::IGNORE,
            ));
        }
        ListTileTrailing::ValueWithChevron(val) => {
            row.spawn(Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(6.0),
                ..default()
            })
            .with_children(|g| {
                g.spawn((
                    Text::new(val),
                    ThemedStyle::text(TextRole::BodySm, InkRole::OnSurfaceMuted),
                    Pickable::IGNORE,
                ));
                spawn_chevron(g);
            });
        }
        ListTileTrailing::Badge(label) => {
            row.spawn((
                Node {
                    padding: UiRect::axes(Val::Px(8.0), Val::Px(2.0)),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                ThemedStyle {
                    surface: Some(SurfaceRole::PrimarySoft),
                    radius: Some(RadiusRole::Full),
                    force_borderless: true,
                    ..default()
                },
                Pickable::IGNORE,
            ))
            .with_children(|pill| {
                pill.spawn((
                    Text::new(label),
                    ThemedStyle::text(TextRole::Caption, InkRole::Accent),
                    Pickable::IGNORE,
                ));
            });
        }
    }
}

fn spawn_chevron(parent: &mut ChildSpawnerCommands<'_>) {
    parent.spawn((
        Node {
            width: Val::Px(14.0),
            height: Val::Px(14.0),
            flex_shrink: 0.0,
            ..default()
        },
        VutIconSurface {
            glyph: Some(IconGlyph::ChevronRight),
            ink: InkRole::OnSurfaceMuted,
            color_override: None,
            stroke: 0.13,
            mirror_in_rtl: true,
            opacity: 1.0,
        },
        Pickable::IGNORE,
    ));
}

impl Widget for ListTile {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let mut a11y = A11yNode::new(A11yRole::Button).label(self.title.as_ref());
        if let Some(ref sub) = self.subtitle {
            a11y = a11y.hint(sub.as_ref());
        }
        let mut cmd = parent.spawn((
            Button,
            Node {
                flex_direction: FlexDirection::Row,
                width: Val::Percent(100.0),
                min_height: Val::Px(LIST_TILE_MIN_H_PX),
                padding: UiRect::axes(Val::Px(14.0), Val::Px(10.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                column_gap: Val::Px(12.0),
                ..default()
            },
            TouchTargetMinimum {
                pointer_min: Vec2::new(120.0, 44.0),
                touch_min: Vec2::new(120.0, MIN_TOUCH_TARGET_PX),
            },
            Interaction::None,
            ThemedStyle {
                surface: Some(SurfaceRole::Container),
                radius: Some(RadiusRole::Md),
                interactive_state_layer: true,
                force_borderless: true,
                ..default()
            },
            ListTileMarker {
                id: self.id.into_owned(),
            },
            a11y,
            next_auto_tab_index(),
        ));
        self.modifier.apply(&mut cmd);

        cmd.with_children(|row| {
            row.spawn(Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(12.0),
                flex_grow: 1.0,
                ..default()
            })
            .with_children(|lead| {
                if let Some(glyph) = self.icon {
                    lead.spawn((
                        Node {
                            width: Val::Px(20.0),
                            height: Val::Px(20.0),
                            flex_shrink: 0.0,
                            ..default()
                        },
                        VutIconSurface {
                            glyph: Some(glyph),
                            ink: InkRole::Accent,
                            color_override: None,
                            stroke: 0.12,
                            mirror_in_rtl: false,
                            opacity: 1.0,
                        },
                        Pickable::IGNORE,
                    ));
                }
                lead.spawn(Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(2.0),
                    ..default()
                })
                .with_children(|col| {
                    col.spawn((
                        Text::new(self.title.into_owned()),
                        ThemedStyle::text(TextRole::Label, InkRole::OnSurface),
                        Pickable::IGNORE,
                    ));
                    if let Some(sub) = self.subtitle {
                        col.spawn((
                            Text::new(sub.into_owned()),
                            ThemedStyle::text(TextRole::Caption, InkRole::OnSurfaceMuted),
                            Pickable::IGNORE,
                        ));
                    }
                });
            });
            spawn_list_tile_trailing(row, self.trailing);
        });

        cmd.observe(on_list_tile_click)
            .observe(on_list_tile_activate);
        cmd.id()
    }
}

/// Visual pull-to-refresh indicator header bound to a scrollable entity's [`PullToRefreshState`].
#[derive(Component, Debug, Clone, Copy)]
pub struct PullToRefreshIndicator {
    /// Scrollable container entity carrying [`PullToRefreshState`].
    pub target_scroll: Entity,
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct PullToRefreshLabel {
    pub indicator: Entity,
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct PullToRefreshFill {
    pub indicator: Entity,
}

/// Visual pull-to-refresh header bar displaying pull progress, armed release cue, and refreshing status.
#[derive(Debug)]
pub struct PullToRefreshBar {
    /// Scrollable entity carrying [`PullToRefreshState`].
    pub target_scroll: Entity,
    /// Style modifier.
    pub modifier: Modifier,
}

impl PullToRefreshBar {
    /// Creates a visual pull-to-refresh header bound to `target_scroll`.
    #[must_use]
    pub const fn new(target_scroll: Entity) -> Self {
        Self {
            target_scroll,
            modifier: Modifier::new(),
        }
    }
}

impl HasModifier for PullToRefreshBar {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for PullToRefreshBar {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                padding: UiRect::axes(Val::Px(14.0), Val::Px(8.0)),
                row_gap: Val::Px(4.0),
                align_items: AlignItems::Center,
                display: Display::None,
                ..default()
            },
            ThemedStyle {
                surface: Some(SurfaceRole::ContainerLow),
                radius: Some(RadiusRole::Sm),
                force_borderless: true,
                ..default()
            },
            PullToRefreshIndicator {
                target_scroll: self.target_scroll,
            },
            A11yNode::new(A11yRole::Status)
                .label("Pull to refresh")
                .live(vut_core::A11yLivePriority::Polite),
        ));
        self.modifier.apply(&mut cmd);
        let indicator = cmd.id();

        cmd.with_children(|bar| {
            bar.spawn((
                Text::new("Pull to refresh"),
                ThemedStyle::text(TextRole::Caption, InkRole::OnSurfaceMuted),
                PullToRefreshLabel { indicator },
                Pickable::IGNORE,
            ));
            bar.spawn((
                Node {
                    width: Val::Px(96.0),
                    height: Val::Px(3.0),
                    overflow: Overflow::clip(),
                    ..default()
                },
                ThemedStyle {
                    surface: Some(SurfaceRole::Sunken),
                    radius: Some(RadiusRole::Full),
                    force_borderless: true,
                    ..default()
                },
                Pickable::IGNORE,
            ))
            .with_children(|track| {
                track.spawn((
                    Node {
                        width: Val::Percent(0.0),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                    ThemedStyle {
                        surface: Some(SurfaceRole::Primary),
                        radius: Some(RadiusRole::Full),
                        force_borderless: true,
                        ..default()
                    },
                    PullToRefreshFill { indicator },
                    Pickable::IGNORE,
                ));
            });
        });

        indicator
    }
}

/// Synchronizes [`PullToRefreshBar`] visibility, label text, and progress fill from [`PullToRefreshState`].
pub(crate) fn sync_pull_to_refresh_bars(
    states: Query<'_, '_, &PullToRefreshState>,
    mut bars: Query<'_, '_, (Entity, &PullToRefreshIndicator, &mut Node)>,
    mut labels: Query<'_, '_, (&PullToRefreshLabel, &mut Text)>,
    mut fills: Query<'_, '_, (&PullToRefreshFill, &mut Node), Without<PullToRefreshIndicator>>,
) {
    for (bar_entity, ind, mut node) in &mut bars {
        let Ok(state) = states.get(ind.target_scroll) else {
            continue;
        };
        let next_disp = if state.phase == PullToRefreshPhase::Idle {
            Display::None
        } else {
            Display::Flex
        };
        if node.as_ref().display != next_disp {
            node.display = next_disp;
        }
        let label_str = match state.phase {
            PullToRefreshPhase::Idle | PullToRefreshPhase::Pulling => "Pull to refresh",
            PullToRefreshPhase::Armed => "Release to refresh",
            PullToRefreshPhase::Refreshing => "Refreshing...",
        };
        for (lbl, mut text) in &mut labels {
            if lbl.indicator == bar_entity && **text != label_str {
                (**text).clear();
                (**text).push_str(label_str);
            }
        }
        let pct = (state.progress.clamp(0.0, 1.0)) * 100.0;
        for (fill, mut fill_node) in &mut fills {
            if fill.indicator == bar_entity {
                fill_node.width = Val::Percent(pct);
            }
        }
    }
}
