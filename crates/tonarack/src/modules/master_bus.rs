//! Master bus module integrating EQ, VCA compression, lookahead limiting, and WAV bounce.

/// Core audio node and state implementations, re-exported from the engine.
pub use audio_engine::modules::master_bus::{MasterBusNode, MasterBusState};
use bevy::{prelude::*, ui::FocusPolicy};
use vut::Button;

use crate::{
    audio::graph::GraphNode,
    core::module::TonaRackModule,
    ui::{theme::Theme, widgets::expansion::ParameterItem},
};

const DEFAULT_BOUNCE_SAMPLE_RATE_HZ: u32 = audio_engine::constants::DEFAULT_SAMPLE_RATE as u32;
const BOUNCE_BTN_PAD_X: f32 = 10.0;
const BOUNCE_BTN_PAD_Y: f32 = 4.0;
const BOUNCE_BTN_BORDER_PX: f32 = 1.0;
const BOUNCE_BTN_RADIUS: f32 = 3.5;
const BOUNCE_BTN_GAP_PX: f32 = 6.0;
const BOUNCE_BTN_MARGIN_TOP_PX: f32 = 6.0;
const BOUNCE_DOT_SIZE: f32 = 7.0;
const BOUNCE_DOT_RADIUS_PCT: f32 = 50.0;
const BOUNCE_FONT_SIZE: f32 = 10.0;
const BOUNCE_BTN_BG: Color = Theme::CHASSIS_KEYCAP;
const BOUNCE_DOT_COLOR: Color = Theme::ACCENT_ERROR;

/// The `MasterBus` module provides final-stage EQ, glue compression, and peak limiting.
#[derive(Debug, Default)]
pub struct MasterBusModule;

const ICON_SVG_PATH: &str = "M3 18 V9 M7 18 V5 M11 18 V7 M15 18 V5 M19 18 V10 M3 5 H19";

impl TonaRackModule for MasterBusModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "MasterBus"
    }

    fn category(&self) -> &'static str {
        "Dynamics"
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(MasterBusState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<MasterBusState>(
            self.name(),
            raw_json,
        )
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(MasterBusNode::default())
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );

        // Self-explanatory "Bounce WAV" control shown cleanly when `Master Bus` is expanded
        // (eliminating the unlabeled orphan circle on collapsed overview cards).
        commands.entity(parent).with_children(|p| {
            let mut btn = p.spawn((
                Button,
                Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    column_gap: Val::Px(BOUNCE_BTN_GAP_PX),
                    padding: UiRect::axes(Val::Px(BOUNCE_BTN_PAD_X), Val::Px(BOUNCE_BTN_PAD_Y)),
                    margin: UiRect::top(Val::Px(BOUNCE_BTN_MARGIN_TOP_PX)),
                    border: UiRect::all(Val::Px(BOUNCE_BTN_BORDER_PX)),
                    border_radius: BorderRadius::all(Val::Px(BOUNCE_BTN_RADIUS)),
                    ..default()
                },
                BackgroundColor(BOUNCE_BTN_BG),
                BorderColor::from(Theme::CHASSIS_BORDER),
                FocusPolicy::Block,
                ParameterItem {
                    param_name: "master_bounce_action".to_string(),
                    expanded_height: 0.0,
                },
                Transform::default(),
                GlobalTransform::default(),
            ));

            btn.with_children(|row| {
                row.spawn((
                    Node {
                        width: Val::Px(BOUNCE_DOT_SIZE),
                        height: Val::Px(BOUNCE_DOT_SIZE),
                        border_radius: BorderRadius::all(Val::Percent(BOUNCE_DOT_RADIUS_PCT)),
                        ..default()
                    },
                    BackgroundColor(BOUNCE_DOT_COLOR),
                    Pickable::IGNORE,
                    FocusPolicy::Pass,
                ));
                row.spawn((
                    Text::new("Bounce WAV"),
                    TextLayout::no_wrap(),
                    TextFont {
                        font_size: bevy::text::FontSize::Px(BOUNCE_FONT_SIZE),
                        ..default()
                    },
                    TextColor(Theme::INK_PRIMARY),
                    Pickable::IGNORE,
                    FocusPolicy::Pass,
                ));
            });

            btn.observe(
                move |_: On<bevy_picking::prelude::PointerClick>,
                      mut commands: Commands,
                      backend: Option<Res<crate::audio::backend::AudioBackend>>| {
                    let live_sr = backend
                        .as_deref()
                        .map_or(DEFAULT_BOUNCE_SAMPLE_RATE_HZ, |be| {
                            let sr = be.live_sample_rate_hz();
                            if sr.is_finite() && sr > 0.0 {
                                sr.round() as u32
                            } else {
                                DEFAULT_BOUNCE_SAMPLE_RATE_HZ
                            }
                        });
                    info!("Master Bus Bounce WAV clicked (sample_rate={live_sr} Hz)");
                    commands.trigger(vut_audio::widgets::export_dialog::ExportRequest {
                        format: "WAV".to_string(),
                        sample_rate: live_sr,
                        bit_depth: "16-bit".to_string(),
                        dither: "Tpdf".to_string(),
                        tail_length: 0.0,
                        bounce_selection: false,
                        stem_export: false,
                        progress_signal: None,
                        spawn_cassette_parent: Some(parent),
                    });
                },
            );
        });
    }

    fn documentation(&self) -> &'static str {
        include_str!("../../../../docs/modules/master_bus.md")
    }
}
