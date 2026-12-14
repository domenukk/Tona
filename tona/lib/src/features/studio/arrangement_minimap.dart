import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../../core/bridge/arrangement_models.dart';
import '../../core/constants/app_constants.dart';
import '../../core/icons/tona_icons.dart';
import '../arranger/in_place_arrangement_mixer.dart';
import '../preferences/theme_manager.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

export 'track_header_column.dart';

part 'arrangement_minimap_popovers_part.dart';

/// Musical ruler subdivision levels revealing finer divisions as horizontal zoom increases.
enum TimelineSubdivision {
  fourBars(beats: 16.0, label: '4 bars', keySuffix: '4_bars'),
  twoBars(beats: 8.0, label: '2 bars', keySuffix: '2_bars'),
  oneBar(beats: 4.0, label: '1 bar', keySuffix: '1_bar'),
  oneBeat(beats: 1.0, label: '1 beat', keySuffix: '1_beat'),
  oneEighth(beats: 0.5, label: '1/8', keySuffix: '1_8'),
  oneEighthTriplet(
    beats: 1.0 / 3.0,
    label: '1/8T',
    keySuffix: '1_8t',
    isTriplet: true,
  ),
  oneQuarter(beats: 0.25, label: '1/4', keySuffix: '1_4'),
  oneSixteenthTriplet(
    beats: 1.0 / 6.0,
    label: '1/16T',
    keySuffix: '1_16t',
    isTriplet: true,
  ),
  oneThirtySecond(beats: 0.125, label: '1/32', keySuffix: '1_32'),
  oneSixteenth(beats: 0.0625, label: '1/16', keySuffix: '1_16'),
  oneSixtyFourth(beats: 0.0625, label: '1/64', keySuffix: '1_64');

  const TimelineSubdivision({
    required this.beats,
    required this.label,
    required this.keySuffix,
    this.isTriplet = false,
  });

  final double beats;
  final String label;
  final String keySuffix;
  final bool isTriplet;

  /// Ordered subdivision ladder from widest (`4 bars`) to narrowest (`1/64` or `1/16T`).
  static List<TimelineSubdivision> orderedLadder({bool triplet = false}) =>
      triplet ? _tripletLadder : _straightLadder;

  static const List<TimelineSubdivision> _straightLadder =
      <TimelineSubdivision>[
        TimelineSubdivision.fourBars,
        TimelineSubdivision.twoBars,
        TimelineSubdivision.oneBar,
        TimelineSubdivision.oneBeat,
        TimelineSubdivision.oneEighth,
        TimelineSubdivision.oneQuarter,
        TimelineSubdivision.oneThirtySecond,
        TimelineSubdivision.oneSixtyFourth,
      ];

  static const List<TimelineSubdivision> _tripletLadder = <TimelineSubdivision>[
    TimelineSubdivision.fourBars,
    TimelineSubdivision.twoBars,
    TimelineSubdivision.oneBar,
    TimelineSubdivision.oneBeat,
    TimelineSubdivision.oneEighthTriplet,
    TimelineSubdivision.oneSixteenthTriplet,
  ];

  /// Steps one level narrower (`Cmd+1`) or wider (`Cmd+2`) along [orderedLadder].
  TimelineSubdivision stepSubdivision({
    required bool narrower,
    bool triplet = false,
  }) {
    final ladder = orderedLadder(triplet: triplet);
    int idx = ladder.indexOf(this);
    if (idx < 0) {
      int bestIdx = 0;
      double bestDiff = double.infinity;
      for (int i = 0; i < ladder.length; i++) {
        final diff = (ladder[i].beats - beats).abs();
        if (diff < bestDiff) {
          bestDiff = diff;
          bestIdx = i;
        }
      }
      idx = bestIdx;
    }
    final nextIdx = (idx + (narrower ? 1 : -1)).clamp(0, ladder.length - 1);
    return ladder[nextIdx];
  }

  /// Returns the finest visible subdivision for a given [pxPerBeat] and [triplet] mode.
  static TimelineSubdivision forPxPerBeat(
    double pxPerBeat, {
    bool triplet = false,
  }) {
    if (triplet) {
      if (pxPerBeat >= 80.0) return TimelineSubdivision.oneSixteenthTriplet;
      if (pxPerBeat >= 40.0) return TimelineSubdivision.oneEighthTriplet;
      if (pxPerBeat >= 16.0) return TimelineSubdivision.oneBar;
      return TimelineSubdivision.fourBars;
    }
    if (pxPerBeat >= 160.0) return TimelineSubdivision.oneSixteenth;
    if (pxPerBeat >= 80.0) return TimelineSubdivision.oneQuarter;
    if (pxPerBeat >= 40.0) return TimelineSubdivision.oneBeat;
    if (pxPerBeat >= 16.0) return TimelineSubdivision.oneBar;
    return TimelineSubdivision.fourBars;
  }

  /// Parses beats per bar (in quarter-note beat units) from a time signature string such as `'4/4'`, `'3/4'`, `'5/4'`, `'6/8'`, or `'7/8'`.
  static double parseBeatsPerBar(String timeSignature) {
    final parts = timeSignature.trim().split('/');
    if (parts.length != 2) return 4.0;
    final numVal = int.tryParse(parts[0].trim());
    final denVal = int.tryParse(parts[1].trim());
    if (numVal == null || denVal == null || numVal <= 0 || denVal <= 0) {
      return 4.0;
    }
    return numVal * (4.0 / denVal);
  }
}

/// Computes quarter-note beats per bar from [numerator]/[denominator] (`7/8 -> 3.5`).
double meterNumeratorDenominatorBeatsPerBar(int numerator, int denominator) =>
    (numerator <= 0 || denominator <= 0)
        ? 4.0
        : (numerator * (4.0 / denominator)).clamp(0.25, 64.0);

/// Parses a `"N/D"` meter signature string into `(numerator, denominator, beatsPerBar)`.
(int numerator, int denominator, double beatsPerBar) parseMeterSignatureString(
  String raw,
) {
  final parts = raw.trim().split('/');
  if (parts.length != 2) return (4, 4, 4.0);
  final n = int.tryParse(parts[0].trim()) ?? 4;
  final d = int.tryParse(parts[1].trim()) ?? 4;
  if (n <= 0 || d <= 0) return (4, 4, 4.0);
  return (n, d, meterNumeratorDenominatorBeatsPerBar(n, d));
}

/// Infers a canonical `"N/D"` signature when only [beatsPerBar] was supplied (`3.5 -> '7/8'`).
String inferMeterSignatureFromBeatsPerBar(double beatsPerBar) {
  final safe = beatsPerBar > 0.0 ? beatsPerBar : 4.0;
  if ((safe - safe.roundToDouble()).abs() < 1e-4) {
    return '${safe.round().clamp(1, 32)}/4';
  }
  final eighths = safe * 2.0;
  if ((eighths - eighths.roundToDouble()).abs() < 1e-4) {
    return '${eighths.round().clamp(1, 64)}/8';
  }
  final sixteenths = safe * 4.0;
  if ((sixteenths - sixteenths.roundToDouble()).abs() < 1e-4) {
    return '${sixteenths.round().clamp(1, 128)}/16';
  }
  return '4/4';
}

/// One bar's meter span along the song timeline.
typedef MeterBarSpan =
    ({
      int barNumber,
      double startBeat,
      double beatsPerBar,
      int numerator,
      int denominator,
    });

/// Computes 1-based bar spans up to [maxEndBeat] honoring mid-song [meterChanges] and `/8` denominators.
List<MeterBarSpan> computeMeterAwareBarSpans({
  required double maxEndBeat,
  required String baseTimeSignature,
  required List<({int bar, int numerator, int denominator})> meterChanges,
}) {
  final (baseN, baseD, baseBpb) = parseMeterSignatureString(baseTimeSignature);
  final sorted = List<({int bar, int numerator, int denominator})>.from(
    meterChanges,
  )..sort((a, b) => a.bar.compareTo(b.bar));
  final spans = <MeterBarSpan>[];
  int curN = baseN, curD = baseD, mcIdx = 0, barNum = 1;
  double curBpb = baseBpb, cursorBeat = 0.0;
  final limitBeat = math.max(maxEndBeat, baseBpb);
  while (cursorBeat <= limitBeat + curBpb && barNum <= 4096) {
    while (mcIdx < sorted.length && sorted[mcIdx].bar <= barNum) {
      curN = sorted[mcIdx].numerator;
      curD = sorted[mcIdx].denominator;
      curBpb = meterNumeratorDenominatorBeatsPerBar(curN, curD);
      mcIdx++;
    }
    spans.add((
      barNumber: barNum,
      startBeat: cursorBeat,
      beatsPerBar: curBpb,
      numerator: curN,
      denominator: curD,
    ));
    cursorBeat += curBpb;
    barNum++;
  }
  return spans;
}

/// Resolves the start beat of 1-based [targetBar] honoring mid-song [meterChanges].
double computeStartBeatForMeterBar({
  required int targetBar,
  required String baseTimeSignature,
  required List<({int bar, int numerator, int denominator})> meterChanges,
}) {
  if (targetBar <= 1) return 0.0;
  final (baseN, baseD, baseBpb) = parseMeterSignatureString(baseTimeSignature);
  final sorted = List<({int bar, int numerator, int denominator})>.from(
    meterChanges,
  )..sort((a, b) => a.bar.compareTo(b.bar));
  int curN = baseN, curD = baseD, mcIdx = 0;
  double curBpb = baseBpb, beat = 0.0;
  for (int b = 1; b < targetBar && b <= 4096; b++) {
    while (mcIdx < sorted.length && sorted[mcIdx].bar <= b) {
      curN = sorted[mcIdx].numerator;
      curD = sorted[mcIdx].denominator;
      curBpb = meterNumeratorDenominatorBeatsPerBar(curN, curD);
      mcIdx++;
    }
    beat += curBpb;
  }
  return beat;
}

/// Resolves the active [MeterBarSpan] containing [beat].
MeterBarSpan resolveMeterBarSpanAtBeat({
  required double beat,
  required String baseTimeSignature,
  required List<({int bar, int numerator, int denominator})> meterChanges,
}) {
  final safeBeat = math.max(0.0, beat);
  final spans = computeMeterAwareBarSpans(
    maxEndBeat: safeBeat + 16.0,
    baseTimeSignature: baseTimeSignature,
    meterChanges: meterChanges,
  );
  for (final sp in spans) {
    if (safeBeat >= sp.startBeat - 1e-7 &&
        safeBeat < sp.startBeat + sp.beatsPerBar - 1e-6) {
      return sp;
    }
  }
  return spans.isNotEmpty
      ? spans.last
      : (
        barNumber: 1,
        startBeat: 0.0,
        beatsPerBar: 4.0,
        numerator: 4,
        denominator: 4,
      );
}

bool _isDaylightTheme(StudioThemeData? t) =>
    t != null &&
    (t.mode == StudioThemeMode.abletonLight ||
        t.background.computeLuminance() > 0.45);

TextStyle _mono10(Color color, [FontWeight weight = FontWeight.w700]) =>
    TextStyle(
      fontFamily: AppConstants.monoFontFamily,
      fontSize: 10.0,
      height: 1.0,
      fontWeight: weight,
      color: color,
      fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
    );

StudioThemeData _resolveMinimapTheme(
  BuildContext context,
  StudioThemeData? explicitTheme,
) => StudioThemeScope.resolveEffective(context, explicit: explicitTheme);

/// Arrangement Overview Minimap (`M3.6`, `24 px` high).
///
/// Supports click/drag horizontal scrolling and Ableton-style vertical
/// drag-to-zoom (drag down = zoom in, drag up = zoom out) anchored on the beat
/// where the drag started.
class ArrangementOverviewMinimap extends StatefulWidget {
  const ArrangementOverviewMinimap({
    required this.scrollStartBeat,
    required this.visibleBeats,
    required this.totalBeats,
    required this.tracks,
    required this.clipsForTrack,
    required this.onScrollBeatChanged,
    this.onZoomAtBeat,
    this.playheadBeat,
    this.height = 24.0,
    this.studioTheme,
    this.onSeek,
    super.key,
  });

  final double scrollStartBeat, visibleBeats, totalBeats, height;
  final List<ArrangementTrackStrip> tracks;
  final List<ArrangementClipBlock> Function(String trackId) clipsForTrack;
  final ValueChanged<double> onScrollBeatChanged;
  final void Function(double anchorBeat, double scaleFactor)? onZoomAtBeat;
  final double? playheadBeat;
  final StudioThemeData? studioTheme;
  final ValueChanged<double>? onSeek;

  static const double defaultProjectTotalBeats = 256.0;
  static const double _kVerticalZoomSensitivity = 0.015;

  static StudioThemeData? maybeScopedTheme(BuildContext context) {
    final scope = StudioThemeScope.maybeOf(context);
    return scope != null
        ? StudioThemeScope.resolveEffective(context, explicit: scope.theme)
        : null;
  }

  static StudioThemeData resolveEffectiveTheme(
    BuildContext context,
    StudioThemeData mgrTheme, {
    required bool isScopeLightMode,
  }) {
    final resolved = _resolveMinimapTheme(context, mgrTheme);
    if (_isDaylightTheme(resolved) || !isScopeLightMode) return resolved;
    return mgrTheme.copyWith(
      background: const Color(0xFFD6D6D6),
      surface: const Color(0xFFE2E2E2),
      interactiveSurface: const Color(0xFFC8C8C8),
      card: const Color(0xFFEDEDED),
      border: const Color(0xFFAAAAAA),
      divider: const Color(0xFFB8B8B8),
      primaryText: const Color(0xFF1A1A1A),
      secondaryText: const Color(0xFF4A4A4A),
      mutedText: const Color(0xFF5A5A5A),
    );
  }

  @override
  State<ArrangementOverviewMinimap> createState() =>
      _ArrangementOverviewMinimapState();
}

class _ArrangementOverviewMinimapState
    extends State<ArrangementOverviewMinimap> {
  double? _panAnchorBeat;

  @override
  Widget build(BuildContext context) {
    final effectiveBeats = math.max(widget.totalBeats, 1.0);
    final audioTracks = widget.tracks
        .where(
          (ArrangementTrackStrip t) =>
              t.trackId.toLowerCase() != 'stage' &&
              t.name.toLowerCase() != 'stage',
        )
        .toList(growable: false);
    final outerThemeManager = StudioThemeScope.maybeOf(context)?.themeManager;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[outerThemeManager]),
      builder: (BuildContext context, _) {
        final theme = _resolveMinimapTheme(context, widget.studioTheme);
        final isLightMode = _isDaylightTheme(theme);
        final activeCyan =
            isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
        return Container(
          key: const Key('arrangement_overview_minimap'),
          height: widget.height,
          decoration: BoxDecoration(
            color: theme.card,
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(color: theme.divider, width: 0.8),
          ),
          child: LayoutBuilder(
            builder: (BuildContext context, BoxConstraints constraints) {
              final totalW = math.max(constraints.maxWidth, 64.0);
              final viewportW =
                  ((widget.visibleBeats / effectiveBeats) * totalW)
                      .clamp(14.0, totalW)
                      .toDouble();
              final viewportLeft =
                  ((widget.scrollStartBeat / effectiveBeats) * totalW)
                      .clamp(0.0, math.max(0.0, totalW - viewportW))
                      .toDouble();
              return TonaZeroLatencyTap(
                gestureKey: const Key('arrangement_minimap_canvas'),
                behavior: HitTestBehavior.opaque,
                onDoubleTap: () {
                  widget.onScrollBeatChanged(0.0);
                  widget.onSeek?.call(0.0);
                },
                onTapDown:
                    (TapDownDetails d) =>
                        _handleTap(d.localPosition.dx, totalW, effectiveBeats),
                onPanStart: (DragStartDetails d) {
                  _panAnchorBeat =
                      ((d.localPosition.dx / totalW).clamp(0.0, 1.0) *
                              effectiveBeats)
                          .toDouble();
                },
                onPanUpdate: (DragUpdateDetails d) {
                  if (d.delta.dx != 0.0) {
                    _handleDrag(d.delta.dx, totalW, effectiveBeats);
                  }
                  if (widget.onZoomAtBeat != null && d.delta.dy.abs() > 0.0) {
                    final anchor =
                        _panAnchorBeat ??
                        (widget.scrollStartBeat + widget.visibleBeats * 0.5);
                    final factor = math
                        .exp(
                          d.delta.dy *
                              ArrangementOverviewMinimap
                                  ._kVerticalZoomSensitivity,
                        )
                        .clamp(0.5, 2.0);
                    widget.onZoomAtBeat!(anchor, factor);
                  }
                },
                onPanEnd: (_) => _panAnchorBeat = null,
                onPanCancel: () => _panAnchorBeat = null,
                child: Stack(
                  clipBehavior: Clip.hardEdge,
                  children: <Widget>[
                    CustomPaint(
                      size: Size(totalW, widget.height),
                      painter: MinimapClipsPainter(
                        tracks: audioTracks,
                        clipsForTrack: widget.clipsForTrack,
                        totalBeats: effectiveBeats,
                        rowSeparatorColor: theme.divider,
                        isLightMode: isLightMode,
                      ),
                    ),
                    if (widget.playheadBeat != null)
                      Positioned(
                        left:
                            ((widget.playheadBeat! / effectiveBeats) * totalW)
                                .clamp(0.0, totalW - 0.8)
                                .toDouble(),
                        top: 0.0,
                        bottom: 0.0,
                        width: 0.8,
                        child: IgnorePointer(
                          child: Container(
                            key: const Key('arrangement_minimap_playhead_bar'),
                            color: activeCyan,
                          ),
                        ),
                      ),
                    Positioned(
                      key: const Key('arrangement_minimap_viewport'),
                      left: viewportLeft,
                      top: 0.5,
                      bottom: 0.5,
                      width: viewportW,
                      child: Container(
                        decoration: BoxDecoration(
                          color: theme.primaryText.withValues(
                            alpha: isLightMode ? 0.14 : 0.10,
                          ),
                          borderRadius: BorderRadius.circular(5.0),
                          border: Border.all(
                            color: theme.secondaryText.withValues(alpha: 0.50),
                            width: 0.8,
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
              );
            },
          ),
        );
      },
    );
  }

  void _handleTap(double localX, double totalW, double effectiveBeats) {
    final tappedBeat = (localX / totalW) * effectiveBeats;
    widget.onScrollBeatChanged(
      (tappedBeat - widget.visibleBeats / 2.0)
          .clamp(0.0, math.max(0.0, effectiveBeats - widget.visibleBeats))
          .toDouble(),
    );
  }

  void _handleDrag(double deltaDx, double totalW, double effectiveBeats) {
    final deltaBeats = (deltaDx / totalW) * effectiveBeats;
    widget.onScrollBeatChanged(
      (widget.scrollStartBeat + deltaBeats)
          .clamp(0.0, math.max(0.0, effectiveBeats - widget.visibleBeats))
          .toDouble(),
    );
  }
}

/// Arrangement overview minimap row with title header and responsive LayoutBuilder.
class ArrangementMinimapRow extends StatelessWidget {
  const ArrangementMinimapRow({
    required this.effectiveLeftColumnWidth,
    required this.scrollStartBeat,
    required this.pxPerBeat,
    required this.totalTimelineBeats,
    required this.strips,
    required this.clipsForTrack,
    required this.onScrollBeatChanged,
    required this.currentBeat,
    required this.onSeek,
    this.onZoomAtBeat,
    this.studioTheme,
    this.onViewportWidthReported,
    super.key,
  });

  final double effectiveLeftColumnWidth, scrollStartBeat, pxPerBeat;
  final double totalTimelineBeats, currentBeat;
  final List<ArrangementTrackStrip> strips;
  final List<ArrangementClipBlock> Function(String trackId) clipsForTrack;
  final ValueChanged<double> onScrollBeatChanged, onSeek;
  final void Function(double anchorBeat, double scaleFactor)? onZoomAtBeat;
  final StudioThemeData? studioTheme;
  final ValueChanged<double>? onViewportWidthReported;

  @override
  Widget build(BuildContext context) {
    final outerThemeManager = StudioThemeScope.maybeOf(context)?.themeManager;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[outerThemeManager]),
      builder: (BuildContext context, _) {
        final theme = _resolveMinimapTheme(context, studioTheme);
        return Container(
          key: const Key('arrange_overview_minimap'),
          height: 26.0,
          color: theme.surface,
          padding: const EdgeInsets.symmetric(horizontal: 8.0, vertical: 1.0),
          child: Row(
            children: <Widget>[
              SizedBox(
                width: effectiveLeftColumnWidth - 8.0,
                child: Padding(
                  padding: const EdgeInsets.only(right: 6.0),
                  child: Align(
                    alignment: Alignment.centerLeft,
                    child: TonaZeroLatencyTap.ink(
                      gestureKey: const Key(
                        'timeline_minimap_reset_scroll_btn',
                      ),
                      onTap: () => onScrollBeatChanged(0.0),
                      onDoubleTap: () {
                        onScrollBeatChanged(0.0);
                        onSeek(0.0);
                      },
                      borderRadius: BorderRadius.circular(5.0),
                      child: Container(
                        key: const Key('timeline_minimap_reset_scroll_badge'),
                        height: 24.0,
                        padding: const EdgeInsets.symmetric(horizontal: 4.0),
                        decoration: BoxDecoration(
                          color: Colors.transparent,
                          borderRadius: BorderRadius.circular(5.0),
                        ),
                        child: Center(
                          widthFactor: 1.0,
                          child: TonaSvgIcon(
                            TonaIcon.minimap,
                            size: 11.5,
                            color: theme.mutedText,
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
              Expanded(
                child: LayoutBuilder(
                  builder: (BuildContext context, BoxConstraints constraints) {
                    final totalW = math.max(constraints.maxWidth, 64.0);
                    if (onViewportWidthReported != null) {
                      WidgetsBinding.instance.addPostFrameCallback(
                        (_) => onViewportWidthReported!(totalW),
                      );
                    }
                    return ArrangementOverviewMinimap(
                      height: 15.0,
                      scrollStartBeat: scrollStartBeat,
                      visibleBeats: totalW / pxPerBeat,
                      totalBeats: totalTimelineBeats,
                      tracks: strips,
                      clipsForTrack: clipsForTrack,
                      playheadBeat: currentBeat,
                      studioTheme: theme,
                      onScrollBeatChanged: onScrollBeatChanged,
                      onZoomAtBeat: onZoomAtBeat,
                      onSeek: onSeek,
                    );
                  },
                ),
              ),
            ],
          ),
        );
      },
    );
  }
}

/// Paints mini colored clip blocks across all arrangement tracks in the minimap.
class MinimapClipsPainter extends CustomPainter {
  MinimapClipsPainter({
    required this.tracks,
    required this.clipsForTrack,
    required this.totalBeats,
    this.rowSeparatorColor = const Color(0xFF131924),
    this.isLightMode = false,
  }) : _clipsByTrack = <String, List<ArrangementClipBlock>>{
         for (final ArrangementTrackStrip t in tracks)
           t.trackId: List<ArrangementClipBlock>.unmodifiable(
             clipsForTrack(t.trackId),
           ),
       };

  final List<ArrangementTrackStrip> tracks;
  final List<ArrangementClipBlock> Function(String trackId) clipsForTrack;
  final double totalBeats;
  final Color rowSeparatorColor;
  final bool isLightMode;
  final Map<String, List<ArrangementClipBlock>> _clipsByTrack;

  Color get effectiveRowSeparatorColor =>
      isLightMode && rowSeparatorColor.computeLuminance() < 0.2
          ? const Color(0xFFCBD5E1)
          : rowSeparatorColor;

  Color effectiveClipColor(Color trackColor) =>
      (isLightMode && trackColor.computeLuminance() > 0.45)
          ? Color.lerp(trackColor, const Color(0xFF0F172A), 0.35)!
          : trackColor;

  @override
  void paint(Canvas canvas, Size size) {
    if (tracks.isEmpty || size.width <= 0 || size.height <= 0) return;
    final trackH = (size.height - 2.0) / math.max(1, tracks.length);
    final bgPaint = Paint()..color = effectiveRowSeparatorColor;
    final clipPaint = Paint()..style = PaintingStyle.fill;
    for (int t = 0; t < tracks.length; t++) {
      final strip = tracks[t];
      final trackY = 1.0 + t * trackH;
      if (t > 0) {
        canvas.drawLine(
          Offset(0.0, trackY),
          Offset(size.width, trackY),
          bgPaint,
        );
      }
      final clips =
          _clipsByTrack[strip.trackId] ?? clipsForTrack(strip.trackId);
      final baseColor = effectiveClipColor(strip.color);
      for (final clip in clips) {
        final startX = (clip.startBeat / totalBeats) * size.width;
        final clipW = math.max(
          2.0,
          (clip.lengthBeats / totalBeats) * size.width,
        );
        clipPaint.color = baseColor.withValues(
          alpha: isLightMode ? 0.82 : 0.65,
        );
        final rect = Rect.fromLTWH(
          startX.clamp(0.0, size.width),
          trackY + 0.5,
          clipW.clamp(1.0, size.width),
          math.max(1.0, trackH - 1.0),
        );
        canvas.drawRRect(
          RRect.fromRectAndRadius(rect, const Radius.circular(1.0)),
          clipPaint,
        );
      }
    }
  }

  @override
  bool shouldRepaint(covariant MinimapClipsPainter oldDelegate) {
    if (oldDelegate.totalBeats != totalBeats ||
        oldDelegate.rowSeparatorColor != rowSeparatorColor ||
        oldDelegate.isLightMode != isLightMode ||
        oldDelegate.tracks.length != tracks.length) {
      return true;
    }
    for (int i = 0; i < tracks.length; i++) {
      final curTrack = tracks[i], oldTrack = oldDelegate.tracks[i];
      if (curTrack.trackId != oldTrack.trackId ||
          curTrack.color != oldTrack.color) {
        return true;
      }
      final curClips =
          _clipsByTrack[curTrack.trackId] ?? clipsForTrack(curTrack.trackId);
      final oldClips =
          oldDelegate._clipsByTrack[oldTrack.trackId] ??
          oldDelegate.clipsForTrack(oldTrack.trackId);
      if (curClips.length != oldClips.length) return true;
      for (int c = 0; c < curClips.length; c++) {
        final curClip = curClips[c], oldClip = oldClips[c];
        if (curClip.clipId != oldClip.clipId ||
            curClip.startBeat != oldClip.startBeat ||
            curClip.lengthBeats != oldClip.lengthBeats) {
          return true;
        }
      }
    }
    return false;
  }
}
