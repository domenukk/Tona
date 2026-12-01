//! Horizontal swipe pager & carousel ([`Carousel`], [`CarouselState`], [`CarouselPageChanged`]).

use bevy::{
    ecs::hierarchy::ChildSpawnerCommands,
    input::{ButtonState, keyboard::KeyboardInput},
    prelude::*,
};
use bevy_picking::prelude::PointerClick;
use vut_core::{A11yRole, MIN_TOUCH_TARGET_PX, TextDirection};

use crate::{
    Button,
    accessibility::A11yNode,
    environment::VutEnvironment,
    focus::{FocusManager, next_auto_tab_index},
    responsive::TextDirectionRes,
    signals::SignalCommandsExt,
    style::{HasModifier, Modifier},
    theme::{BorderRole, RadiusRole, SurfaceRole, ThemedStyle},
    touch::{TouchGestureMessage, TouchTargetMinimum},
    widget::{Widget, WidgetTuple},
};

/// Message emitted whenever a [`Carousel`] switches its active page.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct CarouselPageChanged {
    /// Carousel entity.
    pub carousel: Entity,
    /// Zero-based active page index.
    pub page: usize,
}

/// Live state for [`Carousel`] / horizontal swipe pager.
#[derive(Component, Debug, Clone, Copy)]
pub struct CarouselState {
    /// Current active page index.
    pub active_page: usize,
    /// Total number of pages.
    pub page_count: usize,
    /// Optional bound `Signal<usize>`.
    pub bind: Option<Entity>,
}

impl CarouselState {
    /// Advances or rewinds page clamped to `0..page_count`; returns `true` when page changed.
    pub fn step_page(&mut self, delta: isize) -> bool {
        if self.page_count == 0 {
            return false;
        }
        let next = self
            .active_page
            .saturating_add_signed(delta)
            .min(self.page_count - 1);
        if next == self.active_page {
            false
        } else {
            self.active_page = next;
            true
        }
    }
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct CarouselViewportMarker {
    pub carousel: Entity,
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct CarouselDotMarker {
    pub carousel: Entity,
    pub index: usize,
}

/// Horizontal swipe pager / carousel with `TouchGestureArena` horizontal swipe snapping,
/// RTL-aware keyboard Left/Right navigation, and clickable `48 dp` dot indicators.
#[derive(Debug)]
pub struct Carousel<P: WidgetTuple = ()> {
    /// Accessible label.
    pub label: String,
    /// Initial active page index.
    pub initial_page: usize,
    /// Explicit page count matching child slide containers.
    pub page_count: usize,
    /// Optional bound `Signal<usize>`.
    pub bind: Option<Entity>,
    /// Page widgets (one widget per page).
    pub pages: P,
    /// Style modifier.
    pub modifier: Modifier,
}

impl Carousel<()> {
    /// Creates a new carousel with `page_count` slides.
    #[must_use]
    pub fn new(label: impl Into<String>, page_count: usize) -> Self {
        Self {
            label: label.into(),
            initial_page: 0,
            page_count: page_count.max(1),
            bind: None,
            pages: (),
            modifier: Modifier::new(),
        }
    }
}

impl<P: WidgetTuple> Carousel<P> {
    /// Attaches page child widgets.
    #[must_use]
    pub fn pages<P2: WidgetTuple>(self, pages: P2) -> Carousel<P2> {
        Carousel {
            label: self.label,
            initial_page: self.initial_page,
            page_count: self.page_count,
            bind: self.bind,
            pages,
            modifier: self.modifier,
        }
    }

    /// Sets initial active page.
    #[must_use]
    pub fn initial_page(mut self, page: usize) -> Self {
        self.initial_page = page.min(self.page_count.saturating_sub(1));
        self
    }

    /// Binds active page index to a `Signal<usize>`.
    #[must_use]
    pub const fn bind(mut self, signal: Entity) -> Self {
        self.bind = Some(signal);
        self
    }
}

impl<P: WidgetTuple> HasModifier for Carousel<P> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_carousel_dot_click(
    trigger: On<'_, '_, PointerClick>,
    dots: Query<'_, '_, &CarouselDotMarker>,
    mut carousels: Query<'_, '_, (&mut CarouselState, &mut A11yNode)>,
    mut out: MessageWriter<'_, CarouselPageChanged>,
    mut commands: Commands<'_, '_>,
) {
    let Ok(dot) = dots.get(trigger.entity) else {
        return;
    };
    if let Ok((mut st, mut a11y)) = carousels.get_mut(dot.carousel)
        && dot.index < st.page_count
        && st.active_page != dot.index
    {
        st.active_page = dot.index;
        a11y.position_in_set = Some(dot.index + 1);
        if let Some(sig) = st.bind {
            commands.set_signal(sig, dot.index);
        }
        out.write(CarouselPageChanged {
            carousel: dot.carousel,
            page: dot.index,
        });
    }
}

impl<P: WidgetTuple> Widget for Carousel<P> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let active = self.initial_page.min(self.page_count.saturating_sub(1));
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                row_gap: Val::Px(10.0),
                ..default()
            },
            CarouselState {
                active_page: active,
                page_count: self.page_count,
                bind: self.bind,
            },
            A11yNode::new(A11yRole::Group)
                .label(self.label)
                .set_position(active + 1, self.page_count),
            next_auto_tab_index(),
        ));
        self.modifier.apply(&mut cmd);
        let carousel_id = cmd.id();

        cmd.with_children(|col| {
            col.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Stretch,
                    width: Val::Percent(100.0),
                    overflow: Overflow::clip(),
                    ..default()
                },
                ThemedStyle {
                    surface: Some(SurfaceRole::Container),
                    border: Some(BorderRole::OutlineSubtle),
                    radius: Some(RadiusRole::Lg),
                    ..default()
                },
                CarouselViewportMarker {
                    carousel: carousel_id,
                },
            ))
            .with_children(|viewport| {
                self.pages.spawn_all(viewport, env);
            });

            col.spawn(Node {
                flex_direction: FlexDirection::Row,
                width: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                column_gap: Val::Px(8.0),
                ..default()
            })
            .with_children(|dots| {
                for idx in 0..self.page_count {
                    let is_active = idx == active;
                    dots.spawn((
                        Button,
                        Node {
                            width: Val::Px(if is_active { 22.0 } else { 8.0 }),
                            height: Val::Px(8.0),
                            ..default()
                        },
                        TouchTargetMinimum {
                            pointer_min: Vec2::new(16.0, 16.0),
                            touch_min: Vec2::splat(MIN_TOUCH_TARGET_PX),
                        },
                        ThemedStyle {
                            surface: Some(if is_active {
                                SurfaceRole::Primary
                            } else {
                                SurfaceRole::ContainerHigh
                            }),
                            radius: Some(RadiusRole::Full),
                            force_borderless: true,
                            ..default()
                        },
                        CarouselDotMarker {
                            carousel: carousel_id,
                            index: idx,
                        },
                        A11yNode::new(A11yRole::Button)
                            .label(format!("Page {}", idx + 1))
                            .selected(is_active),
                        next_auto_tab_index(),
                    ))
                    .observe(on_carousel_dot_click);
                }
            });
        });

        carousel_id
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub(crate) fn handle_carousel_input(
    mut gestures: MessageReader<'_, '_, TouchGestureMessage>,
    mut keys: MessageReader<'_, '_, KeyboardInput>,
    focus_mgr: Option<Res<'_, FocusManager>>,
    dir: Option<Res<'_, TextDirectionRes>>,
    mut carousels: Query<'_, '_, (Entity, &mut CarouselState, &mut A11yNode)>,
    mut out: MessageWriter<'_, CarouselPageChanged>,
    mut commands: Commands<'_, '_>,
) {
    let is_rtl = dir.as_deref().is_some_and(|d| d.0 == TextDirection::Rtl);
    let mut touch_delta: isize = 0;
    for g in gestures.read() {
        if let TouchGestureMessage::DragEnded {
            velocity,
            vertical: false,
            ..
        } = *g
            && velocity.x.abs() > 140.0
        {
            let dir_sign = if velocity.x < 0.0 { 1 } else { -1 };
            touch_delta = if is_rtl { -dir_sign } else { dir_sign };
        }
    }

    let focused = focus_mgr.and_then(|fm| fm.focused_entity);
    let mut key_delta: isize = 0;
    for ev in keys.read() {
        if ev.state != ButtonState::Pressed {
            continue;
        }
        match ev.key_code {
            KeyCode::ArrowRight => key_delta = if is_rtl { -1 } else { 1 },
            KeyCode::ArrowLeft => key_delta = if is_rtl { 1 } else { -1 },
            _ => {}
        }
    }

    for (entity, mut st, mut a11y) in &mut carousels {
        let delta = if touch_delta != 0 {
            touch_delta
        } else if focused == Some(entity) {
            key_delta
        } else {
            0
        };
        if delta != 0 && st.step_page(delta) {
            a11y.position_in_set = Some(st.active_page + 1);
            if let Some(sig) = st.bind {
                commands.set_signal(sig, st.active_page);
            }
            out.write(CarouselPageChanged {
                carousel: entity,
                page: st.active_page,
            });
        }
    }
}

type CarouselChangedQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static CarouselState),
    Or<(Added<CarouselState>, Changed<CarouselState>)>,
>;

pub(crate) fn sync_carousel_visuals(
    carousels: CarouselChangedQuery<'_, '_>,
    viewports: Query<'_, '_, (&CarouselViewportMarker, &Children)>,
    mut slide_nodes: Query<'_, '_, &mut Node, Without<CarouselDotMarker>>,
    mut dots: Query<
        '_,
        '_,
        (
            &CarouselDotMarker,
            &mut Node,
            &mut ThemedStyle,
            &mut A11yNode,
        ),
    >,
) {
    for (id, st) in &carousels {
        for (vp, children) in &viewports {
            if vp.carousel != id {
                continue;
            }
            for (idx, child) in children.iter().enumerate() {
                if let Ok(mut node) = slide_nodes.get_mut(child) {
                    let next = if idx == st.active_page {
                        Display::Flex
                    } else {
                        Display::None
                    };
                    if node.as_ref().display != next {
                        node.display = next;
                    }
                    if node.as_ref().width == Val::Auto {
                        node.width = Val::Percent(100.0);
                    }
                }
            }
        }
        for (dot, mut node, mut style, mut a11y) in &mut dots {
            if dot.carousel == id {
                let active = dot.index == st.active_page;
                let next_w = Val::Px(if active { 22.0 } else { 8.0 });
                if node.as_ref().width != next_w {
                    node.width = next_w;
                }
                let next_surf = Some(if active {
                    SurfaceRole::Primary
                } else {
                    SurfaceRole::ContainerHigh
                });
                if style.as_ref().surface != next_surf {
                    style.surface = next_surf;
                }
                if a11y.as_ref().is_selected != active {
                    a11y.is_selected = active;
                }
            }
        }
    }
}
