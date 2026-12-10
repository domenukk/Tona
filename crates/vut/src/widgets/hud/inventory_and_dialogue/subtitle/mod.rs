//! WCAG-AAA edge-faded cinematic dialogue [`SubtitleBox`] and timed [`SubtitleQueue`].

use alloc::collections::VecDeque;
use core::fmt::Write as _;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut_core::{
    A11yLivePriority, A11yRole, EdgeFadeSpec, RgbaColor, ShapeContour, StylizedSurfaceSpec,
};

use crate::{
    accessibility::{A11yAnnouncer, A11yNode},
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    surfaces::ContourSurface,
    theme::{InkRole, SurfaceRole, ThemedStyle},
    widget::Widget,
};

const MAX_SUBTITLE_QUEUE: usize = 16;
const SUBTITLE_DEFAULT_BOTTOM_PX: f32 = 108.0;
const SUBTITLE_EDGE_FADE_RATIO: f32 = 0.22;
const SUBTITLE_SCRIM_FILL: RgbaColor = RgbaColor::new(0.025, 0.032, 0.052, 0.86);

/// Accessible subtitle text scale presets for [`SubtitleBox`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SubtitleScale {
    /// Compact `14 px` subtitles.
    Small,
    /// Standard `17 px` subtitles.
    #[default]
    Medium,
    /// Large `21 px` accessibility subtitles.
    Large,
    /// Extra-large `26 px` accessibility subtitles.
    ExtraLarge,
}

impl SubtitleScale {
    const fn font_px(self) -> f32 {
        match self {
            Self::Small => 14.0,
            Self::Medium => 17.0,
            Self::Large => 21.0,
            Self::ExtraLarge => 26.0,
        }
    }
}

/// Single timed dialogue / closed-caption subtitle line.
#[derive(Debug, Clone, PartialEq)]
pub struct SubtitleEntry {
    /// Speaker display name (e.g., `"Navigator"`).
    pub speaker: String,
    /// Subtitle caption text.
    pub text: String,
    /// Display duration in seconds.
    pub duration_secs: f32,
}

impl SubtitleEntry {
    /// Creates a new timed subtitle entry.
    #[must_use]
    pub fn new(speaker: impl Into<String>, text: impl Into<String>, duration_secs: f32) -> Self {
        Self {
            speaker: speaker.into(),
            text: text.into(),
            duration_secs: duration_secs.max(0.5),
        }
    }
}

/// Global timed queue driving [`SubtitleBox`].
#[derive(Resource, Debug, Default)]
pub struct SubtitleQueue {
    pending: VecDeque<SubtitleEntry>,
    /// Active subtitle and remaining display time in seconds.
    pub active: Option<(SubtitleEntry, f32)>,
    /// Global subtitle text scale.
    pub scale: SubtitleScale,
}

impl SubtitleQueue {
    /// Queues a dialogue subtitle line.
    pub fn push(&mut self, entry: SubtitleEntry) {
        if self.pending.len() >= MAX_SUBTITLE_QUEUE {
            self.pending.pop_front();
        }
        self.pending.push_back(entry);
    }
}

/// Marker on the [`SubtitleBox`] overlay container.
#[derive(Component, Debug)]
pub struct SubtitleBoxMarker;

#[derive(Component, Debug)]
pub(in crate::widgets::hud) struct SubtitleSpeakerText;

#[derive(Component, Debug)]
pub(in crate::widgets::hud) struct SubtitleBodyText;

/// WCAG-AAA borderless edge-faded dialogue / closed-caption overlay (`>= 7:1` center contrast).
///
/// Renders a soft feathered scrim with a speaker tag, dynamic font scaling, and `A11yAnnouncer`
/// mirroring.
#[derive(Debug, Default)]
pub struct SubtitleBox {
    /// Style modifier.
    pub modifier: Modifier,
}

impl SubtitleBox {
    /// Creates a new WCAG-AAA subtitle overlay.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            modifier: Modifier::new(),
        }
    }
}

impl HasModifier for SubtitleBox {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for SubtitleBox {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let scrim_spec = StylizedSurfaceSpec::from_contour(ShapeContour::Rect)
            .with_fill(SUBTITLE_SCRIM_FILL)
            .with_edge_fade(EdgeFadeSpec::symmetric_x(SUBTITLE_EDGE_FADE_RATIO));

        let mut cmd = parent.spawn((
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(SUBTITLE_DEFAULT_BOTTOM_PX),
                left: Val::Px(24.0),
                right: Val::Px(24.0),
                margin: UiRect::horizontal(Val::Auto),
                max_width: Val::Px(620.0),
                padding: UiRect::axes(Val::Px(44.0), Val::Px(10.0)),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(3.0),
                display: Display::None,
                ..default()
            },
            ContourSurface::new(scrim_spec),
            ZIndex(450),
            SubtitleBoxMarker,
            A11yNode::new(A11yRole::Status)
                .label("Subtitles")
                .live(A11yLivePriority::Polite),
            Pickable::IGNORE,
        ));
        self.modifier.apply(&mut cmd);

        cmd.with_children(|box_col| {
            box_col
                .spawn((
                    Node {
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(6.0),
                        ..default()
                    },
                    Pickable::IGNORE,
                ))
                .with_children(|hdr| {
                    hdr.spawn((
                        Node {
                            width: Val::Px(5.0),
                            height: Val::Px(5.0),
                            ..default()
                        },
                        ThemedStyle {
                            surface: Some(SurfaceRole::Primary),
                            force_borderless: true,
                            ..default()
                        },
                        UiTransform::from_rotation(Rot2::radians(core::f32::consts::FRAC_PI_4)),
                        Pickable::IGNORE,
                    ));
                    hdr.spawn((
                        Text::new(""),
                        TextFont {
                            font_size: FontSize::Px(12.0),
                            ..default()
                        },
                        ThemedStyle {
                            ink: Some(InkRole::Accent),
                            ..default()
                        },
                        SubtitleSpeakerText,
                        Pickable::IGNORE,
                    ));
                });
            box_col.spawn((
                Text::new(""),
                TextFont {
                    font_size: FontSize::Px(SubtitleScale::Medium.font_px()),
                    ..default()
                },
                TextColor(Color::srgb(0.96, 0.95, 0.93)),
                TextShadow {
                    offset: Vec2::new(0.0, 1.0),
                    color: Color::srgba(0.0, 0.0, 0.0, 0.90),
                },
                SubtitleBodyText,
                Pickable::IGNORE,
            ));
        });

        cmd.id()
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub(in crate::widgets::hud) fn update_subtitle_box(
    time: Res<'_, Time>,
    mut queue: ResMut<'_, SubtitleQueue>,
    mut announcer: Option<ResMut<'_, A11yAnnouncer>>,
    mut boxes: Query<'_, '_, (&mut Node, &mut A11yNode), With<SubtitleBoxMarker>>,
    mut speakers: Query<'_, '_, &mut Text, (With<SubtitleSpeakerText>, Without<SubtitleBodyText>)>,
    mut bodies: Query<'_, '_, (&mut Text, &mut TextFont), With<SubtitleBodyText>>,
    mut a11y_buf: Local<'_, String>,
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
            a.0.polite(format!("{}: {}", next.speaker, next.text));
        }
        let dur = next.duration_secs.max(0.5);
        queue.active = Some((next, dur));
    }

    let font_size = FontSize::Px(queue.as_ref().scale.font_px());
    for (mut node, mut a11y) in &mut boxes {
        if let Some((ref entry, _)) = queue.as_ref().active {
            if node.as_ref().display != Display::Flex {
                node.display = Display::Flex;
            }
            a11y_buf.clear();
            if let Err(err) = write!(&mut *a11y_buf, "{}: {}", entry.speaker, entry.text) {
                tracing::warn!("SubtitleBox A11y formatting failed: {err}");
            }
            if a11y.as_ref().value.as_deref() != Some(a11y_buf.as_str()) {
                a11y.value = Some(a11y_buf.clone());
            }
            for mut sp in &mut speakers {
                if sp.as_ref().0 != entry.speaker {
                    sp.0.clone_from(&entry.speaker);
                }
            }
            for (mut body, mut font) in &mut bodies {
                if body.as_ref().0 != entry.text {
                    body.0.clone_from(&entry.text);
                }
                if font.as_ref().font_size != font_size {
                    font.font_size = font_size;
                }
            }
        } else if node.as_ref().display != Display::None {
            node.display = Display::None;
        }
    }
}
