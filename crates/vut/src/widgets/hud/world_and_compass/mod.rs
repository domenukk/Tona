//! Spatial 3D HUD indicators: [`WorldSpaceMarker`], [`CompassBar`], and [`MinimapFrame`].

mod compass;
mod marker;
mod minimap;

use bevy::prelude::*;
pub(in crate::widgets::hud) use compass::sync_compass_bars;
pub use compass::{CompassBar, CompassBarState, CompassPoi};
pub(in crate::widgets::hud) use marker::update_world_space_markers;
pub use marker::{WorldSpaceMarker, WorldSpaceMarkerState};
pub(in crate::widgets::hud) use minimap::sync_minimap_frames;
pub use minimap::{MinimapBlip, MinimapFrame, MinimapFrameState, MinimapOrientation};

use crate::theme::ActiveTheme;

pub(super) fn active_accent_color(theme: Option<&ActiveTheme>) -> Color {
    theme.map_or(Color::srgb(0.0, 0.70, 0.78), |t| {
        let c = t.spec().colors.primary.solid;
        Color::srgba(c.r, c.g, c.b, c.a)
    })
}

#[cfg(test)]
mod tests {
    use super::{minimap::MinimapHeadingArrow, *};
    use crate::{
        environment::VutEnvironment,
        theme::{SelectThemeId, VutThemePlugin},
        widget::Widget,
        widgets::hud::VutHudWidgetsPlugin,
    };

    #[test]
    fn minimap_heading_arrow_updates_accent_on_live_theme_swap() {
        let mut app = App::new();
        app.add_plugins((VutThemePlugin, VutHudWidgetsPlugin));

        let env = VutEnvironment::new();
        let root = app.world_mut().spawn(Node::default()).id();
        app.world_mut().commands().entity(root).with_children(|p| {
            let minimap = MinimapFrame::new(140.0).spawn(p, &env);
            assert_ne!(minimap, Entity::PLACEHOLDER);
        });
        app.world_mut().flush();
        app.update();

        let initial_accent = active_accent_color(Some(app.world().resource::<ActiveTheme>()));
        let arrow = app
            .world_mut()
            .query_filtered::<(Entity, &BorderColor), With<MinimapHeadingArrow>>()
            .single(app.world())
            .expect("minimap heading arrow");
        assert_eq!(*arrow.1, BorderColor::all(initial_accent));
        let arrow_ent = arrow.0;

        app.world_mut()
            .write_message(SelectThemeId(String::from("frosted_dark")));
        app.update();
        app.update();

        let next_accent = active_accent_color(Some(app.world().resource::<ActiveTheme>()));
        assert_ne!(initial_accent, next_accent);
        assert_eq!(
            *app.world()
                .get::<BorderColor>(arrow_ent)
                .expect("updated arrow border"),
            BorderColor::all(next_accent),
            "Minimap heading arrow must track live ActiveTheme swaps without MinimapFrameState mutation"
        );
    }
}
