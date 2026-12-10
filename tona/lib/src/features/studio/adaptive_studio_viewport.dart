import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../../core/bridge/tona_studio_controller.dart';
import '../../core/models/studio_models.dart';
import '../../core/protocol/studio_protocol.g.dart';
import '../../core/constants/app_constants.dart';
import '../../core/widgets/studio_controls.dart';
import '../arranger/in_place_arrangement_mixer.dart';
import '../editor/tona_code_editor_panel.dart';
import '../export/export_studio_modal.dart';
import '../preferences/preferences_modal.dart';
import '../preferences/theme_manager.dart';
import '../sequencer/piano_roll_and_drums_panel.dart';
import '../../core/view_models/device_chain_view_model.dart';
import 'center_primary_workspace.dart';
import 'device_rack_controls.dart' show formatDeviceParamLabel;
import 'hardware_device_rack_strip.dart' show DeviceCardData;
import '../visualizers_and_collab/visualizers_collab_and_agent_panel.dart';
import 'docking_layout_engine.dart';
import 'live_studio_right_inspector.dart';
import 'mobile_pad_performance_view.dart';
import 'preset_browser_dialog.dart';
import 'project_manager_dialog.dart';
import 'track_header_column.dart';
import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

part 'adaptive_studio_viewport_synth_part.dart';
part 'adaptive_studio_viewport_cards_part.dart';
part 'adaptive_studio_viewport_mix_fx_part.dart';
part 'adaptive_studio_viewport_mix_strips_part.dart';
part 'adaptive_studio_viewport_bode_part.dart';
part 'adaptive_studio_viewport_sheets_part.dart';

/// Form factor viewport classification for the single continuously scaling DAW.
enum StudioViewportTier {
  compact(
    'Compact (Phone)',
    'Full-parity thumb workbench with Thumb Mode Bar & Bottom Sheet (<600px)',
    599.0,
  ),
  medium(
    'Medium (Tablet)',
    'Dual-pane touch matrix with 10-finger multitouch mixer (600px - 1024px)',
    1024.0,
  ),
  expanded(
    'Expanded (Desktop)',
    'Stacked single-window workstation layout with in-place mixer (>1024px)',
    double.infinity,
  );

  const StudioViewportTier(this.displayName, this.description, this.maxWidth);

  final String displayName;
  final String description;
  final double maxWidth;

  /// Categorizes viewport width into the optimal form-factor tier.
  static StudioViewportTier fromWidth(double width) =>
      width < 600.0
          ? StudioViewportTier.compact
          : (width <= 1024.0
              ? StudioViewportTier.medium
              : StudioViewportTier.expanded);
}

/// Active primary surface in the Compact (<768dp) 4-Tab Thumb Navigation Bar.
enum CompactThumbSurface {
  pads('Live Pads', TonaIcon.grid),
  pattern('Pattern', TonaIcon.piano),
  timeline('Song', TonaIcon.timeline),
  mixFx('Mix/FX', TonaIcon.sliders);

  const CompactThumbSurface(this.label, this.icon);
  final String label;
  final TonaIcon icon;

  static const CompactThumbSurface livePads = CompactThumbSurface.pads;
  static const CompactThumbSurface song = CompactThumbSurface.timeline;
  String get id => this == CompactThumbSurface.mixFx ? 'mix_fx' : name;
}

bool _isDaylightViewportTheme(StudioThemeData theme) =>
    theme.mode == StudioThemeMode.abletonLight ||
    theme.background.computeLuminance() > 0.45;

StudioThemeData _resolveMobileViewportTheme(
  BuildContext context,
  TonaStudioController controller,
) {
  final scope = StudioThemeScope.maybeOf(context);
  final mgrTheme = scope?.themeManager?.theme;
  final rawScopeTheme = scope?.theme;
  final scopedMgrTheme =
      (mgrTheme != null &&
              (_isDaylightViewportTheme(mgrTheme) ||
                  rawScopeTheme == null ||
                  !_isDaylightViewportTheme(rawScopeTheme)))
          ? mgrTheme
          : rawScopeTheme;
  final controllerTheme = controller.themeManager.theme;
  if (scopedMgrTheme != null && _isDaylightViewportTheme(scopedMgrTheme)) {
    return scopedMgrTheme;
  }
  if (_isDaylightViewportTheme(controllerTheme)) {
    return controllerTheme;
  }
  return (scopedMgrTheme != null &&
          (scopedMgrTheme.mode != controllerTheme.mode ||
              scopedMgrTheme.background != controllerTheme.background))
      ? scopedMgrTheme
      : controllerTheme;
}

BoxDecoration _transparentBadgeDecoration() => BoxDecoration(
  color: Colors.transparent,
  borderRadius: BorderRadius.circular(5.0),
  border: Border.all(color: Colors.transparent, width: 0.8),
);

TextStyle _monoBadgeTextStyle(
  Color color, {
  double fontSize = 10.0,
  FontWeight fontWeight = FontWeight.w700,
  double? height = 1.0,
}) => TextStyle(
  fontFamily: AppConstants.monoFontFamily,
  fontSize: fontSize,
  height: height,
  fontWeight: fontWeight,
  fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
  color: color,
);

/// Convenience extension on [TonaStudioController] for mobile Mix/FX and Synth Rack parameter resets (`M14.468`).
extension AdaptiveStudioViewportControllerExt on TonaStudioController {
  DeviceChainViewModel get deviceChainViewModel => deviceChain;
  double get filterCutoffHz => activeTrackFilterCutoffHz;
  double get filterResonance => activeDeviceResonance;
  double get synthDrive => activeDeviceDrive;
  double get reverbMix => activeDeviceReverbMix;
  String get synthWaveform => activeSynthWaveform;

  void setFilterCutoff(double hz, {String? trackId}) {
    updateActiveTrackFilterCutoffHz(hz, trackId: trackId);
    final trailingLens = cutoffLensForTrack(trackId);
    if (trailingLens != null &&
        ((trailingLens.frequencyHzValue ?? hz) - hz).abs() > 0.5) {
      scrubInCodeValue(trailingLens, hz);
    }
    deviceChain.updateActiveTrackFilterCutoffHz(hz);
  }

  void setFilterResonance(double val, {String? trackId}) {
    updateActiveDeviceResonance(val, trackId: trackId);
    final trailingRes = activeResonanceLens;
    if (trailingRes != null &&
        ((trailingRes.numericValue ?? val) - val).abs() > 1e-3) {
      scrubInCodeValue(trailingRes, val);
    }
    deviceChain.updateActiveDeviceResonance(val);
  }

  void setSynthDrive(double val, {String? trackId}) {
    updateActiveDeviceDrive(val, trackId: trackId);
    deviceChain.updateActiveDeviceDrive(val);
  }

  void setReverbMix(double val, {String? trackId}) {
    updateActiveDeviceReverbMix(val, trackId: trackId);
    deviceChain.updateActiveDeviceReverbMix(val);
  }

  void setTrackVolumeDb(String trackId, double db) =>
      updateTrackVolume(trackId, db);

  void resetMobileSynthParameters({String? trackId}) {
    setFilterCutoff(1000.0, trackId: trackId);
    setFilterResonance(0.30, trackId: trackId);
    setSynthDrive(0.0, trackId: trackId);
    setReverbMix(0.20, trackId: trackId);
    deviceChain.updateActiveTrackFilterCutoffHz(1000.0);
    deviceChain.updateActiveDeviceResonance(0.30);
    deviceChain.updateActiveDeviceDrive(0.0);
    deviceChain.updateActiveDeviceReverbMix(0.20);
  }
}

/// Root Adaptive Viewport Switcher fluidly scaling across phones, tablets, and desktop workstations
/// with 100% feature parity and zero audio drop across all breakpoints.
class AdaptiveStudioViewport extends StatefulWidget {
  const AdaptiveStudioViewport({
    super.key,
    required this.controller,
    this.centerWorkspace,
    this.desktopWorkspace,
    this.tabletWorkspace,
    this.desktopChild,
    this.tabletChild,
    this.desktopBuilder,
    this.tabletBuilder,
  });

  final TonaStudioController controller;
  final Widget? centerWorkspace;
  final Widget? desktopWorkspace;
  final Widget? tabletWorkspace;
  final Widget? desktopChild;
  final Widget? tabletChild;
  final WidgetBuilder? desktopBuilder;
  final WidgetBuilder? tabletBuilder;

  static const List<String> _midiNoteNames = <String>[
    'C',
    'C#',
    'D',
    'Eb',
    'E',
    'F',
    'F#',
    'G',
    'Ab',
    'A',
    'Bb',
    'B',
  ];

  /// Converts a MIDI note number (`0..127`) into its canonical pitch name (e.g. `36 -> 'C2'`).
  static String midiNoteToName(int midiNote) =>
      '${_midiNoteNames[((midiNote % 12) + 12) % 12]}${(midiNote ~/ 12) - 1}';

  @override
  State<AdaptiveStudioViewport> createState() => _AdaptiveStudioViewportState();
}

class _AdaptiveStudioViewportState extends State<AdaptiveStudioViewport> {
  void _refreshViewportState(VoidCallback fn) => setState(fn);
  bool _isMobileDeviceDrawerOpen = false;
  bool _isMobileCodeViewOpen = false;
  bool _lastObservedCodeFirstMode = false;
  CompactThumbSurface _compactSurface = CompactThumbSurface.pads;
  final Map<String, Timer> _pendingDoubleTapTimers = <String, Timer>{};

  VoidCallback _bindTapWithDoubleTap(
    String tapId, {
    required VoidCallback onTap,
    required VoidCallback onDoubleTap,
  }) => () {
    final existing = _pendingDoubleTapTimers.remove(tapId);
    if (existing != null && existing.isActive) {
      existing.cancel();
      onDoubleTap();
      return;
    }
    _pendingDoubleTapTimers[tapId] = Timer(
      const Duration(milliseconds: 280),
      () => _pendingDoubleTapTimers.remove(tapId),
    );
    onTap();
  };

  final GlobalKey _padsSurfaceKey = GlobalKey(debugLabel: 'compact_pads');
  final GlobalKey _timelineSurfaceKey = GlobalKey(
    debugLabel: 'compact_timeline',
  );
  final GlobalKey _pianoSurfaceKey = GlobalKey(debugLabel: 'compact_piano');
  final GlobalKey _mixFxSurfaceKey = GlobalKey(debugLabel: 'compact_mix_fx');
  final ValueNotifier<(double, double)> _bodeCurveLiveNotifier =
      ValueNotifier<(double, double)>((1200.0, 0.3));

  void _onControllerCodeFirstChanged() {
    final isCodeFirst = widget.controller.isCodeFirstMode;
    if (isCodeFirst == _lastObservedCodeFirstMode) return;
    _lastObservedCodeFirstMode = isCodeFirst;
    if (isCodeFirst && !_isMobileCodeViewOpen && mounted) {
      setState(() {
        _isMobileCodeViewOpen = true;
        _isMobileDeviceDrawerOpen = false;
      });
    }
  }

  @override
  void initState() {
    super.initState();
    _lastObservedCodeFirstMode = widget.controller.isCodeFirstMode;
    _isMobileCodeViewOpen = widget.controller.isCodeFirstMode;
    widget.controller.addListener(_onControllerCodeFirstChanged);
    StudioExportFileSaver.ensureWebDownloadHookRegistered();
  }

  @override
  void didUpdateWidget(covariant AdaptiveStudioViewport oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      oldWidget.controller.removeListener(_onControllerCodeFirstChanged);
      widget.controller.addListener(_onControllerCodeFirstChanged);
      _onControllerCodeFirstChanged();
    }
  }

  @override
  void dispose() {
    widget.controller.removeListener(_onControllerCodeFirstChanged);
    for (final timer in _pendingDoubleTapTimers.values) {
      timer.cancel();
    }
    _pendingDoubleTapTimers.clear();
    _bodeCurveLiveNotifier.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (BuildContext context, BoxConstraints constraints) {
      final tier = StudioViewportTier.fromWidth(constraints.maxWidth);
      if (tier == StudioViewportTier.compact) {
        return _buildCompactPhoneView(context);
      }
      if (tier == StudioViewportTier.medium) {
        return widget.tabletBuilder?.call(context) ??
            widget.tabletWorkspace ??
            widget.tabletChild ??
            _buildTabletWorkspace(context);
      }
      return widget.desktopBuilder?.call(context) ??
          widget.desktopWorkspace ??
          widget.desktopChild ??
          _buildDesktopWorkspace(context);
    },
  );

  Widget _buildDesktopWorkspace(BuildContext context) =>
      _buildExpandedOrTabletWorkspace(context, isTablet: false);

  Widget _buildTabletWorkspace(BuildContext context) =>
      _buildExpandedOrTabletWorkspace(context, isTablet: true);

  Widget _buildExpandedOrTabletWorkspace(
    BuildContext context, {
    required bool isTablet,
  }) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      widget.controller.themeManager,
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext context, _) {
      final studioTheme = _resolveMobileViewportTheme(
        context,
        widget.controller,
      );
      return StudioThemeScope(
        theme: studioTheme,
        themeManager:
            StudioThemeScope.maybeOf(context)?.themeManager ??
            widget.controller.themeManager,
        child: Scaffold(
          backgroundColor: studioTheme.background,
          body:
              widget.centerWorkspace ??
              CenterPrimaryWorkspace(
                controller: widget.controller,
                isTablet: isTablet,
              ),
        ),
      );
    },
  );

  Widget _buildCompactPhoneView(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      widget.controller,
      widget.controller.transport,
      widget.controller.themeManager,
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext context, _) {
      final studioTheme = _resolveMobileViewportTheme(
        context,
        widget.controller,
      );
      return StudioThemeScope(
        theme: studioTheme,
        themeManager:
            StudioThemeScope.maybeOf(context)?.themeManager ??
            widget.controller.themeManager,
        child: Scaffold(
          backgroundColor: studioTheme.background,
          appBar: _buildMobileAppBar(),
          body: Stack(
            children: <Widget>[
              Column(
                children: <Widget>[
                  if (widget.controller.lastStatusBanner != null &&
                      context.findAncestorWidgetOfExactType<Positioned>() ==
                          null)
                    StudioStatusBannerStrip(controller: widget.controller),
                  Expanded(
                    child:
                        _isMobileCodeViewOpen
                            ? _buildMobileCodeEditorSurface()
                            : _buildActiveCompactSurface(),
                  ),
                  _buildCompactThumbModeBar(),
                ],
              ),
              if (_isMobileDeviceDrawerOpen) _buildMobileDeviceDrawerSheet(),
            ],
          ),
        ),
      );
    },
  );

  Widget _buildActiveCompactSurface() {
    final activeTab = _compactSurface.index;
    final tabChildren = <Widget>[
      MobilePadPerformanceView(
        key: _padsSurfaceKey,
        controller: widget.controller,
        onPadTriggered:
            (int index, int noteNumber, double velocity) =>
                widget.controller.triggerLivePad(index, velocity: velocity),
        onOpenDeviceDrawer:
            () => setState(() => _isMobileDeviceDrawerOpen = true),
      ),
      PianoRollTouchStudio(
        key: _pianoSurfaceKey,
        controller: widget.controller,
      ),
      CenterPrimaryWorkspace(
        key: _timelineSurfaceKey,
        controller: widget.controller,
        isCompact: true,
        isShellEmbedded: true,
      ),
      _CompactMixAndFxView(
        key: _mixFxSurfaceKey,
        controller: widget.controller,
        onOpenDeviceDrawer:
            () => setState(() => _isMobileDeviceDrawerOpen = true),
      ),
    ];
    return IndexedStack(
      index: activeTab,
      children: <Widget>[
        for (int i = 0; i < tabChildren.length; i++)
          TickerMode(enabled: activeTab == i, child: tabChildren[i]),
      ],
    );
  }

  Widget _buildCompactThumbModeBar() {
    final ctrl = widget.controller;
    final studioTheme = _resolveMobileViewportTheme(context, ctrl);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : studioTheme.accentCyan;
    void closeCodeIfOpen() {
      if (_isMobileCodeViewOpen) {
        _isMobileCodeViewOpen = false;
        ctrl.selectTrackFile('main.tona', syncTrackSelection: false);
      }
    }

    return Container(
      height: 56,
      decoration: BoxDecoration(
        color: studioTheme.surface,
        border: Border(top: BorderSide(color: studioTheme.divider, width: 0.8)),
      ),
      child: Row(
        mainAxisAlignment: MainAxisAlignment.spaceAround,
        children:
            CompactThumbSurface.values.map((CompactThumbSurface surface) {
              final isSelected =
                  !_isMobileCodeViewOpen && _compactSurface == surface;
              return Expanded(
                child: Semantics(
                  button: true,
                  selected: isSelected,
                  label: surface.label,
                  child: KeyedSubtree(
                    key: switch (surface) {
                      CompactThumbSurface.timeline => const Key(
                        'compact_thumb_tab_song',
                      ),
                      CompactThumbSurface.mixFx => const Key(
                        'compact_thumb_tab_mix_fx',
                      ),
                      _ => null,
                    },
                    child: InkWell(
                      key: Key('compact_thumb_tab_${surface.name}'),
                      onTap: _bindTapWithDoubleTap(
                        'thumb_${surface.name}',
                        onTap:
                            () => setState(() {
                              closeCodeIfOpen();
                              if (surface == CompactThumbSurface.timeline &&
                                  ctrl.viewMode != StudioViewMode.arrange) {
                                ctrl.setViewMode(StudioViewMode.arrange);
                              }
                              _compactSurface = surface;
                            }),
                        onDoubleTap:
                            () => setState(() {
                              closeCodeIfOpen();
                              _compactSurface = CompactThumbSurface.pads;
                            }),
                      ),
                      child: ConstrainedBox(
                        constraints: const BoxConstraints(
                          minWidth: 44.0,
                          minHeight: 44.0,
                        ),
                        child: ExcludeSemantics(
                          child: Column(
                            mainAxisAlignment: MainAxisAlignment.center,
                            children: <Widget>[
                              TonaAnimatedSvgIcon(
                                surface.icon,
                                size: 16.5,
                                color:
                                    isSelected
                                        ? activeCyan
                                        : studioTheme.secondaryText,
                                active: isSelected,
                              ),
                              const SizedBox(height: 2),
                              Container(
                                key: Key(
                                  'compact_thumb_tab_badge_${surface.name}',
                                ),
                                height: 16.0,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 5.5,
                                ),
                                decoration: _transparentBadgeDecoration(),
                                child: Center(
                                  widthFactor: 1.0,
                                  child: Text(
                                    surface.label,
                                    overflow: TextOverflow.ellipsis,
                                    style: _monoBadgeTextStyle(
                                      isSelected
                                          ? activeCyan
                                          : studioTheme.secondaryText,
                                      fontWeight:
                                          isSelected
                                              ? FontWeight.w700
                                              : FontWeight.w500,
                                    ),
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
              );
            }).toList(),
      ),
    );
  }

  Widget _buildMobileCodeEditorSurface() => TonaCodeEditorPanel(
    key: const Key('mobile_code_editor_surface'),
    controller: widget.controller,
  );

  Future<void> _promptMobileBpmEdit(
    BuildContext context,
    TonaStudioController ctrl,
    StudioThemeData studioTheme,
  ) => showDialog<void>(
    context: context,
    builder:
        (BuildContext _) =>
            _MobileBpmEditDialog(controller: ctrl, studioTheme: studioTheme),
  );

  PreferredSizeWidget _buildMobileAppBar() {
    final ctrl = widget.controller;
    final studioTheme = _resolveMobileViewportTheme(context, ctrl);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final activeTeal =
        isLightMode ? const Color(0xFF0F766E) : AppConstants.accentTeal;
    final appBarBg =
        isLightMode
            ? Color.lerp(studioTheme.surface, studioTheme.card, 0.35)!
            : studioTheme.surface;
    Widget buildPill({
      required Key key,
      required TonaIcon icon,
      required String label,
      required Color color,
      required VoidCallback onTap,
      VoidCallback? onDoubleTap,
      Color? bg,
      Color? borderColor,
    }) => GestureDetector(
      key: key,
      behavior: HitTestBehavior.opaque,
      onTap:
          onDoubleTap != null
              ? _bindTapWithDoubleTap(
                'appbar_pill_$label',
                onTap: onTap,
                onDoubleTap: onDoubleTap,
              )
              : onTap,
      child: ConstrainedBox(
        constraints: const BoxConstraints(minWidth: 40.0, minHeight: 40.0),
        child: Center(
          widthFactor: 1.0,
          child: Container(
            key: Key('mobile_app_bar_pill_box_$label'),
            height: 26,
            padding: const EdgeInsets.symmetric(horizontal: 4.0),
            decoration: BoxDecoration(
              color: bg ?? studioTheme.card,
              borderRadius: BorderRadius.circular(5.0),
              border:
                  borderColor != null
                      ? Border.all(color: borderColor, width: 0.8)
                      : null,
            ),
            child: Center(
              widthFactor: 1.0,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  TonaSvgIcon(icon, size: 10.5, color: color),
                  const SizedBox(width: 2.0),
                  Text(label, style: _monoBadgeTextStyle(color)),
                ],
              ),
            ),
          ),
        ),
      ),
    );
    return AppBar(
      backgroundColor: appBarBg,
      elevation: 0,
      titleSpacing: 4,
      title: Row(
        mainAxisAlignment: MainAxisAlignment.spaceBetween,
        children: <Widget>[
          Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              GestureDetector(
                behavior: HitTestBehavior.opaque,
                onTap: _bindTapWithDoubleTap(
                  'appbar_brand',
                  onTap: () => FocusScope.of(context).unfocus(),
                  onDoubleTap:
                      () => setState(() {
                        _isMobileCodeViewOpen = false;
                        _isMobileDeviceDrawerOpen = false;
                        _compactSurface = CompactThumbSurface.pads;
                      }),
                ),
                child: ConstrainedBox(
                  constraints: const BoxConstraints(
                    minWidth: 40.0,
                    minHeight: 40.0,
                  ),
                  child: const Center(
                    widthFactor: 1.0,
                    child: TonaBrandMark(
                      key: Key('mobile_app_bar_tona_brand_mark'),
                      size: 19.0,
                    ),
                  ),
                ),
              ),
              const SizedBox(width: 3),
              TonaZeroLatencyTap(
                key: const Key('mobile_app_bar_bpm_badge'),
                behavior: HitTestBehavior.opaque,
                onTap: () => _promptMobileBpmEdit(context, ctrl, studioTheme),
                onDoubleTap: () => ctrl.setBpm(120.0),
                onVerticalDragUpdate:
                    (DragUpdateDetails d) => ctrl.setBpmLive(
                      (ctrl.transport.bpm - d.delta.dy * 0.5).clamp(
                        40.0,
                        240.0,
                      ),
                    ),
                onVerticalDragEnd: (_) => ctrl.setBpm(ctrl.transport.bpm),
                child: ConstrainedBox(
                  constraints: const BoxConstraints(
                    minWidth: 54.0,
                    minHeight: 40.0,
                  ),
                  child: Center(
                    child: SizedBox(
                      width: 54.0,
                      height: 26.0,
                      child: Container(
                        alignment: Alignment.center,
                        decoration: _transparentBadgeDecoration(),
                        child: Text(
                          '${ctrl.transport.bpm.round()} BPM',
                          maxLines: 1,
                          softWrap: false,
                          overflow: TextOverflow.clip,
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            fontWeight: FontWeight.w700,
                            letterSpacing: -0.35,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color: studioTheme.primaryText,
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ],
          ),
          const SizedBox(width: 3),
          Flexible(
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  Tooltip(
                    message: 'Import Audio Sample (.wav / .mp3 / .ogg / .flac)',
                    child: buildPill(
                      key: const Key('mobile_app_bar_import_sample_button'),
                      icon: TonaIcon.waveform,
                      label: 'Sample',
                      color:
                          (!_isMobileCodeViewOpen &&
                                  _compactSurface ==
                                      CompactThumbSurface.pattern &&
                                  ctrl.activeTab ==
                                      StudioWorkbenchTab.samplerChops)
                              ? activeTeal
                              : studioTheme.secondaryText,
                      bg:
                          (!_isMobileCodeViewOpen &&
                                  _compactSurface ==
                                      CompactThumbSurface.pattern &&
                                  ctrl.activeTab ==
                                      StudioWorkbenchTab.samplerChops)
                              ? activeTeal.withValues(alpha: 0.22)
                              : studioTheme.card,
                      borderColor:
                          (!_isMobileCodeViewOpen &&
                                  _compactSurface ==
                                      CompactThumbSurface.pattern &&
                                  ctrl.activeTab ==
                                      StudioWorkbenchTab.samplerChops)
                              ? activeTeal
                              : null,
                      onTap: () async {
                        final sampleName = await ctrl.uploadAndLoadSampleFile();
                        if (sampleName != null && mounted) {
                          setState(() {
                            _isMobileCodeViewOpen = false;
                            _compactSurface = CompactThumbSurface.pattern;
                          });
                          ctrl.selectWorkbenchTab(
                            StudioWorkbenchTab.samplerChops,
                          );
                        }
                      },
                    ),
                  ),
                  const SizedBox(width: 2.5),
                  Tooltip(
                    message:
                        'Export Song / Stems / Loop / Section & Project Settings',
                    child: buildPill(
                      key: const Key('mobile_app_bar_export_button'),
                      icon: TonaIcon.download,
                      label: 'Export',
                      color: studioTheme.secondaryText,
                      bg: studioTheme.card,
                      onTap: () => ExportStudioModal.show(context, ctrl),
                    ),
                  ),
                  const SizedBox(width: 2.5),
                  buildPill(
                    key: const Key('mobile_app_bar_code_button'),
                    icon: TonaIcon.code,
                    label: 'Code',
                    color:
                        _isMobileCodeViewOpen
                            ? activeCyan
                            : studioTheme.secondaryText,
                    bg:
                        _isMobileCodeViewOpen
                            ? activeCyan.withValues(alpha: 0.22)
                            : studioTheme.card,
                    borderColor: _isMobileCodeViewOpen ? activeCyan : null,
                    onTap:
                        () => setState(() {
                          _isMobileCodeViewOpen = !_isMobileCodeViewOpen;
                          if (_isMobileCodeViewOpen) {
                            _isMobileDeviceDrawerOpen = false;
                            final sel =
                                ctrl.selectedArrangementTrackId ??
                                ctrl.selectedInstrumentId;
                            final lanePath =
                                sel != null && sel.isNotEmpty
                                    ? 'tracks/$sel.tona'
                                    : 'main.tona';
                            ctrl.selectTrackFile(
                              ctrl.workspaceTrackFiles.contains(lanePath)
                                  ? lanePath
                                  : 'main.tona',
                              syncTrackSelection: false,
                            );
                          } else if (ctrl.isCodeFirstMode) {
                            ctrl.setCodePadLayoutMode(CodePadLayoutMode.split);
                          }
                        }),
                    onDoubleTap:
                        () => setState(() {
                          _isMobileCodeViewOpen = false;
                          if (ctrl.isCodeFirstMode) {
                            ctrl.setCodePadLayoutMode(CodePadLayoutMode.split);
                          }
                        }),
                  ),
                  const SizedBox(width: 2.5),
                  buildPill(
                    key: const Key('mobile_app_bar_more_button'),
                    icon: TonaIcon.widgets,
                    label: 'More',
                    color: studioTheme.secondaryText,
                    onTap: () => _showMobileMoreSheet(context),
                    onDoubleTap:
                        () => setState(() => _isMobileDeviceDrawerOpen = true),
                  ),
                  const SizedBox(width: 2.5),
                  AnimatedBuilder(
                    animation: ctrl,
                    builder: (BuildContext context, _) {
                      final isPlaying = ctrl.isPlaying;
                      return TonaZeroLatencyTap.ink(
                        gestureKey: const Key(
                          'mobile_app_bar_play_pause_button',
                        ),
                        borderRadius: BorderRadius.circular(5.0),
                        onTap:
                            () => ctrl.triggerSynchronizedTransport(
                              state:
                                  ctrl.isPlaying
                                      ? CollabTransportSyncState.paused
                                      : CollabTransportSyncState.playing,
                              anchorBeat: ctrl.currentBeat,
                            ),
                        onDoubleTap: () {
                          ctrl.triggerSynchronizedTransport(
                            state: CollabTransportSyncState.stopped,
                            anchorBeat: 0.0,
                          );
                          ctrl.seekToBeat(0.0);
                        },
                        child: ConstrainedBox(
                          constraints: const BoxConstraints(
                            minWidth: 40.0,
                            minHeight: 40.0,
                          ),
                          child: Center(
                            widthFactor: 1.0,
                            child: Container(
                              width: 26.0,
                              height: 26.0,
                              alignment: Alignment.center,
                              decoration: BoxDecoration(
                                color:
                                    isPlaying
                                        ? activeCyan.withValues(alpha: 0.18)
                                        : studioTheme.card,
                                borderRadius: BorderRadius.circular(5.0),
                                border:
                                    isPlaying
                                        ? Border.all(
                                          color: activeCyan,
                                          width: 0.8,
                                        )
                                        : null,
                              ),
                              child: TonaAnimatedSvgIcon(
                                isPlaying ? TonaIcon.pause : TonaIcon.play,
                                color:
                                    isPlaying
                                        ? activeCyan
                                        : studioTheme.secondaryText,
                                size: 13.0,
                                active: isPlaying,
                              ),
                            ),
                          ),
                        ),
                      );
                    },
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }
}
