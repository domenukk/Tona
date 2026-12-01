//! Pure `#![no_std]` + `alloc` core for the VUT universal UI toolkit.
//!
//! Contains zero OS, filesystem, GPU, or Bevy-renderer dependencies so the same
//! design-token engine, OKLCH/WCAG/APCA contrast math, pluggable theme codecs
//! (JSON, RON, W3C DTCG `.tokens.json`), analytical spring physics, responsive
//! viewport/container/portal solvers, multi-pointer gesture recognizers, focus
//! trap & spatial traversal solver, AccessKit node projection, BiDi/RTL logical
//! geometry, and optional headless Taffy layout run identically across bare-metal
//! embedded targets (`thumbv7em-none-eabihf`), WebAssembly, mobile, and desktop.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(feature = "std")]
extern crate std;

pub mod a11y;
pub mod calendar;
pub mod color;
pub mod contour;
pub mod focus;
pub mod gestures;
#[cfg(feature = "layout")]
pub mod headless;
pub mod hud;
pub mod i18n;
pub mod inline_str;
#[cfg(feature = "markdown")]
pub mod markdown;
pub mod motion;
pub mod navigation;
pub mod persistence;
pub mod responsive;
pub mod tokens;
#[cfg(feature = "svg")]
pub mod vector;

pub use a11y::{
    A11yAnnouncement, A11yAnnouncementQueue, A11yLivePriority, A11yNodeData, A11yNodeFlags,
    A11yNodeRef, A11yPreferences, A11yRole, A11yToggled, ColorVisionMode, FocusRingVisibility,
};
pub use calendar::{
    CALENDAR_GRID_CELLS, CALENDAR_GRID_ROWS, CalendarCell, CivilDate, CivilTime, ClockFormat,
    DAYS_PER_WEEK, WEEKDAY_SHORT_NAMES, build_month_grid, days_in_month, is_leap_year, month_name,
};
pub use color::{
    LinearRgbaColor, OklabColor, OklchColor, RgbaColor, apca_contrast_lc,
    ensure_min_contrast_oklch, relative_luminance, wcag_contrast_ratio,
};
pub use contour::{
    ContourRimSpec, EdgeFadeSpec, GlassOpacityRamp, GradientFillSpec, GradientMode,
    OffsetInkShadowSpec, PackedContourParams, ShapeContour, StylizedSurfaceSpec,
    SurfacePatternSpec,
};
pub use focus::{
    FocusAxisCapture, FocusCandidateRect, FocusDirection, FocusScopeFrame, FocusScopeStack,
    RovingGroup, RovingOrientation, find_best_spatial_target,
};
pub use gestures::{
    DEFAULT_LONG_PRESS_SECS, DEFAULT_TOUCH_SLOP_PX, DragAxis, GestureDecision, GesturePhase,
    HapticEvent, HitSlop, KineticAxis, MIN_TOUCH_TARGET_PX, PinchState, PointerIdKey,
    ScrollSlopTracker, SwipeDismissState,
};
#[cfg(feature = "layout")]
pub use headless::{HeadlessLayoutNode, HeadlessUiTree, UiDrawCommand, UiRectF32};
pub use hud::{
    CooldownState, DamageTrailState, PowerPacingPolicy, ProximityCalloutConfig,
    ProximityCalloutSolution, RedrawReason, SEG_A, SEG_B, SEG_C, SEG_D, SEG_DP, SEG_E, SEG_F,
    SEG_G, ScreenMarkerSolution, SegmentDisplaySpec, SsimResult, ThumbstickConfig,
    ThumbstickSample, cardinal_label, compass_offset_px, compute_rgba_ssim,
    encode_seven_segment_ascii, encode_seven_segment_digit, normalize_degrees,
    shortest_angular_delta_deg, smooth_screen_anchor, solve_proximity_callout,
    solve_screen_edge_marker, solve_thumbstick_input,
};
pub use i18n::{LogicalAlign, LogicalEdges, PhysicalEdges, TextDirection, VutStrings};
pub use inline_str::InlineStr;
#[cfg(feature = "markdown")]
pub use markdown::{
    MarkdownAlertKind, MarkdownAlign, MarkdownBlock, MarkdownDocument, MarkdownFrontmatter,
    MarkdownHeadingLevel, MarkdownInline, MarkdownListItem, MdTmplHeader, MdTmplParamEntry,
    MdTmplTypeEntry, inlines_plain_text, split_frontmatter, split_template_tags,
};
#[cfg(feature = "md-tmpl")]
pub use markdown::{
    MdTmplContext, MdTmplRenderError, MdTmplTemplate, MdTmplValue, parse_md_tmpl_header,
    render_md_tmpl_typed, render_md_tmpl_with_context,
};
pub use motion::{
    CubicBezier, EaseCurve, FlipDelta, KeyframeClip, KeyframePlayback, MotionPolicy, MotionPose,
    MotionPreset, MotionTokens, OpacityEnvelope, PoseKeyframe, PresencePhase, SimdVec4,
    SpringOklaba, SpringPropagator, SpringSpec, SpringState, SpringVec4, StaggerPlan,
    oklaba_vec4_to_rgba, rgba_to_oklaba_vec4, step_spring_vec4_batch,
};
pub use navigation::{
    DEFAULT_EDGE_SWIPE_ZONE_PX, DEFAULT_FALLBACK_NAV_HEIGHT_PX, DEFAULT_FALLBACK_NAV_WIDTH_PX,
    DEFAULT_MAX_STACK_DEPTH, DEFAULT_SPLIT_BREAKPOINT_PX, DEFAULT_SPLIT_HYSTERESIS_PX,
    EdgeBackSwipeRecognizer, EdgeSwipeOutcome, MultiTabStacks, NavigationActionKind,
    PageTransitionKind, PageTransitionSpec, RouteCodec, RouteEntry, RouteMotionVectors, RouteStack,
    SavedRouteMetadata, SplitBreakpointState, SplitLayoutMode, StackTransition,
};
pub use persistence::{SerializedSplitPane, SerializedValue, SerializedWindow, VutStateData};
pub use responsive::{
    AdaptiveNavMode, AdaptiveOverlayMode, ContainerBreakpoint, DensityMode, DisplayFold, FoldAxis,
    FoldPosture, HeightClass, MAX_RESPONSIVE_GRID_COLUMNS, Orientation, PortalAnchorRect,
    PortalPlacement, PortalSolution, ResponsiveColumns, SafeAreaInsets, SoftwareKeyboardInset,
    VIEWPORT_HYSTERESIS_DP, ViewportBreakpointState, ViewportMetrics, WidthClass,
    compute_fluid_rem_size, solve_portal_placement, split_viewport_around_fold,
};
pub use tokens::{
    BackdropLayer, BorderMode, ButtonShape, ButtonVariant, ColorScheme, ComponentTokens,
    ContrastLevel, CornerEdges, DensityTokens, ElevationSpec, FocusRingStyle, FocusRingTokens,
    FontSlot, FontSourceSpec, GlassQuality, GlassSpec, GlassVibeKind, IconGlyph, InputVariant,
    InsetShadowToken, NineSliceSpec, PaletteRamp, RadiusScale, RimGradientToken, ScrollbarVariant,
    SemanticColors, ShadowToken, SliderVariant, SpacingScale, StateLayerTokens, StatusColorPair,
    SurfaceSkin, SurfaceStyle, TabVariant, TextRole, TextShadowToken, ThemeBlender, ThemeError,
    ThemeExtension, ThemeFormat, ThemeManifest, ThemePatch, ThemeRegistry, ThemeSeed, ThemeSpec,
    ThemeValue, TypographyRoleSpec, TypographyScale,
};
#[cfg(feature = "svg")]
pub use vector::{
    Affine2d, AnimatedVector, AnimatedVectorBuilder, DEFAULT_MITER_LIMIT, GpuVectorLayerSample,
    GradientSpread, GradientStop, GradientUnits, LinearGradientPaint, MAX_SVG_INPUT_BYTES,
    RadialGradientPaint, StrokeTrim, SvgError, SvgFitMode, TrackRepeat, VectorColor,
    VectorDocument, VectorFillRule, VectorGroup, VectorKeyframe, VectorLineCap, VectorLineJoin,
    VectorNode, VectorPaint, VectorPath, VectorPathEl, VectorPlayback, VectorShape, VectorStroke,
    VectorTrack, VectorTrackChannel, ViewBox, animations as vector_animations,
    icons as vector_icons,
};
