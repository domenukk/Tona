import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/widgets/editor_zoom_surface.dart';
import '../browser/browser_models.dart';
import '../preferences/theme_manager.dart';
import '../visualizers_and_collab/inline_element_comment_popover.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

part 'drum_and_euclidean_row_part.dart';
part 'drum_and_euclidean_row_cells_part.dart';
part 'drum_step_interactive_cell_part.dart';
part 'drum_rack_pad_editor_part.dart';
part 'drum_sequencer_codec_part.dart';
part 'drum_matrix_toolbar_controls_part.dart';

typedef DrumAndEuclideanMatrixPanel = DrumMatrixTouchStudio;

/// Bi-Directional 16/32-Step Percussion Matrix & Euclidean Rhythm Studio (`VS.6.3`).
class DrumMatrixTouchStudio extends StatefulWidget {
  const DrumMatrixTouchStudio({required this.controller, super.key});

  final TonaStudioController controller;

  static StudioThemeData _resolveDrumMatrixTheme(
    BuildContext context,
    TonaStudioController c,
  ) {
    final scope = StudioThemeScope.maybeOf(context);
    final scopeMgrTheme = scope?.themeManager?.theme;
    final scoped = scope?.theme;
    final mgrTheme = c.themeManager.theme;
    if (scopeMgrTheme != null &&
        (scopeMgrTheme.mode == StudioThemeMode.abletonLight ||
            scopeMgrTheme.background.computeLuminance() > 0.45 ||
            (scoped != null &&
                scoped.background.computeLuminance() <= 0.45 &&
                mgrTheme.background.computeLuminance() <= 0.45))) {
      return scopeMgrTheme;
    }
    if (scoped != null &&
        (scoped.mode == StudioThemeMode.abletonLight ||
            scoped.background.computeLuminance() > 0.45 ||
            scoped.mode != mgrTheme.mode) &&
        mgrTheme.background.computeLuminance() <= 0.45) {
      return scoped;
    }
    return mgrTheme;
  }

  static bool _matchesActiveSection(
    String patternSection,
    String? activeSection,
  ) {
    final normPat = patternSection.replaceAll('#', '').trim().toLowerCase();
    if (normPat.isEmpty || normPat == 'global') {
      return true;
    }
    if (activeSection == null || activeSection.trim().isEmpty) {
      return true;
    }
    final normActive = activeSection.replaceAll('#', '').trim().toLowerCase();
    return normPat == normActive;
  }

  static List<DrumPatternLens> _resolveVoicePatternsForSection(
    TonaDocumentLens lens,
    String? activeSection,
  ) {
    final allPatterns = lens.drumPatterns;
    if (allPatterns.isEmpty) return const <DrumPatternLens>[];

    final orderedVoiceIds = <String>[];
    for (final inst in lens.instruments) {
      final idLower = inst.instrumentId.toLowerCase();
      if (allPatterns.any(
            (DrumPatternLens p) => p.instrumentId.toLowerCase() == idLower,
          ) &&
          !orderedVoiceIds.contains(idLower)) {
        orderedVoiceIds.add(idLower);
      }
    }
    for (final pat in allPatterns) {
      final idLower = pat.instrumentId.toLowerCase();
      if (!orderedVoiceIds.contains(idLower)) {
        orderedVoiceIds.add(idLower);
      }
    }

    final resolved = <DrumPatternLens>[];
    for (final voiceId in orderedVoiceIds) {
      final voicePatterns = allPatterns
          .where((DrumPatternLens p) => p.instrumentId.toLowerCase() == voiceId)
          .toList(growable: false);
      if (voicePatterns.isEmpty) continue;
      final inSection =
          voicePatterns
              .where(
                (DrumPatternLens p) =>
                    _matchesActiveSection(p.sectionName, activeSection),
              )
              .firstOrNull;
      if (inSection != null) {
        resolved.add(inSection);
      } else if (activeSection == null || activeSection.trim().isEmpty) {
        resolved.add(voicePatterns.first);
      } else {
        final template = voicePatterns.first;
        final stepCount = math.max(16, template.steps.length);
        final cleanSec = activeSection.replaceAll('#', '').trim();
        resolved.add(
          DrumPatternLens(
            patternIndex: -1,
            instrumentId: template.instrumentId,
            methodName: template.methodName,
            sectionName: cleanSec,
            euclideanHits: null,
            euclideanSteps: null,
            swing: template.swing,
            groove: template.groove,
            callSpan: const SourceByteSpan(
              startByte: 0,
              endByte: 0,
              line: 0,
              column: 0,
            ),
            steps: List<DrumStepCell>.generate(
              stepCount,
              (int idx) => DrumStepCell(
                stepIndex: idx,
                state: DrumStepState.off,
                velocity: 0.0,
                subdivision: 1,
                probability: 1.0,
              ),
              growable: false,
            ),
          ),
        );
      }
    }
    return resolved;
  }

  static String _findNextAvailableVoice(List<DrumPatternLens> patterns) {
    const candidates = <String>[
      'kick',
      'snare',
      'hats',
      'clap',
      'perc',
      'ride',
      'crash',
      'tom',
    ];
    final existing =
        patterns
            .map((DrumPatternLens p) => p.instrumentId.toLowerCase())
            .toSet();
    for (final c in candidates) {
      if (!existing.contains(c)) {
        return c;
      }
    }
    return 'drum_${patterns.length + 1}';
  }

  /// Returns `true` when [pattern] is a synthetic placeholder created for a drum voice
  /// that has no active pattern block inside the currently selected section (`M40.5`, `M41.10c`).
  static bool isInactiveSectionPlaceholder(DrumPatternLens pattern) =>
      pattern.patternIndex < 0 ||
      (pattern.callSpan.startByte == 0 &&
          pattern.callSpan.endByte == 0 &&
          pattern.callSpan.line == 0 &&
          pattern.euclideanHits == null &&
          pattern.steps.every(
            (DrumStepCell s) => s.state == DrumStepState.off,
          ));

  @override
  State<DrumMatrixTouchStudio> createState() => _DrumMatrixTouchStudioState();
}

class _DrumMatrixTouchStudioState extends State<DrumMatrixTouchStudio> {
  static const double _kMinHorizontalZoom = 1.0;
  static const double _kMaxHorizontalZoom = 6.0;
  static const double _kMinVerticalZoom = 0.7;
  static const double _kMaxVerticalZoom = 2.2;
  static const double _kZoomActiveThreshold = 1.01;
  static const double _kZoomDeltaEpsilon = 1e-4;

  final ValueNotifier<int> _sixteenthStepNotifier = ValueNotifier<int>(-1);
  final ScrollController _horizontalScroll = ScrollController();
  double _horizontalZoom = 1.0;
  double _verticalZoom = 1.0;
  double _lastListViewportWidth = 320.0;
  double? _dragSwingPreview;
  bool _isDraggingSwing = false;
  String? _lastActiveSection;
  String? _userSelectedSection;

  TonaStudioController get controller => widget.controller;

  int _computeGlobalSixteenthStep() {
    final tele = controller.telemetryNotifier.value;
    final effectiveBeat =
        tele.currentBeat > 0.0
            ? tele.currentBeat
            : controller.telemetry.currentBeat;
    if (!controller.isPlaying && effectiveBeat <= 0.0) return -1;
    return (effectiveBeat * 4.0).floor();
  }

  void _onTelemetryTick() {
    if (!mounted) return;
    _sixteenthStepNotifier.value = _computeGlobalSixteenthStep();
    final sec = controller.telemetryNotifier.value.activeSection;
    if (sec != _lastActiveSection) {
      _lastActiveSection = sec;
      if (_userSelectedSection == null) {
        setState(() {});
      }
    }
  }

  @override
  void initState() {
    super.initState();
    _lastActiveSection = controller.telemetryNotifier.value.activeSection;
    _sixteenthStepNotifier.value = _computeGlobalSixteenthStep();
    controller.telemetryNotifier.addListener(_onTelemetryTick);
  }

  @override
  void didUpdateWidget(covariant DrumMatrixTouchStudio oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      oldWidget.controller.telemetryNotifier.removeListener(_onTelemetryTick);
      widget.controller.telemetryNotifier.addListener(_onTelemetryTick);
      _lastActiveSection =
          widget.controller.telemetryNotifier.value.activeSection;
      _sixteenthStepNotifier.value = _computeGlobalSixteenthStep();
    }
  }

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

  @override
  void dispose() {
    for (final timer in _pendingDoubleTapTimers.values) {
      timer.cancel();
    }
    _pendingDoubleTapTimers.clear();
    controller.telemetryNotifier.removeListener(_onTelemetryTick);
    _sixteenthStepNotifier.dispose();
    _horizontalScroll.dispose();
    super.dispose();
  }

  void _zoomHorizontallyAtCursor(double cursorPixelX, double scaleFactor) {
    final oldZoom = _horizontalZoom;
    final newZoom = (oldZoom * scaleFactor).clamp(
      _kMinHorizontalZoom,
      _kMaxHorizontalZoom,
    );
    if ((newZoom - oldZoom).abs() < _kZoomDeltaEpsilon) return;
    final currentOffset =
        _horizontalScroll.hasClients ? _horizontalScroll.offset : 0.0;
    final nextOffset = computeAnchoredScrollOffset(
      currentOffset: currentOffset,
      cursorPixel: cursorPixelX,
      oldZoom: oldZoom,
      newZoom: newZoom,
      viewportExtent: _lastListViewportWidth,
    );
    setState(() => _horizontalZoom = newZoom);
    if (newZoom > _kZoomActiveThreshold) {
      jumpScrollAfterLayout(
        _horizontalScroll,
        nextOffset,
        isMounted: () => mounted,
      );
    }
  }

  void _zoomVertically(double _, double scaleFactor) {
    final nextZoom = (_verticalZoom * scaleFactor).clamp(
      _kMinVerticalZoom,
      _kMaxVerticalZoom,
    );
    if ((nextZoom - _verticalZoom).abs() < _kZoomDeltaEpsilon) return;
    setState(() => _verticalZoom = nextZoom);
  }

  void _resetHorizontalAndVerticalZoom() {
    if ((_horizontalZoom - _kMinHorizontalZoom).abs() < _kZoomDeltaEpsilon &&
        (_verticalZoom - 1.0).abs() < _kZoomDeltaEpsilon) {
      return;
    }
    setState(() {
      _horizontalZoom = _kMinHorizontalZoom;
      _verticalZoom = 1.0;
    });
  }

  @override
  Widget build(BuildContext context) {
    final scopedThemeMgr = StudioThemeScope.maybeOf(context)?.themeManager;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        controller,
        controller.detailEditor,
        controller.themeManager,
        scopedThemeMgr,
      ]),
      builder: (BuildContext context, _) {
        _sixteenthStepNotifier.value = _computeGlobalSixteenthStep();
        final allPatterns = controller.lens.drumPatterns;
        final activePattern = controller.activeDrumPattern;
        final notifierSec = controller.telemetryNotifier.value.activeSection;
        final rawTeleSec =
            (notifierSec != null && notifierSec.isNotEmpty)
                ? notifierSec
                : controller.telemetry.activeSection;
        final pinnedSec =
            (_userSelectedSection != null &&
                    controller.lens.sections.any(
                      (SectionLens s) =>
                          DrumMatrixTouchStudio._matchesActiveSection(
                            s.name,
                            _userSelectedSection,
                          ),
                    ))
                ? _userSelectedSection
                : null;
        // Keep the Drum Matrix pinned to the section being edited (never hijack
        // mid-edit when playback advances into another section). `rawTeleSec`
        // is used only to show a subtle live-playback indicator on section pills.
        final activeSec =
            pinnedSec ??
            (activePattern?.sectionName.isNotEmpty == true
                ? activePattern!.sectionName
                : (controller.lens.sections.isNotEmpty
                    ? controller.lens.sections.first.name
                    : rawTeleSec));
        final patterns = DrumMatrixTouchStudio._resolveVoicePatternsForSection(
          controller.lens,
          activeSec,
        );
        final activeRackId = DrumSequencerCodec.resolveDrumRackId(
          controller.lens,
          controller.selectedInstrumentId,
        );
        final isSelectedTrackDrumRack =
            activeRackId != null &&
            controller.selectedInstrumentId != null &&
            activeRackId.toLowerCase() ==
                controller.selectedInstrumentId!.toLowerCase();
        final showPadsView =
            activeRackId != null &&
            (controller.detailEditor.drumRackPadsViewOpen ||
                (isSelectedTrackDrumRack && patterns.isEmpty));

        final sectionActivePat =
            (activePattern != null &&
                    DrumMatrixTouchStudio._matchesActiveSection(
                      activePattern.sectionName,
                      activeSec,
                    ))
                ? activePattern
                : null;
        final targetPat =
            sectionActivePat ?? (patterns.isNotEmpty ? patterns.first : null);
        int maxBars = controller.detailEditor.drumPatternBarCount;
        for (final p in patterns) {
          final extSteps = DrumSequencerCodec.extendedStepsFromLens(p);
          final patBars = ((extSteps.length + 15) ~/ 16).clamp(1, 8);
          if (patBars > maxBars) maxBars = patBars;
        }
        final int maxBarPage = math.max(0, maxBars - 1);
        final int rawBarPage = controller.detailEditor.drumPatternBarPage;
        final int activeBarPage =
            rawBarPage < 0
                ? 0
                : (rawBarPage > maxBarPage ? maxBarPage : rawBarPage);
        final activeSwing =
            targetPat != null
                ? DrumSequencerCodec.patternSwingFromLens(targetPat)
                : controller.detailEditor.drumPatternSwing;
        final activeGroove = DrumSequencerCodec.grooveTemplateFromLens(
          controller.lens,
          targetPat,
        );

        final studioTheme = DrumMatrixTouchStudio._resolveDrumMatrixTheme(
          context,
          controller,
        );
        final isLightMode =
            studioTheme.mode == StudioThemeMode.abletonLight ||
            studioTheme.background.computeLuminance() > 0.45;
        final activeCyan =
            isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
        return StudioThemeScope(
          theme: studioTheme,
          themeManager: scopedThemeMgr ?? controller.themeManager,
          child: Container(
            key: AppConstants.drumMatrixGridKey,
            color: studioTheme.background,
            padding: const EdgeInsets.symmetric(
              horizontal: AppConstants.horizontalPadding,
              vertical: 1.0,
            ),
            child: LayoutBuilder(
              builder: (BuildContext context, BoxConstraints outerBox) {
                final inlineFeelStrip =
                    maxBars <= 1 &&
                    outerBox.maxHeight.isFinite &&
                    outerBox.maxHeight < 236.0 &&
                    outerBox.maxWidth >= 880.0;
                final feelStrip = SizedBox(
                  key: const Key('drum_matrix_m39_8_bar_and_feel_strip'),
                  height: 24.0,
                  child: SingleChildScrollView(
                    scrollDirection: Axis.horizontal,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        if (activeRackId != null) ...<Widget>[
                          SequencerActionPillButton(
                            key: const Key('drum_matrix_steps_tab_btn'),
                            label: 'Steps',
                            icon: TonaIcon.grid,
                            accentColor:
                                !showPadsView
                                    ? activeCyan
                                    : AppConstants.secondaryText,
                            onTap:
                                () => controller.detailEditor
                                    .setDrumRackPadsViewOpen(false),
                          ),
                          const SizedBox(width: 3.0),
                          SequencerActionPillButton(
                            key: const Key('drum_matrix_pads_tab_btn'),
                            label: 'Pads',
                            icon: TonaIcon.drum,
                            accentColor:
                                showPadsView
                                    ? AppConstants.accentAmber
                                    : AppConstants.secondaryText,
                            onTap:
                                () => controller.detailEditor
                                    .setDrumRackPadsViewOpen(true),
                          ),
                          const SizedBox(width: 6.0),
                        ],
                        if (!showPadsView) ...<Widget>[
                          for (final bars in const <int>[
                            1,
                            2,
                            4,
                            8,
                          ]) ...<Widget>[
                            SequencerActionPillButton(
                              key: Key('drum_matrix_bars_${bars}_btn'),
                              label: '${bars}B',
                              accentColor:
                                  maxBars == bars
                                      ? activeCyan
                                      : AppConstants.secondaryText,
                              tooltip:
                                  '$bars-Bar Drum Pattern (${bars * 16} Steps)',
                              onTap: () {
                                if (targetPat != null) {
                                  controller.setDrumPatternBars(
                                    patternIndex: targetPat.patternIndex,
                                    bars: bars,
                                    instrumentId: targetPat.instrumentId,
                                    sectionName: targetPat.sectionName,
                                  );
                                } else {
                                  controller.detailEditor
                                      .setDrumPatternBarCount(bars);
                                }
                              },
                            ),
                            const SizedBox(width: 2.5),
                          ],
                          if (maxBars > 1) ...<Widget>[
                            const SizedBox(width: 4.0),
                            for (int b = 0; b < maxBars; b++) ...<Widget>[
                              SequencerActionPillButton(
                                key: Key('drum_matrix_bar_page_$b'),
                                label: 'Bar ${b + 1}',
                                accentColor:
                                    activeBarPage == b
                                        ? AppConstants.accentAmber
                                        : AppConstants.secondaryText,
                                onTap:
                                    () => controller.detailEditor
                                        .setDrumPatternBarPage(
                                          b,
                                          maxBars: maxBars,
                                        ),
                              ),
                              const SizedBox(width: 2.5),
                            ],
                          ],
                          const SizedBox(width: 6.0),
                          Text(
                            'Swing',
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              fontWeight: FontWeight.w600,
                              color: studioTheme.secondaryText,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                            ),
                          ),
                          const SizedBox(width: 8.0),
                          SizedBox(
                            width: 64.0,
                            child: SliderTheme(
                              data: SliderTheme.of(context).copyWith(
                                trackHeight: 2.0,
                                thumbShape: const RoundSliderThumbShape(
                                  enabledThumbRadius: 4.0,
                                ),
                                overlayShape: SliderComponentShape.noOverlay,
                              ),
                              child: Slider(
                                key: const Key('drum_matrix_swing_slider'),
                                min: 0.0,
                                max: 1.0,
                                value: (_dragSwingPreview ?? activeSwing).clamp(
                                  0.0,
                                  1.0,
                                ),
                                activeColor: activeCyan,
                                inactiveColor: studioTheme.divider,
                                onChangeStart: (double v) {
                                  if (mounted) {
                                    setState(() {
                                      _isDraggingSwing = true;
                                      _dragSwingPreview = v;
                                    });
                                  }
                                },
                                onChanged: (double v) {
                                  if (mounted) {
                                    setState(() => _dragSwingPreview = v);
                                  }
                                  controller.scrubDrumPatternSwingLive(
                                    swing: v,
                                    activeVoiceIds: <String>[
                                      for (final p in patterns) p.instrumentId,
                                    ],
                                  );
                                  if (!_isDraggingSwing && targetPat != null) {
                                    controller.setDrumPatternSwing(
                                      patternIndex: targetPat.patternIndex,
                                      swing: v,
                                      instrumentId: targetPat.instrumentId,
                                      sectionName: targetPat.sectionName,
                                    );
                                  }
                                },
                                onChangeEnd: (double v) {
                                  final wasDragging = _isDraggingSwing;
                                  if (mounted) {
                                    setState(() {
                                      _isDraggingSwing = false;
                                      _dragSwingPreview = null;
                                    });
                                  }
                                  controller.clearDrumSwingLiveScrubCache();
                                  if (wasDragging && targetPat != null) {
                                    controller.setDrumPatternSwing(
                                      patternIndex: targetPat.patternIndex,
                                      swing: v,
                                      instrumentId: targetPat.instrumentId,
                                      sectionName: targetPat.sectionName,
                                    );
                                  }
                                },
                              ),
                            ),
                          ),
                          Text(
                            '${((_dragSwingPreview ?? activeSwing) * 100).round()}%',
                            key: const Key('drum_matrix_swing_badge'),
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              fontWeight: FontWeight.w700,
                              color:
                                  (_dragSwingPreview ?? activeSwing) > 0.01
                                      ? activeCyan
                                      : studioTheme.secondaryText,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                            ),
                          ),
                          const SizedBox(width: 6.0),
                          Container(
                            height: 22.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 5.0,
                            ),
                            decoration: BoxDecoration(
                              color: studioTheme.interactiveSurface,
                              borderRadius: BorderRadius.circular(5.0),
                              border:
                                  activeGroove != '#straight'
                                      ? Border.all(
                                        color: AppConstants.accentTeal
                                            .withValues(alpha: 0.65),
                                        width: 0.8,
                                      )
                                      : null,
                            ),
                            child: DropdownButtonHideUnderline(
                              child: DropdownButton<String>(
                                key: const Key('drum_matrix_groove_selector'),
                                isDense: true,
                                icon: Padding(
                                  padding: const EdgeInsets.only(left: 3.0),
                                  child: TonaSvgIcon(
                                    TonaIcon.chevronDown,
                                    size: 12.0,
                                    color: studioTheme.secondaryText,
                                  ),
                                ),
                                dropdownColor: studioTheme.surface,
                                value:
                                    kCanonicalGrooveTags.contains(activeGroove)
                                        ? activeGroove
                                        : '#straight',
                                items: <DropdownMenuItem<String>>[
                                  for (final tag in kCanonicalGrooveTags)
                                    DropdownMenuItem<String>(
                                      value: tag,
                                      child: Text(
                                        formatGrooveTemplateLabel(tag),
                                        style: TextStyle(
                                          fontFamily:
                                              AppConstants.monoFontFamily,
                                          fontSize: 10.0,
                                          fontWeight: FontWeight.w600,
                                          color: studioTheme.primaryText,
                                          fontFeatures: const <FontFeature>[
                                            FontFeature.tabularFigures(),
                                          ],
                                        ),
                                      ),
                                    ),
                                ],
                                onChanged: (String? nextTag) {
                                  if (nextTag != null) {
                                    controller.setDrumGrooveTemplate(nextTag);
                                  }
                                },
                              ),
                            ),
                          ),
                          ..._buildDrumZoomAndFillControls(
                            context: context,
                            studioTheme: studioTheme,
                            activeCyan: activeCyan,
                            targetPat: targetPat,
                            activeSec: activeSec,
                          ),
                        ],
                      ],
                    ),
                  ),
                );
                return Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    LayoutBuilder(
                      builder: (BuildContext context, BoxConstraints hdrBox) {
                        final isCompactHdr =
                            hdrBox.maxWidth.isFinite && hdrBox.maxWidth < 460.0;
                        void resetDrumMatrixView() {
                          if (mounted) {
                            setState(() {
                              _userSelectedSection = null;
                              _horizontalZoom = _kMinHorizontalZoom;
                              _verticalZoom = 1.0;
                            });
                          }
                          controller.selectDrumPattern(0);
                          if (controller.lens.sections.isNotEmpty) {
                            controller.jumpToSection(
                              controller.lens.sections.first.name,
                            );
                          }
                        }

                        return Row(
                          children: <Widget>[
                            GestureDetector(
                              behavior: HitTestBehavior.opaque,
                              onDoubleTap: resetDrumMatrixView,
                              child: Container(
                                key: const Key('drum_matrix_title_badge'),
                                height: 24.0,
                                padding: EdgeInsets.symmetric(
                                  horizontal: isCompactHdr ? 4.0 : 6.0,
                                ),
                                child: Center(
                                  widthFactor: 1.0,
                                  child: Row(
                                    mainAxisSize: MainAxisSize.min,
                                    children: <Widget>[
                                      TonaSvgIcon(
                                        TonaIcon.grid,
                                        size: 13.5,
                                        color: studioTheme.secondaryText,
                                      ),
                                    ],
                                  ),
                                ),
                              ),
                            ),
                            SizedBox(width: isCompactHdr ? 4.0 : 6.0),
                            if (inlineFeelStrip) ...<Widget>[
                              Flexible(child: feelStrip),
                              const SizedBox(width: 6.0),
                            ],
                            if (controller.lens.sections.length > 1)
                              Expanded(
                                child: Align(
                                  alignment: Alignment.centerRight,
                                  child: SingleChildScrollView(
                                    scrollDirection: Axis.horizontal,
                                    child: Row(
                                      mainAxisSize: MainAxisSize.min,
                                      children: <Widget>[
                                        for (final sec
                                            in controller.lens.sections)
                                          Padding(
                                            padding: const EdgeInsets.only(
                                              right: 4.0,
                                            ),
                                            child: InkWell(
                                              key: Key(
                                                'drum_matrix_section_${sec.name.replaceAll('#', '').toLowerCase()}',
                                              ),
                                              onTap: _bindTapWithDoubleTap(
                                                'drum_sec_${sec.name}',
                                                onTap: () {
                                                  if (mounted) {
                                                    setState(
                                                      () =>
                                                          _userSelectedSection =
                                                              sec.name
                                                                  .replaceAll(
                                                                    '#',
                                                                    '',
                                                                  )
                                                                  .trim(),
                                                    );
                                                  }
                                                  controller.jumpToSection(
                                                    sec.name,
                                                  );
                                                },
                                                onDoubleTap: () {
                                                  if (mounted) {
                                                    setState(
                                                      () =>
                                                          _userSelectedSection =
                                                              null,
                                                    );
                                                  }
                                                  final firstSec =
                                                      controller
                                                          .lens
                                                          .sections
                                                          .firstOrNull;
                                                  if (firstSec != null) {
                                                    controller.jumpToSection(
                                                      firstSec.name,
                                                    );
                                                  }
                                                },
                                              ),
                                              borderRadius:
                                                  BorderRadius.circular(5.0),
                                              child: Container(
                                                key: Key(
                                                  'drum_matrix_section_badge_${sec.name.replaceAll('#', '').toLowerCase()}',
                                                ),
                                                height: 24.0,
                                                padding: EdgeInsets.symmetric(
                                                  horizontal:
                                                      isCompactHdr ? 5.5 : 7.0,
                                                ),
                                                decoration: BoxDecoration(
                                                  color:
                                                      DrumMatrixTouchStudio._matchesActiveSection(
                                                            sec.name,
                                                            activeSec,
                                                          )
                                                          ? activeCyan
                                                              .withValues(
                                                                alpha:
                                                                    isLightMode
                                                                        ? 0.15
                                                                        : 0.18,
                                                              )
                                                          : studioTheme
                                                              .interactiveSurface,
                                                  borderRadius:
                                                      BorderRadius.circular(
                                                        5.0,
                                                      ),
                                                  border:
                                                      DrumMatrixTouchStudio._matchesActiveSection(
                                                            sec.name,
                                                            activeSec,
                                                          )
                                                          ? Border.all(
                                                            color: activeCyan,
                                                            width: 0.8,
                                                          )
                                                          : null,
                                                ),
                                                child: Center(
                                                  widthFactor: 1.0,
                                                  child: Text(
                                                    '#${sec.name.replaceAll('#', '')}',
                                                    style: TextStyle(
                                                      fontFamily:
                                                          AppConstants
                                                              .monoFontFamily,
                                                      fontSize: 10.0,
                                                      height: 1.0,
                                                      fontWeight:
                                                          DrumMatrixTouchStudio._matchesActiveSection(
                                                                sec.name,
                                                                activeSec,
                                                              )
                                                              ? FontWeight.w700
                                                              : FontWeight.w500,
                                                      color:
                                                          DrumMatrixTouchStudio._matchesActiveSection(
                                                                sec.name,
                                                                activeSec,
                                                              )
                                                              ? activeCyan
                                                              : studioTheme
                                                                  .secondaryText,
                                                      fontFeatures: const <
                                                        FontFeature
                                                      >[
                                                        FontFeature.tabularFigures(),
                                                      ],
                                                    ),
                                                  ),
                                                ),
                                              ),
                                            ),
                                          ),
                                        if (activeSec != null &&
                                            activeSec.trim().isNotEmpty)
                                          _DrumSectionLoopButton(
                                            controller: controller,
                                            sectionName: activeSec,
                                            studioTheme: studioTheme,
                                            isLightMode: isLightMode,
                                            compact: isCompactHdr,
                                          ),
                                        const SizedBox(width: 2.0),
                                      ],
                                    ),
                                  ),
                                ),
                              )
                            else
                              const Spacer(),
                            if (!isCompactHdr ||
                                controller.lens.sections.length <=
                                    1) ...<Widget>[
                              GestureDetector(
                                behavior: HitTestBehavior.opaque,
                                onDoubleTap: resetDrumMatrixView,
                                child: Container(
                                  key: const Key(
                                    'drum_matrix_voice_count_badge',
                                  ),
                                  height: 24.0,
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 6.0,
                                  ),
                                  child: Center(
                                    widthFactor: 1.0,
                                    child: Text(
                                      '${patterns.length} voices${controller.lens.sections.length <= 1 && activeSec != null && activeSec.isNotEmpty ? ' · #${activeSec.replaceAll('#', '')}' : ''}',
                                      style: TextStyle(
                                        fontFamily: AppConstants.monoFontFamily,
                                        fontSize: 10.0,
                                        height: 1.0,
                                        fontWeight: FontWeight.w600,
                                        color: studioTheme.secondaryText,
                                        fontFeatures: const <FontFeature>[
                                          FontFeature.tabularFigures(),
                                        ],
                                      ),
                                    ),
                                  ),
                                ),
                              ),
                              SizedBox(width: isCompactHdr ? 4.0 : 8.0),
                            ],
                            SequencerActionPillButton(
                              key: const Key('drum_matrix_add_voice_btn'),
                              label: 'Add Voice',
                              icon: TonaIcon.add,
                              backgroundColor: studioTheme.interactiveSurface,
                              onTap: () {
                                final nextVoice =
                                    DrumMatrixTouchStudio._findNextAvailableVoice(
                                      allPatterns,
                                    );
                                final secIdx =
                                    (activeSec != null && activeSec.isNotEmpty)
                                        ? controller.lens.sections.indexWhere(
                                          (s) =>
                                              s.name
                                                  .replaceAll('#', '')
                                                  .toLowerCase() ==
                                              activeSec
                                                  .replaceAll('#', '')
                                                  .toLowerCase(),
                                        )
                                        : 0;
                                controller.addDrumVoice(
                                  sectionIndex: secIdx >= 0 ? secIdx : 0,
                                  voiceName: nextVoice,
                                );
                              },
                            ),
                          ],
                        );
                      },
                    ),
                    if (!inlineFeelStrip) ...<Widget>[
                      const SizedBox(height: 1.0),
                      feelStrip,
                    ],
                    const SizedBox(height: 1.0),
                    Expanded(
                      child:
                          showPadsView
                              ? DrumRackPadEditorView(
                                controller: controller,
                                rackId: activeRackId,
                              )
                              : patterns.isEmpty
                              ? Center(
                                child: GestureDetector(
                                  behavior: HitTestBehavior.opaque,
                                  onDoubleTap:
                                      () => controller.addDrumVoice(
                                        sectionIndex: 0,
                                        voiceName: 'kick',
                                      ),
                                  child: Container(
                                    key: const Key(
                                      'drum_matrix_empty_state_badge',
                                    ),
                                    height: 28.0,
                                    padding: const EdgeInsets.symmetric(
                                      horizontal: 10.0,
                                    ),
                                    child: Center(
                                      widthFactor: 1.0,
                                      child: Text(
                                        'No drum voices in this section',
                                        style: TextStyle(
                                          fontFamily:
                                              AppConstants.monoFontFamily,
                                          fontSize: 11.0,
                                          height: 1.0,
                                          color: studioTheme.secondaryText,
                                          fontFeatures: const <FontFeature>[
                                            FontFeature.tabularFigures(),
                                          ],
                                        ),
                                      ),
                                    ),
                                  ),
                                ),
                              )
                              : LayoutBuilder(
                                builder: (
                                  BuildContext context,
                                  BoxConstraints listBox,
                                ) {
                                  final compactVertical =
                                      patterns.length >= 4 &&
                                      listBox.maxHeight <
                                          patterns.length * 59.0;
                                  final minStepH =
                                      patterns.length <= 4 ? 9.5 : 12.0;
                                  final sepH = compactVertical ? 0.5 : 3.0;
                                  _lastListViewportWidth = math.max(
                                    1.0,
                                    listBox.maxWidth,
                                  );
                                  final baseStepH =
                                      compactVertical
                                          ? ((listBox.maxHeight -
                                                      (patterns.length - 1) *
                                                          sepH -
                                                      patterns.length * 33.0) /
                                                  patterns.length)
                                              .floorToDouble()
                                              .clamp(minStepH, 18.0)
                                          : 24.0;
                                  final adaptiveStepH = (baseStepH *
                                          _verticalZoom)
                                      .clamp(minStepH, 56.0);
                                  final listView = ListView.separated(
                                    itemCount: patterns.length,
                                    separatorBuilder:
                                        (_, _) => SizedBox(height: sepH),
                                    itemBuilder: (
                                      BuildContext context,
                                      int pIdx,
                                    ) {
                                      final pat = patterns[pIdx];
                                      final isInactiveRow =
                                          DrumMatrixTouchStudio.isInactiveSectionPlaceholder(
                                            pat,
                                          );
                                      final row = _DrumPatternRow(
                                        pattern: pat,
                                        isSelected:
                                            pat.patternIndex >= 0 &&
                                            activePattern?.patternIndex ==
                                                pat.patternIndex,
                                        activeBarPage: activeBarPage,
                                        controller: controller,
                                        sixteenthStepNotifier:
                                            _sixteenthStepNotifier,
                                        compactVertical: compactVertical,
                                        stepRowHeight: adaptiveStepH,
                                        onSelectTap: _bindTapWithDoubleTap(
                                          'drum_pat_${pat.patternIndex}_${pat.instrumentId}_${pat.sectionName}',
                                          onTap: () {
                                            if (pat.patternIndex >= 0) {
                                              controller.selectDrumPattern(
                                                pat.patternIndex,
                                              );
                                            } else {
                                              controller.selectInstrument(
                                                pat.instrumentId,
                                              );
                                            }
                                          },
                                          onDoubleTap: () {
                                            final firstPat =
                                                patterns
                                                    .where(
                                                      (DrumPatternLens p) =>
                                                          p.patternIndex >= 0,
                                                    )
                                                    .firstOrNull;
                                            if (firstPat != null) {
                                              controller.selectDrumPattern(
                                                firstPat.patternIndex,
                                              );
                                            } else {
                                              controller.selectDrumPattern(0);
                                            }
                                          },
                                        ),
                                      );
                                      if (!isInactiveRow) return row;
                                      return Tooltip(
                                        message:
                                            '${pat.instrumentId} is silent in #${pat.sectionName} (click any step to activate)',
                                        child: Opacity(
                                          key: Key(
                                            'drum_matrix_inactive_row_${pat.instrumentId}',
                                          ),
                                          opacity: 0.42,
                                          child: row,
                                        ),
                                      );
                                    },
                                  );
                                  final Widget body =
                                      _horizontalZoom > _kZoomActiveThreshold
                                          ? SingleChildScrollView(
                                            key: const Key(
                                              'drum_matrix_horizontal_scroll',
                                            ),
                                            controller: _horizontalScroll,
                                            scrollDirection: Axis.horizontal,
                                            child: SizedBox(
                                              width:
                                                  _lastListViewportWidth *
                                                  _horizontalZoom,
                                              height: listBox.maxHeight,
                                              child: listView,
                                            ),
                                          )
                                          : listView;
                                  return EditorZoomSurface(
                                    key: const Key('drum_matrix_zoom_surface'),
                                    onHorizontalZoom: _zoomHorizontallyAtCursor,
                                    onVerticalZoom: _zoomVertically,
                                    onHorizontalPan:
                                        (double dx) => panScrollControllerBy(
                                          _horizontalScroll,
                                          dx,
                                        ),
                                    child: body,
                                  );
                                },
                              ),
                    ),
                  ],
                );
              },
            ),
          ),
        );
      },
    );
  }
}
