part of 'arrangement_clip_painters.dart';

extension _InteractiveArrangementClipEdgeHandlesExt
    on _InteractiveArrangementClipCardState {
  Widget _buildLoopHandle(
    double clipW,
    double safeTotalW, {
    bool isLightMode = false,
  }) {
    final showBar = clip.loopLengthBeats < clip.lengthBeats - 0.05;
    final activeAmber =
        isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;
    return Positioned(
      key: ValueKey<String>('clip_loop_slot_${clip.clipId}'),
      left: ((clip.loopLengthBeats / clip.lengthBeats).clamp(0.0, 1.0) * clipW -
              8.0)
          .clamp(0.0, math.max(0.0, clipW - 16.0)),
      top: 0.0,
      width: 16.0,
      height: 12.0,
      child: MouseRegion(
        cursor: SystemMouseCursors.resizeLeftRight,
        hitTestBehavior: HitTestBehavior.opaque,
        child: GestureDetector(
          key: Key('clip_loop_handle_${clip.clipId}'),
          behavior: HitTestBehavior.opaque,
          onDoubleTap: () {
            final current =
                controller.arranger.findClipBlock(clip.clipId) ?? clip;
            if (current.isAudioClip) {
              controller.updateAudioClipSongProperties(
                clip: current,
                loopEnabled: true,
                loopLengthBeats: current.durationBeats,
              );
            } else {
              controller.arranger.insertClipBlock(
                current.copyWith(
                  trackId: strip.trackId,
                  loopLengthBeats: current.durationBeats,
                ),
              );
            }
          },
          onHorizontalDragStart:
              (DragStartDetails d) =>
                  _beginClipDrag(d, ClipDragGestureKind.loop),
          onHorizontalDragUpdate: (DragUpdateDetails d) {
            controller.arranger.updateDragGeometry(
              currentX: d.globalPosition.dx,
              timelineTotalWidth: safeTotalW,
              totalTimelineBeats: totalTimelineBeats,
              bypassSnap:
                  HardwareKeyboard.instance.isShiftPressed ||
                  !controller.magneticSnapEnabled,
              tripletGridEnabled: controller.tripletGridEnabled,
            );
          },
          onHorizontalDragEnd: (_) {
            final updated = controller.arranger.findClipBlock(clip.clipId);
            controller.arranger.endDragGeometry(commit: true);
            if (updated != null && updated.isAudioClip) {
              controller.updateAudioClipSongProperties(
                clip: updated,
                loopEnabled: true,
                loopLengthBeats: updated.loopLengthBeats,
              );
            }
          },
          onHorizontalDragCancel:
              () => controller.arranger.endDragGeometry(commit: false),
          child: Align(
            alignment: Alignment.topCenter,
            child: Container(
              key: Key('clip_loop_handle_bar_${clip.clipId}'),
              width: 4.5,
              height: 10.0,
              decoration: BoxDecoration(
                color:
                    showBar
                        ? activeAmber.withValues(alpha: 0.9)
                        : Colors.transparent,
                borderRadius: BorderRadius.circular(1.5),
                border:
                    showBar
                        ? Border.all(
                          color: isLightMode ? activeAmber : Colors.black54,
                          width: 0.8,
                        )
                        : null,
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildTrimBracketHandle({
    required bool isLeft,
    required double clipW,
    required double safeTotalW,
    required bool isSelected,
    bool isLightMode = false,
  }) {
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    return Positioned(
      key: ValueKey<String>(
        isLeft
            ? 'clip_trim_left_slot_${clip.clipId}'
            : 'clip_trim_right_slot_${clip.clipId}',
      ),
      left: isLeft ? 0.0 : null,
      right: isLeft ? null : 0.0,
      top: 0.0,
      bottom: 0.0,
      width: math.min(
        kClipTrimHandleWidth,
        clipW * _kClipTrimHandleMaxWidthFraction,
      ),
      child: MouseRegion(
        cursor: SystemMouseCursors.resizeLeftRight,
        hitTestBehavior: HitTestBehavior.opaque,
        child: GestureDetector(
          key: Key(
            isLeft
                ? 'clip_trim_left_${clip.clipId}'
                : 'clip_trim_right_${clip.clipId}',
          ),
          behavior: HitTestBehavior.opaque,
          dragStartBehavior: DragStartBehavior.down,
          onHorizontalDragStart: (DragStartDetails d) {
            final isAltStretch =
                !isLeft &&
                HardwareKeyboard.instance.isAltPressed &&
                !HardwareKeyboard.instance.isControlPressed &&
                !HardwareKeyboard.instance.isMetaPressed;
            final current =
                controller.arranger.findClipBlock(clip.clipId) ?? clip;
            _dragStretchOrigDurBeats =
                isAltStretch ? current.durationBeats : null;
            _beginClipDrag(
              d,
              isLeft
                  ? ClipDragGestureKind.trimStart
                  : (isAltStretch
                      ? ClipDragGestureKind.stretchEnd
                      : ClipDragGestureKind.trimEnd),
            );
          },
          onHorizontalDragUpdate: (DragUpdateDetails details) {
            final bypass =
                HardwareKeyboard.instance.isShiftPressed ||
                !controller.magneticSnapEnabled;
            final grid = controller.arranger.effectiveSnapGridBeats(
              magneticSnapEnabled: controller.magneticSnapEnabled,
              forCuttingOrTrimming: true,
              tripletGridEnabled: controller.tripletGridEnabled,
            );
            controller.arranger.updateDragGeometry(
              currentX: details.globalPosition.dx,
              timelineTotalWidth: safeTotalW,
              totalTimelineBeats: totalTimelineBeats,
              bypassSnap: bypass,
              gridBeats: grid,
              tripletGridEnabled: controller.tripletGridEnabled,
            );
          },
          onHorizontalDragEnd: (_) {
            final wasStretch =
                controller.arranger.activeDragGestureKind ==
                ClipDragGestureKind.stretchEnd;
            final origDur = _dragStretchOrigDurBeats;
            _dragStretchOrigDurBeats = null;
            controller.arranger.endDragGeometry(commit: true);
            if (wasStretch && origDur != null && origDur > 0.0) {
              final stretched = controller.arranger.findClipBlock(clip.clipId);
              if (stretched != null && stretched.isAudioClip) {
                final markers = controller.warpMarkersForClip(
                  clip.clipId,
                  clip: stretched,
                );
                if (markers.isNotEmpty) {
                  controller.moveClipWarpMarker(
                    clip: stretched,
                    markerId: markers.last.id,
                    beatOffset: stretched.durationBeats,
                    commit: true,
                  );
                }
              }
            }
          },
          onHorizontalDragCancel: () {
            _dragStretchOrigDurBeats = null;
            controller.arranger.endDragGeometry(commit: false);
          },
          child: Align(
            alignment: isLeft ? Alignment.centerLeft : Alignment.centerRight,
            child: Container(
              key: Key(
                isLeft
                    ? 'clip_trim_left_bar_${clip.clipId}'
                    : 'clip_trim_right_bar_${clip.clipId}',
              ),
              width: 3.0,
              margin: const EdgeInsets.symmetric(vertical: 2.0),
              decoration: BoxDecoration(
                color:
                    isSelected
                        ? activeCyan.withValues(alpha: 0.85)
                        : Colors.transparent,
                borderRadius: BorderRadius.circular(1.5),
                border:
                    isSelected
                        ? Border.all(
                          color: isLightMode ? activeCyan : Colors.black54,
                          width: 0.8,
                        )
                        : Border.all(color: Colors.transparent, width: 0.8),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildFadeCornerHandle({
    required bool isFadeIn,
    required double headerH,
    required double clipW,
    required bool isSelected,
    required bool isCompactMobile,
    bool isLightMode = false,
  }) {
    final disp = _displayClip;
    final fadeBeats = isFadeIn ? disp.fadeInBeats : disp.fadeOutBeats;
    final activeFade = fadeBeats > 0.0;
    final showHitTarget =
        activeFade || ((isSelected || _isHovered) && !isCompactMobile);
    final showSquare = activeFade || (_isHovered && !isCompactMobile);
    final sqColor = (isLightMode ? const Color(0xFF0369A1) : Colors.white)
        .withValues(alpha: 0.80);
    final trimInset = math.min(
      kClipTrimHandleWidth,
      clipW * _kClipTrimHandleMaxWidthFraction,
    );
    const handleBoxW = 20.0;
    const handleBoxH = 18.0;
    final safeLen = math.max(1e-6, disp.lengthBeats);
    final apexX =
        isFadeIn
            ? (fadeBeats / safeLen).clamp(0.0, 1.0) * clipW
            : clipW - (fadeBeats / safeLen).clamp(0.0, 1.0) * clipW;
    final maxSlotLeft = math.max(0.0, clipW - handleBoxW);
    final double slotLeft =
        fadeBeats <= 1e-4
            ? (isFadeIn
                ? math.min(trimInset, maxSlotLeft)
                : math.max(0.0, clipW - trimInset - handleBoxW))
            : (apexX - handleBoxW * 0.5).clamp(0.0, maxSlotLeft).toDouble();
    final double squareLeft =
        fadeBeats <= 1e-4
            ? (isFadeIn ? 1.5 : handleBoxW - 7.5)
            : (apexX - slotLeft - 3.0).clamp(0.0, handleBoxW - 6.0).toDouble();
    return Positioned(
      key: ValueKey<String>(
        isFadeIn
            ? 'clip_fade_in_slot_${clip.clipId}'
            : 'clip_fade_out_slot_${clip.clipId}',
      ),
      left: slotLeft,
      top: headerH,
      width: handleBoxW,
      height: handleBoxH,
      child: IgnorePointer(
        ignoring: !showHitTarget,
        child: SizedBox(
          key: Key(
            isFadeIn
                ? 'clip_fade_in_${clip.clipId}'
                : 'clip_fade_out_${clip.clipId}',
          ),
          width: handleBoxW,
          height: handleBoxH,
          child: Align(
            alignment: Alignment.topLeft,
            child: SizedBox(
              width: handleBoxW,
              height: 11.0,
              child: MouseRegion(
                cursor: SystemMouseCursors.resizeLeftRight,
                hitTestBehavior: HitTestBehavior.translucent,
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  dragStartBehavior: DragStartBehavior.down,
                  onDoubleTap: () {
                    final cur =
                        controller.arranger.findClipBlock(clip.clipId) ?? clip;
                    if (isFadeIn) {
                      final v =
                          cur.fadeInBeats > 0.0
                              ? cur.fadeInBeats
                              : clip.fadeInBeats;
                      if (v > 0.0) {
                        controller.updateArrangementClipFadeIn(clip.clipId, -v);
                      }
                    } else {
                      final v =
                          cur.fadeOutBeats > 0.0
                              ? cur.fadeOutBeats
                              : clip.fadeOutBeats;
                      if (v > 0.0) {
                        controller.updateArrangementClipFadeOut(
                          clip.clipId,
                          -v,
                        );
                      }
                    }
                  },
                  onHorizontalDragStart: (DragStartDetails d) {
                    final cur =
                        controller.arranger.findClipBlock(clip.clipId) ?? clip;
                    _dragFadeStartGlobalX = d.globalPosition.dx;
                    _dragFadeStartBeats =
                        isFadeIn ? cur.fadeInBeats : cur.fadeOutBeats;
                    if (isFadeIn) {
                      _dragFadeInBeats = cur.fadeInBeats;
                    } else {
                      _dragFadeOutBeats = cur.fadeOutBeats;
                    }
                    _requestClipCardRepaint();
                  },
                  onHorizontalDragUpdate: (DragUpdateDetails d) {
                    final cur =
                        controller.arranger.findClipBlock(clip.clipId) ?? clip;
                    final dx =
                        isFadeIn
                            ? (d.globalPosition.dx - _dragFadeStartGlobalX)
                            : (_dragFadeStartGlobalX - d.globalPosition.dx);
                    final deltaBeats =
                        (dx / math.max(1.0, clipW)) * cur.lengthBeats;
                    if (isFadeIn) {
                      final maxFade = math.max(
                        0.0,
                        cur.durationBeats - cur.fadeOutBeats,
                      );
                      _dragFadeInBeats =
                          (_dragFadeStartBeats + deltaBeats)
                              .clamp(0.0, maxFade)
                              .toDouble();
                    } else {
                      final maxFade = math.max(
                        0.0,
                        cur.durationBeats - cur.fadeInBeats,
                      );
                      _dragFadeOutBeats =
                          (_dragFadeStartBeats + deltaBeats)
                              .clamp(0.0, maxFade)
                              .toDouble();
                    }
                    _requestClipCardRepaint();
                  },
                  onHorizontalDragEnd: (_) {
                    final finalFade =
                        isFadeIn ? _dragFadeInBeats : _dragFadeOutBeats;
                    final totalDelta =
                        finalFade != null
                            ? (finalFade - _dragFadeStartBeats)
                            : 0.0;
                    if (isFadeIn) {
                      _dragFadeInBeats = null;
                    } else {
                      _dragFadeOutBeats = null;
                    }
                    _requestClipCardRepaint();
                    if (finalFade != null) {
                      if (isFadeIn) {
                        controller.updateArrangementClipFadeIn(
                          clip.clipId,
                          totalDelta,
                        );
                      } else {
                        controller.updateArrangementClipFadeOut(
                          clip.clipId,
                          totalDelta,
                        );
                      }
                    }
                  },
                  onHorizontalDragCancel: () {
                    if (isFadeIn) {
                      _dragFadeInBeats = null;
                    } else {
                      _dragFadeOutBeats = null;
                    }
                    _requestClipCardRepaint();
                  },
                  child: IgnorePointer(
                    child: Align(
                      alignment: Alignment.topLeft,
                      child: Container(
                        key: Key(
                          isFadeIn
                              ? 'clip_fade_in_square_${clip.clipId}'
                              : 'clip_fade_out_square_${clip.clipId}',
                        ),
                        width: 6.0,
                        height: 6.0,
                        margin: EdgeInsets.only(left: squareLeft, top: 1.5),
                        decoration: BoxDecoration(
                          color: showSquare ? sqColor : Colors.transparent,
                          borderRadius: BorderRadius.circular(2.0),
                          border:
                              showSquare
                                  ? Border.all(
                                    color:
                                        isLightMode
                                            ? const Color(0xFF0369A1)
                                            : Colors.black54,
                                    width: 0.8,
                                  )
                                  : null,
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildCurveTensionMidpointHandle({
    required int segIdx,
    required Offset p0,
    required Offset p1,
    required double clipW,
    required double clipH,
    bool isLightMode = false,
  }) {
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final x0 = ArrangementClipWaveformAndCurvePainter.resolveAutomationX(
      p0.dx,
      clipW,
    );
    final x1 = ArrangementClipWaveformAndCurvePainter.resolveAutomationX(
      p1.dx,
      clipW,
    );
    final midX = ((x0 + x1) * 0.5).clamp(0.0, clipW);
    final midNormY = ((p0.dy + p1.dy) * 0.5 + clip.curveTension * 0.18).clamp(
      0.05,
      0.95,
    );
    final midY = ((1.0 - midNormY) * (clipH - 4.0) + 2.0).clamp(
      3.0,
      math.max(3.0, clipH - 3.0),
    );
    const handleW = 20.0;
    final handleH = clipH >= 40.0 ? 20.0 : 12.0;
    return Positioned(
      left: (midX - handleW * 0.5).clamp(0.0, math.max(0.0, clipW - handleW)),
      top: (midY - handleH * 0.5).clamp(0.0, math.max(0.0, clipH - handleH)),
      width: handleW,
      height: handleH,
      child: MouseRegion(
        cursor: SystemMouseCursors.resizeUpDown,
        hitTestBehavior: HitTestBehavior.translucent,
        child: GestureDetector(
          key: Key('clip_curve_tension_${clip.clipId}_$segIdx'),
          behavior: HitTestBehavior.translucent,
          onHorizontalDragDown: _recordPanDownOrigin,
          onHorizontalDragStart: (DragStartDetails d) {
            final safeW = math.max(timelineTotalWidth, 64.0);
            if (_isSlipGesture) {
              _altDupState.active = false;
              _beginClipDrag(d, ClipDragGestureKind.slip, safeTotalW: safeW);
              return;
            }
            _startMoveOrAltDuplicate(d, safeW, selectIfUnselected: false);
          },
          onHorizontalDragUpdate: (DragUpdateDetails d) {
            final safeW = math.max(timelineTotalWidth, 64.0);
            if (_isSlipGesture) {
              _updateClipMoveOrSlip(d, safeW);
              return;
            }
            _updateMoveSlipOrAltDuplicate(d, safeW);
          },
          onHorizontalDragEnd: (DragEndDetails d) {
            if (_isSlipGesture) {
              controller.arranger.endDragGeometry(commit: true);
              return;
            }
            _endMoveSlipOrAltDuplicate(d);
          },
          onHorizontalDragCancel: () {
            if (_isSlipGesture) {
              controller.arranger.endDragGeometry(commit: false);
              return;
            }
            _cancelMoveSlipOrAltDuplicate();
          },
          onDoubleTap: () {
            final current =
                controller.arranger.findClipBlock(clip.clipId) ?? clip;
            if (current.curveTension.abs() > 1e-6) {
              controller.updateArrangementClipTensionAndGain(
                clip.clipId,
                deltaTension: -current.curveTension,
              );
            }
            controller.arranger.insertClipBlock(
              current.copyWith(
                trackId: strip.trackId,
                curveTension: 0.0,
                tension: 0.0,
              ),
            );
          },
          onVerticalDragUpdate: (DragUpdateDetails details) {
            if (_isSlipGesture) return;
            final deltaT = -details.delta.dy / math.max(clipH, 16.0);
            controller.updateArrangementClipTensionAndGain(
              clip.clipId,
              deltaTension: deltaT,
              commit: false,
            );
            final current =
                controller.arranger.findClipBlock(clip.clipId) ?? clip;
            final nextT = (current.curveTension + deltaT).clamp(-1.0, 1.0);
            controller.arranger.insertClipBlock(
              current.copyWith(
                trackId: strip.trackId,
                curveTension: nextT,
                tension: nextT,
              ),
            );
          },
          onVerticalDragEnd:
              (_) =>
                  controller.commitArrangementClipGainAndTension(clip.clipId),
          child: IgnorePointer(
            child: Center(
              child: Container(
                key: Key('clip_curve_tension_dot_${clip.clipId}_$segIdx'),
                width: 8.0,
                height: 8.0,
                decoration: BoxDecoration(
                  color: activeCyan.withValues(alpha: 0.90),
                  shape: BoxShape.circle,
                  border: Border.all(
                    color: isLightMode ? Colors.white : Colors.black,
                    width: 0.8,
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildAutomationBreakpointHandle({
    required int ptIdx,
    required Offset point,
    required double clipW,
    required double clipH,
    required double safeTotalW,
    bool isLightMode = false,
  }) {
    final activeAmber =
        isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;
    final px = ArrangementClipWaveformAndCurvePainter.resolveAutomationX(
      point.dx,
      clipW,
    );
    final py = ((1.0 - point.dy) * (clipH - 4.0) + 2.0).clamp(
      3.0,
      math.max(3.0, clipH - 3.0),
    );
    final double trimCenterClearance = math.min(14.0, clipW * 0.25) * 0.5 + 1.0;
    final double handleW = math.min<double>(
      16.0,
      math.max<double>(8.0, clipW - trimCenterClearance * 2.0),
    );
    final double minLeft = clipW >= 24.0 ? trimCenterClearance : 0.0;
    final double maxLeft = math.max<double>(minLeft, clipW - minLeft - handleW);
    final double boxLeft =
        (px - handleW * 0.5).clamp(minLeft, maxLeft).toDouble();
    final double dotLeft =
        (px - boxLeft - 5.0)
            .clamp(0.0, math.max<double>(0.0, handleW - 10.0))
            .toDouble();
    return Positioned(
      left: boxLeft,
      top: (py - 12.0).clamp(0.0, math.max(0.0, clipH - 24.0)),
      width: handleW,
      height: 24.0,
      child: MouseRegion(
        cursor: SystemMouseCursors.precise,
        hitTestBehavior: HitTestBehavior.opaque,
        child: GestureDetector(
          key: Key('clip_auto_node_${clip.clipId}_$ptIdx'),
          behavior: HitTestBehavior.opaque,
          onPanDown: _recordPanDownOrigin,
          onPanStart: (DragStartDetails d) {
            if (_isSlipGesture) {
              _beginClipDrag(
                d,
                ClipDragGestureKind.slip,
                safeTotalW: safeTotalW,
              );
              return;
            }
            final liveClip =
                controller.arranger.findClipBlock(clip.clipId) ?? clip;
            final startPt =
                ptIdx < liveClip.automationPoints.length
                    ? liveClip.automationPoints[ptIdx]
                    : point;
            _clipAutoPointDragByState[this] = (
              clipId: clip.clipId,
              idx: ptIdx,
              original: startPt,
              current: startPt,
            );
          },
          onPanUpdate: (DragUpdateDetails d) {
            if (_isSlipGesture) {
              _updateClipMoveOrSlip(d, safeTotalW);
              return;
            }
            final drag = _clipAutoPointDragByState[this];
            final liveClip =
                controller.arranger.findClipBlock(clip.clipId) ?? clip;
            final currentPt =
                (drag != null &&
                        drag.clipId == clip.clipId &&
                        drag.idx == ptIdx)
                    ? drag.current
                    : (ptIdx < liveClip.automationPoints.length
                        ? liveClip.automationPoints[ptIdx]
                        : point);
            final nextPt = Offset(
              (currentPt.dx + d.delta.dx / clipW).clamp(0.0, 1.0),
              (currentPt.dy - d.delta.dy / clipH).clamp(0.0, 1.0),
            );
            _clipAutoPointDragByState[this] = (
              clipId: clip.clipId,
              idx: ptIdx,
              original: drag?.original ?? currentPt,
              current: nextPt,
            );
            controller.updateClipAutomationPoint(
              clip.clipId,
              ptIdx,
              nextPt,
              commit: false,
            );
          },
          onPanEnd: (_) {
            if (_isSlipGesture) {
              controller.arranger.endDragGeometry(commit: true);
              return;
            }
            final drag = _clipAutoPointDragByState[this];
            _clipAutoPointDragByState[this] = null;
            if (drag != null &&
                drag.clipId == clip.clipId &&
                drag.idx == ptIdx) {
              controller.updateClipAutomationPoint(
                clip.clipId,
                ptIdx,
                drag.current,
                commit: true,
              );
            }
          },
          onPanCancel: () {
            if (_isSlipGesture) {
              controller.arranger.endDragGeometry(commit: false);
              return;
            }
            final drag = _clipAutoPointDragByState[this];
            _clipAutoPointDragByState[this] = null;
            if (drag != null &&
                drag.clipId == clip.clipId &&
                drag.idx == ptIdx) {
              controller.updateClipAutomationPoint(
                clip.clipId,
                ptIdx,
                drag.original,
                commit: false,
              );
            }
          },
          onDoubleTap:
              () => controller.addOrRemoveClipAutomationPoint(
                clip.clipId,
                point,
                removePointIdx: ptIdx,
              ),
          child: IgnorePointer(
            child: Padding(
              padding: EdgeInsets.only(left: dotLeft),
              child: Align(
                alignment: Alignment.centerLeft,
                child: Container(
                  key: Key('clip_auto_node_dot_${clip.clipId}_$ptIdx'),
                  width: 10.0,
                  height: 10.0,
                  decoration: BoxDecoration(
                    color: activeAmber,
                    shape: BoxShape.circle,
                    border: Border.all(
                      color: isLightMode ? Colors.white : Colors.black,
                      width: 0.8,
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
