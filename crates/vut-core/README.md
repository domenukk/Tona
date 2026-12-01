# `vut-core`

Pure `#![no_std]` + `alloc`, `#![forbid(unsafe_code)]` foundation for the [`vut`](https://github.com/domenukk/vibevy/blob/main/crates/vut/README.md) cross-platform UI toolkit.

## Capabilities

- **Color & Contrast (`color`)**: `sRGB`, linear, `OKLab`, and `OKLCH` conversions via `libm`, WCAG 2.2 contrast ratios, APCA lightness contrast, and automatic contrast enforcement.
- **SVG & Animated Vector Graphics (`vector`, `svg` feature)**: `#![no_std]` W3C SVG parser and serializer (`kurbo`, `svgtypes`, `roxmltree`), gradients, clip paths, `currentColor`, SMIL `<animate>` and `<animateTransform>`, typed Bodymovin/Lottie JSON import, fluent `AnimatedVector::builder`, GPU-compositor layer extraction (`can_use_gpu_compositor` / `sample_gpu_compositor`), exact arc-length `StrokeTrim`, 4-lane SIMD cubic Bezier path morphing, `OKLab` color interpolation, and `MotionPolicy` handling.
- **2D SDF Contours, Opacity Ramps & Shaders (`contour`)**: 16 analytical 2D SDF `ShapeContour` silhouettes (including C1-filleted rounded corners on gapped `AnnularSector` pie wedges), `GradientFillSpec` (`Linear`, `Radial`, `Conic`, `Aurora`, `Caustic`, `Pulse`, plus directional and radial `to_opaque` ramps), `GlassOpacityRamp` (`None`, `Linear`, `Radial`), `StylizedSurfaceSpec` (`<= 244 B`), directional `EdgeFadeSpec`, and safe content padding.
- **Pluggable 3-Tier Design Tokens (`tokens`)**: OKLCH seed generator, 13 WCAG-audited presets (11 studio/glass/accessibility themes plus `mobile_native_light` and `mobile_native_dark`), external manifests with `extends` inheritance in `.theme.json`, `.theme.ron`, and W3C Design Tokens (`.tokens.json`), `ButtonShape`, `CornerEdges`, `ThemeExtension`, and N-anchor `ThemeBlender`.
- **SIMD & Physics Motion (`motion`)**: Closed-form velocity-preserving `SpringState`, `SpringPropagator`, 4-lane hardware SIMD `SpringVec4` (`step_spring_vec4_batch`), perceptual `OKLab` `SpringOklaba`, declarative `MotionPose` / `MotionPreset` / `KeyframeClip`, non-overlapping `OpacityEnvelope`, cubic Bezier curves, `MotionPolicy` (`Full`/`Reduced`/`None`), `PresencePhase`, `StaggerPlan`, and `FlipDelta`.
- **Screen Navigation (`navigation`)**: Non-empty `#![no_std]` `RouteStack<R>` (`push`, `pop`, `go_forward` redo stack, `pop_to_root`, `pop_until`, `replace`, `reset`, `RouteCodec` URI deep-link codec, per-entry `SavedRouteMetadata`), `MultiTabStacks<R>`, hysteresis-stabilized `SplitBreakpointState` (`Stacked` vs `SideBySide`), directional RTL-aware `PageTransitionSpec` (`HorizontalSlide`, `VerticalSheet`, `modal_sheet()`, `FadeThrough`, `SharedAxisX`, `SharedAxisY`, `SharedAxisScale`, `Crossfade`, `Instant`), and `EdgeBackSwipeRecognizer`.
- **Game HUD, Energy Pacing, Calendar & Stack Strings (`hud`, `calendar`, `inline_str`)**: `PowerPacingPolicy` (including strict zero-redraw `EventDriven` sleep and diagnostic `RedrawReason`), thumbstick deadzone & circular clamping, 3D-to-2D screen-edge markers, close-range `ProximityCalloutConfig` solvers, 7-segment display bitmasks (`SegmentDisplaySpec`), compass degree normalization (`normalize_degrees`), damage trail & cooldown timers, `CivilDate`/`CivilTime` Gregorian calendars, stack-allocated `InlineStr<N>`, and windowed RGBA SSIM image comparison.
- **Responsive, Foldable, DPI & Multi-Touch (`responsive`, `gestures`)**: `UiScale`-aware `ViewportMetrics` (`from_window_scaled`), `ViewportBreakpointState` (`6 dp` hysteresis), foldable display posture & hinge segmentation (`DisplayFold`, `FoldPosture`, `FoldAxis`, `split_viewport_around_fold`), gap-aware `ResponsiveColumns` (`AutoFit`, `ByClass`, `Fixed` with `4 dp` hysteresis), `SafeAreaInsets`, `SoftwareKeyboardInset`, quantized fluid `rem`, hinge-safe collision-flipping `solve_portal_placement`, `48 dp` `HitSlop`, and multi-touch gesture solvers.
- **Focus, Screen Readers & BiDi (`focus`, `a11y`, `i18n`)**: `FocusScopeStack` modal trap & return-focus stack, roving tabindex, 2D spatial traversal, direct `accesskit::Node` projection (`A11yNodeFlags`, `FocusRingVisibility`), live-region queue, logical `Ltr`/`Rtl` mirroring, and pluggable `VutStrings`.
- **Optional Headless Layout (`layout` feature)**: `#![no_std]` `taffy` Flexbox/Grid solver emitting renderer-agnostic `UiDrawCommand` buffers.
- **Optional Markdown IR & `md-tmpl` Bridge (`markdown`, `md-tmpl` features)**: `#![no_std]` typed `MarkdownDocument` IR, frontmatter & template-tag splitters, `AccessKit` plain-text projection, and `md-tmpl-core` typed `.tmpl.md` parsing/rendering.

## Verification

```bash
cargo test -p vut-core --all-features -- --test-threads=2
cargo check -p vut-core --no-default-features --features alloc,svg,json,dtcg,ron,layout,markdown,md-tmpl --target thumbv7em-none-eabihf
```

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](./LICENSE-MIT), [LICENSE-APACHE](./LICENSE-APACHE)).
