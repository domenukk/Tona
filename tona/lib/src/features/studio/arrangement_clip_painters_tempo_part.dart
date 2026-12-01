part of 'arrangement_clip_painters.dart';

const Set<String> _kLegacyAutoDerivedClipHexes = <String>{
  'D49B54',
  '5B9BD5',
  '8E7CC3',
  '56A88A',
};

bool _isLegacyAutoDerivedClipHex(String hex) => _kLegacyAutoDerivedClipHexes
    .contains(hex.replaceAll('#', '').trim().toUpperCase());

Color _parseClipHexColor(String hex, Color fallback) {
  final clean = hex.replaceAll('#', '').trim();
  final val = clean.length == 6 ? int.tryParse('0xFF$clean') : null;
  return val != null ? Color(val) : fallback;
}

/// Resolves per-clip color override when set via `set_clip_color`, falling back to [stripColor].
Color resolveEffectiveArrangementClipColor(
  TonaStudioController controller,
  ArrangementClipBlock clip,
  Color stripColor,
) {
  for (final ev in controller.studioEventLog.reversed) {
    if (ev['event_kind'] == 'set_clip_color' && ev['clip_id'] == clip.clipId) {
      final hex = ev['color_hex'];
      if (hex is String && hex.isNotEmpty) {
        return _parseClipHexColor(hex, stripColor);
      }
    }
  }
  if (clip.colorHex != null &&
      clip.colorHex!.isNotEmpty &&
      !_isLegacyAutoDerivedClipHex(clip.colorHex!)) {
    return _parseClipHexColor(clip.colorHex!, stripColor);
  }
  final sliceClips = controller.store.arrangementSlice?.clips;
  if (sliceClips != null) {
    final trackHex =
        controller.store.tracksMixerSlice?.tracks
            .where((t) => t.name == clip.trackId)
            .firstOrNull
            ?.colorHex;
    for (final sc in sliceClips) {
      final matches =
          sc.name == clip.clipId ||
          '${sc.id.value}' == clip.clipId ||
          (sc.name == clip.label &&
              (sc.start.value - clip.startBeat).abs() < 0.05);
      if (matches &&
          sc.colorHex.isNotEmpty &&
          !_isLegacyAutoDerivedClipHex(sc.colorHex) &&
          (trackHex == null ||
              sc.colorHex.toLowerCase() != trackHex.toLowerCase())) {
        return _parseClipHexColor(sc.colorHex, stripColor);
      }
    }
  }
  return stripColor;
}

/// Master Tempo (`BPM`) and Polyrhythm/Time-Signature map painter.
class MasterTempoLanePainter extends CustomPainter {
  const MasterTempoLanePainter({
    required this.nodes,
    required this.currentBeat,
    this.scrollStartBeat = 0.0,
    this.pxPerBeat = 18.0,
    this.isLightMode = false,
  });

  final List<TempoAutomationNode> nodes;
  final double currentBeat;
  final double scrollStartBeat;
  final double pxPerBeat;
  final bool isLightMode;

  Color get activeAmberColor =>
      isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;

  static (double, double) resolveBpmBounds(List<TempoAutomationNode> nodes) {
    if (nodes.length <= 1) return (60.0, 220.0);
    double minB = nodes.first.bpm;
    double maxB = nodes.first.bpm;
    for (final n in nodes) {
      if (n.bpm < minB) minB = n.bpm;
      if (n.bpm > maxB) maxB = n.bpm;
    }
    if (maxB - minB < 3.0) return (60.0, 220.0);
    return (minB - 3.0, maxB + 3.0);
  }

  double _bpmToY(double bpm, double minB, double span, Size size) {
    final normBpm = ((bpm - minB) / span).clamp(0.0, 1.0);
    return (1.0 - normBpm) * (size.height - 4.0) + 2.0;
  }

  double resolveTerminalY(Size size) {
    if (nodes.isEmpty) return size.height * 0.45;
    final (minB, maxB) = resolveBpmBounds(nodes);
    return _bpmToY(nodes.last.bpm, minB, math.max(1.0, maxB - minB), size);
  }

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width <= 4.0 || size.height <= 4.0 || nodes.isEmpty) return;
    final (minB, maxB) = resolveBpmBounds(nodes);
    final span = math.max(1.0, maxB - minB);
    final linePaint =
        Paint()
          ..color = activeAmberColor
          ..strokeWidth = 1.4
          ..style = PaintingStyle.stroke;
    final fillPaint =
        Paint()
          ..color = activeAmberColor.withValues(alpha: 0.14)
          ..style = PaintingStyle.fill;

    final firstX = ((nodes.first.beat - scrollStartBeat) * pxPerBeat).clamp(
      0.0,
      size.width,
    );
    final firstY = _bpmToY(nodes.first.bpm, minB, span, size);
    final path = Path()..moveTo(0.0, firstY);
    final fillPath =
        Path()
          ..moveTo(0.0, size.height)
          ..lineTo(0.0, firstY);
    if (firstX > 0.0) {
      path.lineTo(firstX, firstY);
      fillPath.lineTo(firstX, firstY);
    }

    double curY = firstY;
    for (int i = 0; i < nodes.length - 1; i++) {
      final cur = nodes[i];
      final next = nodes[i + 1];
      curY = _bpmToY(cur.bpm, minB, span, size);
      final nextX = ((next.beat - scrollStartBeat) * pxPerBeat).clamp(
        0.0,
        size.width,
      );
      final nextY = _bpmToY(next.bpm, minB, span, size);
      if (!cur.isRamp) {
        path
          ..lineTo(nextX, curY)
          ..lineTo(nextX, nextY);
        fillPath
          ..lineTo(nextX, curY)
          ..lineTo(nextX, nextY);
      } else {
        path.lineTo(nextX, nextY);
        fillPath.lineTo(nextX, nextY);
      }
      curY = nextY;
    }

    final lastY = resolveTerminalY(size);
    path.lineTo(size.width, lastY);
    fillPath
      ..lineTo(size.width, lastY)
      ..lineTo(size.width, size.height)
      ..close();
    canvas.drawPath(fillPath, fillPaint);
    canvas.drawPath(path, linePaint);
  }

  @override
  bool shouldRepaint(covariant MasterTempoLanePainter oldDelegate) {
    if (oldDelegate.scrollStartBeat != scrollStartBeat ||
        oldDelegate.pxPerBeat != pxPerBeat ||
        oldDelegate.isLightMode != isLightMode ||
        oldDelegate.nodes.length != nodes.length) {
      return true;
    }
    for (int i = 0; i < nodes.length; i++) {
      final oldN = oldDelegate.nodes[i];
      final n = nodes[i];
      if (oldN.beat != n.beat ||
          oldN.bpm != n.bpm ||
          oldN.timeSignature != n.timeSignature ||
          oldN.isRamp != n.isRamp) {
        return true;
      }
    }
    return false;
  }
}

/// Dedicated high-frequency playhead painter rendered within a RepaintBoundary.
class TimelinePlayheadPainter extends CustomPainter {
  const TimelinePlayheadPainter({
    required this.playheadX,
    required this.viewportWidth,
    this.resolvePlayheadX,
    this.color = AppConstants.accentCyan,
    this.isLightMode = false,
    super.repaint,
  });

  final double playheadX;
  final double Function()? resolvePlayheadX;
  final double viewportWidth;
  final Color color;
  final bool isLightMode;

  Color get effectiveColor =>
      isLightMode && color.computeLuminance() > 0.35
          ? Color.lerp(color, const Color(0xFF0F172A), 0.38)!
          : color;

  @override
  void paint(Canvas canvas, Size size) {
    final x = resolvePlayheadX != null ? resolvePlayheadX!() : playheadX;
    if (x < 0.0 || x > viewportWidth) return;
    final paint =
        Paint()
          ..color = effectiveColor
          ..strokeWidth = 1.5;
    canvas.drawLine(Offset(x, 0.0), Offset(x, size.height), paint);
  }

  @override
  bool shouldRepaint(covariant TimelinePlayheadPainter oldDelegate) {
    return oldDelegate.playheadX != playheadX ||
        oldDelegate.resolvePlayheadX != resolvePlayheadX ||
        oldDelegate.viewportWidth != viewportWidth ||
        oldDelegate.color != color ||
        oldDelegate.isLightMode != isLightMode;
  }
}

/// Active-clip-only foreground playhead and sounding-step overlay painter (`M41.8b`).
///
/// Subscribes via `super(repaint: inClipPlayheadBeat)` to a per-clip notifier
/// whose value remains `null` whenever the playhead is outside `[clip.startBeat, clip.endBeat)`,
/// guaranteeing `0` notifications and `0` repaints across all inactive clips.
class ArrangementClipPlayheadOverlayPainter extends CustomPainter {
  const ArrangementClipPlayheadOverlayPainter({
    required this.inClipPlayheadBeat,
    required this.clip,
    this.isLightMode = false,
    this.stepBlocks = const <double>[],
  }) : super(repaint: inClipPlayheadBeat);

  /// Total foreground playhead overlay `paint()` invocations (`M41.8b`).
  @visibleForTesting
  static int debugOverlayPaintCount = 0;

  /// Per-clip foreground playhead overlay `paint()` invocations keyed by `clipId` (`M41.8b`).
  @visibleForTesting
  static final Map<String, int> debugOverlayPaintCountByClipId =
      <String, int>{};

  @visibleForTesting
  static void resetDebugPaintCounts() {
    debugOverlayPaintCount = 0;
    debugOverlayPaintCountByClipId.clear();
  }

  final ValueListenable<double?> inClipPlayheadBeat;
  final ArrangementClipBlock clip;
  final bool isLightMode;
  final List<double> stepBlocks;

  Color get activeCyanColor =>
      isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;

  @override
  void paint(Canvas canvas, Size size) {
    debugOverlayPaintCount++;
    debugOverlayPaintCountByClipId[clip.clipId] =
        (debugOverlayPaintCountByClipId[clip.clipId] ?? 0) + 1;
    final beat = inClipPlayheadBeat.value;
    if (beat == null ||
        clip.isMuted ||
        size.width <= 2.0 ||
        size.height <= 2.0 ||
        clip.lengthBeats <= 0.0 ||
        beat < clip.startBeat ||
        beat >= clip.endBeat) {
      return;
    }

    if (stepBlocks.isNotEmpty) {
      _paintActiveStepHighlight(canvas, size, beat);
    }

    final relBeat = beat - clip.startBeat;
    final px = ((relBeat / clip.lengthBeats).clamp(0.0, 1.0) * size.width)
        .clamp(0.5, size.width - 0.5);
    final playheadPaint =
        Paint()
          ..color = activeCyanColor
          ..strokeWidth = 1.5;
    canvas.drawLine(Offset(px, 0.0), Offset(px, size.height), playheadPaint);
  }

  void _paintActiveStepHighlight(Canvas canvas, Size size, double beat) {
    final stepCount = stepBlocks.length;
    if (stepCount <= 0) return;
    final refBeats = clip.loopLengthBeats > 0.5 ? clip.loopLengthBeats : 4.0;
    final stepDurBeats = refBeats / stepCount;
    final visibleSlots = math.max(
      1,
      (clip.lengthBeats / stepDurBeats).ceil().clamp(1, 64),
    );
    final relStepBeat = beat - clip.startBeat;
    final activeSlot = (relStepBeat / stepDurBeats).floor().clamp(
      0,
      visibleSlots - 1,
    );
    final startStepOffset = (clip.slipOffsetBeats / stepDurBeats).floor();
    final stepIdx =
        ((activeSlot + startStepOffset) % stepCount + stepCount) % stepCount;
    final raw = stepBlocks[stepIdx];
    if (raw <= 0.0) return;
    final hInset = size.width >= 32.0 ? 4.0 : 0.0;
    final usableW = math.max(4.0, size.width - hInset * 2.0);
    final stepW = usableW / visibleSlots;
    final barW = math.max(2.5, stepW - 2.0);
    final availH = math.max(8.0, size.height - 6.0);
    final yNorm = raw.clamp(0.08, 0.92);
    final y = math.max(1.0, (1.0 - yNorm) * (availH - 4.5) + 1.2);
    final rrect = RRect.fromRectAndRadius(
      Rect.fromLTWH(hInset + activeSlot * stepW + 1.0, y, barW, 5.6),
      const Radius.circular(1.5),
    );
    final activeFillPaint =
        Paint()
          ..color = const Color(0xFFFFFFFF)
          ..style = PaintingStyle.fill;
    final activeBorderPaint =
        Paint()
          ..color = activeCyanColor
          ..strokeWidth = 2.0
          ..style = PaintingStyle.stroke;
    canvas.drawRRect(rrect, activeFillPaint);
    canvas.drawRRect(rrect, activeBorderPaint);
  }

  @override
  bool shouldRepaint(
    covariant ArrangementClipPlayheadOverlayPainter oldDelegate,
  ) {
    return oldDelegate.inClipPlayheadBeat != inClipPlayheadBeat ||
        oldDelegate.isLightMode != isLightMode ||
        oldDelegate.clip.clipId != clip.clipId ||
        oldDelegate.clip.startBeat != clip.startBeat ||
        oldDelegate.clip.lengthBeats != clip.lengthBeats ||
        oldDelegate.clip.loopLengthBeats != clip.loopLengthBeats ||
        oldDelegate.clip.slipOffsetBeats != clip.slipOffsetBeats ||
        oldDelegate.clip.isMuted != clip.isMuted ||
        !listEquals(oldDelegate.stepBlocks, stepBlocks);
  }
}
