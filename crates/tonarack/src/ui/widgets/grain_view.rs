use bevy::prelude::*;
use uuid::Uuid;

/// Component for the `GrainView` widget.
#[derive(Component, Debug)]
pub struct GrainView {
    /// Optional node ID associated with this grain view.
    pub node_id: Option<Uuid>,
    /// Optional handle to the waveform texture.
    pub waveform_texture: Option<Handle<Image>>,
}

const GRAIN_VIEW_HEIGHT_PX: f32 = 52.0;
const GRAIN_VIEW_MARGIN_Y_PX: f32 = 4.0;
const GRAIN_VIEW_RADIUS_PX: f32 = 5.0;
const GRAIN_VIEW_BAR_COUNT: usize = 24;
const GRAIN_VIEW_BAR_GAP_PX: f32 = 2.0;
const GRAIN_VIEW_PAD_PX: f32 = 6.0;
const GRAIN_VIEW_BG: Color = Color::srgb(0.06, 0.068, 0.085);
const GRAIN_BAR_IDLE: Color = Color::srgba(0.28, 0.76, 0.82, 0.28);
const GRAIN_BAR_PEAK: Color = Color::srgba(0.96, 0.62, 0.22, 0.42);

/// Spawns a compact borderless granular cloud envelope preview inside `Granular Sampler`.
pub fn spawn_grain_view(commands: &mut Commands, parent: Entity, node_id: Option<Uuid>) {
    commands.entity(parent).with_children(|p| {
        p.spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(GRAIN_VIEW_HEIGHT_PX),
                min_height: Val::Px(GRAIN_VIEW_HEIGHT_PX),
                margin: UiRect::vertical(Val::Px(GRAIN_VIEW_MARGIN_Y_PX)),
                padding: UiRect::all(Val::Px(GRAIN_VIEW_PAD_PX)),
                border_radius: BorderRadius::all(Val::Px(GRAIN_VIEW_RADIUS_PX)),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::FlexEnd,
                column_gap: Val::Px(GRAIN_VIEW_BAR_GAP_PX),
                overflow: Overflow::clip(),
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(GRAIN_VIEW_BG),
            GrainView {
                node_id,
                waveform_texture: None,
            },
        ))
        .with_children(|row| {
            let last = (GRAIN_VIEW_BAR_COUNT - 1) as f32;
            for idx in 0..GRAIN_VIEW_BAR_COUNT {
                let u = idx as f32 / last;
                // Smooth Hann-windowed grain cloud density silhouette.
                let hann = (core::f32::consts::PI * u).sin();
                let shimmer = ((u * 11.0).sin() * 0.22 + 0.78).clamp(0.2, 1.0);
                let pct = (14.0 + hann * hann * shimmer * 72.0).clamp(12.0, 88.0);
                let color = if (u - 0.5).abs() < 0.14 {
                    GRAIN_BAR_PEAK
                } else {
                    GRAIN_BAR_IDLE
                };
                row.spawn((
                    Node {
                        flex_grow: 1.0,
                        height: Val::Percent(pct),
                        border_radius: BorderRadius::all(Val::Px(1.5)),
                        ..default()
                    },
                    BackgroundColor(color),
                    Pickable::IGNORE,
                ));
            }
        });
    });
}

/// Plugin for the `GrainView` widget.
#[derive(Debug)]
pub struct GrainViewPlugin;

impl Plugin for GrainViewPlugin {
    fn build(&self, _: &mut App) {}
}
