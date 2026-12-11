//! First-class W3C SVG and animated vector graphics for Bevy `0.20`.
//!
//! - **Full W3C SVG 1.1 / SVG 2 & `.svgz` fidelity**: powered by Linebender's [`resvg`], `usvg`,
//!   and `tiny_skia` (`#![forbid(unsafe_code)]`), including `<clipPath>`, `<mask>`, `<filter>`
//!   Gaussian blur and drop shadows, `<linearGradient>`, `<radialGradient>`, `<pattern>`, `<use>`,
//!   CSS `<style>` sheets, and live theme-bound `currentColor`.
//! - **Resolution-independent `HiDPI` raster caching**: [`SvgRasterCache`] rasterizes at exact
//!   physical pixel dimensions and interns identical `(content_hash, phys_w, phys_h, ink, fit)`
//!   vectors onto a single shared GPU `Handle<Image>` with zero idle CPU or ECS cost.
//! - **Animated Vector Graphics**: mounts SMIL `<animate>`/`<animateTransform>` SVGs, Lottie JSON
//!   compositions, or programmatic [`AnimatedVector`] timelines with exact `kurbo` arc-length
//!   stroke trimming, cubic Bezier path morphing, perceptual `OKLab` color interpolation, reactive
//!   `Signal<bool>` toggle morphs, `Signal<f32>` progress scrubbing, hover triggers, automatic
//!   [`MotionPolicy`] support, and `VutAppThrottler` 0 Hz idle settle.

pub mod raster;
pub mod systems;

use alloc::sync::Arc;

use bevy::{
    asset::{AssetLoader, LoadContext, io::Reader},
    ecs::hierarchy::ChildSpawnerCommands,
    prelude::*,
    reflect::TypePath,
};
pub use raster::SvgRasterCache;
pub use systems::{
    SvgZoomSettleState, any_animated_vector_active, sync_svg_surfaces, update_animated_vectors,
};
pub use vut_core::{
    Affine2d, AnimatedVector, AnimatedVectorBuilder, GpuVectorLayerSample, GradientSpread,
    GradientStop, GradientUnits, LinearGradientPaint, RadialGradientPaint, StrokeTrim, SvgError,
    SvgFitMode, TrackRepeat, VectorColor, VectorDocument, VectorFillRule, VectorGroup,
    VectorKeyframe, VectorLineCap, VectorLineJoin, VectorNode, VectorPaint, VectorPath,
    VectorPathEl, VectorPlayback, VectorShape, VectorStroke, VectorTrack, VectorTrackChannel,
    ViewBox, vector_animations, vector_icons,
};

use crate::{
    Interaction,
    accessibility::{A11yNode, A11yRole},
    environment::VutEnvironment,
    signals::SignalId,
    style::{HasModifier, Modifier},
    surfaces::SubtreeOpacity,
    theme::InkRole,
    widget::Widget,
};

/// Default logical width and height (`px`) for [`Svg`] when no explicit size modifier is set.
const DEFAULT_SVG_SIZE_PX: f32 = 24.0;

/// Loaded `.svg` or `.svgz` vector asset with optional embedded SMIL animation timeline.
#[derive(Asset, TypePath, Debug, Clone)]
pub struct SvgAsset {
    /// Raw `.svg` or `.svgz` byte payload.
    pub bytes: Arc<[u8]>,
    /// Deterministic 64-bit content hash for [`SvgRasterCache`] deduplication.
    pub content_hash: u64,
    /// Intrinsic logical size `[width, height]` extracted from the SVG header.
    pub intrinsic_size: [f32; 2],
    /// Optional accessible `<title>` extracted from the SVG document.
    pub title: Option<String>,
    /// Pre-parsed SMIL [`AnimatedVector`] when `<animate>` or `<animateTransform>` tags exist.
    pub animation: Option<Arc<AnimatedVector>>,
}

impl SvgAsset {
    /// Parses an [`SvgAsset`] from raw `.svg` or `.svgz` bytes.
    ///
    /// # Errors
    /// Returns [`SvgError`] if the payload is empty, oversized, or malformed SVG/SVGZ.
    pub fn from_bytes(bytes: impl Into<Arc<[u8]>>) -> Result<Self, SvgError> {
        let arc: Arc<[u8]> = bytes.into();
        if arc.is_empty() {
            return Err(SvgError::EmptyInput);
        }
        if arc.len() > vut_core::MAX_SVG_INPUT_BYTES {
            return Err(SvgError::InputTooLarge {
                len: arc.len(),
                max: vut_core::MAX_SVG_INPUT_BYTES,
            });
        }
        let opts = resvg::usvg::Options::default();
        let tree = resvg::usvg::Tree::from_data(&arc, &opts)
            .map_err(|e| SvgError::InvalidXml(e.to_string()))?;
        let sz = tree.size();
        let mut title = None;
        let mut animation = None;
        match core::str::from_utf8(&arc) {
            Ok(utf8) => match AnimatedVector::from_svg_str(utf8) {
                Ok(parsed) => {
                    title.clone_from(&parsed.document.title);
                    if parsed.is_animated() {
                        animation = Some(Arc::new(parsed));
                    }
                }
                Err(err) => {
                    tracing::debug!("SVG parsed by usvg without SMIL timeline metadata: {err}");
                }
            },
            Err(err) => {
                tracing::trace!("Skipping UTF-8 SMIL extraction for binary SVGZ payload: {err}");
            }
        }
        let content_hash = VectorDocument::hash_bytes(&arc);
        Ok(Self {
            bytes: arc,
            content_hash,
            intrinsic_size: [sz.width().max(1.0), sz.height().max(1.0)],
            title,
            animation,
        })
    }

    /// Parses an [`SvgAsset`] from an inline UTF-8 SVG string.
    ///
    /// # Errors
    /// Returns [`SvgError`] if `svg` is empty, oversized, or invalid SVG XML.
    pub fn from_svg_str(svg: &str) -> Result<Self, SvgError> {
        Self::from_bytes(svg.as_bytes())
    }
}

/// Bevy [`AssetLoader`] importing `.svg` and `.svgz` files into [`SvgAsset`].
#[derive(Debug, Default, TypePath)]
pub struct SvgAssetLoader;

impl AssetLoader for SvgAssetLoader {
    type Asset = SvgAsset;
    type Settings = ();
    type Error = SvgError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        (): &Self::Settings,
        _load_context: &mut LoadContext<'_>,
    ) -> Result<Self::Asset, Self::Error> {
        let mut bytes = Vec::new();
        reader
            .read_to_end(&mut bytes)
            .await
            .map_err(|e| SvgError::InvalidXml(format!("I/O error reading SVG asset: {e}")))?;
        SvgAsset::from_bytes(bytes)
    }

    fn extensions(&self) -> &[&str] {
        &["svg", "svgz"]
    }
}

/// Backing vector payload for an [`SvgSurface`].
#[derive(Debug, Clone)]
pub enum SvgSource {
    /// UTF-8 SVG markup rendered via full `resvg`/`usvg` (CSS, gradients, clips, masks, filters).
    Markup {
        /// Raw UTF-8 SVG string.
        svg: Arc<str>,
        /// Precomputed 64-bit content hash.
        hash: u64,
        /// `true` when every shape paint resolves solely to `currentColor` (zero-cost GPU tinting).
        tint_only: bool,
    },
    /// Binary `.svg` or `.svgz` payload rendered via `resvg`/`usvg`.
    Bytes {
        /// Raw byte slice.
        data: Arc<[u8]>,
        /// Precomputed 64-bit content hash.
        hash: u64,
    },
    /// Programmatic `#![no_std]` [`VectorDocument`] rendered directly via `tiny_skia`.
    Document {
        /// Scene graph.
        doc: Arc<VectorDocument>,
        /// Precomputed 64-bit content hash.
        hash: u64,
    },
    /// Asynchronous handle loaded via `AssetServer::load("icons/foo.svg")`.
    Asset(Handle<SvgAsset>),
}

impl SvgSource {
    /// Constructs an inline UTF-8 SVG source.
    #[must_use]
    pub fn from_svg_str(svg: impl Into<Arc<str>>) -> Self {
        let arc: Arc<str> = svg.into();
        let hash = VectorDocument::hash_bytes(arc.as_bytes());
        let tint_only = arc.len() <= 8192
            && !arc.contains("<style")
            && !arc.contains("<filter")
            && !arc.contains("<mask")
            && VectorDocument::from_svg_str(&arc).is_ok_and(|d| d.uses_only_current_color());
        Self::Markup {
            svg: arc,
            hash,
            tint_only,
        }
    }

    /// Returns `true` when this source can be rasterized once in opaque white and tinted on the GPU.
    #[must_use]
    pub fn is_gpu_tintable(&self) -> bool {
        match self {
            Self::Markup { tint_only, .. } => *tint_only,
            Self::Document { doc, .. } => doc.uses_only_current_color(),
            Self::Bytes { .. } | Self::Asset(_) => false,
        }
    }

    /// Constructs a binary `.svg` or `.svgz` source.
    #[must_use]
    pub fn from_bytes(bytes: impl Into<Arc<[u8]>>) -> Self {
        let arc: Arc<[u8]> = bytes.into();
        let hash = VectorDocument::hash_bytes(&arc);
        Self::Bytes { data: arc, hash }
    }

    /// Constructs a source from a `#![no_std]` [`VectorDocument`].
    #[must_use]
    pub fn from_document(doc: VectorDocument) -> Self {
        let hash = doc.content_hash();
        Self::Document {
            doc: Arc::new(doc),
            hash,
        }
    }
}

/// Runtime component driving `HiDPI`-aware cached SVG rendering onto an `ImageNode`.
#[derive(Component, Debug, Clone)]
#[require(Node, ImageNode)]
pub struct SvgSurface {
    /// Vector source (`Markup`, `Bytes`, `Document`, or `Asset`).
    pub source: SvgSource,
    /// Aspect-ratio fit mode within the node's content box.
    pub fit: SvgFitMode,
    /// Optional theme ink role supplying CSS `currentColor` (`Some(OnSurface)` for icons).
    pub ink: Option<InkRole>,
    /// Optional explicit color override supplying CSS `currentColor` (supersedes `ink`).
    pub color_override: Option<Color>,
    /// Mirrors horizontally when [`TextDirection::Rtl`](vut_core::TextDirection::Rtl) is active.
    pub mirror_in_rtl: bool,
    /// Element opacity multiplier (`0.0..=1.0`, combined with [`SubtreeOpacity`]).
    pub opacity: f32,
    pub(crate) last_key: Option<raster::SvgCacheKey>,
}

impl SvgSurface {
    /// Creates a new [`SvgSurface`] from inline UTF-8 SVG markup.
    #[must_use]
    pub fn from_svg_str(svg: impl Into<Arc<str>>) -> Self {
        Self {
            source: SvgSource::from_svg_str(svg),
            fit: SvgFitMode::Contain,
            ink: Some(InkRole::OnSurface),
            color_override: None,
            mirror_in_rtl: false,
            opacity: 1.0,
            last_key: None,
        }
    }

    /// Replaces the inline SVG markup only when the content hash actually changes (zero churn).
    pub fn set_svg_str(&mut self, svg: &str) {
        let new_hash = VectorDocument::hash_bytes(svg.as_bytes());
        if matches!(&self.source, SvgSource::Markup { hash, .. } if *hash == new_hash) {
            return;
        }
        self.source = SvgSource::from_svg_str(svg);
        self.last_key = None;
    }
}

/// Declarative full-spec SVG widget (`<path>`, gradients, `<clipPath>`, `<mask>`, `<filter>`, `.svgz`).
#[derive(Debug, Clone)]
pub struct Svg {
    source: SvgSource,
    fit: SvgFitMode,
    ink: Option<InkRole>,
    color_override: Option<Color>,
    mirror_in_rtl: bool,
    opacity: f32,
    label: Option<String>,
    size_set: bool,
    /// Layout & style modifier.
    pub modifier: Modifier,
}

impl Svg {
    const fn from_source(source: SvgSource, inferred_label: Option<String>) -> Self {
        Self {
            source,
            fit: SvgFitMode::Contain,
            ink: Some(InkRole::OnSurface),
            color_override: None,
            mirror_in_rtl: false,
            opacity: 1.0,
            label: inferred_label,
            size_set: false,
            modifier: Modifier::new(),
        }
    }

    /// Creates an [`Svg`] widget from inline UTF-8 SVG markup.
    #[must_use]
    pub fn parse(svg: impl Into<Arc<str>>) -> Self {
        let arc: Arc<str> = svg.into();
        let title = extract_quick_svg_title(&arc);
        Self::from_source(SvgSource::from_svg_str(arc), title)
    }

    /// Creates an [`Svg`] widget from raw `.svg` or `.svgz` bytes.
    #[must_use]
    pub fn from_bytes(bytes: impl Into<Arc<[u8]>>) -> Self {
        Self::from_source(SvgSource::from_bytes(bytes), None)
    }

    /// Creates an [`Svg`] widget from a programmatic [`VectorDocument`].
    #[must_use]
    pub fn from_doc(doc: VectorDocument) -> Self {
        let title = doc.title.clone();
        Self::from_source(SvgSource::from_document(doc), title)
    }

    /// Creates an [`Svg`] widget bound to a Bevy [`Handle<SvgAsset>`].
    #[must_use]
    pub const fn asset(handle: Handle<SvgAsset>) -> Self {
        Self::from_source(SvgSource::Asset(handle), None)
    }

    /// Sets logical `(width, height)` in pixels.
    #[must_use]
    pub fn px_size(mut self, width_px: f32, height_px: f32) -> Self {
        self.size_set = true;
        self.modifier = self
            .modifier
            .width(Val::Px(width_px.max(1.0)))
            .height(Val::Px(height_px.max(1.0)));
        self
    }

    /// Sets uniform square `(size_px, size_px)` dimensions.
    #[must_use]
    pub fn square(self, size_px: f32) -> Self {
        self.px_size(size_px, size_px)
    }

    /// Configures how the SVG `viewBox` fits into the widget's bounds.
    #[must_use]
    pub const fn fit(mut self, fit: SvgFitMode) -> Self {
        self.fit = fit;
        self
    }

    /// Sets the semantic theme [`InkRole`] mapped to CSS `currentColor`.
    #[must_use]
    pub const fn ink(mut self, ink: InkRole) -> Self {
        self.ink = Some(ink);
        self.color_override = None;
        self
    }

    /// Sets an explicit color mapped to CSS `currentColor`.
    #[must_use]
    pub const fn color(mut self, color: Color) -> Self {
        self.color_override = Some(color);
        self
    }

    /// Mirrors horizontally in right-to-left (`RTL`) layouts (directional arrows/chevrons).
    #[must_use]
    pub const fn mirror_in_rtl(mut self, mirror: bool) -> Self {
        self.mirror_in_rtl = mirror;
        self
    }

    /// Sets opacity multiplier (`0.0..=1.0`).
    #[must_use]
    pub const fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity.clamp(0.0, 1.0);
        self
    }

    /// Sets an accessible `AccessKit` image label (announced to screen readers; `None` = decorative).
    #[must_use]
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl HasModifier for Svg {
    fn modifier_mut(&mut self) -> &mut Modifier {
        self.size_set = true;
        &mut self.modifier
    }
}

impl Widget for Svg {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _env: &VutEnvironment) -> Entity {
        let a11y = if let Some(lbl) = self.label {
            A11yNode::new(A11yRole::Image).label(lbl)
        } else {
            A11yNode::new(A11yRole::Image).hidden(true)
        };
        let mut cmd = parent.spawn((
            Node {
                width: Val::Px(DEFAULT_SVG_SIZE_PX),
                height: Val::Px(DEFAULT_SVG_SIZE_PX),
                flex_shrink: 0.0,
                ..default()
            },
            ImageNode::default(),
            SvgSurface {
                source: self.source,
                fit: self.fit,
                ink: self.ink,
                color_override: self.color_override,
                mirror_in_rtl: self.mirror_in_rtl,
                opacity: self.opacity,
                last_key: None,
            },
            a11y,
            Pickable::IGNORE,
        ));
        if self.size_set {
            self.modifier.apply(&mut cmd);
        }
        cmd.id()
    }
}

/// Concise monochrome/duotone inline SVG icon builder (`currentColor` bound to [`InkRole::OnSurface`]).
#[derive(Debug, Clone)]
pub struct SvgIcon {
    inner: Svg,
}

impl SvgIcon {
    /// Creates a crisp square `size_px x size_px` inline SVG icon using [`InkRole::OnSurface`].
    #[must_use]
    pub fn new(svg: impl Into<Arc<str>>, size_px: f32) -> Self {
        let mut inner = Svg::parse(svg).square(size_px).ink(InkRole::OnSurface);
        // Inline icons inside labeled buttons default to decorative unless `.label(...)` is set.
        inner.label = None;
        Self { inner }
    }

    /// Overrides the theme [`InkRole`] supplying `currentColor`.
    #[must_use]
    pub const fn ink(mut self, ink: InkRole) -> Self {
        self.inner.ink = Some(ink);
        self.inner.color_override = None;
        self
    }

    /// Overrides `currentColor` with a fixed [`Color`].
    #[must_use]
    pub const fn color(mut self, color: Color) -> Self {
        self.inner.color_override = Some(color);
        self
    }

    /// Mirrors horizontally in RTL layouts.
    #[must_use]
    pub const fn mirror_in_rtl(mut self, mirror: bool) -> Self {
        self.inner.mirror_in_rtl = mirror;
        self
    }

    /// Sets opacity multiplier (`0.0..=1.0`).
    #[must_use]
    pub const fn opacity(mut self, opacity: f32) -> Self {
        self.inner.opacity = opacity.clamp(0.0, 1.0);
        self
    }

    /// Marks the icon non-decorative with an accessible screen-reader label.
    #[must_use]
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.inner = self.inner.label(label);
        self
    }
}

impl HasModifier for SvgIcon {
    fn modifier_mut(&mut self) -> &mut Modifier {
        self.inner.modifier_mut()
    }
}

impl Widget for SvgIcon {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        self.inner.spawn(parent, env)
    }
}

/// Runtime component driving keyframed [`AnimatedVector`] playback with `0 Hz` idle settle.
#[derive(Component, Debug, Clone)]
#[require(Node, ImageNode, UiTransform)]
pub struct AnimatedVectorPlayer {
    /// Shared animated vector definition (`None` while waiting on `asset`).
    pub animation: Option<Arc<AnimatedVector>>,
    /// Optional async `.svg`/`.svgz` asset handle populating `animation` when loaded.
    pub asset: Option<Handle<SvgAsset>>,
    /// Active playback policy.
    pub playback: VectorPlayback,
    /// Whether time advances automatically (`Once`, `Loop`, `PingPong`).
    pub playing: bool,
    /// Playback speed multiplier (`1.0` = nominal speed).
    pub speed: f32,
    /// Accumulated playback time in seconds (or scrubbed position in `Controlled` mode).
    pub elapsed_secs: f32,
    /// Normalized target progress (`0.0..=1.0`) when driven by a toggle or hover scrub.
    pub target_progress: Option<f32>,
    /// Current smoothed normalized progress (`0.0..=1.0`) for `Controlled` mode.
    pub current_progress: f32,
    /// Analytical spring velocity for smooth, velocity-preserving toggle/hover scrubbing.
    pub(crate) progress_velocity: f32,
    /// When `true`, scrubs `0.0 -> 1.0` while hovered/pressed and `1.0 -> 0.0` on leave.
    pub play_on_hover: bool,
    /// Aspect-ratio fit mode.
    pub fit: SvgFitMode,
    /// Semantic theme ink mapped to `currentColor`.
    pub ink: Option<InkRole>,
    /// Explicit color override mapped to `currentColor`.
    pub color_override: Option<Color>,
    /// Mirrors horizontally in RTL layouts.
    pub mirror_in_rtl: bool,
    /// Opacity multiplier (`0.0..=1.0`).
    pub opacity: f32,
    pub(crate) private_image: Option<Handle<Image>>,
    pub(crate) last_pose_key: Option<(u64, u32, u32, [u8; 4], SvgFitMode)>,
}

impl AnimatedVectorPlayer {
    /// Creates a player around `animation` using its declared [`VectorPlayback`].
    #[must_use]
    pub fn new(animation: AnimatedVector) -> Self {
        let playback = animation.playback;
        let autoplay = !matches!(playback, VectorPlayback::Controlled);
        Self {
            animation: Some(Arc::new(animation)),
            asset: None,
            playback,
            playing: autoplay,
            speed: 1.0,
            elapsed_secs: 0.0,
            target_progress: None,
            current_progress: 0.0,
            progress_velocity: 0.0,
            play_on_hover: false,
            fit: SvgFitMode::Contain,
            ink: Some(InkRole::OnSurface),
            color_override: None,
            mirror_in_rtl: false,
            opacity: 1.0,
            private_image: None,
            last_pose_key: None,
        }
    }

    /// Restarts playback from `t = 0.0` and marks the player active.
    pub const fn restart(&mut self) {
        self.elapsed_secs = 0.0;
        self.current_progress = 0.0;
        self.progress_velocity = 0.0;
        self.playing = true;
        self.last_pose_key = None;
    }

    /// Pauses automatic playback at the current frame.
    pub const fn pause(&mut self) {
        self.playing = false;
    }

    /// Resumes automatic playback from the current frame.
    pub const fn play(&mut self) {
        self.playing = true;
    }

    /// Scrubs directly to normalized `progress` (`0.0..=1.0`).
    pub const fn set_progress(&mut self, progress: f32) {
        let p = progress.clamp(0.0, 1.0);
        self.current_progress = p;
        self.target_progress = Some(p);
    }

    /// Smoothly transitions normalized progress to `target` (`0.0..=1.0`).
    pub const fn animate_to_progress(&mut self, target: f32) {
        self.playback = VectorPlayback::Controlled;
        self.target_progress = Some(target.clamp(0.0, 1.0));
    }

    /// Returns `true` when this player will advance on the next frame under `policy`.
    #[must_use]
    pub fn is_actively_animating(&self, policy: vut_core::MotionPolicy) -> bool {
        let Some(ref anim) = self.animation else {
            return false;
        };
        if !anim.is_animated() {
            return false;
        }
        if matches!(self.playback, VectorPlayback::Controlled) {
            return !matches!(policy, vut_core::MotionPolicy::None)
                && self
                    .target_progress
                    .is_some_and(|tgt| (tgt - self.current_progress).abs() > 1.0e-3);
        }
        if !self.playing || self.speed <= 0.0 {
            return false;
        }
        match policy {
            vut_core::MotionPolicy::None => false,
            vut_core::MotionPolicy::Reduced => {
                matches!(self.playback, VectorPlayback::Once)
                    && self.elapsed_secs < anim.duration_secs
            }
            vut_core::MotionPolicy::Full => match self.playback {
                VectorPlayback::Loop | VectorPlayback::PingPong => true,
                VectorPlayback::Once => self.elapsed_secs < anim.duration_secs,
                VectorPlayback::Controlled => false,
            },
        }
    }
}

/// Declarative animated vector graphics widget (SMIL SVG, Lottie JSON, or [`AnimatedVector`]).
#[derive(Debug, Clone)]
pub struct AnimatedVectorView {
    player: AnimatedVectorPlayer,
    bind_toggle: Option<Entity>,
    bind_progress: Option<Entity>,
    label: Option<String>,
    size_set: bool,
    /// Layout & style modifier.
    pub modifier: Modifier,
}

impl AnimatedVectorView {
    /// Creates a widget from an [`AnimatedVector`] definition.
    #[must_use]
    pub fn new(animation: AnimatedVector) -> Self {
        let label = animation.document.title.clone();
        Self {
            player: AnimatedVectorPlayer::new(animation),
            bind_toggle: None,
            bind_progress: None,
            label,
            size_set: false,
            modifier: Modifier::new(),
        }
    }

    /// Parses a W3C SVG string (including SMIL `<animate>` / `<animateTransform>` tags).
    ///
    /// # Errors
    /// Returns [`SvgError`] when `svg` is malformed.
    pub fn try_from_svg(svg: &str) -> Result<Self, SvgError> {
        AnimatedVector::from_svg_str(svg).map(Self::new)
    }

    /// Parses a Bodymovin / Lottie animation JSON string.
    ///
    /// # Errors
    /// Returns [`SvgError`] when `json` is malformed.
    #[cfg(feature = "json")]
    pub fn try_from_lottie_json(json: &str) -> Result<Self, SvgError> {
        AnimatedVector::from_lottie_json(json).map(Self::new)
    }

    /// Binds to an asynchronous `.svg`/`.svgz` [`Handle<SvgAsset>`] containing SMIL animations.
    #[must_use]
    pub const fn asset(handle: Handle<SvgAsset>) -> Self {
        Self {
            player: AnimatedVectorPlayer {
                animation: None,
                asset: Some(handle),
                playback: VectorPlayback::Loop,
                playing: true,
                speed: 1.0,
                elapsed_secs: 0.0,
                target_progress: None,
                current_progress: 0.0,
                progress_velocity: 0.0,
                play_on_hover: false,
                fit: SvgFitMode::Contain,
                ink: Some(InkRole::OnSurface),
                color_override: None,
                mirror_in_rtl: false,
                opacity: 1.0,
                private_image: None,
                last_pose_key: None,
            },
            bind_toggle: None,
            bind_progress: None,
            label: None,
            size_set: false,
            modifier: Modifier::new(),
        }
    }

    /// Sets logical `(width, height)` in pixels.
    #[must_use]
    pub fn px_size(mut self, width_px: f32, height_px: f32) -> Self {
        self.size_set = true;
        self.modifier = self
            .modifier
            .width(Val::Px(width_px.max(1.0)))
            .height(Val::Px(height_px.max(1.0)));
        self
    }

    /// Sets square `(size_px, size_px)` dimensions.
    #[must_use]
    pub fn square(self, size_px: f32) -> Self {
        self.px_size(size_px, size_px)
    }

    /// Overrides [`VectorPlayback`] (`Once`, `Loop`, `PingPong`, or `Controlled`).
    #[must_use]
    pub const fn playback(mut self, playback: VectorPlayback) -> Self {
        self.player.playback = playback;
        self.player.playing = !matches!(playback, VectorPlayback::Controlled);
        self
    }

    /// Enables or disables automatic playback on mount.
    #[must_use]
    pub const fn autoplay(mut self, autoplay: bool) -> Self {
        self.player.playing = autoplay;
        self
    }

    /// Sets playback speed multiplier (`1.0` = nominal speed).
    #[must_use]
    pub const fn speed(mut self, speed: f32) -> Self {
        self.player.speed = if speed.is_finite() && speed >= 0.0 {
            speed
        } else {
            1.0
        };
        self
    }

    /// Sets initial normalized progress (`0.0..=1.0`) for `Controlled` animations.
    #[must_use]
    pub const fn progress(mut self, progress: f32) -> Self {
        self.player.set_progress(progress);
        self
    }

    /// Scrubs smoothly forward on pointer hover/press and back to rest on leave.
    #[must_use]
    pub const fn play_on_hover(mut self, enabled: bool) -> Self {
        self.player.play_on_hover = enabled;
        if enabled {
            self.player.playback = VectorPlayback::Controlled;
            self.player.playing = false;
            self.player.target_progress = Some(0.0);
        }
        self
    }

    /// Smoothly transitions between `0.0` (`false`) and `1.0` (`true`) when `signal` changes.
    #[must_use]
    pub const fn bind_toggle(mut self, signal: Entity) -> Self {
        self.player.playback = VectorPlayback::Controlled;
        self.player.playing = false;
        self.bind_toggle = Some(signal);
        self
    }

    /// Typed [`SignalId<bool>`] variant of [`Self::bind_toggle`].
    #[must_use]
    pub const fn bind_toggle_id(self, signal: SignalId<bool>) -> Self {
        self.bind_toggle(signal.entity())
    }

    /// Scrubs normalized progress (`0.0..=1.0`) reactively from a `Signal<f32>` entity.
    #[must_use]
    pub const fn bind_progress(mut self, signal: Entity) -> Self {
        self.player.playback = VectorPlayback::Controlled;
        self.player.playing = false;
        self.bind_progress = Some(signal);
        self
    }

    /// Typed [`SignalId<f32>`] variant of [`Self::bind_progress`].
    #[must_use]
    pub const fn bind_progress_id(self, signal: SignalId<f32>) -> Self {
        self.bind_progress(signal.entity())
    }

    /// Configures aspect-ratio fit mode.
    #[must_use]
    pub const fn fit(mut self, fit: SvgFitMode) -> Self {
        self.player.fit = fit;
        self
    }

    /// Maps CSS `currentColor` to a semantic theme [`InkRole`].
    #[must_use]
    pub const fn ink(mut self, ink: InkRole) -> Self {
        self.player.ink = Some(ink);
        self.player.color_override = None;
        self
    }

    /// Maps CSS `currentColor` to a fixed [`Color`].
    #[must_use]
    pub const fn color(mut self, color: Color) -> Self {
        self.player.color_override = Some(color);
        self
    }

    /// Mirrors horizontally in RTL layouts.
    #[must_use]
    pub const fn mirror_in_rtl(mut self, mirror: bool) -> Self {
        self.player.mirror_in_rtl = mirror;
        self
    }

    /// Sets opacity multiplier (`0.0..=1.0`).
    #[must_use]
    pub const fn opacity(mut self, opacity: f32) -> Self {
        self.player.opacity = opacity.clamp(0.0, 1.0);
        self
    }

    /// Sets an accessible `AccessKit` label.
    #[must_use]
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl HasModifier for AnimatedVectorView {
    fn modifier_mut(&mut self) -> &mut Modifier {
        self.size_set = true;
        &mut self.modifier
    }
}

impl Widget for AnimatedVectorView {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _env: &VutEnvironment) -> Entity {
        let hoverable = self.player.play_on_hover;
        let a11y = if let Some(lbl) = self.label {
            A11yNode::new(A11yRole::Image).label(lbl)
        } else {
            A11yNode::new(A11yRole::Image).hidden(true)
        };
        let mut cmd = parent.spawn((
            Node {
                width: Val::Px(DEFAULT_SVG_SIZE_PX),
                height: Val::Px(DEFAULT_SVG_SIZE_PX),
                flex_shrink: 0.0,
                ..default()
            },
            ImageNode::default(),
            SubtreeOpacity(1.0),
            self.player,
            a11y,
        ));
        if hoverable {
            cmd.insert(Interaction::None);
        } else {
            cmd.insert(Pickable::IGNORE);
        }
        if self.size_set {
            self.modifier.apply(&mut cmd);
        }
        let id = cmd.id();
        systems::attach_animated_vector_bindings(
            &mut parent.commands(),
            id,
            self.bind_toggle,
            self.bind_progress,
        );
        id
    }
}

/// Plugin registering [`SvgAsset`], [`SvgAssetLoader`], [`SvgRasterCache`], and vector systems.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutVectorPlugin;

impl Plugin for VutVectorPlugin {
    fn build(&self, app: &mut App) {
        use bevy::{ecs::schedule::common_conditions::any_with_component, ui::UiSystems};
        if app.world().contains_resource::<SvgRasterCache>() {
            return;
        }
        app.init_resource::<SvgRasterCache>()
            .init_resource::<SvgZoomSettleState>()
            .init_resource::<Assets<Image>>();
        if app.world().contains_resource::<AssetServer>() {
            app.init_asset::<SvgAsset>()
                .init_asset_loader::<SvgAssetLoader>();
        }
        app.add_systems(
            PostUpdate,
            (
                sync_svg_surfaces.run_if(any_with_component::<SvgSurface>),
                update_animated_vectors.run_if(any_with_component::<AnimatedVectorPlayer>),
            )
                .after(UiSystems::Layout),
        );
    }
}

fn extract_quick_svg_title(svg: &str) -> Option<String> {
    let start = svg.find("<title>")? + "<title>".len();
    let rest = svg.get(start..)?;
    let end = rest.find("</title>")?;
    let t = rest.get(..end)?.trim();
    (!t.is_empty()).then(|| t.to_string())
}
