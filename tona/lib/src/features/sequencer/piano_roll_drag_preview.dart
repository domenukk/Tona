import 'dart:math' as math;

import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:flutter/material.dart';

import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../preferences/theme_manager.dart';

/// Active drag interaction kind inside [PianoRollTouchStudio].
enum PianoRollNoteDragKind {
  move,
  resize,
  draw;

  /// Whether this drag anchors start pitch/step and previews [PianoRollNoteDragPreview.previewDurationSteps].
  bool get isDurationScoped => this == resize || this == draw;
}

/// Secondary selected note offset moved alongside the primary dragged note.
@immutable
class PianoRollDragPeerNote {
  const PianoRollDragPeerNote({
    required this.stepIndex,
    required this.midi,
    required this.pitchName,
    required this.spanSteps,
    required this.velocity,
    required this.isChordNote,
  });

  final int stepIndex;
  final int midi;
  final String pitchName;
  final int spanSteps;
  final double velocity;
  final bool isChordNote;
}

/// Live preview snapshot for a Piano Roll note move, diagonal drag, micro-nudge,
/// or right-edge duration resize.
@immutable
class PianoRollNoteDragPreview {
  const PianoRollNoteDragPreview({
    required this.kind,
    required this.seqIndex,
    required this.sourceStepIndex,
    required this.sourceMidi,
    required this.sourcePitchName,
    required this.sourceSpanSteps,
    required this.deltaSteps,
    required this.deltaSemitones,
    required this.previewDurationSteps,
    required this.velocity,
    required this.isChordNote,
    this.previewNudgeBeats,
    this.isPendingCommit = false,
    this.sourceLensSignature = '',
    this.groupPeers = const <PianoRollDragPeerNote>[],
  });

  final PianoRollNoteDragKind kind;
  final int seqIndex;
  final int sourceStepIndex;
  final int sourceMidi;
  final String sourcePitchName;
  final int sourceSpanSteps;
  final int deltaSteps;
  final int deltaSemitones;
  final double previewDurationSteps;
  final double velocity;
  final bool isChordNote;
  final double? previewNudgeBeats;
  final bool isPendingCommit;
  final String sourceLensSignature;
  final List<PianoRollDragPeerNote> groupPeers;

  PianoRollNoteDragPreview copyWith({
    bool? isPendingCommit,
    String? sourceLensSignature,
    List<PianoRollDragPeerNote>? groupPeers,
  }) => PianoRollNoteDragPreview(
    kind: kind,
    seqIndex: seqIndex,
    sourceStepIndex: sourceStepIndex,
    sourceMidi: sourceMidi,
    sourcePitchName: sourcePitchName,
    sourceSpanSteps: sourceSpanSteps,
    deltaSteps: deltaSteps,
    deltaSemitones: deltaSemitones,
    previewDurationSteps: previewDurationSteps,
    velocity: velocity,
    isChordNote: isChordNote,
    previewNudgeBeats: previewNudgeBeats,
    isPendingCommit: isPendingCommit ?? this.isPendingCommit,
    sourceLensSignature: sourceLensSignature ?? this.sourceLensSignature,
    groupPeers: groupPeers ?? this.groupPeers,
  );

  bool matchesSourceNote(int seqIdx, int stepIdx, int midi) {
    if (seqIdx != seqIndex) return false;
    if (stepIdx == sourceStepIndex && midi == sourceMidi) return true;
    for (final peer in groupPeers) {
      if (peer.stepIndex == stepIdx && peer.midi == midi) return true;
    }
    return false;
  }
}

/// Instant local visual override while a tapped Piano Roll note awaits async
/// Rust/WASM lens confirmation.
@immutable
class OptimisticPianoRollNoteOverride {
  const OptimisticPianoRollNoteOverride({
    required this.seqIndex,
    required this.stepIndex,
    required this.midi,
    required this.pitchName,
    required this.isActive,
    required this.velocity,
    required this.durationSteps,
    required this.sourceLensSignature,
  });

  final int seqIndex;
  final int stepIndex;
  final int midi;
  final String pitchName;
  final bool isActive;
  final double velocity;
  final double durationSteps;
  final String sourceLensSignature;
}

const double _kNoteHorizontalInsetPx = 1.5;
const double _kHudHeightPx = 18.0;
const double _kHudGapPx = 4.0;
const List<String> _kGhostPitchNames = <String>[
  'C',
  'C#',
  'D',
  'D#',
  'E',
  'F',
  'F#',
  'G',
  'G#',
  'A',
  'A#',
  'B',
];

String formatMidiPitchLabel(int midi) {
  final clamped = midi.clamp(0, 127);
  final name = _kGhostPitchNames[clamped % 12];
  final octave = (clamped ~/ 12) - 1;
  return '$name$octave';
}

const double _kSixteenthsPerBeat = 4.0;
const double _kSixteenthsPerBar = 16.0;
const double _kDurationTolerance = 0.02;

/// Returns `true` when [steps] is a sequential progression where every cell
/// carries an explicit musical duration in 16th-note units (`:1beat` = `4`,
/// `:2beats` = `8`, `:1bar` = `16`, `:2bars` = `32`), so each array element
/// owns a single visual column without overlapping subsequent columns.
bool isSequentialExplicitDurationGrid(List<PianoRollStep> steps) {
  if (steps.length < 2) return false;
  int activeExplicitCount = 0;
  for (final step in steps) {
    if (step.isTie) continue;
    final dur = step.durationSteps;
    if (!dur.isFinite || dur < _kSixteenthsPerBeat - _kDurationTolerance) {
      return false;
    }
    if (!step.isRest) activeExplicitCount++;
  }
  return activeExplicitCount >= 1;
}

/// Cumulative musical beat offset of [stepIndex] in an explicit-duration grid.
double explicitGridStepStartBeats(List<PianoRollStep> steps, int stepIndex) {
  double beats = 0.0;
  final limit = stepIndex.clamp(0, steps.length);
  for (int i = 0; i < limit; i++) {
    final dur = steps[i].durationSteps;
    beats +=
        (dur.isFinite && dur > 0.0 ? dur : _kSixteenthsPerBeat) /
        _kSixteenthsPerBeat;
  }
  return beats;
}

/// Total musical length in beats of an explicit-duration grid.
double explicitGridTotalBeats(List<PianoRollStep> steps) =>
    explicitGridStepStartBeats(steps, steps.length);

/// Formats a 16th-note duration (e.g. `32.0`, `16.0`, `8.0`, `4.0`) as a concise
/// musical label (`2bars`, `1bar`, `2beats`, `1beat`) for explicit-duration grids.
String formatExplicitMusicalDurationBadge(double durationSteps) {
  if (durationSteps >= _kSixteenthsPerBar - _kDurationTolerance) {
    final bars = durationSteps / _kSixteenthsPerBar;
    final rounded = bars.round();
    if ((bars - rounded).abs() < _kDurationTolerance) {
      return rounded == 1 ? '1bar' : '${rounded}bars';
    }
  }
  if (durationSteps >= _kSixteenthsPerBeat - _kDurationTolerance) {
    final beats = durationSteps / _kSixteenthsPerBeat;
    final rounded = beats.round();
    if ((beats - rounded).abs() < _kDurationTolerance) {
      return rounded == 1 ? '1beat' : '${rounded}beats';
    }
  }
  return ':${durationSteps.toStringAsFixed(durationSteps.truncateToDouble() == durationSteps ? 0 : 1)}';
}

/// Top-level non-interactive overlay rendering live 60-FPS note move/resize
/// ghosts and brush stroke previews above all Piano Roll rows and columns.
class PianoRollDragGhostOverlay extends StatelessWidget {
  const PianoRollDragGhostOverlay({
    required this.previewNotifier,
    required this.seq,
    required this.rowPitches,
    required this.rowHeight,
    required this.totalSteps,
    required this.studioTheme,
    this.verticalScrollController,
    this.pendingBrushCells =
        const <({int seqIndex, int stepIndex, PianoRollPitch pitch})>[],
    super.key,
  });

  final ValueListenable<PianoRollNoteDragPreview?> previewNotifier;
  final MelodicSequenceLens seq;
  final List<PianoRollPitch> rowPitches;
  final double rowHeight;
  final int totalSteps;
  final StudioThemeData studioTheme;
  final ScrollController? verticalScrollController;
  final List<({int seqIndex, int stepIndex, PianoRollPitch pitch})>
  pendingBrushCells;

  int _rowIndexForMidi(int targetMidi) {
    if (rowPitches.isEmpty) return -1;
    for (int i = 0; i < rowPitches.length; i++) {
      if (rowPitches[i].midi == targetMidi) return i;
    }
    int bestIdx = 0;
    int bestDist = (rowPitches[0].midi - targetMidi).abs();
    for (int i = 1; i < rowPitches.length; i++) {
      final dist = (rowPitches[i].midi - targetMidi).abs();
      if (dist < bestDist) {
        bestDist = dist;
        bestIdx = i;
      }
    }
    return bestIdx;
  }

  double _verticalInset(double h) => h < 16.0 ? 0.5 : (h < 20.0 ? 1.0 : 1.5);

  @override
  Widget build(BuildContext context) {
    final List<Listenable> listenables = <Listenable>[
      previewNotifier,
      if (verticalScrollController != null) verticalScrollController!,
    ];
    return IgnorePointer(
      child: RepaintBoundary(
        child: LayoutBuilder(
          builder: (BuildContext context, BoxConstraints box) {
            final gridW = box.maxWidth;
            final gridH = box.maxHeight;
            if (!gridW.isFinite || gridW <= 0.0 || totalSteps <= 0) {
              return const SizedBox.shrink();
            }
            final stepW = gridW / totalSteps;
            final vPad = _verticalInset(rowHeight);
            final isLight =
                studioTheme.mode == StudioThemeMode.abletonLight ||
                studioTheme.background.computeLuminance() > 0.45;
            return ListenableBuilder(
              listenable: Listenable.merge(listenables),
              builder: (BuildContext context, _) {
                final preview = previewNotifier.value;
                final activeBrush = pendingBrushCells
                    .where((c) => c.seqIndex == seq.sequenceIndex)
                    .toList(growable: false);
                if ((preview == null ||
                        preview.seqIndex != seq.sequenceIndex) &&
                    activeBrush.isEmpty) {
                  return const SizedBox.shrink();
                }
                final scrollY =
                    (verticalScrollController != null &&
                            verticalScrollController!.hasClients)
                        ? verticalScrollController!.offset
                        : 0.0;
                final children = <Widget>[];

                // Live brush stroke preview blocks while dragging in Brush mode.
                for (final cell in activeBrush) {
                  final rowIdx = _rowIndexForMidi(cell.pitch.midi);
                  if (rowIdx < 0) continue;
                  final top = rowIdx * rowHeight - scrollY + vPad;
                  if (top + rowHeight < 0 || top > gridH) continue;
                  children.add(
                    Positioned(
                      left: cell.stepIndex * stepW + _kNoteHorizontalInsetPx,
                      top: top,
                      width: math.max(4.0, stepW - _kNoteHorizontalInsetPx * 2),
                      height: math.max(4.0, rowHeight - vPad * 2),
                      child: Container(
                        decoration: BoxDecoration(
                          color: AppConstants.accentCyan.withValues(
                            alpha: 0.78,
                          ),
                          borderRadius: BorderRadius.circular(5.0),
                          border: Border.all(
                            color: Colors.white.withValues(alpha: 0.85),
                            width: 0.8,
                          ),
                        ),
                      ),
                    ),
                  );
                }

                if (preview != null && preview.seqIndex == seq.sequenceIndex) {
                  final isDurationDrag = preview.kind.isDurationScoped;
                  final targetStep =
                      isDurationDrag
                          ? preview.sourceStepIndex
                          : (preview.sourceStepIndex + preview.deltaSteps)
                              .clamp(0, totalSteps - 1);
                  final targetMidi =
                      isDurationDrag
                          ? preview.sourceMidi
                          : (preview.sourceMidi + preview.deltaSemitones).clamp(
                            0,
                            127,
                          );
                  final targetRowIdx = _rowIndexForMidi(targetMidi);
                  final durSteps =
                      isDurationDrag
                          ? preview.previewDurationSteps.clamp(
                            1.0,
                            (totalSteps - targetStep).toDouble(),
                          )
                          : preview.sourceSpanSteps.toDouble().clamp(
                            1.0,
                            (totalSteps - targetStep).toDouble(),
                          );
                  final nudgeShiftPx =
                      preview.previewNudgeBeats != null
                          ? (preview.previewNudgeBeats! * stepW * 1.6).clamp(
                            -14.0,
                            14.0,
                          )
                          : 0.0;
                  final primaryLeft =
                      targetStep * stepW +
                      nudgeShiftPx +
                      _kNoteHorizontalInsetPx;
                  final primaryWidth = math.max(
                    8.0,
                    durSteps * stepW - _kNoteHorizontalInsetPx * 2,
                  );
                  final primaryTop = targetRowIdx * rowHeight - scrollY + vPad;
                  final primaryHeight = math.max(4.0, rowHeight - vPad * 2);

                  // Subtle target column + row alignment guides.
                  children.add(
                    Positioned(
                      left: targetStep * stepW,
                      top: 0.0,
                      width: durSteps * stepW,
                      height: gridH,
                      child: ColoredBox(
                        color: (isLight
                                ? const Color(0xFF0369A1)
                                : AppConstants.accentCyan)
                            .withValues(alpha: isLight ? 0.07 : 0.06),
                      ),
                    ),
                  );
                  if (targetRowIdx >= 0 &&
                      primaryTop + primaryHeight >= 0 &&
                      primaryTop <= gridH) {
                    children.add(
                      Positioned(
                        left: 0.0,
                        top: targetRowIdx * rowHeight - scrollY,
                        width: gridW,
                        height: rowHeight,
                        child: ColoredBox(
                          color: (isLight
                                  ? const Color(0xFF0F766E)
                                  : Colors.white)
                              .withValues(alpha: isLight ? 0.06 : 0.04),
                        ),
                      ),
                    );
                  }

                  // Secondary selected group peer ghosts.
                  for (final peer in preview.groupPeers) {
                    if (peer.stepIndex == preview.sourceStepIndex &&
                        peer.midi == preview.sourceMidi) {
                      continue;
                    }
                    final peerStep =
                        preview.kind == PianoRollNoteDragKind.resize
                            ? peer.stepIndex
                            : (peer.stepIndex + preview.deltaSteps).clamp(
                              0,
                              totalSteps - 1,
                            );
                    final peerMidi =
                        preview.kind == PianoRollNoteDragKind.resize
                            ? peer.midi
                            : (peer.midi + preview.deltaSemitones).clamp(
                              0,
                              127,
                            );
                    final peerRow = _rowIndexForMidi(peerMidi);
                    if (peerRow < 0) continue;
                    final peerDur =
                        preview.kind == PianoRollNoteDragKind.resize
                            ? (peer.spanSteps +
                                    (preview.previewDurationSteps -
                                        preview.sourceSpanSteps))
                                .clamp(1.0, (totalSteps - peerStep).toDouble())
                            : peer.spanSteps.toDouble().clamp(
                              1.0,
                              (totalSteps - peerStep).toDouble(),
                            );
                    final peerTop = peerRow * rowHeight - scrollY + vPad;
                    if (peerTop + primaryHeight < 0 || peerTop > gridH) {
                      continue;
                    }
                    final peerColor =
                        peer.isChordNote
                            ? AppConstants.accentCyan
                            : (peer.velocity >= 0.90
                                ? AppConstants.accentAmber
                                : const Color(0xFFEAB308));
                    children.add(
                      Positioned(
                        left: peerStep * stepW + _kNoteHorizontalInsetPx,
                        top: peerTop,
                        width: math.max(
                          8.0,
                          peerDur * stepW - _kNoteHorizontalInsetPx * 2,
                        ),
                        height: primaryHeight,
                        child: Container(
                          decoration: BoxDecoration(
                            color: peerColor.withValues(alpha: 0.78),
                            borderRadius: BorderRadius.circular(5.0),
                            border: Border.all(
                              color: Colors.white.withValues(alpha: 0.85),
                              width: 0.8,
                            ),
                          ),
                        ),
                      ),
                    );
                  }

                  // Primary live ghost note pill.
                  final Color baseColor =
                      preview.isChordNote
                          ? AppConstants.accentCyan
                          : (preview.velocity >= 0.90
                              ? AppConstants.accentAmber
                              : const Color(0xFFEAB308));
                  final targetPitchLabel = formatMidiPitchLabel(targetMidi);
                  final durLabel =
                      durSteps == durSteps.truncateToDouble()
                          ? '${durSteps.toInt()}'
                          : durSteps.toStringAsFixed(1);
                  final String hudText;
                  if (preview.kind.isDurationScoped) {
                    hudText =
                        '$targetPitchLabel · :$durLabel ${durSteps == 1.0 ? 'step' : 'steps'}';
                  } else if (preview.previewNudgeBeats != null) {
                    final pct = (preview.previewNudgeBeats! * 100).round();
                    hudText = '$targetPitchLabel · ${pct >= 0 ? '+' : ''}$pct%';
                  } else if (preview.deltaSemitones != 0 &&
                      preview.deltaSteps != 0) {
                    final semiSign = preview.deltaSemitones > 0 ? '+' : '';
                    final stepSign = preview.deltaSteps > 0 ? '+' : '';
                    hudText =
                        '${preview.sourcePitchName} → $targetPitchLabel ($semiSign${preview.deltaSemitones}st, $stepSign${preview.deltaSteps})';
                  } else if (preview.deltaSemitones != 0) {
                    final semiSign = preview.deltaSemitones > 0 ? '+' : '';
                    hudText =
                        '${preview.sourcePitchName} → $targetPitchLabel ($semiSign${preview.deltaSemitones}st)';
                  } else if (preview.deltaSteps != 0) {
                    final stepSign = preview.deltaSteps > 0 ? '+' : '';
                    hudText =
                        '$targetPitchLabel · step ${targetStep + 1} ($stepSign${preview.deltaSteps})';
                  } else {
                    hudText = targetPitchLabel;
                  }

                  children.add(
                    Positioned(
                      key: const Key('piano_roll_live_drag_ghost_note'),
                      left: primaryLeft,
                      top: primaryTop,
                      width: primaryWidth,
                      height: primaryHeight,
                      child: Container(
                        decoration: BoxDecoration(
                          color: baseColor.withValues(alpha: 0.95),
                          borderRadius: BorderRadius.circular(5.0),
                          border: Border.all(color: Colors.white, width: 0.8),
                          boxShadow: <BoxShadow>[
                            BoxShadow(
                              color: baseColor.withValues(alpha: 0.55),
                              blurRadius: 10.0,
                              spreadRadius: 1.0,
                            ),
                          ],
                        ),
                        child: Row(
                          children: <Widget>[
                            const SizedBox(width: 6.0),
                            Expanded(
                              child: Text(
                                preview.kind.isDurationScoped
                                    ? '$targetPitchLabel  :$durLabel'
                                    : targetPitchLabel,
                                maxLines: 1,
                                overflow: TextOverflow.clip,
                                style: const TextStyle(
                                  fontFamily: AppConstants.monoFontFamily,
                                  fontSize: 10.0,
                                  height: 1.0,
                                  fontWeight: FontWeight.w700,
                                  color: Color(0xFF0F172A),
                                  fontFeatures: <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                ),
                              ),
                            ),
                            Container(
                              width: 8.0,
                              height: double.infinity,
                              decoration: BoxDecoration(
                                color: Colors.white.withValues(alpha: 0.45),
                                borderRadius: const BorderRadius.only(
                                  topRight: Radius.circular(4.0),
                                  bottomRight: Radius.circular(4.0),
                                ),
                              ),
                              alignment: Alignment.center,
                              child: Container(
                                width: 2.0,
                                height: math.max(6.0, primaryHeight * 0.5),
                                decoration: BoxDecoration(
                                  color: Colors.white,
                                  borderRadius: BorderRadius.circular(1.0),
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  );

                  // Floating HUD badge above (or below if near top edge).
                  if (!preview.isPendingCommit) {
                    final preferAbove =
                        primaryTop >= _kHudHeightPx + _kHudGapPx + 2.0;
                    final hudTop =
                        preferAbove
                            ? primaryTop - _kHudHeightPx - _kHudGapPx
                            : math.min(
                              gridH - _kHudHeightPx - 2.0,
                              primaryTop + primaryHeight + _kHudGapPx,
                            );
                    final double hudLeft =
                        primaryLeft
                            .clamp(4.0, math.max(4.0, gridW - 150.0))
                            .toDouble();
                    final double hudTopClamped =
                        hudTop
                            .clamp(2.0, math.max(2.0, gridH - 20.0))
                            .toDouble();
                    children.add(
                      Positioned(
                        key: const Key('piano_roll_live_drag_hud'),
                        left: hudLeft,
                        top: hudTopClamped,
                        child: Container(
                          height: _kHudHeightPx,
                          padding: const EdgeInsets.symmetric(horizontal: 6.0),
                          alignment: Alignment.center,
                          decoration: BoxDecoration(
                            color:
                                isLight
                                    ? studioTheme.card.withValues(alpha: 0.96)
                                    : const Color(
                                      0xFF0F172A,
                                    ).withValues(alpha: 0.94),
                            borderRadius: BorderRadius.circular(5.0),
                            border: Border.all(
                              color: baseColor.withValues(alpha: 0.85),
                              width: 0.8,
                            ),
                          ),
                          child: Text(
                            hudText,
                            maxLines: 1,
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              height: 1.0,
                              fontWeight: FontWeight.w700,
                              color: studioTheme.primaryText,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                            ),
                          ),
                        ),
                      ),
                    );
                  }
                }

                return Stack(clipBehavior: Clip.hardEdge, children: children);
              },
            );
          },
        ),
      ),
    );
  }
}
