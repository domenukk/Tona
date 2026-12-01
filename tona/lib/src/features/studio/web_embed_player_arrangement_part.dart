part of 'web_embed_player_card.dart';

extension _WebEmbedPlayerArrangementPartExt on _WebEmbedPlayerCardState {
  Widget _buildEmbedMiniArrangementSection({
    required TonaStudioController c,
    required List<ArrangementTrackStrip> strips,
    required Map<String, List<ArrangementClipBlock>> clipsByTrack,
    required double totalArrangementBeats,
    required double bpb,
    required double beat,
    required StudioThemeData theme,
    required bool isLight,
    required Color cyanAccent,
    required Widget spectrumStrip,
  }) => LayoutBuilder(
    builder: (BuildContext context, BoxConstraints vizBox) {
      if (vizBox.maxHeight < 48.0 || strips.isEmpty) {
        return spectrumStrip;
      }
      const double labelGutterW = 54.0;
      void seekLaneDx(double dx, double totalW) {
        final laneW = math.max(1.0, totalW - labelGutterW);
        final frac = ((dx - labelGutterW) / laneW).clamp(0.0, 1.0);
        c.seekToBeat(((frac * totalArrangementBeats) * 4.0).round() / 4.0);
      }

      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Expanded(
            child: Listener(
              key: const Key('embed_mini_arrangement_overview'),
              behavior: HitTestBehavior.opaque,
              onPointerDown:
                  (PointerDownEvent d) =>
                      seekLaneDx(d.localPosition.dx, vizBox.maxWidth),
              onPointerMove:
                  (PointerMoveEvent d) =>
                      seekLaneDx(d.localPosition.dx, vizBox.maxWidth),
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onHorizontalDragUpdate:
                    (DragUpdateDetails d) =>
                        seekLaneDx(d.localPosition.dx, vizBox.maxWidth),
                onDoubleTap: () => c.seekToBeat(0.0),
                child: CustomPaint(
                  painter: _EmbedMiniArrangementPainter(
                    strips: strips,
                    clipsByTrack: clipsByTrack,
                    sections: c.lens.sections,
                    totalBeats: totalArrangementBeats,
                    beatsPerBar: bpb,
                    currentBeat: beat,
                    theme: theme,
                    isLight: isLight,
                    cyanAccent: cyanAccent,
                    labelGutterW: labelGutterW,
                  ),
                  child: const SizedBox.expand(),
                ),
              ),
            ),
          ),
          const SizedBox(height: 4.0),
          SizedBox(
            key: const Key('embed_spectrum_strip'),
            height: 24.0,
            child: spectrumStrip,
          ),
        ],
      );
    },
  );

  Widget _buildEmbedStemStrip({
    required TonaStudioController c,
    required List<ArrangementTrackStrip> strips,
    required StudioThemeData theme,
    required bool isLight,
    required Color roseAccent,
    required Color amberAccent,
    required VoidCallback clearAllMuteSolo,
  }) => KeyedSubtree(
    key: const Key('embed_stem_strip_scroll'),
    child: Wrap(
      spacing: 4.5,
      runSpacing: 4.0,
      children: <Widget>[
        for (final ArrangementTrackStrip s in strips)
          Container(
            key: Key('embed_stem_pill_${s.trackId}'),
            height: 24.0,
            padding: const EdgeInsets.symmetric(horizontal: 6.0),
            decoration: _kEmbedTransparentBadgeDeco,
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: () => c.updateTrackVolume(s.trackId, 0.0),
                  child: Container(
                    key: Key('embed_stem_name_badge_${s.trackId}'),
                    height: 18.0,
                    padding: const EdgeInsets.symmetric(horizontal: 5.0),
                    decoration: _kEmbedTransparentBadgeDeco,
                    child: Center(
                      widthFactor: 1.0,
                      child: Text(
                        s.name,
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight: FontWeight.w700,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color:
                              isLight && s.color.computeLuminance() > 0.25
                                  ? HSLColor.fromColor(
                                    s.color,
                                  ).withLightness(0.26).toColor()
                                  : s.color,
                        ),
                      ),
                    ),
                  ),
                ),
                const SizedBox(width: 4.5),
                _buildStemTogglePill(
                  key: Key('embed_stem_mute_${s.trackId}'),
                  label: 'M',
                  active: s.isMuted,
                  activeColor: roseAccent,
                  theme: theme,
                  isLight: isLight,
                  onTap: () => c.toggleTrackMute(s.trackId),
                  onDoubleTap: clearAllMuteSolo,
                ),
                const SizedBox(width: 3),
                _buildStemTogglePill(
                  key: Key('embed_stem_solo_${s.trackId}'),
                  label: 'S',
                  active: s.isSoloed,
                  activeColor: amberAccent,
                  theme: theme,
                  isLight: isLight,
                  onTap: () => c.toggleTrackSolo(s.trackId),
                  onDoubleTap: clearAllMuteSolo,
                ),
                const SizedBox(width: 2.0),
              ],
            ),
          ),
      ],
    ),
  );

  Widget _buildStemTogglePill({
    required Key key,
    required String label,
    required bool active,
    required Color activeColor,
    required StudioThemeData theme,
    required bool isLight,
    required VoidCallback onTap,
    VoidCallback? onDoubleTap,
  }) => InkWell(
    key: key,
    onTap:
        () => _embedZeroTap(
          '${identityHashCode(widget.controller)}:$key',
          onTap,
          onDoubleTap,
        ),
    borderRadius: BorderRadius.circular(5.0),
    child: Container(
      width: 18.0,
      height: 18.0,
      alignment: Alignment.center,
      decoration: BoxDecoration(
        color: active ? activeColor : theme.card,
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(
          color: active ? activeColor : theme.divider,
          width: 0.8,
        ),
      ),
      child: Text(
        label,
        style: TextStyle(
          fontFamily: AppConstants.monoFontFamily,
          fontSize: 10.0,
          height: 1.0,
          fontWeight: FontWeight.w800,
          fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
          color:
              active
                  ? (isLight ? Colors.white : Colors.black)
                  : theme.secondaryText,
        ),
      ),
    ),
  );
}

class _EmbedMiniArrangementPainter extends CustomPainter {
  const _EmbedMiniArrangementPainter({
    required this.strips,
    required this.clipsByTrack,
    required this.sections,
    required this.totalBeats,
    required this.beatsPerBar,
    required this.currentBeat,
    required this.theme,
    required this.isLight,
    required this.cyanAccent,
    required this.labelGutterW,
  });

  final List<ArrangementTrackStrip> strips;
  final Map<String, List<ArrangementClipBlock>> clipsByTrack;
  final List<SectionLens> sections;
  final double totalBeats;
  final double beatsPerBar;
  final double currentBeat;
  final StudioThemeData theme;
  final bool isLight;
  final Color cyanAccent;
  final double labelGutterW;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width <= labelGutterW + 8.0 || size.height <= 12.0) return;
    final bgRRect = RRect.fromRectAndRadius(
      Offset.zero & size,
      const Radius.circular(4.0),
    );
    canvas.drawRRect(bgRRect, Paint()..color = theme.background);
    canvas.drawRRect(
      bgRRect,
      Paint()
        ..style = PaintingStyle.stroke
        ..strokeWidth = 0.8
        ..color = theme.divider,
    );
    canvas.save();
    canvas.clipRRect(bgRRect);

    final safeTotal = totalBeats > 0.0 ? totalBeats : 16.0;
    final safeBpb = beatsPerBar > 0.0 ? beatsPerBar : 4.0;
    final laneLeft = labelGutterW;
    final laneW = size.width - laneLeft - 4.0;
    final hasSecBand = sections.isNotEmpty && size.height >= 44.0;
    final headerH = hasSecBand ? 14.0 : 2.0;

    // Vertical bar grid lines
    final barLinePaint =
        Paint()
          ..color = theme.divider.withValues(alpha: 0.55)
          ..strokeWidth = 0.6;
    final totalBars = (safeTotal / safeBpb).ceil();
    for (int b = 0; b <= totalBars; b++) {
      final x = laneLeft + ((b * safeBpb) / safeTotal) * laneW;
      if (x >= laneLeft && x <= size.width - 2.0) {
        canvas.drawLine(
          Offset(x, headerH),
          Offset(x, size.height),
          barLinePaint,
        );
      }
    }

    // Section cue markers
    if (hasSecBand) {
      canvas.drawLine(
        Offset(0.0, headerH),
        Offset(size.width, headerH),
        Paint()
          ..color = theme.divider
          ..strokeWidth = 0.7,
      );
      for (final SectionLens sec in sections) {
        final sx =
            laneLeft + (sec.startBeat / safeTotal).clamp(0.0, 1.0) * laneW;
        canvas.drawLine(
          Offset(sx, 0.0),
          Offset(sx, size.height),
          Paint()
            ..color = theme.divider
            ..strokeWidth = 0.8,
        );
        final cleanSec = sec.name.startsWith('#') ? sec.name : '#${sec.name}';
        final tp = TextPainter(
          text: TextSpan(
            text: cleanSec,
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 10.0,
              height: 1.0,
              fontWeight: FontWeight.w600,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              color: theme.secondaryText,
            ),
          ),
          textDirection: TextDirection.ltr,
          maxLines: 1,
        )..layout(maxWidth: math.max(24.0, size.width - sx - 4.0));
        if (sx + tp.width + 4.0 <= size.width) {
          tp.paint(canvas, Offset(sx + 3.5, 2.0));
        }
      }
    }

    // Left track gutter divider
    canvas.drawLine(
      Offset(laneLeft - 2.0, 0.0),
      Offset(laneLeft - 2.0, size.height),
      Paint()
        ..color = theme.divider
        ..strokeWidth = 0.8,
    );

    // Track rows + AST clip blocks
    final availH = math.max(8.0, size.height - headerH - 3.0);
    final visibleStrips = strips.length > 8 ? strips.sublist(0, 8) : strips;
    final rowH = availH / math.max(1, visibleStrips.length);
    final anySolo = visibleStrips.any((ArrangementTrackStrip s) => s.isSoloed);
    for (int i = 0; i < visibleStrips.length; i++) {
      final st = visibleStrips[i];
      final rowTop = headerH + 1.5 + i * rowH;
      final isAudible = !st.isMuted && (!anySolo || st.isSoloed);
      final rawColor =
          (isLight && st.color.computeLuminance() > 0.30)
              ? Color.lerp(st.color, const Color(0xFF0F172A), 0.42)!
              : st.color;
      final dotY = rowTop + rowH * 0.5;
      canvas.drawCircle(
        Offset(7.0, dotY),
        2.4,
        Paint()..color = rawColor.withValues(alpha: isAudible ? 0.95 : 0.35),
      );
      if (rowH >= 10.0) {
        final nameTp = TextPainter(
          text: TextSpan(
            text: st.name,
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 10.0,
              height: 1.0,
              fontWeight: FontWeight.w600,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              color:
                  isAudible
                      ? theme.secondaryText
                      : theme.mutedText.withValues(alpha: 0.55),
            ),
          ),
          textDirection: TextDirection.ltr,
          maxLines: 1,
          ellipsis: '…',
        )..layout(maxWidth: labelGutterW - 15.0);
        nameTp.paint(canvas, Offset(12.5, dotY - nameTp.height * 0.5));
      }

      final clips = clipsByTrack[st.trackId] ?? const <ArrangementClipBlock>[];
      final barH = (rowH - 2.4).clamp(3.0, 14.0);
      final barTop = rowTop + (rowH - barH) * 0.5;
      for (final ArrangementClipBlock cl in clips) {
        final x0 =
            laneLeft + (cl.startBeat / safeTotal).clamp(0.0, 1.0) * laneW;
        final x1 =
            laneLeft +
            ((cl.startBeat + cl.lengthBeats) / safeTotal).clamp(0.0, 1.0) *
                laneW;
        final w = math.max(3.0, x1 - x0 - 1.2);
        final clipRRect = RRect.fromRectAndRadius(
          Rect.fromLTWH(x0 + 0.6, barTop, w, barH),
          const Radius.circular(2.2),
        );
        canvas.drawRRect(
          clipRRect,
          Paint()
            ..color = rawColor.withValues(
              alpha: isAudible ? (isLight ? 0.26 : 0.32) : 0.10,
            ),
        );
        canvas.drawRRect(
          clipRRect,
          Paint()
            ..style = PaintingStyle.stroke
            ..strokeWidth = 0.75
            ..color = rawColor.withValues(alpha: isAudible ? 0.82 : 0.28),
        );
      }
    }

    // Live cyan playhead line + triangle cap
    final wrappedBeat = currentBeat > 0.0 ? (currentBeat % safeTotal) : 0.0;
    final px = laneLeft + (wrappedBeat / safeTotal).clamp(0.0, 1.0) * laneW;
    canvas.drawLine(
      Offset(px, 0.0),
      Offset(px, size.height),
      Paint()
        ..color = cyanAccent
        ..strokeWidth = 1.4,
    );
    final cap =
        Path()
          ..moveTo(px - 3.6, 0.0)
          ..lineTo(px + 3.6, 0.0)
          ..lineTo(px, 4.8)
          ..close();
    canvas.drawPath(cap, Paint()..color = cyanAccent);
    canvas.restore();
  }

  @override
  bool shouldRepaint(covariant _EmbedMiniArrangementPainter old) =>
      old.currentBeat != currentBeat ||
      old.totalBeats != totalBeats ||
      old.strips != strips ||
      old.sections != sections ||
      old.isLight != isLight ||
      old.theme.background != theme.background;
}
