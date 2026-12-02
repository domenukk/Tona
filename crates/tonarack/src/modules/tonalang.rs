//! Recursive embedded `Tona` synthesizer module.

pub use audio_engine::modules::tonalang::{TonalangNode, TonalangState};
use bevy::prelude::*;

use crate::{
    audio::graph::GraphNode,
    core::module::TonaRackModule,
    ui::{theme::Theme, widgets::knob::Knob},
};

/// Canonical module name for the recursive `Tona` synthesizer.
pub const TONALANG_MODULE_NAME: &str = "Tona";
/// Module browser category for `Tona`.
pub const TONALANG_CATEGORY: &str = "Synthesizers";

/// Knob parameter name selecting the active inner `.tona` snippet program.
const PARAM_PROGRAM: &str = "program";
/// Knob parameter name controlling the recursion depth layer.
const PARAM_RECURSION: &str = "recursion";

/// Total number of built-in inner `Tona` snippet programs.
const TONALANG_SNIPPET_COUNT: usize = 8;
/// Maximum valid 0-based program index (`0..=7`).
const MAX_PROGRAM_INDEX: usize = TONALANG_SNIPPET_COUNT - 1;
/// Default 0-based program index on spawn.
const DEFAULT_PROGRAM_INDEX: usize = 0;

/// Total number of recursion depth layers.
const RECURSION_LAYER_COUNT: usize = 4;
/// Minimum recursion depth (`L1`).
const MIN_RECURSION_DEPTH: usize = 1;
/// Maximum recursion depth (`L4`).
const MAX_RECURSION_DEPTH: usize = RECURSION_LAYER_COUNT;
/// Default recursion depth (`L2`) on spawn.
const DEFAULT_RECURSION_DEPTH: usize = 2;

/// Width of the embedded `.tona` code preview card in pixels (fits every line without wrapping).
const PREVIEW_CARD_WIDTH_PX: f32 = 228.0;
/// Horizontal padding inside the code preview card in pixels.
const PREVIEW_CARD_PADDING_X_PX: f32 = 8.0;
/// Vertical padding inside the code preview card in pixels.
const PREVIEW_CARD_PADDING_Y_PX: f32 = 6.0;
/// Bottom margin below the code preview card in pixels.
const PREVIEW_CARD_MARGIN_BOTTOM_PX: f32 = 4.0;
/// Machined bezel border thickness around the recessed OLED code preview bay.
const PREVIEW_CARD_BORDER_PX: f32 = 1.0;
/// Corner radius of the code preview card in pixels.
const PREVIEW_CARD_BORDER_RADIUS_PX: f32 = 4.5;
/// Monospace font size of the code preview text in pixels.
const PREVIEW_FONT_SIZE_PX: f32 = 9.0;
/// Recessed jet-black OLED background of the code preview bay.
const PREVIEW_CARD_BG_COLOR: Color = Theme::OLED_BG;
/// Crisp technical phosphor-ice monospace text color for the live `.tona` preview snippet.
const PREVIEW_TEXT_COLOR: Color = Color::srgb(0.84, 0.95, 0.90);

/// Marker component for the live recursive `.tona` code preview text inside a `Tona` node.
#[derive(Component, Debug)]
pub struct TonalangCodePreview;

/// Compact non-wrapping live-coded `.tona` snippets for the 8 inner `Tona` programs.
const TONALANG_SNIPPETS: [(&str, &str); TONALANG_SNIPPET_COUNT] = [
    ("AcidCascade", "acid = Saw(110.hz).ladder(1.8.khz) >> out"),
    ("BerlinSubgraph", "fm = Fm(ratio: 2.0).delay(3/16) >> out"),
    ("LydianRecursion", "pad = Poly(#lydian).shimmer(0.7) >> out"),
    (
        "BreakbeatMatrix",
        "amen = Break(16).chop() + Sub(55.hz) >> out",
    ),
    ("FractalArp", "arp = Saw().arp(#phi, oct: 3) >> out"),
    (
        "GlitchWeaver",
        "gran = Granular(grain: 18.ms).comb() >> out",
    ),
    ("DubSirenTank", "dub = Siren().spring(0.8).tape() >> out"),
    ("HarmonicChoir", "choir = Formant(#aeiou).chorus() >> out"),
];

/// Brand-free recursive synthesis depth tier labels (`1..=4`).
const RECURSION_LAYER_NAMES: [&str; RECURSION_LAYER_COUNT] =
    ["L1: ROOT", "L2: NESTED", "L3: SUB-GRAPH", "L4: FEEDBACK"];

/// Formats the clean, compact non-wrapping `.tona` code preview shown on `Tona` UI cards.
#[must_use]
pub fn format_tonalang_card_text(program_idx: usize, recursion_depth: usize) -> String {
    let (prog_name, code_line) = TONALANG_SNIPPETS[program_idx.min(MAX_PROGRAM_INDEX)];
    let depth_clamped = recursion_depth.clamp(MIN_RECURSION_DEPTH, MAX_RECURSION_DEPTH);
    let tier = RECURSION_LAYER_NAMES[depth_clamped - MIN_RECURSION_DEPTH];
    format!(
        r#"// Recursive Synth [Depth {depth_clamped} - {tier}]
// #{prog_name}
{code_line}
vibe = Tona(depth: {depth_clamped}) >> out"#
    )
}

/// Formats the recursive `.tona` snippet description for a given program index and recursion depth.
#[must_use]
pub fn format_tonalang_preview(program_idx: usize, recursion_depth: usize) -> String {
    let (prog_name, code_line) = TONALANG_SNIPPETS[program_idx.min(MAX_PROGRAM_INDEX)];
    let depth_clamped = recursion_depth.clamp(MIN_RECURSION_DEPTH, MAX_RECURSION_DEPTH);
    let layer_name = RECURSION_LAYER_NAMES[depth_clamped - MIN_RECURSION_DEPTH];
    format!(
        r#"// WE HAVE TO GO DEEPER [{layer_name}]
// #{prog_name}
{code_line}
vibe = Tona(depth: {depth_clamped}) >> out"#
    )
}

/// Embedded recursive `Tona` synthesizer module.
#[derive(Default, Debug)]
pub struct TonalangModule;

const ICON_SVG_PATH: &str = "M8 7 L3.5 12 L8 17 M16 7 L20.5 12 L16 17 M13.5 5.5 L10.5 18.5";

impl TonaRackModule for TonalangModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(TonalangNode::NODE_DOC, self.name())
    }

    fn name(&self) -> &'static str {
        TONALANG_MODULE_NAME
    }

    fn category(&self) -> &'static str {
        TONALANG_CATEGORY
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(TonalangState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<TonalangState>(
            self.name(),
            raw_json,
        )
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(TonalangNode::default())
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        let mut preview_text_entity = Entity::PLACEHOLDER;
        let card = commands
            .spawn((
                Node {
                    width: Val::Px(PREVIEW_CARD_WIDTH_PX),
                    padding: UiRect::axes(
                        Val::Px(PREVIEW_CARD_PADDING_X_PX),
                        Val::Px(PREVIEW_CARD_PADDING_Y_PX),
                    ),
                    margin: UiRect::bottom(Val::Px(PREVIEW_CARD_MARGIN_BOTTOM_PX)),
                    border: UiRect::all(Val::Px(PREVIEW_CARD_BORDER_PX)),
                    border_radius: BorderRadius::all(Val::Px(PREVIEW_CARD_BORDER_RADIUS_PX)),
                    flex_direction: FlexDirection::Column,
                    overflow: Overflow::clip_x(),
                    ..default()
                },
                BackgroundColor(PREVIEW_CARD_BG_COLOR),
                BorderColor::from(Theme::OLED_BORDER),
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
            ))
            .with_children(|card_parent| {
                preview_text_entity = card_parent
                    .spawn((
                        Text::new(format_tonalang_card_text(
                            DEFAULT_PROGRAM_INDEX,
                            DEFAULT_RECURSION_DEPTH,
                        )),
                        TextFont {
                            font_size: bevy::text::FontSize::Px(PREVIEW_FONT_SIZE_PX),
                            ..default()
                        },
                        TextLayout::no_wrap(),
                        TextColor(PREVIEW_TEXT_COLOR),
                        TonalangCodePreview,
                        Node::default(),
                        Transform::default(),
                        GlobalTransform::default(),
                    ))
                    .id();
            })
            .id();
        commands.entity(parent).add_child(card);

        commands.queue(move |world: &mut World| {
            let Some(mono_font) = world
                .get_resource::<AssetServer>()
                .map(|assets| assets.load(Theme::font_mono()))
            else {
                return;
            };
            if let Some(mut tf) = world.get_mut::<TextFont>(preview_text_entity) {
                tf.font = bevy::text::FontSource::Handle(mono_font);
            }
        });

        crate::ui::auto_builder::build_automatic_ui(commands, parent, &TonalangNode::default());
    }

    fn plugin(&self, app: &mut App) {
        app.add_systems(Update, update_tonalang_code_preview);
    }
}

/// Synchronizes the embedded `.tona` code preview only when knobs mutate or a preview spawns.
fn update_tonalang_code_preview(
    mut q_previews: Query<(Entity, &mut Text), With<TonalangCodePreview>>,
    q_added_previews: Query<(), Added<TonalangCodePreview>>,
    q_changed_knobs: Query<(), Changed<Knob>>,
    q_parents: Query<&ChildOf>,
    q_children: Query<&Children>,
    q_knobs: Query<&Knob>,
) {
    if q_previews.is_empty() || (q_added_previews.is_empty() && q_changed_knobs.is_empty()) {
        return;
    }

    for (preview_entity, mut text) in &mut q_previews {
        let Ok(card_parent) = q_parents.get(preview_entity) else {
            continue;
        };
        let Ok(content_parent) = q_parents.get(card_parent.0) else {
            continue;
        };

        let mut program_idx = DEFAULT_PROGRAM_INDEX;
        let mut recursion_depth = DEFAULT_RECURSION_DEPTH;
        let mut any_knob_dirty = q_added_previews.contains(preview_entity);
        collect_tonalang_knobs(
            content_parent.0,
            &q_children,
            &q_knobs,
            &q_changed_knobs,
            &mut program_idx,
            &mut recursion_depth,
            &mut any_knob_dirty,
        );
        if !any_knob_dirty {
            continue;
        }

        let updated = format_tonalang_card_text(program_idx, recursion_depth);
        if text.0 != updated {
            text.0 = updated;
        }
    }
}

fn collect_tonalang_knobs(
    entity: Entity,
    q_children: &Query<&Children>,
    q_knobs: &Query<&Knob>,
    q_changed_knobs: &Query<(), Changed<Knob>>,
    program_idx: &mut usize,
    recursion_depth: &mut usize,
    any_dirty: &mut bool,
) {
    if let Ok(knob) = q_knobs.get(entity) {
        let is_prog = knob.param_name == PARAM_PROGRAM;
        let is_rec = knob.param_name == PARAM_RECURSION;
        if (is_prog || is_rec) && q_changed_knobs.contains(entity) {
            *any_dirty = true;
        }
        let clean_val = if knob.value.is_finite() {
            knob.value.max(0.0)
        } else {
            0.0
        };
        if is_prog {
            *program_idx = (clean_val.round() as usize).min(MAX_PROGRAM_INDEX);
        } else if is_rec {
            *recursion_depth =
                (clean_val.round() as usize).clamp(MIN_RECURSION_DEPTH, MAX_RECURSION_DEPTH);
        }
    }
    if let Ok(children) = q_children.get(entity) {
        for &child in children {
            collect_tonalang_knobs(
                child,
                q_children,
                q_knobs,
                q_changed_knobs,
                program_idx,
                recursion_depth,
                any_dirty,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tonalang_card_text_clean_syntax_and_spacing() {
        let breakbeat = format_tonalang_card_text(3, 4);
        assert!(breakbeat.contains("Recursive Synth [Depth 4"));
        assert!(breakbeat.contains("L4: FEEDBACK"));
        assert!(breakbeat.contains("amen = Break(16)"));
        assert!(!breakbeat.contains("=Break("));
        assert!(!breakbeat.contains("LIMBO"));
        assert!(!breakbeat.contains("INCEPTION"));
    }
}
