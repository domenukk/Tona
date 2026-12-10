//! Interactive theme switcher widget backed by [`crate::theme::ThemeRegistryRes`] (zero hardcoded paths).

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use bevy_picking::prelude::PointerClick;

use crate::{
    Button,
    environment::VutEnvironment,
    theme::{BorderRole, InkRole, RadiusRole, SelectThemeId, SurfaceRole, ThemedStyle},
    widget::Widget,
};

/// Built-in theme picker listing themes registered in [`crate::theme::ThemeRegistryRes`] or a custom list.
#[derive(Debug, Default, Clone)]
pub struct CustomThemesWidget {
    /// Optional explicit `(theme_id, display_name)` entries; defaults to all built-in presets.
    pub entries: Vec<(String, String)>,
}

impl CustomThemesWidget {
    /// Creates a theme selector pre-populated with all built-in brand-free presets.
    #[must_use]
    pub fn new() -> Self {
        let entries = vut_core::tokens::presets::all_builtin_presets()
            .into_iter()
            .map(|p| (p.id, p.display_name))
            .collect();
        Self { entries }
    }

    /// Creates a theme selector from an explicit list of `(id, display_name)` pairs.
    #[must_use]
    pub const fn from_entries(entries: Vec<(String, String)>) -> Self {
        Self { entries }
    }
}

impl Widget for CustomThemesWidget {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let entries = if self.entries.is_empty() {
            Self::new().entries
        } else {
            self.entries
        };

        parent
            .spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    width: Val::Percent(100.0),
                    row_gap: Val::Rem(0.35),
                    padding: UiRect::all(Val::Rem(0.75)),
                    ..default()
                },
                ThemedStyle {
                    surface: Some(SurfaceRole::Surface),
                    radius: Some(RadiusRole::Lg),
                    ..default()
                },
            ))
            .with_children(|p| {
                p.spawn((
                    Text::new("Themes"),
                    ThemedStyle::text(vut_core::TextRole::Title, InkRole::OnSurface),
                    Node {
                        margin: UiRect::bottom(Val::Rem(0.35)),
                        ..default()
                    },
                ));

                for (theme_id, display_name) in entries {
                    let target_id = theme_id;
                    p.spawn((
                        Node {
                            width: Val::Percent(100.0),
                            min_height: Val::Px(34.0),
                            align_items: AlignItems::Center,
                            padding: UiRect::axes(Val::Rem(0.75), Val::Rem(0.35)),
                            ..default()
                        },
                        Button,
                        ThemedStyle {
                            surface: Some(SurfaceRole::Container),
                            border: Some(BorderRole::OutlineSubtle),
                            radius: Some(RadiusRole::Md),
                            interactive_state_layer: true,
                            ..default()
                        },
                    ))
                    .with_children(|row| {
                        row.spawn((
                            Text::new(display_name),
                            ThemedStyle::text(vut_core::TextRole::Label, InkRole::OnSurface),
                        ));
                    })
                    .observe(
                        move |trigger: On<'_, '_, PointerClick>,
                              arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
                              mut writer: MessageWriter<'_, SelectThemeId>| {
                            if crate::touch::should_suppress_touch_click(
                                trigger.pointer.id,
                                trigger.entity,
                                arena.as_deref(),
                            ) {
                                return;
                            }
                            writer.write(SelectThemeId(target_id.clone()));
                        },
                    );
                }
            })
            .id()
    }
}
