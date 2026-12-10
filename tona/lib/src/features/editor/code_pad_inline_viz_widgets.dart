import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../../core/bridge/tona_studio_controller.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../preferences/theme_manager.dart';
import '../studio/device_card_visualizer_painters.dart'
    show EqEightFrequencyResponsePainter;
import 'code_pad_geometry.dart';
import 'code_pad_painters.dart';

part 'code_pad_inline_viz_strips_part.dart';

/// Interactive bar/section playhead strip mounted at the top of the Tona Code Pad.
///
/// Renders a sleek `30px` section bar + tabular `Bar.Beat` readout + optional live Master
/// Wave/FFT sparkline in Code-First full-stage mode, or an ultra-slim `4px` seekable hairline
/// in Split mode so `1280x720` preserves maximum vertical code lines (`>= 24`).
final class CodePadTransportPlayheadStrip extends StatelessWidget {
  const CodePadTransportPlayheadStrip({
    required this.controller,
    required this.sections,
    required this.studioTheme,
    required this.isLightMode,
    required this.isFullStage,
    required this.showMasterViz,
    required this.masterVizKind,
    required this.onToggleMasterVizKind,
    super.key,
  });

  final TonaStudioController controller;
  final List<CodePadSectionRange> sections;
  final StudioThemeData studioTheme;
  final bool isLightMode;
  final bool isFullStage;
  final bool showMasterViz;
  final CodePadMasterVizKind masterVizKind;
  final VoidCallback onToggleMasterVizKind;

  double _resolveTotalBeats() {
    double total = 0.0;
    for (final sec in sections) {
      final end = sec.startBeat + sec.durationBeats;
      if (end > total) total = end;
    }
    if (total > 0.0) return total;
    final loop = controller.telemetryNotifier.value.loopLengthBeats;
    return (loop.isFinite && loop > 0.0)
        ? loop
        : CodePadConstants.defaultBeatsPerBar;
  }

  void _seekFromLocalX(double dx, double width) {
    if (width <= 1.0) return;
    final norm = (dx / width).clamp(0.0, 1.0);
    controller.seekToBeat(norm * _resolveTotalBeats());
  }

  String _formatBarBeat(double beat) =>
      formatCodePadBarBeat(beat, controller.transport.timeSignature);

  @override
  Widget build(BuildContext context) {
    final repaint = Listenable.merge(<Listenable>[
      controller.telemetryNotifier,
      controller.playheadBeatNotifier,
    ]);
    final activeAccent = adaptCodePadAccent(
      controller.isPlaying ? AppConstants.statusGreen : AppConstants.accentCyan,
      isLightMode: isLightMode,
    );

    if (!isFullStage) {
      return RepaintBoundary(
        child: LayoutBuilder(
          builder:
              (BuildContext context, BoxConstraints box) => MouseRegion(
                cursor: SystemMouseCursors.click,
                child: GestureDetector(
                  key: CodePadConstants.playheadHairlineKey,
                  behavior: HitTestBehavior.opaque,
                  onTapDown:
                      (TapDownDetails d) =>
                          _seekFromLocalX(d.localPosition.dx, box.maxWidth),
                  onHorizontalDragUpdate:
                      (DragUpdateDetails d) =>
                          _seekFromLocalX(d.localPosition.dx, box.maxWidth),
                  child: SizedBox(
                    height: CodePadConstants.splitPlayheadHairlineHeight,
                    child: CustomPaint(
                      painter: CodePadSectionTimelinePainter(
                        sections: sections,
                        controller: controller,
                        activeAccent: activeAccent,
                        surfaceColor: studioTheme.interactiveSurface,
                        dividerColor: studioTheme.divider,
                        labelColor: studioTheme.secondaryText,
                        hairlineOnly: true,
                        repaint: repaint,
                      ),
                      child: const SizedBox.expand(),
                    ),
                  ),
                ),
              ),
        ),
      );
    }

    final cyanAccent = adaptCodePadAccent(
      AppConstants.accentCyan,
      isLightMode: isLightMode,
    );

    return RepaintBoundary(
      child: Container(
        key: CodePadConstants.playheadStripKey,
        height: CodePadConstants.fullStagePlayheadStripHeight,
        color: studioTheme.surface,
        padding: const EdgeInsets.symmetric(horizontal: 8.0, vertical: 4.0),
        child: Row(
          children: <Widget>[
            SizedBox(
              width: CodePadConstants.beatReadoutWidth,
              child: ListenableBuilder(
                listenable: repaint,
                builder: (BuildContext context, _) {
                  final tele = controller.telemetryNotifier.value;
                  final beat =
                      (controller.isPlaying && tele.currentBeat > 0.0)
                          ? tele.currentBeat
                          : controller.transport.playheadBeat;
                  return Text(
                    _formatBarBeat(beat),
                    key: CodePadConstants.playheadReadoutKey,
                    maxLines: 1,
                    softWrap: false,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w700,
                      color:
                          controller.isPlaying
                              ? activeAccent
                              : studioTheme.secondaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  );
                },
              ),
            ),
            const SizedBox(width: 6.0),
            Expanded(
              child: LayoutBuilder(
                builder:
                    (BuildContext context, BoxConstraints box) => MouseRegion(
                      cursor: SystemMouseCursors.click,
                      child: GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onTapDown:
                            (TapDownDetails d) => _seekFromLocalX(
                              d.localPosition.dx,
                              box.maxWidth,
                            ),
                        onHorizontalDragUpdate:
                            (DragUpdateDetails d) => _seekFromLocalX(
                              d.localPosition.dx,
                              box.maxWidth,
                            ),
                        child: CustomPaint(
                          painter: CodePadSectionTimelinePainter(
                            sections: sections,
                            controller: controller,
                            activeAccent: activeAccent,
                            surfaceColor: studioTheme.interactiveSurface,
                            dividerColor: studioTheme.divider,
                            labelColor: studioTheme.secondaryText,
                            hairlineOnly: false,
                            repaint: repaint,
                          ),
                          child: const SizedBox.expand(),
                        ),
                      ),
                    ),
              ),
            ),
            if (showMasterViz) ...<Widget>[
              const SizedBox(width: 8.0),
              Tooltip(
                message:
                    '${masterVizKind.tooltip} (click to switch to ${masterVizKind.next.label})',
                child: InkWell(
                  key: CodePadConstants.masterScopeToggleKey,
                  onTap: onToggleMasterVizKind,
                  borderRadius: BorderRadius.circular(5.0),
                  child: Container(
                    width: CodePadConstants.masterSparklineWidth,
                    height: CodePadConstants.masterSparklineHeight,
                    padding: const EdgeInsets.symmetric(
                      horizontal: 3.0,
                      vertical: 2.0,
                    ),
                    decoration: BoxDecoration(
                      color: studioTheme.interactiveSurface,
                      borderRadius: BorderRadius.circular(5.0),
                    ),
                    child: _CodePadSpectralScopeCanvas(
                      controller: controller,
                      kind: masterVizKind,
                      accentColor: cyanAccent,
                      mutedColor: studioTheme.mutedText,
                    ),
                  ),
                ),
              ),
            ],
          ],
        ),
      ),
    );
  }
}

/// Lifecycle-aware Master Scope / FFT canvas that retains spectral telemetry
/// (`scopeSamples` + `spectrumBins`) while mounted and releases it on unmount.
final class _CodePadSpectralScopeCanvas extends StatefulWidget {
  const _CodePadSpectralScopeCanvas({
    required this.controller,
    required this.kind,
    required this.accentColor,
    required this.mutedColor,
  });

  final TonaStudioController controller;
  final CodePadMasterVizKind kind;
  final Color accentColor;
  final Color mutedColor;

  @override
  State<_CodePadSpectralScopeCanvas> createState() =>
      _CodePadSpectralScopeCanvasState();
}

final class _CodePadSpectralScopeCanvasState
    extends State<_CodePadSpectralScopeCanvas> {
  @override
  void initState() {
    super.initState();
    widget.controller.retainSpectralTelemetry();
  }

  @override
  void didUpdateWidget(covariant _CodePadSpectralScopeCanvas oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      oldWidget.controller.releaseSpectralTelemetry();
      widget.controller.retainSpectralTelemetry();
    }
  }

  @override
  void dispose() {
    widget.controller.releaseSpectralTelemetry();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => RepaintBoundary(
    child: CustomPaint(
      painter: CodePadMasterScopePainter(
        controller: widget.controller,
        kind: widget.kind,
        accentColor: widget.accentColor,
        mutedColor: widget.mutedColor,
        repaint: widget.controller.telemetryNotifier,
      ),
      child: const SizedBox.expand(),
    ),
  );
}

/// Clickable compact end-of-line inline visualizer widget rendered after a line's last glyph.
final class CodePadEolGaugeChip extends StatelessWidget {
  const CodePadEolGaugeChip({
    required this.gauge,
    required this.sections,
    required this.controller,
    required this.studioTheme,
    required this.isPinned,
    required this.onTogglePin,
    super.key,
  });

  final CodePadLineGauge gauge;
  final List<CodePadSectionRange> sections;
  final TonaStudioController controller;
  final StudioThemeData studioTheme;
  final bool isPinned;
  final VoidCallback onTogglePin;

  @override
  Widget build(BuildContext context) {
    final repaint = Listenable.merge(<Listenable>[
      controller.telemetryNotifier,
      controller.playheadBeatNotifier,
    ]);
    final CustomPainter painter = switch (gauge) {
      CodePadTrackMeterGauge(:final trackId, :final accentColor) =>
        CodePadEolMeterPainter(
          controller: controller,
          trackId: trackId,
          accentColor: accentColor,
          trackBgColor: studioTheme.interactiveSurface,
          repaint: controller.telemetryNotifier,
        ),
      CodePadFilterCurveGauge(:final filterLens, :final accentColor) =>
        CodePadMiniFilterPainter(
          filterLens: filterLens,
          accentColor: accentColor,
        ),
      CodePadEqCurveGauge(:final eqLens, :final accentColor) =>
        CodePadMiniEqPainter(eqLens: eqLens, accentColor: accentColor),
      CodePadAdsrCurveGauge(:final adsrLens, :final accentColor) =>
        CodePadMiniAdsrPainter(adsrLens: adsrLens, accentColor: accentColor),
      CodePadDrumMiniStripGauge(:final pattern, :final accentColor) =>
        CodePadMiniDrumStripPainter(
          pattern: pattern,
          sections: sections,
          controller: controller,
          accentColor: accentColor,
          inactiveColor: studioTheme.mutedText,
          repaint: repaint,
        ),
      CodePadMelodyMiniRollGauge(:final sequence, :final accentColor) =>
        CodePadMiniMelodyRollPainter(
          sequence: sequence,
          sections: sections,
          controller: controller,
          accentColor: accentColor,
          bgColor: studioTheme.interactiveSurface,
          repaint: repaint,
        ),
    };

    final chip = Container(
      width: gauge.width,
      height: CodePadConstants.eolGaugeHeightPx,
      padding: const EdgeInsets.symmetric(horizontal: 2.0, vertical: 1.0),
      decoration: BoxDecoration(
        color:
            isPinned
                ? gauge.accentColor.withValues(alpha: 0.14)
                : studioTheme.surface.withValues(alpha: 0.72),
        borderRadius: BorderRadius.circular(5.0),
      ),
      child: CustomPaint(painter: painter, child: const SizedBox.expand()),
    );

    return RepaintBoundary(
      child: Tooltip(
        message: gauge.tooltip,
        child:
            gauge.isExpandable
                ? MouseRegion(
                  cursor: SystemMouseCursors.click,
                  child: GestureDetector(
                    key: Key('code_pad_eol_gauge_${gauge.widgetKeyId}'),
                    behavior: HitTestBehavior.opaque,
                    onTap: onTogglePin,
                    child: chip,
                  ),
                )
                : KeyedSubtree(
                  key: Key('code_pad_eol_gauge_${gauge.widgetKeyId}'),
                  child: chip,
                ),
      ),
    );
  }
}

/// Expandable Strudel-style interactive visualizer & pattern strip dock mounted directly
/// beneath the code canvas (shown in [CodePadInlineVizMode.expanded] or whenever any EOL
/// gauge is pinned/expanded).
final class CodePadInlineVizDock extends StatelessWidget {
  const CodePadInlineVizDock({
    required this.controller,
    required this.sections,
    required this.stripColorsById,
    required this.vizMode,
    required this.pinnedVizIds,
    required this.onUnpinVizId,
    required this.isFullStage,
    required this.studioTheme,
    required this.isLightMode,
    required this.masterVizKind,
    required this.onToggleMasterVizKind,
    required this.maxAvailableHeight,
    super.key,
  });

  final TonaStudioController controller;
  final List<CodePadSectionRange> sections;
  final Map<String, Color> stripColorsById;
  final CodePadInlineVizMode vizMode;
  final Set<String> pinnedVizIds;
  final ValueChanged<String> onUnpinVizId;
  final bool isFullStage;
  final StudioThemeData studioTheme;
  final bool isLightMode;
  final CodePadMasterVizKind masterVizKind;
  final VoidCallback onToggleMasterVizKind;
  final double maxAvailableHeight;

  @override
  Widget build(BuildContext context) {
    if (vizMode == CodePadInlineVizMode.off) {
      return const SizedBox.shrink();
    }
    final showAllActive = vizMode == CodePadInlineVizMode.expanded;
    if (!showAllActive && pinnedVizIds.isEmpty) {
      return const SizedBox.shrink();
    }
    final lens = controller.lens;
    final strips = <Widget>[];
    final addedIds = <String>{};

    Widget buildFilterStrip(TrackFilterLens flt, String id) =>
        _InteractiveFilterCurveStrip(
          controller: controller,
          filterLens: flt,
          accentColor: resolveCodePadOwnerAccent(
            flt.trackId,
            stripColorsById,
            isLightMode: isLightMode,
          ),
          studioTheme: studioTheme,
          isLightMode: isLightMode,
          onClose:
              pinnedVizIds.contains(id) && !showAllActive
                  ? () => onUnpinVizId(id)
                  : null,
        );

    Widget buildDrumStrip(DrumPatternLens pat, String id) =>
        _InteractiveDrumPatternStrip(
          controller: controller,
          pattern: pat,
          sections: sections,
          accentColor: resolveCodePadOwnerAccent(
            pat.instrumentId,
            stripColorsById,
            isLightMode: isLightMode,
          ),
          studioTheme: studioTheme,
          onClose:
              pinnedVizIds.contains(id) && !showAllActive
                  ? () => onUnpinVizId(id)
                  : null,
        );

    Widget buildMelodyStrip(MelodicSequenceLens seq, String id) =>
        _InteractiveMelodyPatternStrip(
          controller: controller,
          sequence: seq,
          sections: sections,
          accentColor: resolveCodePadOwnerAccent(
            seq.instrumentId,
            stripColorsById,
            isLightMode: isLightMode,
          ),
          studioTheme: studioTheme,
          onClose:
              pinnedVizIds.contains(id) && !showAllActive
                  ? () => onUnpinVizId(id)
                  : null,
        );

    if (pinnedVizIds.contains('scope_master') || showAllActive) {
      addedIds.add('scope_master');
      strips.add(
        _InteractiveMasterScopeStrip(
          controller: controller,
          studioTheme: studioTheme,
          isLightMode: isLightMode,
          kind: masterVizKind,
          onToggleKind: onToggleMasterVizKind,
          onClose:
              pinnedVizIds.contains('scope_master') && !showAllActive
                  ? () => onUnpinVizId('scope_master')
                  : null,
        ),
      );
    }

    final validFilters = <TrackFilterLens>[
      for (final flt in lens.filterLenses)
        if (flt.exists) flt,
    ];
    final validDrums = <DrumPatternLens>[
      for (final pat in lens.drumPatterns)
        if (pat.steps.isNotEmpty) pat,
    ];
    final validMelodies = <MelodicSequenceLens>[
      for (final seq in lens.melodicSequences)
        if (seq.steps.isNotEmpty) seq,
    ];

    void addFilter(TrackFilterLens flt) {
      final id = 'filter_${flt.trackId}';
      if (!pinnedVizIds.contains(id) && !showAllActive) return;
      if (!addedIds.add(id)) return;
      strips.add(buildFilterStrip(flt, id));
    }

    void addDrum(DrumPatternLens pat) {
      final id = 'drum_${pat.patternIndex}';
      if (!pinnedVizIds.contains(id) && !showAllActive) return;
      if (!addedIds.add(id)) return;
      strips.add(buildDrumStrip(pat, id));
    }

    void addMelody(MelodicSequenceLens seq) {
      final id = 'mel_${seq.sequenceIndex}';
      if (!pinnedVizIds.contains(id) && !showAllActive) return;
      if (!addedIds.add(id)) return;
      strips.add(buildMelodyStrip(seq, id));
    }

    // In expanded mode, lead with one representative drum, melody, and filter strip
    // so every interactive visualizer family is immediately visible above the fold.
    if (showAllActive) {
      if (validDrums.isNotEmpty) addDrum(validDrums.first);
      if (validMelodies.isNotEmpty) addMelody(validMelodies.first);
      if (validFilters.isNotEmpty) addFilter(validFilters.first);
    }

    for (final pat in validDrums) {
      addDrum(pat);
    }
    for (final seq in validMelodies) {
      addMelody(seq);
    }
    for (final flt in validFilters) {
      addFilter(flt);
    }

    if (strips.isEmpty) return const SizedBox.shrink();

    final cap = math.min(
      isFullStage
          ? CodePadConstants.fullStageMaxVizDockHeight
          : CodePadConstants.splitMaxVizDockHeight,
      math.max(54.0, maxAvailableHeight * 0.34),
    );

    return Container(
      key: CodePadConstants.inlineVizDockKey,
      constraints: BoxConstraints(maxHeight: cap),
      color: studioTheme.surface,
      padding: const EdgeInsets.symmetric(horizontal: 8.0, vertical: 5.0),
      child: ListView.separated(
        shrinkWrap: true,
        itemCount: strips.length,
        separatorBuilder: (_, _) => const SizedBox(height: 4.0),
        itemBuilder: (_, int i) => strips[i],
      ),
    );
  }
}
