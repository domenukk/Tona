import 'dart:math' as math;

import 'package:flutter/foundation.dart'
    show ValueListenable, listEquals, visibleForTesting;
import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/protocol/studio_protocol.g.dart';
import '../../core/view_models/arranger_view_model.dart';
import '../arranger/in_place_arrangement_mixer.dart';
import '../preferences/theme_manager.dart';
import '../visualizers_and_collab/inline_element_comment_popover.dart';
import 'timeline_comp_and_warp_extension.dart';
import 'timeline_ruler_and_markers.dart';

part 'arrangement_clip_painters_handles_part.dart';
part 'arrangement_clip_painters_header_part.dart';
part 'arrangement_clip_painters_tempo_part.dart';
part 'arrangement_clip_painters_warp_part.dart';
part 'arrangement_clip_painters_waveform_part.dart';

typedef ArrangementClipWidget = InteractiveArrangementClipCard;

/// Width of the left / right trim (length) handles at the clip edges.
const double kClipTrimHandleWidth = 14.0;

/// Largest fraction of a narrow clip's width a single trim handle may cover.
const double _kClipTrimHandleMaxWidthFraction = 0.25;

/// dB of clip gain per logical pixel of vertical body drag.
const double _kClipGainDbPerPixel = 0.25;

String _stripLeadingTrackDigits(String raw) {
  int i = 0;
  while (i < raw.length) {
    final cu = raw.codeUnitAt(i);
    if ((cu >= 0x30 && cu <= 0x39) || cu == 0x5F) {
      i++;
    } else {
      break;
    }
  }
  return i > 0 && i < raw.length ? raw.substring(i) : raw;
}

bool _hasNonFlatClipAutomation(List<Offset> pts) {
  if (pts.length < 2) return false;
  if (pts.length > 2) return true;
  return (pts[0].dy - pts[1].dy).abs() >= 1e-4;
}

/// Projects a melodic `.vs` clip's `NoteEntry` list and sequence metadata from `controller.lens.melodicSequences`.
({
  int seqIndex,
  double stepDurationBeats,
  int origStepCount,
  List<NoteEntry> notes,
})?
resolveMelodicClipSequenceProjection(
  TonaStudioController controller,
  ArrangementClipBlock clip,
) {
  if (clip.isAudioClip) return null;
  final trackLower = clip.trackId.toLowerCase();
  final strippedLower = _stripLeadingTrackDigits(trackLower);
  final matchedInst =
      controller.lens.instruments
          .where(
            (i) =>
                i.instrumentId.toLowerCase() == trackLower ||
                i.instrumentId.toLowerCase() == strippedLower,
          )
          .firstOrNull;
  final isMelodicTrack =
      ClipTrackModuleClass.fromModuleType(matchedInst?.moduleType) ==
      ClipTrackModuleClass.melodicOrPlugin;
  final candidates = controller.lens.melodicSequences
      .where(
        (s) =>
            s.instrumentId.toLowerCase() == trackLower ||
            s.instrumentId.toLowerCase() == strippedLower,
      )
      .toList(growable: false);
  if (candidates.isEmpty || (!isMelodicTrack && matchedInst != null)) {
    return null;
  }
  final clipIdLower = clip.clipId.toLowerCase();
  final labelLower = clip.label.toLowerCase();
  final activeSecClean =
      controller.lens.sections
          .where(
            (sec) =>
                clip.startBeat >= sec.startBeat - 1e-4 &&
                clip.startBeat < sec.startBeat + sec.durationBeats - 1e-4,
          )
          .firstOrNull
          ?.name
          .replaceFirst('#', '')
          .trim()
          .toLowerCase();
  MelodicSequenceLens matchedSeq = candidates.first;
  for (final cand in candidates) {
    final secClean =
        cand.sectionName.replaceFirst('#', '').trim().toLowerCase();
    if (secClean.isEmpty || secClean == 'global') continue;
    if (labelLower.contains('#$secClean') ||
        clipIdLower.endsWith('_$secClean') ||
        activeSecClean == secClean) {
      matchedSeq = cand;
      break;
    }
  }
  final stepDur =
      matchedSeq.stepDurationBeats > 0.0 ? matchedSeq.stepDurationBeats : 0.25;
  int nid = 1;
  final synthNotes = <NoteEntry>[];
  for (int sIdx = 0; sIdx < matchedSeq.steps.length; sIdx++) {
    final st = matchedSeq.steps[sIdx];
    if (st.isRest || st.isTie) continue;
    int tieSpan = 0;
    if ((st.durationSteps - 1.0).abs() < 1e-3) {
      int scan = sIdx + 1;
      while (scan < matchedSeq.steps.length && matchedSeq.steps[scan].isTie) {
        tieSpan++;
        scan++;
      }
    }
    for (final p in st.pitches) {
      final baseDurSteps = p.durationSteps ?? st.durationSteps;
      final effectiveDurSteps =
          (baseDurSteps - 1.0).abs() < 1e-3
              ? (baseDurSteps + tieSpan)
              : baseDurSteps;
      final velNorm = p.velocity ?? st.velocity;
      final nudge = p.nudgeBeats ?? st.nudgeBeats;
      synthNotes.add(
        NoteEntry(
          id: NoteId(nid++),
          pitch: p.midi,
          start: Beat(math.max(0.0, st.stepIndex * stepDur + nudge)),
          duration: Beat(math.max(0.0625, effectiveDurSteps * stepDur)),
          velocity: (velNorm * 127.0).round().clamp(1, 127),
        ),
      );
    }
  }
  return (
    seqIndex: matchedSeq.sequenceIndex,
    stepDurationBeats: stepDur,
    origStepCount: matchedSeq.steps.length,
    notes: synthNotes,
  );
}

/// Interactive arrangement clip card with left/right edge trim handles,
/// internal waveform slip-editing, clip duplication, double-tap splitting,
/// and draggable automation breakpoint nodes (`Phase 2`).
class InteractiveArrangementClipCard extends StatefulWidget {
  const InteractiveArrangementClipCard({
    required this.controller,
    required this.strip,
    required this.clip,
    required this.timelineTotalWidth,
    required this.totalTimelineBeats,
    required this.trackRowHeight,
    this.visibleWidth,
    super.key,
  });

  final TonaStudioController controller;
  final ArrangementTrackStrip strip;
  final ArrangementClipBlock clip;
  final double timelineTotalWidth;
  final double totalTimelineBeats;

  /// Height of one track row of the timeline, used to map a vertical drag to a target track.
  final double trackRowHeight;
  final double? visibleWidth;

  static TextStyle _hdrStyle(
    Color color, {
    double letterSpacing = 0.0,
    TextDecoration decoration = TextDecoration.none,
  }) => TextStyle(
    fontFamily: AppConstants.monoFontFamily,
    fontSize: 10.0,
    height: 1.15,
    fontWeight: FontWeight.w700,
    fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
    letterSpacing: letterSpacing,
    color: color,
    decoration: decoration,
  );

  static BoxDecoration _pillDeco(
    Color fill, [
    Color border = Colors.transparent,
  ]) => BoxDecoration(
    color: fill,
    borderRadius: BorderRadius.circular(5.0),
    border: Border.all(color: border, width: 0.8),
  );

  /// Counter of lens/clip projection cache misses for 60-FPS zero-churn verification (`M41.8b`).
  @visibleForTesting
  static int debugContentProjectionComputeCount = 0;

  @visibleForTesting
  static void resetDebugCounters() {
    debugContentProjectionComputeCount = 0;
    ArrangementClipWaveformAndCurvePainter.resetDebugPaintCounts();
    ArrangementClipPlayheadOverlayPainter.resetDebugPaintCounts();
  }

  @visibleForTesting
  static List<NoteEntry>? debugCachedSynthNotesFor(BuildContext context) =>
      context
          .findAncestorStateOfType<_InteractiveArrangementClipCardState>()
          ?._cachedContentProjection
          ?.synthNotes;

  @visibleForTesting
  static List<double>? debugCachedDrumStepsFor(BuildContext context) =>
      context
          .findAncestorStateOfType<_InteractiveArrangementClipCardState>()
          ?._cachedContentProjection
          ?.drumSteps;

  @visibleForTesting
  static String? debugCachedTrackModuleTypeFor(BuildContext context) =>
      context
          .findAncestorStateOfType<_InteractiveArrangementClipCardState>()
          ?._cachedContentProjection
          ?.trackModuleType;

  @visibleForTesting
  static ValueListenable<double?>? debugInClipPlayheadBeatFor(
    BuildContext context,
  ) =>
      context
          .findAncestorStateOfType<_InteractiveArrangementClipCardState>()
          ?._inClipPlayheadBeatNotifier;

  @override
  State<InteractiveArrangementClipCard> createState() =>
      _InteractiveArrangementClipCardState();
}

@immutable
class _CachedClipContentProjection {
  const _CachedClipContentProjection({
    required this.lensRef,
    required this.controllerRevision,
    required this.patternEditorSliceRef,
    required this.clipId,
    required this.trackId,
    required this.label,
    required this.isAudioClip,
    required this.startBeat,
    required this.durationBeats,
    required this.loopLengthBeats,
    required this.slipOffsetBeats,
    required this.explicitClipNotes,
    required this.trackModuleType,
    required this.drumSteps,
    required this.synthNotes,
    required this.overlayStepBlocks,
  });

  final TonaDocumentLens lensRef;
  final int controllerRevision;
  final PatternEditorSlice? patternEditorSliceRef;
  final String clipId;
  final String trackId;
  final String label;
  final bool isAudioClip;
  final double startBeat;
  final double durationBeats;
  final double loopLengthBeats;
  final double slipOffsetBeats;
  final List<NoteEntry>? explicitClipNotes;
  final String? trackModuleType;
  final List<double>? drumSteps;
  final List<NoteEntry>? synthNotes;
  final List<double> overlayStepBlocks;

  bool matches({
    required TonaDocumentLens lens,
    required int revision,
    required PatternEditorSlice? patternSlice,
    required ArrangementClipBlock clip,
  }) =>
      identical(lensRef, lens) &&
      controllerRevision == revision &&
      identical(patternEditorSliceRef, patternSlice) &&
      clipId == clip.clipId &&
      trackId == clip.trackId &&
      label == clip.label &&
      isAudioClip == clip.isAudioClip &&
      startBeat == clip.startBeat &&
      durationBeats == clip.durationBeats &&
      loopLengthBeats == clip.loopLengthBeats &&
      slipOffsetBeats == clip.slipOffsetBeats &&
      listEquals(explicitClipNotes, clip.notes);
}

class _InteractiveArrangementClipCardState
    extends State<InteractiveArrangementClipCard> {
  bool _isHovered = false;
  double? _dragFadeInBeats;
  double? _dragFadeOutBeats;
  double _dragFadeStartBeats = 0.0;
  double _dragFadeStartGlobalX = 0.0;
  double? _dragStretchOrigDurBeats;
  bool _isCtrlAltGainDrag = false;
  final ValueNotifier<double?> _inClipPlayheadBeatNotifier =
      ValueNotifier<double?>(null);
  _CachedClipContentProjection? _cachedContentProjection;

  TonaStudioController get controller => widget.controller;
  ArrangementTrackStrip get strip => widget.strip;
  ArrangementClipBlock get clip => widget.clip;
  ArrangementClipBlock get _displayClip =>
      (_dragFadeInBeats != null || _dragFadeOutBeats != null)
          ? clip.copyWith(
            fadeInBeats: _dragFadeInBeats ?? clip.fadeInBeats,
            fadeOutBeats: _dragFadeOutBeats ?? clip.fadeOutBeats,
          )
          : clip;
  double get timelineTotalWidth => widget.timelineTotalWidth;
  double get totalTimelineBeats => widget.totalTimelineBeats;
  double? get visibleWidth => widget.visibleWidth;

  @override
  void initState() {
    super.initState();
    _attachPlayheadListeners(widget.controller);
    _syncInClipPlayheadBeat();
  }

  @override
  void didUpdateWidget(covariant InteractiveArrangementClipCard oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      _detachPlayheadListeners(oldWidget.controller);
      _attachPlayheadListeners(widget.controller);
      _cachedContentProjection = null;
      _syncInClipPlayheadBeat();
    } else if (oldWidget.clip.startBeat != widget.clip.startBeat ||
        oldWidget.clip.lengthBeats != widget.clip.lengthBeats ||
        oldWidget.clip.isMuted != widget.clip.isMuted ||
        oldWidget.totalTimelineBeats != widget.totalTimelineBeats) {
      _syncInClipPlayheadBeat();
    }
  }

  @override
  void dispose() {
    _detachPlayheadListeners(widget.controller);
    _inClipPlayheadBeatNotifier.dispose();
    super.dispose();
  }

  void _attachPlayheadListeners(TonaStudioController target) {
    target.transport.playheadBeatNotifier.addListener(_syncInClipPlayheadBeat);
    target.telemetryNotifier.addListener(_syncInClipPlayheadBeat);
  }

  void _detachPlayheadListeners(TonaStudioController target) {
    target.transport.playheadBeatNotifier.removeListener(
      _syncInClipPlayheadBeat,
    );
    target.telemetryNotifier.removeListener(_syncInClipPlayheadBeat);
  }

  void _syncInClipPlayheadBeat() {
    final tele = controller.telemetryNotifier.value;
    final playing = controller.isPlaying || tele.isRunning;
    final notifierBeat = controller.transport.playheadBeatNotifier.value;
    final fallbackBeat =
        notifierBeat > 0.0 ? notifierBeat : controller.currentBeat;
    final rawBeat =
        playing && tele.currentBeat > 0.0 ? tele.currentBeat : fallbackBeat;
    final wrappedBeat =
        totalTimelineBeats > 0.0 ? (rawBeat % totalTimelineBeats) : rawBeat;
    final dc = _displayClip;
    final isInClip =
        !dc.isMuted &&
        dc.endBeat > dc.startBeat &&
        (playing || wrappedBeat > 0.0) &&
        wrappedBeat >= dc.startBeat &&
        wrappedBeat < dc.endBeat;
    _inClipPlayheadBeatNotifier.value = isInClip ? wrappedBeat : null;
  }

  _CachedClipContentProjection _resolveCachedContentProjection(
    ArrangementClipBlock displayClip,
  ) {
    final cached = _cachedContentProjection;
    final lens = controller.lens;
    final rev = controller.revision;
    final patternSlice = controller.store.patternEditorSlice;
    if (cached != null &&
        cached.matches(
          lens: lens,
          revision: rev,
          patternSlice: patternSlice,
          clip: displayClip,
        )) {
      return cached;
    }

    InteractiveArrangementClipCard.debugContentProjectionComputeCount++;
    final trackLower = displayClip.trackId.toLowerCase();
    final strippedLower = _stripLeadingTrackDigits(trackLower);
    final stripNameLower = _stripLeadingTrackDigits(strip.name.toLowerCase());
    final matchedInst =
        lens.instruments
            .where(
              (i) =>
                  i.instrumentId.toLowerCase() == trackLower ||
                  i.instrumentId.toLowerCase() == strippedLower ||
                  i.instrumentId.toLowerCase() == stripNameLower,
            )
            .firstOrNull;
    final trackModType = matchedInst?.moduleType;

    DrumPatternLens? matchedDrumPat;
    final drumCandidates = lens.drumPatterns
        .where(
          (d) =>
              d.instrumentId.toLowerCase() == trackLower ||
              d.instrumentId.toLowerCase() == strippedLower ||
              d.instrumentId.toLowerCase() == stripNameLower,
        )
        .toList(growable: false);
    if (drumCandidates.isNotEmpty) {
      matchedDrumPat = drumCandidates.first;
      final clipIdLower = displayClip.clipId.toLowerCase();
      final labelLower = displayClip.label.toLowerCase();
      final activeSecClean =
          lens.sections
              .where(
                (sec) =>
                    displayClip.startBeat >= sec.startBeat - 1e-4 &&
                    displayClip.startBeat <
                        sec.startBeat + sec.durationBeats - 1e-4,
              )
              .firstOrNull
              ?.name
              .replaceFirst('#', '')
              .trim()
              .toLowerCase();
      for (final cand in drumCandidates) {
        final secClean =
            cand.sectionName.replaceFirst('#', '').trim().toLowerCase();
        if (secClean.isEmpty || secClean == 'global') continue;
        if (labelLower.contains('#$secClean') ||
            clipIdLower.endsWith('_$secClean') ||
            activeSecClean == secClean) {
          matchedDrumPat = cand;
          break;
        }
      }
    }

    final List<double>? drumSteps =
        matchedDrumPat == null || matchedDrumPat.steps.isEmpty
            ? null
            : List<double>.unmodifiable(
              matchedDrumPat.steps.map(
                (c) =>
                    c.state != DrumStepState.off
                        ? c.velocity.clamp(0.18, 0.95)
                        : 0.0,
              ),
            );

    List<NoteEntry>? resolvedNotes = displayClip.notes;
    if (resolvedNotes != null && resolvedNotes.isNotEmpty) {
      resolvedNotes = List<NoteEntry>.unmodifiable(resolvedNotes);
    } else {
      final proj = resolveMelodicClipSequenceProjection(
        controller,
        displayClip,
      );
      resolvedNotes =
          proj != null && proj.notes.isNotEmpty
              ? List<NoteEntry>.unmodifiable(proj.notes)
              : null;
    }

    final probePainter = ArrangementClipWaveformAndCurvePainter(
      color: AppConstants.accentCyan,
      clip: displayClip,
      notes: resolvedNotes,
      trackModuleType: trackModType,
      drumPatternSteps: drumSteps,
      showAutomationOverlay: false,
    );
    final List<double> overlaySteps =
        probePainter.resolveRenderMode() ==
                ClipContentRenderMode.stepPatternBlocks
            ? List<double>.unmodifiable(probePainter.resolvedStepBlocks)
            : const <double>[];

    final next = _CachedClipContentProjection(
      lensRef: lens,
      controllerRevision: rev,
      patternEditorSliceRef: patternSlice,
      clipId: displayClip.clipId,
      trackId: displayClip.trackId,
      label: displayClip.label,
      isAudioClip: displayClip.isAudioClip,
      startBeat: displayClip.startBeat,
      durationBeats: displayClip.durationBeats,
      loopLengthBeats: displayClip.loopLengthBeats,
      slipOffsetBeats: displayClip.slipOffsetBeats,
      explicitClipNotes:
          displayClip.notes == null
              ? null
              : List<NoteEntry>.unmodifiable(displayClip.notes!),
      trackModuleType: trackModType,
      drumSteps: drumSteps,
      synthNotes: resolvedNotes,
      overlayStepBlocks: overlaySteps,
    );
    _cachedContentProjection = next;
    return next;
  }

  void _requestClipCardRepaint() {
    if (mounted) setState(() {});
  }

  StudioThemeData _resolveClipTheme(BuildContext context) =>
      StudioThemeScope.resolveEffective(
        context,
        fallbackPreset: controller.preferences.theme.themePreset,
        explicit: controller.themeManager.theme,
      );

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      controller,
      controller.store.patternEditorSliceNotifier,
      controller.themeManager,
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext context, _) {
      final studioTheme = _resolveClipTheme(context);
      final isLightMode =
          studioTheme.mode == StudioThemeMode.abletonLight ||
          studioTheme.background.computeLuminance() > 0.45;
      final safeTotalW = math.max(timelineTotalWidth, 64.0);
      final isSelected =
          controller.activeClipId == clip.clipId ||
          controller.selectedClipIds.contains(clip.clipId);
      final showInteractiveDetails = isSelected || _isHovered;
      final peerClipColor = resolveRemoteActiveEditColor(
        controller,
        elementKind: 'arrangement_clip',
        trackId: clip.trackId,
        clipId: clip.clipId,
        barBeat: clip.startBeat,
      );
      final isCompactMobile = MediaQuery.sizeOf(context).width < 600.0;
      final shouldPanTimelineOnBodyDrag =
          isCompactMobile && !isSelected && !_isSlipGesture;
      final effectiveClipColor = resolveEffectiveArrangementClipColor(
        controller,
        clip,
        strip.color,
      );
      final clipColors = ClipCardSurfaceColors.resolve(
        effectiveClipColor,
        isLightMode: isLightMode,
        isMuted: clip.isMuted,
        theme: studioTheme,
      );
      final displayClip = _displayClip;
      final cachedProjection = _resolveCachedContentProjection(displayClip);
      final resolvedPyramid = controller.resolveClipWaveformPyramid(
        displayClip,
      );

      return MouseRegion(
        onEnter: (_) {
          if (!_isHovered) setState(() => _isHovered = true);
        },
        onExit: (_) {
          if (_isHovered) setState(() => _isHovered = false);
        },
        child: Container(
          key: Key('arrangement_clip_${clip.clipId}'),
          decoration: BoxDecoration(
            gradient: LinearGradient(
              begin: Alignment.topCenter,
              end: Alignment.bottomCenter,
              colors: <Color>[clipColors.bodyTop, clipColors.bodyBottom],
            ),
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(
              color:
                  peerClipColor ??
                  (clip.isMuted
                      ? studioTheme.divider
                      : (isSelected
                          ? (isLightMode
                                  ? const Color(0xFF0369A1)
                                  : AppConstants.accentCyan)
                              .withValues(alpha: 0.92)
                          : clipColors.border)),
              width: isSelected ? 1.2 : 0.85,
            ),
          ),
          child: Listener(
            behavior: HitTestBehavior.translucent,
            onPointerDown:
                (PointerDownEvent event) =>
                    controller.arranger.recordPointerDown(
                      event.position.dx,
                      event.position.dy,
                      buttons: event.buttons,
                    ),
            child: LayoutBuilder(
              builder: (BuildContext context, BoxConstraints cardConstraints) {
                final headerH = isCompactMobile ? 20.0 : 18.0;
                final clipW = math.max(cardConstraints.maxWidth, 12.0);
                final clipH = math.max(
                  cardConstraints.maxHeight - headerH,
                  8.0,
                );
                return Stack(
                  clipBehavior: Clip.hardEdge,
                  children: <Widget>[
                    Positioned(
                      left: 0.0,
                      right: 0.0,
                      top: 0.0,
                      height: headerH,
                      child: _buildBorderlessClipHeaderBar(
                        safeTotalW,
                        isSelected: isSelected,
                        isCompactMobile: isCompactMobile,
                      ),
                    ),
                    Positioned(
                      left: 0.0,
                      right: 0.0,
                      top: headerH,
                      bottom: 0.0,
                      child: Stack(
                        clipBehavior: Clip.hardEdge,
                        children: <Widget>[
                          Positioned.fill(
                            child: MediaQuery(
                              data: MediaQuery.of(context).copyWith(
                                gestureSettings: const DeviceGestureSettings(
                                  touchSlop: 6.0,
                                ),
                              ),
                              child: GestureDetector(
                                key: Key('clip_slip_handle_${clip.clipId}'),
                                behavior: HitTestBehavior.opaque,
                                onSecondaryTapUp:
                                    (TapUpDetails details) =>
                                        _showArrangementClipContextMenu(
                                          context,
                                          details.globalPosition,
                                        ),
                                onTapUp:
                                    (TapUpDetails d) =>
                                        _onBodyTapUp(d, clipW, clipH),
                                onPanDown: _recordPanDownOrigin,
                                onPanStart: (DragStartDetails d) {
                                  final hw = HardwareKeyboard.instance;
                                  if ((hw.isControlPressed ||
                                          hw.isMetaPressed) &&
                                      hw.isAltPressed) {
                                    _isCtrlAltGainDrag = true;
                                    return;
                                  }
                                  _isCtrlAltGainDrag = false;
                                  if (shouldPanTimelineOnBodyDrag) return;
                                  if (_isSlipGesture) {
                                    _altDupState.active = false;
                                    _beginClipDrag(
                                      d,
                                      ClipDragGestureKind.slip,
                                      safeTotalW: safeTotalW,
                                    );
                                    return;
                                  }
                                  _startMoveOrAltDuplicate(
                                    d,
                                    safeTotalW,
                                    selectIfUnselected: false,
                                  );
                                },
                                onPanUpdate: (DragUpdateDetails d) {
                                  if (_isCtrlAltGainDrag) {
                                    controller
                                        .updateArrangementClipTensionAndGain(
                                          clip.clipId,
                                          deltaGainDb:
                                              -d.delta.dy *
                                              _kClipGainDbPerPixel,
                                          commit: false,
                                        );
                                    return;
                                  }
                                  if (shouldPanTimelineOnBodyDrag) {
                                    final ppb = controller.arranger.pxPerBeat;
                                    if (ppb > 0.0) {
                                      controller.arranger.scrollByBeats(
                                        -d.delta.dx / ppb,
                                        userInitiated: true,
                                      );
                                    }
                                    return;
                                  }
                                  _updateMoveSlipOrAltDuplicate(d, safeTotalW);
                                },
                                onPanEnd: (DragEndDetails d) {
                                  if (_isCtrlAltGainDrag) {
                                    _isCtrlAltGainDrag = false;
                                    controller
                                        .commitArrangementClipGainAndTension(
                                          clip.clipId,
                                        );
                                    return;
                                  }
                                  if (!shouldPanTimelineOnBodyDrag) {
                                    _endMoveSlipOrAltDuplicate(d);
                                  }
                                },
                                onPanCancel: () {
                                  if (_isCtrlAltGainDrag) {
                                    _isCtrlAltGainDrag = false;
                                    return;
                                  }
                                  if (!shouldPanTimelineOnBodyDrag) {
                                    _cancelMoveSlipOrAltDuplicate();
                                  }
                                },
                                child: RepaintBoundary(
                                  key: Key(
                                    'clip_waveform_repaint_boundary_${clip.clipId}',
                                  ),
                                  child: CustomPaint(
                                    key: Key(
                                      'clip_waveform_paint_${clip.clipId}',
                                    ),
                                    painter:
                                        ArrangementClipWaveformAndCurvePainter(
                                          color: clipColors.noteAccent,
                                          clip: displayClip,
                                          notes: cachedProjection.synthNotes,
                                          waveformPyramid: resolvedPyramid,
                                          pxPerBeat:
                                              controller.arranger.pxPerBeat,
                                          projectBpm: controller.transport.bpm,
                                          trackModuleType:
                                              cachedProjection.trackModuleType,
                                          drumPatternSteps:
                                              cachedProjection.drumSteps,
                                          showAutomationOverlay:
                                              controller
                                                  .automationLanesExpanded ||
                                              _hasNonFlatClipAutomation(
                                                displayClip.automationPoints,
                                              ),
                                          paintBreakpointDots: false,
                                          isLightMode: isLightMode,
                                          playheadBeat: -1.0,
                                          isPlaying: false,
                                        ),
                                  ),
                                ),
                              ),
                            ),
                          ),
                          Positioned.fill(
                            child: IgnorePointer(
                              child: RepaintBoundary(
                                key: Key(
                                  'clip_playhead_repaint_boundary_${clip.clipId}',
                                ),
                                child: CustomPaint(
                                  key: Key(
                                    'clip_playhead_overlay_${clip.clipId}',
                                  ),
                                  painter:
                                      ArrangementClipPlayheadOverlayPainter(
                                        inClipPlayheadBeat:
                                            _inClipPlayheadBeatNotifier,
                                        clip: displayClip,
                                        isLightMode: isLightMode,
                                        stepBlocks:
                                            cachedProjection.overlayStepBlocks,
                                      ),
                                ),
                              ),
                            ),
                          ),
                          if (clip.loopEnabled && clip.loopLengthBeats > 0.0)
                            _buildLoopHandle(
                              clipW,
                              safeTotalW,
                              isLightMode: isLightMode,
                            ),
                          ..._buildClipWarpMarkerOverlays(
                            clipW: clipW,
                            clipH: clipH,
                            isSelected: isSelected,
                            isLightMode: isLightMode,
                          ),
                          if ((controller.automationLanesExpanded ||
                                  _hasNonFlatClipAutomation(
                                    clip.automationPoints,
                                  )) &&
                              showInteractiveDetails &&
                              !shouldPanTimelineOnBodyDrag &&
                              !_isSlipGesture &&
                              controller.activeEditTool != 'warp' &&
                              clip.automationPoints.length >= 2)
                            for (
                              int segIdx = 0;
                              segIdx < clip.automationPoints.length - 1;
                              segIdx++
                            )
                              _buildCurveTensionMidpointHandle(
                                segIdx: segIdx,
                                p0: clip.automationPoints[segIdx],
                                p1: clip.automationPoints[segIdx + 1],
                                clipW: clipW,
                                clipH: clipH,
                                isLightMode: isLightMode,
                              ),
                          _buildTrimBracketHandle(
                            isLeft: true,
                            clipW: clipW,
                            safeTotalW: safeTotalW,
                            isSelected: isSelected,
                            isLightMode: isLightMode,
                          ),
                          _buildTrimBracketHandle(
                            isLeft: false,
                            clipW: clipW,
                            safeTotalW: safeTotalW,
                            isSelected: isSelected,
                            isLightMode: isLightMode,
                          ),
                          if ((controller.automationLanesExpanded ||
                                  _hasNonFlatClipAutomation(
                                    clip.automationPoints,
                                  )) &&
                              showInteractiveDetails &&
                              !shouldPanTimelineOnBodyDrag &&
                              !_isSlipGesture)
                            for (
                              int ptIdx = 0;
                              ptIdx < clip.automationPoints.length;
                              ptIdx++
                            )
                              _buildAutomationBreakpointHandle(
                                ptIdx: ptIdx,
                                point: clip.automationPoints[ptIdx],
                                clipW: clipW,
                                clipH: clipH,
                                safeTotalW: safeTotalW,
                                isLightMode: isLightMode,
                              ),
                        ],
                      ),
                    ),
                    _buildFadeCornerHandle(
                      isFadeIn: true,
                      headerH: headerH,
                      clipW: clipW,
                      isSelected: isSelected,
                      isCompactMobile: isCompactMobile,
                      isLightMode: isLightMode,
                    ),
                    _buildFadeCornerHandle(
                      isFadeIn: false,
                      headerH: headerH,
                      clipW: clipW,
                      isSelected: isSelected,
                      isCompactMobile: isCompactMobile,
                      isLightMode: isLightMode,
                    ),
                  ],
                );
              },
            ),
          ),
        ),
      );
    },
  );

  bool get _isSlipGesture =>
      (HardwareKeyboard.instance.isAltPressed &&
          HardwareKeyboard.instance.isShiftPressed &&
          !HardwareKeyboard.instance.isControlPressed &&
          !HardwareKeyboard.instance.isMetaPressed) ||
      controller.activeEditTool == 'slip';

  void _onBodyTapUp(TapUpDetails details, double clipW, double clipH) {
    final dx = details.localPosition.dx;
    double snapSplit(double frac, {bool allowMid = false}) {
      final rawBeat = clip.startBeat + clip.lengthBeats * frac;
      return (allowMid && (frac - 0.5).abs() < 0.02)
          ? rawBeat
          : controller.arranger.snapBeatToGrid(
            rawBeat,
            magneticSnapEnabled: controller.magneticSnapEnabled,
            forCuttingOrTrimming: true,
            bypassSnap: HardwareKeyboard.instance.isShiftPressed,
            tripletGridEnabled: controller.tripletGridEnabled,
          );
    }

    final tool = controller.activeEditTool;
    if (controller.arranger.checkAndRecordClipTapForDoubleTap(
      clip.clipId,
      dx,
    )) {
      controller.arranger.takeDoubleTapLocalX();
      if (tool == 'razor') {
        controller.splitArrangementClipAtBeat(
          clip.clipId,
          snapSplit((dx / clipW).clamp(0.02, 0.98)),
        );
      } else if (tool == 'warp' && clip.isAudioClip) {
        _handleWarpToolTapOnBody(dx, clipW);
      } else {
        controller.selectArrangementClip(clip.clipId, trackId: strip.trackId);
        controller.dockingEngine.setBottomCollapsed(false);
      }
      return;
    }
    if (tool == 'razor') {
      controller.splitArrangementClipAtBeat(
        clip.clipId,
        snapSplit((dx / clipW).clamp(0.02, 0.98)),
      );
    } else if (tool == 'warp' && clip.isAudioClip) {
      _handleWarpToolTapOnBody(dx, clipW);
    } else if (tool == 'pencil' || tool == 'curve') {
      controller.addOrRemoveClipAutomationPoint(
        clip.clipId,
        Offset(
          (dx / clipW).clamp(0.0, 1.0),
          (1.0 - (details.localPosition.dy / clipH)).clamp(0.0, 1.0),
        ),
      );
    } else {
      controller.selectArrangementClip(clip.clipId, trackId: strip.trackId);
    }
  }

  void _beginClipDrag(
    DragStartDetails details,
    ClipDragGestureKind kind, {
    double? safeTotalW,
  }) {
    if (controller.arranger.findClipBlock(clip.clipId) == null) {
      for (final c in controller.clipsForTrack(strip.trackId)) {
        if (controller.arranger.findClipBlock(c.clipId) == null) {
          controller.arranger.insertClipBlock(c);
        }
      }
    }
    final originX =
        _altDupState.hasPointerDown
            ? _altDupState.downGlobalX
            : details.globalPosition.dx;
    final originY =
        _altDupState.hasPointerDown
            ? _altDupState.downGlobalY
            : details.globalPosition.dy;
    _altDupState.hasPointerDown = false;
    final current = controller.arranger.findClipBlock(clip.clipId) ?? clip;
    final stretchProj =
        kind == ClipDragGestureKind.stretchEnd && !current.isAudioClip
            ? resolveMelodicClipSequenceProjection(controller, current)
            : null;
    controller.arranger.beginDragGeometry(
      clipId: current.clipId,
      kind: kind,
      startBeat: current.startBeat,
      startDur:
          kind == ClipDragGestureKind.loop
              ? current.loopLengthBeats
              : current.durationBeats,
      startOffset: current.slipOffsetBeats,
      startX: originX,
      startY: originY,
      trackId: strip.trackId,
      seedStretchNotes:
          (current.notes == null || current.notes!.isEmpty)
              ? stretchProj?.notes
              : null,
      stretchMelodicSeqIndex: stretchProj?.seqIndex,
      stretchMelodicStepBeats: stretchProj?.stepDurationBeats,
      stretchMelodicOrigStepCount: stretchProj?.origStepCount,
    );
    if (safeTotalW != null &&
        ((details.globalPosition.dx - originX).abs() > 1e-4 ||
            (details.globalPosition.dy - originY).abs() > 1e-4)) {
      _applyClipMoveOrSlipGlobal(details.globalPosition, safeTotalW);
    }
  }

  void _applyClipMoveOrSlipGlobal(Offset globalPos, double safeTotalW) {
    final bypassSnap =
        HardwareKeyboard.instance.isShiftPressed ||
        !controller.magneticSnapEnabled;
    final gridBeats = controller.arranger.effectiveSnapGridBeats(
      magneticSnapEnabled: controller.magneticSnapEnabled,
      tripletGridEnabled: controller.tripletGridEnabled,
    );
    controller.arranger.updateDragGeometry(
      currentX: globalPos.dx,
      currentY: globalPos.dy,
      timelineTotalWidth: safeTotalW,
      totalTimelineBeats: totalTimelineBeats,
      bypassSnap: bypassSnap,
      gridBeats: gridBeats,
      trackStrips: controller.arrangementTrackStrips,
      trackRowHeight: widget.trackRowHeight,
      tripletGridEnabled: controller.tripletGridEnabled,
    );
  }

  void _updateClipMoveOrSlip(DragUpdateDetails details, double safeTotalW) {
    _applyClipMoveOrSlipGlobal(details.globalPosition, safeTotalW);
  }
}
