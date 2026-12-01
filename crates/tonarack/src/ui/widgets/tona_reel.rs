//! Animated multi-color Tona Tin-Reel widget for `TonaRack` rack cards and transport HUD.
//!
//! Renders a stationary ocean-cobalt & brushed-ivory tuna tin with riveted `-135°` pull-ring
//! tonearm tab, upright golden `♪` center studio medallion, and flowing S-wave ferric-oxide
//! tuna-tail tape (`base_handle`), overlaid with a smooth 60 FPS rotating dual-arc ferric-oxide
//! and acoustic-groove platter (`flange_handle`).

use core::f32::consts::TAU;

use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::RenderLayers,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    ui::FocusPolicy,
};

use crate::{
    audio::music::Transport,
    ui::widgets::{blocks_lens::NodeBypassed, knob::Knob, node::NodeViewport},
};

const REEL_TEX_SIZE: u32 = 96;
const SUPERSAMPLE: u32 = 4;
const VIEWBOX_SIZE: f32 = 256.0;
const MAX_DT_SECS: f32 = 0.05;
const BASE_RAD_PER_SEC_AT_120BPM: f32 = 2.4;
const MAX_ANCESTOR_DEPTH: usize = 10;

const COLOR_ABYSS_NAVY: [u8; 3] = [0x0F, 0x22, 0x33];
const COLOR_TAPE_WELL: [u8; 3] = [0x14, 0x25, 0x36];
const COLOR_OCEAN_COBALT: [u8; 3] = [0x1B, 0x6B, 0x93];
const COLOR_YELLOWFIN_GOLD: [u8; 3] = [0xF4, 0xB8, 0x3A];
const COLOR_FERRIC_OXIDE: [u8; 3] = [0xE8, 0x62, 0x3C];
const COLOR_CREAM_FLANGE: [u8; 3] = [0xFA, 0xF4, 0xE8];
const COLOR_RECORD_TALLY: [u8; 3] = [0xFF, 0x4D, 0x4D];

const SUPPLY_SPEED_RATIO: f32 = 0.90;
const TAKEUP_SPEED_RATIO: f32 = 1.14;
const TAKEUP_INITIAL_PHASE_RAD: f32 = 0.75;
const SCRUB_RAD_PER_BEAT: f32 = 1.35;

const BYPASSED_TINT: Color = Color::srgb(0.54, 0.58, 0.65);

/// Kinematic role of a Tona Tin-Reel wheel on transport bars or dual-reel modular rack decks.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ReelDeckRole {
    /// Single transport/HUD emblem coupled to `Transport` varispeed, scrub jumps, and record tally.
    #[default]
    Badge,
    /// Left supply spool on a dual-reel modular rack strip (`0.90x` differential angular speed).
    Supply,
    /// Right take-up spool on a dual-reel modular rack strip (`1.14x` differential angular speed).
    TakeUp,
}

impl ReelDeckRole {
    #[must_use]
    pub const fn speed_ratio(self) -> f32 {
        match self {
            Self::Badge => 1.0,
            Self::Supply => SUPPLY_SPEED_RATIO,
            Self::TakeUp => TAKEUP_SPEED_RATIO,
        }
    }

    #[must_use]
    pub const fn initial_phase_rad(self) -> f32 {
        match self {
            Self::Badge | Self::Supply => 0.0,
            Self::TakeUp => TAKEUP_INITIAL_PHASE_RAD,
        }
    }
}

/// Cached procedural RGBA8 textures for the Tona Tin-Reel base (idle + record tally) and rotating NAB flange.
#[derive(Resource, Default, Debug)]
pub struct TonaReelTextureAtlas {
    pub base_handle: Option<Handle<Image>>,
    pub record_base_handle: Option<Handle<Image>>,
    pub flange_handle: Option<Handle<Image>>,
}

/// Marker on the stationary Tuna-Tin base layer so [`TonaReelPlugin`] attaches its `ImageNode`.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct TonaReelBaseLayer {
    /// True when this base layer reflects global [`Transport::is_recording`] tally state.
    pub tracks_record_tally: bool,
}

/// Rotating 3-slot NAB flange layer driven by [`Transport`] and optional parent rack knobs.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct TonaReelFlangeWheel {
    /// Accumulated flange rotation angle in radians.
    pub phase_rad: f32,
    /// Kinematic spool role (`Badge`, `Supply`, or `TakeUp`).
    pub role: ReelDeckRole,
    /// True when mounted inside a modular rack card (checks ancestor [`NodeBypassed`] & knobs).
    pub in_rack_card: bool,
    /// Cached owning `NodeViewport` entity when inside a rack card.
    pub cached_viewport: Option<Entity>,
    /// Last observed `Transport::position_beats` for manual `ScrubWheel` step coupling while paused.
    pub last_position_beats: Option<f64>,
}

/// Marker on the Modular Rack tape-deck strip container spawned inside Tape/Looper/Lo-Fi modules.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct TonaRackDeckStrip;

/// Returns `true` when `module_name` should display an embedded animated Tona Tin-Reel deck strip.
#[must_use]
pub fn is_tape_reel_module_name(module_name: &str) -> bool {
    let lower = module_name.trim().to_ascii_lowercase();
    lower.contains("tape")
        || lower.contains("reel")
        || lower.contains("cassette")
        || lower.contains("lofi")
        || lower.contains("lo-fi")
        || lower.contains("looper")
        || lower.contains("vinyl")
        || lower.contains("tonband")
}

#[inline]
fn in_rounded_rect_local(lx: f32, ly: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> bool {
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let qx = (lx - cx).abs() - (w * 0.5 - r);
    let qy = (ly - cy).abs() - (h * 0.5 - r);
    let out_dist_sq = qx.max(0.0).powi(2) + qy.max(0.0).powi(2);
    let in_dist = qx.max(qy).min(0.0);
    out_dist_sq <= r * r && (out_dist_sq > 0.0 || in_dist <= 0.0)
}

#[inline]
fn in_eighth_note_glyph(vx: f32, vy: f32, cx: f32, cy: f32, scale: f32) -> bool {
    let nx = (vx - cx) / scale;
    let ny = (vy - cy) / scale;

    // 1. Tilted oval notehead centered at (-4.4, 9.4) rotated by -22 deg
    let ex = nx + 4.4;
    let ey = ny - 9.4;
    let (sr, cr) = 22.0_f32.to_radians().sin_cos();
    let rx_p = ex * cr - ey * sr;
    let ry_p = ex * sr + ey * cr;
    if (rx_p / 8.8).powi(2) + (ry_p / 6.5).powi(2) <= 1.0 {
        return true;
    }

    // 2. Vertical rounded note stem
    if in_rounded_rect_local(nx, ny, 1.0, -16.8, 5.4, 26.0, 2.3) {
        return true;
    }

    // 3. Sweeping single eighth-note flag (crescent intersection of two analytical circles)
    if nx >= 3.5 && (-17.0..=5.8).contains(&ny) {
        let outer_d = (nx - 3.2).hypot(ny + 3.2);
        let inner_d = (nx - 0.8).hypot(ny - 1.8);
        if outer_d <= 13.8 && inner_d >= 11.2 {
            return true;
        }
    }

    false
}

#[inline]
fn in_annular_arc_rounded(
    dx: f32,
    dy: f32,
    radius: f32,
    half_width: f32,
    start_deg: f32,
    end_deg: f32,
) -> bool {
    let dist = dx.hypot(dy);
    if (dist - radius).abs() > half_width {
        return false;
    }
    let theta_deg = dy.atan2(dx).to_degrees();
    let rel = (theta_deg - start_deg).rem_euclid(360.0);
    let span = (end_deg - start_deg).rem_euclid(360.0);
    if rel <= span {
        return true;
    }
    let (s0, c0) = start_deg.to_radians().sin_cos();
    if (dx - radius * c0).hypot(dy - radius * s0) <= half_width {
        return true;
    }
    let (s1, c1) = end_deg.to_radians().sin_cos();
    (dx - radius * c1).hypot(dy - radius * s1) <= half_width
}

/// Evaluates the stationary Tuna-Tin + pull-ring + upright `♪` studio medallion + S-wave tail at `(vx, vy)` in `0..256`.
fn sample_can_base_with_tally(vx: f32, vy: f32, record_tally: bool) -> Option<[u8; 3]> {
    let cx = 114.0_f32;
    let cy = 128.0_f32;
    let dx = vx - cx;
    let dy = vy - cy;
    let dist = dx.hypot(dy);

    // Transform into -135 deg pull-ring local coordinates around (114, 128)
    let angle = 135.0_f32.to_radians();
    let (s, c) = angle.sin_cos();
    let tab_x = dx * c - dy * s;
    let tab_y = dx * s + dy * c;

    // 1. Topmost riveted ring-pull / tonearm headshell tab (`tab_x in 53.0..105.0`, disjoint from spinning arcs)
    if in_rounded_rect_local(tab_x, tab_y, 53.0, -20.0, 52.0, 40.0, 18.0) {
        if (tab_x - 63.5).hypot(tab_y) <= 5.0 {
            return Some(if record_tally {
                COLOR_RECORD_TALLY
            } else {
                COLOR_ABYSS_NAVY
            });
        }
        if in_rounded_rect_local(tab_x, tab_y, 72.0, -9.0, 20.0, 18.0, 8.0) {
            return Some(COLOR_ABYSS_NAVY);
        }
        if in_rounded_rect_local(tab_x, tab_y, 57.0, -16.0, 44.0, 32.0, 14.0) {
            return Some(COLOR_YELLOWFIN_GOLD);
        }
        return Some(COLOR_ABYSS_NAVY);
    }

    // 2. Upright center gold studio medallion + `♪`, dark dubplate/tape well, ivory flange, and cobalt tin rim
    if dist <= 27.0 {
        if in_eighth_note_glyph(vx, vy, cx + 0.5, cy + 0.5, 0.90) {
            return Some(COLOR_ABYSS_NAVY);
        }
        return Some(COLOR_YELLOWFIN_GOLD);
    }
    if dist <= 64.5 {
        return Some(COLOR_TAPE_WELL);
    }
    if dist <= 72.0 {
        return Some(COLOR_CREAM_FLANGE);
    }
    if dist <= 76.5 {
        return Some(COLOR_ABYSS_NAVY);
    }
    if dist <= 84.0 || in_rounded_rect_local(tab_x, tab_y, 49.0, -24.0, 60.0, 48.0, 22.0) {
        return Some(COLOR_OCEAN_COBALT);
    }

    // 3. Flowing S-wave ferric-oxide magnetic tape ribbon flaring into compact forked tuna tail
    if (114.0..=174.0).contains(&vx) {
        let wave_t = ((vx - 114.0) / 54.0).clamp(0.0, 1.0);
        let smooth = wave_t * wave_t * (3.0 - 2.0 * wave_t);
        let center_y = 204.0 - 5.5 * smooth;
        if (vy - center_y).abs() <= 8.0 {
            if (146.0..=174.0).contains(&vx) && (vy - (center_y - 1.5)).abs() <= 1.6 {
                return Some(COLOR_YELLOWFIN_GOLD);
            }
            return Some(COLOR_FERRIC_OXIDE);
        }
    }
    if (168.0..=218.0).contains(&vx) && (160.0..=226.0).contains(&vy) {
        let t = ((vx - 168.0) / 47.0).clamp(0.0, 1.0);
        let upper_center = 198.5 - t * t * 32.5;
        let lower_center = 198.5 + t * t * 21.5;
        let half_w = (8.0 * (1.0 - t * 0.52)).max(3.2);
        if (vy - upper_center).abs() <= half_w || (vy - lower_center).abs() <= half_w {
            if t < 0.55 && (vy - upper_center).abs() <= 1.5 {
                return Some(COLOR_YELLOWFIN_GOLD);
            }
            return Some(COLOR_FERRIC_OXIDE);
        }
    }

    None
}

fn sample_can_base_color(vx: f32, vy: f32) -> Option<[u8; 3]> {
    sample_can_base_with_tally(vx, vy, false)
}

fn sample_can_base_record_color(vx: f32, vy: f32) -> Option<[u8; 3]> {
    sample_can_base_with_tally(vx, vy, true)
}

/// Evaluates the rotating dual ferric-oxide tape arcs & staggered acoustic groove arcs around `(128, 128)`.
fn sample_flange_wheel_color(vx: f32, vy: f32) -> Option<[u8; 3]> {
    let dx = vx - 128.0;
    let dy = vy - 128.0;
    let dist = dx.hypot(dy);
    if !(30.0..=52.6).contains(&dist) {
        return None;
    }

    if in_annular_arc_rounded(dx, dy, 48.0, 4.4, -78.0, 56.0)
        || in_annular_arc_rounded(dx, dy, 48.0, 4.4, 102.0, 236.0)
    {
        return Some(COLOR_FERRIC_OXIDE);
    }

    if in_annular_arc_rounded(dx, dy, 37.0, 2.5, -45.0, 33.0)
        || in_annular_arc_rounded(dx, dy, 37.0, 2.5, 135.0, 213.0)
    {
        return Some(COLOR_CREAM_FLANGE);
    }

    None
}

fn rasterize_rgba_layer(sampler: fn(f32, f32) -> Option<[u8; 3]>) -> Image {
    let total_samples = (SUPERSAMPLE * SUPERSAMPLE) as f32;
    let mut bytes = vec![0_u8; (REEL_TEX_SIZE * REEL_TEX_SIZE * 4) as usize];

    for py in 0..REEL_TEX_SIZE {
        for px in 0..REEL_TEX_SIZE {
            let mut r_acc = 0.0_f32;
            let mut g_acc = 0.0_f32;
            let mut b_acc = 0.0_f32;
            let mut hit_count = 0_u32;

            for sy in 0..SUPERSAMPLE {
                for sx in 0..SUPERSAMPLE {
                    let u =
                        (px as f32 + (sx as f32 + 0.5) / SUPERSAMPLE as f32) / REEL_TEX_SIZE as f32;
                    let v =
                        (py as f32 + (sy as f32 + 0.5) / SUPERSAMPLE as f32) / REEL_TEX_SIZE as f32;
                    if let Some([r, g, b]) = sampler(u * VIEWBOX_SIZE, v * VIEWBOX_SIZE) {
                        r_acc += f32::from(r);
                        g_acc += f32::from(g);
                        b_acc += f32::from(b);
                        hit_count += 1;
                    }
                }
            }

            if hit_count > 0 {
                let hits_f = hit_count as f32;
                let idx = ((py * REEL_TEX_SIZE + px) * 4) as usize;
                bytes[idx] = (r_acc / hits_f).round() as u8;
                bytes[idx + 1] = (g_acc / hits_f).round() as u8;
                bytes[idx + 2] = (b_acc / hits_f).round() as u8;
                bytes[idx + 3] = ((hits_f / total_samples) * 255.0).round() as u8;
            }
        }
    }

    Image::new(
        Extent3d {
            width: REEL_TEX_SIZE,
            height: REEL_TEX_SIZE,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        bytes,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    )
}

/// Spawns a composite Tona Tin-Reel UI widget (`size_px × size_px`) on optional `render_layer`.
pub fn spawn_tona_reel_widget(
    parent: &mut ChildSpawnerCommands,
    size_px: f32,
    in_rack_card: bool,
    render_layer: Option<RenderLayers>,
) -> Entity {
    spawn_tona_reel_widget_with_role(
        parent,
        size_px,
        ReelDeckRole::Badge,
        in_rack_card,
        render_layer,
    )
}

/// Spawns a composite Tona Tin-Reel UI widget with an explicit [`ReelDeckRole`].
pub fn spawn_tona_reel_widget_with_role(
    parent: &mut ChildSpawnerCommands,
    size_px: f32,
    role: ReelDeckRole,
    in_rack_card: bool,
    render_layer: Option<RenderLayers>,
) -> Entity {
    let flange_left_px = -(14.0 / VIEWBOX_SIZE) * size_px;
    let layer_clone = render_layer.clone();
    let initial_phase = role.initial_phase_rad();

    let mut root_ec = parent.spawn((
        Node {
            width: Val::Px(size_px),
            height: Val::Px(size_px),
            flex_shrink: 0.0,
            ..default()
        },
        TonaReelBaseLayer {
            tracks_record_tally: !in_rack_card,
        },
        Pickable::IGNORE,
        FocusPolicy::Pass,
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ));
    if let Some(rl) = render_layer {
        root_ec.insert(rl);
    }

    root_ec
        .with_children(|can| {
            let mut wheel_ec = can.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(flange_left_px),
                    top: Val::Px(0.0),
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                TonaReelFlangeWheel {
                    phase_rad: initial_phase,
                    role,
                    in_rack_card,
                    cached_viewport: None,
                    last_position_beats: None,
                },
                UiTransform::from_rotation(Rot2::radians(initial_phase)),
                Pickable::IGNORE,
                FocusPolicy::Pass,
                Transform::from_rotation(Quat::from_rotation_z(-initial_phase)),
                GlobalTransform::default(),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
            ));
            if let Some(rl) = layer_clone {
                wheel_ec.insert(rl);
            }
        })
        .id()
}

/// Spawns an embedded Hardware Tape-Deck Strip with differential Supply + Take-Up Tona Tin-Reels inside a rack module card.
pub fn spawn_tona_rack_deck_strip(commands: &mut Commands, parent: Entity) {
    let strip = commands
        .spawn((
            TonaRackDeckStrip,
            Node {
                width: Val::Percent(100.0),
                min_height: Val::Px(46.0),
                padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
                margin: UiRect::bottom(Val::Px(4.0)),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                column_gap: Val::Px(8.0),
                border_radius: BorderRadius::all(Val::Px(5.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.06, 0.09, 0.14, 0.42)),
            Pickable::IGNORE,
            FocusPolicy::Pass,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .with_children(|row| {
            let supply =
                spawn_tona_reel_widget_with_role(row, 38.0, ReelDeckRole::Supply, true, None);
            let takeup =
                spawn_tona_reel_widget_with_role(row, 38.0, ReelDeckRole::TakeUp, true, None);
            debug_assert_ne!(supply, takeup);
        })
        .id();
    commands.entity(parent).add_child(strip);
}

fn find_owning_viewport(
    start: Entity,
    q_parents: &Query<&ChildOf>,
    q_viewports: &Query<Has<NodeBypassed>, With<NodeViewport>>,
) -> Option<(Entity, bool)> {
    let mut curr = start;
    for _ in 0..MAX_ANCESTOR_DEPTH {
        if let Ok(byp) = q_viewports.get(curr) {
            return Some((curr, byp));
        }
        let Ok(parent) = q_parents.get(curr) else {
            break;
        };
        curr = parent.0;
    }
    None
}

fn collect_viewport_speed_and_wobble(
    viewport: Entity,
    phase_rad: f32,
    q_children: &Query<&Children>,
    q_knobs: &Query<&Knob>,
) -> (f32, f32) {
    let mut speed_mult = 1.0_f32;
    let mut wow_depth = 0.0_f32;
    let mut flutter_depth = 0.0_f32;
    let mut stack = vec![viewport];

    while let Some(ent) = stack.pop() {
        if let Ok(knob) = q_knobs.get(ent) {
            let span = (knob.max - knob.min).abs().max(1e-4);
            let norm = ((knob.value - knob.min) / span).clamp(0.0, 1.0);
            let name = knob.param_name.as_str();
            if name.eq_ignore_ascii_case("speed") || name.eq_ignore_ascii_case("rate") {
                speed_mult = (0.35 + norm * 1.65).clamp(0.25, 2.5);
            } else if name.contains("wow") {
                wow_depth = norm;
            } else if name.contains("flutter") {
                flutter_depth = norm;
            }
        }
        if let Ok(children) = q_children.get(ent) {
            stack.extend(children.iter());
        }
    }

    let wobble =
        wow_depth * 0.16 * (phase_rad * 0.7).sin() + flutter_depth * 0.07 * (phase_rad * 4.3).sin();
    (speed_mult, wobble)
}

type UnhydratedBaseQuery<'w, 's> =
    Query<'w, 's, Entity, (With<TonaReelBaseLayer>, Without<ImageNode>)>;
type UnhydratedFlangeQuery<'w, 's> =
    Query<'w, 's, Entity, (With<TonaReelFlangeWheel>, Without<ImageNode>)>;

/// Hydrates cached `ImageNode` handles onto newly spawned [`TonaReelBaseLayer`] and [`TonaReelFlangeWheel`] entities.
pub fn hydrate_tona_reel_textures(
    mut commands: Commands,
    mut atlas: ResMut<TonaReelTextureAtlas>,
    images: Option<ResMut<Assets<Image>>>,
    q_base: UnhydratedBaseQuery,
    q_flange: UnhydratedFlangeQuery,
) {
    if q_base.is_empty() && q_flange.is_empty() {
        return;
    }
    let Some(mut images) = images else {
        return;
    };

    let base_handle = atlas
        .base_handle
        .get_or_insert_with(|| images.add(rasterize_rgba_layer(sample_can_base_color)))
        .clone();
    if atlas.record_base_handle.is_none() {
        atlas.record_base_handle =
            Some(images.add(rasterize_rgba_layer(sample_can_base_record_color)));
    }
    let flange_handle = atlas
        .flange_handle
        .get_or_insert_with(|| images.add(rasterize_rgba_layer(sample_flange_wheel_color)))
        .clone();

    for entity in &q_base {
        commands
            .entity(entity)
            .try_insert(ImageNode::new(base_handle.clone()));
    }
    for entity in &q_flange {
        commands
            .entity(entity)
            .try_insert(ImageNode::new(flange_handle.clone()));
    }
}

type WheelAnimQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut TonaReelFlangeWheel,
        &'static mut UiTransform,
        &'static mut Transform,
        Option<&'static mut ImageNode>,
    ),
>;

type BaseTallyQuery<'w, 's> = Query<
    'w,
    's,
    (&'static TonaReelBaseLayer, &'static mut ImageNode),
    Without<TonaReelFlangeWheel>,
>;

/// Advances Tona Tin-Reel flange rotation in real time with [`Transport`] (varispeed, manual scrub jumps,
/// record tally, and differential supply/take-up spool speeds) and freezes bypassed rack modules.
pub fn update_tona_reel_animations(
    (time, transport, atlas): (Res<Time>, Option<Res<Transport>>, Res<TonaReelTextureAtlas>),
    mut q_bases: BaseTallyQuery,
    mut q_wheels: WheelAnimQuery,
    (q_parents, q_children): (Query<&ChildOf>, Query<&Children>),
    q_viewports: Query<Has<NodeBypassed>, With<NodeViewport>>,
    q_knobs: Query<&Knob>,
) {
    let dt = if time.delta_secs().is_finite() {
        time.delta_secs().clamp(0.0, MAX_DT_SECS)
    } else {
        0.0
    };
    let (is_playing, is_recording, bpm_scale, transport_speed, pos_beats_opt) = transport
        .as_ref()
        .map_or((false, false, 1.0_f32, 1.0_f32, None), |tr| {
            let bpm_f = (tr.bpm / 120.0).clamp(0.25, 3.0);
            let spd = tr.playback_speed.clamp(0.1, 4.0);
            (
                tr.is_playing,
                tr.is_recording,
                bpm_f,
                spd,
                Some(tr.position_beats),
            )
        });

    if let (Some(idle_h), Some(rec_h)) = (&atlas.base_handle, &atlas.record_base_handle) {
        let desired_base = if is_recording { rec_h } else { idle_h };
        for (base_layer, mut img) in &mut q_bases {
            if base_layer.tracks_record_tally && &img.image != desired_base {
                img.image = desired_base.clone();
            }
        }
    }

    for (entity, mut wheel, mut ui_transform, mut transform, img_opt) in &mut q_wheels {
        let mut is_bypassed = false;
        let mut node_speed = 1.0_f32;
        let mut wobble = 0.0_f32;

        if wheel.in_rack_card {
            let vp_info = if let Some(vp) = wheel.cached_viewport
                && let Ok(byp) = q_viewports.get(vp)
            {
                Some((vp, byp))
            } else {
                let found = find_owning_viewport(entity, &q_parents, &q_viewports);
                if let Some((vp, _)) = found {
                    wheel.cached_viewport = Some(vp);
                }
                found
            };
            if let Some((vp, byp)) = vp_info {
                is_bypassed = byp;
                if !is_bypassed && is_playing {
                    let (spd, wob) = collect_viewport_speed_and_wobble(
                        vp,
                        wheel.phase_rad,
                        &q_children,
                        &q_knobs,
                    );
                    node_speed = spd;
                    wobble = wob;
                }
            }
        }

        let target_tint = if is_bypassed {
            BYPASSED_TINT
        } else {
            Color::WHITE
        };
        if let Some(mut img) = img_opt
            && img.color != target_tint
        {
            img.color = target_tint;
        }

        let role_ratio = wheel.role.speed_ratio();
        if let Some(pos_beats) = pos_beats_opt {
            if let Some(prev_beats) = wheel.last_position_beats {
                let delta_beats = pos_beats - prev_beats;
                if !is_playing
                    && !is_bypassed
                    && delta_beats.is_finite()
                    && delta_beats.abs() > 1e-6
                {
                    let scrub_rad = (delta_beats as f32) * SCRUB_RAD_PER_BEAT * role_ratio;
                    wheel.phase_rad = (wheel.phase_rad + scrub_rad).rem_euclid(TAU);
                }
            }
            wheel.last_position_beats = Some(pos_beats);
        }

        if is_playing && !is_bypassed && dt > 0.0 {
            let omega =
                BASE_RAD_PER_SEC_AT_120BPM * bpm_scale * transport_speed * node_speed * role_ratio;
            wheel.phase_rad = (wheel.phase_rad + omega * dt).rem_euclid(TAU);
        }

        let display_angle = if is_bypassed {
            wheel.phase_rad
        } else {
            (wheel.phase_rad + wobble).rem_euclid(TAU)
        };
        let target_rot = Rot2::radians(display_angle);
        if ui_transform.rotation != target_rot {
            ui_transform.rotation = target_rot;
            *transform = Transform::from_rotation(Quat::from_rotation_z(-display_angle));
        }
    }
}

/// Plugin registering procedural [`TonaReelTextureAtlas`] hydration and real-time reel rotation.
#[derive(Debug, Default)]
pub struct TonaReelPlugin;

impl Plugin for TonaReelPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<TonaReelTextureAtlas>().add_systems(
            Update,
            (hydrate_tona_reel_textures, update_tona_reel_animations).chain(),
        );
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn test_tona_reel_layers_rasterize_crisp_multicolor_pixels_and_classify_modules() {
        assert!(is_tape_reel_module_name("Tape Effect"));
        assert!(is_tape_reel_module_name("Live Looper"));
        assert!(is_tape_reel_module_name("Vinyl Sim"));
        assert!(!is_tape_reel_module_name("PolySynth"));

        let base = rasterize_rgba_layer(sample_can_base_color);
        let rec_base = rasterize_rgba_layer(sample_can_base_record_color);
        let flange = rasterize_rgba_layer(sample_flange_wheel_color);

        let base_px = base.data.as_ref().expect("base RGBA data");
        let rec_px = rec_base.data.as_ref().expect("record base RGBA data");
        let flange_px = flange.data.as_ref().expect("flange RGBA data");

        assert_ne!(
            base_px, rec_px,
            "record-tally base layer must illuminate pull-ring rivet in crimson"
        );

        let base_opaque = base_px
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 64)
            .count();
        let flange_opaque = flange_px
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 64)
            .count();
        assert!(
            base_opaque > 1200,
            "base tin layer too sparse: {base_opaque}"
        );
        assert!(
            flange_opaque > 220 && flange_opaque < base_opaque,
            "rotating dual-arc oxide & acoustic groove platter must leave open center/outer regions ({flange_opaque} vs {base_opaque})"
        );
        // Upright eighth-note (♪) stem + head on the stationary golden center medallion
        assert_eq!(
            sample_can_base_color(116.5, 122.0),
            Some(COLOR_ABYSS_NAVY),
            "center medallion must stamp upright deep-navy eighth-note stem"
        );
        assert_eq!(
            sample_can_base_color(104.0, 120.0),
            Some(COLOR_YELLOWFIN_GOLD),
            "surrounding center medallion background must be warm yellowfin gold"
        );
        assert_eq!(
            sample_flange_wheel_color(128.0, 128.0),
            None,
            "rotating platter center must stay transparent over upright ♪ medallion"
        );
    }

    #[test]
    fn test_tona_reel_differential_spools_scrub_coupling_record_tally_and_bypass_freeze() {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>()
            .init_resource::<Time>()
            .insert_resource(Transport {
                is_playing: true,
                bpm: 120.0,
                playback_speed: 1.5,
                position_beats: 0.0,
                ..default()
            })
            .add_plugins(TonaReelPlugin);

        let hud_parent = app.world_mut().spawn(Node::default()).id();
        app.world_mut()
            .commands()
            .entity(hud_parent)
            .with_children(|p| {
                spawn_tona_reel_widget(p, 24.0, false, None);
            });

        let viewport = app.world_mut().spawn((NodeViewport, Node::default())).id();
        spawn_tona_rack_deck_strip(&mut app.world_mut().commands(), viewport);
        app.update();

        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(40));
        app.update();

        let mut strips = app.world_mut().query::<&TonaRackDeckStrip>();
        assert_eq!(strips.iter(app.world()).count(), 1);

        let mut wheels = app.world_mut().query::<&TonaReelFlangeWheel>();
        let supply_angle = wheels
            .iter(app.world())
            .find(|w| w.role == ReelDeckRole::Supply)
            .expect("supply wheel")
            .phase_rad;
        let takeup_delta = wheels
            .iter(app.world())
            .find(|w| w.role == ReelDeckRole::TakeUp)
            .expect("takeup wheel")
            .phase_rad
            - TAKEUP_INITIAL_PHASE_RAD;
        assert!(
            supply_angle > 0.05,
            "supply wheel must advance while playing"
        );
        assert!(
            takeup_delta > supply_angle,
            "take-up spool must spin faster than supply spool ({takeup_delta} vs {supply_angle})"
        );

        // Pause playback, toggle record tally, and scrub position_beats manually
        {
            let mut tr = app.world_mut().resource_mut::<Transport>();
            tr.is_playing = false;
            tr.is_recording = true;
            tr.position_beats = 0.5;
        }
        let badge_before = wheels
            .iter(app.world())
            .find(|w| w.role == ReelDeckRole::Badge)
            .expect("badge wheel")
            .phase_rad;
        app.update();

        let badge_after = wheels
            .iter(app.world())
            .find(|w| w.role == ReelDeckRole::Badge)
            .expect("badge wheel")
            .phase_rad;
        assert!(
            badge_after > badge_before + 0.2,
            "manual scrub jump while paused must advance badge reel ({badge_before} -> {badge_after})"
        );

        let rec_handle = app
            .world()
            .resource::<TonaReelTextureAtlas>()
            .record_base_handle
            .clone()
            .expect("record base handle");
        let mut bases = app.world_mut().query::<(&TonaReelBaseLayer, &ImageNode)>();
        let hud_img = bases
            .iter(app.world())
            .find(|(b, _)| b.tracks_record_tally)
            .expect("hud base")
            .1;
        assert_eq!(hud_img.image, rec_handle);

        // Resume playing, insert NodeBypassed on owning viewport -> rack wheel must freeze
        {
            let mut tr = app.world_mut().resource_mut::<Transport>();
            tr.is_playing = true;
        }
        app.world_mut().entity_mut(viewport).insert(NodeBypassed);
        let supply_before_byp = wheels
            .iter(app.world())
            .find(|w| w.role == ReelDeckRole::Supply)
            .expect("supply wheel")
            .phase_rad;
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(40));
        app.update();

        let supply_after_byp = wheels
            .iter(app.world())
            .find(|w| w.role == ReelDeckRole::Supply)
            .expect("supply wheel")
            .phase_rad;
        assert!(
            (supply_after_byp - supply_before_byp).abs() < 1e-6,
            "bypassed rack module must freeze reel rotation"
        );
    }
}
