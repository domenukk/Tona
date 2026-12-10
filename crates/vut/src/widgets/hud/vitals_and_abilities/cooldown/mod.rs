//! Ability [`CooldownIcon`] widget and zero-churn cooldown tick system.

use core::fmt::Write as _;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use bevy_picking::prelude::PointerClick;
use vut_core::{
    A11yRole, ContourRimSpec, CooldownState, IconGlyph, MIN_TOUCH_TARGET_PX, RgbaColor,
    ShapeContour, StylizedSurfaceSpec, TextRole,
};

use super::InputPromptBinding;
use crate::{
    Button, Interaction,
    accessibility::A11yNode,
    environment::VutEnvironment,
    focus::{FocusActivate, next_auto_tab_index},
    style::{HasModifier, Modifier},
    surfaces::{ContourSurface, VutIconSurface},
    theme::{InkRole, RadiusRole, SurfaceRole, ThemedStyle},
    touch::TouchTargetMinimum,
    widget::Widget,
};

/// Message emitted when a player triggers an ability [`CooldownIcon`].
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct CooldownTriggered {
    /// Ability slot entity.
    pub slot: Entity,
    /// Ability identifier.
    pub ability_id: String,
    /// Remaining charges after activation.
    pub remaining_charges: u8,
}

/// Live state for [`CooldownIcon`] / `AbilitySlot`.
#[derive(Component, Debug, Clone)]
pub struct CooldownIconState {
    /// Ability identifier.
    pub ability_id: String,
    /// Pure `#![no_std]` cooldown & charges tracker.
    pub cooldown: CooldownState,
}

#[derive(Component, Debug, Clone, Copy)]
pub(in crate::widgets::hud) struct CooldownIconParts {
    pub glyph: Entity,
    pub overlay: Entity,
    pub countdown: Entity,
    pub charges: Option<Entity>,
}

#[derive(Component, Debug, Clone, Copy)]
pub(super) struct CooldownGlyphPart;

#[derive(Component, Debug, Clone, Copy)]
pub(super) struct CooldownSweepOverlay;

#[derive(Component, Debug, Clone, Copy)]
pub(super) struct CooldownCountdownText;

#[derive(Component, Debug, Clone, Copy)]
pub(super) struct CooldownChargesText;

/// Game ability slot with vector icon, sweeping progress wipe overlay, tabular countdown readout,
/// charge counter pill, ready flash border, and corner keybind badge.
#[derive(Debug)]
pub struct CooldownIcon {
    /// Ability ID emitted in [`CooldownTriggered`].
    pub ability_id: String,
    /// Accessible ability title.
    pub label: String,
    /// Vector icon rendered in the slot.
    pub icon: IconGlyph,
    /// Cooldown duration in seconds.
    pub duration_secs: f32,
    /// Initial remaining cooldown (useful for live showcases & restoring state).
    pub initial_remaining_secs: f32,
    /// Maximum charges (`1` default).
    pub max_charges: u8,
    /// Optional keybind / gamepad prompt shown in corner.
    pub prompt: Option<InputPromptBinding>,
    /// Slot square size in logical px (`56 px` default).
    pub size_px: f32,
    /// Style modifier.
    pub modifier: Modifier,
}

/// Recognizable dimmed ability glyph opacity while recharging (`0.38`).
const COOLDOWN_DIMMED_ICON_OPACITY: f32 = 0.38;
/// Default ability slot edge length in logical px (`64 px` gives zero-overlap room for icon, keycap, timer, & charges).
const COOLDOWN_DEFAULT_SIZE_PX: f32 = 64.0;
const COOLDOWN_SWEEP_VEIL: Color = Color::srgba(0.015, 0.024, 0.048, 0.56);
const COOLDOWN_TILE_FILL: RgbaColor = RgbaColor::new(0.036, 0.046, 0.072, 0.90);
const COOLDOWN_TILE_RECHARGING_FILL: RgbaColor = RgbaColor::new(0.024, 0.032, 0.050, 0.84);
const COOLDOWN_READY_RIM: RgbaColor = RgbaColor::new(0.86, 0.92, 0.98, 0.38);
const COOLDOWN_RECHARGING_RIM: RgbaColor = RgbaColor::new(0.60, 0.68, 0.78, 0.18);
const COOLDOWN_FLASH_RIM: RgbaColor = RgbaColor::new(0.32, 0.88, 0.92, 0.95);
const COOLDOWN_CORNER_RADIUS_PX: f32 = 5.0;
const COOLDOWN_KEYCAP_BG: Color = Color::srgba(0.08, 0.10, 0.15, 0.94);
const COOLDOWN_KEYCAP_BORDER: Color = Color::srgba(0.88, 0.94, 1.0, 0.28);
/// Quantization steps per percentage point (`5.0` = `0.2%` = `~0.13 px` on a `64 px` slot).
const COOLDOWN_SWEEP_QUANT_STEPS: f32 = 5.0;
const COOLDOWN_SWEEP_FULL_PCT: f32 = 100.0;

#[inline]
fn quantize_sweep_percent(pct: f32) -> f32 {
    if pct <= 0.1 {
        0.0
    } else if pct >= COOLDOWN_SWEEP_FULL_PCT {
        COOLDOWN_SWEEP_FULL_PCT
    } else {
        (pct * COOLDOWN_SWEEP_QUANT_STEPS).round() / COOLDOWN_SWEEP_QUANT_STEPS
    }
}

impl CooldownIcon {
    /// Creates an ability cooldown slot.
    #[must_use]
    pub fn new(
        ability_id: impl Into<String>,
        label: impl Into<String>,
        icon: IconGlyph,
        duration_secs: f32,
    ) -> Self {
        Self {
            ability_id: ability_id.into(),
            label: label.into(),
            icon,
            duration_secs: duration_secs.max(0.25),
            initial_remaining_secs: 0.0,
            max_charges: 1,
            prompt: None,
            size_px: COOLDOWN_DEFAULT_SIZE_PX,
            modifier: Modifier::new(),
        }
    }

    /// Sets multi-charge capacity.
    #[must_use]
    pub fn charges(mut self, max_charges: u8) -> Self {
        self.max_charges = max_charges.max(1);
        self
    }

    /// Sets initial remaining cooldown seconds (starts recharging immediately).
    #[must_use]
    pub const fn initial_remaining(mut self, secs: f32) -> Self {
        self.initial_remaining_secs = secs.max(0.0);
        self
    }

    /// Attaches a corner [`InputPromptBinding`] badge.
    #[must_use]
    pub fn prompt(mut self, binding: InputPromptBinding) -> Self {
        self.prompt = Some(binding);
        self
    }
}

impl HasModifier for CooldownIcon {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

fn try_fire_ability(
    entity: Entity,
    slots: &mut Query<'_, '_, &mut CooldownIconState>,
    out: &mut MessageWriter<'_, CooldownTriggered>,
) {
    if let Ok(mut st) = slots.get_mut(entity)
        && st.cooldown.trigger()
    {
        out.write(CooldownTriggered {
            slot: entity,
            ability_id: st.ability_id.clone(),
            remaining_charges: st.cooldown.charges,
        });
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_cooldown_click(
    trigger: On<'_, '_, PointerClick>,
    arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
    mut slots: Query<'_, '_, &mut CooldownIconState>,
    mut out: MessageWriter<'_, CooldownTriggered>,
) {
    if crate::touch::should_suppress_touch_click(
        trigger.pointer.id,
        trigger.entity,
        arena.as_deref(),
    ) {
        return;
    }
    try_fire_ability(trigger.entity, &mut slots, &mut out);
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_cooldown_activate(
    trigger: On<'_, '_, FocusActivate>,
    mut slots: Query<'_, '_, &mut CooldownIconState>,
    mut out: MessageWriter<'_, CooldownTriggered>,
) {
    try_fire_ability(trigger.target, &mut slots, &mut out);
}

fn spawn_cooldown_tile_children(
    tile: &mut ChildSpawnerCommands<'_>,
    _env: &VutEnvironment,
    sz: f32,
    icon: IconGlyph,
    cd: CooldownState,
    prompt: Option<InputPromptBinding>,
) -> CooldownIconParts {
    let countdown = cd.format_countdown();
    let sweep_pct = cd.remaining_fraction() * 100.0;
    let on_cooldown = cd.remaining_secs > 0.05;
    let has_prompt = prompt.is_some();
    let has_charges = cd.max_charges > 1;
    let icon_opacity = if on_cooldown {
        COOLDOWN_DIMMED_ICON_OPACITY
    } else {
        1.0
    };
    let icon_sz = (sz * 0.35).clamp(18.0, 24.0);
    let glyph = tile
        .spawn((
            Node {
                width: Val::Px(icon_sz),
                height: Val::Px(icon_sz),
                margin: UiRect::bottom(Val::Px(14.0)),
                ..default()
            },
            VutIconSurface {
                glyph: Some(icon),
                ink: InkRole::OnSurface,
                color_override: None,
                stroke: 0.12,
                mirror_in_rtl: false,
                opacity: icon_opacity,
            },
            CooldownGlyphPart,
            Pickable::IGNORE,
        ))
        .id();

    let overlay = tile
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                display: if sweep_pct > 0.1 {
                    Display::Flex
                } else {
                    Display::None
                },
                left: Val::Px(1.0),
                right: Val::Px(1.0),
                top: Val::Px(1.0),
                height: Val::Percent(sweep_pct),
                ..default()
            },
            BackgroundColor(COOLDOWN_SWEEP_VEIL),
            CooldownSweepOverlay,
            Pickable::IGNORE,
        ))
        .with_children(|veil| {
            // Luminous 2 px recharge horizon line tracing the active cooldown sweep.
            veil.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    right: Val::Px(0.0),
                    bottom: Val::Px(0.0),
                    height: Val::Px(2.0),
                    ..default()
                },
                ThemedStyle {
                    surface: Some(SurfaceRole::Primary),
                    force_borderless: true,
                    ..default()
                },
                Pickable::IGNORE,
            ));
        })
        .id();

    // Anchor countdown in the bottom-right footer lane (or bottom-center when unprompted) so it
    // never collides with the upper-center ability glyph, top-right charge pill, or bottom-left keycap.
    let countdown_node = if has_prompt {
        Node {
            position_type: PositionType::Absolute,
            right: Val::Px(5.0),
            bottom: Val::Px(5.0),
            ..default()
        }
    } else {
        Node {
            position_type: PositionType::Absolute,
            bottom: Val::Px(5.0),
            ..default()
        }
    };
    let countdown_ent = tile
        .spawn((
            countdown_node,
            Text::new(countdown),
            bevy::text::LineHeight::RelativeToFont(1.0),
            ThemedStyle::text(TextRole::Caption, InkRole::OnSurface),
            TextShadow {
                offset: Vec2::new(0.0, 1.0),
                color: Color::srgba(0.0, 0.0, 0.0, 0.92),
            },
            CooldownCountdownText,
            Pickable::IGNORE,
        ))
        .id();

    let charges = if has_charges {
        let mut charge_txt = Entity::PLACEHOLDER;
        tile.spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(3.0),
                right: Val::Px(3.0),
                min_width: Val::Px(15.0),
                height: Val::Px(15.0),
                padding: UiRect::axes(Val::Px(4.0), Val::Px(0.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            ThemedStyle {
                surface: Some(SurfaceRole::Primary),
                radius: Some(RadiusRole::Full),
                force_borderless: true,
                ..default()
            },
            Pickable::IGNORE,
        ))
        .with_children(|pill| {
            charge_txt = pill
                .spawn((
                    Text::new(cd.charges.to_string()),
                    bevy::text::LineHeight::RelativeToFont(1.0),
                    ThemedStyle::text(TextRole::Caption, InkRole::OnPrimary),
                    CooldownChargesText,
                    Pickable::IGNORE,
                ))
                .id();
        });
        Some(charge_txt)
    } else {
        None
    };

    if let Some(binding) = prompt {
        let initial_glyph = binding
            .resolve(crate::touch::InputModality::Pointer)
            .to_owned();
        let mut glyph_ent = Entity::PLACEHOLDER;
        let mut cap_cmd = tile.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(5.0),
                bottom: Val::Px(4.0),
                min_width: Val::Px(18.0),
                height: Val::Px(17.0),
                padding: UiRect::axes(Val::Px(4.0), Val::Px(1.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(3.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(COOLDOWN_KEYCAP_BG),
            BorderColor::all(COOLDOWN_KEYCAP_BORDER),
            super::InputPromptBadgeState {
                binding,
                action_label: String::new(),
            },
            A11yNode::new(A11yRole::None).hidden(true),
            Pickable::IGNORE,
        ));
        cap_cmd.with_children(|cap| {
            glyph_ent = cap
                .spawn((
                    Text::new(initial_glyph),
                    bevy::text::LineHeight::RelativeToFont(1.0),
                    ThemedStyle::text(TextRole::Caption, InkRole::OnSurface),
                    super::InputPromptGlyphText,
                    Pickable::IGNORE,
                ))
                .id();
        });
        cap_cmd.insert(super::InputPromptParts {
            glyph_text: glyph_ent,
        });
    }

    CooldownIconParts {
        glyph,
        overlay,
        countdown: countdown_ent,
        charges,
    }
}

impl Widget for CooldownIcon {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let mut cd = CooldownState::new(self.duration_secs, self.max_charges);
        if self.initial_remaining_secs > 0.0 {
            cd.remaining_secs = self.initial_remaining_secs.min(cd.duration_secs);
            cd.charges = cd.max_charges.saturating_sub(1);
        }
        let countdown = cd.format_countdown();
        let sz = self.size_px.max(MIN_TOUCH_TARGET_PX);

        let on_cooldown = cd.remaining_secs > 0.05;
        let tile_spec = StylizedSurfaceSpec::from_contour(ShapeContour::RoundedRect {
            radius_px: COOLDOWN_CORNER_RADIUS_PX,
        })
        .with_fill(if on_cooldown {
            COOLDOWN_TILE_RECHARGING_FILL
        } else {
            COOLDOWN_TILE_FILL
        })
        .with_rim(ContourRimSpec {
            stroke_color: if on_cooldown {
                COOLDOWN_RECHARGING_RIM
            } else {
                COOLDOWN_READY_RIM
            },
            stroke_width_px: if on_cooldown { 1.0 } else { 1.4 },
            ..ContourRimSpec::default()
        });

        let mut cmd = parent.spawn((
            Button,
            Node {
                width: Val::Px(sz),
                height: Val::Px(sz),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border_radius: BorderRadius::all(Val::Px(COOLDOWN_CORNER_RADIUS_PX)),
                overflow: Overflow::clip(),
                ..default()
            },
            TouchTargetMinimum {
                pointer_min: Vec2::splat(sz),
                touch_min: Vec2::splat(sz.max(MIN_TOUCH_TARGET_PX)),
            },
            Interaction::None,
            ThemedStyle {
                surface: None,
                border: None,
                radius: Some(RadiusRole::None),
                force_borderless: true,
                ..default()
            },
            ContourSurface::new(tile_spec),
            CooldownIconState {
                ability_id: self.ability_id,
                cooldown: cd,
            },
            A11yNode::new(A11yRole::Button)
                .label(self.label)
                .value(if countdown.is_empty() {
                    "Ready".to_owned()
                } else {
                    countdown
                }),
            next_auto_tab_index(),
        ));
        self.modifier.apply(&mut cmd);
        let slot_id = cmd.id();

        let mut parts_opt = None;
        cmd.with_children(|tile| {
            parts_opt = Some(spawn_cooldown_tile_children(
                tile,
                env,
                sz,
                self.icon,
                cd,
                self.prompt,
            ));
        });
        if let Some(parts) = parts_opt {
            cmd.insert(parts);
        }

        cmd.observe(on_cooldown_click).observe(on_cooldown_activate);
        slot_id
    }
}

type CooldownSlotQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut CooldownIconState,
        &'static Node,
        Option<&'static Visibility>,
        Option<Ref<'static, InheritedVisibility>>,
        Option<&'static mut ContourSurface>,
        &'static mut A11yNode,
        Option<&'static CooldownIconParts>,
    ),
>;

type CooldownOverlayNodeQuery<'w, 's> =
    Query<'w, 's, &'static mut Node, Without<CooldownIconState>>;

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub(in crate::widgets::hud) fn update_cooldown_icons(
    time: Res<'_, Time>,
    mut slots: CooldownSlotQuery<'_, '_>,
    mut glyphs: Query<'_, '_, &mut VutIconSurface>,
    mut overlays: CooldownOverlayNodeQuery<'_, '_>,
    mut texts: Query<'_, '_, &mut Text>,
    mut scratch: Local<'_, (String, String)>,
) {
    let dt = time.delta_secs().max(0.0);
    let (cd_buf, charges_buf) = &mut *scratch;
    for (id, mut st, node, vis_self, vis_opt, contour_opt, mut a11y, parts_opt) in &mut slots {
        let needs_tick = {
            let cd = st.as_ref().cooldown;
            cd.ready_flash_secs > 0.0 || (cd.charges < cd.max_charges && cd.remaining_secs > 0.0)
        };
        let vis_changed = vis_opt.as_ref().is_some_and(DetectChanges::is_changed);
        if !needs_tick && !st.is_changed() && !vis_changed {
            continue;
        }
        if needs_tick {
            let animating = st.cooldown.tick(dt);
            if animating {
                tracing::trace!(
                    ?id,
                    remaining = st.as_ref().cooldown.remaining_secs,
                    "Cooldown ticking"
                );
            }
        }
        if crate::widgets::hud::is_hud_node_hidden(Some(node), vis_self, vis_opt.as_ref()) {
            continue;
        }
        let cd = st.as_ref().cooldown;
        let on_cooldown = cd.remaining_secs > 0.05;
        if let Some(mut cs) = contour_opt {
            let target_fill = Some(if on_cooldown {
                COOLDOWN_TILE_RECHARGING_FILL
            } else {
                COOLDOWN_TILE_FILL
            });
            let target_rim = if cd.ready_flash_secs > 0.0 {
                COOLDOWN_FLASH_RIM
            } else if on_cooldown {
                COOLDOWN_RECHARGING_RIM
            } else {
                COOLDOWN_READY_RIM
            };
            let target_w: f32 = if cd.ready_flash_secs > 0.0 {
                1.8
            } else if on_cooldown {
                1.0
            } else {
                1.4
            };
            if cs.as_ref().spec.fill != target_fill
                || cs.as_ref().spec.rim.stroke_color != target_rim
                || cs.as_ref().spec.rim.stroke_width_px.to_bits() != target_w.to_bits()
            {
                cs.spec.fill = target_fill;
                cs.spec.rim.stroke_color = target_rim;
                cs.spec.rim.stroke_width_px = target_w;
            }
        }

        cd_buf.clear();
        if let Err(err) = cd.write_countdown(cd_buf) {
            tracing::warn!("Cooldown countdown formatting failed: {err}");
        }
        let target_a11y = if cd_buf.is_empty() {
            "Ready"
        } else {
            cd_buf.as_str()
        };
        if a11y.as_ref().value.as_deref() != Some(target_a11y) {
            a11y.value = Some(target_a11y.to_owned());
        }

        let Some(parts) = parts_opt else {
            continue;
        };
        let icon_opacity: f32 = if cd.remaining_secs > 0.05 {
            COOLDOWN_DIMMED_ICON_OPACITY
        } else {
            1.0
        };
        if let Ok(mut surf) = glyphs.get_mut(parts.glyph)
            && surf.as_ref().opacity.to_bits() != icon_opacity.to_bits()
        {
            surf.opacity = icon_opacity;
        }
        let raw_sweep_pct = cd.remaining_fraction() * COOLDOWN_SWEEP_FULL_PCT;
        let target_h = Val::Percent(quantize_sweep_percent(raw_sweep_pct));
        let target_disp = if raw_sweep_pct > 0.1 {
            Display::Flex
        } else {
            Display::None
        };
        if let Ok(mut n) = overlays.get_mut(parts.overlay)
            && (n.as_ref().height != target_h || n.as_ref().display != target_disp)
        {
            n.height = target_h;
            n.display = target_disp;
        }
        if let Ok(mut t) = texts.get_mut(parts.countdown)
            && t.as_ref().0 != *cd_buf
        {
            t.0.clone_from(cd_buf);
        }
        if let Some(charges_ent) = parts.charges {
            charges_buf.clear();
            if let Err(err) = write!(charges_buf, "{}", cd.charges) {
                tracing::warn!("Cooldown charges formatting failed: {err}");
            }
            if let Ok(mut t) = texts.get_mut(charges_ent)
                && t.as_ref().0 != *charges_buf
            {
                t.0.clone_from(charges_buf);
            }
        }
    }
}
