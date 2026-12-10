part of 'arrangement_clip_painters.dart';

/// Perceptually balanced surface, header, border, and note colors for an arrangement clip card.
///
/// Prevents dark-mode RGB alpha-wash muddiness (especially on warm yellow/amber/orange hues)
/// by rendering a vibrant, true-hue header bar with contrast-matched ink over a clean deep-tinted
/// clip body and luminous MIDI/waveform accents.
class ClipCardSurfaceColors {
  const ClipCardSurfaceColors({
    required this.headerFill,
    required this.headerText,
    required this.headerIcon,
    required this.bodyTop,
    required this.bodyBottom,
    required this.border,
    required this.noteAccent,
  });

  final Color headerFill;
  final Color headerText;
  final Color headerIcon;
  final Color bodyTop;
  final Color bodyBottom;
  final Color border;
  final Color noteAccent;

  static const Color _darkInk = Color(0xFF0B0F19);
  static const Color _darkBodyBase = Color(0xFF141824);
  static const Color _darkBodyDeep = Color(0xFF10141F);

  static Color _sanitizeBaseAccent(Color base) {
    final hsl = HSLColor.fromColor(base);
    final isWarmMudZone = hsl.hue >= 18.0 && hsl.hue <= 66.0;
    final targetSat =
        isWarmMudZone
            ? hsl.saturation.clamp(0.78, 0.94)
            : hsl.saturation.clamp(0.66, 0.90);
    final targetLight =
        isWarmMudZone
            ? hsl.lightness.clamp(0.60, 0.70)
            : hsl.lightness.clamp(0.58, 0.70);
    return hsl.withSaturation(targetSat).withLightness(targetLight).toColor();
  }

  static double _wcagContrast(Color a, Color b) {
    final l1 = a.computeLuminance();
    final l2 = b.computeLuminance();
    return l1 > l2 ? (l1 + 0.05) / (l2 + 0.05) : (l2 + 0.05) / (l1 + 0.05);
  }

  static Color _bestInkOn(Color bg) =>
      _wcagContrast(bg, _darkInk) >= _wcagContrast(bg, Colors.white)
          ? _darkInk
          : Colors.white;

  static ClipCardSurfaceColors resolve(
    Color base, {
    required bool isLightMode,
    required bool isMuted,
    required StudioThemeData theme,
  }) {
    if (isMuted) {
      return ClipCardSurfaceColors(
        headerFill: theme.interactiveSurface.withValues(
          alpha: isLightMode ? 0.75 : 0.65,
        ),
        headerText: theme.secondaryText,
        headerIcon: theme.secondaryText,
        bodyTop: theme.surface.withValues(alpha: 0.45),
        bodyBottom: theme.background.withValues(alpha: 0.35),
        border: theme.divider,
        noteAccent: theme.secondaryText,
      );
    }

    final cleanAccent = _sanitizeBaseAccent(base);
    final hsl = HSLColor.fromColor(cleanAccent);
    final isWarmHue = hsl.hue >= 18.0 && hsl.hue <= 68.0;
    final isBlueVioletHue = hsl.hue >= 210.0 && hsl.hue <= 300.0;

    if (isLightMode) {
      final header =
          hsl
              .withSaturation(hsl.saturation.clamp(0.64, 0.86))
              .withLightness(
                isBlueVioletHue
                    ? hsl.lightness.clamp(0.66, 0.74)
                    : hsl.lightness.clamp(0.58, 0.68),
              )
              .toColor();
      final bodyTop = Color.lerp(Colors.white, cleanAccent, 0.14)!;
      final bodyBottom = Color.lerp(Colors.white, cleanAccent, 0.07)!;
      final noteColor =
          hsl
              .withSaturation(hsl.saturation.clamp(0.72, 0.92))
              .withLightness(hsl.lightness.clamp(0.38, 0.48))
              .toColor();
      final textOnHeader = _bestInkOn(header);
      return ClipCardSurfaceColors(
        headerFill: header,
        headerText: textOnHeader,
        headerIcon: textOnHeader.withValues(alpha: 0.78),
        bodyTop: bodyTop,
        bodyBottom: bodyBottom,
        border: noteColor.withValues(alpha: 0.55),
        noteAccent: noteColor,
      );
    }

    final header =
        hsl
            .withSaturation(hsl.saturation.clamp(0.70, 0.88))
            .withLightness(
              isBlueVioletHue
                  ? hsl.lightness.clamp(0.68, 0.76)
                  : (isWarmHue
                      ? hsl.lightness.clamp(0.62, 0.70)
                      : hsl.lightness.clamp(0.60, 0.70)),
            )
            .toColor();
    final textOnHeader = _bestInkOn(header);
    final topMix = isWarmHue ? 0.10 : 0.14;
    final bottomMix = isWarmHue ? 0.05 : 0.07;
    final bodyTop = Color.lerp(_darkBodyBase, cleanAccent, topMix)!;
    final bodyBottom = Color.lerp(_darkBodyDeep, cleanAccent, bottomMix)!;
    final noteColor =
        hsl
            .withSaturation(hsl.saturation.clamp(0.76, 0.94))
            .withLightness(hsl.lightness.clamp(0.66, 0.76))
            .toColor();
    return ClipCardSurfaceColors(
      headerFill: header,
      headerText: textOnHeader,
      headerIcon: textOnHeader.withValues(alpha: 0.76),
      bodyTop: bodyTop,
      bodyBottom: bodyBottom,
      border: cleanAccent.withValues(alpha: 0.58),
      noteAccent: noteColor,
    );
  }
}

final Expando<({String markerId, double beatOffset})> _warpMarkerDragByState =
    Expando<({String markerId, double beatOffset})>('clipWarpMarkerDragState');

extension _ArrangementClipWarpMarkersExt
    on _InteractiveArrangementClipCardState {
  /// Builds draggable per-clip transient warp markers directly over audio clips
  /// inside `CenterArrangementTimeline`, emitting Rust-SSOT `move_warp_marker` events (`M40.3`).
  List<Widget> _buildClipWarpMarkerOverlays({
    required double clipW,
    required double clipH,
    required bool isSelected,
    required bool isLightMode,
  }) {
    final warpToolActive = controller.activeEditTool == 'warp';
    final hasRealSample =
        (clip.samplePath?.trim().isNotEmpty ?? false) ||
        (clip.sampleDisplayName?.trim().isNotEmpty ?? false);
    final showWarpOverlay =
        !_isSlipGesture &&
        clip.isAudioClip &&
        clipW >= 32.0 &&
        (warpToolActive ||
            (hasRealSample &&
                (isSelected || _isHovered) &&
                clip.warpMode != ArrangementClipWarpMode.off));
    if (!showWarpOverlay) return const <Widget>[];
    final markers = controller.warpMarkersForClip(clip.clipId, clip: clip);
    if (markers.isEmpty) return const <Widget>[];
    final clipLen = math.max(0.25, clip.lengthBeats);
    final markerColor =
        isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;
    final activeDrag = _warpMarkerDragByState[this];
    final out = <Widget>[];
    for (int i = 0; i < markers.length; i++) {
      final marker = markers[i];
      final liveBeat =
          (activeDrag != null && activeDrag.markerId == marker.id)
              ? activeDrag.beatOffset
              : marker.timelineBeat;
      final frac = (liveBeat / clipLen).clamp(0.0, 1.0);
      final markerX = frac * clipW;
      final leftPx =
          (markerX - 6.0).clamp(0.0, math.max(0.0, clipW - 12.0)).toDouble();
      out.add(
        Positioned(
          key: ValueKey<String>(
            'clip_warp_marker_slot_${clip.clipId}_${marker.id}',
          ),
          left: leftPx,
          top: 0.0,
          width: 12.0,
          height: math.max(12.0, clipH),
          child: MouseRegion(
            cursor: SystemMouseCursors.resizeLeftRight,
            child: Tooltip(
              message:
                  'Warp marker ${liveBeat.toStringAsFixed(2)}b · Drag to stretch · Double-tap snaps to grid · Right-click deletes',
              child: GestureDetector(
                key: Key('clip_warp_marker_${clip.clipId}_${marker.id}'),
                behavior: HitTestBehavior.opaque,
                onDoubleTap: () {
                  final snapped =
                      controller.arranger.snapBeatToGrid(
                        clip.startBeat + marker.timelineBeat,
                        magneticSnapEnabled: true,
                        bypassSnap: false,
                        tripletGridEnabled: controller.tripletGridEnabled,
                      ) -
                      clip.startBeat;
                  controller.moveClipWarpMarker(
                    clip: clip,
                    markerId: marker.id,
                    beatOffset: snapped,
                    commit: true,
                  );
                },
                onSecondaryTap:
                    markers.length > 1
                        ? () => controller.removeClipWarpMarker(
                          clip: clip,
                          markerId: marker.id,
                        )
                        : null,
                onHorizontalDragStart: (DragStartDetails d) {
                  if (_isSlipGesture) {
                    _beginClipDrag(
                      d,
                      ClipDragGestureKind.slip,
                      safeTotalW: math.max(timelineTotalWidth, 64.0),
                    );
                    return;
                  }
                  _warpMarkerDragByState[this] = (
                    markerId: marker.id,
                    beatOffset: marker.timelineBeat,
                  );
                  _requestClipCardRepaint();
                },
                onHorizontalDragUpdate: (DragUpdateDetails d) {
                  if (_isSlipGesture) {
                    _updateClipMoveOrSlip(
                      d,
                      math.max(timelineTotalWidth, 64.0),
                    );
                    return;
                  }
                  final cur =
                      _warpMarkerDragByState[this]?.beatOffset ??
                      marker.timelineBeat;
                  final deltaBeats =
                      (d.delta.dx / math.max(1.0, clipW)) * clipLen;
                  final nextBeat =
                      (cur + deltaBeats).clamp(0.0, clipLen).toDouble();
                  _warpMarkerDragByState[this] = (
                    markerId: marker.id,
                    beatOffset: nextBeat,
                  );
                  controller.moveClipWarpMarker(
                    clip: clip,
                    markerId: marker.id,
                    beatOffset: nextBeat,
                    commit: false,
                  );
                  _requestClipCardRepaint();
                },
                onHorizontalDragEnd: (_) {
                  if (_isSlipGesture) {
                    controller.arranger.endDragGeometry(commit: true);
                    return;
                  }
                  final drag = _warpMarkerDragByState[this];
                  _warpMarkerDragByState[this] = null;
                  if (drag != null && drag.markerId == marker.id) {
                    final targetBeat =
                        controller.magneticSnapEnabled &&
                                !HardwareKeyboard.instance.isShiftPressed
                            ? controller.arranger.snapBeatToGrid(
                                  clip.startBeat + drag.beatOffset,
                                  magneticSnapEnabled: true,
                                  bypassSnap: false,
                                  tripletGridEnabled:
                                      controller.tripletGridEnabled,
                                ) -
                                clip.startBeat
                            : drag.beatOffset;
                    controller.moveClipWarpMarker(
                      clip: clip,
                      markerId: marker.id,
                      beatOffset: targetBeat,
                      commit: true,
                    );
                  }
                  _requestClipCardRepaint();
                },
                onHorizontalDragCancel: () {
                  _warpMarkerDragByState[this] = null;
                  _requestClipCardRepaint();
                },
                child: CustomPaint(
                  painter: _ClipWarpMarkerHandlePainter(
                    color: markerColor,
                    isActive: activeDrag?.markerId == marker.id,
                  ),
                ),
              ),
            ),
          ),
        ),
      );
    }
    return out;
  }

  void _handleWarpToolTapOnBody(double dx, double clipW) {
    if (!clip.isAudioClip || clipW <= 0.0) return;
    final frac = (dx / clipW).clamp(0.0, 1.0);
    final rawOffset = frac * clip.lengthBeats;
    final snappedOffset =
        controller.magneticSnapEnabled &&
                !HardwareKeyboard.instance.isShiftPressed
            ? (controller.arranger.snapBeatToGrid(
                  clip.startBeat + rawOffset,
                  magneticSnapEnabled: true,
                  bypassSnap: false,
                  tripletGridEnabled: controller.tripletGridEnabled,
                ) -
                clip.startBeat)
            : rawOffset;
    controller.addClipWarpMarker(
      clip: clip,
      beatOffset: snappedOffset.clamp(0.0, clip.lengthBeats).toDouble(),
    );
  }
}

final class _ClipWarpMarkerHandlePainter extends CustomPainter {
  const _ClipWarpMarkerHandlePainter({
    required this.color,
    required this.isActive,
  });

  final Color color;
  final bool isActive;

  @override
  void paint(Canvas canvas, Size size) {
    final midX = size.width * 0.5;
    final linePaint =
        Paint()
          ..color = color.withValues(alpha: isActive ? 0.95 : 0.52)
          ..strokeWidth = isActive ? 1.4 : 0.9;
    double y = 7.0;
    while (y < size.height) {
      canvas.drawLine(
        Offset(midX, y),
        Offset(midX, math.min(y + 3.0, size.height)),
        linePaint,
      );
      y += 5.5;
    }
    final head =
        Path()
          ..moveTo(midX - 4.0, 0.5)
          ..lineTo(midX + 4.0, 0.5)
          ..lineTo(midX + 4.0, 4.5)
          ..lineTo(midX, 8.5)
          ..lineTo(midX - 4.0, 4.5)
          ..close();
    canvas.drawPath(
      head,
      Paint()..color = color.withValues(alpha: isActive ? 1.0 : 0.88),
    );
  }

  @override
  bool shouldRepaint(covariant _ClipWarpMarkerHandlePainter oldDelegate) =>
      oldDelegate.color != color || oldDelegate.isActive != isActive;
}
