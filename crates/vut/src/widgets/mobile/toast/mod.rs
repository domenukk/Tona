//! Safe-area-aware snackbar / toast queue ([`ToastHost`], [`ToastQueue`], [`ToastRequest`]).

use alloc::collections::VecDeque;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use bevy_picking::prelude::PointerClick;
use vut_core::{A11yLivePriority, A11yRole, MIN_TOUCH_TARGET_PX, TextRole};

use crate::{
    Button,
    accessibility::{A11yAnnouncer, A11yNode},
    environment::VutEnvironment,
    focus::{FocusActivate, next_auto_tab_index},
    responsive::HostInsets,
    style::{HasModifier, Modifier},
    theme::{InkRole, RadiusRole, SurfaceRole, ThemedStyle},
    touch::{SwipeDismissible, TouchTargetMinimum},
    widget::Widget,
};

const MAX_TOAST_QUEUE: usize = 16;
const DEFAULT_TOAST_DURATION_SECS: f32 = 3.5;

/// Visual severity for a queued [`ToastRequest`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToastSeverity {
    /// Informational toast.
    #[default]
    Info,
    /// Success confirmation.
    Success,
    /// Warning notice.
    Warning,
    /// Error / failure alert (announced assertively to screen readers).
    Error,
}

/// Queued snackbar/toast notification payload.
#[derive(Debug, Clone, PartialEq)]
pub struct ToastRequest {
    /// Unique identifier or tag (returned in [`ToastActionTriggered`]).
    pub id: String,
    /// Human-readable notification copy.
    pub message: String,
    /// Visual tone and live-region priority.
    pub severity: ToastSeverity,
    /// Auto-dismiss duration in seconds.
    pub duration_secs: f32,
    /// Optional action button label (e.g., `"Undo"`).
    pub action_label: Option<String>,
}

impl ToastRequest {
    /// Creates an informational toast with default duration.
    #[must_use]
    pub fn info(id: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            message: message.into(),
            severity: ToastSeverity::Info,
            duration_secs: DEFAULT_TOAST_DURATION_SECS,
            action_label: None,
        }
    }

    /// Sets severity tone.
    #[must_use]
    pub const fn severity(mut self, severity: ToastSeverity) -> Self {
        self.severity = severity;
        self
    }

    /// Attaches an interactive action button (e.g., `"Undo"`).
    #[must_use]
    pub fn with_action(mut self, label: impl Into<String>) -> Self {
        self.action_label = Some(label.into());
        self
    }
}

/// Message emitted when a user clicks or activates a snackbar action button.
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct ToastActionTriggered {
    /// Toast request ID.
    pub id: String,
}

/// Global bounded queue driving [`ToastHost`].
#[derive(Resource, Debug, Default)]
pub struct ToastQueue {
    pending: VecDeque<ToastRequest>,
    /// Currently displayed toast and remaining lifetime in seconds.
    pub active: Option<(ToastRequest, f32)>,
}

impl ToastQueue {
    /// Enqueues a new toast/snackbar notification.
    pub fn push(&mut self, req: ToastRequest) {
        if self.pending.len() >= MAX_TOAST_QUEUE {
            self.pending.pop_front();
        }
        self.pending.push_back(req);
    }

    /// Dismisses the currently displayed toast immediately.
    pub fn dismiss_active(&mut self) {
        self.active = None;
    }
}

/// Marker identifying the [`ToastHost`] banner entity.
#[derive(Component, Debug)]
pub struct ToastHostMarker;

#[derive(Component, Debug)]
pub(crate) struct ToastHostMessageText;

#[derive(Component, Debug)]
pub(crate) struct ToastHostActionButton;

#[derive(Component, Debug)]
pub(crate) struct ToastHostActionText;

/// Safe-area-aware snackbar / toast host rendering queued [`ToastQueue`] notifications with
/// auto-dismiss timers, horizontal swipe-to-dismiss, optional Undo action, and `A11yAnnouncer`.
#[derive(Debug, Default)]
pub struct ToastHost {
    /// Style modifier.
    pub modifier: Modifier,
}

impl ToastHost {
    /// Creates a new toast host overlay.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            modifier: Modifier::new(),
        }
    }
}

impl HasModifier for ToastHost {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

fn on_toast_action_click(
    trigger: On<'_, '_, PointerClick>,
    arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
    mut queue: ResMut<'_, ToastQueue>,
    mut out: MessageWriter<'_, ToastActionTriggered>,
) {
    if crate::touch::should_suppress_touch_click(
        trigger.pointer.id,
        trigger.entity,
        arena.as_deref(),
    ) {
        return;
    }
    if let Some((req, _)) = queue.active.take() {
        out.write(ToastActionTriggered { id: req.id });
    }
}

fn on_toast_action_activate(
    _: On<'_, '_, FocusActivate>,
    mut queue: ResMut<'_, ToastQueue>,
    mut out: MessageWriter<'_, ToastActionTriggered>,
) {
    if let Some((req, _)) = queue.active.take() {
        out.write(ToastActionTriggered { id: req.id });
    }
}

impl Widget for ToastHost {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(24.0),
                left: Val::Px(16.0),
                right: Val::Px(16.0),
                margin: UiRect::horizontal(Val::Auto),
                max_width: Val::Px(460.0),
                padding: UiRect::axes(Val::Px(16.0), Val::Px(10.0)),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                column_gap: Val::Px(12.0),
                display: Display::None,
                ..default()
            },
            ZIndex(620),
            ThemedStyle {
                surface: Some(SurfaceRole::Inverse),
                radius: Some(RadiusRole::Md),
                elevation: Some(4),
                force_borderless: true,
                ..default()
            },
            SwipeDismissible::horizontal(320.0),
            ToastHostMarker,
            A11yNode::new(A11yRole::Alert)
                .label("Notification")
                .live(A11yLivePriority::Polite),
        ));
        self.modifier.apply(&mut cmd);

        cmd.with_children(|bar| {
            bar.spawn((
                Text::new(""),
                ThemedStyle::text(TextRole::Label, InkRole::OnInverse),
                ToastHostMessageText,
                Pickable::IGNORE,
            ));
            bar.spawn((
                Button,
                Node {
                    min_height: Val::Px(32.0),
                    padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    display: Display::None,
                    ..default()
                },
                TouchTargetMinimum {
                    pointer_min: Vec2::new(56.0, 32.0),
                    touch_min: Vec2::new(64.0, MIN_TOUCH_TARGET_PX),
                },
                ThemedStyle {
                    surface: Some(SurfaceRole::Primary),
                    radius: Some(RadiusRole::Full),
                    force_borderless: true,
                    ..default()
                },
                ToastHostActionButton,
                A11yNode::new(A11yRole::Button).label("Toast action"),
                next_auto_tab_index(),
            ))
            .with_children(|btn| {
                btn.spawn((
                    Text::new(""),
                    ThemedStyle::text(TextRole::Caption, InkRole::OnPrimary),
                    ToastHostActionText,
                    Pickable::IGNORE,
                ));
            })
            .observe(on_toast_action_click)
            .observe(on_toast_action_activate);
        });

        cmd.id()
    }
}

type ToastMsgTextQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut Text, &'static mut ThemedStyle),
    (
        With<ToastHostMessageText>,
        Without<ToastHostActionText>,
        Without<ToastHostMarker>,
    ),
>;

#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct ToastHostQueries<'w, 's> {
    hosts: Query<
        'w,
        's,
        (
            &'static mut Node,
            &'static mut ThemedStyle,
            &'static mut A11yNode,
            &'static mut SwipeDismissible,
        ),
        With<ToastHostMarker>,
    >,
    msg_texts: ToastMsgTextQuery<'w, 's>,
    action_btns:
        Query<'w, 's, &'static mut Node, (With<ToastHostActionButton>, Without<ToastHostMarker>)>,
    action_texts: Query<'w, 's, &'static mut Text, With<ToastHostActionText>>,
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub(crate) fn update_toast_host(
    time: Res<'_, Time>,
    insets: Option<Res<'_, HostInsets>>,
    mut queue: ResMut<'_, ToastQueue>,
    mut announcer: Option<ResMut<'_, A11yAnnouncer>>,
    mut q: ToastHostQueries<'_, '_>,
) {
    let raw_dt = time.delta_secs();
    let dt = if raw_dt.is_finite() {
        raw_dt.clamp(0.0, 0.1)
    } else {
        0.0
    };
    if queue.as_ref().active.is_some()
        && let Some((_, ref mut rem)) = queue.active
    {
        *rem -= dt;
        if *rem <= 0.0 {
            queue.active = None;
        }
    }
    if queue.as_ref().active.is_none()
        && !queue.as_ref().pending.is_empty()
        && let Some(next) = queue.pending.pop_front()
    {
        if let Some(ref mut a) = announcer {
            if next.severity == ToastSeverity::Error {
                a.0.assertive(next.message.clone());
            } else {
                a.0.polite(next.message.clone());
            }
        }
        let dur = next.duration_secs.max(0.5);
        queue.active = Some((next, dur));
    }

    let bottom_inset = insets.as_ref().map_or(24.0, |i| {
        24.0 + i.safe_area.bottom.max(i.keyboard.height_px)
    });
    let target_bottom = Val::Px(bottom_inset);

    for (mut node, mut style, mut a11y, mut swipe) in &mut q.hosts {
        if swipe.as_ref().state.offset_px >= swipe.as_ref().state.travel_px * 0.85 {
            queue.active = None;
            swipe.state.offset_px = 0.0;
        }
        if node.as_ref().bottom != target_bottom {
            node.bottom = target_bottom;
        }
        if let Some((ref req, _)) = queue.as_ref().active {
            if node.as_ref().display != Display::Flex {
                node.display = Display::Flex;
            }
            let (surface, border, text_ink) = match req.severity {
                ToastSeverity::Info => (SurfaceRole::Inverse, None, InkRole::OnInverse),
                ToastSeverity::Success => (
                    SurfaceRole::ContainerHigh,
                    Some(crate::theme::BorderRole::Primary),
                    InkRole::OnSurface,
                ),
                ToastSeverity::Warning => (
                    SurfaceRole::ContainerHigh,
                    Some(crate::theme::BorderRole::Outline),
                    InkRole::Warning,
                ),
                ToastSeverity::Error => (
                    SurfaceRole::Danger,
                    Some(crate::theme::BorderRole::Danger),
                    InkRole::OnDanger,
                ),
            };
            let target_surface = Some(surface);
            let target_borderless = border.is_none();
            if style.as_ref().surface != target_surface
                || style.as_ref().border != border
                || style.as_ref().force_borderless != target_borderless
            {
                style.surface = target_surface;
                style.border = border;
                style.force_borderless = target_borderless;
            }
            if a11y.as_ref().label.as_deref() != Some(req.message.as_str()) {
                a11y.label = Some(req.message.clone());
            }
            let target_ink = Some(text_ink);
            for (mut t, mut t_style) in &mut q.msg_texts {
                if t.as_ref().0 != req.message {
                    t.0.clone_from(&req.message);
                }
                if t_style.as_ref().ink != target_ink {
                    t_style.ink = target_ink;
                }
            }
            let desired_btn_disp = if req.action_label.is_some() {
                Display::Flex
            } else {
                Display::None
            };
            for mut btn_node in &mut q.action_btns {
                if btn_node.as_ref().display != desired_btn_disp {
                    btn_node.display = desired_btn_disp;
                }
            }
            if let Some(ref act) = req.action_label {
                for mut at in &mut q.action_texts {
                    if at.as_ref().0 != *act {
                        at.0.clone_from(act);
                    }
                }
            }
        } else if node.as_ref().display != Display::None {
            node.display = Display::None;
        }
    }
}
