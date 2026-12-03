//! Interaction-driven [`StatefulStyles`] delta transitions (`Hovered`, `Pressed`, `None`).

use bevy::prelude::*;

use crate::{
    Interaction,
    animations::{AnimationProperty, AnimationTrack, AnimationTracks},
    style::{CompactInteractionPatch, StatefulStyles, TransitionConfig},
};

/// Plugin registering [`update_stateful_styles`] for entities with [`StatefulStyles`].
#[derive(Debug)]
pub struct VutStatesPlugin;

impl Plugin for VutStatesPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            update_stateful_styles.run_if(any_with_component::<StatefulStyles>),
        );
    }
}

type StatefulQueryData<'a> = (
    Entity,
    &'a Interaction,
    &'a mut StatefulStyles,
    Option<&'a BackgroundColor>,
    Option<&'a Node>,
    Option<&'a UiTransform>,
);

#[must_use]
const fn val_to_f32(v: Val) -> f32 {
    match v {
        Val::Px(p)
        | Val::Percent(p)
        | Val::Vw(p)
        | Val::Vh(p)
        | Val::VMin(p)
        | Val::VMax(p)
        | Val::Em(p)
        | Val::Rem(p) => p,
        Val::Auto => 0.0,
    }
}

fn push_bg_color_tracks(
    patch: &CompactInteractionPatch,
    current_bg: Option<&BackgroundColor>,
    config: &TransitionConfig,
    tracks: &mut Vec<AnimationTrack>,
) {
    let (Some(target_bg), Some(curr_bg)) = (patch.bg_color(), current_bg) else {
        return;
    };
    let curr = curr_bg.0.to_srgba();
    let target = target_bg.0.to_srgba();
    let channels = [
        (AnimationProperty::BackgroundColorR, curr.red, target.red),
        (
            AnimationProperty::BackgroundColorG,
            curr.green,
            target.green,
        ),
        (AnimationProperty::BackgroundColorB, curr.blue, target.blue),
        (AnimationProperty::BackgroundAlpha, curr.alpha, target.alpha),
    ];
    for (prop, from, to) in channels {
        if (from - to).abs() > f32::EPSILON {
            tracks.push(AnimationTrack::new(
                prop,
                from,
                to,
                config.duration,
                config.ease,
            ));
        }
    }
}

fn push_size_tracks(
    patch: &CompactInteractionPatch,
    current_node: Option<&Node>,
    config: &TransitionConfig,
    tracks: &mut Vec<AnimationTrack>,
) {
    let Some(curr_node) = current_node else {
        return;
    };
    if let Some(target_width) = patch.width()
        && target_width != Val::Auto
    {
        let curr_w = val_to_f32(curr_node.width);
        let target_w = val_to_f32(target_width);
        if (curr_w - target_w).abs() > f32::EPSILON {
            tracks.push(AnimationTrack::new(
                AnimationProperty::Width,
                curr_w,
                target_w,
                config.duration,
                config.ease,
            ));
        }
    }
    if let Some(target_height) = patch.height()
        && target_height != Val::Auto
    {
        let curr_h = val_to_f32(curr_node.height);
        let target_h = val_to_f32(target_height);
        if (curr_h - target_h).abs() > f32::EPSILON {
            tracks.push(AnimationTrack::new(
                AnimationProperty::Height,
                curr_h,
                target_h,
                config.duration,
                config.ease,
            ));
        }
    }
}

fn push_transform_tracks(
    patch: &CompactInteractionPatch,
    current_ui_transform: Option<&UiTransform>,
    config: &TransitionConfig,
    tracks: &mut Vec<AnimationTrack>,
) -> bool {
    let mut needs_ui_transform = false;

    if let Some(target_scale) = patch.scale() {
        let curr_scale = current_ui_transform.map_or(1.0, |ut| ut.scale.x);
        if (curr_scale - target_scale).abs() > f32::EPSILON {
            needs_ui_transform = true;
            tracks.push(AnimationTrack::new(
                AnimationProperty::ScaleUniform,
                curr_scale,
                target_scale,
                config.duration,
                config.ease,
            ));
        }
    }

    if let Some(target_trans) = patch.translation() {
        let curr_trans = current_ui_transform.map_or(Vec2::ZERO, |ut| {
            Vec2::new(val_to_f32(ut.translation.x), val_to_f32(ut.translation.y))
        });
        if (curr_trans.x - target_trans.x).abs() > f32::EPSILON {
            needs_ui_transform = true;
            tracks.push(AnimationTrack::new(
                AnimationProperty::TranslateX,
                curr_trans.x,
                target_trans.x,
                config.duration,
                config.ease,
            ));
        }
        if (curr_trans.y - target_trans.y).abs() > f32::EPSILON {
            needs_ui_transform = true;
            tracks.push(AnimationTrack::new(
                AnimationProperty::TranslateY,
                curr_trans.y,
                target_trans.y,
                config.duration,
                config.ease,
            ));
        }
    }

    if let Some(target_rot) = patch.rotation() {
        let curr_rot = current_ui_transform.map_or(0.0, |ut| ut.rotation.as_radians());
        if (curr_rot - target_rot).abs() > f32::EPSILON {
            needs_ui_transform = true;
            tracks.push(AnimationTrack::new(
                AnimationProperty::Rotation,
                curr_rot,
                target_rot,
                config.duration,
                config.ease,
            ));
        }
    }

    needs_ui_transform
}

/// Updates entity styles based on interaction state transitions using compact delta patches,
/// suppressing sticky hover states when [`InputModality::Touch`](crate::touch::InputModality::Touch) is active.
pub fn update_stateful_styles(
    modality: Option<Res<'_, crate::touch::InputModality>>,
    mut query: Query<'_, '_, StatefulQueryData<'_>>,
    mut commands: Commands<'_, '_>,
) {
    let suppress_hover = modality.as_deref().is_some_and(|m| m.suppress_hover());
    for (entity, interaction, mut stateful, current_bg, current_node, current_ui_transform) in
        &mut query
    {
        let effective = if suppress_hover && *interaction == Interaction::Hovered {
            Interaction::None
        } else {
            *interaction
        };
        if Some(effective) == stateful.active_interaction {
            continue;
        }

        stateful.active_interaction = Some(effective);

        let Some(base) = stateful.base.as_deref().copied() else {
            tracing::warn!("StatefulStyles on {entity:?} is missing base style patch");
            continue;
        };
        let target_patch = match effective {
            Interaction::Hovered => stateful.hover.as_deref().copied().unwrap_or(base),
            Interaction::Pressed => stateful.pressed.as_deref().copied().unwrap_or(base),
            Interaction::None => base,
        };

        commands.entity(entity).remove::<AnimationTracks>();

        if let Some(config) = stateful.transition {
            let mut tracks = Vec::new();
            push_bg_color_tracks(&target_patch, current_bg, &config, &mut tracks);
            push_size_tracks(&target_patch, current_node, &config, &mut tracks);
            let needs_ui_transform =
                push_transform_tracks(&target_patch, current_ui_transform, &config, &mut tracks);

            if tracks.is_empty() {
                target_patch.apply(&mut commands.entity(entity));
            } else {
                if needs_ui_transform && current_ui_transform.is_none() {
                    commands.entity(entity).insert(UiTransform::IDENTITY);
                }
                commands.entity(entity).insert(AnimationTracks(tracks));
            }
        } else {
            target_patch.apply(&mut commands.entity(entity));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        animations::EaseCurve,
        style::{HasModifier, Modifier},
    };

    #[test]
    fn hover_override_with_auto_size_does_not_collapse_to_zero() {
        let mut app = App::new();
        app.add_systems(
            Update,
            update_stateful_styles.run_if(any_with_component::<StatefulStyles>),
        );

        let base = Modifier::new()
            .width(120.0)
            .height(40.0)
            .bg(Color::srgb(0.2, 0.2, 0.2));
        let hover = Modifier::new().bg(Color::srgb(0.4, 0.4, 0.4));

        let entity = app
            .world_mut()
            .spawn((
                Node {
                    width: Val::Px(120.0),
                    height: Val::Px(40.0),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.2, 0.2, 0.2)),
                Interaction::Hovered,
                StatefulStyles {
                    hover: Some(Box::new(hover.to_interaction_patch())),
                    pressed: None,
                    focused: None,
                    base: Some(Box::new(base.to_interaction_patch())),
                    transition: Some(TransitionConfig {
                        duration: 0.2,
                        ease: EaseCurve::Linear,
                    }),
                    active_interaction: Some(Interaction::None),
                },
            ))
            .id();

        app.update();

        let tracks = app.world().get::<AnimationTracks>(entity);
        assert!(
            tracks.is_some(),
            "Color transition tracks should be created"
        );
        if let Some(tracks) = tracks {
            assert!(
                !tracks.0.iter().any(|t| matches!(
                    t.property,
                    AnimationProperty::Width | AnimationProperty::Height
                )),
                "Auto width/height on hover override must not spawn 0px collapse tracks"
            );
        }
    }
}
