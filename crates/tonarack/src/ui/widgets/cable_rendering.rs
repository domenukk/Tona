//! Rendering systems for 3D cables, plug caps, pulse waves, and X-ray occlusion.

use bevy::prelude::*;
use vut::animations::{AnimationProperty, AnimationSequence, AnimationTrack, EaseCurve};

pub use super::cables_3d::occlusion::{
    CABLE_OPACITY_BACKGROUND_RESTING, CABLE_OPACITY_BACKGROUND_SELECTED_CONNECTED,
    CABLE_OPACITY_FULL, CABLE_OPACITY_OCCLUDING_MANIPULATING, CABLE_OPACITY_OCCLUDING_SELECTED,
    CABLE_OPACITY_READABILITY_UNSELECTED, CableOcclusionParams, PLUG_RESTING_ALPHA,
    SelectedNodeWorldRect, compute_background_cable_opacity, compute_cable_occlusion_opacity,
    compute_directional_pulse_gain, compute_joint_readability_alpha, compute_joint_window_alpha,
};
use super::cables_3d::{
    Cable3d, CablePlug, CableRenderCache,
    occlusion::{
        CABLE_OPACITY_SPOTLIGHT_UNRELATED, CableJointAlphaContext, IDLE_CABLE_BASE_GAIN,
        LIVE_CABLE_SIGNAL_THRESHOLD, PULSE_AMP_ZERO_SNAP, PULSE_CREST_BOOST,
        collect_node_world_rects, compute_mode_joint_alpha, is_cable_spotlighted,
    },
};
use crate::{
    audio::music::Transport,
    ui::{
        interaction::{InteractionMode, InteractionState},
        theme::CableViewMode,
    },
};

const ANIM_START_COLOR: [f32; 3] = [0.5, 0.5, 0.5];
const ANIM_FLASH_DURATION: f32 = 0.1;
const ANIM_POP_SCALE: f32 = 1.5;

const CABLE_AA_FEATHER_PX: f32 = 1.25;
const CABLE_CORE_HALF_INSET_PX: f32 = 0.35;
const CABLE_MIN_CORE_HALF_PX: f32 = 0.5;
const MIN_TANGENT_LEN_SQ: f32 = 1e-4;
const SEGMENT_POS_EPS_SQ: f32 = 0.04;
const VERTICES_PER_CABLE_SEGMENT: usize = 18;
const QUADS_PER_CABLE_SEGMENT: usize = 3;

const MAX_CABLE_VISUAL_DT_SECS: f32 = 0.25;
const PULSE_WAVE_SMOOTH_RATE: f32 = 12.0;
const XRAY_ALPHA_SMOOTH_RATE: f32 = 18.0;
const MAX_PULSE_LINEAR_PEAK: f32 = 0.98;
const JOINT_VISUAL_UPDATE_EPS: f32 = 1.5e-3;
const PULSE_GAIN_UPLOAD_EPS: f32 = 0.024;
const MATERIAL_COLOR_EPS: f32 = 4e-3;
const PLUG_Z_OFFSET: f32 = -0.1;
const PLUG_POS_EPS_SQ: f32 = 1e-6;
const PLUG_ROT_EPS: f32 = 1e-5;

/// Creates a color flash + scale pop animation sequence for a port circle.
#[must_use]
pub fn create_port_flash_animation(color: Color) -> AnimationSequence {
    let color_rgba = color.to_srgba();
    let flash_c = [color_rgba.red, color_rgba.green, color_rgba.blue];

    let mut seq = AnimationSequence::new(vec![
        (
            AnimationTrack::new(
                AnimationProperty::ScaleUniform,
                1.0,
                ANIM_POP_SCALE,
                ANIM_FLASH_DURATION,
                EaseCurve::QuadOut,
            ),
            0.0,
        ),
        (
            AnimationTrack::new(
                AnimationProperty::ScaleUniform,
                ANIM_POP_SCALE,
                1.0,
                ANIM_FLASH_DURATION,
                EaseCurve::QuadIn,
            ),
            ANIM_FLASH_DURATION,
        ),
    ]);

    for (prop, idx) in [
        (AnimationProperty::BackgroundColorR, 0),
        (AnimationProperty::BackgroundColorG, 1),
        (AnimationProperty::BackgroundColorB, 2),
    ] {
        seq.tracks.push((
            AnimationTrack::new(
                prop,
                ANIM_START_COLOR[idx],
                flash_c[idx],
                ANIM_FLASH_DURATION,
                EaseCurve::Linear,
            ),
            0.0,
        ));
        seq.tracks.push((
            AnimationTrack::new(
                prop,
                flash_c[idx],
                ANIM_START_COLOR[idx],
                ANIM_FLASH_DURATION,
                EaseCurve::Linear,
            ),
            ANIM_FLASH_DURATION,
        ));
    }

    seq
}

/// Spawns start and end cable plug child entities under `cable_entity`, reusing `plug_mesh`
/// while giving each plug cap its own independent blendable `ColorMaterial` handle.
pub fn spawn_cable_plugs(
    cable_entity: &mut bevy::ecs::system::EntityCommands,
    plug_mesh: Handle<Mesh>,
    plug_mats: (Handle<ColorMaterial>, Handle<ColorMaterial>),
    render_layer: usize,
) {
    let (start_mat, end_mat) = plug_mats;
    cable_entity.with_children(|p| {
        for (is_start, mat_handle) in [(true, start_mat), (false, end_mat)] {
            p.spawn((
                Mesh2d(plug_mesh.clone()),
                MeshMaterial2d(mat_handle),
                CablePlug { is_start },
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
                bevy::camera::visibility::RenderLayers::layer(render_layer),
            ));
        }
    });
}

#[inline]
fn compute_joint_cross_section(
    segments: &[Vec3],
    k: usize,
    thickness: f32,
) -> ([f32; 3], [f32; 3], [f32; 3], [f32; 3]) {
    let n_points = segments.len();
    let p_k = segments[k];
    let dir = if k == 0 {
        (segments[1] - segments[0]).normalize_or_zero()
    } else if k == n_points - 1 {
        (segments[n_points - 1] - segments[n_points - 2]).normalize_or_zero()
    } else {
        let d_prev = (segments[k] - segments[k - 1]).normalize_or_zero();
        let d_next = (segments[k + 1] - segments[k]).normalize_or_zero();
        let sum = d_prev + d_next;
        if sum.length_squared() > MIN_TANGENT_LEN_SQ {
            sum.normalize()
        } else {
            d_prev
        }
    };
    let unit_perp = Vec3::new(-dir.y, dir.x, 0.0);
    let core_half = (thickness - CABLE_CORE_HALF_INSET_PX).max(CABLE_MIN_CORE_HALF_PX);
    let outer_half = thickness + CABLE_AA_FEATHER_PX;
    let core_perp = unit_perp * core_half;
    let outer_perp = unit_perp * outer_half;
    (
        (p_k - outer_perp).into(),
        (p_k - core_perp).into(),
        (p_k + core_perp).into(),
        (p_k + outer_perp).into(),
    )
}

#[inline]
const fn write_segment_feathered_colors(out: &mut [[f32; 4]], g0: f32, a0: f32, g1: f32, a1: f32) {
    let c0 = [g0, g0, g0, a0];
    let c1 = [g1, g1, g1, a1];
    let z0 = [g0, g0, g0, 0.0];
    let z1 = [g1, g1, g1, 0.0];
    out[0] = z0;
    out[1] = c0;
    out[2] = c1;
    out[3] = z0;
    out[4] = c1;
    out[5] = z1;
    out[6] = c0;
    out[7] = c0;
    out[8] = c1;
    out[9] = c0;
    out[10] = c1;
    out[11] = c1;
    out[12] = c0;
    out[13] = z0;
    out[14] = z1;
    out[15] = c0;
    out[16] = z1;
    out[17] = c1;
}

#[inline]
fn segments_within_epsilon(a: &[Vec3], b: &[Vec3], eps_sq: f32) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(pa, pb)| (*pa - *pb).length_squared() <= eps_sq)
}

/// Updates the 2D/3D mesh data for cable entities using cached zero-allocation vertex buffers.
pub fn update_cable_meshes(
    mut cables: Query<(&Cable3d, &mut CableRenderCache, &Mesh2d), Changed<Cable3d>>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    for (cable, mut cache, mesh_handle) in &mut cables {
        let n_points = cable.segments.len();
        if n_points < 2
            || segments_within_epsilon(&cable.segments, &cache.last_segments, SEGMENT_POS_EPS_SQ)
        {
            continue;
        }
        let Some(mut mesh) = meshes.get_mut(mesh_handle.0.id()) else {
            continue;
        };
        cache.last_segments.clone_from(&cable.segments);

        cache.cached_positions.clear();
        let num_segs = n_points - 1;
        let (mut ol0, mut il0, mut ir0, mut or0) =
            compute_joint_cross_section(&cable.segments, 0, cable.thickness);
        for i in 0..num_segs {
            let (ol1, il1, ir1, or1) =
                compute_joint_cross_section(&cable.segments, i + 1, cable.thickness);
            cache.cached_positions.extend_from_slice(&[
                ol0, il0, il1, ol0, il1, ol1, il0, ir0, ir1, il0, ir1, il1, ir0, or0, or1, ir0,
                or1, ir1,
            ]);
            ol0 = ol1;
            il0 = il1;
            ir0 = ir1;
            or0 = or1;
        }

        if let Some(bevy::render::mesh::VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
            && positions.len() == cache.cached_positions.len()
        {
            positions.copy_from_slice(&cache.cached_positions);
        } else {
            let init_alpha = if cable.is_drag {
                CABLE_OPACITY_FULL
            } else {
                cable.current_opacity.clamp(0.0, CABLE_OPACITY_FULL)
            };
            cache.cached_normals.clear();
            cache.cached_uvs.clear();
            cache.cached_colors.clear();
            cache.last_joint_alphas.clear();
            cache.last_joint_alphas.resize(n_points, init_alpha);
            cache.last_joint_gains.clear();
            cache.last_joint_gains.resize(n_points, 1.0);
            let total_verts = num_segs * VERTICES_PER_CABLE_SEGMENT;
            cache
                .cached_colors
                .resize(total_verts, [1.0, 1.0, 1.0, init_alpha]);
            let inv_segs = 1.0 / (num_segs as f32);
            for i in 0..num_segs {
                let u0 = (i as f32) * inv_segs;
                let u1 = ((i + 1) as f32) * inv_segs;
                cache
                    .cached_normals
                    .extend_from_slice(&[[0.0, 0.0, 1.0]; VERTICES_PER_CABLE_SEGMENT]);
                for _ in 0..QUADS_PER_CABLE_SEGMENT {
                    cache.cached_uvs.extend_from_slice(&[
                        [u0, 0.0],
                        [u0, 1.0],
                        [u1, 1.0],
                        [u0, 0.0],
                        [u1, 1.0],
                        [u1, 0.0],
                    ]);
                }
                let base = i * VERTICES_PER_CABLE_SEGMENT;
                write_segment_feathered_colors(
                    &mut cache.cached_colors[base..base + VERTICES_PER_CABLE_SEGMENT],
                    1.0,
                    init_alpha,
                    1.0,
                    init_alpha,
                );
            }
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, cache.cached_positions.clone());
            mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, cache.cached_normals.clone());
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, cache.cached_uvs.clone());
            mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, cache.cached_colors.clone());
        }
    }
}

/// Reusable per-frame scratch buffers for [`update_cable_hdr_pulse_waves`].
#[derive(Debug, Default)]
pub struct CableVisualScratch {
    selected_rects: Vec<SelectedNodeWorldRect>,
    unselected_rects: Vec<SelectedNodeWorldRect>,
    joint_alphas: Vec<f32>,
    joint_gains: Vec<f32>,
}

type CablePlugMaterialQuery<'w, 's> = Query<
    'w,
    's,
    (&'static CablePlug, &'static MeshMaterial2d<ColorMaterial>),
    (With<CablePlug>, Without<Cable3d>),
>;

type CableHdrQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Cable3d,
        &'static mut CableRenderCache,
        &'static Mesh2d,
        &'static MeshMaterial2d<ColorMaterial>,
        Option<&'static Children>,
    ),
>;

fn update_cable_plug_alphas(
    cable: &Cable3d,
    children: &Children,
    ctx: CableJointAlphaContext<'_>,
    alpha_lerp: f32,
    plug_mats: &CablePlugMaterialQuery,
    materials: &mut Assets<ColorMaterial>,
) {
    let n_points = cable.segments.len();
    if n_points < 2 {
        return;
    }
    let spotlight_active =
        ctx.foreground && (ctx.hovered_port.is_some() || !ctx.selected_nodes.is_empty());
    let spotlighted = is_cable_spotlighted(cable, ctx.selected_rects_slice(), ctx.hovered_port);
    for &child in children {
        if let Ok((plug, plug_mat_handle)) = plug_mats.get(child)
            && let Some(pmat) = materials.get(plug_mat_handle.0.id())
        {
            let joint_idx = if plug.is_start { 0 } else { n_points - 1 };
            let target = if spotlight_active {
                if spotlighted {
                    PLUG_RESTING_ALPHA
                } else {
                    CABLE_OPACITY_SPOTLIGHT_UNRELATED
                }
            } else if ctx.foreground {
                compute_joint_window_alpha(
                    cable,
                    joint_idx,
                    ctx.selected_nodes,
                    ctx.selected_window_alpha,
                )
                .min(PLUG_RESTING_ALPHA)
            } else if ctx.mode == CableViewMode::Minimal {
                compute_mode_joint_alpha(cable, joint_idx, ctx)
            } else {
                PLUG_RESTING_ALPHA
            };
            let cur_alpha = pmat.color.alpha();
            let stepped = cur_alpha + (target - cur_alpha) * alpha_lerp;
            let snapped = if (target - stepped).abs() <= JOINT_VISUAL_UPDATE_EPS {
                target
            } else {
                stepped
            };
            if (cur_alpha - snapped).abs() > JOINT_VISUAL_UPDATE_EPS {
                let updated = pmat.color.with_alpha(snapped);
                if let Some(mut pmat_mut) = materials.get_mut(plug_mat_handle.0.id()) {
                    pmat_mut.color = updated;
                }
            }
        }
    }
}

fn sync_cable_base_material_color(
    color: Color,
    mat_handle: &MeshMaterial2d<ColorMaterial>,
    materials: &mut Assets<ColorMaterial>,
) {
    let target = color.with_alpha(CABLE_OPACITY_FULL);
    if let Some(mat) = materials.get(mat_handle.0.id()) {
        let cur = mat.color.to_srgba();
        let tgt = target.to_srgba();
        let diff = (cur.red - tgt.red)
            .abs()
            .max((cur.green - tgt.green).abs())
            .max((cur.blue - tgt.blue).abs())
            .max((cur.alpha - tgt.alpha).abs());
        if diff > MATERIAL_COLOR_EPS
            && let Some(mut mat_mut) = materials.get_mut(mat_handle.0.id())
        {
            mat_mut.color = target;
        }
    }
}

impl<'a> CableJointAlphaContext<'a> {
    const fn selected_rects_slice(self) -> &'a [SelectedNodeWorldRect] {
        self.selected_nodes
    }
}

struct CableWaveFrameParams<'a> {
    mode: CableViewMode,
    foreground_patching: bool,
    window_alpha: f32,
    alpha_lerp: f32,
    beat_phase_rad: f32,
    hovered_port: Option<(crate::audio::graph::NodeId, &'a str)>,
}

fn update_cable_vertex_wave_and_xray(
    cable: &Cable3d,
    cache: &mut CableRenderCache,
    mesh_handle: &Mesh2d,
    meshes: &mut Assets<Mesh>,
    scratch: &mut CableVisualScratch,
    frame: &CableWaveFrameParams<'_>,
) {
    let n_points = cable.segments.len();
    if n_points < 2 {
        return;
    }
    let base_lin = LinearRgba::from(cable.color);
    let max_lin_ch = base_lin.red.max(base_lin.green).max(base_lin.blue).max(0.1);
    let max_gain_cap = (MAX_PULSE_LINEAR_PEAK / max_lin_ch).clamp(1.0, 1.0 + PULSE_CREST_BOOST);

    let num_segs = n_points - 1;
    let inv_segs = 1.0 / (num_segs as f32);
    let first_init =
        cache.last_joint_alphas.len() != n_points || cache.last_joint_gains.len() != n_points;

    scratch.joint_alphas.clear();
    scratch.joint_gains.clear();
    let mut buffer_dirty = first_init;
    let ctx = CableJointAlphaContext {
        mode: frame.mode,
        foreground: frame.foreground_patching,
        selected_nodes: &scratch.selected_rects,
        unselected_nodes: &scratch.unselected_rects,
        hovered_port: frame.hovered_port,
        selected_window_alpha: frame.window_alpha,
    };
    let is_live = cache.smoothed_wave_amp >= LIVE_CABLE_SIGNAL_THRESHOLD;

    for j in 0..n_points {
        let target_a = compute_mode_joint_alpha(cable, j, ctx);
        let smoothed_a = if first_init {
            target_a
        } else {
            let prev_a = cache.last_joint_alphas[j];
            let stepped = prev_a + (target_a - prev_a) * frame.alpha_lerp;
            if (target_a - stepped).abs() <= JOINT_VISUAL_UPDATE_EPS {
                target_a
            } else {
                stepped
            }
        };
        let gain = if cable.is_drag {
            1.0
        } else if is_live {
            compute_directional_pulse_gain(
                (j as f32) * inv_segs,
                frame.beat_phase_rad,
                cache.smoothed_wave_amp,
                max_gain_cap,
            )
        } else {
            IDLE_CABLE_BASE_GAIN
        };
        if !first_init
            && ((smoothed_a - cache.last_joint_alphas[j]).abs() > JOINT_VISUAL_UPDATE_EPS
                || (gain - cache.last_joint_gains[j]).abs() > PULSE_GAIN_UPLOAD_EPS)
        {
            buffer_dirty = true;
        }
        scratch.joint_alphas.push(smoothed_a);
        scratch.joint_gains.push(gain);
    }

    if buffer_dirty
        && let Some(mut mesh) = meshes.get_mut(mesh_handle.0.id())
        && let Some(bevy::render::mesh::VertexAttributeValues::Float32x4(colors)) =
            mesh.attribute_mut(Mesh::ATTRIBUTE_COLOR)
        && colors.len() == num_segs * VERTICES_PER_CABLE_SEGMENT
    {
        for i in 0..num_segs {
            let base = i * VERTICES_PER_CABLE_SEGMENT;
            write_segment_feathered_colors(
                &mut colors[base..base + VERTICES_PER_CABLE_SEGMENT],
                scratch.joint_gains[i],
                scratch.joint_alphas[i],
                scratch.joint_gains[i + 1],
                scratch.joint_alphas[i + 1],
            );
        }
        cache.last_joint_alphas.clear();
        cache
            .last_joint_alphas
            .extend_from_slice(&scratch.joint_alphas);
        cache.last_joint_gains.clear();
        cache
            .last_joint_gains
            .extend_from_slice(&scratch.joint_gains);
    }
}

type CableHdrContextResources<'w> = (
    Res<'w, Time>,
    Option<Res<'w, Transport>>,
    Option<Res<'w, CableViewMode>>,
    Option<Res<'w, InteractionState>>,
);

/// Updates tempo-locked directional traveling pulse waves (`source -> target`), selection
/// spotlighting, and smooth localized X-ray occlusion along 3D cables with zero idle GPU churn.
pub fn update_cable_hdr_pulse_waves(
    (time, transport, cable_mode, interaction_state): CableHdrContextResources,
    mut cables: CableHdrQuery,
    plug_mats: CablePlugMaterialQuery,
    occlusion: CableOcclusionParams,
    mut assets: (ResMut<Assets<Mesh>>, ResMut<Assets<ColorMaterial>>),
    mut scratch: Local<CableVisualScratch>,
) {
    if cables.is_empty() {
        return;
    }
    let mode = CableViewMode::resolve(cable_mode.as_deref());
    let hovered_port = interaction_state.as_deref().and_then(|is| {
        if matches!(
            is.mode,
            InteractionMode::DraggingWire { .. } | InteractionMode::WiringPending { .. }
        ) {
            None
        } else {
            is.hovered_port
                .as_ref()
                .map(|(nid, pin)| (*nid, pin.as_str()))
        }
    });
    let (ref mut meshes, ref mut materials) = assets;
    let raw_dt = time.delta_secs();
    let safe_dt = if raw_dt.is_finite() {
        raw_dt.clamp(0.0, MAX_CABLE_VISUAL_DT_SECS)
    } else {
        0.0
    };
    let wave_lerp = if safe_dt > 0.0 {
        1.0 - (-PULSE_WAVE_SMOOTH_RATE * safe_dt).exp()
    } else {
        1.0
    };
    let alpha_lerp = if safe_dt > 0.0 {
        1.0 - (-XRAY_ALPHA_SMOOTH_RATE * safe_dt).exp()
    } else {
        1.0
    };

    let (is_playing, beat_phase_rad) = transport.as_deref().map_or((false, 0.0), |t| {
        let wrapped = if t.position_beats.is_finite() {
            (t.position_beats.rem_euclid(1.0) as f32) * core::f32::consts::TAU
        } else {
            0.0
        };
        (t.is_playing, wrapped)
    });

    let any_manipulating = !occlusion.manipulating.is_empty();
    let foreground_patching = occlusion
        .camera_query
        .iter()
        .next()
        .is_some_and(|(cam, _)| cam.order > 0);
    let scratch_ref = &mut *scratch;
    collect_node_world_rects(
        &occlusion,
        &mut scratch_ref.selected_rects,
        &mut scratch_ref.unselected_rects,
    );
    let window_alpha = if any_manipulating {
        CABLE_OPACITY_OCCLUDING_MANIPULATING
    } else {
        CABLE_OPACITY_OCCLUDING_SELECTED
    };

    for (mut cable, mut cache, mesh_handle, mat_handle, children_opt) in &mut cables {
        let occlusion_opacity =
            compute_cable_occlusion_opacity(&cable, &scratch_ref.selected_rects, any_manipulating);
        let target_opacity = if foreground_patching {
            occlusion_opacity
        } else {
            occlusion_opacity.min(compute_background_cable_opacity(
                &cable,
                &scratch_ref.selected_rects,
            ))
        };
        if (cable.current_opacity - target_opacity).abs() > JOINT_VISUAL_UPDATE_EPS {
            cable.current_opacity = target_opacity;
        }

        let target_wave_amp = if !cable.is_drag && is_playing && cable.rms_level.is_finite() {
            cable.rms_level.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let prev_amp = if cache.smoothed_wave_amp.is_finite() {
            cache.smoothed_wave_amp.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let next_amp = prev_amp + (target_wave_amp - prev_amp) * wave_lerp;
        let clamped_amp = if next_amp <= PULSE_AMP_ZERO_SNAP && target_wave_amp == 0.0 {
            0.0
        } else {
            next_amp.clamp(0.0, 1.0)
        };
        if (cache.as_ref().smoothed_wave_amp - clamped_amp).abs() > f32::EPSILON {
            cache.smoothed_wave_amp = clamped_amp;
        }

        let frame = CableWaveFrameParams {
            mode,
            foreground_patching,
            window_alpha,
            alpha_lerp,
            beat_phase_rad,
            hovered_port,
        };
        let n_points = cable.segments.len();
        let bg_idle_settled = !foreground_patching
            && cache.smoothed_wave_amp < LIVE_CABLE_SIGNAL_THRESHOLD
            && n_points >= 2
            && cache.last_joint_alphas.len() == n_points
            && cache.last_joint_gains.len() == n_points
            && {
                let want_alpha = compute_mode_joint_alpha(
                    &cable,
                    0,
                    CableJointAlphaContext {
                        mode,
                        foreground: false,
                        selected_nodes: &scratch_ref.selected_rects,
                        unselected_nodes: &scratch_ref.unselected_rects,
                        hovered_port,
                        selected_window_alpha: window_alpha,
                    },
                );
                let want_gain = if cable.is_drag {
                    1.0
                } else {
                    IDLE_CABLE_BASE_GAIN
                };
                cache
                    .last_joint_alphas
                    .iter()
                    .all(|&a| (a - want_alpha).abs() <= JOINT_VISUAL_UPDATE_EPS)
                    && cache
                        .last_joint_gains
                        .iter()
                        .all(|&g| (g - want_gain).abs() <= PULSE_GAIN_UPLOAD_EPS)
            };
        if !bg_idle_settled {
            update_cable_vertex_wave_and_xray(
                &cable,
                &mut cache,
                mesh_handle,
                meshes,
                scratch_ref,
                &frame,
            );
        }
        sync_cable_base_material_color(cable.color, mat_handle, materials);

        if let Some(children) = children_opt {
            update_cable_plug_alphas(
                &cable,
                children,
                CableJointAlphaContext {
                    mode,
                    foreground: foreground_patching,
                    selected_nodes: &scratch_ref.selected_rects,
                    unselected_nodes: &scratch_ref.unselected_rects,
                    hovered_port,
                    selected_window_alpha: window_alpha,
                },
                alpha_lerp,
                &plug_mats,
                materials,
            );
        }
    }
}

type PlugQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Transform,
        &'static mut GlobalTransform,
        &'static mut Visibility,
        &'static CablePlug,
    ),
>;

type CableWithPlugsQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Cable3d, &'static Visibility, &'static Children),
    (Changed<Cable3d>, Without<CablePlug>),
>;

/// Updates positions and tangent rotations of start and end cable plug caps.
pub fn update_cable_plugs(mut plugs: PlugQuery, cables: CableWithPlugsQuery) {
    for (cable, cable_vis, children) in &cables {
        let is_hidden = *cable_vis == Visibility::Hidden;
        if cable.segments.len() < 2 {
            continue;
        }
        let first_seg = cable.segments[0];
        let second_seg = cable.segments[1];
        let second_to_last_seg = cable.segments[cable.segments.len() - 2];
        let last_seg = cable.segments[cable.segments.len() - 1];

        let start_dir = (second_seg - first_seg).normalize_or_zero();
        let end_dir = (last_seg - second_to_last_seg).normalize_or_zero();

        let start_rot =
            Quat::from_rotation_z(start_dir.y.atan2(start_dir.x) - std::f32::consts::FRAC_PI_2);
        let end_rot =
            Quat::from_rotation_z(end_dir.y.atan2(end_dir.x) - std::f32::consts::FRAC_PI_2);

        let start_pos = Vec3::new(first_seg.x, first_seg.y, PLUG_Z_OFFSET);
        let end_pos = Vec3::new(last_seg.x, last_seg.y, PLUG_Z_OFFSET);

        for &child in children {
            if let Ok((mut trans, mut global_trans, mut plug_vis, plug)) = plugs.get_mut(child) {
                let target_vis = if is_hidden {
                    Visibility::Hidden
                } else {
                    Visibility::Inherited
                };
                if *plug_vis != target_vis {
                    *plug_vis = target_vis;
                }
                let (target_pos, target_rot) = if plug.is_start {
                    (start_pos, start_rot)
                } else {
                    (end_pos, end_rot)
                };
                if (trans.translation - target_pos).length_squared() > PLUG_POS_EPS_SQ
                    || !trans.rotation.abs_diff_eq(target_rot, PLUG_ROT_EPS)
                {
                    trans.translation = target_pos;
                    trans.rotation = target_rot;
                    *global_trans = GlobalTransform::from(*trans);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cable_render_cache_default_has_empty_buffers() {
        let cache = CableRenderCache::default();
        assert_eq!(cache.cached_positions.len(), 0);
        assert_eq!(cache.cached_normals.len(), 0);
        assert_eq!(cache.cached_uvs.len(), 0);
        assert_eq!(cache.last_segments.len(), 0);
    }

    #[test]
    fn test_update_cable_plugs_aligns_tangents() {
        let mut app = App::new();
        app.add_systems(Update, update_cable_plugs);

        let p0 = Vec3::new(100.0, 100.0, 0.0);
        let p1 = Vec3::new(200.0, 100.0, 0.0);

        let plug_start = app
            .world_mut()
            .spawn((
                Transform::default(),
                Visibility::default(),
                CablePlug { is_start: true },
            ))
            .id();
        let plug_end = app
            .world_mut()
            .spawn((
                Transform::default(),
                Visibility::default(),
                CablePlug { is_start: false },
            ))
            .id();

        let cable = app
            .world_mut()
            .spawn((
                Cable3d {
                    segments: vec![p0, p1],
                    ..default()
                },
                Visibility::default(),
            ))
            .add_child(plug_start)
            .add_child(plug_end)
            .id();

        app.update();

        let start_trans = app.world().get::<Transform>(plug_start).unwrap();
        let end_trans = app.world().get::<Transform>(plug_end).unwrap();

        assert_eq!(
            start_trans.translation,
            Vec3::new(100.0, 100.0, PLUG_Z_OFFSET)
        );
        assert_eq!(
            end_trans.translation,
            Vec3::new(200.0, 100.0, PLUG_Z_OFFSET)
        );

        let expected_rot = Quat::from_rotation_arc(Vec3::Y, Vec3::X);
        assert!(start_trans.rotation.dot(expected_rot).abs() > 0.999);
        assert!(end_trans.rotation.dot(expected_rot).abs() > 0.999);
        assert_eq!(cable, cable);
    }

    #[test]
    fn test_compute_joint_cross_section_matches_ribbon_strip() {
        let segments = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::new(20.0, 10.0, 0.0),
        ];
        let half_width = 3.0;
        let (ol0, il0, ir0, or0) = compute_joint_cross_section(&segments, 0, half_width);
        let core_half = half_width - CABLE_CORE_HALF_INSET_PX;
        let outer_half = half_width + CABLE_AA_FEATHER_PX;
        assert!((Vec3::from_array(ol0) - Vec3::new(0.0, -outer_half, 0.0)).length() < 1e-5);
        assert!((Vec3::from_array(il0) - Vec3::new(0.0, -core_half, 0.0)).length() < 1e-5);
        assert!((Vec3::from_array(ir0) - Vec3::new(0.0, core_half, 0.0)).length() < 1e-5);
        assert!((Vec3::from_array(or0) - Vec3::new(0.0, outer_half, 0.0)).length() < 1e-5);
    }
}
