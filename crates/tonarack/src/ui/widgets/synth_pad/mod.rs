//! Interactive touch-friendly Synth Performance Pad.
//!
//! Provides one-tap sound character presets (`Acid`, `Reese`, `Pluck`, `Pad`, `Lead`),
//! a monochrome-at-rest node-scoped touch audition trigger (`Play`), and a borderless 2D
//! `Cutoff × Resonance` XY morph pad with cached zero-scan control synchronization.

use audio_engine::events::{MidiEvent, TimedMidiEvent};
use bevy::{
    prelude::*,
    ui::{RelativeCursorPosition, Val},
};
use vut::Interaction;

use crate::{
    audio::{
        backend::{AudioBackend, AudioCommand},
        graph::NodeId,
    },
    core::events::AppEvent,
    ui::{
        theme::Theme,
        widgets::{
            blocks_lens::NodeBypassed, find_node_id, knob::Knob, node::NodeCollapsed,
            radio_group::RadioGroup,
        },
    },
};

mod presets_and_math;
mod spawn;
#[cfg(test)]
mod tests;

pub use presets_and_math::*;
use spawn::hydrate_synth_readout_mono_font;
pub use spawn::spawn_synth_performance_pad;

const DEFAULT_FILTER_TYPE_INDEX: u8 = 5;
const MAX_FILTER_TYPE_INDEX: u8 = 8;
const DEFAULT_PAD_CUTOFF_HZ: f32 = 2400.0;
const DEFAULT_PAD_NORM_Y: f32 = 0.25;
const AUDITION_CHORD_NOTES: [u8; 3] = [72, 75, 79];
const AUDITION_VELOCITY: f32 = 0.68;
pub(super) const PERCENT_SCALE: f32 = 100.0;
pub(super) const PUCK_MIN_X_NORM: f32 = 0.05;
pub(super) const PUCK_MAX_X_NORM: f32 = 0.95;
pub(super) const PUCK_TOP_OFFSET_NORM: f32 = 0.30;
pub(super) const PUCK_VERTICAL_SPAN_NORM: f32 = 0.58;
/// Center-origin offset converting Bevy 0.20's `RelativeCursorPosition::normalized` (`[-0.5, +0.5]`) into `[0.0, 1.0]`.
const RELATIVE_CURSOR_CENTER_OFFSET: f32 = 0.5;
const CUTOFF_HIGHLIGHT_BAND: f32 = 0.09;
/// Minimum delta required before syncing knobs or emitting new [`AppEvent::ParameterChange`] events.
const KNOB_SYNC_EPS: f32 = 1e-4;
const VISUAL_RENDER_EPS: f32 = 1e-3;
const MAX_NODE_ANCESTOR_HOPS: usize = 10;

pub(super) const PILL_IDLE_BG: Color = Theme::CHASSIS_KEYCAP;
const PILL_ACTIVE_BG: Color = Color::srgb(0.76, 0.48, 0.14);
const PILL_ACTIVE_TEXT: Color = Color::WHITE;
pub(super) const PILL_IDLE_TEXT: Color = Theme::INK_PRIMARY;
pub(super) const MORPH_BAR_REST_COLOR: Color = Color::srgba(0.42, 0.50, 0.62, 0.22);
const MORPH_BAR_PASSBAND_COLOR: Color = Color::srgba(0.22, 0.74, 0.92, 0.48);
const MORPH_BAR_CUTOFF_COLOR: Color = Color::srgba(0.95, 0.68, 0.24, 0.88);
const MORPH_PASSBAND_HEIGHT_FLOOR: f32 = 0.28;

/// Converts a Bevy 0.20 [`RelativeCursorPosition::normalized`] vector into `[0.0, 1.0]` pad UV.
///
/// Maps center-origin `(-0.5, -0.5)` top-left .. `(+0.5, +0.5)` bottom-right onto
/// left-to-right `norm_x` and bottom-to-top `norm_y`.
#[must_use]
pub fn normalized_cursor_to_pad_uv(pos: Vec2) -> (f32, f32) {
    let x = if pos.x.is_finite() {
        (pos.x + RELATIVE_CURSOR_CENTER_OFFSET).clamp(0.0, 1.0)
    } else {
        RELATIVE_CURSOR_CENTER_OFFSET
    };
    let y = if pos.y.is_finite() {
        (RELATIVE_CURSOR_CENTER_OFFSET - pos.y).clamp(0.0, 1.0)
    } else {
        RELATIVE_CURSOR_CENTER_OFFSET
    };
    (x, y)
}

/// Touch button on a `Synth` or `Poly Synth` node that loads a [`SynthCharacterPreset`].
#[derive(Component, Debug, Clone, Copy)]
pub struct SynthPatchButton {
    pub preset: SynthCharacterPreset,
}

/// Momentary monochrome touch button auditioning a chord directly on its owning synth node.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct SynthAuditionButton {
    pub is_playing: bool,
}

/// Marker on the text child inside [`SynthAuditionButton`].
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct SynthAuditionLabel;

/// Interactive 2D touch morph pad caching its sibling `Knob` and `RadioGroup` entities.
#[derive(Component, Debug, Clone, Copy)]
pub struct SynthMorphPad {
    /// Normalized horizontal position `[0.0, 1.0]` mapped logarithmically to `80 Hz .. 16 kHz`.
    pub norm_x: f32,
    /// Normalized vertical position `[0.0, 1.0]` mapped to Resonance & Timbre.
    pub norm_y: f32,
    /// Active filter topology index (`0..=8`).
    pub filter_type: u8,
    /// Whether the user is actively dragging/pressing the pad.
    pub is_dragging: bool,
    /// Last `(norm_x, norm_y)` emitted as `AppEvent::ParameterChange` during active manipulation.
    last_emitted_uv: Option<(f32, f32)>,
    cached_owner: Option<(Entity, NodeId)>,
    cached_cutoff_knob: Option<Entity>,
    cached_resonance_knob: Option<Entity>,
    cached_timbre_knob: Option<Entity>,
    cached_filter_radio: Option<Entity>,
    controls_resolved: bool,
    last_rendered_x: f32,
    last_rendered_y: f32,
    last_rendered_filter: u8,
}

impl Default for SynthMorphPad {
    fn default() -> Self {
        let initial_x = norm_x_from_cutoff_hz(DEFAULT_PAD_CUTOFF_HZ);
        Self {
            norm_x: initial_x,
            norm_y: DEFAULT_PAD_NORM_Y,
            filter_type: DEFAULT_FILTER_TYPE_INDEX,
            is_dragging: false,
            last_emitted_uv: None,
            cached_owner: None,
            cached_cutoff_knob: None,
            cached_resonance_knob: None,
            cached_timbre_knob: None,
            cached_filter_radio: None,
            controls_resolved: false,
            last_rendered_x: initial_x,
            last_rendered_y: DEFAULT_PAD_NORM_Y,
            last_rendered_filter: DEFAULT_FILTER_TYPE_INDEX,
        }
    }
}

/// Marker for a vertical filter frequency-response bar inside a [`SynthMorphPad`].
#[derive(Component, Debug, Clone, Copy)]
pub struct SynthMorphResponseBar {
    pub index: usize,
}

/// Marker for the circular touch puck inside a [`SynthMorphPad`].
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct SynthMorphCursor;

/// Marker for the live filter-curve [`SvgIcon`](crate::ui::widgets::svg_icons::SvgIcon) inside [`SynthMorphPad`].
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct SynthMorphFilterIcon;

/// Marker for the live fixed-width monospace readout text inside a [`SynthMorphPad`].
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct SynthMorphReadoutText;

type PatchBtnChangedQuery<'w, 's> =
    Query<'w, 's, (Entity, &'static Interaction, &'static SynthPatchButton), Changed<Interaction>>;

type AllPatchBtnsQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Interaction,
        &'static SynthPatchButton,
        &'static mut BackgroundColor,
        &'static Children,
    ),
>;

type PatchRadioAndPadQueries<'w, 's> = (
    Query<'w, 's, (Entity, &'static mut RadioGroup)>,
    Query<'w, 's, (Entity, &'static mut SynthMorphPad)>,
);

type PatchBtnLeafVisualQueries<'w, 's> = (
    Query<'w, 's, &'static mut TextColor, Without<SynthAuditionLabel>>,
    Query<'w, 's, &'static mut crate::ui::widgets::svg_icons::SvgIcon, Without<SynthAuditionLabel>>,
);

/// Applies one-tap [`SynthCharacterPreset`] parameters and highlights strictly the active preset pill.
pub fn handle_synth_patch_buttons(
    changed_q: PatchBtnChangedQuery,
    mut all_btns_q: AllPatchBtnsQuery,
    (mut text_col_q, mut icon_q): PatchBtnLeafVisualQueries,
    mut knobs_q: Query<(
        Entity,
        &mut Knob,
        Option<&mut vut::widgets::encoder::EncoderState>,
    )>,
    (mut radios_q, mut pads_q): PatchRadioAndPadQueries,
    (node_id_q, parent_q): (Query<&NodeId>, Query<&ChildOf>),
    (theme_mode, mut app_events): (
        Option<Res<crate::ui::theme::WorkspaceThemeMode>>,
        MessageWriter<AppEvent>,
    ),
) {
    if changed_q.is_empty() {
        return;
    }
    let palette = crate::ui::theme::WorkspaceThemeMode::resolve(theme_mode.as_deref()).palette();
    let pill_idle_bg = palette.chassis_keycap;
    let pill_hover_bg = palette.chassis_keycap_hover;
    let pill_idle_text = palette.ink_primary;

    let mut triggered: Vec<(NodeId, SynthCharacterPreset)> = Vec::new();
    for (btn_ent, inter, patch_btn) in &changed_q {
        if *inter == Interaction::Pressed
            && let Some(node_id) = find_node_id(btn_ent, &node_id_q, &parent_q)
        {
            triggered.push((node_id, patch_btn.preset));
        }
    }

    if triggered.is_empty() {
        for (btn_ent, inter, _, mut bg, _) in &mut all_btns_q {
            if changed_q.contains(btn_ent) && bg.0 != PILL_ACTIVE_BG {
                let target = if *inter == Interaction::Hovered {
                    pill_hover_bg
                } else {
                    pill_idle_bg
                };
                if bg.0 != target {
                    bg.0 = target;
                }
            }
        }
        return;
    }

    for (target_node_id, preset) in triggered {
        let params = preset.parameters();

        for (knob_ent, mut knob, enc_opt) in &mut knobs_q {
            if find_node_id(knob_ent, &node_id_q, &parent_q) == Some(target_node_id)
                && let Some(&(_, raw_val)) = params.iter().find(|(n, _)| *n == knob.param_name)
            {
                let clamped = raw_val.clamp(knob.min, knob.max);
                knob.value = clamped;
                knob.effective_value = clamped;
                if let Some(mut enc) = enc_opt {
                    enc.current = clamped;
                }
            }
        }

        for (radio_ent, mut radio) in &mut radios_q {
            if find_node_id(radio_ent, &node_id_q, &parent_q) == Some(target_node_id)
                && let Some(&(_, raw_val)) = params.iter().find(|(n, _)| *n == radio.param_name)
            {
                radio.selected_index =
                    (raw_val.round() as usize).min(radio.options.len().saturating_sub(1));
            }
        }

        if let Some(&(_, ft_val)) = params.iter().find(|(n, _)| *n == "filter_type") {
            let ft_idx = ft_val.round().clamp(0.0, f32::from(MAX_FILTER_TYPE_INDEX)) as u8;
            for (pad_ent, mut pad) in &mut pads_q {
                if find_node_id(pad_ent, &node_id_q, &parent_q) == Some(target_node_id) {
                    pad.filter_type = ft_idx;
                    pad.last_emitted_uv = None;
                }
            }
        }

        for &(param_name, val) in params {
            app_events.write(AppEvent::ParameterChange {
                node_id: target_node_id.0,
                param_name: param_name.to_string(),
                value: val,
            });
        }

        for (btn_ent, _, patch_btn, mut bg, children) in &mut all_btns_q {
            if find_node_id(btn_ent, &node_id_q, &parent_q) == Some(target_node_id) {
                let is_selected = patch_btn.preset == preset;
                bg.0 = if is_selected {
                    PILL_ACTIVE_BG
                } else {
                    pill_idle_bg
                };
                let text_target = if is_selected {
                    PILL_ACTIVE_TEXT
                } else {
                    pill_idle_text
                };
                for &child in children {
                    if let Ok(mut tc) = text_col_q.get_mut(child) {
                        tc.0 = text_target;
                    }
                    if let Ok(mut svg) = icon_q.get_mut(child) {
                        svg.color = text_target;
                    }
                }
            }
        }
    }
}

fn find_owner_node_state(
    start: Entity,
    node_q: &Query<(Entity, &NodeId, Has<NodeCollapsed>, Has<NodeBypassed>)>,
    parent_q: &Query<&ChildOf>,
) -> Option<(Entity, NodeId, bool)> {
    let mut current = start;
    for _ in 0..MAX_NODE_ANCESTOR_HOPS {
        if let Ok((ent, nid, collapsed, bypassed)) = node_q.get(current) {
            return Some((ent, *nid, collapsed || bypassed));
        }
        let Ok(parent) = parent_q.get(current) else {
            break;
        };
        current = parent.0;
    }
    None
}

fn dispatch_audition_midi(backend: Option<&AudioBackend>, node_id: NodeId, note_on: bool) {
    let Some(be) = backend else {
        return;
    };
    let events: Vec<TimedMidiEvent> = AUDITION_CHORD_NOTES
        .into_iter()
        .map(|note| TimedMidiEvent {
            timing: 0,
            event: if note_on {
                MidiEvent::NoteOn {
                    channel: 0,
                    note,
                    velocity: AUDITION_VELOCITY,
                }
            } else {
                MidiEvent::NoteOff {
                    channel: 0,
                    note,
                    velocity: 0.0,
                }
            },
        })
        .collect();
    if let Err(e) = be.command_sender.send(AudioCommand::SendNodeMessage(
        node_id.into(),
        audio_engine::graph::GraphMessage::MidiEvent(events),
    )) {
        warn!("Failed to send audition MIDI to {node_id:?}: {e:?}");
    }
}

type AuditionBtnQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Interaction,
        &'static mut SynthAuditionButton,
        &'static mut BackgroundColor,
        &'static Children,
    ),
>;

/// Triggers and releases the node-scoped audition chord across presses, outside releases, and bypass.
pub fn handle_synth_audition_button(
    mut btn_q: AuditionBtnQuery,
    changed_q: Query<(), (Changed<Interaction>, With<SynthAuditionButton>)>,
    mut icon_q: Query<&mut crate::ui::widgets::svg_icons::SvgIcon, With<SynthAuditionLabel>>,
    (mouse_button, touches): (Option<Res<ButtonInput<MouseButton>>>, Option<Res<Touches>>),
    node_q: MorphOwnerNodeQuery,
    parent_q: Query<&ChildOf>,
    (theme_mode, backend): (
        Option<Res<crate::ui::theme::WorkspaceThemeMode>>,
        Option<Res<AudioBackend>>,
    ),
) {
    let any_currently_playing = btn_q.iter().any(|(_, _, a, _, _)| a.is_playing);
    if !any_currently_playing && changed_q.is_empty() {
        return;
    }
    let palette = crate::ui::theme::WorkspaceThemeMode::resolve(theme_mode.as_deref()).palette();

    let pointer_released_globally = mouse_button
        .as_ref()
        .is_some_and(|mb| !mb.pressed(MouseButton::Left))
        && touches.as_ref().is_none_or(|t| t.iter().next().is_none());

    for (btn_ent, inter, mut audition, mut bg, children) in &mut btn_q {
        let owner = find_owner_node_state(btn_ent, &node_q, &parent_q);
        let node_muted = owner.is_some_and(|(_, _, muted)| muted);
        let want_playing =
            *inter == Interaction::Pressed && !node_muted && !pointer_released_globally;

        let target_bg = if want_playing {
            PILL_ACTIVE_BG
        } else if *inter == Interaction::Hovered {
            palette.chassis_keycap_hover
        } else {
            palette.chassis_keycap
        };
        if bg.0 != target_bg {
            bg.0 = target_bg;
        }
        let target_text = if want_playing {
            PILL_ACTIVE_TEXT
        } else {
            PILL_IDLE_TEXT
        };
        let want_icon = if want_playing {
            crate::ui::widgets::svg_icons::SvgIconKind::PauseBars
        } else {
            crate::ui::widgets::svg_icons::SvgIconKind::PlayTriangle
        };
        for &child in children {
            if let Ok(mut svg) = icon_q.get_mut(child)
                && (svg.color != target_text || svg.kind != want_icon)
            {
                svg.color = target_text;
                svg.kind = want_icon;
            }
        }

        if audition.is_playing != want_playing {
            audition.is_playing = want_playing;
            if let Some((_, node_id, _)) = owner {
                dispatch_audition_midi(backend.as_deref(), node_id, want_playing);
            }
        }
    }
}

fn resolve_pad_sibling_controls(
    pad: &mut SynthMorphPad,
    owner_entity: Entity,
    children_q: &Query<&Children>,
    knobs_q: &SiblingKnobQuery,
    radios_q: &Query<&RadioGroup>,
    stack: &mut Vec<Entity>,
) {
    pad.cached_cutoff_knob = None;
    pad.cached_resonance_knob = None;
    pad.cached_timbre_knob = None;
    pad.cached_filter_radio = None;

    stack.clear();
    stack.push(owner_entity);
    while let Some(curr) = stack.pop() {
        if let Ok((knob, _)) = knobs_q.get(curr) {
            match knob.param_name.as_str() {
                "cutoff" => pad.cached_cutoff_knob = Some(curr),
                "resonance" => pad.cached_resonance_knob = Some(curr),
                "timbre" => pad.cached_timbre_knob = Some(curr),
                _ => {}
            }
        } else if let Ok(radio) = radios_q.get(curr)
            && radio.param_name == "filter_type"
        {
            pad.cached_filter_radio = Some(curr);
        }
        if let Ok(ch) = children_q.get(curr) {
            stack.extend_from_slice(ch);
        }
    }
    pad.controls_resolved = pad.cached_cutoff_knob.is_some() || pad.cached_resonance_knob.is_some();
}

type SiblingKnobQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Knob,
        Option<&'static mut vut::widgets::encoder::EncoderState>,
    ),
>;

type MorphPadQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut SynthMorphPad,
        &'static Interaction,
        &'static RelativeCursorPosition,
        &'static Children,
    ),
>;

type MorphCursorQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Node,
    (
        With<SynthMorphCursor>,
        Without<SynthMorphReadoutText>,
        Without<SynthMorphResponseBar>,
    ),
>;

type MorphBarQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static SynthMorphResponseBar,
        &'static mut Node,
        &'static mut BackgroundColor,
    ),
    (Without<SynthMorphCursor>, Without<SynthMorphReadoutText>),
>;

type MorphOwnerNodeQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static NodeId,
        Has<NodeCollapsed>,
        Has<NodeBypassed>,
    ),
>;
type MorphHierarchyQueries<'w, 's> = (
    MorphOwnerNodeQuery<'w, 's>,
    Query<'w, 's, &'static ChildOf>,
    Query<'w, 's, &'static Children>,
);

type MorphVisualQueries<'w, 's> = (
    MorphCursorQuery<'w, 's>,
    MorphBarQuery<'w, 's>,
    Query<'w, 's, &'static mut Text, With<SynthMorphReadoutText>>,
    Query<'w, 's, &'static mut crate::ui::widgets::svg_icons::SvgIcon, With<SynthMorphFilterIcon>>,
);

/// Bidirectionally syncs [`SynthMorphPad`] with cached sibling controls and refreshes visuals on change.
pub fn handle_synth_morph_pad_updates(
    mut pads_q: MorphPadQuery,
    mut knobs_q: SiblingKnobQuery,
    radios_q: Query<&RadioGroup>,
    (mut cursor_q, mut bar_q, mut readout_q, mut filter_icon_q): MorphVisualQueries,
    (node_q, parent_q, children_q): MorphHierarchyQueries,
    mut app_events: MessageWriter<AppEvent>,
    mut scratch_stack: Local<Vec<Entity>>,
) {
    for (pad_ent, mut pad, inter, rel, children) in &mut pads_q {
        let owner_opt = if let Some((owner_ent, nid)) = pad.cached_owner
            && let Ok((_, _, collapsed, _)) = node_q.get(owner_ent)
        {
            Some((owner_ent, nid, collapsed))
        } else {
            find_owner_node_state(pad_ent, &node_q, &parent_q)
        };
        let Some((owner_ent, node_id, is_collapsed)) = owner_opt else {
            continue;
        };
        if is_collapsed {
            if pad.is_dragging || pad.last_emitted_uv.is_some() {
                pad.is_dragging = false;
                pad.last_emitted_uv = None;
            }
            continue;
        }

        if pad.cached_owner != Some((owner_ent, node_id)) {
            pad.cached_owner = Some((owner_ent, node_id));
            pad.controls_resolved = false;
        }
        let cache_stale = pad.cached_cutoff_knob.is_some_and(|e| !knobs_q.contains(e))
            || pad
                .cached_resonance_knob
                .is_some_and(|e| !knobs_q.contains(e));
        if !pad.controls_resolved || cache_stale {
            resolve_pad_sibling_controls(
                &mut pad,
                owner_ent,
                &children_q,
                &knobs_q,
                &radios_q,
                &mut scratch_stack,
            );
        }

        if *inter == Interaction::Pressed
            && let Some(pos) = rel.normalized
        {
            let (nx, ny) = normalized_cursor_to_pad_uv(pos);
            if (pad.norm_x - nx).abs() > KNOB_SYNC_EPS
                || (pad.norm_y - ny).abs() > KNOB_SYNC_EPS
                || !pad.is_dragging
            {
                pad.norm_x = nx;
                pad.norm_y = ny;
                pad.is_dragging = true;
            }
        }

        if let Some(radio_ent) = pad.cached_filter_radio
            && let Ok(radio) = radios_q.get(radio_ent)
        {
            let ft = (radio.selected_index as u8).min(MAX_FILTER_TYPE_INDEX);
            if pad.filter_type != ft {
                pad.filter_type = ft;
            }
        }

        if pad.is_dragging || *inter == Interaction::Pressed {
            let uv_changed = pad.last_emitted_uv.is_none_or(|(lx, ly)| {
                (pad.norm_x - lx).abs() > KNOB_SYNC_EPS || (pad.norm_y - ly).abs() > KNOB_SYNC_EPS
            });
            if uv_changed {
                let cutoff_hz = cutoff_hz_from_norm_x(pad.norm_x);
                let resonance = (pad.norm_y * MORPH_MAX_RESONANCE).clamp(0.0, MORPH_MAX_RESONANCE);
                let timbre = (pad.norm_y * MORPH_MAX_TIMBRE).clamp(0.0, MORPH_MAX_TIMBRE);

                for (opt_ent, target_val) in [
                    (pad.cached_cutoff_knob, cutoff_hz),
                    (pad.cached_resonance_knob, resonance),
                    (pad.cached_timbre_knob, timbre),
                ] {
                    if let Some(k_ent) = opt_ent
                        && let Ok((mut knob, enc_opt)) = knobs_q.get_mut(k_ent)
                    {
                        let clamped = target_val.clamp(knob.min, knob.max);
                        if (knob.value - clamped).abs() > KNOB_SYNC_EPS {
                            knob.value = clamped;
                            knob.effective_value = clamped;
                            if let Some(mut enc) = enc_opt {
                                enc.current = clamped;
                            }
                        }
                    }
                }

                for (param_name, value) in [
                    ("cutoff", cutoff_hz),
                    ("resonance", resonance),
                    ("timbre", timbre),
                ] {
                    app_events.write(AppEvent::ParameterChange {
                        node_id: node_id.0,
                        param_name: param_name.to_string(),
                        value,
                    });
                }
                pad.last_emitted_uv = Some((pad.norm_x, pad.norm_y));
            }
        } else {
            if pad.last_emitted_uv.is_some() {
                pad.last_emitted_uv = None;
            }
            if let Some(k_ent) = pad.cached_cutoff_knob
                && let Ok((knob, _)) = knobs_q.get(k_ent)
            {
                let nx = norm_x_from_cutoff_hz(knob.value);
                if (pad.norm_x - nx).abs() > VISUAL_RENDER_EPS {
                    pad.norm_x = nx;
                }
            }
            if let Some(k_ent) = pad.cached_resonance_knob
                && let Ok((knob, _)) = knobs_q.get(k_ent)
            {
                let ny = (knob.value / MORPH_MAX_RESONANCE).clamp(0.0, 1.0);
                if (pad.norm_y - ny).abs() > VISUAL_RENDER_EPS {
                    pad.norm_y = ny;
                }
            }
        }

        let state_unchanged = (pad.norm_x - pad.last_rendered_x).abs() <= KNOB_SYNC_EPS
            && (pad.norm_y - pad.last_rendered_y).abs() <= KNOB_SYNC_EPS
            && pad.filter_type == pad.last_rendered_filter;
        if state_unchanged {
            continue;
        }
        let norm_x = pad.norm_x;
        let norm_y = pad.norm_y;
        let filter_type = pad.filter_type;
        pad.last_rendered_x = norm_x;
        pad.last_rendered_y = norm_y;
        pad.last_rendered_filter = filter_type;

        let cutoff_hz = cutoff_hz_from_norm_x(norm_x);
        let resonance = (norm_y * MORPH_MAX_RESONANCE).clamp(0.0, MORPH_MAX_RESONANCE);
        let label_str = format_morph_readout_with_topology(
            filter_topology_short_label(filter_type),
            cutoff_hz,
            resonance,
        );
        let new_left = Val::Percent(norm_x.clamp(PUCK_MIN_X_NORM, PUCK_MAX_X_NORM) * PERCENT_SCALE);
        let new_top = Val::Percent(
            (PUCK_TOP_OFFSET_NORM + (1.0 - norm_y).clamp(0.0, 1.0) * PUCK_VERTICAL_SPAN_NORM)
                * PERCENT_SCALE,
        );
        let bar_denom = (MORPH_RESPONSE_BAR_COUNT.saturating_sub(1)).max(1) as f32;

        for &child in children {
            if let Ok(mut cursor_node) = cursor_q.get_mut(child) {
                if cursor_node.left != new_left {
                    cursor_node.left = new_left;
                }
                if cursor_node.top != new_top {
                    cursor_node.top = new_top;
                }
            } else if let Ok((bar, mut bar_node, mut bar_bg)) = bar_q.get_mut(child) {
                let h = compute_morph_response_bar_height(bar.index, norm_x, norm_y, filter_type);
                let new_h = Val::Percent(h * PERCENT_SCALE);
                if bar_node.height != new_h {
                    bar_node.height = new_h;
                }
                let bar_pos = bar.index as f32 / bar_denom;
                let target_color = if (bar_pos - norm_x).abs() < CUTOFF_HIGHLIGHT_BAND {
                    MORPH_BAR_CUTOFF_COLOR
                } else if h >= MORPH_PASSBAND_HEIGHT_FLOOR {
                    MORPH_BAR_PASSBAND_COLOR
                } else {
                    MORPH_BAR_REST_COLOR
                };
                if bar_bg.0 != target_color {
                    bar_bg.0 = target_color;
                }
            } else if let Ok(mut txt) = readout_q.get_mut(child) {
                if **txt != label_str {
                    txt.0.clone_from(&label_str);
                }
            } else if let Ok(mut filter_svg) = filter_icon_q.get_mut(child) {
                let want_kind = filter_topology_icon_kind(filter_type);
                if filter_svg.kind != want_kind {
                    filter_svg.kind = want_kind;
                }
            }
        }
    }
}

/// Plugin registering interactive [`SynthMorphPad`], [`SynthPatchButton`], and [`SynthAuditionButton`] systems.
#[derive(Debug)]
pub struct SynthPadPlugin;

impl Plugin for SynthPadPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                hydrate_synth_readout_mono_font,
                handle_synth_patch_buttons,
                handle_synth_audition_button,
                handle_synth_morph_pad_updates,
            )
                .chain(),
        );
    }
}
