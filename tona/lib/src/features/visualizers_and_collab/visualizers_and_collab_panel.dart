import 'package:flutter/material.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/icons/tona_icons.dart';
import '../../core/models/studio_models.dart' show VideoStageLens;
import '../preferences/theme_manager.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

/// 16 composable GPU compute scenes (`0..=15`) in `crates/tona-video` (`Track AK.1`).
enum TonaVideoScenePreset {
  cyberpunkDefault('#cyberpunk_default', 'cyberpunk_default', 'Cyberpunk'),
  studioAnalyzer('#studio_analyzer', 'studio_analyzer', 'Analyzer'),
  minimalScope('#minimal_scope', 'minimal_scope', 'Minimal'),
  kaleidoMandala('#kaleido_mandala', 'kaleido_mandala', 'Kaleido'),
  neonTunnel('#neon_tunnel', 'neon_tunnel', 'Neon Tunnel'),
  liquidPlasma('#liquid_plasma', 'liquid_plasma', 'Liquid Plasma'),
  retroCrt('#retro_crt', 'retro_crt', 'Retro CRT'),
  particleNebula('#particle_nebula', 'particle_nebula', 'Particle Nebula'),
  synthwaveCanyon('#synthwave_canyon', 'synthwave_canyon', 'Synthwave'),
  voronoiCells('#voronoi_cells', 'voronoi_cells', 'Voronoi Cells'),
  attractorRings('#attractor_rings', 'attractor_rings', 'Attractor Rings'),
  eventHorizon('#event_horizon', 'event_horizon', 'Event Horizon'),
  cyberCityRain('#cyber_city_rain', 'cyber_city_rain', 'Cyber City Rain'),
  crystalCavern('#crystal_cavern', 'crystal_cavern', 'Crystal Cavern'),
  solarEclipse('#solar_eclipse', 'solar_eclipse', 'Solar Eclipse'),
  lotusZenGarden('#lotus_zen_garden', 'lotus_zen_garden', 'Lotus Zen Garden');

  const TonaVideoScenePreset(this.tag, this.id, this.label);

  final String tag;
  final String id;
  final String label;

  static TonaVideoScenePreset fromTag(String raw) {
    final clean = raw.trim().replaceAll('#', '');
    for (final preset in TonaVideoScenePreset.values) {
      if (preset.id == clean) return preset;
    }
    return TonaVideoScenePreset.cyberpunkDefault;
  }
}

/// Orthogonal spectrum stage modes for `VideoOut` (`Track AK.1`).
enum TonaVideoSpectrumMode {
  presetDefault('#preset_default', 'preset_default', 'Default'),
  off('#off', 'off', 'Off'),
  barsBottom('#bars_bottom', 'bars_bottom', 'Bars Bottom'),
  horizonWaterfall('#horizon_waterfall', 'horizon_waterfall', 'Waterfall'),
  hudMeters('#hud_meters', 'hud_meters', 'HUD Meters'),
  polarRing('#polar_ring', 'polar_ring', 'Polar Ring');

  const TonaVideoSpectrumMode(this.tag, this.id, this.label);

  final String tag;
  final String id;
  final String label;

  static TonaVideoSpectrumMode fromTag(String raw) {
    final clean = raw.trim().replaceAll('#', '').toLowerCase();
    for (final mode in TonaVideoSpectrumMode.values) {
      if (mode.id == clean) return mode;
    }
    return switch (clean) {
      'none' || 'hidden' => TonaVideoSpectrumMode.off,
      'horizon_bars' ||
      'bottom_flame' ||
      'flame' => TonaVideoSpectrumMode.barsBottom,
      'waterfall' ||
      'studio_analyzer' ||
      'analyzer' => TonaVideoSpectrumMode.horizonWaterfall,
      'top_hud' || 'hud' || 'telemetry' => TonaVideoSpectrumMode.hudMeters,
      'mirror_eq' || 'mirror' => TonaVideoSpectrumMode.polarRing,
      _ => TonaVideoSpectrumMode.presetDefault,
    };
  }
}

/// Orthogonal oscilloscope stage modes for `VideoOut` (`Track AK.1`).
enum TonaVideoScopeMode {
  presetDefault('#preset_default', 'preset_default', 'Default'),
  off('#off', 'off', 'Off'),
  ribbon('#ribbon', 'ribbon', 'Ribbon'),
  lissajousXy('#lissajous_xy', 'lissajous_xy', 'Lissajous XY'),
  octagonPortal('#octagon_portal', 'octagon_portal', 'Octagon Portal'),
  orbitalRing('#orbital_ring', 'orbital_ring', 'Orbital Ring');

  const TonaVideoScopeMode(this.tag, this.id, this.label);

  final String tag;
  final String id;
  final String label;

  static TonaVideoScopeMode fromTag(String raw) {
    final clean = raw.trim().replaceAll('#', '').toLowerCase();
    for (final mode in TonaVideoScopeMode.values) {
      if (mode.id == clean) return mode;
    }
    return switch (clean) {
      'none' || 'hidden' => TonaVideoScopeMode.off,
      'ribbon_3d' || 'horizon_wave' => TonaVideoScopeMode.ribbon,
      'full_lissajous' || 'lissajous' || 'xy' => TonaVideoScopeMode.lissajousXy,
      'portal_octagon' ||
      'octagon' ||
      'portal' => TonaVideoScopeMode.octagonPortal,
      'circular_halo' || 'halo' || 'ring' => TonaVideoScopeMode.orbitalRing,
      _ => TonaVideoScopeMode.presetDefault,
    };
  }
}

/// Orthogonal shader color themes for `VideoOut` (`Track AK.1`).
enum TonaVideoColorTheme {
  presetDefault('#preset_default', 'preset_default', 'Default'),
  cyberpunk('#cyberpunk', 'cyberpunk', 'Cyberpunk'),
  outrun('#outrun', 'outrun', 'Outrun'),
  solarGold('#solar_gold', 'solar_gold', 'Solar Gold'),
  acidEmerald('#acid_emerald', 'acid_emerald', 'Acid Emerald'),
  bioluminescent('#bioluminescent', 'bioluminescent', 'Bioluminescent'),
  infrared('#infrared', 'infrared', 'Infrared'),
  monochrome('#monochrome', 'monochrome', 'Monochrome');

  const TonaVideoColorTheme(this.tag, this.id, this.label);

  final String tag;
  final String id;
  final String label;

  static TonaVideoColorTheme fromTag(String raw) {
    final clean = raw.trim().replaceAll('#', '');
    for (final theme in TonaVideoColorTheme.values) {
      if (theme.id == clean) return theme;
    }
    return TonaVideoColorTheme.presetDefault;
  }
}

/// Orthogonal mirror symmetry modes for `VideoOut` (`Track AK.1`).
enum TonaVideoMirrorMode {
  none('#none', 'none', 'None'),
  horizontal('#horizontal', 'horizontal', 'Horizontal'),
  vertical('#vertical', 'vertical', 'Vertical'),
  quad('#quad', 'quad', 'Quad');

  const TonaVideoMirrorMode(this.tag, this.id, this.label);

  final String tag;
  final String id;
  final String label;

  static TonaVideoMirrorMode fromTag(String raw) {
    final clean = raw.trim().replaceAll('#', '');
    for (final mode in TonaVideoMirrorMode.values) {
      if (mode.id == clean) return mode;
    }
    return TonaVideoMirrorMode.none;
  }
}

/// Immutable state of the 16-Preset GPU `tona_video` Stage & Shader Macros (`Track AK.1`).
@immutable
class TonaVideoStageState {
  const TonaVideoStageState({
    this.scene = TonaVideoScenePreset.cyberpunkDefault,
    this.spectrumMode = TonaVideoSpectrumMode.presetDefault,
    this.scopeMode = TonaVideoScopeMode.presetDefault,
    this.colorTheme = TonaVideoColorTheme.presetDefault,
    this.mirrorMode = TonaVideoMirrorMode.none,
    this.bloom = 0.45,
    this.kaleidoscope = 0.0,
    this.reactivity = 0.75,
    this.zoom = 1.0,
    this.aberration = 0.15,
    this.strobe = 0.0,
  });

  static const TonaVideoStageState initial = TonaVideoStageState();

  final TonaVideoScenePreset scene;
  final TonaVideoSpectrumMode spectrumMode;
  final TonaVideoScopeMode scopeMode;
  final TonaVideoColorTheme colorTheme;
  final TonaVideoMirrorMode mirrorMode;
  final double bloom;
  final double kaleidoscope;
  final double reactivity;
  final double zoom;
  final double aberration;
  final double strobe;

  TonaVideoStageState copyWith({
    TonaVideoScenePreset? scene,
    TonaVideoSpectrumMode? spectrumMode,
    TonaVideoScopeMode? scopeMode,
    TonaVideoColorTheme? colorTheme,
    TonaVideoMirrorMode? mirrorMode,
    double? bloom,
    double? kaleidoscope,
    double? reactivity,
    double? zoom,
    double? aberration,
    double? strobe,
  }) {
    return TonaVideoStageState(
      scene: scene ?? this.scene,
      spectrumMode: spectrumMode ?? this.spectrumMode,
      scopeMode: scopeMode ?? this.scopeMode,
      colorTheme: colorTheme ?? this.colorTheme,
      mirrorMode: mirrorMode ?? this.mirrorMode,
      bloom: (bloom ?? this.bloom).clamp(0.0, 1.0),
      kaleidoscope: (kaleidoscope ?? this.kaleidoscope).clamp(0.0, 1.0),
      reactivity: (reactivity ?? this.reactivity).clamp(0.0, 1.0),
      zoom: (zoom ?? this.zoom).clamp(0.25, 4.0),
      aberration: (aberration ?? this.aberration).clamp(0.0, 1.0),
      strobe: (strobe ?? this.strobe).clamp(0.0, 1.0),
    );
  }

  /// Projects a Rust AST [VideoStageLens] directly into a [TonaVideoStageState] (`M41.9`).
  static TonaVideoStageState fromLens(
    VideoStageLens? stageLens, {
    TonaVideoStageState fallback = TonaVideoStageState.initial,
  }) {
    if (stageLens == null) return fallback;
    return fallback.copyWith(
      scene:
          stageLens.scene != null
              ? TonaVideoScenePreset.fromTag(stageLens.scene!)
              : null,
      spectrumMode:
          stageLens.spectrumMode != null
              ? TonaVideoSpectrumMode.fromTag(stageLens.spectrumMode!)
              : null,
      scopeMode:
          stageLens.scopeMode != null
              ? TonaVideoScopeMode.fromTag(stageLens.scopeMode!)
              : null,
      colorTheme:
          stageLens.colorTheme != null
              ? TonaVideoColorTheme.fromTag(stageLens.colorTheme!)
              : null,
      mirrorMode:
          stageLens.mirrorMode != null
              ? TonaVideoMirrorMode.fromTag(stageLens.mirrorMode!)
              : null,
      bloom: stageLens.bloom,
      kaleidoscope: stageLens.kaleidoscope,
      reactivity: stageLens.reactivity,
      zoom: stageLens.zoom,
      aberration: stageLens.aberration,
      strobe: stageLens.strobe,
    );
  }
}

/// Interactive 16-Preset GPU `tona_video` Stage Viewport & `RenderSubsystemMask`
/// Auto-Pruning Deck (`Track AK.1`).
class TonaVideoStageDeckPanel extends StatelessWidget {
  const TonaVideoStageDeckPanel({required this.controller, super.key});

  final TonaStudioController controller;

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        controller,
        controller.themeManager,
        StudioThemeScope.maybeOf(context)?.themeManager,
      ]),
      builder: (BuildContext context, _) {
        final stage =
            controller.lens.videoStage != null
                ? TonaVideoStageState.fromLens(
                  controller.lens.videoStage!,
                  fallback: controller.videoStageState,
                )
                : controller.videoStageState;
        final isExpanded = controller.visualizerDeckExpanded;
        final rawTheme = controller.themeManager.theme;
        final scope = StudioThemeScope.maybeOf(context);
        bool isLight(StudioThemeData t) =>
            t.mode == StudioThemeMode.abletonLight ||
            t.background.computeLuminance() > 0.45;
        final scopeMgrTheme = scope?.themeManager?.theme;
        final rawScopeTheme = scope?.theme;
        final scopedTheme =
            (scopeMgrTheme != null &&
                    (isLight(scopeMgrTheme) ||
                        (rawScopeTheme != null &&
                            rawScopeTheme.background.computeLuminance() <=
                                0.45)))
                ? scopeMgrTheme
                : (rawScopeTheme ?? scopeMgrTheme);
        final studioTheme =
            (!isLight(rawTheme) &&
                    scopedTheme != null &&
                    (isLight(scopedTheme) || scopedTheme.mode != rawTheme.mode))
                ? scopedTheme
                : ((scopeMgrTheme != null && isLight(scopeMgrTheme))
                    ? scopeMgrTheme
                    : rawTheme);
        final isLightMode = isLight(studioTheme);
        final activeCyan =
            isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;

        return StudioThemeScope(
          theme: studioTheme,
          themeManager: scope?.themeManager ?? controller.themeManager,
          child: Container(
            key: const Key('tona_video_stage_deck_panel'),
            padding: const EdgeInsets.symmetric(
              horizontal: 10.0,
              vertical: 6.0,
            ),
            decoration: BoxDecoration(
              color: studioTheme.surface,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: SingleChildScrollView(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: <Widget>[
                  Row(
                    children: <Widget>[
                      Expanded(
                        child: Align(
                          alignment: Alignment.centerLeft,
                          child: GestureDetector(
                            behavior: HitTestBehavior.opaque,
                            onDoubleTap:
                                () => controller.updateVideoOutStage(
                                  TonaVideoStageState.initial,
                                ),
                            child: Container(
                              key: const Key('tona_video_deck_title_badge'),
                              height: 24.0,
                              padding: const EdgeInsets.symmetric(
                                horizontal: 7.5,
                              ),
                              decoration: BoxDecoration(
                                color: Colors.transparent,
                                borderRadius: BorderRadius.circular(5.0),
                              ),
                              child: Center(
                                widthFactor: 1.0,
                                child: Row(
                                  mainAxisSize: MainAxisSize.min,
                                  children: <Widget>[
                                    TonaSvgIcon(
                                      TonaIcon.monitor,
                                      size: 13.0,
                                      color: studioTheme.secondaryText,
                                    ),
                                    const SizedBox(width: 5.5),
                                    Flexible(
                                      child: Text(
                                        'Video Stage · ${stage.scene.label}',
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: TextStyle(
                                          fontFamily:
                                              AppConstants.monoFontFamily,
                                          fontSize: 10.5,
                                          height: 1.0,
                                          fontWeight: FontWeight.w600,
                                          letterSpacing: 0.3,
                                          fontFeatures: const <FontFeature>[
                                            FontFeature.tabularFigures(),
                                          ],
                                          color: studioTheme.primaryText,
                                        ),
                                      ),
                                    ),
                                  ],
                                ),
                              ),
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(width: 6.0),
                      TonaZeroLatencyTap.ink(
                        gestureKey: const Key(
                          'visualizer_deck_collapse_toggle',
                        ),
                        onTap:
                            () => controller.setVisualizerDeckExpanded(
                              !isExpanded,
                            ),
                        onDoubleTap: () {
                          controller.setVisualizerDeckExpanded(true);
                          controller.updateVideoOutStage(
                            TonaVideoStageState.initial,
                          );
                        },
                        borderRadius: BorderRadius.circular(5.0),
                        child: Container(
                          key: const Key('visualizer_deck_collapse_badge'),
                          height: 24.0,
                          padding: const EdgeInsets.symmetric(horizontal: 7.0),
                          decoration: BoxDecoration(
                            color: studioTheme.interactiveSurface,
                            borderRadius: BorderRadius.circular(5.0),
                          ),
                          child: Center(
                            widthFactor: 1.0,
                            child: Row(
                              mainAxisSize: MainAxisSize.min,
                              children: <Widget>[
                                TonaSvgIcon(
                                  isExpanded
                                      ? TonaIcon.chevronUp
                                      : TonaIcon.chevronDown,
                                  size: 12.0,
                                  color: studioTheme.secondaryText,
                                ),
                                const SizedBox(width: 4.0),
                                Text(
                                  isExpanded
                                      ? 'Collapse Stage'
                                      : 'Expand Stage',
                                  style: TextStyle(
                                    fontFamily: AppConstants.monoFontFamily,
                                    fontSize: 10.0,
                                    height: 1.0,
                                    fontWeight: FontWeight.w600,
                                    fontFeatures: const <FontFeature>[
                                      FontFeature.tabularFigures(),
                                    ],
                                    color: studioTheme.secondaryText,
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ),
                      ),
                    ],
                  ),
                  if (isExpanded) ...<Widget>[
                    const SizedBox(height: 6.0),
                    // 1. All 16 GPU Scene Presets (#cyberpunk_default .. #lotus_zen_garden)
                    Wrap(
                      spacing: 4.0,
                      runSpacing: 4.0,
                      children: <Widget>[
                        for (final preset in TonaVideoScenePreset.values)
                          TonaZeroLatencyTap.ink(
                            gestureKey: Key('video_preset_pill_${preset.id}'),
                            onTap:
                                () => controller.updateVideoOutStage(
                                  stage.copyWith(scene: preset),
                                ),
                            onDoubleTap:
                                () => controller.updateVideoOutStage(
                                  stage.copyWith(
                                    scene:
                                        TonaVideoScenePreset.cyberpunkDefault,
                                  ),
                                ),
                            borderRadius: BorderRadius.circular(5.0),
                            child: Container(
                              key: Key('video_preset_badge_${preset.id}'),
                              height: 24.0,
                              padding: const EdgeInsets.symmetric(
                                horizontal: 7.0,
                              ),
                              decoration: BoxDecoration(
                                color:
                                    stage.scene == preset
                                        ? activeCyan.withValues(
                                          alpha: isLightMode ? 0.14 : 0.22,
                                        )
                                        : studioTheme.interactiveSurface,
                                borderRadius: BorderRadius.circular(5.0),
                                border:
                                    stage.scene == preset
                                        ? Border.all(
                                          color: activeCyan,
                                          width: 0.8,
                                        )
                                        : null,
                              ),
                              child: Center(
                                widthFactor: 1.0,
                                child: Text(
                                  preset.label,
                                  style: TextStyle(
                                    fontFamily: AppConstants.monoFontFamily,
                                    fontSize: 10.0,
                                    height: 1.0,
                                    fontWeight:
                                        stage.scene == preset
                                            ? FontWeight.w600
                                            : FontWeight.w500,
                                    fontFeatures: const <FontFeature>[
                                      FontFeature.tabularFigures(),
                                    ],
                                    color:
                                        stage.scene == preset
                                            ? activeCyan
                                            : studioTheme.secondaryText,
                                  ),
                                ),
                              ),
                            ),
                          ),
                      ],
                    ),
                    const SizedBox(height: 5.0),
                    // 2. Orthogonal Stage Selector Pills (spectrum_mode, scope_mode, color_theme, mirror_mode)
                    _buildModeScrollRow(
                      'Spectrum:',
                      studioTheme,
                      <Widget>[
                        for (final spec in TonaVideoSpectrumMode.values)
                          _buildStageTagPill(
                            key: Key('video_spectrum_mode_${spec.id}'),
                            label: spec.label,
                            selected: stage.spectrumMode == spec,
                            accent: AppConstants.accentTeal,
                            studioTheme: studioTheme,
                            isLightMode: isLightMode,
                            onTap:
                                () => controller.updateVideoOutStage(
                                  stage.copyWith(spectrumMode: spec),
                                ),
                            onDoubleTap:
                                () => controller.updateVideoOutStage(
                                  stage.copyWith(
                                    spectrumMode:
                                        TonaVideoSpectrumMode.presetDefault,
                                  ),
                                ),
                          ),
                      ],
                      onResetRow:
                          () => controller.updateVideoOutStage(
                            stage.copyWith(
                              spectrumMode: TonaVideoSpectrumMode.presetDefault,
                            ),
                          ),
                    ),
                    const SizedBox(height: 4.0),
                    _buildModeScrollRow(
                      'Scope:',
                      studioTheme,
                      <Widget>[
                        for (final scope in TonaVideoScopeMode.values)
                          _buildStageTagPill(
                            key: Key('video_scope_mode_${scope.id}'),
                            label: scope.label,
                            selected: stage.scopeMode == scope,
                            accent: AppConstants.accentCyan,
                            studioTheme: studioTheme,
                            isLightMode: isLightMode,
                            onTap:
                                () => controller.updateVideoOutStage(
                                  stage.copyWith(scopeMode: scope),
                                ),
                            onDoubleTap:
                                () => controller.updateVideoOutStage(
                                  stage.copyWith(
                                    scopeMode: TonaVideoScopeMode.presetDefault,
                                  ),
                                ),
                          ),
                      ],
                      onResetRow:
                          () => controller.updateVideoOutStage(
                            stage.copyWith(
                              scopeMode: TonaVideoScopeMode.presetDefault,
                            ),
                          ),
                    ),
                    const SizedBox(height: 4.0),
                    _buildModeScrollRow(
                      'Theme:',
                      studioTheme,
                      <Widget>[
                        for (final theme in TonaVideoColorTheme.values)
                          _buildStageTagPill(
                            key: Key('video_color_theme_${theme.id}'),
                            label: theme.label,
                            selected: stage.colorTheme == theme,
                            accent: AppConstants.accentAmber,
                            studioTheme: studioTheme,
                            isLightMode: isLightMode,
                            onTap:
                                () => controller.updateVideoOutStage(
                                  stage.copyWith(colorTheme: theme),
                                ),
                            onDoubleTap:
                                () => controller.updateVideoOutStage(
                                  stage.copyWith(
                                    colorTheme:
                                        TonaVideoColorTheme.presetDefault,
                                  ),
                                ),
                          ),
                      ],
                      onResetRow:
                          () => controller.updateVideoOutStage(
                            stage.copyWith(
                              colorTheme: TonaVideoColorTheme.presetDefault,
                            ),
                          ),
                    ),
                    const SizedBox(height: 4.0),
                    _buildModeScrollRow(
                      'Mirror:',
                      studioTheme,
                      <Widget>[
                        for (final mirror in TonaVideoMirrorMode.values)
                          _buildStageTagPill(
                            key: Key('video_mirror_mode_${mirror.id}'),
                            label: mirror.label,
                            selected: stage.mirrorMode == mirror,
                            accent: AppConstants.accentLavender,
                            studioTheme: studioTheme,
                            isLightMode: isLightMode,
                            onTap:
                                () => controller.updateVideoOutStage(
                                  stage.copyWith(mirrorMode: mirror),
                                ),
                            onDoubleTap:
                                () => controller.updateVideoOutStage(
                                  stage.copyWith(
                                    mirrorMode: TonaVideoMirrorMode.none,
                                  ),
                                ),
                          ),
                      ],
                      onResetRow:
                          () => controller.updateVideoOutStage(
                            stage.copyWith(
                              mirrorMode: TonaVideoMirrorMode.none,
                            ),
                          ),
                    ),
                    const SizedBox(height: 6.0),
                    // 3. Continuous Shader Macro Controls (bloom, kaleidoscope, reactivity, zoom, aberration, strobe)
                    Wrap(
                      key: const Key('video_deck_macro_sliders_wrap'),
                      spacing: 12.0,
                      runSpacing: 6.0,
                      children: <Widget>[
                        for (final spec in <
                          ({
                            String key,
                            String label,
                            double val,
                            double def,
                            double min,
                            double max,
                            TonaVideoStageState Function(
                              TonaVideoStageState,
                              double,
                            )
                            apply,
                          })
                        >[
                          (
                            key: 'bloom',
                            label: 'Bloom',
                            val: stage.bloom,
                            def: TonaVideoStageState.initial.bloom,
                            min: 0.0,
                            max: 1.0,
                            apply: (s, v) => s.copyWith(bloom: v),
                          ),
                          (
                            key: 'kaleidoscope',
                            label: 'Kaleido',
                            val: stage.kaleidoscope,
                            def: TonaVideoStageState.initial.kaleidoscope,
                            min: 0.0,
                            max: 1.0,
                            apply: (s, v) => s.copyWith(kaleidoscope: v),
                          ),
                          (
                            key: 'reactivity',
                            label: 'Reactivity',
                            val: stage.reactivity,
                            def: TonaVideoStageState.initial.reactivity,
                            min: 0.0,
                            max: 1.0,
                            apply: (s, v) => s.copyWith(reactivity: v),
                          ),
                          (
                            key: 'zoom',
                            label: 'Zoom',
                            val: stage.zoom,
                            def: TonaVideoStageState.initial.zoom,
                            min: 0.25,
                            max: 4.0,
                            apply: (s, v) => s.copyWith(zoom: v),
                          ),
                          (
                            key: 'aberration',
                            label: 'Aberration',
                            val: stage.aberration,
                            def: TonaVideoStageState.initial.aberration,
                            min: 0.0,
                            max: 1.0,
                            apply: (s, v) => s.copyWith(aberration: v),
                          ),
                          (
                            key: 'strobe',
                            label: 'Strobe',
                            val: stage.strobe,
                            def: TonaVideoStageState.initial.strobe,
                            min: 0.0,
                            max: 1.0,
                            apply: (s, v) => s.copyWith(strobe: v),
                          ),
                        ])
                          _buildShaderMacroSlider(
                            context,
                            macroKey: spec.key,
                            label: spec.label,
                            value: spec.val,
                            defaultValue: spec.def,
                            min: spec.min,
                            max: spec.max,
                            studioTheme: studioTheme,
                            isLightMode: isLightMode,
                            onLiveChanged:
                                (double v) =>
                                    controller.updateVideoOutStageLive(
                                      spec.apply(controller.videoStageState, v),
                                    ),
                            onCommit:
                                (double v) => controller.updateVideoOutStage(
                                  spec.apply(controller.videoStageState, v),
                                ),
                          ),
                      ],
                    ),
                  ],
                ],
              ),
            ),
          ),
        );
      },
    );
  }

  Widget _buildModeScrollRow(
    String label,
    StudioThemeData studioTheme,
    List<Widget> pills, {
    VoidCallback? onResetRow,
  }) {
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        SizedBox(
          width: 72.0,
          child: Align(
            alignment: Alignment.centerLeft,
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap: onResetRow,
              child: Container(
                key: Key(
                  'video_deck_row_label_${label.toLowerCase().replaceAll(":", "")}',
                ),
                height: 24.0,
                padding: const EdgeInsets.symmetric(horizontal: 5.5),
                decoration: BoxDecoration(
                  color: Colors.transparent,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(color: Colors.transparent, width: 0.8),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    label,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w600,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color: studioTheme.secondaryText,
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
        const SizedBox(width: 6.0),
        Expanded(child: Wrap(spacing: 3.5, runSpacing: 4.0, children: pills)),
      ],
    );
  }

  Widget _buildStageTagPill({
    required Key key,
    required String label,
    required bool selected,
    required Color accent,
    required StudioThemeData studioTheme,
    required bool isLightMode,
    required VoidCallback onTap,
    VoidCallback? onDoubleTap,
  }) {
    final effectiveAccent =
        (isLightMode && accent.computeLuminance() > 0.25)
            ? Color.lerp(accent, const Color(0xFF0F172A), 0.62)!
            : accent;
    return TonaZeroLatencyTap.ink(
      gestureKey: key,
      onTap: onTap,
      onDoubleTap: onDoubleTap,
      borderRadius: BorderRadius.circular(5.0),
      child: Container(
        height: 24.0,
        padding: const EdgeInsets.symmetric(horizontal: 5.5),
        decoration: BoxDecoration(
          color:
              selected
                  ? effectiveAccent.withValues(alpha: isLightMode ? 0.14 : 0.22)
                  : studioTheme.interactiveSurface,
          borderRadius: BorderRadius.circular(5.0),
          border:
              selected ? Border.all(color: effectiveAccent, width: 0.8) : null,
        ),
        child: Center(
          widthFactor: 1.0,
          child: Text(
            label,
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 10.0,
              height: 1.0,
              fontWeight: selected ? FontWeight.w700 : FontWeight.w500,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              color: selected ? effectiveAccent : studioTheme.secondaryText,
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildShaderMacroSlider(
    BuildContext context, {
    required String macroKey,
    required String label,
    required double value,
    required double defaultValue,
    required double min,
    required double max,
    required StudioThemeData studioTheme,
    required bool isLightMode,
    required ValueChanged<double> onLiveChanged,
    required ValueChanged<double> onCommit,
  }) {
    final formattedValue =
        macroKey == 'zoom'
            ? '${value.toStringAsFixed(2)}x'
            : '${(value * 100).round()}%';
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onDoubleTap: () => onCommit(defaultValue),
      child: Container(
        key: Key('video_macro_pill_$macroKey'),
        height: 24.0,
        padding: const EdgeInsets.symmetric(horizontal: 7.0),
        decoration: BoxDecoration(
          color: Colors.transparent,
          borderRadius: BorderRadius.circular(5.0),
          border: Border.all(color: Colors.transparent, width: 0.8),
        ),
        child: Center(
          widthFactor: 1.0,
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: () => onCommit(defaultValue),
                child: Container(
                  key: Key('video_macro_label_badge_$macroKey'),
                  height: 16.0,
                  padding: const EdgeInsets.symmetric(horizontal: 4.5),
                  decoration: BoxDecoration(
                    color: Colors.transparent,
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(color: Colors.transparent, width: 0.8),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      label,
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        height: 1.0,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                        color: studioTheme.secondaryText,
                      ),
                    ),
                  ),
                ),
              ),
              const SizedBox(width: 4.5),
              GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: () => onCommit(defaultValue),
                child: Container(
                  key: Key('video_macro_value_badge_$macroKey'),
                  height: 16.0,
                  padding: const EdgeInsets.symmetric(horizontal: 4.5),
                  decoration: BoxDecoration(
                    color: Colors.transparent,
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(color: Colors.transparent, width: 0.8),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      formattedValue,
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        height: 1.0,
                        fontWeight: FontWeight.w700,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                        color: activeCyan,
                      ),
                    ),
                  ),
                ),
              ),
              const SizedBox(width: 6.0),
              SizedBox(
                width: 72.0,
                height: 18.0,
                child: SliderTheme(
                  data: SliderTheme.of(context).copyWith(
                    trackHeight: 2.0,
                    thumbShape: const RoundSliderThumbShape(
                      enabledThumbRadius: 4.5,
                    ),
                    overlayShape: SliderComponentShape.noOverlay,
                    activeTrackColor: activeCyan,
                    inactiveTrackColor: studioTheme.divider,
                    thumbColor: activeCyan,
                  ),
                  child: Slider(
                    key: Key('video_macro_slider_$macroKey'),
                    value: value.clamp(min, max),
                    min: min,
                    max: max,
                    onChanged: onLiveChanged,
                    onChangeEnd: onCommit,
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
