//! Render-world zero-allocation cached multi-camera Dual-Kawase mip-pyramid blur pass.

use bevy::{
    asset::AssetId,
    prelude::*,
    render::{
        Extract,
        render_asset::RenderAssets,
        render_resource::{
            BindGroup, BindGroupEntries, BindGroupLayout, BindGroupLayoutDescriptor,
            BindGroupLayoutEntries, BlendState, Buffer, BufferInitDescriptor, BufferUsages,
            CachedRenderPipelineId, ColorTargetState, ColorWrites, Extent3d, FilterMode,
            FragmentState, LoadOp, MipmapFilterMode, MultisampleState, Operations, PipelineCache,
            PrimitiveState, RenderPassColorAttachment, RenderPassDescriptor, RenderPipeline,
            RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages,
            ShaderType, StoreOp, TextureDescriptor, TextureDimension, TextureFormat, TextureId,
            TextureSampleType, TextureUsages, TextureView, TextureViewDescriptor, TextureViewId,
            VertexState,
            binding_types::{sampler, texture_2d, uniform_buffer},
            encase::UniformBuffer,
        },
        renderer::{RenderContext, RenderDevice, ViewQuery},
        sync_world::RenderEntity,
        texture::GpuImage,
        view::ViewTarget,
    },
};
use vut_core::GlassQuality;

use super::{
    BackdropActivity, BackdropBlurHandle, BackdropRefreshMode, CameraBackdropBlur, GlassConfig,
    GlassSurface, helpers::is_glass_surface_active_blur,
};
use crate::{shaders::kawase::KawaseMode, theme::ActiveTheme};

/// Maximum ping-pong `ViewTarget` bind groups cached per camera (`a` and `b` color attachments).
const MAX_VIEW_TARGET_PING_PONG: usize = 2;

#[derive(Resource, Default, Debug)]
pub(super) struct ExtractedGlassState {
    quality: GlassQuality,
    /// Render-world camera entity -> active backdrop `AssetId<Image>` requiring blur this frame
    /// (1–4 cameras: flat cache-contiguous slice beats both trees and hash tables).
    camera_targets: Vec<(Entity, AssetId<Image>)>,
    /// Fallback primary backdrop asset used when a scene has a single camera without `CameraBackdropBlur`.
    fallback_backdrop: Option<AssetId<Image>>,
    has_active_glass: bool,
    force_continuous: bool,
    min_interval_frames: u8,
    scene_generation: u64,
}

#[derive(ShaderType, Debug, Clone, Copy)]
struct KawaseParams {
    texel_size: Vec2,
    offset: f32,
    mode: u32,
}

const _: () = crate::shaders::kawase::KawaseParams::assert_host_size::<KawaseParams>();
const _: () = crate::shaders::kawase::assert_binding_count(3);
const _: () = assert!(crate::shaders::kawase::binding_slots::PARAMS.binding == 2);

#[derive(Resource, Debug)]
pub(super) struct KawaseBlurPipeline {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    pipeline_rgba8_srgb: CachedRenderPipelineId,
}

#[derive(Debug, Clone, Copy)]
enum KawaseDst {
    Scratch(usize),
    OutputMip(usize),
}

#[derive(Debug)]
struct CachedKawaseStep {
    bind_group: BindGroup,
    dst: KawaseDst,
}

#[derive(Debug)]
struct PerCameraKawaseCache {
    output_texture_id: TextureId,
    src_size: UVec2,
    half_size: UVec2,
    mip_count: u32,
    scratch_views: Vec<TextureView>,
    output_mip_views: Vec<TextureView>,
    pass0_ubo: Buffer,
    pass0_bind_groups: Vec<(TextureViewId, BindGroup)>,
    steps: Vec<CachedKawaseStep>,
    last_blurred_gen: u64,
    frames_since_blur: u8,
}

#[derive(Resource, Default, Debug)]
pub(super) struct KawaseCameraCaches {
    per_view: Vec<(Entity, PerCameraKawaseCache)>,
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub(super) fn init_kawase_blur_pipeline(
    mut commands: Commands<'_, '_>,
    render_device: Res<'_, RenderDevice>,
    pipeline_cache: Res<'_, PipelineCache>,
    asset_server: Res<'_, AssetServer>,
) {
    let layout = BindGroupLayoutDescriptor::new(
        "vut_kawase_blur_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer::<KawaseParams>(false),
            ),
        ),
    );
    let sampler = render_device.create_sampler(&SamplerDescriptor {
        label: Some("vut_kawase_linear_sampler"),
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        mipmap_filter: MipmapFilterMode::Linear,
        ..default()
    });
    // Load the precompiled `wgsl-tmpl` WESL shader registered by `VutGlassPlugin`.
    let shader = asset_server.load(crate::shaders::KAWASE_SHADER_URI);

    let desc = RenderPipelineDescriptor {
        label: Some("vut_kawase_blur_pipeline".into()),
        layout: vec![layout.clone()],
        vertex: VertexState {
            shader: shader.clone(),
            entry_point: Some(crate::shaders::kawase::EntryPoint::Vertex.as_str().into()),
            ..default()
        },
        fragment: Some(FragmentState {
            shader,
            entry_point: Some(crate::shaders::kawase::EntryPoint::Fragment.as_str().into()),
            targets: vec![Some(ColorTargetState {
                format: TextureFormat::Rgba8UnormSrgb,
                blend: Some(BlendState::REPLACE),
                write_mask: ColorWrites::ALL,
            })],
            ..default()
        }),
        primitive: PrimitiveState::default(),
        depth_stencil: None,
        multisample: MultisampleState::default(),
        immediate_size: 0,
        zero_initialize_workgroup_memory: false,
    };

    let pipeline_rgba8_srgb = pipeline_cache.queue_render_pipeline(desc);
    commands.insert_resource(KawaseBlurPipeline {
        layout,
        sampler,
        pipeline_rgba8_srgb,
    });
}

type ExtractGlassQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static GlassSurface,
        Option<&'static Node>,
        Option<&'static InheritedVisibility>,
        Option<&'static ComputedUiTargetCamera>,
    ),
>;

type ExtractCameraBackdropQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static RenderEntity,
        &'static Camera,
        &'static CameraBackdropBlur,
    ),
>;

#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct ExtractGlassRes<'w, 's> {
    config: Extract<'w, 's, Option<Res<'static, GlassConfig>>>,
    activity: Extract<'w, 's, Option<Res<'static, BackdropActivity>>>,
    backdrop: Extract<'w, 's, Option<Res<'static, BackdropBlurHandle>>>,
    active_theme: Extract<'w, 's, Option<Res<'static, ActiveTheme>>>,
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub(super) fn extract_glass_state(
    mut out: ResMut<'_, ExtractedGlassState>,
    mut used_main_cams: Local<'_, Vec<Entity>>,
    res: ExtractGlassRes<'_, '_>,
    glass_q: Extract<'_, '_, ExtractGlassQuery<'_, '_>>,
    cam_q: Extract<'_, '_, ExtractCameraBackdropQuery<'_, '_>>,
) {
    let quality = res
        .config
        .as_deref()
        .map_or(GlassQuality::High, |c| c.effective_quality());
    out.quality = quality;
    out.camera_targets.clear();
    out.fallback_backdrop = res.backdrop.as_deref().map(|b| b.0.id());
    out.has_active_glass = false;
    let mode = res
        .activity
        .as_deref()
        .map_or(BackdropRefreshMode::Auto, |a| a.mode);
    out.force_continuous = mode == BackdropRefreshMode::Continuous;
    out.min_interval_frames = mode.min_interval_frames();
    out.scene_generation = res.activity.as_deref().map_or(1, |a| a.blur_generation());

    if matches!(quality, GlassQuality::OpaqueFallback) {
        return;
    }

    let default_theme = res.active_theme.as_deref().map(ActiveTheme::spec);
    used_main_cams.clear();
    let mut has_unscoped_glass = false;

    for (surf, node_opt, vis_opt, target_cam_opt) in &glass_q {
        if is_glass_surface_active_blur(surf, node_opt, vis_opt, default_theme) {
            out.has_active_glass = true;
            if let Some(cam_ent) = target_cam_opt.and_then(ComputedUiTargetCamera::get) {
                if !used_main_cams.contains(&cam_ent) {
                    used_main_cams.push(cam_ent);
                }
            } else {
                has_unscoped_glass = true;
            }
        }
    }

    if !out.has_active_glass {
        return;
    }

    for (main_cam, render_ent, cam, cam_bd) in &cam_q {
        if cam.is_active && (has_unscoped_glass || used_main_cams.contains(&main_cam)) {
            out.camera_targets.push((render_ent.id(), cam_bd.0.id()));
        }
    }
}

fn create_kawase_ubo(
    render_device: &RenderDevice,
    src_size: UVec2,
    offset: f32,
    mode: KawaseMode,
) -> Option<Buffer> {
    let mut enc = UniformBuffer::new([0_u8; 16]);
    let [wx0, wx1, ..] = src_size.x.clamp(1, u32::from(u16::MAX)).to_le_bytes();
    let [hy0, hy1, ..] = src_size.y.clamp(1, u32::from(u16::MAX)).to_le_bytes();
    if let Err(err) = enc.write(&KawaseParams {
        texel_size: Vec2::new(
            1.0 / f32::from(u16::from_le_bytes([wx0, wx1])),
            1.0 / f32::from(u16::from_le_bytes([hy0, hy1])),
        ),
        offset,
        mode: mode.get(),
    }) {
        tracing::warn!("Failed to encode KawaseParams uniform buffer: {err}");
        return None;
    }
    Some(
        render_device.create_buffer_with_data(&BufferInitDescriptor {
            label: Some("vut_kawase_params_cached"),
            contents: &enc.into_inner(),
            usage: BufferUsages::UNIFORM,
        }),
    )
}

fn build_camera_kawase_cache(
    render_device: &RenderDevice,
    layout: &BindGroupLayout,
    sampler: &Sampler,
    output_img: &GpuImage,
    src_size: UVec2,
) -> Option<PerCameraKawaseCache> {
    let out_ext = output_img.texture.size();
    let half_w = out_ext.width.max(2);
    let half_h = out_ext.height.max(2);
    let half_size = UVec2::new(half_w, half_h);
    let mip_count = output_img.texture.mip_level_count().clamp(1, 3);
    let mip_count_u8 = u8::try_from(mip_count).unwrap_or(1);
    // Build one extra ultra-deep octave (down to W/16 x H/16) when High (3 mips) is active so
    // `mip 1` (~18 px) and `mip 2` (~34 px) upsample from deeper octaves for pure velvety Gaussian
    // diffusion while `mip 0` (~5 px) keeps crisp architectural frost — zero self-feedback hazards.
    let scratch_count_u8 = if mip_count_u8 >= 2 {
        mip_count_u8 + 1
    } else {
        1
    };

    let mut scratch_sizes = Vec::with_capacity(usize::from(scratch_count_u8));
    let mut scratch_views = Vec::with_capacity(usize::from(scratch_count_u8));
    let mut output_mip_views = Vec::with_capacity(usize::from(mip_count_u8));

    let mut w = half_w;
    let mut h = half_h;
    for idx in 0..scratch_count_u8 {
        let tex = render_device.create_texture(&TextureDescriptor {
            label: Some("vut_kawase_scratch_mip"),
            size: Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba8UnormSrgb,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        scratch_sizes.push(UVec2::new(w, h));
        scratch_views.push(tex.create_view(&TextureViewDescriptor::default()));

        if idx < mip_count_u8 {
            output_mip_views.push(output_img.texture.create_view(&TextureViewDescriptor {
                label: Some("vut_backdrop_mip_attachment"),
                base_mip_level: u32::from(idx),
                mip_level_count: Some(1),
                ..default()
            }));
        }

        w = (w >> 1).max(2);
        h = (h >> 1).max(2);
    }

    let pass0_ubo = create_kawase_ubo(render_device, src_size, 1.0, KawaseMode::Downsample)?;

    let make_step = |src_idx: usize, offset: f32, mode: KawaseMode, dst: KawaseDst| {
        let src_sz = *scratch_sizes.get(src_idx)?;
        let src_view = scratch_views.get(src_idx)?;
        let ubo = create_kawase_ubo(render_device, src_sz, offset, mode)?;
        let bind_group = render_device.create_bind_group(
            "vut_kawase_cached_step_bg",
            layout,
            &BindGroupEntries::sequential((src_view, sampler, ubo.as_entire_binding())),
        );
        Some(CachedKawaseStep { bind_group, dst })
    };

    let mut steps = Vec::with_capacity(usize::from(scratch_count_u8) + usize::from(mip_count_u8));
    // Downsample cascade: down[0] (W/2) -> down[1] (W/4) -> down[2] (W/8) -> down[3] (W/16)
    for i in 1..scratch_count_u8 {
        let offset = 1.2 + f32::from(i) * 0.25;
        steps.push(make_step(
            usize::from(i - 1),
            offset,
            KawaseMode::Downsample,
            KawaseDst::Scratch(usize::from(i)),
        )?);
    }
    // 8-tap Dual-Kawase tent upsample into each independent output mip level:
    //   mip 0 <- down[0] (crisp ~5 px frost)
    //   mip 1 <- down[2] (creamy ~18 px frosted acrylic)
    //   mip 2 <- down[3] (velvety ~34 px cloud diffusion)
    steps.push(make_step(
        0,
        0.95,
        KawaseMode::Upsample,
        KawaseDst::OutputMip(0),
    )?);
    for m in 1..mip_count_u8 {
        let src_idx = usize::from(m + 1).min(usize::from(scratch_count_u8) - 1);
        let tent_offset = 1.35 + f32::from(m) * 0.35;
        steps.push(make_step(
            src_idx,
            tent_offset,
            KawaseMode::Upsample,
            KawaseDst::OutputMip(usize::from(m)),
        )?);
    }

    Some(PerCameraKawaseCache {
        output_texture_id: output_img.texture.id(),
        src_size,
        half_size,
        mip_count,
        scratch_views,
        output_mip_views,
        pass0_ubo,
        pass0_bind_groups: Vec::with_capacity(MAX_VIEW_TARGET_PING_PONG),
        steps,
        last_blurred_gen: 0,
        frames_since_blur: u8::MAX,
    })
}

#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct BackdropBlurParams<'w> {
    state: Res<'w, ExtractedGlassState>,
    pipeline_res: Option<Res<'w, KawaseBlurPipeline>>,
    pipeline_cache: Res<'w, PipelineCache>,
    render_device: Res<'w, RenderDevice>,
    gpu_images: Res<'w, RenderAssets<GpuImage>>,
    caches: ResMut<'w, KawaseCameraCaches>,
}

fn draw_kawase_pass(
    ctx: &mut RenderContext<'_, '_>,
    pipeline: &RenderPipeline,
    bind_group: &BindGroup,
    dst_view: &TextureView,
) {
    let mut rp = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("vut_kawase_blur"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: dst_view,
            depth_slice: None,
            resolve_target: None,
            ops: Operations {
                load: LoadOp::Clear(default()),
                store: StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    rp.set_render_pipeline(pipeline);
    rp.set_bind_group(0, bind_group, &[]);
    rp.draw(0..3, 0..1);
}

fn resolve_view_backdrop_asset(
    state: &ExtractedGlassState,
    view_entity: Entity,
) -> Option<AssetId<Image>> {
    if let Some(id) = state
        .camera_targets
        .iter()
        .find_map(|&(e, id)| (e == view_entity).then_some(id))
    {
        Some(id)
    } else if state.camera_targets.is_empty() {
        state.fallback_backdrop
    } else {
        None
    }
}

fn ensure_camera_kawase_cache<'a>(
    caches: &'a mut KawaseCameraCaches,
    view_entity: Entity,
    output_img: &GpuImage,
    src_size: UVec2,
    pipe_res: &KawaseBlurPipeline,
    pipeline_cache: &PipelineCache,
    render_device: &RenderDevice,
) -> Option<&'a mut PerCameraKawaseCache> {
    let out_ext = output_img.texture.size();
    let half_size = UVec2::new(out_ext.width.max(2), out_ext.height.max(2));
    let mip_count = output_img.texture.mip_level_count().clamp(1, 3);

    let existing_pos = caches.per_view.iter().position(|(k, _)| *k == view_entity);
    let needs_rebuild = existing_pos
        .and_then(|idx| caches.per_view.get(idx))
        .is_none_or(|(_, c)| {
            c.output_texture_id != output_img.texture.id()
                || c.src_size != src_size
                || c.half_size != half_size
                || c.mip_count != mip_count
        });
    let cache_idx = if needs_rebuild {
        let layout = pipeline_cache.get_bind_group_layout(&pipe_res.layout);
        let fresh = build_camera_kawase_cache(
            render_device,
            &layout,
            &pipe_res.sampler,
            output_img,
            src_size,
        )?;
        if let Some(idx) = existing_pos
            && let Some((_, slot)) = caches.per_view.get_mut(idx)
        {
            *slot = fresh;
            idx
        } else {
            caches.per_view.push((view_entity, fresh));
            caches.per_view.len() - 1
        }
    } else {
        existing_pos?
    };

    caches.per_view.get_mut(cache_idx).map(|(_, cache)| cache)
}

fn ensure_pass0_bind_group(
    cache: &mut PerCameraKawaseCache,
    main_view: &TextureView,
    pipe_res: &KawaseBlurPipeline,
    pipeline_cache: &PipelineCache,
    render_device: &RenderDevice,
) -> usize {
    let main_view_id = main_view.id();
    if let Some(pos) = cache
        .pass0_bind_groups
        .iter()
        .position(|(id, _)| *id == main_view_id)
    {
        return pos;
    }
    let layout = pipeline_cache.get_bind_group_layout(&pipe_res.layout);
    let bg = render_device.create_bind_group(
        "vut_kawase_pass0_cached_bg",
        &layout,
        &BindGroupEntries::sequential((
            main_view,
            &pipe_res.sampler,
            cache.pass0_ubo.as_entire_binding(),
        )),
    );
    if cache.pass0_bind_groups.len() >= MAX_VIEW_TARGET_PING_PONG {
        cache.pass0_bind_groups.remove(0);
    }
    cache.pass0_bind_groups.push((main_view_id, bg));
    cache.pass0_bind_groups.len() - 1
}

pub(super) fn run_backdrop_blur_pass(
    view: ViewQuery<'_, '_, (Entity, &ViewTarget)>,
    mut p: BackdropBlurParams<'_>,
    mut ctx: RenderContext<'_, '_>,
) {
    if matches!(p.state.quality, GlassQuality::OpaqueFallback) {
        p.caches.per_view.clear();
        return;
    }
    if !p.state.has_active_glass {
        // Keep cached scratch mip textures & bind groups warm across transient hides/fades
        // (such as `HudAutoFade` or modal dismiss/reopen) to avoid GPU reallocation hitches.
        return;
    }
    let Some(pipe_res) = p.pipeline_res.as_deref() else {
        return;
    };
    let (view_entity, target) = view.into_inner();
    let Some(target_asset_id) = resolve_view_backdrop_asset(&p.state, view_entity) else {
        return;
    };

    if !p.state.camera_targets.is_empty() && p.caches.per_view.len() > p.state.camera_targets.len()
    {
        let targets = &p.state.camera_targets;
        p.caches
            .per_view
            .retain(|(k, _)| targets.iter().any(|&(e, _)| e == *k));
    }

    let src_ext = target.main_texture().size();
    if src_ext.width == 0 || src_ext.height == 0 {
        return;
    }
    let Some(output_img) = p.gpu_images.get(target_asset_id) else {
        return;
    };
    let Some(pipeline) = p
        .pipeline_cache
        .get_render_pipeline(pipe_res.pipeline_rgba8_srgb)
    else {
        return;
    };

    let src_size = UVec2::new(src_ext.width, src_ext.height);
    let Some(cache) = ensure_camera_kawase_cache(
        &mut p.caches,
        view_entity,
        output_img,
        src_size,
        pipe_res,
        &p.pipeline_cache,
        &p.render_device,
    ) else {
        return;
    };

    // Energy saver: when the 2D/3D backdrop and viewport dimensions are unchanged since this
    // camera's last blur (e.g. a UI-only state update over a static scene), reuse the cached
    // `output_img` mip pyramid directly with zero Dual-Kawase render passes!
    if !p.state.force_continuous
        && cache.last_blurred_gen == p.state.scene_generation
        && p.state.scene_generation != 0
    {
        cache.frames_since_blur = cache.frames_since_blur.saturating_add(1);
        return;
    }
    // Frame-interval throttle (`BackdropRefreshMode::Throttled`): always executes immediately on
    // initial/rebuilt caches (`last_blurred_gen == 0`), and defers intermediate updates without
    // latching `last_blurred_gen` so the final resting frame after motion stops is never stale.
    if p.state.min_interval_frames > 1
        && cache.last_blurred_gen != 0
        && cache.frames_since_blur < p.state.min_interval_frames.saturating_sub(1)
    {
        cache.frames_since_blur = cache.frames_since_blur.saturating_add(1);
        return;
    }
    cache.last_blurred_gen = p.state.scene_generation;
    cache.frames_since_blur = 0;

    let main_view = target.main_texture_view();
    let pass0_idx = ensure_pass0_bind_group(
        cache,
        main_view,
        pipe_res,
        &p.pipeline_cache,
        &p.render_device,
    );

    if let (Some((_, pass0_bg)), Some(scratch0)) = (
        cache.pass0_bind_groups.get(pass0_idx),
        cache.scratch_views.first(),
    ) {
        draw_kawase_pass(&mut ctx, pipeline, pass0_bg, scratch0);
    }

    for step in &cache.steps {
        let dst_view = match step.dst {
            KawaseDst::Scratch(i) => cache.scratch_views.get(i),
            KawaseDst::OutputMip(m) => cache.output_mip_views.get(m),
        };
        if let Some(view) = dst_view {
            draw_kawase_pass(&mut ctx, pipeline, &step.bind_group, view);
        }
    }
}
