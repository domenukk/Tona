#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

extern crate alloc;

pub use vut_core as core;

pub mod accessibility;
/// Analytical spring, FLIP layout, presence, and number animations.
pub mod animations;
/// Zero-wrapper reactive resource and signal binding lenses (`Bind`).
pub mod binder;
/// Dirty-only pre-calculated logical screen-space UI bounds (`HiDPI` normalized).
pub mod bounds;
/// Core declarative layout containers and text builders (`Row`, `Column`, `Panel`, `Label`).
pub mod builder;
mod conditionals;
pub mod docking;
pub mod drag_drop;
/// Scoped ambient widget spawning context (`VutEnvironment`).
pub mod environment;
/// High-level pointer, activation, long-press, and change event helpers.
pub mod events;
pub mod focus;
pub mod lifecycle;
pub mod macros;
pub mod navigator;
/// Declarative UI state persistence (`StateKey`, `VutState`) for layouts, routes, and controls.
pub mod persistence;
pub mod portal;
pub mod responsive;
/// Unified pointer/touch/wheel inertial scrolling (`ScrollView`, pull-to-refresh).
pub mod scroll;
pub mod shaders;
/// Reactive `Signal<T>` entities, 8-byte `Copy` `SignalId<T>` handles, and scoped observers.
pub mod signals;
/// Reactive cross-subtree size equalization (`SizeGroupId` / `SizeGroupMember`).
pub mod size_group;
/// Interactive hover/pressed/focused/disabled state-style transitions.
pub mod states;
/// Stack-lean `Modifier` builder API (`<= 96 B`) and `HasModifier` trait.
pub mod style;
pub mod surfaces;
/// Headless ECS test harness utilities for VUT widget verification.
#[cfg(any(test, feature = "test-harness"))]
pub mod testing;
pub mod theme;
/// Reactive low-power repaint throttler for desktop and mobile studio applications.
#[cfg(feature = "throttler")]
pub mod throttler;
pub mod touch;
/// First-class W3C SVG (`.svg`/`.svgz`) and animated vector graphics (SMIL, Lottie, timelines).
#[cfg(feature = "svg")]
pub mod vector;
/// Camera-to-UI viewport bounds synchronization (`SyncCameraViewport`).
pub mod viewport;
/// Core `Widget` trait, heterogeneous `WidgetTuple`, `WidgetExt`, and `VutCommandsExt::spawn_ui`.
pub mod widget;
pub mod widgets;

pub use accessibility::{
    A11yAnnouncer, A11yLivePriority, A11yNode, A11yPreferences, A11yPreferencesRes, A11yRole,
    A11yToggled, VutA11yPlugin, VutA11yToggleExpand, VutContextMenuRequested, WidgetA11yExt,
};
pub use animations::{
    AnimatedNumber, AnimationProperty, AnimationTrack, ColorTarget, EaseCurve, EnterMotion,
    FlipLayout, InteractionSpring, KeyframePlayer, MotionBoundWidget, MotionClockOverride,
    MotionSettings, Presence, SLIDING_INDICATOR_REF_PX, SlidingIndicator, SlidingIndicatorItem,
    SlidingIndicatorKind, SpringColor, SpringTransform, WidgetAnimateExt, WidgetMotionExt,
};
use bevy::prelude::*;
pub use bevy::ui::DeprecatedInteraction as Interaction;
pub use binder::{
    Bind, BindWidget, ResF32Lens, ResF32Widget, ResFmtLens, ResFmtWidget, ResShowWhenLens,
    ResShowWhenWidget, SignalShowWhenWidget, VutBinderPlugin, VutResourceLensRegistry,
    WidgetBindExt,
};
pub use bounds::{CachedLogicalBounds, VutBoundsPlugin};

/// Marker component for UI buttons that participate in focus and interaction.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Component, Default, Debug, PartialEq, Clone)]
#[require(Node, bevy::ui::FocusPolicy::Block, bevy::ui::DeprecatedInteraction)]
pub struct Button;
pub use builder::{Column, Label, Panel, RichFrag, RichText, Row, Viewport};
pub use conditionals::{
    ConditionalBranch, ConditionalVisibility, ForKeyed, If, IfElse, VutConditionalsPlugin,
};
pub use docking::{
    DockDropZoneHighlight, SubWindowAction, SubWindowClosed, SubWindowControlButton,
    SubWindowResizeEdge, SubWindowResizeHandle, VutDockingPlugin, WindowSpatial3d,
    WindowZOrderManager,
    manager::{DockArea, DockAreaState},
    split_pane::{SplitDivider, SplitPane, SplitPaneState},
    window::{SubWindow, SubWindowBody, SubWindowDisplayMode, SubWindowHeader, SubWindowState},
};
pub use environment::VutEnvironment;
pub use events::{
    EmitOnActivate, EmitOnChange, LongPressEvent, LongPressTracker, OnEvent, VutEventsPlugin,
    WidgetEventExt,
};
pub use focus::{
    ActiveFocusScope, AutoTabIndexCounter, FocusActivate, FocusAxisCapture, FocusBumperStep,
    FocusCancel, FocusCandidate, FocusDirection, FocusManager, FocusRingStyle, FocusScope,
    FocusScopeStackRes, FocusStepValue, OnBlur, OnFocus, TabIndex, clear_focus,
    find_best_spatial_target, next_auto_tab_index, pop_focus_trap, push_focus_trap,
    reveal_focus_visible, set_focus, set_focus_from_pointer,
};
#[cfg(feature = "gamepad")]
pub use focus::{GamepadNavConfig, GamepadNavRepeatState};
pub use navigator::{
    HERO_TAG_MAX_BYTES, HeroTag, NavRoute, NavigateForward, NavigatePop, NavigatePopForced,
    NavigatePopToDepth, NavigatePopToRoot, NavigatePush, NavigateReplace, NavigateReset,
    NavigateSelectTab, Navigated, NavigationPopBlocked, NavigationPopGuard, Navigator,
    NavigatorCommandsExt, NavigatorConfig, NavigatorHost, NavigatorState, OnNavActionWidget,
    OnNavResultWidget, OnNavSimpleWidget, PopGuardSignalWidget, RouteContext, RouteResult,
    RouteSlot, Screen, SharedTransitionResolver, SplitMasterResizeHandle, SplitModeChanged,
    SplitNavigator, SplitNavigatorHost, VutNavigatorPlugin, WidgetNavigatorExt, WidgetScreenExt,
};
pub use persistence::{SaveRouteState, StateKey, VutState};
pub use portal::{
    ContextMenu, DropdownSelect, Modal, OverlayCameraTarget, OverlayRoot, OverlayViewportBounds,
    Portal, PortalAnchor, PortalBuilder, PortalSpawned, Toast, Tooltip, VutPortalPlugin,
};
pub use responsive::{
    ActiveDensity, ContainerQuery, HostEnvironment, HostInsets, ResponsiveStack,
    ResponsiveVisibility, RtlMirrorRow, SafeAreaNode, SystemThemeSync, TextDirectionRes,
    ViewportMetricsRes, VutResponsivePlugin, VutScaleSettings, VutStringsRes,
    current_density_tokens,
};
pub use scroll::{
    PullToRefreshEvent, PullToRefreshPhase, PullToRefreshState, ScrollState, ScrollView,
    VutScrollPlugin,
};
pub use signals::{
    BindableProp, OnChange, ScopedSignalObservers, Signal, SignalCommandsExt, SignalEq, SignalId,
    SignalWorldExt,
};
pub use size_group::{
    SizeGroupAxis, SizeGroupId, SizeGroupMember, VutSizeGroupPlugin, sync_size_groups,
};
#[cfg(feature = "glass")]
pub use style::GlassBg;
pub use style::{
    Bg, CompactInteractionPatch, HasModifier, IntoBgColor, IntoBgStops, IntoVutVal, Modifier,
    StatefulStyles, VutValExt, pct, px, vh, vw,
};
#[cfg(feature = "glass")]
pub use surfaces::{
    BackdropActivity, BackdropBlurHandle, BackdropRefreshMode, CameraBackdropBlur, GlassConfig,
    GlassSurface, GlassUiMaterial, GlassVibe, InsetShadowMaterial, InsetShadowSurface,
    SeeThroughSurface, compute_blur_mip_lod,
};
pub use surfaces::{
    ContourHitMask, ContourSurface, DynamicContourMaterial, IconUiMaterial, MaterialInternCache,
    ShimmerPaletteKey, ShimmerPool, ShimmerSurface, ShimmerUiMaterial, ShimmerUniform,
    StyledContourMaterial, StyledContourUniform, SubtreeOpacity, VutContourPlugin, VutIcon,
    VutIconSurface, VutSurfacesPlugin,
};
pub use theme::{
    ActiveTheme, BorderRole, InheritedThemeScope, InkRole, MoodThemeBlend, RadiusRole,
    SelectThemeId, SetActiveTheme, SurfaceRole, TactilePalette, ThemeAssetBinding, ThemeBlenderRes,
    ThemeFonts, ThemeManifestAsset, ThemeRegistryRes, ThemeScope, ThemeScopeTable, ThemeTokens,
    ThemedStyle, UiDisabled, UiSelected, snap_ui_text_glyphs_to_pixel_grid, tabular_font_features,
    tabular_text_font,
};
#[cfg(feature = "throttler")]
pub use throttler::{KeepAwake, VutAppThrottler};
pub use touch::{
    HapticRequest, InputModality, SwipeDismissible, TouchGestureArena, TouchGestureMessage,
    TouchTargetMinimum, VutTouchPlugin,
};
#[cfg(feature = "svg")]
pub use vector::{
    AnimatedVector, AnimatedVectorBuilder, AnimatedVectorPlayer, AnimatedVectorView,
    GpuVectorLayerSample, Svg, SvgAsset, SvgAssetLoader, SvgError, SvgFitMode, SvgIcon,
    SvgRasterCache, SvgSource, SvgSurface, TrackRepeat, VectorDocument, VectorGroup,
    VectorKeyframe, VectorNode, VectorPaint, VectorPath, VectorPlayback, VectorShape, VectorStroke,
    VectorTrack, VectorTrackChannel, ViewBox, VutVectorPlugin, vector_animations, vector_icons,
};
pub use viewport::{SyncCameraViewport, ViewportSyncPlugin};
pub use vut_core::{
    AdaptiveNavMode, AdaptiveOverlayMode, ButtonShape, ContourRimSpec, CornerEdges, DisplayFold,
    EdgeBackSwipeRecognizer, EdgeFadeSpec, EdgeSwipeOutcome, FoldAxis, FoldPosture, GlassVibeKind,
    GradientFillSpec, HeightClass, IconGlyph, InlineStr, KeyframeClip, KeyframePlayback,
    MotionPolicy, MotionPose, MotionPreset, MultiTabStacks, NavigationActionKind,
    OffsetInkShadowSpec, OpacityEnvelope, Orientation, PageTransitionKind, PageTransitionSpec,
    PoseKeyframe, PowerPacingPolicy, ProximityCalloutConfig, ProximityCalloutSolution,
    RedrawReason, ResponsiveColumns, RouteCodec, RouteEntry, RouteMotionVectors, RouteStack, SEG_A,
    SEG_B, SEG_C, SEG_D, SEG_DP, SEG_E, SEG_F, SEG_G, SavedRouteMetadata, SegmentDisplaySpec,
    ShapeContour, SimdVec4, SplitBreakpointState, SplitLayoutMode, SpringOklaba, SpringPropagator,
    SpringSpec, SpringState, SpringVec4, StackTransition, StaggerPlan, StylizedSurfaceSpec,
    SurfacePatternSpec, SurfaceSkin, ViewportBreakpointState, ViewportMetrics, WidthClass,
    encode_seven_segment_ascii, encode_seven_segment_digit, smooth_screen_anchor,
    solve_proximity_callout, split_viewport_around_fold, step_spring_vec4_batch,
};
pub use vut_derive::VutWidget;
pub use widget::{
    ChainTuple, EitherTuple, EitherWidget, NilWidget, VutCommandsExt, Widget, WidgetExt,
    WidgetTuple, WidgetVec, for_each,
};
#[cfg(feature = "markdown")]
pub use widgets::markdown::{
    MarkdownAlertKind, MarkdownAlign, MarkdownBlock, MarkdownCodeCopied, MarkdownDocument,
    MarkdownFrontmatter, MarkdownHeadingLevel, MarkdownInline, MarkdownLinkClicked,
    MarkdownListItem, MarkdownView, MarkdownViewState, MdTmplHeader, MdTmplParamEntry,
    MdTmplTypeEntry, VutMarkdownPlugin, parse_markdown, parse_markdown_template_body,
};
#[cfg(feature = "md-tmpl")]
pub use widgets::markdown::{
    MdTmplContext, MdTmplRenderError, MdTmplTemplate, MdTmplValue, parse_md_tmpl_header,
    render_md_tmpl_typed, render_md_tmpl_with_context,
};
pub use widgets::{
    encoder::{Encoder, EncoderDoubleClicked, EncoderDragEnded, EncoderState},
    fader::{Fader, FaderState},
    filter_bar::{FilterBar, FilterBarState, FilterItem},
    grid::{Grid, GridState},
    hud::{
        ArcGauge, ArcGaugeState, CompassBar, CompassBarState, CompassPoi, CooldownIcon,
        CooldownIconState, CooldownTriggered, HudAutoFade, InputPromptBadge, InputPromptBadgeState,
        InputPromptBinding, InventoryChanged, InventoryGrid, InventoryGridState, InventoryItem,
        ItemRarity, KeybindCapture, KeybindCaptureState, KeybindChanged, KeybindMap, KeybindValue,
        MinimapBlip, MinimapFrame, MinimapFrameState, MinimapOrientation, ResourceBar,
        ResourceBarState, ResourceBarTone, SEGMENT_DISPLAY_UNIFORM_BYTES, SegmentClockBlink,
        SegmentDisplay, SegmentDisplayMaterial, SegmentDisplaySurface, SegmentDisplayUniform,
        SubtitleBox, SubtitleBoxMarker, SubtitleEntry, SubtitleQueue, SubtitleScale, TelemetryHud,
        TelemetryHudParts, TelemetryHudState, TouchActionButton, TouchActionButtonState,
        TouchActionEvent, VirtualJoystick, VirtualJoystickMode, VirtualJoystickMoved,
        VirtualJoystickState, VutHudWidgetsPlugin, VutSegmentDisplayPlugin, WorldProximityCallout,
        WorldProximityCalloutHint, WorldProximityCalloutState, WorldProximityCalloutTitle,
        WorldSpaceMarker, WorldSpaceMarkerState, animate_segment_clock_blinks,
        default_telemetry_contour, sync_segment_display_materials, sync_telemetry_huds,
        update_hud_auto_fade, update_world_proximity_callouts,
    },
    input_control::{
        DirectEntryBadge, DirectEntryText, DirectNumericEntry, is_any_direct_numeric_entry_active,
        parse_direct_numeric_value,
    },
    machined_button::{MachinedButton, MachinedButtonState},
    mobile::{
        AlertDialog, AlertDialogResult, AlertDialogState, AlertDialogTone, AppBar,
        AppBarBackPressed, Avatar, AvatarSize, AvatarStatus, Carousel, CarouselPageChanged,
        CarouselState, DatePicker, DatePickerState, DateSelected, EmptyState, ListTile,
        ListTileActivated, ListTileTrailing, PullToRefreshBar, PullToRefreshIndicator, SearchBar,
        SearchBarChanged, SearchBarState, Select, SelectChanged, SelectOption, SelectState,
        Spinner, SpinnerKind, SpinnerState, Stepper, StepperChanged, StepperState, TextArea,
        TextAreaState, TextAreaSubmitted, TimePicker, TimePickerState, TimeSelected,
        ToastActionTriggered, ToastHost, ToastHostMarker, ToastQueue, ToastRequest, ToastSeverity,
        VutMobileWidgetsPlugin,
    },
    modern::{
        Accordion, AccordionState, AdaptiveScaffold, AdaptiveScaffoldState, BodyText, BottomSheet,
        BottomSheetState, Checkbox, CheckboxState, ColorPicker, ColorPickerState, DataTable,
        DataTableColumn, DataTableSelectionChanged, DataTableSelectionMode, DataTableSortDirection,
        DataTableState, Drawer, DrawerSide, DrawerState, Heading, IconButton, NavItem,
        NavigationBar, NavigationItemReselected, NavigationRail, NavigationState, NumericReadout,
        RangeSlider, RangeSliderState, SegmentedControl, SegmentedControlState, Skeleton, Surface,
        TreeItemSpec, TreeView, UiButton, UiButtonState,
    },
    phantom_spacer::PhantomSpacer,
    radial_menu::{
        RadialGeometry, RadialItem, RadialMenu, RadialMenuCancel, RadialMenuPageChanged,
        RadialMenuSelect, RadialMenuState, RadialPage,
    },
    radio_group::{RadioButtonMarker, RadioGroup, RadioGroupState},
    slider::{Slider, SliderFillMode, SliderOrientation, SliderState},
    spacer::Spacer,
    tabs::{Tabs, TabsState},
    text_input::{TextInput, TextInputState, VutClipboard, is_any_text_input_focused},
    toggle_switch::{ToggleSwitch, ToggleSwitchState},
};

/// Configuration controlling how [`VutPlugin`] / [`VutGamePlugin`] initializes ECS subsystems.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VutPluginConfig {
    /// When `true`, attaches legacy `Transform` + `GlobalTransform` to every spawned `Node`.
    /// Real-time 60 FPS games should set this to `false` to rely directly on Bevy `0.20`
    /// `UiGlobalTransform` with zero archetype bloat.
    pub attach_3d_transforms_to_nodes: bool,
    /// When `true` (and compiled with `feature = "throttler"`), registers idle low-power
    /// window throttling for desktop studio tools. Always keep `false` for continuous games.
    pub enable_idle_throttler: bool,
}

impl VutPluginConfig {
    /// Default configuration for desktop studio and DAW applications.
    #[must_use]
    pub const fn studio() -> Self {
        Self {
            attach_3d_transforms_to_nodes: true,
            enable_idle_throttler: true,
        }
    }

    /// Lean continuous-frame configuration for real-time 3D/2D games (desktop, web, mobile).
    #[must_use]
    pub const fn game() -> Self {
        Self {
            attach_3d_transforms_to_nodes: false,
            enable_idle_throttler: false,
        }
    }

    fn install(self, app: &mut App) {
        // Idempotently ensure baseline time & input resources/messages exist so VUT plugins
        // run cleanly in minimal headless ECS tests that omit `TimePlugin`/`InputPlugin`.
        app.init_resource::<Time>()
            .init_resource::<ButtonInput<KeyCode>>()
            .add_message::<bevy::input::mouse::MouseWheel>()
            .add_message::<TouchInput>()
            .add_message::<Ime>();
        if self.attach_3d_transforms_to_nodes {
            app.add_observer(ensure_node_global_transform);
        }
        if !app.is_plugin_added::<VutBoundsPlugin>() {
            app.add_plugins(VutBoundsPlugin);
        }
        app.add_plugins(widgets::VutWidgetsPlugin);
        app.add_plugins(VutSizeGroupPlugin);
        app.add_plugins(persistence::VutPersistencePlugin);
        app.add_plugins(VutEventsPlugin);
        app.add_plugins(ViewportSyncPlugin);
        app.add_plugins(focus::VutFocusPlugin);
        app.add_plugins(animations::VutAnimationPlugin);
        app.add_plugins(VutNavigatorPlugin);
        app.add_plugins(VutBinderPlugin);
        app.add_plugins(VutConditionalsPlugin);
        app.add_plugins(VutPortalPlugin);
        app.add_plugins(states::VutStatesPlugin);
        #[cfg(feature = "throttler")]
        if self.enable_idle_throttler {
            app.add_plugins(throttler::VutThrottlerPlugin);
        }
        app.add_plugins(drag_drop::VutDragDropPlugin);
        app.add_plugins(VutDockingPlugin);
        app.add_plugins(VutScrollPlugin);
        app.add_plugins(VutA11yPlugin);
        app.add_plugins(VutResponsivePlugin);
        app.add_plugins(VutTouchPlugin);
        app.add_plugins(theme::VutThemePlugin);
        app.add_plugins(VutSurfacesPlugin);
        #[cfg(feature = "svg")]
        app.add_plugins(VutVectorPlugin);
    }
}

impl Default for VutPluginConfig {
    fn default() -> Self {
        Self::studio()
    }
}

/// Standard VUT plugin registering all enabled UI subsystems (studio defaults).
#[derive(Debug, Default, Clone, Copy)]
pub struct VutPlugin;

impl Plugin for VutPlugin {
    fn build(&self, app: &mut App) {
        VutPluginConfig::studio().install(app);
    }
}

/// Real-time game VUT plugin omitting idle frame throttling and global 3D `Node` transform hooks.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutGamePlugin;

impl Plugin for VutGamePlugin {
    fn build(&self, app: &mut App) {
        VutPluginConfig::game().install(app);
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn ensure_node_global_transform(
    trigger: On<'_, '_, Add<Node>>,
    mut commands: Commands<'_, '_>,
    has_gt: Query<'_, '_, (), With<GlobalTransform>>,
) {
    let entity = trigger.entity;
    if !has_gt.contains(entity) {
        commands
            .entity(entity)
            .try_insert((Transform::default(), GlobalTransform::default()));
    }
}
