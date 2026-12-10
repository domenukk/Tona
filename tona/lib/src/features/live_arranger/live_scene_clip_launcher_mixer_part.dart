part of 'live_scene_clip_launcher_grid.dart';

extension _LiveSceneClipLauncherMixerPart on _LiveSceneClipLauncherGridState {
  static double _sessionDbToNorm(double db) {
    final clamped = db.clamp(-36.0, 6.0);
    if (clamped <= 0.0) {
      return (0.06 + ((clamped + 36.0) / 36.0) * 0.64).clamp(0.06, 0.70);
    }
    return (0.70 + (clamped / 6.0) * 0.30).clamp(0.70, 1.0);
  }

  static double _sessionNormToDb(double norm) {
    final n = norm.clamp(0.0, 1.0);
    if (n <= 0.70) {
      final t = ((n - 0.06) / 0.64).clamp(0.0, 1.0);
      return (-36.0 + t * 36.0).clamp(-36.0, 0.0);
    }
    final t = ((n - 0.70) / 0.30).clamp(0.0, 1.0);
    return (t * 6.0).clamp(0.0, 6.0);
  }

  String? _resolveClipPatternPreview(
    ArrangementTrackStrip strip,
    SectionLens section,
  ) {
    final cleanSec = section.name.replaceFirst('#', '').trim().toLowerCase();
    for (final drum in widget.controller.lens.drumPatterns) {
      if (drum.sectionName.replaceFirst('#', '').trim().toLowerCase() ==
              cleanSec &&
          (drum.instrumentId.toLowerCase() == strip.trackId.toLowerCase() ||
              drum.instrumentId.toLowerCase() == strip.name.toLowerCase())) {
        final euclidSteps = drum.euclideanSteps ?? 0;
        if (drum.isEuclidean && euclidSteps > 0) {
          return 'Euclid ${drum.euclideanHits ?? 0}/$euclidSteps';
        }
        final buf = StringBuffer('[');
        final count = math.min(8, drum.steps.length);
        for (int i = 0; i < count; i++) {
          if (i > 0 && i % 2 == 0) buf.write(' ');
          final st = drum.steps[i].state;
          buf.write(
            st == DrumStepState.off
                ? '·'
                : (st == DrumStepState.accent ? 'X' : 'x'),
          );
        }
        buf.write(']');
        return buf.toString();
      }
    }
    for (final mel in widget.controller.lens.melodicSequences) {
      if (mel.sectionName.replaceFirst('#', '').trim().toLowerCase() ==
              cleanSec &&
          (mel.instrumentId.toLowerCase() == strip.trackId.toLowerCase() ||
              mel.instrumentId.toLowerCase() == strip.name.toLowerCase()) &&
          mel.steps.isNotEmpty) {
        final noteNames = <String>[
          for (final st in mel.steps)
            if (st.pitches.isNotEmpty) st.pitches.first.noteName,
        ];
        if (noteNames.isNotEmpty) {
          final previewNotes = noteNames.take(4).join(' ');
          return noteNames.length > 4 ? '$previewNotes …' : previewNotes;
        }
      }
    }
    return null;
  }

  Widget _buildSessionChannelMixerRow(
    List<ArrangementTrackStrip> strips,
    StudioThemeData theme, {
    required double sceneColW,
    required double trackColW,
    required double rightColW,
  }) {
    final isLightMode =
        theme.mode == StudioThemeMode.abletonLight ||
        theme.background.computeLuminance() > 0.45;
    final activeCoral =
        isLightMode ? const Color(0xFFB91C1C) : AppConstants.accentCoral;
    final activeAmber =
        isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;
    final activeRed =
        isLightMode ? const Color(0xFFB91C1C) : AppConstants.statusError;

    const double stripHeight = 122.0;
    const double toggleHeight = 28.0;
    const double toggleSpacing = 3.0;
    const double armMinTrackWidth = 104.0;
    const double regularToggleMinTrackWidth = 126.0;
    const double panLabelMinTrackWidth = 144.0;
    const double wideToggleMinTrackWidth = 156.0;
    final double stripHorizPad = trackColW < 84.0 ? 4.0 : 8.0;
    final double innerStripWidth = math.max(
      36.0,
      trackColW - stripHorizPad * 2.0 - 2.0,
    );
    final double toggleWidth =
        trackColW >= wideToggleMinTrackWidth
            ? 32.0
            : (trackColW >= regularToggleMinTrackWidth
                ? 28.0
                : (trackColW >= armMinTrackWidth
                    ? 26.0
                    : ((innerStripWidth - toggleSpacing) * 0.5).clamp(
                      18.0,
                      28.0,
                    )));

    Widget miniToggle({
      required Key key,
      required String label,
      required String semanticLabel,
      required bool active,
      required Color activeColor,
      required VoidCallback onTap,
    }) {
      return Semantics(
        button: true,
        toggled: active,
        label: semanticLabel,
        child: InkWell(
          key: key,
          onTap: onTap,
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            width: toggleWidth,
            height: toggleHeight,
            alignment: Alignment.center,
            decoration: BoxDecoration(
              color:
                  active
                      ? activeColor.withValues(alpha: isLightMode ? 0.20 : 0.24)
                      : Colors.transparent,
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
                fontWeight: active ? FontWeight.w800 : FontWeight.w600,
                color: active ? activeColor : theme.secondaryText,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ),
        ),
      );
    }

    return Padding(
      padding: const EdgeInsets.only(top: 6.0, bottom: 4.0),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          SizedBox(
            width: sceneColW,
            height: stripHeight,
            child: Padding(
              padding: const EdgeInsets.symmetric(
                horizontal: 6.0,
                vertical: 6.0,
              ),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                mainAxisAlignment: MainAxisAlignment.spaceBetween,
                children: <Widget>[
                  Text(
                    'Channel Mix',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w700,
                      color: theme.secondaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                  Text(
                    '0.0 dB Unity',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      color: theme.mutedText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ),
          for (final s in strips)
            Builder(
              builder: (BuildContext context) {
                final chColor =
                    s.isMuted
                        ? theme.mutedText
                        : ((isLightMode && s.color.computeLuminance() > 0.35)
                            ? Color.lerp(
                              s.color,
                              const Color(0xFF0F172A),
                              0.42,
                            )!
                            : s.color);
                final normLevel =
                    s.isMuted ? 0.04 : _sessionDbToNorm(s.volumeDb);
                final panLabel =
                    s.pan.abs() < 0.02
                        ? 'C'
                        : (s.pan < 0
                            ? 'L${(s.pan.abs() * 100).round()}'
                            : 'R${(s.pan * 100).round()}');
                return Container(
                  key: Key('live_session_strip_${s.trackId}'),
                  width: trackColW,
                  height: stripHeight,
                  margin: const EdgeInsets.symmetric(horizontal: 3.0),
                  padding: EdgeInsets.symmetric(
                    horizontal: stripHorizPad,
                    vertical: 6.0,
                  ),
                  decoration: BoxDecoration(
                    color: theme.surface.withValues(alpha: 0.72),
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(color: theme.divider, width: 0.8),
                  ),
                  child: Column(
                    mainAxisAlignment: MainAxisAlignment.spaceBetween,
                    children: <Widget>[
                      Row(
                        mainAxisAlignment: MainAxisAlignment.spaceBetween,
                        children: <Widget>[
                          Row(
                            mainAxisSize: MainAxisSize.min,
                            children: <Widget>[
                              miniToggle(
                                key: Key('live_strip_mute_${s.trackId}'),
                                label: 'M',
                                semanticLabel: 'Mute ${s.name}',
                                active: s.isMuted,
                                activeColor: activeCoral,
                                onTap:
                                    () => widget.controller.toggleTrackMute(
                                      s.trackId,
                                    ),
                              ),
                              const SizedBox(width: toggleSpacing),
                              miniToggle(
                                key: Key('live_strip_solo_${s.trackId}'),
                                label: 'S',
                                semanticLabel: 'Solo ${s.name}',
                                active: s.isSoloed,
                                activeColor: activeAmber,
                                onTap:
                                    () => widget.controller.toggleTrackSolo(
                                      s.trackId,
                                    ),
                              ),
                              if (trackColW >= armMinTrackWidth) ...<Widget>[
                                const SizedBox(width: toggleSpacing),
                                miniToggle(
                                  key: Key('live_strip_arm_${s.trackId}'),
                                  label: 'R',
                                  semanticLabel: 'Arm ${s.name}',
                                  active: s.isArmed,
                                  activeColor: activeRed,
                                  onTap:
                                      () => widget.controller.toggleTrackArm(
                                        s.trackId,
                                      ),
                                ),
                              ],
                            ],
                          ),
                          if (trackColW >= panLabelMinTrackWidth)
                            Text(
                              panLabel,
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                color: theme.mutedText,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                              ),
                            ),
                        ],
                      ),
                      Expanded(
                        child: Padding(
                          padding: const EdgeInsets.symmetric(vertical: 5.0),
                          child: LayoutBuilder(
                            builder: (
                              BuildContext context,
                              BoxConstraints faderBox,
                            ) {
                              final h =
                                  faderBox.maxHeight > 0
                                      ? faderBox.maxHeight
                                      : 52.0;
                              void dragFader(double localDy) {
                                final norm = (1.0 - (localDy / h)).clamp(
                                  0.0,
                                  1.0,
                                );
                                widget.controller.updateTrackVolume(
                                  s.trackId,
                                  _sessionNormToDb(norm),
                                );
                              }

                              return TonaZeroLatencyTap(
                                gestureKey: Key(
                                  'live_strip_fader_${s.trackId}',
                                ),
                                behavior: HitTestBehavior.opaque,
                                onDoubleTap:
                                    () => widget.controller.updateTrackVolume(
                                      s.trackId,
                                      0.0,
                                    ),
                                onTapDown:
                                    (TapDownDetails d) =>
                                        dragFader(d.localPosition.dy),
                                onVerticalDragUpdate:
                                    (DragUpdateDetails d) =>
                                        dragFader(d.localPosition.dy),
                                child: Center(
                                  child: Container(
                                    width: 18.0,
                                    clipBehavior: Clip.hardEdge,
                                    decoration: BoxDecoration(
                                      color: theme.background,
                                      borderRadius: BorderRadius.circular(5.0),
                                      border: Border.all(
                                        color: chColor.withValues(alpha: 0.42),
                                        width: 0.8,
                                      ),
                                    ),
                                    child: Stack(
                                      alignment: Alignment.bottomCenter,
                                      children: <Widget>[
                                        Positioned(
                                          left: 2.0,
                                          right: 2.0,
                                          bottom: (h - 1.6) * 0.70,
                                          child: Container(
                                            height: 1.0,
                                            color: theme.secondaryText
                                                .withValues(alpha: 0.35),
                                          ),
                                        ),
                                        FractionallySizedBox(
                                          heightFactor: normLevel,
                                          widthFactor: 1.0,
                                          child: Container(
                                            decoration: BoxDecoration(
                                              color: chColor.withValues(
                                                alpha: 0.34,
                                              ),
                                              border: Border(
                                                top: BorderSide(
                                                  color: chColor,
                                                  width: 2.2,
                                                ),
                                              ),
                                            ),
                                          ),
                                        ),
                                      ],
                                    ),
                                  ),
                                ),
                              );
                            },
                          ),
                        ),
                      ),
                      Text(
                        s.isMuted
                            ? 'Muted'
                            : '${s.volumeDb > 0 ? "+" : ""}${s.volumeDb.toStringAsFixed(1)} dB',
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight: FontWeight.w600,
                          color: theme.secondaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                    ],
                  ),
                );
              },
            ),
          SizedBox(width: rightColW),
        ],
      ),
    );
  }
}
