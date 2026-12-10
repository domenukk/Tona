use std::borrow::Cow;

use bevy::{
    prelude::*,
    ui::{
        AlignContent, AlignItems, BorderRadius, FlexDirection, FlexWrap, Overflow, PositionType,
        UiRect, Val,
    },
};
use vut::Interaction;

use crate::ui::theme::Theme;

#[derive(Component, Debug, Default)]
/// Tag for the node viewport area (content container).
pub struct NodeViewport;

#[derive(Component, Debug, Default)]
/// Tag for the node header/title bar.
pub struct NodeHeader;

#[derive(Component, Debug, Clone, Copy)]
/// Stores the semantic category accent color for a `NodeHeader` so bypass toggles can restore it.
pub struct NodeHeaderAccent(pub Color);

#[derive(Component, Debug, Default, Clone, Copy)]
/// Marker for the primary title text inside a [`NodeHeader`] so bypass state can dim/restore ink.
pub struct NodeHeaderTitle;

#[derive(Component, Debug, Clone, Copy)]
/// Marker for the circular category status LED inside a [`NodeHeader`], storing its active color.
pub struct NodeStatusLed(pub Color);

#[derive(Component, Debug, Default)]
/// Tag for the container holding input ports.
pub struct NodeInputContainer;

#[derive(Component, Debug, Default)]
/// Tag for the container holding output ports.
pub struct NodeOutputContainer;

#[derive(Component, Debug, Default)]
/// Tag for text components displaying node status/values.
pub struct NodeDisplayText;

#[derive(Component, Debug, Default)]
/// Tag for the main content area of the node.
pub struct NodeContent;

#[derive(Component, Debug, Default)]
/// Tag for the body container (holding inputs, content, outputs).
pub struct NodeBody;

#[derive(Component, Debug, Default)]
pub struct NodeCollapsed;

#[derive(Component, Debug, Default)]
pub struct CollapseToggle;

#[derive(Component, Debug, Default, Clone)]
/// Registry of logical port positions relative to the node's top-left origin.
pub struct NodePortLocations {
    /// Map of Input Pin ID -> Local Offset (`Vec2`).
    pub inputs: std::collections::HashMap<String, Vec2>,
    /// Map of Output Pin ID -> Local Offset (`Vec2`).
    pub outputs: std::collections::HashMap<String, Vec2>,
}

#[derive(Debug, Clone, Copy)]
/// Helper struct containing key entities created during node shell spawning.
pub struct NodeUiEntities {
    /// The root entity of the node.
    pub root: Entity,
    /// The container for input ports.
    pub inputs: Entity,
    /// The container for output ports.
    pub outputs: Entity,
    /// The main content container.
    pub content: Entity,
}

type ToggleQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, &'static ChildOf, &'static Children),
    (With<CollapseToggle>, Changed<Interaction>),
>;

pub fn handle_collapse_toggle(
    mut commands: Commands,
    mut q_toggles: ToggleQuery,
    q_parents: Query<&ChildOf>,
    q_nodes: Query<(Has<NodeCollapsed>, &crate::audio::graph::NodeId), With<NodeViewport>>,
    mut state: ResMut<crate::core::state::TonaRackState>,
) {
    for (interaction, parent, _) in &mut q_toggles {
        if *interaction == Interaction::Pressed
            && let Ok(root_parent) = q_parents.get(parent.0)
        {
            let root_entity = root_parent.0;
            if let Ok((is_collapsed, node_id)) = q_nodes.get(root_entity) {
                let next_collapsed = !is_collapsed;
                if next_collapsed {
                    commands.entity(root_entity).insert(NodeCollapsed);
                } else {
                    commands.entity(root_entity).remove::<NodeCollapsed>();
                }
                if let Some(node_data) = state.nodes.get_mut(&node_id.0) {
                    node_data
                        .metadata
                        .insert(crate::core::metadata::IsCollapsed(next_collapsed));
                }
            }
        }
    }
}

type CollapseToggleDirtyQuery<'w, 's> =
    Query<'w, 's, (), Or<(Added<NodeCollapsed>, Added<CollapseToggle>)>>;

pub fn sync_node_collapse_button_text(
    q_nodes: Query<Has<NodeCollapsed>, With<NodeViewport>>,
    dirty_q: CollapseToggleDirtyQuery,
    mut removed_collapsed: RemovedComponents<NodeCollapsed>,
    q_toggles: Query<(&ChildOf, &Children), With<CollapseToggle>>,
    q_parents: Query<&ChildOf>,
    mut q_text: Query<&mut Text>,
    mut q_icons: Query<&mut crate::ui::widgets::svg_icons::SvgIcon>,
) {
    let had_removal = removed_collapsed.read().count() > 0;
    if !had_removal && dirty_q.is_empty() {
        return;
    }

    for (parent, children) in &q_toggles {
        if let Ok(root_parent) = q_parents.get(parent.0)
            && let Ok(is_collapsed) = q_nodes.get(root_parent.0)
        {
            if let Some(&text_entity) = children.first()
                && let Ok(mut text) = q_text.get_mut(text_entity)
            {
                let expected = if is_collapsed { "+" } else { "-" };
                if **text != expected {
                    **text = expected.to_string();
                }
            }
            let want_icon = if is_collapsed {
                crate::ui::widgets::svg_icons::SvgIconKind::ExpandPlus
            } else {
                crate::ui::widgets::svg_icons::SvgIconKind::CollapseMinus
            };
            for &child in children {
                if let Ok(mut icon) = q_icons.get_mut(child)
                    && icon.kind != want_icon
                {
                    icon.kind = want_icon;
                }
            }
        }
    }
}

type CollapseBodyDirtyQuery<'w, 's> =
    Query<'w, 's, (), Or<(Added<NodeCollapsed>, Added<NodeBody>)>>;

pub fn update_node_collapse_visuals(
    dirty_q: CollapseBodyDirtyQuery,
    mut removed_collapsed: RemovedComponents<NodeCollapsed>,
    mut q_bodies: Query<(&mut Node, &ChildOf), With<NodeBody>>,
    q_nodes: Query<Has<NodeCollapsed>, With<NodeViewport>>,
) {
    let had_removal = removed_collapsed.read().count() > 0;
    if !had_removal && dirty_q.is_empty() {
        return;
    }

    for (mut node, parent) in &mut q_bodies {
        if let Ok(is_collapsed) = q_nodes.get(parent.0) {
            let new_display = if is_collapsed {
                Display::None
            } else {
                Display::Flex
            };
            if node.display != new_display {
                node.display = new_display;
            }
        }
    }
}

// Node layout constants
const NODE_MIN_WIDTH: f32 = 148.0;
const NODE_BORDER_WIDTH: f32 = 1.0;
const NODE_BORDER_RADIUS: f32 = 6.5;
const NODE_Z_INDEX: i32 = 10;

const HEADER_HEIGHT: f32 = 32.0;
const HEADER_HORIZONTAL_PAD: f32 = 10.0;
const HEADER_FONT_SIZE: f32 = 12.6;
const HEADER_ACCENT_TOP_PX: f32 = 2.5;
const HEADER_SEAM_BOTTOM_PX: f32 = 1.0;
const HEADER_TITLE_GAP_PX: f32 = 6.0;
const HEADER_LED_SIZE_PX: f32 = 6.0;
const HEADER_LED_RADIUS_PCT: f32 = 50.0;
const COLLAPSE_BUTTON_SIZE: f32 = 22.0;
const COLLAPSE_BUTTON_RADIUS: f32 = 4.0;
const COLLAPSE_BUTTON_BG: Color = Theme::CHASSIS_KEYCAP;
const COLLAPSE_ICON_SIZE: f32 = 11.5;
const HIDDEN_TEXT_FONT_SIZE: f32 = 1.0;
const CAMEL_SPACE_RESERVE: usize = 3;

const PORT_VERTICAL_PAD: f32 = 3.0;
const PORT_ROW_GAP: f32 = 3.0;
/// Horizontal gap between wrapped port columns (see [`MAX_PORT_COLUMN_HEIGHT`]).
const PORT_COLUMN_GAP: f32 = 6.0;
/// Maximum height of a single port column before ports wrap into a new column.
const MAX_PORT_COLUMN_HEIGHT: f32 = 420.0;
const PORT_DEFAULT_MIN_WIDTH: f32 = 24.0;
const PORT_HORIZONTAL_MARGIN: f32 = 2.0;
const OUTPUT_PORT_MIN_WIDTH: f32 = 24.0;

const BODY_COL_GAP: f32 = 10.0;
const BODY_PADDING_X: f32 = 10.0;
const BODY_PADDING_Y: f32 = 9.0;
const CONTENT_HORIZONTAL_PAD: f32 = 6.0;
const CONTENT_VERTICAL_PAD: f32 = 5.0;

/// Deep Indigo accent for recursive `Tona` sub-session nodes.
const HEADER_ACCENT_TONA: Color = Color::srgb(0.45, 0.36, 0.94);
/// International Signal Orange accent for sound sources, oscillators, synths, and drums.
const HEADER_ACCENT_SOURCE: Color = Color::srgb(1.0, 0.31, 0.0);
/// Signal Vermilion accent for filters and equalizers.
const HEADER_ACCENT_FILTER: Color = Color::srgb(0.88, 0.17, 0.15);
/// Technical Emerald accent for sequencers, envelopes, and MIDI/clock modules.
const HEADER_ACCENT_SEQUENCER_MIDI: Color = Color::srgb(0.0, 0.62, 0.38);
/// Cobalt Blue accent for modulation sources (LFO, Random, Slew, Macro).
const HEADER_ACCENT_MODULATION: Color = Color::srgb(0.18, 0.48, 0.98);
/// Anodized Steel Cyan accent for audio effects and dynamics processors (legible in both Dark and Light modes).
const HEADER_ACCENT_EFFECT: Color = Color::srgb(0.32, 0.56, 0.76);
/// Industrial Ochre accent for mixers, outputs, visualizers, plugin hosts, and utilities.
const HEADER_ACCENT_UTILITY: Color = Color::srgb(0.85, 0.52, 0.04);

/// Formats internal module identifiers into clean human-readable card titles.
///
/// Leaves `ModuleTypeComponent` unchanged for serialization and preset compatibility.
#[must_use]
pub fn format_module_display_name(raw_name: &str) -> Cow<'_, str> {
    let mapped = match raw_name {
        "EffectsProcessor" => Some("Effects Processor"),
        "ModEffect" => Some("Mod Effect"),
        "MasterBus" => Some("Master Bus"),
        "PitchShifter" => Some("Pitch Shifter"),
        "AudioModMatrix" => Some("Mod Matrix"),
        "ChordResonator" => Some("Chord Resonator"),
        "FrequencyShifter" => Some("Freq Shifter"),
        "GrainDelay" => Some("Grain Delay"),
        "EnvelopeFollower" => Some("Env Follower"),
        "DynamicEq" => Some("Dynamic EQ"),
        "LinearPhaseEq" => Some("Linear EQ"),
        "SpectralDemask" => Some("Spectral Demask"),
        "TruePeakMaximizer" => Some("Maximizer"),
        "LoudnessNormalizer" => Some("Normalizer"),
        "LoudnessFinalizer" => Some("Finalizer"),
        "MultibandComp" => Some("Multiband Comp"),
        "MultibandCompressor" => Some("MB Compressor"),
        "MultibandTransient" => Some("MB Transient"),
        "ExternalHardwareFx" => Some("External FX"),
        "SamplingRecorder" => Some("Recorder"),
        "SandboxedVst3" => Some("VST3 Sandbox"),
        "SpringReverb" => Some("Spring Reverb"),
        "TimeStretch" => Some("Time Stretch"),
        "ModalSynth" => Some("Modal Synth"),
        "PolySynth" => Some("Poly Synth"),
        "VectorSynth" => Some("Vector Synth"),
        "PhaseDistortion" => Some("Phase Dist"),
        "DrumMachine" => Some("Drum Machine"),
        "DrumRack" => Some("Drum Rack"),
        "NeuralAmp" => Some("Neural Amp"),
        "LoFiDeck" => Some("Lo-Fi Deck"),
        "CodecLoss" => Some("Codec Loss"),
        "PitchLock" => Some("Pitch Lock"),
        "TrackBus" => Some("Track Bus"),
        "AudioClip" => Some("Audio Clip"),
        "AudioInput" => Some("Audio Input"),
        "AudioUnit" => Some("Audio Unit"),
        "ControlVoltageOut" | "CvOut" => Some("CV Out"),
        "OscOut" => Some("OSC Out"),
        "DmxOut" => Some("DMX Out"),
        "ShmSink" | "ShmOut" => Some("SHM Out"),
        "VideoOut" => Some("Video Out"),
        "NetDsp" => Some("Net DSP"),
        "Lv2" => Some("LV2 Host"),
        "Vst3" => Some("VST3 Host"),
        "DjEraMatch" => Some("Era Match"),
        "DjFx" => Some("DJ FX"),
        "WasmDsp" => Some("WASM DSP"),
        "MidiOutput" => Some("MIDI Output"),
        "MidiInput" | "Midi Input" => Some("MIDI Input"),
        "WaveFolder" => Some("Wave Folder"),
        "RingMod" => Some("Ring Mod"),
        "BitCrusher" => Some("Bit Crusher"),
        "StereoWidener" => Some("Stereo Widener"),
        "SpectralBalancer" => Some("Spectral EQ"),
        "Lfo" => Some("LFO"),
        "Fm" | "FM" | "FmSynth" => Some("FM Synth"),
        "Tona" => Some("Tona"),
        _ => None,
    };
    if let Some(clean) = mapped {
        return Cow::Borrowed(clean);
    }

    if !raw_name.contains(' ') {
        let bytes = raw_name.as_bytes();
        let has_inner_camel = bytes
            .windows(2)
            .any(|w| w[0].is_ascii_lowercase() && w[1].is_ascii_uppercase());
        if has_inner_camel {
            let mut out = String::with_capacity(raw_name.len() + CAMEL_SPACE_RESERVE);
            let mut prev_lower = false;
            for ch in raw_name.chars() {
                if prev_lower && ch.is_ascii_uppercase() {
                    out.push(' ');
                }
                prev_lower = ch.is_ascii_lowercase();
                out.push(ch);
            }
            return Cow::Owned(out);
        }
    }

    Cow::Borrowed(raw_name)
}

/// Returns `true` if `title` contains `word` as a standalone word or `CamelCase` token.
#[must_use]
pub(crate) fn has_word(title: &str, word: &str) -> bool {
    let bytes = title.as_bytes();
    let word_bytes = word.as_bytes();
    let mut token_start = None;
    for (idx, &b) in bytes.iter().enumerate() {
        let is_alnum = b.is_ascii_alphanumeric();
        let camel_split =
            is_alnum && b.is_ascii_uppercase() && idx > 0 && bytes[idx - 1].is_ascii_lowercase();
        if camel_split && let Some(start) = token_start {
            if bytes[start..idx].eq_ignore_ascii_case(word_bytes) {
                return true;
            }
            token_start = Some(idx);
        } else if is_alnum {
            if token_start.is_none() {
                token_start = Some(idx);
            }
        } else if let Some(start) = token_start.take()
            && bytes[start..idx].eq_ignore_ascii_case(word_bytes)
        {
            return true;
        }
    }
    if let Some(start) = token_start {
        return bytes[start..].eq_ignore_ascii_case(word_bytes);
    }
    false
}

/// Returns a semantic category accent color for the module header top strip.
#[must_use]
pub fn module_header_accent(title: &str) -> Color {
    let lower = title.to_ascii_lowercase();

    if lower.contains("tona") || lower.contains("tonalang") {
        HEADER_ACCENT_TONA
    } else if lower.contains("clap host")
        || lower.contains("claphost")
        || lower.contains("voice combiner")
        || lower.contains("voicecombiner")
        || lower.contains("metering")
    {
        HEADER_ACCENT_UTILITY
    } else if lower.contains("ring modulator")
        || lower.contains("ringmod")
        || lower.contains("gate")
    {
        HEADER_ACCENT_EFFECT
    } else if lower.contains("osc")
        || lower.contains("wavetable")
        || lower.contains("synth")
        || has_word(title, "fm")
        || lower.contains("additive")
        || lower.contains("modal")
        || lower.contains("karplus")
        || lower.contains("drum")
        || lower.contains("kick")
        || lower.contains("snare")
        || lower.contains("hihat")
        || has_word(title, "hat")
        || has_word(title, "clap")
        || lower.contains("sampler")
        || lower.contains("supersaw")
        || lower.contains("noise")
        || lower.contains("granul")
        || lower.contains("howler")
        || lower.contains("subharmonic")
        || lower.contains("phase dist")
        || lower.contains("looper")
    {
        HEADER_ACCENT_SOURCE
    } else if lower.contains("filter")
        || lower.contains("biquad")
        || lower.contains("ladder")
        || lower.contains("svf")
        || has_word(title, "comb")
        || lower.contains("formant")
        || has_word(title, "eq")
        || lower.contains("equalizer")
        || lower.contains("tilt")
        || lower.contains("nitro")
        || lower.contains("demask")
        || lower.contains("de-esser")
        || lower.contains("deesser")
    {
        HEADER_ACCENT_FILTER
    } else if lower.contains("env")
        || lower.contains("adsr")
        || lower.contains("seq")
        || has_word(title, "arp")
        || lower.contains("arpegg")
        || lower.contains("chord")
        || lower.contains("euclid")
        || lower.contains("markov")
        || lower.contains("turing")
        || lower.contains("midi")
        || lower.contains("note")
        || lower.contains("clock")
        || lower.contains("quant")
        || lower.contains("key")
    {
        HEADER_ACCENT_SEQUENCER_MIDI
    } else if lower.contains("lfo")
        || lower.contains("random")
        || lower.contains("slew")
        || lower.contains("macro")
        || has_word(title, "mod")
        || lower.contains("modulat")
    {
        HEADER_ACCENT_MODULATION
    } else if lower.contains("reverb")
        || lower.contains("delay")
        || lower.contains("chorus")
        || lower.contains("phaser")
        || lower.contains("flanger")
        || lower.contains("distort")
        || lower.contains("overdrive")
        || lower.contains("crush")
        || lower.contains("fold")
        || lower.contains("comp")
        || lower.contains("limit")
        || lower.contains("tape")
        || lower.contains("spring")
        || lower.contains("shifter")
        || lower.contains("fx")
        || lower.contains("effect")
        || lower.contains("punch")
        || lower.contains("saturat")
        || lower.contains("exciter")
        || lower.contains("shimmer")
        || lower.contains("neural")
        || lower.contains("lofi")
        || lower.contains("lo-fi")
        || lower.contains("codec")
        || lower.contains("maximizer")
        || lower.contains("normalizer")
        || lower.contains("finalizer")
        || lower.contains("vocoder")
        || lower.contains("resonator")
        || lower.contains("transient")
        || lower.contains("stretch")
        || lower.contains("warp")
    {
        HEADER_ACCENT_EFFECT
    } else {
        HEADER_ACCENT_UTILITY
    }
}

/// Spawns the header row with a semantic status LED, formatted title, category accent bar,
/// subtle machined bottom seam, and borderless tonal collapse keycap.
fn spawn_node_header(parent: &mut ChildSpawnerCommands, title: &str, font: Handle<Font>) {
    let accent = module_header_accent(title);
    let display_title = format_module_display_name(title);

    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(HEADER_HEIGHT),
                padding: UiRect::horizontal(Val::Px(HEADER_HORIZONTAL_PAD)),
                border: UiRect::new(
                    Val::ZERO,
                    Val::ZERO,
                    Val::Px(HEADER_ACCENT_TOP_PX),
                    Val::Px(HEADER_SEAM_BOTTOM_PX),
                ),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                column_gap: Val::Px(HEADER_TITLE_GAP_PX),
                ..default()
            },
            BackgroundColor(Theme::CHASSIS_HEADER),
            BorderColor {
                top: accent,
                right: Color::NONE,
                bottom: Theme::CHASSIS_SEAM,
                left: Color::NONE,
            },
            NodeHeaderAccent(accent),
            Interaction::default(),
            NodeHeader,
            Transform::default(),
            GlobalTransform::default(),
        ))
        .with_children(|header| {
            header
                .spawn((
                    Node {
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(HEADER_TITLE_GAP_PX),
                        flex_shrink: 0.0,
                        ..default()
                    },
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                    Transform::default(),
                    GlobalTransform::default(),
                ))
                .with_children(|title_group| {
                    title_group.spawn((
                        Node {
                            width: Val::Px(HEADER_LED_SIZE_PX),
                            height: Val::Px(HEADER_LED_SIZE_PX),
                            border_radius: BorderRadius::all(Val::Percent(HEADER_LED_RADIUS_PCT)),
                            flex_shrink: 0.0,
                            ..default()
                        },
                        BackgroundColor(accent),
                        NodeStatusLed(accent),
                        crate::ui::theme::FixedThemeSurface,
                        Pickable::IGNORE,
                        bevy::ui::FocusPolicy::Pass,
                        Transform::default(),
                        GlobalTransform::default(),
                    ));
                    title_group.spawn((
                        Text::new(display_title.into_owned()),
                        TextFont {
                            font: bevy::text::FontSource::Handle(font.clone()),
                            font_size: bevy::text::FontSize::Px(HEADER_FONT_SIZE),
                            ..default()
                        },
                        TextLayout::no_wrap(),
                        TextColor(Theme::INK_PRIMARY),
                        NodeHeaderTitle,
                        Pickable::IGNORE,
                        bevy::ui::FocusPolicy::Pass,
                        Node {
                            flex_shrink: 0.0,
                            ..default()
                        },
                        Transform::default(),
                        GlobalTransform::default(),
                    ));
                });

            header
                .spawn((
                    Node {
                        width: Val::Px(COLLAPSE_BUTTON_SIZE),
                        height: Val::Px(COLLAPSE_BUTTON_SIZE),
                        border_radius: BorderRadius::all(Val::Px(COLLAPSE_BUTTON_RADIUS)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        flex_shrink: 0.0,
                        ..default()
                    },
                    BackgroundColor(COLLAPSE_BUTTON_BG),
                    vut::Button,
                    Interaction::default(),
                    bevy::ui::FocusPolicy::Block,
                    CollapseToggle,
                    Transform::default(),
                    GlobalTransform::default(),
                ))
                .with_children(|btn| {
                    btn.spawn((
                        Text::new("-"),
                        TextFont {
                            font: bevy::text::FontSource::Handle(font),
                            font_size: bevy::text::FontSize::Px(HIDDEN_TEXT_FONT_SIZE),
                            ..default()
                        },
                        TextColor(Color::NONE),
                        Pickable::IGNORE,
                        bevy::ui::FocusPolicy::Pass,
                        Node {
                            position_type: PositionType::Absolute,
                            width: Val::Px(0.0),
                            height: Val::Px(0.0),
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        Transform::default(),
                        GlobalTransform::default(),
                    ));
                    crate::ui::widgets::svg_icons::spawn_svg_icon(
                        btn,
                        crate::ui::widgets::svg_icons::SvgIconKind::CollapseMinus,
                        COLLAPSE_ICON_SIZE,
                        Theme::INK_PRIMARY,
                    );
                });
        });
}

fn spawn_port_container(
    parent: &mut ChildSpawnerCommands,
    marker: impl Component,
    min_width: Option<f32>,
    align_items: AlignItems,
) -> Entity {
    parent
        .spawn((
            port_container_node(min_width, align_items),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            marker,
            Transform::default(),
            GlobalTransform::default(),
        ))
        .id()
}

fn port_container_node(min_width: Option<f32>, align_items: AlignItems) -> Node {
    let mut node = Node {
        flex_direction: FlexDirection::Column,
        flex_wrap: FlexWrap::Wrap,
        max_height: Val::Px(MAX_PORT_COLUMN_HEIGHT),
        flex_shrink: 0.0,
        padding: UiRect::vertical(Val::Px(PORT_VERTICAL_PAD)),
        overflow: Overflow::clip(),
        align_items,
        align_content: AlignContent::FlexStart,
        justify_content: JustifyContent::FlexStart,
        row_gap: Val::Px(PORT_ROW_GAP),
        column_gap: Val::Px(PORT_COLUMN_GAP),
        min_width: Val::Px(PORT_DEFAULT_MIN_WIDTH),
        margin: UiRect::horizontal(Val::Px(PORT_HORIZONTAL_MARGIN)),
        ..default()
    };
    if let Some(w) = min_width {
        node.min_width = Val::Px(w);
    }
    node
}

fn spawn_content_container(parent: &mut ChildSpawnerCommands) -> Entity {
    parent
        .spawn((
            Node {
                flex_shrink: 0.0,
                flex_grow: 1.0,
                align_self: AlignSelf::Center,
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                padding: UiRect::axes(
                    Val::Px(CONTENT_HORIZONTAL_PAD),
                    Val::Px(CONTENT_VERTICAL_PAD),
                ),
                overflow: Overflow::clip(),
                ..default()
            },
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            NodeContent,
            Transform::default(),
            GlobalTransform::default(),
        ))
        .id()
}

/// Spawns the clean modular card shell for a node.
pub fn spawn_node_shell(
    commands: &mut Commands,
    asset_server: &AssetServer,
    title: &str,
    pos: Vec2,
) -> NodeUiEntities {
    let mut inputs = Entity::PLACEHOLDER;
    let mut outputs = Entity::PLACEHOLDER;
    let mut content = Entity::PLACEHOLDER;

    let font = asset_server.load(Theme::font_main());

    let root = commands
        .spawn((
            Name::new(format!("Node: {title}")),
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(pos.x),
                top: Val::Px(pos.y),
                width: Val::Auto,
                min_width: Val::Px(NODE_MIN_WIDTH),
                flex_direction: FlexDirection::Column,
                flex_shrink: 0.0,
                border: UiRect::all(Val::Px(NODE_BORDER_WIDTH)),
                border_radius: BorderRadius::all(Val::Px(NODE_BORDER_RADIUS)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Theme::CHASSIS_ALUMINUM),
            BorderColor::from(Theme::CHASSIS_BORDER),
            Interaction::None,
            NodeViewport,
            crate::ui::widgets::expansion::NodeExpansion::default(),
            GlobalZIndex(NODE_Z_INDEX),
            Transform::from_xyz(0.0, 0.0, NODE_Z_INDEX as f32),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
            crate::ui::editor::ManualLayoutSync,
            NodePortLocations::default(),
        ))
        .with_children(|parent| {
            spawn_node_header(parent, title, font);

            parent
                .spawn((
                    Node {
                        flex_direction: FlexDirection::Row,
                        flex_shrink: 0.0,
                        align_items: AlignItems::FlexStart,
                        justify_content: JustifyContent::SpaceBetween,
                        column_gap: Val::Px(BODY_COL_GAP),
                        padding: UiRect::axes(Val::Px(BODY_PADDING_X), Val::Px(BODY_PADDING_Y)),
                        overflow: Overflow::clip(),
                        ..default()
                    },
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                    NodeBody,
                    Transform::default(),
                    GlobalTransform::default(),
                ))
                .with_children(|body| {
                    inputs =
                        spawn_port_container(body, NodeInputContainer, None, AlignItems::FlexStart);
                    content = spawn_content_container(body);
                    outputs = spawn_port_container(
                        body,
                        NodeOutputContainer,
                        Some(OUTPUT_PORT_MIN_WIDTH),
                        AlignItems::FlexEnd,
                    );
                });
        })
        .id();

    NodeUiEntities {
        root,
        inputs,
        outputs,
        content,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_container_wraps_and_is_height_bounded() {
        let node = port_container_node(None, AlignItems::FlexStart);

        assert_eq!(node.flex_wrap, FlexWrap::Wrap);
        assert_eq!(node.max_height, Val::Px(MAX_PORT_COLUMN_HEIGHT));
        assert_eq!(node.flex_direction, FlexDirection::Column);
    }

    #[test]
    fn max_port_column_height_is_reasonable() {
        const _: () = assert!(
            MAX_PORT_COLUMN_HEIGHT > 0.0 && MAX_PORT_COLUMN_HEIGHT <= 600.0,
            "column cap should bound nodes to a usable height"
        );
    }

    #[test]
    fn port_container_honours_min_width_override() {
        let node = port_container_node(Some(OUTPUT_PORT_MIN_WIDTH), AlignItems::FlexEnd);
        assert_eq!(node.min_width, Val::Px(OUTPUT_PORT_MIN_WIDTH));
        assert_eq!(node.align_items, AlignItems::FlexEnd);
    }

    #[test]
    fn sequencer_and_note_to_freq_use_emerald_accent_while_eq_and_filters_use_coral() {
        assert_eq!(
            module_header_accent("Universal Sequencer"),
            HEADER_ACCENT_SEQUENCER_MIDI
        );
        assert_eq!(
            module_header_accent("Euclidean Sequencer"),
            HEADER_ACCENT_SEQUENCER_MIDI
        );
        assert_eq!(
            module_header_accent("Note to Freq"),
            HEADER_ACCENT_SEQUENCER_MIDI
        );
        assert_eq!(
            module_header_accent("Envelope"),
            HEADER_ACCENT_SEQUENCER_MIDI
        );
        assert_eq!(module_header_accent("Ladder Filter"), HEADER_ACCENT_FILTER);
        assert_eq!(module_header_accent("EQ"), HEADER_ACCENT_FILTER);
        assert_eq!(module_header_accent("Parametric EQ"), HEADER_ACCENT_FILTER);
    }

    #[test]
    fn module_header_accent_avoids_substring_misclassifications() {
        assert_eq!(
            module_header_accent("Universal Sequencer"),
            HEADER_ACCENT_SEQUENCER_MIDI
        );
        assert_eq!(
            module_header_accent("Markov Sequencer"),
            HEADER_ACCENT_SEQUENCER_MIDI
        );
        assert_eq!(
            module_header_accent("Euclidean Sequencer"),
            HEADER_ACCENT_SEQUENCER_MIDI
        );
        assert_eq!(
            module_header_accent("Note to Freq"),
            HEADER_ACCENT_SEQUENCER_MIDI
        );

        assert_eq!(
            module_header_accent("Voice Combiner"),
            HEADER_ACCENT_UTILITY
        );
        assert_eq!(module_header_accent("CLAP Host"), HEADER_ACCENT_UTILITY);
        assert_eq!(module_header_accent("Ring Modulator"), HEADER_ACCENT_EFFECT);
        assert_eq!(module_header_accent("Noise Gate"), HEADER_ACCENT_EFFECT);
        assert_eq!(module_header_accent("Metering"), HEADER_ACCENT_UTILITY);

        assert_eq!(module_header_accent("Eq"), HEADER_ACCENT_FILTER);
        assert_eq!(module_header_accent("DynamicEq"), HEADER_ACCENT_FILTER);
        assert_eq!(module_header_accent("Comb Filter"), HEADER_ACCENT_FILTER);
        assert_eq!(module_header_accent("Clap Synth"), HEADER_ACCENT_SOURCE);
        assert_eq!(module_header_accent("HiHat Synth"), HEADER_ACCENT_SOURCE);
        assert_eq!(module_header_accent("FM"), HEADER_ACCENT_SOURCE);
        assert_eq!(module_header_accent("LFO"), HEADER_ACCENT_MODULATION);
        assert_eq!(module_header_accent("Reverb"), HEADER_ACCENT_EFFECT);
        assert_eq!(module_header_accent("Tona"), HEADER_ACCENT_TONA);
    }
}
