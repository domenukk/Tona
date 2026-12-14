import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../preferences/theme_manager.dart';

import 'package:tona/src/core/widgets/horizontal_edge_fade_mask.dart';
import 'package:tona/src/core/widgets/tona_scroll_behavior.dart';
import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

import 'piano_roll_drag_preview.dart';

export 'piano_roll_drag_preview.dart';

part 'piano_roll_velocity_lane_part.dart';
part 'piano_roll_widgets_helpers_part.dart';

/// Width of the left interactive Piano Keyboard column in pixels.
const double kPianoKeyboardColumnWidth = 64.0;

String _extractPitchClassWithoutOctave(String pitchName) {
  final buf = StringBuffer();
  for (int i = 0; i < pitchName.length; i++) {
    final cu = pitchName.codeUnitAt(i);
    if ((cu < 0x30 || cu > 0x39) && cu != 0x2D) {
      buf.writeCharCode(cu);
    }
  }
  final res = buf.toString().trim();
  return res.isEmpty ? 'C' : res;
}

/// Convenience root, scale, and sequence selection accessors on [TonaStudioController].
extension TonaStudioControllerPianoRollRootScaleExt on TonaStudioController {
  String get activeRootNote => _extractPitchClassWithoutOctave(lens.root);
  String get activeScaleMode => lens.scale;
  int get selectedMelodicSeqIdx => selectedMelodicSequenceIndex;

  void setProjectScale(String root, String scale) {
    setActiveTrackRootNote(root);
    if (scale.trim().isNotEmpty) {
      setActiveTrackScale(scale);
    }
  }
}

String _stripParentheses(String s) {
  final buf = StringBuffer();
  for (int i = 0; i < s.length;) {
    final open = s.indexOf('(', i);
    final close = open >= 0 ? s.indexOf(')', open + 1) : -1;
    if (open < 0 || close < 0) {
      buf.write(s.substring(i));
      break;
    }
    buf.write(s.substring(i, open));
    i = close + 1;
  }
  return buf.toString();
}

StudioThemeData _resolvePianoRollWidgetsTheme(
  BuildContext context,
  TonaStudioController? controller,
) {
  final scope = StudioThemeScope.maybeOf(context);
  final scopeMgrTheme = scope?.themeManager?.theme;
  final scoped = scope?.theme;
  final mgrTheme = controller?.themeManager.theme;
  if (scopeMgrTheme != null &&
      (scopeMgrTheme.mode == StudioThemeMode.abletonLight ||
          scopeMgrTheme.background.computeLuminance() > 0.45 ||
          (scoped != null &&
              scoped.background.computeLuminance() <= 0.45 &&
              (mgrTheme == null ||
                  mgrTheme.background.computeLuminance() <= 0.45)))) {
    return scopeMgrTheme;
  }
  if (scoped != null &&
      (mgrTheme == null ||
          ((scoped.mode == StudioThemeMode.abletonLight ||
                  scoped.background.computeLuminance() > 0.45 ||
                  scoped.mode != mgrTheme.mode) &&
              mgrTheme.background.computeLuminance() <= 0.45))) {
    return scoped;
  }
  return mgrTheme ?? scopeMgrTheme ?? scoped ?? StudioThemeData.nordicObsidian;
}

/// Interactive DAW Piano Keyboard Key widget with physical white/black key cap
/// silhouette, scale-degree badge (`R`, `b3`, `5`), and frequency readout.
class DawPianoKeyboardKey extends StatelessWidget {
  const DawPianoKeyboardKey({
    required this.controller,
    required this.seq,
    required this.pitch,
    required this.isBlackKey,
    required this.isRootPitch,
    required this.isInScale,
    required this.degreeLabel,
    this.enableSingleTapAudition = true,
    super.key,
  });

  final TonaStudioController controller;
  final MelodicSequenceLens seq;
  final PianoRollPitch pitch;
  final bool isBlackKey;
  final bool isRootPitch;
  final bool isInScale;
  final String degreeLabel;
  final bool enableSingleTapAudition;

  @override
  Widget build(BuildContext context) {
    final pitchName = pitch.noteName;
    final scopedThemeMgr = StudioThemeScope.maybeOf(context)?.themeManager;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        controller.themeManager,
        scopedThemeMgr,
      ]),
      builder: (BuildContext context, _) {
        final studioTheme = _resolvePianoRollWidgetsTheme(context, controller);
        final isLight =
            studioTheme.mode == StudioThemeMode.abletonLight ||
            studioTheme.background.computeLuminance() > 0.45;
        final tealColor =
            isLight ? const Color(0xFF0F766E) : AppConstants.accentTeal;
        final cyanColor =
            isLight ? const Color(0xFF0369A1) : AppConstants.accentCyan;
        return MouseRegion(
          cursor: SystemMouseCursors.click,
          child: Material(
            color: Colors.transparent,
            child: TonaZeroLatencyTap.ink(
              gestureKey: Key('piano_roll_audition_key_$pitchName'),
              mouseCursor: SystemMouseCursors.click,
              onTap:
                  enableSingleTapAudition
                      ? () => controller.auditionNote(
                        instrumentId: seq.instrumentId,
                        noteName: pitchName,
                      )
                      : null,
              onDoubleTap:
                  () => controller.setProjectScale(
                    _extractPitchClassWithoutOctave(pitchName),
                    controller.activeScaleMode,
                  ),
              onHighlightChanged: (bool pressed) {
                if (enableSingleTapAudition && !pressed) {
                  controller.webAudio.noteOff(pitchName);
                }
              },
              child: LayoutBuilder(
                builder: (BuildContext context, BoxConstraints keyBox) {
                  final rowH =
                      keyBox.maxHeight.isFinite ? keyBox.maxHeight : 22.0;
                  final tightRow = rowH < 18.0;
                  return Container(
                    width: kPianoKeyboardColumnWidth,
                    decoration: BoxDecoration(
                      color:
                          isBlackKey
                              ? studioTheme.background
                              : studioTheme.surface,
                      border: Border(
                        right: BorderSide(
                          color: studioTheme.divider,
                          width: 0.8,
                        ),
                      ),
                    ),
                    child: Row(
                      children: <Widget>[
                        // Physical key cap silhouette on the left edge
                        Container(
                          key: Key('piano_roll_key_cap_$pitchName'),
                          width: isBlackKey ? 34.0 : 40.0,
                          height: double.infinity,
                          margin: EdgeInsets.symmetric(
                            vertical: tightRow ? 0.0 : (isBlackKey ? 0.8 : 0.5),
                          ),
                          padding: const EdgeInsets.symmetric(horizontal: 3.5),
                          alignment: Alignment.centerLeft,
                          decoration: BoxDecoration(
                            color:
                                isRootPitch
                                    ? tealColor.withValues(alpha: 0.28)
                                    : isBlackKey
                                    ? (isLight
                                        ? const Color(0xFF1E293B)
                                        : const Color(0xFF090B10))
                                    : (isLight
                                        ? Colors.white
                                        : const Color(
                                          0xFFD6DFEE,
                                        ).withValues(alpha: 0.90)),
                            borderRadius: const BorderRadius.only(
                              topRight: Radius.circular(3.0),
                              bottomRight: Radius.circular(3.0),
                            ),
                            border: Border.all(
                              color:
                                  isRootPitch
                                      ? tealColor
                                      : isBlackKey
                                      ? (isLight
                                          ? const Color(0xFF334155)
                                          : const Color(0xFF2D364A))
                                      : (isLight
                                          ? const Color(0xFFCBD5E1)
                                          : const Color(0xFF94A3B8)),
                              width: 0.8,
                            ),
                          ),
                          child: Text(
                            pitchName,
                            maxLines: 1,
                            softWrap: false,
                            overflow: TextOverflow.visible,
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              height: 1.0,
                              letterSpacing: -0.2,
                              fontWeight: FontWeight.w700,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                              color:
                                  isRootPitch
                                      ? tealColor
                                      : isBlackKey
                                      ? (isLight
                                          ? Colors.white
                                          : AppConstants.primaryText)
                                      : (isLight
                                          ? const Color(0xFF0F172A)
                                          : const Color(0xFF0B0E14)),
                            ),
                          ),
                        ),
                        const SizedBox(width: 2.0),
                        if (isInScale)
                          Flexible(
                            child: Container(
                              key: Key('piano_roll_degree_badge_$pitchName'),
                              height: math.min(
                                18.0,
                                math.max(12.0, rowH - 2.0),
                              ),
                              padding: const EdgeInsets.symmetric(
                                horizontal: 1.5,
                              ),
                              decoration: BoxDecoration(
                                color: Colors.transparent,
                                borderRadius: BorderRadius.circular(5.0),
                                border: Border.all(
                                  color: Colors.transparent,
                                  width: 0.8,
                                ),
                              ),
                              child: Center(
                                widthFactor: 1.0,
                                child: Text(
                                  degreeLabel,
                                  maxLines: 1,
                                  overflow: TextOverflow.clip,
                                  style: TextStyle(
                                    fontFamily: AppConstants.monoFontFamily,
                                    fontSize: 10.0,
                                    height: 1.0,
                                    fontWeight: FontWeight.w700,
                                    fontFeatures: const <FontFeature>[
                                      FontFeature.tabularFigures(),
                                    ],
                                    color: isRootPitch ? tealColor : cyanColor,
                                  ),
                                ),
                              ),
                            ),
                          ),
                      ],
                    ),
                  );
                },
              ),
            ),
          ),
        );
      },
    );
  }
}

/// Active DAW Note Block with velocity attack accent strip, internal bottom
/// velocity gauge bar, `:dur` / `?prob` / `%` articulation badge, and
/// tap-and-move vertical pitch transposition & horizontal step sliding.
class DawActiveNotePill extends StatefulWidget {
  const DawActiveNotePill({
    required this.pitchName,
    required this.velocity,
    required this.durationSteps,
    required this.probability,
    required this.isChordNote,
    this.ratchet = 1,
    this.nudgeBeats = 0.0,
    this.freeOffGridDrag = false,
    this.stepIndex = 0,
    this.spanSteps = 1,
    this.totalSteps = 8,
    this.rowHeight = 22.0,
    this.seqIndex = 0,
    this.pitchMidi = 60,
    this.isSelected = false,
    this.isPlayheadActive = false,
    this.isDimmedSource = false,
    this.explicitMusicalDuration = false,
    this.onResizeDuration,
    this.onSelectNote,
    this.onMoveSemitones,
    this.onMoveStepDelta,
    this.onMoveNote,
    this.onAuditionSemitoneDelta,
    this.onDragPreviewChanged,
    this.onNudgeBeats,
    super.key,
  });

  final String pitchName;
  final double velocity;
  final double durationSteps;
  final double probability;
  final bool isChordNote;
  final int ratchet;
  final double nudgeBeats;
  final bool freeOffGridDrag;
  final int stepIndex;
  final int spanSteps;
  final int totalSteps;
  final double rowHeight;
  final int seqIndex;
  final int pitchMidi;
  final bool isSelected;
  final bool isPlayheadActive;
  final bool isDimmedSource;
  final bool explicitMusicalDuration;
  final ValueChanged<double>? onResizeDuration;
  final VoidCallback? onSelectNote;
  final ValueChanged<int>? onMoveSemitones;
  final ValueChanged<int>? onMoveStepDelta;
  final void Function(int deltaSteps, int deltaSemitones)? onMoveNote;
  final ValueChanged<int>? onAuditionSemitoneDelta;
  final ValueChanged<PianoRollNoteDragPreview?>? onDragPreviewChanged;
  final ValueChanged<double>? onNudgeBeats;

  @override
  State<DawActiveNotePill> createState() => _DawActiveNotePillState();
}

class _DawActiveNotePillState extends State<DawActiveNotePill> {
  double _accumDy = 0.0;
  double _accumDx = 0.0;
  double _nudgeStartBeats = 0.0;
  double? _previewNudgeBeats;
  int _previewSemitoneDelta = 0;
  int _previewStepDelta = 0;
  bool _isPanDragging = false;
  bool _isResizeDragging = false;
  bool _dragIsOffGrid = false;
  double _resizeStartDur = 1.0;
  double _resizeAccumDx = 0.0;
  double _lastDispatchedDur = 1.0;
  double? _previewResizeDur;
  double _resizeStepPx = 24.0;

  void _emitMovePreview({required bool isPendingCommit}) {
    final cb = widget.onDragPreviewChanged;
    if (cb == null) return;
    cb(
      PianoRollNoteDragPreview(
        kind: PianoRollNoteDragKind.move,
        seqIndex: widget.seqIndex,
        sourceStepIndex: widget.stepIndex,
        sourceMidi: widget.pitchMidi,
        sourcePitchName: widget.pitchName,
        sourceSpanSteps: widget.spanSteps,
        deltaSteps: _dragIsOffGrid ? 0 : _previewStepDelta,
        deltaSemitones: _dragIsOffGrid ? 0 : _previewSemitoneDelta,
        previewDurationSteps: widget.durationSteps,
        velocity: widget.velocity,
        isChordNote: widget.isChordNote,
        previewNudgeBeats: _dragIsOffGrid ? _previewNudgeBeats : null,
        isPendingCommit: isPendingCommit,
      ),
    );
  }

  void _emitResizePreview(double dur, {required bool isPendingCommit}) {
    final cb = widget.onDragPreviewChanged;
    if (cb == null) return;
    cb(
      PianoRollNoteDragPreview(
        kind: PianoRollNoteDragKind.resize,
        seqIndex: widget.seqIndex,
        sourceStepIndex: widget.stepIndex,
        sourceMidi: widget.pitchMidi,
        sourcePitchName: widget.pitchName,
        sourceSpanSteps: widget.spanSteps,
        deltaSteps: 0,
        deltaSemitones: 0,
        previewDurationSteps: dur,
        velocity: widget.velocity,
        isChordNote: widget.isChordNote,
        isPendingCommit: isPendingCommit,
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        StudioThemeScope.maybeOf(context)?.themeManager,
      ]),
      builder: (BuildContext context, _) {
        final studioTheme = _resolvePianoRollWidgetsTheme(context, null);
        final isLight =
            studioTheme.mode == StudioThemeMode.abletonLight ||
            studioTheme.background.computeLuminance() > 0.45;
        final pitchName = widget.pitchName;
        final velocity = widget.velocity;
        final durationSteps = _previewResizeDur ?? widget.durationSteps;
        final probability = widget.probability;
        final isChordNote = widget.isChordNote;
        final ratchet = widget.ratchet;
        final nudgeBeats = _previewNudgeBeats ?? widget.nudgeBeats;
        final stepIndex = widget.stepIndex;
        final isSelected = widget.isSelected;
        final isPlayheadActive = widget.isPlayheadActive;
        final onResizeDuration = widget.onResizeDuration;
        final velPct = (velocity * 100).round();
        final Color noteBaseColor =
            isChordNote
                ? AppConstants.accentCyan
                : (velocity >= 0.90
                    ? AppConstants.accentAmber
                    : const Color(0xFFEAB308));
        final Color activeFillColor =
            isPlayheadActive
                ? Color.lerp(noteBaseColor, Colors.white, 0.38)!
                : noteBaseColor.withValues(alpha: 0.92);
        final String detailBadge =
            ratchet > 1
                ? '*$ratchet'
                : (nudgeBeats.abs() >= 0.005
                    ? '${nudgeBeats > 0 ? '+' : ''}${(nudgeBeats * 100).round()}'
                    : (durationSteps > 1.05
                        ? (widget.explicitMusicalDuration
                            ? formatExplicitMusicalDurationBadge(durationSteps)
                            : ':${durationSteps.toStringAsFixed(durationSteps.truncateToDouble() == durationSteps ? 0 : 1)}')
                        : (probability < 0.99
                            ? '?${(probability * 100).round()}%'
                            : '$velPct%')));

        final bool hasOverlay = widget.onDragPreviewChanged != null;
        final double effectiveRowH = widget.rowHeight.clamp(12.0, 64.0);
        final double effectiveStepW = _resizeStepPx.clamp(18.0, 240.0);
        final double nudgeShiftPx = (nudgeBeats * _resizeStepPx * 1.6).clamp(
          -14.0,
          14.0,
        );
        final double verticalPreviewPx =
            hasOverlay ? 0.0 : (_previewSemitoneDelta * -effectiveRowH);
        final double stepPreviewPx =
            hasOverlay ? 0.0 : (_previewStepDelta * effectiveStepW);
        final bool canMoveNote =
            widget.onMoveNote != null ||
            widget.onMoveSemitones != null ||
            widget.onMoveStepDelta != null ||
            widget.onNudgeBeats != null;
        final bool dimSource =
            widget.isDimmedSource ||
            (hasOverlay && (_isPanDragging || _isResizeDragging));
        return MouseRegion(
          cursor:
              _isPanDragging
                  ? SystemMouseCursors.grabbing
                  : (canMoveNote
                      ? SystemMouseCursors.grab
                      : SystemMouseCursors.click),
          child: GestureDetector(
            dragStartBehavior: DragStartBehavior.down,
            onPanStart:
                !canMoveNote
                    ? null
                    : (_) {
                      _accumDx = 0.0;
                      _accumDy = 0.0;
                      _nudgeStartBeats = widget.nudgeBeats;
                      _dragIsOffGrid =
                          (widget.freeOffGridDrag ||
                              HardwareKeyboard.instance.isAltPressed) &&
                          widget.onNudgeBeats != null;
                      setState(() {
                        _isPanDragging = true;
                        _previewSemitoneDelta = 0;
                        _previewStepDelta = 0;
                        _previewNudgeBeats =
                            _dragIsOffGrid ? widget.nudgeBeats : null;
                      });
                      _emitMovePreview(isPendingCommit: false);
                    },
            onPanUpdate:
                !canMoveNote
                    ? null
                    : (DragUpdateDetails d) {
                      _accumDx += d.delta.dx;
                      _accumDy += d.delta.dy;
                      final offGrid =
                          _dragIsOffGrid ||
                          ((widget.freeOffGridDrag ||
                                  HardwareKeyboard.instance.isAltPressed) &&
                              widget.onNudgeBeats != null);
                      if (offGrid) {
                        _dragIsOffGrid = true;
                        final nextNudge = (_nudgeStartBeats + _accumDx / 140.0)
                            .clamp(-0.45, 0.45);
                        if (_previewNudgeBeats == null ||
                            (nextNudge - _previewNudgeBeats!).abs() >= 0.004) {
                          setState(() => _previewNudgeBeats = nextNudge);
                          _emitMovePreview(isPendingCommit: false);
                        }
                        return;
                      }
                      final minStepDelta = -widget.stepIndex;
                      final maxStepDelta = math.max(
                        0,
                        widget.totalSteps - 1 - widget.stepIndex,
                      );
                      final nextStepDelta = (_accumDx / effectiveStepW)
                          .round()
                          .clamp(minStepDelta, maxStepDelta);
                      final nextSemiDelta =
                          (widget.onMoveNote != null ||
                                  widget.onMoveSemitones != null)
                              ? (-_accumDy / effectiveRowH).round()
                              : 0;
                      final semiChanged =
                          nextSemiDelta != _previewSemitoneDelta;
                      if (semiChanged || nextStepDelta != _previewStepDelta) {
                        setState(() {
                          _previewStepDelta = nextStepDelta;
                          _previewSemitoneDelta = nextSemiDelta;
                        });
                        if (semiChanged) {
                          widget.onAuditionSemitoneDelta?.call(nextSemiDelta);
                        }
                        _emitMovePreview(isPendingCommit: false);
                      }
                    },
            onPanEnd:
                !canMoveNote
                    ? null
                    : (_) {
                      final committedNudge = _previewNudgeBeats;
                      final wasOffGrid = _dragIsOffGrid;
                      final stepDelta = _previewStepDelta;
                      final semiDelta = _previewSemitoneDelta;
                      final hasCommit =
                          (wasOffGrid && committedNudge != null) ||
                          stepDelta != 0 ||
                          semiDelta != 0;
                      if (hasCommit && hasOverlay) {
                        _emitMovePreview(isPendingCommit: true);
                      } else {
                        widget.onDragPreviewChanged?.call(null);
                      }
                      _accumDx = 0.0;
                      _accumDy = 0.0;
                      _dragIsOffGrid = false;
                      setState(() {
                        _isPanDragging = false;
                        _previewNudgeBeats = null;
                        _previewStepDelta = 0;
                        _previewSemitoneDelta = 0;
                      });
                      if (wasOffGrid &&
                          committedNudge != null &&
                          widget.onNudgeBeats != null) {
                        widget.onNudgeBeats!(committedNudge);
                      } else if (stepDelta != 0 || semiDelta != 0) {
                        if (widget.onMoveNote != null) {
                          widget.onMoveNote!(stepDelta, semiDelta);
                        } else {
                          if (semiDelta != 0) {
                            widget.onMoveSemitones?.call(semiDelta);
                          }
                          if (stepDelta != 0) {
                            widget.onMoveStepDelta?.call(stepDelta);
                          }
                        }
                      }
                    },
            onPanCancel:
                !canMoveNote
                    ? null
                    : () {
                      _accumDx = 0.0;
                      _accumDy = 0.0;
                      _dragIsOffGrid = false;
                      setState(() {
                        _isPanDragging = false;
                        _previewNudgeBeats = null;
                        _previewStepDelta = 0;
                        _previewSemitoneDelta = 0;
                      });
                      widget.onDragPreviewChanged?.call(null);
                    },
            child: Opacity(
              opacity: dimSource ? 0.28 : 1.0,
              child: Transform.translate(
                offset: Offset(nudgeShiftPx + stepPreviewPx, verticalPreviewPx),
                child: Container(
                  key: Key('daw_active_note_pill_${stepIndex}_$pitchName'),
                  decoration: BoxDecoration(
                    color: activeFillColor,
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(
                      color:
                          isPlayheadActive
                              ? (isLight
                                  ? const Color(0xFF0369A1)
                                  : Colors.white)
                              : (isSelected
                                  ? (isLight
                                      ? const Color(0xFF0F766E)
                                      : AppConstants.accentTeal)
                                  : studioTheme.primaryText),
                      width: 0.8,
                    ),
                    boxShadow: <BoxShadow>[
                      BoxShadow(
                        color:
                            isPlayheadActive
                                ? (isLight
                                    ? const Color(
                                      0xFF0369A1,
                                    ).withValues(alpha: 0.55)
                                    : AppConstants.accentCyan.withValues(
                                      alpha: 0.85,
                                    ))
                                : (isSelected
                                    ? (isLight
                                        ? const Color(
                                          0xFF0F766E,
                                        ).withValues(alpha: 0.45)
                                        : AppConstants.accentTeal.withValues(
                                          alpha: 0.65,
                                        ))
                                    : noteBaseColor.withValues(alpha: 0.32)),
                        blurRadius:
                            isPlayheadActive ? 8.0 : (isSelected ? 6.0 : 4.0),
                        spreadRadius:
                            isPlayheadActive ? 1.5 : (isSelected ? 1.0 : 0.0),
                      ),
                    ],
                  ),
                  child: LayoutBuilder(
                    builder: (BuildContext context, BoxConstraints noteBox) {
                      final singleColW =
                          noteBox.maxWidth.isFinite && noteBox.maxWidth > 0
                              ? (noteBox.maxWidth /
                                      math.max(1, widget.spanSteps))
                                  .clamp(18.0, 200.0)
                              : 36.0;
                      _resizeStepPx = singleColW;
                      final showDetailBadge =
                          noteBox.maxWidth >= 68.0 && noteBox.maxHeight >= 20.0;
                      final isUltraNarrowNote = noteBox.maxWidth < 34.0;
                      const double noteFontSize = 10.0;
                      final bool showNoteText = noteBox.maxHeight >= 7.5;
                      const tightNoteHeightBehavior = TextHeightBehavior(
                        applyHeightToFirstAscent: false,
                        applyHeightToLastDescent: false,
                      );
                      return Stack(
                        children: <Widget>[
                          // Internal step subdivision tick lines for multi-step notes
                          if (widget.spanSteps > 1)
                            Positioned.fill(
                              child: IgnorePointer(
                                child: Row(
                                  children: <Widget>[
                                    for (int k = 0; k < widget.spanSteps; k++)
                                      Expanded(
                                        child: Container(
                                          decoration:
                                              k == 0
                                                  ? null
                                                  : BoxDecoration(
                                                    border: Border(
                                                      left: BorderSide(
                                                        color:
                                                            isLight
                                                                ? const Color(
                                                                  0xFF0F172A,
                                                                ).withValues(
                                                                  alpha: 0.35,
                                                                )
                                                                : AppConstants
                                                                    .workbenchBackground
                                                                    .withValues(
                                                                      alpha:
                                                                          0.38,
                                                                    ),
                                                        width: 0.8,
                                                      ),
                                                    ),
                                                  ),
                                        ),
                                      ),
                                  ],
                                ),
                              ),
                            ),
                          // Left velocity attack accent strip
                          Positioned(
                            left: 0,
                            top: 0,
                            bottom: 0,
                            child: Container(
                              width: isUltraNarrowNote ? 2.0 : 3.5,
                              decoration: const BoxDecoration(
                                color: Colors.white,
                                borderRadius: BorderRadius.only(
                                  topLeft: Radius.circular(4.0),
                                  bottomLeft: Radius.circular(4.0),
                                ),
                              ),
                            ),
                          ),
                          // Bottom internal velocity gauge bar
                          if (noteBox.maxHeight >= 22.0 && !isUltraNarrowNote)
                            Positioned(
                              left: 4.0,
                              right: 12.0,
                              bottom: 1.5,
                              child: FractionallySizedBox(
                                alignment: Alignment.centerLeft,
                                widthFactor: velocity.clamp(0.15, 1.0),
                                child: Container(
                                  height: 2.0,
                                  decoration: BoxDecoration(
                                    color:
                                        isLight
                                            ? const Color(
                                              0xFF0F172A,
                                            ).withValues(alpha: 0.45)
                                            : AppConstants.workbenchBackground
                                                .withValues(alpha: 0.55),
                                    borderRadius: BorderRadius.circular(1.0),
                                  ),
                                ),
                              ),
                            ),
                          // Note label and articulation badge
                          if (showNoteText)
                            Padding(
                              padding: EdgeInsets.only(
                                left:
                                    isUltraNarrowNote
                                        ? 2.0
                                        : (showDetailBadge ? 6.0 : 3.8),
                                right:
                                    isUltraNarrowNote
                                        ? 1.5
                                        : (showDetailBadge ? 14.0 : 5.5),
                              ),
                              child: Align(
                                alignment: Alignment.centerLeft,
                                child: Row(
                                  mainAxisAlignment:
                                      MainAxisAlignment.spaceBetween,
                                  children: <Widget>[
                                    Flexible(
                                      child: Container(
                                        key: Key(
                                          'piano_roll_note_pitch_badge_${stepIndex}_$pitchName',
                                        ),
                                        height: math.min(
                                          14.0,
                                          noteBox.maxHeight,
                                        ),
                                        padding: EdgeInsets.symmetric(
                                          horizontal:
                                              showDetailBadge ? 3.0 : 2.0,
                                        ),
                                        decoration: BoxDecoration(
                                          color: Colors.transparent,
                                          borderRadius: BorderRadius.circular(
                                            5.0,
                                          ),
                                          border: Border.all(
                                            color: Colors.transparent,
                                            width: 0.8,
                                          ),
                                        ),
                                        child: Center(
                                          widthFactor: 1.0,
                                          child: OverflowBox(
                                            minHeight: 0.0,
                                            maxHeight: 20.0,
                                            alignment: Alignment.center,
                                            child: Text(
                                              (isUltraNarrowNote &&
                                                      pitchName.length >= 2)
                                                  ? pitchName.substring(
                                                    0,
                                                    pitchName.length - 1,
                                                  )
                                                  : pitchName,
                                              softWrap: false,
                                              overflow: TextOverflow.visible,
                                              maxLines: 1,
                                              textHeightBehavior:
                                                  tightNoteHeightBehavior,
                                              style: TextStyle(
                                                fontFamily:
                                                    AppConstants.monoFontFamily,
                                                fontSize: noteFontSize,
                                                height: 1.0,
                                                letterSpacing:
                                                    (!showDetailBadge &&
                                                            pitchName.length >=
                                                                3)
                                                        ? -0.45
                                                        : 0.0,
                                                fontWeight: FontWeight.w800,
                                                fontFeatures: const <
                                                  FontFeature
                                                >[FontFeature.tabularFigures()],
                                                color: const Color(0xFF0B0E14),
                                              ),
                                            ),
                                          ),
                                        ),
                                      ),
                                    ),
                                    if (showDetailBadge)
                                      Flexible(
                                        child: Container(
                                          key: Key(
                                            'piano_roll_note_detail_badge_${stepIndex}_$pitchName',
                                          ),
                                          height: math.min(
                                            14.0,
                                            noteBox.maxHeight,
                                          ),
                                          padding: const EdgeInsets.symmetric(
                                            horizontal: 3.0,
                                          ),
                                          decoration: BoxDecoration(
                                            color: Colors.transparent,
                                            borderRadius: BorderRadius.circular(
                                              5.0,
                                            ),
                                            border: Border.all(
                                              color: Colors.transparent,
                                              width: 0.8,
                                            ),
                                          ),
                                          child: Center(
                                            widthFactor: 1.0,
                                            child: OverflowBox(
                                              minHeight: 0.0,
                                              maxHeight: 20.0,
                                              alignment: Alignment.center,
                                              child: Text(
                                                detailBadge,
                                                overflow: TextOverflow.visible,
                                                maxLines: 1,
                                                textHeightBehavior:
                                                    tightNoteHeightBehavior,
                                                style: const TextStyle(
                                                  fontFamily:
                                                      AppConstants
                                                          .monoFontFamily,
                                                  fontSize: noteFontSize,
                                                  height: 1.0,
                                                  fontWeight: FontWeight.w700,
                                                  fontFeatures: <FontFeature>[
                                                    FontFeature.tabularFigures(),
                                                  ],
                                                  color: Color(0xFF0B0E14),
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
                          // Right-edge duration resize handle (`:length`) with 18px touch hit target
                          Positioned(
                            right: 0,
                            top: 0,
                            bottom: 0,
                            child: MouseRegion(
                              cursor: SystemMouseCursors.resizeLeftRight,
                              child: TonaZeroLatencyTap(
                                gestureKey: Key(
                                  'piano_roll_duration_resize_handle_${stepIndex}_$pitchName',
                                ),
                                behavior: HitTestBehavior.opaque,
                                dragStartBehavior: DragStartBehavior.down,
                                onTap: () {
                                  final nextDur =
                                      durationSteps < 1.5
                                          ? 2.0
                                          : (durationSteps < 2.5
                                              ? 3.0
                                              : (durationSteps < 3.5
                                                  ? 4.0
                                                  : 1.0));
                                  onResizeDuration?.call(nextDur);
                                },
                                onDoubleTap: () => onResizeDuration?.call(1.0),
                                onHorizontalDragStart: (_) {
                                  _resizeStartDur = math
                                      .max(
                                        widget.durationSteps,
                                        widget.spanSteps.toDouble(),
                                      )
                                      .roundToDouble()
                                      .clamp(1.0, 16.0);
                                  _resizeAccumDx = 0.0;
                                  _lastDispatchedDur = _resizeStartDur;
                                  setState(() {
                                    _isResizeDragging = true;
                                    _previewResizeDur = _resizeStartDur;
                                  });
                                  _emitResizePreview(
                                    _resizeStartDur,
                                    isPendingCommit: false,
                                  );
                                },
                                onHorizontalDragUpdate: (
                                  DragUpdateDetails details,
                                ) {
                                  _resizeAccumDx += details.delta.dx;
                                  final maxDur =
                                      math
                                          .max(1, widget.totalSteps - stepIndex)
                                          .toDouble();
                                  final firstThreshold = math.min(
                                    20.0,
                                    _resizeStepPx * 0.45,
                                  );
                                  final double deltaSteps;
                                  if (_resizeAccumDx.abs() < firstThreshold) {
                                    deltaSteps = 0.0;
                                  } else {
                                    final extraCols =
                                        ((_resizeAccumDx.abs() -
                                                    firstThreshold) /
                                                _resizeStepPx)
                                            .floorToDouble();
                                    deltaSteps =
                                        _resizeAccumDx.sign * (1.0 + extraCols);
                                  }
                                  final nextDur = (_resizeStartDur + deltaSteps)
                                      .clamp(1.0, maxDur);
                                  if ((nextDur - _lastDispatchedDur).abs() >=
                                      0.5) {
                                    _lastDispatchedDur = nextDur;
                                    setState(() => _previewResizeDur = nextDur);
                                    _emitResizePreview(
                                      nextDur,
                                      isPendingCommit: false,
                                    );
                                  }
                                },
                                onHorizontalDragEnd: (_) {
                                  _resizeAccumDx = 0.0;
                                  final committed = _lastDispatchedDur;
                                  final changed =
                                      (committed - _resizeStartDur).abs() >=
                                      0.25;
                                  if (changed && hasOverlay) {
                                    _emitResizePreview(
                                      committed,
                                      isPendingCommit: true,
                                    );
                                  } else {
                                    widget.onDragPreviewChanged?.call(null);
                                  }
                                  setState(() {
                                    _isResizeDragging = false;
                                    _previewResizeDur = null;
                                  });
                                  if (changed) {
                                    onResizeDuration?.call(committed);
                                  }
                                },
                                onHorizontalDragCancel: () {
                                  _resizeAccumDx = 0.0;
                                  setState(() {
                                    _isResizeDragging = false;
                                    _previewResizeDur = null;
                                  });
                                  widget.onDragPreviewChanged?.call(null);
                                },
                                child: Container(
                                  width: isUltraNarrowNote ? 6.0 : 18.0,
                                  alignment: Alignment.centerRight,
                                  child: Container(
                                    key: Key(
                                      'piano_roll_duration_resize_bar_${stepIndex}_$pitchName',
                                    ),
                                    width: isUltraNarrowNote ? 2.0 : 9.0,
                                    height: double.infinity,
                                    decoration: BoxDecoration(
                                      color: Colors.white.withValues(
                                        alpha: 0.32,
                                      ),
                                      borderRadius: const BorderRadius.only(
                                        topRight: Radius.circular(4.0),
                                        bottomRight: Radius.circular(4.0),
                                      ),
                                      border: Border(
                                        left: BorderSide(
                                          color:
                                              isLight
                                                  ? const Color(
                                                    0xFF0F172A,
                                                  ).withValues(alpha: 0.45)
                                                  : AppConstants
                                                      .workbenchBackground
                                                      .withValues(alpha: 0.55),
                                          width: 0.8,
                                        ),
                                      ),
                                    ),
                                    alignment: Alignment.center,
                                    child: Container(
                                      width: 2.0,
                                      height: 10.0,
                                      decoration: BoxDecoration(
                                        color: Colors.white.withValues(
                                          alpha: 0.92,
                                        ),
                                        borderRadius: BorderRadius.circular(
                                          1.0,
                                        ),
                                      ),
                                    ),
                                  ),
                                ),
                              ),
                            ),
                          ),
                        ],
                      );
                    },
                  ),
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}

/// Lightweight RepaintBoundary-isolated playhead line painter for the Piano Roll.
///
/// Repaints only a single crisp vertical line on [repaint] ticks without
/// rebuilding any note or pitch-row widgets.
class PianoRollSmoothPlayheadPainter extends CustomPainter {
  const PianoRollSmoothPlayheadPainter({
    required this.resolveNormalizedProgress,
    required this.color,
    super.repaint,
  });

  final double? Function() resolveNormalizedProgress;
  final Color color;

  static const double _strokeWidth = 1.5;

  @override
  void paint(Canvas canvas, Size size) {
    final progress = resolveNormalizedProgress();
    if (progress == null ||
        !progress.isFinite ||
        progress < 0.0 ||
        progress > 1.0) {
      return;
    }
    final x = (progress * size.width).clamp(0.0, size.width);
    final paint =
        Paint()
          ..color = color
          ..strokeWidth = _strokeWidth
          ..isAntiAlias = false;
    canvas.drawLine(Offset(x, 0.0), Offset(x, size.height), paint);
  }

  @override
  bool shouldRepaint(covariant PianoRollSmoothPlayheadPainter oldDelegate) =>
      oldDelegate.color != color ||
      oldDelegate.resolveNormalizedProgress != resolveNormalizedProgress;
}
