use bevy::{
    prelude::*, reflect::TypePath, render::render_resource::AsBindGroup, shader::ShaderRef,
};
use bevy_sprite_render::{Material2d, Material2dPlugin, MeshMaterial2d};
use spectrum_analyzer::{FrequencyLimit, samples_fft_to_spectrum, scaling::divide_by_N_sqrt};

use crate::{
    audio::music::Transport,
    modules::{
        output::{MasterOutputNode, OutputNode},
        visualizer::visualization::{AudioVisualizationStream, prepare_visualization_node},
    },
};

/// Exact common period (`2 * pi / 0.05 = 40 * pi` seconds) of every harmonic in
/// `crates/tonarack/shaders/tonarack_background.tmpl.wesl`, ensuring seam-free wrap and zero `f32` drift.
pub const BG_SHADER_EXACT_PERIOD_SECS: f64 = 40.0 * core::f64::consts::PI;

/// Ring buffer capacity attached to `MasterOutputNode` for ambient audio analysis.
const OUTPUT_VIS_RING_CAPACITY: usize = 8192;
/// FFT window size in samples for 3-band ambient energy extraction.
const BG_FFT_SIZE: usize = 2048;
/// Frames between background FFT analyses (`~20 Hz` at `60 FPS`).
const FFT_FRAME_SKIP: u32 = 3;
/// Upper frequency boundary of the bass band in Hz.
const BASS_UPPER_HZ: f32 = 250.0;
/// Upper frequency boundary of the mid band in Hz.
const MID_UPPER_HZ: f32 = 2000.0;
/// Scale factor mapping raw FFT magnitude to shader energy units.
const FFT_ENERGY_SCALE: f32 = 45.0;
/// Upper clamp bound on shader band energies preventing orb blow-out.
const MAX_BG_ENERGY: f32 = 25.0;
/// Minimum RMS threshold separating live output audio from digital silence.
const LIVE_OUTPUT_RMS_EPS: f32 = 1e-4;
/// Maximum clamped frame delta-time (in seconds) for exponential smoothing/decay.
const MAX_BG_DT_SECS: f32 = 0.25;
/// Exponential smoothing rate (`1/s`) for background audio energies.
const BG_ENERGY_SMOOTH_RATE: f32 = 10.0;
/// Exponential decay rate (`1/s`) returning target band energies to `0.0` when stopped/silent.
const BG_ENERGY_DECAY_RATE: f32 = 8.5;
/// Snap-to-zero threshold eliminating sub-perceptual residual tail updates.
const BG_ENERGY_ZERO_SNAP: f32 = 1e-4;
/// Fallback desktop viewport width when no window size is reported yet.
const DEFAULT_VIEWPORT_W: f32 = 1920.0;
/// Fallback desktop viewport height when no window size is reported yet.
const DEFAULT_VIEWPORT_H: f32 = 1080.0;
/// Minimum logical fallback viewport width.
const MIN_FALLBACK_W: f32 = 1280.0;
/// Minimum logical fallback viewport height.
const MIN_FALLBACK_H: f32 = 720.0;
/// Z-depth of the background quad behind graph nodes and cables.
const BG_QUAD_Z: f32 = -50.0;
/// World scale of the background quad covering all pan/zoom positions.
const BG_QUAD_SCALE: f32 = 100_000.0;
/// Squared resolution delta tolerance before mutating `material.resolution`.
const RESOLUTION_UPDATE_EPS_SQ: f32 = 1.0;

/// Industrial Cobalt signal accent for bass telemetry rings.
const STUDIO_POOL_COLOR_A: Color = Color::srgb(0.10, 0.38, 0.96);
/// Technical Signal Green accent for mid telemetry rings.
const STUDIO_POOL_COLOR_B: Color = Color::srgb(0.0, 0.62, 0.38);
/// International Signal Orange accent for high telemetry rings.
const STUDIO_POOL_COLOR_C: Color = Color::srgb(1.0, 0.31, 0.0);

#[derive(Debug)]
/// Plugin for handling precision drafting workbench background visuals.
pub struct VisualsPlugin;

impl Plugin for VisualsPlugin {
    fn build(&self, app: &mut App) {
        crate::shaders::register_embedded_shader(
            app,
            crate::shaders::BACKGROUND_ASSET_PATH,
            crate::shaders::tonarack_background::PRECOMPILED_POINTS,
        );
        app.add_plugins(Material2dPlugin::<TonaRackBackgroundMaterial>::default())
            .init_resource::<AudioReactiveState>()
            .init_resource::<VisualsMode>()
            .add_systems(Startup, setup_visuals)
            .add_systems(
                Update,
                (
                    prepare_output_visualization,
                    analyze_audio_stream,
                    update_background_visuals,
                )
                    .chain(),
            );
    }
}

#[derive(Resource, Default, Debug, PartialEq, Eq)]
pub enum VisualsMode {
    #[default]
    Shader,
    Static,
}

#[derive(Resource, Default, Debug)]
pub struct AudioReactiveState {
    pub energy_bass: f32,
    pub energy_mid: f32,
    pub energy_high: f32,
    pub smoothed_bass: f32,
    pub smoothed_mid: f32,
    pub smoothed_high: f32,
    pub audio_buffer: Vec<f32>,
}

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct TonaRackBackgroundMaterial {
    #[uniform(0)]
    pub color_a: LinearRgba,
    #[uniform(0)]
    pub color_b: LinearRgba,
    #[uniform(0)]
    pub color_c: LinearRgba,
    #[uniform(0)]
    pub energy_bass: f32,
    #[uniform(0)]
    pub energy_mid: f32,
    #[uniform(0)]
    pub energy_high: f32,
    #[uniform(0)]
    pub time: f32,
    #[uniform(0)]
    pub resolution: Vec2,
    #[uniform(0)]
    pub padding: Vec2,
}

const _: () =
    crate::shaders::tonarack_background::TonaRackBackgroundMaterial::assert_host_size::<[u8; 80]>();
const _: () = assert!(crate::shaders::tonarack_background::binding_slots::MATERIAL.group == 2);
const _: () = assert!(crate::shaders::tonarack_background::binding_slots::MATERIAL.binding == 0);

impl Material2d for TonaRackBackgroundMaterial {
    fn fragment_shader() -> ShaderRef {
        crate::shaders::BACKGROUND_SHADER_URI.into()
    }
}

#[inline]
const fn sanitize_dt(dt: f32) -> f32 {
    if dt.is_finite() {
        dt.clamp(0.0, MAX_BG_DT_SECS)
    } else {
        0.0
    }
}

#[inline]
const fn sanitize_energy(val: f32) -> f32 {
    if val.is_finite() {
        let clamped = val.clamp(0.0, MAX_BG_ENERGY);
        if clamped < BG_ENERGY_ZERO_SNAP {
            0.0
        } else {
            clamped
        }
    } else {
        0.0
    }
}

fn resolve_window_resolution(windows: &Query<&Window>) -> Vec2 {
    windows
        .iter()
        .next()
        .map_or(Vec2::new(DEFAULT_VIEWPORT_W, DEFAULT_VIEWPORT_H), |w| {
            let pw = w.physical_width() as f32;
            let ph = w.physical_height() as f32;
            if pw > 1.0 && ph > 1.0 {
                Vec2::new(pw, ph)
            } else {
                Vec2::new(
                    w.width().max(MIN_FALLBACK_W),
                    w.height().max(MIN_FALLBACK_H),
                )
            }
        })
}

fn setup_visuals(
    mut commands: Commands,
    mut materials: ResMut<Assets<TonaRackBackgroundMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    windows: Query<&Window>,
    adapter_info: Option<Res<bevy::render::renderer::RenderAdapterInfo>>,
    theme_mode: Option<Res<crate::ui::theme::WorkspaceThemeMode>>,
    mut visuals_mode: ResMut<VisualsMode>,
) {
    let is_software = adapter_info
        .as_ref()
        .is_some_and(|info| format!("{:?}", info.device_type) == "Cpu");

    if is_software {
        *visuals_mode = VisualsMode::Static;
        info!("Software rendering detected: using static ambient background quad.");
    }

    let dark_mix = theme_mode.map_or(0.0, |m| m.palette().shader_dark_mix);
    let initial_resolution = resolve_window_resolution(&windows);
    let material = materials.add(TonaRackBackgroundMaterial {
        color_a: LinearRgba::from(STUDIO_POOL_COLOR_A),
        color_b: LinearRgba::from(STUDIO_POOL_COLOR_B),
        color_c: LinearRgba::from(STUDIO_POOL_COLOR_C),
        energy_bass: 0.0,
        energy_mid: 0.0,
        energy_high: 0.0,
        time: 0.0,
        resolution: initial_resolution,
        padding: Vec2::new(dark_mix, 0.0),
    });

    commands.spawn((
        Mesh2d(meshes.add(Rectangle::default())),
        MeshMaterial2d(material.clone()),
        BackgroundTag,
        Transform::from_xyz(0.0, 0.0, BG_QUAD_Z).with_scale(Vec3::splat(BG_QUAD_SCALE)),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
        bevy::camera::visibility::RenderLayers::layer(
            crate::ui::theme::Theme::WORKBENCH_RENDER_LAYER,
        ),
    ));
    info!("Spawned Background with Material: {:?}", material);
}

/// Tag component for the ambient background quad.
#[derive(Component, Debug)]
pub struct BackgroundTag;

/// Attaches a visualization ring buffer onto newly spawned `MasterOutputNode` entities.
pub fn prepare_output_visualization(
    mut commands: Commands,
    query: Query<Entity, (Added<MasterOutputNode>, Without<AudioVisualizationStream>)>,
) {
    for entity in &query {
        prepare_visualization_node(
            &mut commands,
            entity,
            OutputNode::new,
            OUTPUT_VIS_RING_CAPACITY,
        );
    }
}

/// Analyzes the master output audio stream into smoothed 3-band ambient energies,
/// decaying cleanly to `0.0` when transport stops or audio falls silent.
pub fn analyze_audio_stream(
    roots: Query<&AudioVisualizationStream, With<MasterOutputNode>>,
    mut state: ResMut<AudioReactiveState>,
    transport: Option<Res<Transport>>,
    backend: Option<Res<crate::audio::backend::AudioBackend>>,
    time: Res<Time>,
    mut frame_counter: Local<u32>,
    mut incoming: Local<Vec<f32>>,
) {
    let live_sample_rate = backend.as_deref().map_or(
        audio_engine::constants::DEFAULT_SAMPLE_RATE,
        crate::audio::backend::AudioBackend::live_sample_rate_hz,
    );
    let safe_dt = sanitize_dt(time.delta_secs());
    let is_playing = transport.as_deref().is_none_or(|t| t.is_playing);

    if incoming.capacity() < BG_FFT_SIZE {
        incoming.reserve(BG_FFT_SIZE);
    }
    incoming.clear();
    for stream in &roots {
        crate::modules::visualizer::visualization::read_stream_to_buffer(stream, &mut incoming);
    }

    let read_any = !incoming.is_empty();
    let all_zero = state.energy_bass == 0.0
        && state.energy_mid == 0.0
        && state.energy_high == 0.0
        && state.smoothed_bass == 0.0
        && state.smoothed_mid == 0.0
        && state.smoothed_high == 0.0;

    if !read_any && all_zero && state.audio_buffer.is_empty() {
        return;
    }

    if read_any {
        if state.audio_buffer.capacity() < BG_FFT_SIZE {
            state.audio_buffer.reserve(BG_FFT_SIZE);
        }
        let keep_new = incoming.len().min(BG_FFT_SIZE);
        let new_slice = &incoming[(incoming.len() - keep_new)..];
        let overflow = (state.audio_buffer.len() + keep_new).saturating_sub(BG_FFT_SIZE);
        if overflow > 0 {
            state.audio_buffer.drain(0..overflow);
        }
        for &raw in new_slice {
            state
                .audio_buffer
                .push(if raw.is_finite() { raw } else { 0.0 });
        }
        incoming.clear();
    }

    if !is_playing || !read_any {
        decay_target_energies(&mut state, safe_dt);
        if !is_playing && !state.audio_buffer.is_empty() {
            state.audio_buffer.clear();
        }
        smooth_audio_state(&mut state, safe_dt);
        return;
    }

    *frame_counter += 1;
    if *frame_counter < FFT_FRAME_SKIP {
        smooth_audio_state(&mut state, safe_dt);
        return;
    }
    *frame_counter = 0;

    if state.audio_buffer.len() >= BG_FFT_SIZE {
        let start = state.audio_buffer.len() - BG_FFT_SIZE;
        let samples = &state.audio_buffer[start..];
        let mut sum_sq = 0.0f32;
        for &s in samples {
            sum_sq += s * s;
        }
        let rms = (sum_sq / (BG_FFT_SIZE as f32)).sqrt();

        if rms <= LIVE_OUTPUT_RMS_EPS {
            decay_target_energies(&mut state, safe_dt);
        } else {
            let mut fft_window = [0.0f32; BG_FFT_SIZE];
            fft_window.copy_from_slice(samples);
            run_background_fft(&fft_window, live_sample_rate, &mut state);
        }
    }

    smooth_audio_state(&mut state, safe_dt);
}

fn decay_target_energies(state: &mut AudioReactiveState, safe_dt: f32) {
    let decay = (-BG_ENERGY_DECAY_RATE * safe_dt).exp();
    state.energy_bass = sanitize_energy(sanitize_energy(state.energy_bass) * decay);
    state.energy_mid = sanitize_energy(sanitize_energy(state.energy_mid) * decay);
    state.energy_high = sanitize_energy(sanitize_energy(state.energy_high) * decay);
}

fn smooth_audio_state(state: &mut AudioReactiveState, safe_dt: f32) {
    let alpha = 1.0 - (-BG_ENERGY_SMOOTH_RATE * safe_dt).exp();
    let step = |cur: f32, tgt: f32| -> f32 {
        let c = sanitize_energy(cur);
        let t = sanitize_energy(tgt);
        sanitize_energy(c + (t - c) * alpha)
    };
    state.smoothed_bass = step(state.smoothed_bass, state.energy_bass);
    state.smoothed_mid = step(state.smoothed_mid, state.energy_mid);
    state.smoothed_high = step(state.smoothed_high, state.energy_high);
}

/// Wraps an arbitrary elapsed time onto `[0, BG_SHADER_EXACT_PERIOD_SECS)` as `f32` so all
/// shader harmonics remain 100% continuous with zero long-session floating-point drift.
#[must_use]
pub fn wrap_background_shader_time(elapsed_secs: f64) -> f32 {
    if !elapsed_secs.is_finite() {
        return 0.0;
    }
    elapsed_secs.rem_euclid(BG_SHADER_EXACT_PERIOD_SECS) as f32
}

fn run_background_fft(samples: &[f32], sample_rate_hz: f32, state: &mut AudioReactiveState) {
    let sr_u32 = if sample_rate_hz.is_finite() && sample_rate_hz > 0.0 {
        sample_rate_hz.round().max(1.0) as u32
    } else {
        audio_engine::constants::DEFAULT_SAMPLE_RATE as u32
    };
    match samples_fft_to_spectrum(
        samples,
        sr_u32,
        FrequencyLimit::All,
        Some(&divide_by_N_sqrt),
    ) {
        Ok(spec) => {
            let (mut bass, mut mid, mut high) = (0.0f32, 0.0f32, 0.0f32);
            for (freq, val) in spec.data() {
                let (f, v) = (freq.val(), val.val());
                if !f.is_finite() || !v.is_finite() {
                    continue;
                }
                if f < BASS_UPPER_HZ {
                    bass = bass.max(v);
                } else if f < MID_UPPER_HZ {
                    mid = mid.max(v);
                } else {
                    high = high.max(v);
                }
            }
            state.energy_bass = sanitize_energy(bass * FFT_ENERGY_SCALE);
            state.energy_mid = sanitize_energy(mid * FFT_ENERGY_SCALE);
            state.energy_high = sanitize_energy(high * FFT_ENERGY_SCALE);
        }
        Err(err) => debug!("Skipping ambient background FFT analysis: {err}"),
    }
}

type BackgroundTimingResources<'w> = (
    Option<Res<'w, Transport>>,
    Res<'w, Time>,
    Res<'w, VisualsMode>,
    Option<Res<'w, crate::ui::theme::WorkspaceThemeMode>>,
);

/// Synchronizes `TonaRackBackgroundMaterial` uniforms, skipping GPU material writes when paused
/// and all audio energies have settled to `0.0`.
pub fn update_background_visuals(
    mut materials: ResMut<Assets<TonaRackBackgroundMaterial>>,
    query: Query<&MeshMaterial2d<TonaRackBackgroundMaterial>>,
    windows: Query<&Window>,
    state: Res<AudioReactiveState>,
    (transport, time, visuals_mode, theme_mode): BackgroundTimingResources,
    (mut phase_secs, mut warned_missing): (Local<f64>, Local<bool>),
) {
    if query.is_empty() {
        if !*warned_missing {
            *warned_missing = true;
            debug!("Background material entity not present in current world.");
        }
        return;
    }

    let resolution = resolve_window_resolution(&windows);
    let dark_mix = theme_mode.map_or(0.0, |m| m.palette().shader_dark_mix);
    let is_playing = transport.as_deref().is_some_and(|t| t.is_playing);
    let safe_dt = sanitize_dt(time.delta_secs());

    if *visuals_mode == VisualsMode::Static {
        for handle in &query {
            if let Some(mat) = materials.get(&handle.0) {
                let res_dirty =
                    (mat.resolution - resolution).length_squared() > RESOLUTION_UPDATE_EPS_SQ;
                let theme_dirty = (mat.padding.x - dark_mix).abs() > BG_ENERGY_ZERO_SNAP;
                if (res_dirty || theme_dirty)
                    && let Some(mut mat_mut) = materials.get_mut(&handle.0)
                {
                    mat_mut.resolution = resolution;
                    mat_mut.padding.x = dark_mix;
                }
            }
        }
        return;
    }

    if is_playing {
        *phase_secs = (*phase_secs + f64::from(safe_dt)).rem_euclid(BG_SHADER_EXACT_PERIOD_SECS);
    }
    let wrapped_time = wrap_background_shader_time(*phase_secs);
    let bass = sanitize_energy(state.smoothed_bass);
    let mid = sanitize_energy(state.smoothed_mid);
    let high = sanitize_energy(state.smoothed_high);
    let energies_settled = bass == 0.0 && mid == 0.0 && high == 0.0;

    for handle in &query {
        let Some(cur) = materials.get(&handle.0) else {
            continue;
        };
        let res_changed = (cur.resolution - resolution).length_squared() > RESOLUTION_UPDATE_EPS_SQ;
        let theme_changed = (cur.padding.x - dark_mix).abs() > BG_ENERGY_ZERO_SNAP;
        let energy_changed = (cur.energy_bass - bass).abs() > BG_ENERGY_ZERO_SNAP
            || (cur.energy_mid - mid).abs() > BG_ENERGY_ZERO_SNAP
            || (cur.energy_high - high).abs() > BG_ENERGY_ZERO_SNAP;

        if !is_playing && energies_settled && !energy_changed && !res_changed && !theme_changed {
            continue;
        }
        if let Some(mut mat) = materials.get_mut(&handle.0) {
            mat.energy_bass = bass;
            mat.energy_mid = mid;
            mat.energy_high = high;
            mat.time = wrapped_time;
            mat.resolution = resolution;
            mat.padding.x = dark_mix;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_wrap_background_shader_time_exact_harmonic_continuity() {
        let freqs = [
            0.05_f64, 0.10, 0.15, 0.20, 0.25, 0.30, 0.35, 0.80, 1.20, 1.60,
        ];
        let t_before = wrap_background_shader_time(BG_SHADER_EXACT_PERIOD_SECS - 1e-5);
        let t_after = wrap_background_shader_time(BG_SHADER_EXACT_PERIOD_SECS + 1e-5);
        for &w in &freqs {
            let wf = w as f32;
            assert!(((t_before * wf).sin() - (t_after * wf).sin()).abs() < 1e-3);
            assert!(((t_before * wf).cos() - (t_after * wf).cos()).abs() < 1e-3);
        }
        // Long-session precision guard (100 hours stays in [0, 40*pi))
        let long_t = wrap_background_shader_time(360_000.0);
        assert!(long_t >= 0.0 && f64::from(long_t) < BG_SHADER_EXACT_PERIOD_SECS);
        assert_eq!(wrap_background_shader_time(f64::NAN), 0.0);
    }
}
