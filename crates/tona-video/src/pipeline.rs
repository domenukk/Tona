//! 4-stage `gpu-compute` + `wgsl-tmpl` audio-reactive compute shader pipeline.

use std::{
    path::Path,
    sync::{Arc, Mutex, OnceLock, Weak},
};

use audio_engine::modules::video_out::{
    MAX_VISUAL_STEMS, StemVisualFeatures, VISUAL_SCOPE_SAMPLES, VISUAL_SHADER_PARAMS,
    VISUAL_SPECTRUM_BINS, VisualFrameUniforms,
};
use bytemuck::{Pod, Zeroable};
#[cfg(not(target_arch = "wasm32"))]
use gpu_compute::vulkan::Context;
use gpu_compute::{
    BackendKind, Binding, CommandStream, ComputeDevice, ComputeKernel, DeviceError, DeviceKindHint,
    KernelId, KernelSpec, ShaderType, TypedBuffer, wgpu::WgpuDevice,
};
use thiserror::Error;
use wgsl_tmpl::{KnownFragments, TargetDialect, Template, validate_source};

pub use crate::presets::{
    VideoPreset, VideoRenderConfig, VisualColorTheme, VisualMirrorMode, VisualScopeMode,
    VisualSpectrumMode, VisualTransitionMode,
};
use crate::shader;

/// Number of rows stored in the persistent GPU waterfall spectrogram ring buffer.
pub const WATERFALL_HISTORY_ROWS: usize = 256;

/// Total scalar `f32` elements in the GPU waterfall spectrogram buffer (`64 * 256`).
pub const WATERFALL_BUFFER_LEN: usize = VISUAL_SPECTRUM_BINS * WATERFALL_HISTORY_ROWS;

/// Default horizontal workgroup size for 2D frame compute passes.
pub const DEFAULT_WORKGROUP_SIZE_X: u32 = 16;

/// Default vertical workgroup size for 2D frame compute passes.
pub const DEFAULT_WORKGROUP_SIZE_Y: u32 = 16;

const LVP_ICD_PATH_DEBIAN: &str = "/usr/share/vulkan/icd.d/lvp_icd.x86_64-linux-gnu.json";
const LVP_ICD_PATH_GENERIC: &str = "/usr/share/vulkan/icd.d/lvp_icd.json";
const ENV_VIDEO_BACKEND: &str = "TONA_VIDEO_BACKEND";
const BACKEND_NAME_WGPU: &str = "wgpu";
const BACKEND_NAME_VULKAN: &str = "vulkan";
const USER_SCENE_HOOKS_FRAGMENT_NAME: &str = "user_scene_hooks";
const USER_SCENE_HOOKS_VALIDATE_PATH: &str = "include/user_scene_hooks.tmpl.wgsl";
const CUSTOM_USER_SCENE_VALIDATE_PATH: &str = "custom_user_scene.tmpl.wgsl";

const KERNEL_ID_BG: KernelId = KernelId::new("background_sdf_scene");
const KERNEL_ID_BG_SCENIC: KernelId = KernelId::new("background_scenic_odyssey");
const KERNEL_ID_BG_CUSTOM: KernelId = KernelId::new("custom_background_sdf_scene");
const KERNEL_ID_WATERFALL: KernelId = KernelId::new("waterfall_spectrogram");
const KERNEL_ID_SCOPE: KernelId = KernelId::new("oscilloscope_lissajous");
const KERNEL_ID_POST: KernelId = KernelId::new("post_bloom_tonemap_encode");

/// Errors produced by the GPU video rendering and export pipeline.
#[derive(Debug, Error)]
pub enum VideoError {
    /// Failed to initialize Vulkan / wgpu compute context or execute a compute pass.
    #[error("GPU compute device error: {0}")]
    Device(#[from] DeviceError),

    /// Failed to initialize the Vulkan context.
    #[cfg(not(target_arch = "wasm32"))]
    #[error("Vulkan initialization error: {0}")]
    Vulkan(#[from] gpu_compute::vulkan::Error),

    /// Invalid video resolution or frame rate configuration.
    #[error("invalid video configuration: {0}")]
    InvalidConfig(String),

    /// Structural or frontmatter validation error in a `.tmpl.wgsl` template.
    #[error("wgsl-tmpl shader template validation failed: {0}")]
    TemplateValidation(String),

    /// Reflected shader binding layout did not match [`GpuVisualUniforms`].
    #[error("shader binding layout mismatch on kernel '{kernel}': {details}")]
    LayoutMismatch {
        /// Kernel identifier where layout validation failed.
        kernel: &'static str,
        /// Detailed reflected vs host layout description.
        details: String,
    },

    /// Standard I/O error while writing video container or frame files.
    #[error("video I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// YUV4MPEG2 (`.y4m`) container encoding error.
    #[error("Y4M encoding error: {0}")]
    Y4m(#[from] y4m::Error),

    /// GIF encoding error.
    #[error("GIF encoding error: {0}")]
    Gif(#[from] gif::EncodingError),

    /// PNG encoding error.
    #[error("PNG encoding error: {0}")]
    Png(#[from] png::EncodingError),

    /// MP4 container muxing error.
    #[error("MP4 muxing error: {0}")]
    Mp4(#[from] mp4::Error),
}

/// GPU-side mirror of [`StemVisualFeatures`] with derived [`ShaderType`] reflection metadata.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, ShaderType)]
pub struct GpuStemFeatures {
    /// Short-window RMS amplitude.
    pub rms: f32,
    /// Instantaneous sample peak.
    pub peak: f32,
    /// Attack/release smoothed amplitude envelope.
    pub envelope: f32,
    /// Positive frame-to-frame onset energy delta.
    pub spectral_flux: f32,
    /// Normalized zero-crossing / high-band brightness.
    pub spectral_centroid_norm: f32,
    /// Sub-bass band energy (`20..120 Hz`).
    pub sub_energy: f32,
    /// Midrange band energy (`120..2500 Hz`).
    pub mid_energy: f32,
    /// High-frequency air/transient band energy (`2500..20000 Hz`).
    pub high_energy: f32,
}

/// GPU-side mirror of [`VisualFrameUniforms`] with 16-byte `vec4` array packing for WGSL `var<uniform>`.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, ShaderType)]
pub struct GpuVisualUniforms {
    /// Song transport time in seconds.
    pub time_seconds: f32,
    /// Song beat position (quarter-note beats from start).
    pub beat_position: f32,
    /// Current transport tempo in BPM.
    pub bpm: f32,
    /// Monotonically increasing 0-based video frame index.
    pub frame_index: u32,
    /// Target video resolution `[width, height]` in pixels.
    pub resolution: [u32; 2],
    /// Target video frame rate in frames per second.
    pub fps: f32,
    /// Color palette / preset selector.
    pub palette_id: u32,
    /// Master stereo RMS `[left, right]`.
    pub master_rms: [f32; 2],
    /// Master stereo instantaneous peak `[left, right]`.
    pub master_peak: [f32; 2],
    /// Stereo phase correlation in `[-1.0, 1.0]`.
    pub stereo_correlation: f32,
    /// Master spectral centroid in Hz.
    pub spectral_centroid_hz: f32,
    /// Master half-wave rectified spectral flux.
    pub spectral_flux: f32,
    /// Beat/transient gate signal (`0.0..=1.0`).
    pub transient_gate: f32,
    /// 20 modulatable shader parameters packed as 5 `vec4<f32>` elements.
    pub shader_params: [[f32; 4]; VISUAL_SHADER_PARAMS / 4],
    /// Per-stem extracted visual features.
    pub stems: [GpuStemFeatures; MAX_VISUAL_STEMS],
    /// 64 log-spaced spectrum bins packed as 16 `vec4<f32>` elements.
    pub spectrum_bins: [[f32; 4]; VISUAL_SPECTRUM_BINS / 4],
    /// 256 stereo `[L, R]` waveform samples packed as 128 `vec4<f32>` elements.
    pub scope_xy_packed: [[f32; 4]; VISUAL_SCOPE_SAMPLES / 2],
}

const _: () = assert!(size_of::<GpuStemFeatures>() == size_of::<StemVisualFeatures>());
const _: () = assert!(size_of::<GpuVisualUniforms>() == size_of::<VisualFrameUniforms>());
const _: () = assert!(align_of::<GpuVisualUniforms>() == 16);

impl GpuVisualUniforms {
    /// Converts an engine [`VisualFrameUniforms`] snapshot into a [`GpuVisualUniforms`] block
    /// and stamps the active canvas resolution, frame rate, preset ID, and frame index.
    #[must_use]
    pub fn from_engine_uniforms(
        src: &VisualFrameUniforms,
        width: u32,
        height: u32,
        fps: f32,
        preset_id: u32,
    ) -> Self {
        let mut gpu: Self = bytemuck::cast(*src);
        gpu.resolution = [width, height];
        gpu.fps = fps;
        gpu.palette_id = preset_id;
        gpu
    }
}

/// Host-accessible rendered video frame containing both `RGBA8` and planar `YUV420p` (`BT.709`) planes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderedVideoFrame {
    /// Monotonic frame index from [`VisualFrameUniforms::frame_index`].
    pub frame_index: u64,
    /// Frame width in pixels.
    pub width: u32,
    /// Frame height in pixels.
    pub height: u32,
    /// Packed `RGBA8` pixels (`width * height * 4` bytes).
    pub rgba8: Vec<u8>,
    /// Planar BT.709 Luma (`Y`) plane (`width * height` bytes).
    pub yuv420_y: Vec<u8>,
    /// Planar BT.709 Chroma Blue (`U` / `Cb`) plane (`(width / 2) * (height / 2)` bytes).
    pub yuv420_u: Vec<u8>,
    /// Planar BT.709 Chroma Red (`V` / `Cr`) plane (`(width / 2) * (height / 2)` bytes).
    pub yuv420_v: Vec<u8>,
}

impl RenderedVideoFrame {
    /// Pre-allocates an empty frame container for `width x height`.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        let pixels = (width as usize) * (height as usize);
        let chroma_pixels = ((width as usize) / 2) * ((height as usize) / 2);
        Self {
            frame_index: 0,
            width,
            height,
            rgba8: vec![0u8; pixels * 4],
            yuv420_y: vec![16u8; pixels],
            yuv420_u: vec![128u8; chroma_pixels],
            yuv420_v: vec![128u8; chroma_pixels],
        }
    }
}

/// GPU compute shader video renderer backed by [`gpu_compute`] (`Vulkan` and cross-OS `wgpu`).
#[derive(Debug)]
pub struct GpuVideoRenderer {
    config: VideoRenderConfig,
    device: Arc<dyn ComputeDevice>,
    stream: CommandStream,
    bg_kernel: Arc<dyn ComputeKernel>,
    scenic_bg_kernel: Arc<dyn ComputeKernel>,
    default_custom_bg_kernel: Arc<dyn ComputeKernel>,
    custom_bg_kernel: Option<Arc<dyn ComputeKernel>>,
    has_user_custom_scene: bool,
    waterfall_kernel: Arc<dyn ComputeKernel>,
    scope_kernel: Arc<dyn ComputeKernel>,
    post_kernel: Arc<dyn ComputeKernel>,
    uniform_buf: TypedBuffer<GpuVisualUniforms>,
    uniform_buf_blend: TypedBuffer<GpuVisualUniforms>,
    hdr_canvas_buf: TypedBuffer<[f32; 4]>,
    waterfall_history_buf: TypedBuffer<f32>,
    rgba_out_buf: TypedBuffer<u32>,
    yuv_y_out_buf: TypedBuffer<u32>,
    yuv_u_out_buf: TypedBuffer<u32>,
    yuv_v_out_buf: TypedBuffer<u32>,
    staging_rgba: [Vec<u32>; 2],
    staging_y: [Vec<u32>; 2],
    staging_u: [Vec<u32>; 2],
    staging_v: [Vec<u32>; 2],
    staging_cursor: usize,
}

#[derive(Clone)]
struct CompiledKernels {
    bg: Arc<dyn ComputeKernel>,
    scenic_bg: Arc<dyn ComputeKernel>,
    default_custom_bg: Arc<dyn ComputeKernel>,
    waterfall: Arc<dyn ComputeKernel>,
    scope: Arc<dyn ComputeKernel>,
    post: Arc<dyn ComputeKernel>,
}

static DEFAULT_VULKAN_DEVICE: OnceLock<Arc<dyn ComputeDevice>> = OnceLock::new();
static DEFAULT_WGPU_DEVICE: OnceLock<Arc<dyn ComputeDevice>> = OnceLock::new();
static VIDEO_KERNELS: Mutex<Vec<(Weak<dyn ComputeDevice>, CompiledKernels)>> =
    Mutex::new(Vec::new());

impl GpuVideoRenderer {
    /// Creates a new [`GpuVideoRenderer`] by initializing (or reusing) the preferred GPU compute
    /// backend (`Vulkan` or cross-OS `wgpu` for Metal / DX12 / Vulkan / WebGPU), compiling all
    /// `.tmpl.wgsl` kernels once per process, validating [`GpuVisualUniforms`] reflection layout,
    /// and pre-allocating persistent GPU buffers.
    ///
    /// Set `TONA_VIDEO_BACKEND=wgpu` or `TONA_VIDEO_BACKEND=vulkan` to select a specific backend,
    /// or use [`Self::new_with_backend`], [`Self::new_vulkan`], or [`Self::new_wgpu`].
    ///
    /// # Errors
    ///
    /// Returns [`VideoError`] if device initialization, shader compilation, layout verification,
    /// or buffer allocation fails.
    pub fn new(config: VideoRenderConfig) -> Result<Self, VideoError> {
        match std::env::var(ENV_VIDEO_BACKEND) {
            Ok(pref) => {
                let trimmed = pref.trim();
                if trimmed.eq_ignore_ascii_case(BACKEND_NAME_WGPU) {
                    return Self::new_wgpu(config);
                }
                if trimmed.eq_ignore_ascii_case(BACKEND_NAME_VULKAN) {
                    return Self::new_vulkan(config);
                }
                if !trimmed.is_empty() {
                    return Err(VideoError::InvalidConfig(format!(
                        "unsupported {ENV_VIDEO_BACKEND} value '{trimmed}' (expected '{BACKEND_NAME_VULKAN}' or '{BACKEND_NAME_WGPU}')"
                    )));
                }
            }
            Err(std::env::VarError::NotPresent) => {}
            Err(std::env::VarError::NotUnicode(raw)) => {
                return Err(VideoError::InvalidConfig(format!(
                    "non-UTF-8 {ENV_VIDEO_BACKEND} value: {}",
                    raw.display()
                )));
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        match Self::get_or_init_vulkan_pipelines() {
            Ok((device, kernels)) => {
                return Self::with_compiled_kernels(device, kernels, config);
            }
            Err(vulkan_err) => {
                audio_engine::logging::debug!(
                    "Vulkan compute pipeline unavailable ({vulkan_err}); falling back to wgpu backend"
                );
            }
        }
        Self::new_wgpu(config)
    }

    /// Creates a [`GpuVideoRenderer`] using the requested [`BackendKind`] (`BackendKind::Vulkan`
    /// or `BackendKind::Wgpu`).
    ///
    /// # Errors
    ///
    /// Returns [`VideoError`] if the requested backend cannot be initialized or kernel compilation fails.
    pub fn new_with_backend(
        config: VideoRenderConfig,
        backend: BackendKind,
    ) -> Result<Self, VideoError> {
        match backend {
            BackendKind::Vulkan => Self::new_vulkan(config),
            BackendKind::Wgpu => Self::new_wgpu(config),
        }
    }

    /// Creates a [`GpuVideoRenderer`] explicitly backed by the native `gpu_compute::vulkan::Context`
    /// backend (`TargetDialect::Vulkan`).
    ///
    /// # Errors
    ///
    /// Returns [`VideoError`] if Vulkan initialization, shader compilation, or buffer allocation fails.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new_vulkan(config: VideoRenderConfig) -> Result<Self, VideoError> {
        let (device, kernels) = Self::get_or_init_vulkan_pipelines()?;
        Self::with_compiled_kernels(device, kernels, config)
    }

    /// Creates a [`GpuVideoRenderer`] explicitly backed by the native `gpu_compute::vulkan::Context`
    /// backend (`TargetDialect::Vulkan`), returning [`DeviceError::BackendUnavailable`] on `wasm32`.
    ///
    /// # Errors
    ///
    /// Always returns [`VideoError::Device`] on `wasm32`.
    #[cfg(target_arch = "wasm32")]
    pub fn new_vulkan(_config: VideoRenderConfig) -> Result<Self, VideoError> {
        Err(VideoError::Device(DeviceError::BackendUnavailable(
            BACKEND_NAME_VULKAN.to_owned(),
        )))
    }

    /// Creates a [`GpuVideoRenderer`] explicitly backed by the cross-platform `gpu_compute::wgpu::WgpuDevice`
    /// backend (`TargetDialect::WebGpu` — Metal on macOS/iOS, DX12/Vulkan on Windows, Vulkan/GL on
    /// Linux/Android, WebGPU on `wasm32`).
    ///
    /// # Errors
    ///
    /// Returns [`VideoError`] if `wgpu` adapter/device creation, shader compilation, or buffer allocation fails.
    pub fn new_wgpu(config: VideoRenderConfig) -> Result<Self, VideoError> {
        let (device, kernels) = Self::get_or_init_wgpu_pipelines()?;
        Self::with_compiled_kernels(device, kernels, config)
    }

    /// Creates a [`GpuVideoRenderer`] with a custom user-supplied `.tmpl.wgsl` or WGSL compute shader
    /// for Pass 1 (`#custom`, preset ID `18`), while keeping all 18 built-in presets (`0..=17`, SPEC §19.1),
    /// Pass 2 (Spectrum), Pass 3 (Oscilloscope), and Pass 4 (HDR Kawase Bloom, Color Theme, ACES
    /// Tonemapping, and `RGBA8`/`YUV420p` encoding) kernels available for seamless inter-scene morphing.
    ///
    /// # Errors
    ///
    /// Returns [`VideoError`] if custom shader validation/compilation fails or its uniform binding layout
    /// does not match [`GpuVisualUniforms`].
    pub fn with_custom_scene_wgsl(
        mut config: VideoRenderConfig,
        custom_bg_wgsl: &str,
    ) -> Result<Self, VideoError> {
        if config.preset == VideoPreset::CyberpunkSpectrum {
            config.preset = VideoPreset::CustomShader;
        }
        let mut renderer = Self::new(config)?;
        renderer.set_custom_scene_wgsl(custom_bg_wgsl)?;
        Ok(renderer)
    }

    /// Compiles and attaches a [`wgsl_tmpl::Template`] as the Pass 1 [`VideoPreset::CustomShader`]
    /// (`16`, `#custom`) compute kernel, expanding directives (`//!include`, `//!if`, `{{PARAM}}`)
    /// and dialect transforms (`TargetDialect::Vulkan` vs `TargetDialect::WebGpu`) for the active
    /// [`ComputeDevice`].
    ///
    /// # Errors
    ///
    /// Returns [`VideoError`] if kernel compilation fails or the reflected uniform binding layout
    /// does not match [`GpuVisualUniforms`].
    pub fn set_custom_scene_template(&mut self, template: &Template) -> Result<(), VideoError> {
        let custom_bg = self
            .device
            .compile_template(KERNEL_ID_BG_CUSTOM, template)?;
        Self::verify_uniform_binding_layout(custom_bg.as_ref())?;
        self.custom_bg_kernel = Some(custom_bg);
        self.has_user_custom_scene = true;
        Ok(())
    }

    /// Resets the custom user scene kernel back to the default `custom_user_scene.tmpl.wgsl` kernel.
    pub fn reset_custom_scene(&mut self) {
        self.custom_bg_kernel = Some(Arc::clone(&self.default_custom_bg_kernel));
        self.has_user_custom_scene = false;
    }

    /// Validates a `user_scene_hooks.tmpl.wgsl` include fragment using [`wgsl_tmpl::validate_source`],
    /// splices it into [`shader::custom_user_scene::Params`] via `.include("user_scene_hooks", ...)`,
    /// and compiles it for the active device's [`TargetDialect`].
    ///
    /// # Errors
    ///
    /// Returns [`VideoError`] if `wgsl-tmpl` fragment validation, shader compilation, or reflection
    /// layout verification fails.
    pub fn set_custom_scene_hooks(
        &mut self,
        hooks_fragment_tmpl: &str,
        has_custom_2d: bool,
        has_custom_sdf: bool,
    ) -> Result<(), VideoError> {
        validate_source(
            USER_SCENE_HOOKS_VALIDATE_PATH,
            hooks_fragment_tmpl,
            &KnownFragments::new(),
        )
        .map_err(|err| VideoError::TemplateValidation(err.to_string()))?;

        let tmpl = shader::custom_user_scene::Params::builder()
            .workgroup_size_x(DEFAULT_WORKGROUP_SIZE_X)
            .workgroup_size_y(DEFAULT_WORKGROUP_SIZE_Y)
            .has_custom_2d(has_custom_2d)
            .has_custom_sdf(has_custom_sdf)
            .build()
            .template()
            .include(
                USER_SCENE_HOOKS_FRAGMENT_NAME,
                hooks_fragment_tmpl.to_owned(),
            );
        self.set_custom_scene_template(&tmpl)
    }

    /// Compiles and attaches a custom `.tmpl.wgsl` template or expanded WGSL compute kernel for
    /// [`VideoPreset::CustomShader`] (`16`, `#custom`) while preserving the built-in Pass 1A/1B
    /// kernels (`0..=15`) so scripts can morph seamlessly between any built-in preset and `#custom`.
    ///
    /// When `custom_bg_wgsl` contains a `/*! --- ... --- */` `wgsl-tmpl` frontmatter header, it is
    /// validated via [`wgsl_tmpl::validate_source`] before compilation, and expanded through
    /// [`KernelSpec::from_template`] for the active backend's [`TargetDialect`] (`Vulkan` or `WebGpu`).
    ///
    /// # Errors
    ///
    /// Returns [`VideoError`] if template validation, shader compilation, or [`GpuVisualUniforms`]
    /// reflection verification fails.
    pub fn set_custom_scene_wgsl(&mut self, custom_bg_wgsl: &str) -> Result<(), VideoError> {
        if custom_bg_wgsl.trim_start().starts_with("/*!") {
            let known = KnownFragments::parse(shader::FRAGMENTS.iter().copied())
                .map_err(|err| VideoError::TemplateValidation(err.to_string()))?;
            validate_source(CUSTOM_USER_SCENE_VALIDATE_PATH, custom_bg_wgsl, &known)
                .map_err(|err| VideoError::TemplateValidation(err.to_string()))?;
            let tmpl = Template::new(custom_bg_wgsl.to_owned())
                .include_all(shader::FRAGMENTS.iter().copied());
            return self.set_custom_scene_template(&tmpl);
        }
        let spec = KernelSpec::new(KERNEL_ID_BG_CUSTOM, custom_bg_wgsl);
        let custom_bg = self.device.compile(&spec)?;
        Self::verify_uniform_binding_layout(custom_bg.as_ref())?;
        self.custom_bg_kernel = Some(custom_bg);
        self.has_user_custom_scene = true;
        Ok(())
    }

    /// Creates a [`GpuVideoRenderer`] over an existing [`ComputeDevice`].
    ///
    /// # Errors
    ///
    /// Returns [`VideoError`] if configuration validation, shader compilation, or buffer allocation fails.
    pub fn with_device(
        device: Arc<dyn ComputeDevice>,
        config: VideoRenderConfig,
    ) -> Result<Self, VideoError> {
        let kernels = Self::get_or_compile_kernels(&device)?;
        Self::with_compiled_kernels(device, kernels, config)
    }

    fn get_or_compile_kernels(
        device: &Arc<dyn ComputeDevice>,
    ) -> Result<CompiledKernels, VideoError> {
        {
            let mut entries = VIDEO_KERNELS.lock().map_err(|err| {
                VideoError::Device(DeviceError::Backend {
                    message: format!("video kernel cache lock poisoned: {err}"),
                })
            })?;
            entries.retain(|(weak, _)| weak.strong_count() > 0);
            for (weak, kernels) in entries.iter() {
                if let Some(live) = weak.upgrade()
                    && Arc::ptr_eq(&live, device)
                {
                    return Ok(kernels.clone());
                }
            }
        }
        let compiled = Self::compile_and_verify_kernels(device)?;
        let mut entries = VIDEO_KERNELS.lock().map_err(|err| {
            VideoError::Device(DeviceError::Backend {
                message: format!("video kernel cache lock poisoned: {err}"),
            })
        })?;
        for (weak, kernels) in entries.iter() {
            if let Some(live) = weak.upgrade()
                && Arc::ptr_eq(&live, device)
            {
                return Ok(kernels.clone());
            }
        }
        entries.push((Arc::downgrade(device), compiled.clone()));
        drop(entries);
        Ok(compiled)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn get_or_init_vulkan_pipelines()
    -> Result<(Arc<dyn ComputeDevice>, CompiledKernels), VideoError> {
        if let Some(device) = DEFAULT_VULKAN_DEVICE.get() {
            let kernels = Self::get_or_compile_kernels(device)?;
            return Ok((Arc::clone(device), kernels));
        }
        let context = Self::init_vulkan_context()?;
        let device: Arc<dyn ComputeDevice> = Arc::new(context);
        let kernels = Self::get_or_compile_kernels(&device)?;
        let shared = DEFAULT_VULKAN_DEVICE.get_or_init(|| Arc::clone(&device));
        if Arc::ptr_eq(shared, &device) {
            Ok((device, kernels))
        } else {
            let shared_kernels = Self::get_or_compile_kernels(shared)?;
            Ok((Arc::clone(shared), shared_kernels))
        }
    }

    fn get_or_init_wgpu_pipelines() -> Result<(Arc<dyn ComputeDevice>, CompiledKernels), VideoError>
    {
        if let Some(device) = DEFAULT_WGPU_DEVICE.get() {
            let kernels = Self::get_or_compile_kernels(device)?;
            return Ok((Arc::clone(device), kernels));
        }
        let wgpu_device = Self::init_wgpu_device()?;
        let device: Arc<dyn ComputeDevice> = Arc::new(wgpu_device);
        let kernels = Self::get_or_compile_kernels(&device)?;
        let shared = DEFAULT_WGPU_DEVICE.get_or_init(|| Arc::clone(&device));
        if Arc::ptr_eq(shared, &device) {
            Ok((device, kernels))
        } else {
            let shared_kernels = Self::get_or_compile_kernels(shared)?;
            Ok((Arc::clone(shared), shared_kernels))
        }
    }

    fn compile_and_verify_kernels(
        device: &Arc<dyn ComputeDevice>,
    ) -> Result<CompiledKernels, VideoError> {
        const BUILTIN_KERNEL_COUNT: usize = 6;
        let bg_tmpl = shader::background_sdf_scene::Params::builder()
            .workgroup_size_x(DEFAULT_WORKGROUP_SIZE_X)
            .workgroup_size_y(DEFAULT_WORKGROUP_SIZE_Y)
            .build()
            .template();
        let scenic_tmpl = shader::background_scenic_odyssey::Params::builder()
            .workgroup_size_x(DEFAULT_WORKGROUP_SIZE_X)
            .workgroup_size_y(DEFAULT_WORKGROUP_SIZE_Y)
            .build()
            .template();
        let default_custom_tmpl = shader::custom_user_scene::Params::builder()
            .workgroup_size_x(DEFAULT_WORKGROUP_SIZE_X)
            .workgroup_size_y(DEFAULT_WORKGROUP_SIZE_Y)
            .has_custom_2d(false)
            .has_custom_sdf(false)
            .build()
            .template();
        let wf_tmpl = shader::waterfall_spectrogram::Params::builder()
            .workgroup_size_x(DEFAULT_WORKGROUP_SIZE_X)
            .workgroup_size_y(DEFAULT_WORKGROUP_SIZE_Y)
            .build()
            .template();
        let scope_tmpl = shader::oscilloscope_lissajous::Params::builder()
            .workgroup_size_x(DEFAULT_WORKGROUP_SIZE_X)
            .workgroup_size_y(DEFAULT_WORKGROUP_SIZE_Y)
            .build()
            .template();
        let post_tmpl = shader::post_bloom_tonemap_encode::Params::builder()
            .workgroup_size_x(DEFAULT_WORKGROUP_SIZE_X)
            .workgroup_size_y(DEFAULT_WORKGROUP_SIZE_Y)
            .build()
            .template();

        let specs = [
            KernelSpec::from_template(KERNEL_ID_BG, &bg_tmpl),
            KernelSpec::from_template(KERNEL_ID_BG_SCENIC, &scenic_tmpl),
            KernelSpec::from_template(KERNEL_ID_BG_CUSTOM, &default_custom_tmpl),
            KernelSpec::from_template(KERNEL_ID_WATERFALL, &wf_tmpl),
            KernelSpec::from_template(KERNEL_ID_SCOPE, &scope_tmpl),
            KernelSpec::from_template(KERNEL_ID_POST, &post_tmpl),
        ];
        let compiled: Vec<Arc<dyn ComputeKernel>> = specs
            .iter()
            .map(|spec| device.compile(spec))
            .collect::<Result<Vec<_>, _>>()?;
        for kernel in &compiled {
            Self::verify_uniform_binding_layout(kernel.as_ref())?;
        }
        let [bg, scenic_bg, default_custom_bg, waterfall, scope, post]: [Arc<dyn ComputeKernel>;
            BUILTIN_KERNEL_COUNT] =
            compiled
                .try_into()
                .map_err(|returned: Vec<_>| DeviceError::Backend {
                    message: format!(
                        "kernel compilation returned {} kernels, expected {BUILTIN_KERNEL_COUNT}",
                        returned.len()
                    ),
                })?;
        Ok(CompiledKernels {
            bg,
            scenic_bg,
            default_custom_bg,
            waterfall,
            scope,
            post,
        })
    }

    fn with_compiled_kernels(
        device: Arc<dyn ComputeDevice>,
        kernels: CompiledKernels,
        config: VideoRenderConfig,
    ) -> Result<Self, VideoError> {
        config.validate()?;

        let pixels = (config.width as usize) * (config.height as usize);
        let chroma_pixels = ((config.width as usize) / 2) * ((config.height as usize) / 2);

        let uniform_buf = TypedBuffer::uniform_from(&device, &[GpuVisualUniforms::zeroed()])?;
        let uniform_buf_blend = TypedBuffer::uniform_from(&device, &[GpuVisualUniforms::zeroed()])?;
        let hdr_canvas_buf = TypedBuffer::<[f32; 4]>::storage_with(&device, pixels, |slice| {
            slice.fill([0.0, 0.0, 0.0, 1.0]);
        })?;
        let waterfall_history_buf =
            TypedBuffer::<f32>::storage_with(&device, WATERFALL_BUFFER_LEN, |slice| {
                slice.fill(0.0);
            })?;
        let rgba_out_buf = TypedBuffer::<u32>::storage(&device, pixels)?;
        let yuv_y_out_buf = TypedBuffer::<u32>::storage(&device, pixels)?;
        let yuv_u_out_buf = TypedBuffer::<u32>::storage(&device, chroma_pixels)?;
        let yuv_v_out_buf = TypedBuffer::<u32>::storage(&device, chroma_pixels)?;

        debug_assert_eq!(uniform_buf.len(), 1);
        debug_assert_eq!(uniform_buf_blend.len(), 1);

        let stream = CommandStream::new(Arc::clone(&device));

        Ok(Self {
            config,
            device,
            stream,
            bg_kernel: kernels.bg,
            scenic_bg_kernel: kernels.scenic_bg,
            default_custom_bg_kernel: Arc::clone(&kernels.default_custom_bg),
            custom_bg_kernel: Some(kernels.default_custom_bg),
            has_user_custom_scene: false,
            waterfall_kernel: kernels.waterfall,
            scope_kernel: kernels.scope,
            post_kernel: kernels.post,
            uniform_buf,
            uniform_buf_blend,
            hdr_canvas_buf,
            waterfall_history_buf,
            rgba_out_buf,
            yuv_y_out_buf,
            yuv_u_out_buf,
            yuv_v_out_buf,
            staging_rgba: [vec![0u32; pixels], vec![0u32; pixels]],
            staging_y: [vec![16u32; pixels], vec![16u32; pixels]],
            staging_u: [vec![128u32; chroma_pixels], vec![128u32; chroma_pixels]],
            staging_v: [vec![128u32; chroma_pixels], vec![128u32; chroma_pixels]],
            staging_cursor: 0,
        })
    }

    fn ensure_headless_vulkan_icd() {
        if std::env::var_os("VK_DRIVER_FILES").is_none()
            && std::env::var_os("VK_ICD_FILENAMES").is_none()
        {
            for candidate in [LVP_ICD_PATH_DEBIAN, LVP_ICD_PATH_GENERIC] {
                if Path::new(candidate).exists() {
                    // SAFETY: Setting VK_DRIVER_FILES to a static valid path when unset prior to Vulkan loader init.
                    unsafe {
                        std::env::set_var("VK_DRIVER_FILES", candidate);
                    }
                    break;
                }
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn init_vulkan_context() -> Result<Context, VideoError> {
        Self::ensure_headless_vulkan_icd();
        Ok(Context::new()?)
    }

    fn init_wgpu_device() -> Result<WgpuDevice, VideoError> {
        Self::ensure_headless_vulkan_icd();
        #[cfg(not(target_arch = "wasm32"))]
        {
            Ok(WgpuDevice::new()?)
        }
        #[cfg(target_arch = "wasm32")]
        {
            Err(VideoError::Device(DeviceError::BackendUnavailable(
                BACKEND_NAME_WGPU.to_owned(),
            )))
        }
    }

    fn verify_uniform_binding_layout(kernel: &dyn ComputeKernel) -> Result<(), VideoError> {
        let Some(first_binding) = kernel.bindings().first() else {
            return Err(VideoError::LayoutMismatch {
                kernel: kernel.id().as_str(),
                details: "kernel has no binding 0".to_owned(),
            });
        };
        if let Some(reflected_ty) = &first_binding.ty
            && !reflected_ty.matches(&GpuVisualUniforms::LAYOUT)
        {
            return Err(VideoError::LayoutMismatch {
                kernel: kernel.id().as_str(),
                details: format!(
                    "shader expected {}, host provided {}",
                    reflected_ty.describe_fields(),
                    GpuVisualUniforms::LAYOUT.describe_fields()
                ),
            });
        }
        Ok(())
    }

    /// Returns the active [`VideoRenderConfig`].
    #[must_use]
    pub const fn config(&self) -> VideoRenderConfig {
        self.config
    }

    /// Switches the active [`VideoPreset`] without reallocating GPU buffers.
    pub const fn set_preset(&mut self, preset: VideoPreset) {
        self.config.preset = preset;
    }

    /// Returns the underlying [`ComputeDevice`].
    #[must_use]
    pub fn device(&self) -> &Arc<dyn ComputeDevice> {
        &self.device
    }

    /// Returns the active GPU backend kind ([`BackendKind::Vulkan`] or [`BackendKind::Wgpu`]).
    #[must_use]
    pub fn backend_kind(&self) -> BackendKind {
        self.device.backend_kind()
    }

    /// Returns the active WGSL target dialect ([`TargetDialect::Vulkan`] or [`TargetDialect::WebGpu`]).
    #[must_use]
    pub fn dialect(&self) -> TargetDialect {
        self.device.target_dialect()
    }

    /// Returns `true` when the active compute device is a CPU software rasterizer or software
    /// Vulkan ICD (such as Mesa Lavapipe / `llvmpipe` or `DeviceKindHint::Cpu`).
    #[must_use]
    pub fn is_software_rasterizer(&self) -> bool {
        if self.device.caps().kind_hint == DeviceKindHint::Cpu {
            return true;
        }
        let lower_name = self.device.name().to_ascii_lowercase();
        lower_name.contains("llvmpipe")
            || lower_name.contains("lavapipe")
            || lower_name.contains("swiftshader")
            || lower_name.contains("softpipe")
    }

    #[inline]
    fn select_bg_kernel<'a>(
        bg_kernel: &'a dyn ComputeKernel,
        scenic_bg_kernel: &'a dyn ComputeKernel,
        custom_bg_kernel: Option<&'a dyn ComputeKernel>,
        preset: VideoPreset,
    ) -> &'a dyn ComputeKernel {
        if preset == VideoPreset::CustomShader {
            custom_bg_kernel.unwrap_or(bg_kernel)
        } else if preset.preset_id() < 8 {
            bg_kernel
        } else {
            scenic_bg_kernel
        }
    }

    fn dispatch_passes(&mut self, uniforms: &VisualFrameUniforms) -> Result<usize, VideoError> {
        let base_preset = if self.config.preset == VideoPreset::CyberpunkSpectrum {
            if uniforms.palette_id == 0 && self.has_user_custom_scene {
                VideoPreset::CustomShader
            } else {
                VideoPreset::from_id(uniforms.palette_id)
            }
        } else if self.config.preset == VideoPreset::CustomShader && uniforms.palette_id != 0 {
            VideoPreset::from_id(uniforms.palette_id)
        } else {
            self.config.preset
        };
        let raw_target = uniforms.shader_params[17];
        let raw_mix = uniforms.shader_params[18].clamp(0.0, 1.0);
        let target_preset_opt = if raw_target >= 0.0 {
            Some(VideoPreset::from_id(raw_target.round() as u32))
        } else {
            None
        };
        let active_preset = match target_preset_opt {
            Some(tgt) if raw_mix >= 0.999 => tgt,
            _ => base_preset,
        };
        let morph_target_opt = target_preset_opt
            .filter(|&tgt| tgt != active_preset && raw_mix > 0.001 && raw_mix < 0.999);

        let mut gpu_uniforms_a = GpuVisualUniforms::from_engine_uniforms(
            uniforms,
            self.config.width,
            self.config.height,
            self.config.fps,
            active_preset.preset_id(),
        );
        if let Some(target_preset) = morph_target_opt {
            // Negative `shader_params[4][2]` signals Pass 1A (outgoing scene domain warp)
            gpu_uniforms_a.shader_params[4][1] = target_preset.preset_id() as f32;
            gpu_uniforms_a.shader_params[4][2] = -raw_mix;
            gpu_uniforms_a.shader_params[4][0] =
                (gpu_uniforms_a.shader_params[4][0] + 0.35 * raw_mix).clamp(0.0, 1.0);

            let mut gpu_uniforms_b = GpuVisualUniforms::from_engine_uniforms(
                uniforms,
                self.config.width,
                self.config.height,
                self.config.fps,
                target_preset.preset_id(),
            );
            // Positive `shader_params[4][2]` signals Pass 1B (incoming scene domain warp + HDR composite)
            gpu_uniforms_b.shader_params[4][1] = active_preset.preset_id() as f32;
            gpu_uniforms_b.shader_params[4][2] = raw_mix;
            gpu_uniforms_b.shader_params[4][0] =
                (gpu_uniforms_b.shader_params[4][0] + 0.35 * (1.0 - raw_mix)).clamp(0.0, 1.0);
            self.uniform_buf_blend.write(&[gpu_uniforms_b])?;
        } else {
            gpu_uniforms_a.shader_params[4][2] = 0.0;
        }

        self.uniform_buf.write(&[gpu_uniforms_a])?;

        let grid = self.bg_kernel.grid(self.config.width, self.config.height);
        self.stream.reset()?;

        // Pass 1A: Primary / Outgoing Background Scene
        let pass1_bindings_a: [&dyn Binding; 2] = [&self.uniform_buf, &self.hdr_canvas_buf];
        let kernel_a = Self::select_bg_kernel(
            self.bg_kernel.as_ref(),
            self.scenic_bg_kernel.as_ref(),
            self.custom_bg_kernel.as_deref(),
            active_preset,
        );
        self.stream.dispatch(kernel_a, grid, &pass1_bindings_a)?;
        self.stream.barrier_compute()?;

        // Pass 1B: Optional Incoming Scene Morph & Spatial HDR Composite
        if let Some(target_preset) = morph_target_opt {
            let pass1_bindings_b: [&dyn Binding; 2] =
                [&self.uniform_buf_blend, &self.hdr_canvas_buf];
            let kernel_b = Self::select_bg_kernel(
                self.bg_kernel.as_ref(),
                self.scenic_bg_kernel.as_ref(),
                self.custom_bg_kernel.as_deref(),
                target_preset,
            );
            self.stream.dispatch(kernel_b, grid, &pass1_bindings_b)?;
            self.stream.barrier_compute()?;
        }

        // Pass 2: 64-bin Spectrum Analyzer & Scrolling Waterfall Spectrogram
        let spectrum_mode = uniforms.shader_params[6].round() as u32;
        let run_spectrum = match spectrum_mode {
            1 => false,
            0 => matches!(
                active_preset,
                VideoPreset::CyberpunkSpectrum | VideoPreset::StudioMeters
            ),
            _ => true,
        };
        if run_spectrum {
            let pass2_bindings: [&dyn Binding; 3] = [
                &self.uniform_buf,
                &self.hdr_canvas_buf,
                &self.waterfall_history_buf,
            ];
            self.stream
                .dispatch(self.waterfall_kernel.as_ref(), grid, &pass2_bindings)?;
            self.stream.barrier_compute()?;
        }

        // Pass 3: Stereo Waveform Oscilloscope & X-Y Lissajous Vectorscope
        let scope_mode = uniforms.shader_params[7].round() as u32;
        let run_scope = match scope_mode {
            1 => false,
            0 => matches!(
                active_preset,
                VideoPreset::CyberpunkSpectrum | VideoPreset::LissajousOscilloscope
            ),
            _ => true,
        };
        if run_scope {
            let pass3_bindings: [&dyn Binding; 2] = [&self.uniform_buf, &self.hdr_canvas_buf];
            self.stream
                .dispatch(self.scope_kernel.as_ref(), grid, &pass3_bindings)?;
            self.stream.barrier_compute()?;
        }

        // Pass 4: HDR Bloom, ACES Filmic Tonemap, sRGB Transfer, & RGBA8 + BT.709 YUV420p Encode
        let pass4_bindings: [&dyn Binding; 6] = [
            &self.uniform_buf,
            &self.hdr_canvas_buf,
            &self.rgba_out_buf,
            &self.yuv_y_out_buf,
            &self.yuv_u_out_buf,
            &self.yuv_v_out_buf,
        ];
        self.stream
            .dispatch(self.post_kernel.as_ref(), grid, &pass4_bindings)?;

        self.stream.submit_and_wait()?;

        let slot = self.staging_cursor & 1;
        self.staging_cursor = self.staging_cursor.wrapping_add(1);
        Ok(slot)
    }

    fn copy_rgba_from_slot(&self, slot: usize, out: &mut RenderedVideoFrame) {
        let rgba_bytes: &[u8] = bytemuck::cast_slice(&self.staging_rgba[slot]);
        out.rgba8.resize(rgba_bytes.len(), 0);
        out.rgba8.copy_from_slice(rgba_bytes);
    }

    fn readback_rgba_slot(
        &mut self,
        slot: usize,
        out: &mut RenderedVideoFrame,
    ) -> Result<(), VideoError> {
        self.rgba_out_buf.read_into(&mut self.staging_rgba[slot])?;
        self.copy_rgba_from_slot(slot, out);
        Ok(())
    }

    fn unpack_u32_plane_low_byte(src: &[u32], dst: &mut Vec<u8>, fill: u8) {
        dst.resize(src.len(), fill);
        let (dst_chunks, dst_rem) = dst.as_chunks_mut::<8>();
        let (src_chunks, src_rem) = src.as_chunks::<8>();
        for (d, s) in dst_chunks.iter_mut().zip(src_chunks.iter()) {
            *d = [
                s[0] as u8, s[1] as u8, s[2] as u8, s[3] as u8, s[4] as u8, s[5] as u8, s[6] as u8,
                s[7] as u8,
            ];
        }
        for (d, &s) in dst_rem.iter_mut().zip(src_rem.iter()) {
            *d = s as u8;
        }
    }

    fn unpack_yuv420_from_slot(&self, slot: usize, out: &mut RenderedVideoFrame) {
        Self::unpack_u32_plane_low_byte(&self.staging_y[slot], &mut out.yuv420_y, 16);
        Self::unpack_u32_plane_low_byte(&self.staging_u[slot], &mut out.yuv420_u, 128);
        Self::unpack_u32_plane_low_byte(&self.staging_v[slot], &mut out.yuv420_v, 128);
    }

    fn readback_yuv420_slot(
        &mut self,
        slot: usize,
        out: &mut RenderedVideoFrame,
    ) -> Result<(), VideoError> {
        self.yuv_y_out_buf.read_into(&mut self.staging_y[slot])?;
        self.yuv_u_out_buf.read_into(&mut self.staging_u[slot])?;
        self.yuv_v_out_buf.read_into(&mut self.staging_v[slot])?;
        self.unpack_yuv420_from_slot(slot, out);
        Ok(())
    }

    fn readback_all_planes_slot(
        &mut self,
        slot: usize,
        out: &mut RenderedVideoFrame,
    ) -> Result<(), VideoError> {
        self.rgba_out_buf.read_into(&mut self.staging_rgba[slot])?;
        self.yuv_y_out_buf.read_into(&mut self.staging_y[slot])?;
        self.yuv_u_out_buf.read_into(&mut self.staging_u[slot])?;
        self.yuv_v_out_buf.read_into(&mut self.staging_v[slot])?;
        self.copy_rgba_from_slot(slot, out);
        self.unpack_yuv420_from_slot(slot, out);
        Ok(())
    }

    /// Renders a single [`VisualFrameUniforms`] snapshot on the GPU and returns a [`RenderedVideoFrame`].
    ///
    /// # Errors
    ///
    /// Returns [`VideoError`] if uniform upload, command recording, dispatch, or readback fails.
    pub fn render_frame(
        &mut self,
        uniforms: &VisualFrameUniforms,
    ) -> Result<RenderedVideoFrame, VideoError> {
        let mut out = RenderedVideoFrame::new(self.config.width, self.config.height);
        self.render_frame_into(uniforms, &mut out)?;
        Ok(out)
    }

    /// Renders a single [`VisualFrameUniforms`] snapshot into `out.rgba8` only (skipping `YUV420p`
    /// plane readbacks and unpacking). Ideal for real-time RGBA viewports, `.png`, and `.gif` export.
    ///
    /// # Errors
    ///
    /// Returns [`VideoError`] if GPU command execution or `RGBA8` readback fails.
    pub fn render_frame_rgba_into(
        &mut self,
        uniforms: &VisualFrameUniforms,
        out: &mut RenderedVideoFrame,
    ) -> Result<(), VideoError> {
        let slot = self.dispatch_passes(uniforms)?;
        out.frame_index = u64::from(uniforms.frame_index);
        out.width = self.config.width;
        out.height = self.config.height;
        self.readback_rgba_slot(slot, out)
    }

    /// Renders a single [`VisualFrameUniforms`] snapshot into `out.yuv420_y/u/v` only (skipping
    /// `RGBA8` readback). Ideal for `.y4m` and `.mp4` video container export.
    ///
    /// # Errors
    ///
    /// Returns [`VideoError`] if GPU command execution or `YUV420p` readback fails.
    pub fn render_frame_yuv420_into(
        &mut self,
        uniforms: &VisualFrameUniforms,
        out: &mut RenderedVideoFrame,
    ) -> Result<(), VideoError> {
        let slot = self.dispatch_passes(uniforms)?;
        out.frame_index = u64::from(uniforms.frame_index);
        out.width = self.config.width;
        out.height = self.config.height;
        self.readback_yuv420_slot(slot, out)
    }

    /// Renders a single [`VisualFrameUniforms`] snapshot into a pre-allocated [`RenderedVideoFrame`]
    /// (both `RGBA8` and `YUV420p` planes) using persistent GPU buffers and double-buffered host
    /// staging slices (zero per-frame heap allocations).
    ///
    /// # Errors
    ///
    /// Returns [`VideoError`] if GPU command execution or readback fails.
    pub fn render_frame_into(
        &mut self,
        uniforms: &VisualFrameUniforms,
        out: &mut RenderedVideoFrame,
    ) -> Result<(), VideoError> {
        let slot = self.dispatch_passes(uniforms)?;
        out.frame_index = u64::from(uniforms.frame_index);
        out.width = self.config.width;
        out.height = self.config.height;
        self.readback_all_planes_slot(slot, out)
    }

    /// Drains all currently queued [`VisualFrameUniforms`] snapshots from an [`rtrb::Consumer`],
    /// rendering each frame on the GPU and invoking `on_frame`.
    ///
    /// # Errors
    ///
    /// Returns [`VideoError`] if rendering or the `on_frame` callback fails.
    pub fn drain_available_frames(
        &mut self,
        consumer: &mut rtrb::Consumer<VisualFrameUniforms>,
        mut on_frame: impl FnMut(&RenderedVideoFrame) -> Result<(), VideoError>,
    ) -> Result<usize, VideoError> {
        let mut frame_buf = RenderedVideoFrame::new(self.config.width, self.config.height);
        let mut count = 0usize;
        while let Ok(uniforms) = consumer.pop() {
            self.render_frame_into(&uniforms, &mut frame_buf)?;
            on_frame(&frame_buf)?;
            count += 1;
        }
        Ok(count)
    }
}
