//! Game vitals, ability cooldowns, and modality-aware input prompts:
//! [`ResourceBar`], [`CooldownIcon`], and [`InputPromptBadge`].

mod cooldown;

use core::fmt::Write as _;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
pub(in crate::widgets::hud) use cooldown::update_cooldown_icons;
pub use cooldown::{CooldownIcon, CooldownIconState, CooldownTriggered};
use vut_core::{
    A11yRole, ContourRimSpec, DamageTrailState, RgbaColor, ShapeContour, StylizedSurfaceSpec,
    TextRole,
};

use crate::{
    accessibility::{A11yNode, A11yPreferencesRes},
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    surfaces::ContourSurface,
    theme::{BorderRole, InkRole, RadiusRole, SurfaceRole, ThemedStyle},
    touch::InputModality,
    widget::Widget,
};

/// Visual tone for a game HUD [`ResourceBar`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResourceBarTone {
    /// Health / vitality bar (danger red fill, warm ghost trail).
    #[default]
    Health,
    /// Mana / energy / boost bar (primary accent fill).
    Energy,
    /// Stamina / shield bar (secondary / success fill).
    Stamina,
}

/// Live animated state for [`ResourceBar`] / `SegmentedHealthBar`.
#[derive(Component, Debug, Clone)]
pub struct ResourceBarState {
    /// Resource name (e.g., `"HP"`, `"Stamina"`).
    pub label: String,
    /// Maximum nominal value (for numeric display `74 / 100`).
    pub max_value: f32,
    /// Pure `#![no_std]` delayed damage-trail + low-resource pulse solver.
    pub trail: DamageTrailState,
    /// Visual tone.
    pub tone: ResourceBarTone,
    /// `true` while damage trail or low-health pulse is active.
    pub animating: bool,
}

impl ResourceBarState {
    /// Sets the current absolute value (e.g., `62.0` out of `100.0`).
    pub fn set_value(&mut self, value: f32) {
        let max = self.max_value.max(1e-4);
        self.trail.set_current((value / max).clamp(0.0, 1.0));
    }

    /// Sets the shield / overheal overlay fraction in `0.0..=1.0`.
    pub const fn set_shield_fraction(&mut self, frac: f32) {
        self.trail.shield = frac.clamp(0.0, 1.0);
    }
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct ResourceBarFillPart;

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct ResourceBarTrailPart;

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct ResourceBarShieldTrack;

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct ResourceBarShieldPart;

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct ResourceBarValueText;

#[derive(Component, Debug, Clone)]
pub(crate) struct ResourceBarParts {
    pub value_text: Entity,
    pub shield_track: Entity,
    pub shield_fill: Entity,
    pub fills: Vec<(Entity, u8, u8)>,
    pub trails: Vec<(Entity, u8, u8)>,
}

fn segment_fill_percent(frac: f32, index: u8, count: u8) -> f32 {
    if count <= 1 {
        return frac.clamp(0.0, 1.0) * 100.0;
    }
    let scaled = frac.clamp(0.0, 1.0) * f32::from(count);
    (scaled - f32::from(index)).clamp(0.0, 1.0) * 100.0
}

fn write_resource_readout(
    out: &mut String,
    current: f32,
    max_value: f32,
    shield_frac: f32,
) -> core::fmt::Result {
    out.clear();
    if shield_frac > 0.005 {
        let shield_val = shield_frac * max_value;
        write!(out, "{current:.0} (+{shield_val:.0}) / {max_value:.0}")
    } else {
        write!(out, "{current:.0} / {max_value:.0}")
    }
}

fn format_resource_readout(current: f32, max_value: f32, shield_frac: f32) -> String {
    let mut out = String::with_capacity(24);
    if let Err(err) = write_resource_readout(&mut out, current, max_value, shield_frac) {
        tracing::warn!("ResourceBar readout formatting failed: {err}");
    }
    out
}

/// Game HUD resource / segmented health bar with damage trail and shield overlay.
///
/// Features a delayed spring damage-trail ghost bar, optional shield/overheal overlay,
/// discrete segment ticks, low-health pulse (respecting `reduced_motion`), and `A11yRole::Meter`.
#[derive(Debug)]
pub struct ResourceBar {
    /// Resource label (e.g., `"Health"`, `"Shield"`).
    pub label: String,
    /// Initial current value.
    pub current: f32,
    /// Maximum value (`100.0` default).
    pub max_value: f32,
    /// Initial shield overlay fraction `0.0..=1.0`.
    pub shield_fraction: f32,
    /// Optional trailing ghost fill initial fraction (defaults to `current / max_value`).
    pub initial_trail_fraction: Option<f32>,
    /// Number of discrete visual segments (`0` = smooth continuous bar, e.g., `5` or `10` = segmented).
    pub segments: u8,
    /// Visual color tone.
    pub tone: ResourceBarTone,
    /// Bar height in logical px (`16 px` default).
    pub height_px: f32,
    /// Style modifier.
    pub modifier: Modifier,
}

impl ResourceBar {
    /// Creates a new resource bar (`current` out of `max_value`).
    #[must_use]
    pub fn new(label: impl Into<String>, current: f32, max_value: f32) -> Self {
        Self {
            label: label.into(),
            current,
            max_value: max_value.max(1.0),
            shield_fraction: 0.0,
            initial_trail_fraction: None,
            segments: 0,
            tone: ResourceBarTone::Health,
            height_px: 10.0,
            modifier: Modifier::new(),
        }
    }

    /// Sets the track height in logical px (`10 px` default).
    #[must_use]
    pub const fn height(mut self, height_px: f32) -> Self {
        self.height_px = height_px.max(4.0);
        self
    }

    /// Sets visual color tone (`Health`, `Energy`, `Stamina`).
    #[must_use]
    pub const fn tone(mut self, tone: ResourceBarTone) -> Self {
        self.tone = tone;
        self
    }

    /// Enables segmented health-bar divider ticks (`segments` equal blocks).
    #[must_use]
    pub const fn segments(mut self, segments: u8) -> Self {
        self.segments = segments;
        self
    }

    /// Sets initial shield / overheal overlay fraction `0.0..=1.0`.
    #[must_use]
    pub const fn shield(mut self, fraction: f32) -> Self {
        self.shield_fraction = fraction.clamp(0.0, 1.0);
        self
    }

    /// Sets initial damage-trail fraction (useful for showcasing active damage drain).
    #[must_use]
    pub const fn initial_trail(mut self, fraction: f32) -> Self {
        self.initial_trail_fraction = Some(fraction.clamp(0.0, 1.0));
        self
    }
}

impl HasModifier for ResourceBar {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

type SegmentHandleList = Vec<(Entity, u8, u8)>;
type TrackPartHandles = (SegmentHandleList, SegmentHandleList);

/// Translucent warm-gold damage-drain trail ghost tint (hidden whenever `trail <= current`).
const RESOURCE_DAMAGE_TRAIL_COLOR: Color = Color::srgba(1.0, 0.86, 0.56, 0.72);
const RESOURCE_SEG_TRACK_BG: Color = Color::srgba(0.035, 0.045, 0.072, 0.78);
const RESOURCE_SEG_TRACK_BORDER: Color = Color::srgba(0.86, 0.92, 1.0, 0.14);
const RESOURCE_SHIELD_FILL: Color = Color::srgba(0.32, 0.88, 0.96, 0.98);
const TRAIL_VISIBLE_DELTA_PCT: f32 = 0.25;
/// Quantization steps per percentage point (`10.0` = `0.1%` resolution, avoiding sub-pixel Taffy
/// re-layout churn on asymptotic damage-trail decays while preserving exact `0%`/`100%` bounds).
const BAR_PERCENT_QUANT_STEPS: f32 = 10.0;
const BAR_PERCENT_FULL: f32 = 100.0;
const PROMPT_CAP_FILL: RgbaColor = RgbaColor::new(0.055, 0.070, 0.105, 0.90);

#[inline]
fn quantize_bar_percent(pct: f32) -> f32 {
    if pct <= 0.0 {
        0.0
    } else if pct >= BAR_PERCENT_FULL {
        BAR_PERCENT_FULL
    } else {
        (pct * BAR_PERCENT_QUANT_STEPS).round() / BAR_PERCENT_QUANT_STEPS
    }
}
const PROMPT_CAP_RIM: RgbaColor = RgbaColor::new(0.86, 0.92, 1.0, 0.36);

fn spawn_segmented_track(
    col: &mut ChildSpawnerCommands<'_>,
    height_px: f32,
    fill_surface: SurfaceRole,
    trail: DamageTrailState,
    segments: u8,
) -> TrackPartHandles {
    let mut fills = Vec::with_capacity(usize::from(segments));
    let mut trails = Vec::with_capacity(usize::from(segments));
    col.spawn((
        Node {
            flex_direction: FlexDirection::Row,
            width: Val::Percent(100.0),
            height: Val::Px(height_px),
            column_gap: Val::Px(4.0),
            ..default()
        },
        Pickable::IGNORE,
    ))
    .with_children(|row| {
        for seg_idx in 0..segments {
            let trail_pct = segment_fill_percent(trail.trail, seg_idx, segments);
            let fill_pct = segment_fill_percent(trail.current, seg_idx, segments);
            let show_trail = trail_pct > fill_pct + TRAIL_VISIBLE_DELTA_PCT;
            row.spawn((
                Node {
                    flex_grow: 1.0,
                    flex_basis: Val::Px(0.0),
                    height: Val::Percent(100.0),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(2.0)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(RESOURCE_SEG_TRACK_BG),
                BorderColor::all(RESOURCE_SEG_TRACK_BORDER),
                Pickable::IGNORE,
            ))
            .with_children(|cell| {
                let t_ent = cell
                    .spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            display: if show_trail {
                                Display::Flex
                            } else {
                                Display::None
                            },
                            left: Val::Px(0.0),
                            top: Val::Px(0.0),
                            width: Val::Percent(trail_pct),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(RESOURCE_DAMAGE_TRAIL_COLOR),
                        ResourceBarTrailPart,
                        Pickable::IGNORE,
                    ))
                    .id();
                trails.push((t_ent, seg_idx, segments));
                let f_ent = cell
                    .spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(0.0),
                            top: Val::Px(0.0),
                            width: Val::Percent(fill_pct),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        ThemedStyle {
                            surface: Some(fill_surface),
                            force_borderless: true,
                            ..default()
                        },
                        ResourceBarFillPart,
                        Pickable::IGNORE,
                    ))
                    .id();
                fills.push((f_ent, seg_idx, segments));
            });
        }
    });
    (fills, trails)
}

fn spawn_continuous_track(
    col: &mut ChildSpawnerCommands<'_>,
    height_px: f32,
    fill_surface: SurfaceRole,
    trail: DamageTrailState,
) -> TrackPartHandles {
    let mut fill_ent = Entity::PLACEHOLDER;
    let mut trail_ent = Entity::PLACEHOLDER;
    let fill_pct = trail.current * 100.0;
    let trail_pct = trail.trail * 100.0;
    let show_trail = trail_pct > fill_pct + TRAIL_VISIBLE_DELTA_PCT;
    col.spawn((
        Node {
            width: Val::Percent(100.0),
            height: Val::Px(height_px),
            overflow: Overflow::clip(),
            ..default()
        },
        ThemedStyle {
            surface: Some(SurfaceRole::Sunken),
            border: Some(BorderRole::OutlineSubtle),
            radius: Some(RadiusRole::Full),
            ..default()
        },
        Pickable::IGNORE,
    ))
    .with_children(|track| {
        trail_ent = track
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    display: if show_trail {
                        Display::Flex
                    } else {
                        Display::None
                    },
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Percent(trail_pct),
                    height: Val::Percent(100.0),
                    border_radius: BorderRadius::MAX,
                    ..default()
                },
                BackgroundColor(RESOURCE_DAMAGE_TRAIL_COLOR),
                ResourceBarTrailPart,
                Pickable::IGNORE,
            ))
            .id();
        fill_ent = track
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Percent(fill_pct),
                    height: Val::Percent(100.0),
                    ..default()
                },
                ThemedStyle {
                    surface: Some(fill_surface),
                    radius: Some(RadiusRole::Full),
                    force_borderless: true,
                    ..default()
                },
                ResourceBarFillPart,
                Pickable::IGNORE,
            ))
            .id();
    });
    (vec![(fill_ent, 0, 1)], vec![(trail_ent, 0, 1)])
}

fn spawn_shield_sub_track(
    col: &mut ChildSpawnerCommands<'_>,
    shield_frac: f32,
) -> (Entity, Entity) {
    let mut fill_ent = Entity::PLACEHOLDER;
    let track_ent = col
        .spawn((
            Node {
                display: if shield_frac > 0.005 {
                    Display::Flex
                } else {
                    Display::None
                },
                width: Val::Percent(100.0),
                height: Val::Px(5.0),
                overflow: Overflow::clip(),
                ..default()
            },
            ThemedStyle {
                surface: Some(SurfaceRole::Sunken),
                radius: Some(RadiusRole::Full),
                force_borderless: true,
                ..default()
            },
            ResourceBarShieldTrack,
            Pickable::IGNORE,
        ))
        .with_children(|shield_track| {
            fill_ent = shield_track
                .spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(0.0),
                        top: Val::Px(0.0),
                        width: Val::Percent(shield_frac * 100.0),
                        height: Val::Percent(100.0),
                        border_radius: BorderRadius::MAX,
                        ..default()
                    },
                    BackgroundColor(RESOURCE_SHIELD_FILL),
                    ResourceBarShieldPart,
                    Pickable::IGNORE,
                ))
                .id();
        })
        .id();
    (track_ent, fill_ent)
}

fn spawn_resource_bar_track(
    col: &mut ChildSpawnerCommands<'_>,
    height_px: f32,
    fill_surface: SurfaceRole,
    trail: DamageTrailState,
    segments: u8,
    value_text: Entity,
) -> ResourceBarParts {
    let (fills, trails) = if segments > 1 {
        spawn_segmented_track(col, height_px, fill_surface, trail, segments)
    } else {
        spawn_continuous_track(col, height_px, fill_surface, trail)
    };
    let (shield_track, shield_fill) = spawn_shield_sub_track(col, trail.shield);
    ResourceBarParts {
        value_text,
        shield_track,
        shield_fill,
        fills,
        trails,
    }
}

impl Widget for ResourceBar {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let frac = (self.current / self.max_value).clamp(0.0, 1.0);
        let mut trail = DamageTrailState::new(frac, self.shield_fraction);
        if let Some(t) = self.initial_trail_fraction {
            trail.trail = t.max(frac);
        }
        let fill_surface = match self.tone {
            ResourceBarTone::Health => SurfaceRole::Danger,
            ResourceBarTone::Energy => SurfaceRole::Primary,
            ResourceBarTone::Stamina => SurfaceRole::Secondary,
        };
        let readout = format_resource_readout(self.current, self.max_value, self.shield_fraction);
        let initially_animating = trail.trail > trail.current + 1e-4
            || (trail.current <= trail.low_threshold && trail.current > 0.0);
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                row_gap: Val::Px(5.0),
                ..default()
            },
            ResourceBarState {
                label: self.label.clone(),
                max_value: self.max_value,
                trail,
                tone: self.tone,
                animating: initially_animating,
            },
            A11yNode::new(A11yRole::Meter)
                .label(self.label.clone())
                .value(readout.clone())
                .range(0.0, self.max_value, self.current),
            Pickable::IGNORE,
        ));
        self.modifier.apply(&mut cmd);
        let bar_id = cmd.id();

        let mut parts_opt = None;
        cmd.with_children(|col| {
            let mut value_text = Entity::PLACEHOLDER;
            col.spawn(Node {
                flex_direction: FlexDirection::Row,
                width: Val::Percent(100.0),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|hdr| {
                hdr.spawn((
                    Text::new(self.label),
                    TextLayout::no_wrap(),
                    ThemedStyle::text(TextRole::Label, InkRole::OnSurface),
                    TextShadow {
                        offset: Vec2::new(0.0, 1.0),
                        color: Color::srgba(0.0, 0.0, 0.0, 0.85),
                    },
                    Pickable::IGNORE,
                ));
                value_text = hdr
                    .spawn((
                        Text::new(readout),
                        TextLayout::no_wrap(),
                        ThemedStyle::text(TextRole::Numeric, InkRole::OnSurface),
                        TextShadow {
                            offset: Vec2::new(0.0, 1.0),
                            color: Color::srgba(0.0, 0.0, 0.0, 0.85),
                        },
                        ResourceBarValueText,
                        Pickable::IGNORE,
                    ))
                    .id();
            });

            parts_opt = Some(spawn_resource_bar_track(
                col,
                self.height_px,
                fill_surface,
                trail,
                self.segments,
                value_text,
            ));
        });
        if let Some(parts) = parts_opt {
            cmd.insert(parts);
        }

        bar_id
    }
}

type ResourceBarQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut ResourceBarState,
        &'static Node,
        Option<&'static Visibility>,
        Option<Ref<'static, InheritedVisibility>>,
        &'static mut A11yNode,
        Option<&'static ResourceBarParts>,
    ),
>;

type ResourceBarPartNodeQuery<'w, 's> = Query<'w, 's, &'static mut Node, Without<ResourceBarState>>;

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub(crate) fn update_resource_bars(
    time: Res<'_, Time>,
    prefs: Option<Res<'_, A11yPreferencesRes>>,
    mut bars: ResourceBarQuery<'_, '_>,
    mut part_nodes: ResourceBarPartNodeQuery<'_, '_>,
    mut texts: Query<'_, '_, &mut Text>,
    mut readout_buf: Local<'_, String>,
) {
    let reduced = prefs.as_ref().is_some_and(|p| p.0.reduced_motion);
    let dt = time.delta_secs().max(0.0);

    for (mut st, node, vis_self, vis_opt, mut a11y, parts_opt) in &mut bars {
        let state_changed = st.is_changed();
        let vis_changed = vis_opt.as_ref().is_some_and(DetectChanges::is_changed);
        let animating_now = st.as_ref().animating;
        if !state_changed && !animating_now && !vis_changed {
            continue;
        }
        if state_changed || animating_now {
            let still_animating = st.trail.step(dt, reduced);
            if st.as_ref().animating != still_animating {
                st.animating = still_animating;
            }
        }
        if crate::widgets::hud::is_hud_node_hidden(Some(node), vis_self, vis_opt.as_ref()) {
            continue;
        }
        let s = st.as_ref();
        let cur_val = s.trail.current * s.max_value;
        if let Err(err) =
            write_resource_readout(&mut readout_buf, cur_val, s.max_value, s.trail.shield)
        {
            tracing::warn!("ResourceBar readout formatting failed: {err}");
        }
        let a11y_dirty = a11y
            .as_ref()
            .value_now
            .is_none_or(|v| v.to_bits() != cur_val.to_bits())
            || a11y.as_ref().value.as_deref() != Some(readout_buf.as_str());
        if a11y_dirty {
            a11y.value_now = Some(cur_val);
            a11y.value = Some(readout_buf.clone());
        }

        let Some(parts) = parts_opt else {
            continue;
        };
        for &(ent, seg_idx, seg_count) in &parts.fills {
            let next_w = Val::Percent(quantize_bar_percent(segment_fill_percent(
                s.trail.current,
                seg_idx,
                seg_count,
            )));
            if let Ok(mut n) = part_nodes.get_mut(ent)
                && n.as_ref().width != next_w
            {
                n.width = next_w;
            }
        }
        for &(ent, seg_idx, seg_count) in &parts.trails {
            let fill_pct = segment_fill_percent(s.trail.current, seg_idx, seg_count);
            let trail_pct = segment_fill_percent(s.trail.trail, seg_idx, seg_count);
            let next_w = Val::Percent(quantize_bar_percent(trail_pct));
            let next_disp = if trail_pct > fill_pct + TRAIL_VISIBLE_DELTA_PCT {
                Display::Flex
            } else {
                Display::None
            };
            if let Ok(mut n) = part_nodes.get_mut(ent)
                && (n.as_ref().width != next_w || n.as_ref().display != next_disp)
            {
                n.width = next_w;
                n.display = next_disp;
            }
        }
        let shield_w = Val::Percent(quantize_bar_percent(s.trail.shield * BAR_PERCENT_FULL));
        if let Ok(mut n) = part_nodes.get_mut(parts.shield_fill)
            && n.as_ref().width != shield_w
        {
            n.width = shield_w;
        }
        let show_shield = if s.trail.shield > 0.005 {
            Display::Flex
        } else {
            Display::None
        };
        if let Ok(mut n) = part_nodes.get_mut(parts.shield_track)
            && n.as_ref().display != show_shield
        {
            n.display = show_shield;
        }
        if let Ok(mut txt) = texts.get_mut(parts.value_text)
            && txt.as_ref().0 != *readout_buf
        {
            txt.0.clone_from(&readout_buf);
        }
    }
}

/// Modality-specific labels for [`InputPromptBadge`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputPromptBinding {
    /// Keyboard / mouse glyph (e.g., `"E"`, `"SPACE"`, `"RMB"`).
    pub keyboard: String,
    /// Gamepad button glyph (e.g., `"X"`, `"LB"`, `"RT"`).
    pub gamepad: String,
    /// Touch prompt label (e.g., `"TAP"`, `"HOLD"`).
    pub touch: String,
}

impl InputPromptBinding {
    /// Creates a new multi-modality prompt binding.
    #[must_use]
    pub fn new(
        keyboard: impl Into<String>,
        gamepad: impl Into<String>,
        touch: impl Into<String>,
    ) -> Self {
        Self {
            keyboard: keyboard.into(),
            gamepad: gamepad.into(),
            touch: touch.into(),
        }
    }

    /// Selects the active glyph string for `modality`.
    #[must_use]
    pub fn resolve(&self, modality: InputModality) -> &str {
        match modality {
            InputModality::Pointer | InputModality::Pen => &self.keyboard,
            InputModality::Gamepad => &self.gamepad,
            InputModality::Touch => &self.touch,
        }
    }
}

/// Live state for [`InputPromptBadge`].
#[derive(Component, Debug, Clone)]
pub struct InputPromptBadgeState {
    /// Multi-modality glyph table.
    pub binding: InputPromptBinding,
    /// Optional descriptive action caption (e.g., `"Interact"`).
    pub action_label: String,
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct InputPromptGlyphText;

/// Modality-adaptive input glyph badge that automatically swaps between keyboard (`[E]`),
/// gamepad (`(X)`), and touch (`TAP`) prompts whenever [`InputModality`] switches live.
#[derive(Debug)]
pub struct InputPromptBadge {
    /// Glyph table for keyboard, gamepad, and touch.
    pub binding: InputPromptBinding,
    /// Optional human-readable action label rendered beside the keycap pill.
    pub action_label: String,
    /// Style modifier.
    pub modifier: Modifier,
}

impl InputPromptBadge {
    /// Creates an adaptive input prompt badge.
    #[must_use]
    pub fn new(binding: InputPromptBinding, action_label: impl Into<String>) -> Self {
        Self {
            binding,
            action_label: action_label.into(),
            modifier: Modifier::new(),
        }
    }
}

impl HasModifier for InputPromptBadge {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct InputPromptParts {
    pub glyph_text: Entity,
}

impl Widget for InputPromptBadge {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let initial_glyph = self.binding.keyboard.clone();
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(6.0),
                ..default()
            },
            InputPromptBadgeState {
                binding: self.binding,
                action_label: self.action_label.clone(),
            },
            A11yNode::new(A11yRole::StaticText)
                .label(self.action_label.clone())
                .value(initial_glyph.clone()),
            Pickable::IGNORE,
        ));
        self.modifier.apply(&mut cmd);
        let badge = cmd.id();

        let cap_spec = StylizedSurfaceSpec::from_contour(ShapeContour::AsymmetricCutCard {
            cut_tl_px: 0.0,
            cut_tr_px: 5.0,
            cut_br_px: 0.0,
            cut_bl_px: 5.0,
        })
        .with_fill(PROMPT_CAP_FILL)
        .with_rim(ContourRimSpec {
            stroke_color: PROMPT_CAP_RIM,
            stroke_width_px: 1.2,
            ..ContourRimSpec::default()
        });

        let mut glyph_ent = Entity::PLACEHOLDER;
        cmd.with_children(|row| {
            row.spawn((
                Node {
                    min_width: Val::Px(26.0),
                    height: Val::Px(24.0),
                    padding: UiRect::axes(Val::Px(7.0), Val::Px(2.0)),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                ContourSurface::new(cap_spec),
                Pickable::IGNORE,
            ))
            .with_children(|cap| {
                glyph_ent = cap
                    .spawn((
                        Text::new(initial_glyph),
                        TextLayout::no_wrap(),
                        bevy::text::LineHeight::RelativeToFont(1.0),
                        ThemedStyle::text(TextRole::Caption, InkRole::Accent),
                        InputPromptGlyphText,
                        Pickable::IGNORE,
                    ))
                    .id();
            });

            if !self.action_label.is_empty() {
                row.spawn((
                    Text::new(self.action_label),
                    TextLayout::no_wrap(),
                    ThemedStyle::text(TextRole::Label, InkRole::OnSurface),
                    TextShadow {
                        offset: Vec2::new(0.0, 1.0),
                        color: Color::srgba(0.0, 0.0, 0.0, 0.85),
                    },
                    Pickable::IGNORE,
                ));
            }
        });
        cmd.insert(InputPromptParts {
            glyph_text: glyph_ent,
        });

        badge
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub(crate) fn sync_input_prompt_badges(
    modality: Res<'_, InputModality>,
    mut badges: Query<
        '_,
        '_,
        (
            &InputPromptBadgeState,
            &mut A11yNode,
            Option<&InputPromptParts>,
        ),
    >,
    mut glyphs: Query<'_, '_, &mut Text, With<InputPromptGlyphText>>,
) {
    if !modality.is_changed() {
        return;
    }
    let active = *modality;
    for (st, mut a11y, parts_opt) in &mut badges {
        let next = st.binding.resolve(active);
        if a11y.as_ref().value.as_deref() != Some(next) {
            a11y.value = Some(next.to_owned());
        }
        if let Some(parts) = parts_opt
            && let Ok(mut t) = glyphs.get_mut(parts.glyph_text)
            && t.as_ref().0 != next
        {
            t.0.clear();
            t.0.push_str(next);
        }
    }
}
