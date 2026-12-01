pub mod bindings;
mod curves;
pub mod motion_v2;
pub mod simd_tracks;
mod springs;
mod systems;
#[cfg(test)]
mod tests;

use bevy::prelude::*;
pub use bindings::{
    EnterMotion, MotionBoundWidget, WidgetMotionExt, init_enter_motions,
    spawn_sliding_bottom_bar_child, spawn_sliding_pill_child,
};
pub use curves::EaseCurve;
pub use motion_v2::{
    AnimatedNumber, FlipLayout, MIN_MOTION_SCALE, MotionClockOverride, MotionSettings, Presence,
    RetainVisibleOnExit, SpringTransform, update_animated_numbers, update_flip_layouts,
    update_presence_transitions, update_spring_transforms,
};
pub use simd_tracks::{
    ColorTarget, KeyframePlayer, SLIDING_INDICATOR_REF_PX, SlidingIndicator, SlidingIndicatorItem,
    SlidingIndicatorKind, SpringColor, update_keyframe_players, update_sliding_indicators,
    update_spring_colors,
};
pub use springs::InteractionSpring;

use crate::widget::{InsertBundle, Widget, WidgetExt};

const SPRING_SETTLE_TIME_CONSTANTS: f32 = 5.0;
const DEFAULT_SPRING_TO_DURATION_SECS: f32 = 2.0;

/// Animation property enumeration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimationProperty {
    /// `Width` variant.
    Width,
    /// `Height` variant.
    Height,
    /// `BackgroundAlpha` variant.
    BackgroundAlpha,
    /// `BackgroundColorR` variant.
    BackgroundColorR,
    /// `BackgroundColorG` variant.
    BackgroundColorG,
    /// `BackgroundColorB` variant.
    BackgroundColorB,
    /// `PaddingAll` variant.
    PaddingAll,
    /// `PaddingLeft` variant.
    PaddingLeft,
    /// `PaddingRight` variant.
    PaddingRight,
    /// `PaddingTop` variant.
    PaddingTop,
    /// `PaddingBottom` variant.
    PaddingBottom,
    /// `MarginAll` variant.
    MarginAll,
    /// `MarginLeft` variant.
    MarginLeft,
    /// `MarginRight` variant.
    MarginRight,
    /// `MarginTop` variant.
    MarginTop,
    /// `MarginBottom` variant.
    MarginBottom,
    /// `Left` variant.
    Left,
    /// `Right` variant.
    Right,
    /// `Top` variant.
    Top,
    /// `Bottom` variant.
    Bottom,
    /// Same as `BackgroundAlpha` — opacity of the background color.
    Opacity,
    /// `TextColorR` variant.
    TextColorR,
    /// `TextColorG` variant.
    TextColorG,
    /// `TextColorB` variant.
    TextColorB,
    /// `TextColorA` variant.
    TextColorA,
    /// Translate along the X axis via `UiTransform::translation.x`.
    TranslateX,
    /// Translate along the Y axis via `UiTransform::translation.y`.
    TranslateY,
    /// Scale along the X axis via `UiTransform::scale.x`.
    ScaleX,
    /// Scale along the Y axis via `UiTransform::scale.y`.
    ScaleY,
    /// Uniform scale via `UiTransform::scale`.
    ScaleUniform,
    /// Z-axis rotation in radians via `UiTransform::rotation`.
    Rotation,
    /// Border width (all sides) via `Node::border`.
    BorderWidth,
    /// `BorderColorR` variant.
    BorderColorR,
    /// `BorderColorG` variant.
    BorderColorG,
    /// `BorderColorB` variant.
    BorderColorB,
    /// `BorderColorA` variant.
    BorderColorA,
    /// `BorderRadiusTopLeft` variant.
    BorderRadiusTopLeft,
    /// `BorderRadiusTopRight` variant.
    BorderRadiusTopRight,
    /// `BorderRadiusBottomRight` variant.
    BorderRadiusBottomRight,
    /// `BorderRadiusBottomLeft` variant.
    BorderRadiusBottomLeft,
}

/// A track that drives an animation on a single property.
#[derive(Component, Debug, Clone)]
pub struct AnimationTrack {
    /// Property.
    pub property: AnimationProperty,
    /// Start.
    pub start: f32,
    /// Target.
    pub target: f32,
    /// Duration.
    pub duration: f32,
    /// Elapsed.
    pub elapsed: f32,
    /// Ease.
    pub ease: EaseCurve,
    /// Active.
    pub active: bool,
    /// When `true` (and `duration > f32::EPSILON`), wraps `elapsed` with `rem_euclid(duration)`
    /// so the track loops seamlessly without drift or completion removal.
    pub looping: bool,
}

/// Component holding multiple concurrent animation tracks.
#[derive(Component, Debug, Default)]
pub struct AnimationTracks(pub Vec<AnimationTrack>);

impl AnimationTracks {
    /// Creates a new instance.
    #[must_use]
    pub fn new(track: AnimationTrack) -> Self {
        Self(alloc::vec![track])
    }

    /// Add.
    pub fn add(&mut self, track: AnimationTrack) {
        self.0.push(track);
    }
}

impl AnimationTrack {
    /// Creates a new instance.
    #[must_use]
    pub const fn new(
        property: AnimationProperty,
        start: f32,
        target: f32,
        duration: f32,
        ease: EaseCurve,
    ) -> Self {
        Self {
            property,
            start,
            target,
            duration,
            elapsed: 0.0,
            ease,
            active: true,
            looping: false,
        }
    }

    /// Configures whether this track repeats seamlessly via modular phase wrapping.
    #[must_use]
    pub const fn with_looping(mut self, looping: bool) -> Self {
        self.looping = looping;
        self
    }
}

/// Marker component to despawn an entity when its animations are complete.
#[derive(Component, Debug)]
pub struct DespawnOnAnimationComplete;

/// Component to trigger a collapse animation on mount.
#[derive(Component, Debug)]
pub struct CollapseOnMount {
    /// Duration.
    pub duration: f32,
}

/// Component to trigger a pop-in animation on mount.
#[derive(Component, Debug)]
pub struct PopOnMount {
    /// Duration.
    pub duration: f32,
}

/// A sequence of staggered animations on a single entity.
#[derive(Component, Debug)]
pub struct AnimationSequence {
    /// Each entry is an `(AnimationTrack, delay_seconds)` pair.
    pub tracks: Vec<(AnimationTrack, f32)>,
    /// Total time elapsed since the sequence started.
    pub elapsed: f32,
    /// Whether the sequence is currently running.
    pub active: bool,
}

impl AnimationSequence {
    /// Create a new active sequence.
    #[must_use]
    pub const fn new(tracks: Vec<(AnimationTrack, f32)>) -> Self {
        Self {
            tracks,
            elapsed: 0.0,
            active: true,
        }
    }
}

type LegacyTrackFilter = Or<(
    With<AnimationTracks>,
    With<AnimationTrack>,
    With<AnimationSequence>,
    With<DespawnOnAnimationComplete>,
)>;

fn has_legacy_tracks(q: Query<'_, '_, (), LegacyTrackFilter>) -> bool {
    !q.is_empty()
}

/// Vut animation plugin component.
#[derive(Debug)]
pub struct VutAnimationPlugin;

impl Plugin for VutAnimationPlugin {
    fn build(&self, app: &mut App) {
        use bevy::ecs::schedule::common_conditions::any_with_component;

        app.init_resource::<MotionSettings>()
            .add_systems(
                Update,
                (
                    systems::tick_animation_sequences,
                    systems::update_animations,
                    systems::update_single_animation_tracks,
                )
                    .chain()
                    .run_if(has_legacy_tracks),
            )
            .add_systems(
                Update,
                (
                    systems::init_collapse_on_mount.run_if(any_with_component::<CollapseOnMount>),
                    systems::init_pop_on_mount.run_if(any_with_component::<PopOnMount>),
                    init_enter_motions
                        .run_if(any_with_component::<EnterMotion>)
                        .before(update_presence_transitions),
                    springs::update_interaction_springs
                        .run_if(any_with_component::<InteractionSpring>),
                    update_spring_transforms.run_if(any_with_component::<SpringTransform>),
                    update_spring_colors.run_if(any_with_component::<SpringColor>),
                    update_keyframe_players.run_if(any_with_component::<KeyframePlayer>),
                    update_animated_numbers.run_if(any_with_component::<AnimatedNumber>),
                    update_presence_transitions.run_if(any_with_component::<Presence>),
                ),
            )
            .add_systems(
                PostUpdate,
                (
                    update_flip_layouts.run_if(any_with_component::<FlipLayout>),
                    update_sliding_indicators.run_if(any_with_component::<SlidingIndicator>),
                )
                    .after(bevy::ui::UiSystems::Layout),
            );
    }
}

/// Direction for slide-in/out animations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlideDirection {
    /// `Left` variant.
    Left,
    /// `Right` variant.
    Right,
    /// `Top` variant.
    Top,
    /// `Bottom` variant.
    Bottom,
}

/// Widget animate ext trait.
pub trait WidgetAnimateExt: Widget + Sized {
    /// Adds an animation track to the widget on spawn.
    fn animate(
        self,
        property: AnimationProperty,
        start: f32,
        target: f32,
        duration: f32,
        ease: EaseCurve,
    ) -> InsertBundle<Self, AnimationTracks> {
        self.insert(AnimationTracks::new(AnimationTrack::new(
            property, start, target, duration, ease,
        )))
    }

    /// Fade in from fully transparent to fully opaque.
    fn fade_in(self, duration: f32) -> InsertBundle<Self, AnimationTracks> {
        self.insert(AnimationTracks::new(AnimationTrack::new(
            AnimationProperty::Opacity,
            0.0,
            1.0,
            duration,
            EaseCurve::CubicOut,
        )))
    }

    /// Slide in from an offset in the given direction.
    fn slide_in_from(
        self,
        direction: SlideDirection,
        distance: f32,
        duration: f32,
    ) -> InsertBundle<Self, AnimationTracks> {
        let (property, start) = match direction {
            SlideDirection::Left => (AnimationProperty::TranslateX, -distance),
            SlideDirection::Right => (AnimationProperty::TranslateX, distance),
            SlideDirection::Top => (AnimationProperty::TranslateY, -distance),
            SlideDirection::Bottom => (AnimationProperty::TranslateY, distance),
        };
        self.insert(AnimationTracks::new(AnimationTrack::new(
            property,
            start,
            0.0,
            duration,
            EaseCurve::CubicOut,
        )))
    }

    /// Slide out to an offset in the given direction.
    fn slide_out_to(
        self,
        direction: SlideDirection,
        distance: f32,
        duration: f32,
    ) -> InsertBundle<Self, AnimationTracks> {
        let (property, target) = match direction {
            SlideDirection::Left => (AnimationProperty::TranslateX, -distance),
            SlideDirection::Right => (AnimationProperty::TranslateX, distance),
            SlideDirection::Top => (AnimationProperty::TranslateY, -distance),
            SlideDirection::Bottom => (AnimationProperty::TranslateY, distance),
        };
        self.insert(AnimationTracks::new(AnimationTrack::new(
            property,
            0.0,
            target,
            duration,
            EaseCurve::CubicIn,
        )))
    }

    /// Fade out to fully transparent.
    fn fade_out(self, duration: f32) -> InsertBundle<Self, AnimationTracks> {
        self.insert(AnimationTracks::new(AnimationTrack::new(
            AnimationProperty::Opacity,
            1.0,
            0.0,
            duration,
            EaseCurve::CubicIn,
        )))
    }

    /// Scale up from 0 to full size.
    fn scale_in(self, duration: f32) -> InsertBundle<Self, AnimationTracks> {
        self.insert(AnimationTracks::new(AnimationTrack::new(
            AnimationProperty::ScaleUniform,
            0.0,
            1.0,
            duration,
            EaseCurve::BackOut,
        )))
    }

    /// Scale down from full size to 0.
    fn scale_out(self, duration: f32) -> InsertBundle<Self, AnimationTracks> {
        self.insert(AnimationTracks::new(AnimationTrack::new(
            AnimationProperty::ScaleUniform,
            1.0,
            0.0,
            duration,
            EaseCurve::BackIn,
        )))
    }

    /// Convenience for a spring animation to a target value.
    fn spring_to(
        self,
        property: AnimationProperty,
        target: f32,
        stiffness: f32,
        damping: f32,
    ) -> InsertBundle<Self, AnimationTracks> {
        let duration = if damping.is_finite() && damping > f32::EPSILON {
            SPRING_SETTLE_TIME_CONSTANTS / damping
        } else {
            DEFAULT_SPRING_TO_DURATION_SECS
        };
        self.insert(AnimationTracks::new(AnimationTrack::new(
            property,
            0.0,
            target,
            duration,
            EaseCurve::Spring { stiffness, damping },
        )))
    }
}

impl<W: Widget> WidgetAnimateExt for W {}
