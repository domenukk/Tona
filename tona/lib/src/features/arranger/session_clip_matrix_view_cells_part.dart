part of 'session_clip_matrix_view.dart';

extension _SessionClipMatrixCellsExt on _SessionClipMatrixViewState {
  Widget _buildTrackColumnsHeader(List<ArrangementTrackStrip> strips) {
    final studioTheme = _resolveStudioTheme(context);
    final isLightTheme =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    return Row(
      children: <Widget>[
        SizedBox(
          width: 144,
          child: Align(
            alignment: Alignment.centerLeft,
            child: Tooltip(
              message: 'Master Scenes',
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: _resetMatrixHeaderDefaults,
                child: Container(
                  key: const Key('session_scenes_col_header'),
                  height: 24.0,
                  padding: const EdgeInsets.symmetric(horizontal: 7.0),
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
                          TonaIcon.play,
                          size: 11,
                          color: studioTheme.secondaryText,
                        ),
                        const SizedBox(width: 4.5),
                        Text(
                          'Scenes',
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontWeight: FontWeight.w700,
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
            ),
          ),
        ),
        for (final s in strips)
          Expanded(
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 3),
              child: TonaZeroLatencyTap.ink(
                gestureKey: Key('session_track_col_header_${s.trackId}'),
                onTap: () => widget.controller.selectInstrument(s.trackId),
                onDoubleTap:
                    () => widget.controller.updateTrackVolume(s.trackId, 0.0),
                borderRadius: BorderRadius.circular(5.0),
                child: Container(
                  height: 24.0,
                  alignment: Alignment.centerLeft,
                  padding: const EdgeInsets.symmetric(horizontal: 6.0),
                  decoration: BoxDecoration(
                    color: studioTheme.card,
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                  child: Row(
                    children: <Widget>[
                      Container(
                        width: 6.0,
                        height: 6.0,
                        decoration: BoxDecoration(
                          color:
                              _SessionClipMatrixViewState._effectiveStripColor(
                                s.color,
                                isLightTheme,
                              ),
                          shape: BoxShape.circle,
                        ),
                      ),
                      const SizedBox(width: 4.5),
                      Expanded(
                        child: Align(
                          alignment: Alignment.centerLeft,
                          child: GestureDetector(
                            behavior: HitTestBehavior.opaque,
                            onDoubleTap:
                                () => widget.controller.updateTrackVolume(
                                  s.trackId,
                                  0.0,
                                ),
                            child: Container(
                              key: Key(
                                'session_track_col_title_badge_${s.trackId}',
                              ),
                              height: 18.0,
                              padding: const EdgeInsets.symmetric(
                                horizontal: 5.0,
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
                                    Flexible(
                                      child: Text(
                                        s.name,
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: TextStyle(
                                          fontFamily:
                                              AppConstants.monoFontFamily,
                                          fontSize: 10.0,
                                          height: 1.0,
                                          fontWeight: FontWeight.w700,
                                          fontFeatures: const <FontFeature>[
                                            FontFeature.tabularFigures(),
                                          ],
                                          color:
                                              _SessionClipMatrixViewState._effectiveStripColor(
                                                s.color,
                                                isLightTheme,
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
                    ],
                  ),
                ),
              ),
            ),
          ),
      ],
    );
  }

  String _resolveClipSlotLabel({
    required ArrangementTrackStrip strip,
    required String sectionName,
    required double sectionStartBeat,
    required double durationBeats,
  }) {
    final cleanSec = sectionName.replaceFirst('#', '').trim();
    final secPrefix = '#$cleanSec';
    final clip = _findHonestSlotClip(strip, sectionName, sectionStartBeat);
    if (clip != null) {
      var resolved = clip.label.trim();
      final dotPrefix = '$secPrefix · ';
      if (resolved.toLowerCase().startsWith(dotPrefix.toLowerCase())) {
        final stripped = resolved.substring(dotPrefix.length).trim();
        if (stripped.isNotEmpty) {
          resolved = stripped;
        }
      }
      for (final trackPrefix in <String>[
        '${strip.name} · ',
        '${strip.trackId} · ',
        '${strip.name} ',
        '${strip.trackId} ',
      ]) {
        if (resolved.toLowerCase().startsWith(trackPrefix.toLowerCase())) {
          final stripped = resolved.substring(trackPrefix.length).trim();
          if (stripped.isNotEmpty) {
            resolved = stripped;
            break;
          }
        }
      }
      return resolved;
    }
    return '${strip.name} · ${(durationBeats / _beatsPerBar).round()}b';
  }

  Widget _buildSceneRow({
    required int sceneIndex,
    required String sectionName,
    required double sectionStartBeat,
    required double durationBeats,
    required bool isPlaying,
    required List<ArrangementTrackStrip> strips,
  }) {
    final studioTheme = _resolveStudioTheme(context);
    final isLightTheme =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeGreen =
        isLightTheme ? const Color(0xFF047857) : AppConstants.statusGreen;
    final cleanSectionName = sectionName.replaceFirst('#', '').trim();
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 3),
      child: Row(
        children: <Widget>[
          SizedBox(
            width: 144,
            child: Row(
              children: <Widget>[
                Expanded(
                  child: TonaZeroLatencyTap.ink(
                    gestureKey: Key('session_scene_launch_$sceneIndex'),
                    onTap: () {
                      _setSelectedSceneIndex(sceneIndex);
                      widget.controller.launchScene(
                        sceneIndex,
                        now: _quantize == LaunchQuantizeDivision.none,
                      );
                    },
                    onDoubleTap: () {
                      _setSelectedSceneIndex(0);
                      widget.controller.seekToBeat(0.0);
                    },
                    borderRadius: BorderRadius.circular(5.0),
                    child: Container(
                      height: 30.0,
                      alignment: Alignment.centerLeft,
                      padding: const EdgeInsets.symmetric(horizontal: 7.0),
                      decoration: BoxDecoration(
                        color:
                            isPlaying
                                ? activeGreen.withValues(alpha: 0.24)
                                : studioTheme.interactiveSurface,
                        borderRadius: BorderRadius.circular(5.0),
                        border:
                            isPlaying
                                ? Border.all(color: activeGreen, width: 0.8)
                                : null,
                      ),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          TonaSvgIcon(
                            TonaIcon.play,
                            size: 11,
                            color:
                                isPlaying
                                    ? activeGreen
                                    : studioTheme.secondaryText,
                          ),
                          const SizedBox(width: 4),
                          Flexible(
                            child: GestureDetector(
                              behavior: HitTestBehavior.opaque,
                              onDoubleTap:
                                  () => widget.controller.setLoopRegion(
                                    sectionStartBeat,
                                    durationBeats,
                                  ),
                              child: Container(
                                key: Key(
                                  'session_scene_name_badge_$sceneIndex',
                                ),
                                height: 18.0,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 5.0,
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
                                      Flexible(
                                        child: Text(
                                          '#$cleanSectionName',
                                          maxLines: 1,
                                          overflow: TextOverflow.ellipsis,
                                          style: TextStyle(
                                            fontFamily:
                                                AppConstants.monoFontFamily,
                                            fontSize: 10.0,
                                            height: 1.0,
                                            fontWeight: FontWeight.w700,
                                            fontFeatures: const <FontFeature>[
                                              FontFeature.tabularFigures(),
                                            ],
                                            color:
                                                isPlaying
                                                    ? activeGreen
                                                    : studioTheme.primaryText,
                                          ),
                                        ),
                                      ),
                                    ],
                                  ),
                                ),
                              ),
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
                const SizedBox(width: 4),
                Tooltip(
                  message: 'Morph to #$cleanSectionName',
                  child: TonaZeroLatencyTap.ink(
                    gestureKey: Key('session_scene_morph_$sceneIndex'),
                    onTap: () {
                      _setSelectedSceneIndex(sceneIndex);
                      widget.controller.morphToSection(
                        sectionName,
                        quantizedBeats: _quantize.beatsForMeter(_beatsPerBar),
                      );
                    },
                    onDoubleTap: () {
                      _setSelectedSceneIndex(0);
                      widget.controller.seekToBeat(0.0);
                    },
                    borderRadius: BorderRadius.circular(5.0),
                    child: Container(
                      height: 30.0,
                      padding: const EdgeInsets.symmetric(horizontal: 6.0),
                      decoration: BoxDecoration(
                        color: studioTheme.interactiveSurface,
                        borderRadius: BorderRadius.circular(5.0),
                      ),
                      child: Center(
                        widthFactor: 1.0,
                        child: Text(
                          '~ Morph',
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontWeight: FontWeight.w700,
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
              ],
            ),
          ),
          for (int tIdx = 0; tIdx < strips.length; tIdx++)
            _buildMatrixClipCell(
              sceneIndex: sceneIndex,
              sectionName: sectionName,
              sectionStartBeat: sectionStartBeat,
              durationBeats: durationBeats,
              scenePlaying: isPlaying,
              strip: strips[tIdx],
              studioTheme: studioTheme,
              isLightTheme: isLightTheme,
            ),
        ],
      ),
    );
  }

  Widget _buildMatrixClipCell({
    required int sceneIndex,
    required String sectionName,
    required double sectionStartBeat,
    required double durationBeats,
    required bool scenePlaying,
    required ArrangementTrackStrip strip,
    required StudioThemeData studioTheme,
    required bool isLightTheme,
  }) {
    final trackState = widget.controller.trackSessionState(strip.trackId);
    final hasClip = _slotHasClipContent(strip, sectionName, sectionStartBeat);
    final bool isStopped = trackState.isOverridden && trackState.isStopped;
    final bool slotQueued =
        trackState.isOverridden &&
        !isStopped &&
        trackState.isSlotQueued(sceneIndex);
    final bool slotPlaying =
        trackState.isOverridden
            ? (!isStopped && trackState.isSlotPlaying(sceneIndex))
            : (scenePlaying && hasClip);
    final trackCol = _SessionClipMatrixViewState._effectiveStripColor(
      strip.color,
      isLightTheme,
    );
    final amberCol =
        isLightTheme ? const Color(0xFF92400E) : AppConstants.accentAmber;
    final cellFollow = ClipFollowAction.tryFromWire(
      widget.controller.cellFollowActionFor(sceneIndex, strip.trackId),
    );
    void cycleCellFollow() {
      final cur = cellFollow ?? _followAction;
      final next =
          ClipFollowAction.values[(cur.index + 1) %
              ClipFollowAction.values.length];
      widget.controller.setCellFollowAction(
        sceneIndex,
        strip.trackId,
        next.wireSlug,
      );
    }

    return Expanded(
      child: RepaintBoundary(
        key: Key(
          'session_clip_cell_repaint_boundary_${sceneIndex}_${strip.trackId}',
        ),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 3),
          child: TonaZeroLatencyTap.ink(
            gestureKey: Key('session_clip_slot_${sceneIndex}_${strip.trackId}'),
            onTap: () {
              _setSelectedSceneIndex(sceneIndex);
              widget.controller.selectInstrument(strip.trackId);
              if (!hasClip && !slotPlaying && !slotQueued) {
                widget.controller.stopClipTrack(
                  strip.trackId,
                  now: _quantize == LaunchQuantizeDivision.none,
                );
                return;
              }
              widget.controller.launchClipSlot(
                strip.trackId,
                sceneIndex,
                now: _quantize == LaunchQuantizeDivision.none,
              );
            },
            onSecondaryTap: hasClip ? cycleCellFollow : null,
            onDoubleTap: () {
              _setSelectedSceneIndex(0);
              widget.controller.stopClipTrack(strip.trackId, now: true);
            },
            borderRadius: BorderRadius.circular(5.0),
            child: Container(
              key: Key(
                slotPlaying
                    ? 'session_clip_state_playing_${sceneIndex}_${strip.trackId}'
                    : (!hasClip
                        ? 'session_clip_state_empty_stop_${sceneIndex}_${strip.trackId}'
                        : (isStopped
                            ? 'session_clip_state_stopped_${sceneIndex}_${strip.trackId}'
                            : 'session_clip_state_idle_${sceneIndex}_${strip.trackId}')),
              ),
              height: 30.0,
              alignment: Alignment.centerLeft,
              padding: const EdgeInsets.symmetric(horizontal: 5.0),
              decoration: BoxDecoration(
                color:
                    slotPlaying
                        ? trackCol.withValues(alpha: isLightTheme ? 0.18 : 0.24)
                        : (slotQueued
                            ? amberCol.withValues(alpha: 0.16)
                            : (hasClip
                                ? studioTheme.card
                                : studioTheme.surface.withValues(alpha: 0.32))),
                borderRadius: BorderRadius.circular(5.0),
                border:
                    slotPlaying
                        ? Border.all(color: trackCol, width: 0.8)
                        : (slotQueued
                            ? Border.all(color: amberCol, width: 0.8)
                            : null),
              ),
              child: Stack(
                fit: StackFit.passthrough,
                children: <Widget>[
                  Row(
                    children: <Widget>[
                      TonaSvgIcon(
                        (!hasClip || isStopped) ? TonaIcon.stop : TonaIcon.play,
                        size: (!hasClip || isStopped) ? 8.5 : 10.0,
                        color:
                            slotPlaying
                                ? trackCol
                                : (slotQueued
                                    ? amberCol
                                    : (!hasClip
                                        ? studioTheme.mutedText
                                        : studioTheme.secondaryText)),
                      ),
                      const SizedBox(width: 3),
                      Expanded(
                        child: Text(
                          hasClip
                              ? _resolveClipSlotLabel(
                                strip: strip,
                                sectionName: sectionName,
                                sectionStartBeat: sectionStartBeat,
                                durationBeats: durationBeats,
                              )
                              : 'Stop',
                          key: Key(
                            'session_clip_slot_label_badge_${sceneIndex}_${strip.trackId}',
                          ),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            fontWeight:
                                slotPlaying ? FontWeight.w700 : FontWeight.w500,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color:
                                slotPlaying
                                    ? studioTheme.primaryText
                                    : (hasClip
                                        ? studioTheme.secondaryText
                                        : studioTheme.mutedText),
                          ),
                        ),
                      ),
                      if (hasClip && cellFollow != null)
                        GestureDetector(
                          key: Key(
                            'session_cell_follow_${sceneIndex}_${strip.trackId}',
                          ),
                          behavior: HitTestBehavior.opaque,
                          onTap: cycleCellFollow,
                          child: Padding(
                            padding: const EdgeInsets.only(left: 2.0),
                            child: Text(
                              cellFollow.label[0],
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                fontWeight: FontWeight.w700,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color: amberCol,
                              ),
                            ),
                          ),
                        ),
                    ],
                  ),
                  if (slotPlaying || slotQueued)
                    Positioned(
                      left: 0.0,
                      right: 0.0,
                      bottom: 0.0,
                      height: 1.5,
                      child: IgnorePointer(
                        child: RepaintBoundary(
                          key: Key(
                            'session_clip_progress_repaint_boundary_${sceneIndex}_${strip.trackId}',
                          ),
                          child: CustomPaint(
                            key: Key(
                              'session_clip_progress_paint_${sceneIndex}_${strip.trackId}',
                            ),
                            painter: _SessionCellProgressBarPainter(
                              telemetry: widget.controller.telemetryNotifier,
                              sectionStartBeat: sectionStartBeat,
                              durationBeats: durationBeats,
                              queuedLaunchBeat: trackState.queuedLaunchBeat,
                              isQueued: slotQueued && !slotPlaying,
                              color: slotPlaying ? trackCol : amberCol,
                            ),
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
    );
  }
}

/// Active/queued-cell-only sub-beat progress bar painter driven via `super(repaint: telemetry)` (`M41.8b`).
class _SessionCellProgressBarPainter extends CustomPainter {
  const _SessionCellProgressBarPainter({
    required this.telemetry,
    required this.sectionStartBeat,
    required this.durationBeats,
    required this.queuedLaunchBeat,
    required this.isQueued,
    required this.color,
  }) : super(repaint: telemetry);

  final ValueListenable<RuntimeTelemetryFrame> telemetry;
  final double sectionStartBeat;
  final double durationBeats;
  final double? queuedLaunchBeat;
  final bool isQueued;
  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width <= 1.0 || size.height <= 0.0) return;
    final beat = telemetry.value.currentBeat;
    double progress = 0.0;
    if (isQueued && queuedLaunchBeat != null && queuedLaunchBeat! > 0.0) {
      final rem = math.max(0.0, queuedLaunchBeat! - beat);
      final span = math.max(0.25, durationBeats > 0.0 ? durationBeats : 4.0);
      progress = (1.0 - (rem / span)).clamp(0.05, 1.0);
    } else if (durationBeats > 0.0) {
      final rel = math.max(0.0, beat - sectionStartBeat);
      progress = ((rel % durationBeats) / durationBeats).clamp(0.0, 1.0);
    }
    if (progress <= 0.0) return;
    final paint =
        Paint()
          ..color = color.withValues(alpha: 0.85)
          ..style = PaintingStyle.fill;
    canvas.drawRect(
      Rect.fromLTWH(0.0, 0.0, size.width * progress, size.height),
      paint,
    );
  }

  @override
  bool shouldRepaint(covariant _SessionCellProgressBarPainter oldDelegate) =>
      oldDelegate.telemetry != telemetry ||
      oldDelegate.sectionStartBeat != sectionStartBeat ||
      oldDelegate.durationBeats != durationBeats ||
      oldDelegate.queuedLaunchBeat != queuedLaunchBeat ||
      oldDelegate.isQueued != isQueued ||
      oldDelegate.color != color;
}
