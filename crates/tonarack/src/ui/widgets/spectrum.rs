use bevy::{prelude::*, render::render_resource::AsBindGroup, shader::ShaderRef};
use bevy_sprite_render::{Material2d, Material2dPlugin, MeshMaterial2d};

/// Number of packed `Vec4` chunks covering all 32 spectrum bands (derived from `dj_spectrum.tmpl.wesl`).
const SPECTRUM_VEC4_COUNT: usize = crate::shaders::dj_spectrum::BandVec4Count::V8.get() as usize;
/// Number of scalar bands per `Vec4` chunk.
const LANES_PER_VEC4: usize = 4;
/// Total spectrum band count (`32`).
const SPECTRUM_BAND_COUNT: usize = SPECTRUM_VEC4_COUNT * LANES_PER_VEC4;
/// Maximum delta time (seconds) clamped per spectrum update step.
const SPECTRUM_MAX_DT_SECS: f32 = 0.1;
/// Frame-rate-independent exponential smoothing rate (`1/s`, ~0.7 retention at `60 Hz`).
const SPECTRUM_SMOOTH_RATE: f32 = 21.4;
/// Snap-to-zero / convergence epsilon avoiding idle GPU uniform churn.
const SPECTRUM_EPSILON: f32 = 1e-4;
/// Periodic time wrap modulus preventing long-session `f32` precision loss.
const SPECTRUM_TIME_WRAP_SECS: f64 = 1024.0;
/// Default quad width for the spectrum overlay in world units.
const OVERLAY_WIDTH: f32 = 100.0;
/// Default quad height for the spectrum overlay in world units.
const OVERLAY_HEIGHT: f32 = 50.0;

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct SpectrumMaterial {
    #[uniform(0)]
    pub time: f32,
    #[uniform(1)]
    pub pre_bands: [Vec4; SPECTRUM_VEC4_COUNT],
    #[uniform(2)]
    pub post_bands: [Vec4; SPECTRUM_VEC4_COUNT],
}

const _: () = assert!(crate::shaders::dj_spectrum::binding_slots::TIME.binding == 0);
const _: () = assert!(crate::shaders::dj_spectrum::binding_slots::PRE_BANDS.binding == 1);
const _: () = assert!(crate::shaders::dj_spectrum::binding_slots::POST_BANDS.binding == 2);

impl Material2d for SpectrumMaterial {
    fn fragment_shader() -> ShaderRef {
        crate::shaders::DJ_SPECTRUM_SHADER_URI.into()
    }
}

#[derive(Component, Debug)]
pub struct SpectrumOverlay;

/// Holds the latest 32-band spectrum data received from the audio engine.
#[derive(Resource, Debug, Default)]
pub struct SpectrumBands {
    /// Raw 32-band pre-EQ FFT magnitudes (`0.0..=1.0`, linear).
    pub bands: [f32; SPECTRUM_BAND_COUNT],
    /// Optional real 32-band post-EQ FFT magnitudes when post-EQ telemetry is wired.
    pub post_bands: Option<[f32; SPECTRUM_BAND_COUNT]>,
}

#[derive(Debug)]
pub struct SpectrumPlugin;

impl Plugin for SpectrumPlugin {
    fn build(&self, app: &mut App) {
        crate::shaders::register_embedded_shader(
            app,
            crate::shaders::DJ_SPECTRUM_ASSET_PATH,
            crate::shaders::dj_spectrum::PRECOMPILED_POINTS,
        );
        app.add_plugins(Material2dPlugin::<SpectrumMaterial>::default())
            .init_resource::<SpectrumBands>()
            .add_systems(Update, update_spectrum_overlay);
    }
}

#[inline]
const fn sanitize_band(val: f32) -> f32 {
    if val.is_finite() {
        val.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[inline]
fn sanitize_vec4(v: Vec4) -> Vec4 {
    Vec4::new(
        sanitize_band(v.x),
        sanitize_band(v.y),
        sanitize_band(v.z),
        sanitize_band(v.w),
    )
}

fn pack_sanitized_bands(src: &[f32; SPECTRUM_BAND_COUNT]) -> ([Vec4; SPECTRUM_VEC4_COUNT], bool) {
    let mut out = [Vec4::ZERO; SPECTRUM_VEC4_COUNT];
    let mut any_active = false;
    for (i, slot) in out.iter_mut().enumerate() {
        let base = i * LANES_PER_VEC4;
        let v = Vec4::new(
            sanitize_band(src[base]),
            sanitize_band(src[base + 1]),
            sanitize_band(src[base + 2]),
            sanitize_band(src[base + 3]),
        );
        if v.max_element() > SPECTRUM_EPSILON {
            any_active = true;
        }
        *slot = v;
    }
    (out, any_active)
}

#[inline]
fn step_smoothed_vec4(prev_raw: Vec4, target: Vec4, alpha: f32) -> Vec4 {
    let prev = sanitize_vec4(prev_raw);
    let blended = prev + (target - prev) * alpha;
    if target == Vec4::ZERO && blended.max_element() <= SPECTRUM_EPSILON {
        Vec4::ZERO
    } else {
        sanitize_vec4(blended)
    }
}

fn update_spectrum_overlay(
    time: Res<Time>,
    spectrum: Res<SpectrumBands>,
    mut materials: ResMut<Assets<SpectrumMaterial>>,
    query: Query<&MeshMaterial2d<SpectrumMaterial>, With<SpectrumOverlay>>,
) {
    if query.is_empty() {
        return;
    }
    let raw_dt = time.delta_secs();
    let safe_dt = if raw_dt.is_finite() {
        raw_dt.clamp(0.0, SPECTRUM_MAX_DT_SECS)
    } else {
        0.0
    };
    let alpha = 1.0 - (-SPECTRUM_SMOOTH_RATE * safe_dt).exp();
    let elapsed = time.elapsed_secs_f64();
    let wrapped_time = if elapsed.is_finite() {
        elapsed.rem_euclid(SPECTRUM_TIME_WRAP_SECS) as f32
    } else {
        0.0
    };

    let (pre_targets, pre_active) = pack_sanitized_bands(&spectrum.bands);
    let post_packed = spectrum.post_bands.as_ref().map(pack_sanitized_bands);
    let any_input_active = pre_active || post_packed.is_some_and(|(_, act)| act);

    for handle in &query {
        let Some(cur_mat) = materials.get(&handle.0) else {
            continue;
        };
        let cur_active = cur_mat
            .pre_bands
            .iter()
            .chain(cur_mat.post_bands.iter())
            .any(|v| !v.is_finite() || v.max_element() > SPECTRUM_EPSILON);
        if !any_input_active && !cur_active && !spectrum.is_changed() {
            continue;
        }

        if let Some(mut mat) = materials.get_mut(&handle.0) {
            mat.time = wrapped_time;
            for (i, &pre_target) in pre_targets.iter().enumerate() {
                mat.pre_bands[i] = step_smoothed_vec4(mat.pre_bands[i], pre_target, alpha);
                mat.post_bands[i] = if let Some((ref post_targets, _)) = post_packed {
                    step_smoothed_vec4(mat.post_bands[i], post_targets[i], alpha)
                } else {
                    Vec4::ZERO
                };
            }
        }
    }
}

pub fn spawn_spectrum_overlay(
    commands: &mut Commands,
    meshes: &mut ResMut<Assets<Mesh>>,
    materials: &mut ResMut<Assets<SpectrumMaterial>>,
) {
    commands.spawn((
        Mesh2d(meshes.add(Rectangle::new(OVERLAY_WIDTH, OVERLAY_HEIGHT))),
        MeshMaterial2d(materials.add(SpectrumMaterial {
            time: 0.0,
            pre_bands: [Vec4::ZERO; SPECTRUM_VEC4_COUNT],
            post_bands: [Vec4::ZERO; SPECTRUM_VEC4_COUNT],
        })),
        Transform::from_translation(Vec3::ZERO),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
        SpectrumOverlay,
    ));
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn setup_spectrum_app(
        bands: [f32; SPECTRUM_BAND_COUNT],
        post_bands: Option<[f32; SPECTRUM_BAND_COUNT]>,
    ) -> (App, Handle<SpectrumMaterial>) {
        let mut app = App::new();
        app.init_resource::<Time>();
        app.insert_resource(SpectrumBands { bands, post_bands });
        let mut mats = Assets::<SpectrumMaterial>::default();
        let handle = mats.add(SpectrumMaterial {
            time: 0.0,
            pre_bands: [Vec4::ZERO; SPECTRUM_VEC4_COUNT],
            post_bands: [Vec4::ZERO; SPECTRUM_VEC4_COUNT],
        });
        app.insert_resource(mats);
        app.world_mut()
            .spawn((MeshMaterial2d(handle.clone()), SpectrumOverlay));
        app.add_systems(Update, update_spectrum_overlay);
        (app, handle)
    }

    #[test]
    fn test_spectrum_smoothing_is_framerate_independent_and_does_not_fabricate_post_bands() {
        let input = [1.0_f32; SPECTRUM_BAND_COUNT];
        let (mut app_30hz, handle_30) = setup_spectrum_app(input, None);
        let (mut app_60hz, handle_60) = setup_spectrum_app(input, None);

        app_30hz
            .world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(1.0 / 30.0));
        app_30hz.update();

        for _ in 0..2 {
            app_60hz
                .world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_secs_f32(1.0 / 60.0));
            app_60hz.update();
        }

        let mat_30 = app_30hz
            .world()
            .resource::<Assets<SpectrumMaterial>>()
            .get(&handle_30)
            .unwrap();
        let mat_60 = app_60hz
            .world()
            .resource::<Assets<SpectrumMaterial>>()
            .get(&handle_60)
            .unwrap();

        assert!((mat_30.pre_bands[0].x - mat_60.pre_bands[0].x).abs() < 1e-4);
        assert_eq!(mat_30.post_bands[0], Vec4::ZERO);
    }

    #[test]
    fn test_spectrum_uses_real_post_bands_when_provided_and_sanitizes_nan() {
        let mut pre = [1.0_f32; SPECTRUM_BAND_COUNT];
        pre[1] = f32::NAN;
        let (mut app, handle) = setup_spectrum_app(pre, Some([0.25; SPECTRUM_BAND_COUNT]));
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(1.0 / 60.0));
        app.update();

        let mat = app
            .world()
            .resource::<Assets<SpectrumMaterial>>()
            .get(&handle)
            .unwrap();
        assert!((mat.post_bands[0].x - mat.pre_bands[0].x * 0.25).abs() < 1e-4);
        assert_eq!(mat.pre_bands[0].y, 0.0);
    }
}
