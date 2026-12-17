import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/models/studio_preferences_models.dart';
import '../../core/view_models/detail_editor_view_model.dart';
import '../../core/widgets/editor_zoom_surface.dart';
import '../../core/widgets/studio_controls.dart';
import '../preferences/theme_manager.dart';
import 'drum_and_euclidean_matrix_panel.dart';
import 'piano_roll_widgets.dart';
import 'sampler_chop_panel.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

export 'drum_and_euclidean_matrix_panel.dart';
export 'piano_roll_widgets.dart';

part 'piano_roll_draw_and_zoom_part.dart';
part 'piano_roll_expressive_part.dart';
part 'piano_roll_header_part.dart';
part 'piano_roll_live_keyboard_part.dart';
part 'piano_roll_marquee_and_tools_part.dart';
part 'piano_roll_matrix_part.dart';
part 'piano_roll_polyphony_codec_part.dart';
part 'piano_roll_synth_deck_part.dart';

BoxDecoration _prClearDeco() => BoxDecoration(
  color: Colors.transparent,
  borderRadius: BorderRadius.circular(5.0),
  border: Border.all(color: Colors.transparent, width: 0.8),
);

TextStyle _prMonoStyle(
  Color color, {
  double fontSize = 10.0,
  FontWeight fontWeight = FontWeight.w500,
}) => TextStyle(
  fontFamily: AppConstants.monoFontFamily,
  fontSize: fontSize,
  height: 1.0,
  fontWeight: fontWeight,
  fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
  color: color,
);

({int minMidi, int maxMidi, int minRowIdx, int maxRowIdx, int noteSpanRows})
_computeSequenceRowSpan(
  MelodicSequenceLens seq,
  List<PianoRollPitch> rowPitches,
) {
  int minMidi = 127, maxMidi = 0;
  for (final step in seq.steps) {
    if (step.isRest || step.isTie) continue;
    for (final p in step.pitches) {
      if (p.midi < minMidi) minMidi = p.midi;
      if (p.midi > maxMidi) maxMidi = p.midi;
    }
  }
  int minRowIdx = -1, maxRowIdx = -1;
  if (maxMidi >= minMidi && rowPitches.isNotEmpty) {
    for (int i = 0; i < rowPitches.length; i++) {
      final m = rowPitches[i].midi;
      if (m >= minMidi && m <= maxMidi) {
        if (minRowIdx < 0 || i < minRowIdx) minRowIdx = i;
        if (i > maxRowIdx) maxRowIdx = i;
      }
    }
  }
  final noteSpanRows =
      (maxRowIdx >= minRowIdx && minRowIdx >= 0)
          ? (maxRowIdx - minRowIdx + 1)
          : 0;
  return (
    minMidi: minMidi,
    maxMidi: maxMidi,
    minRowIdx: minRowIdx,
    maxRowIdx: maxRowIdx,
    noteSpanRows: noteSpanRows,
  );
}

String _shortSectionLabel(String rawSection, {int maxLen = 6}) {
  final clean =
      rawSection.startsWith('#')
          ? rawSection.substring(1).trim()
          : rawSection.trim();
  if (clean.length <= maxLen) return clean;
  final parts = <String>[];
  int segStart = 0;
  for (int i = 0; i < clean.length; i++) {
    final cu = clean.codeUnitAt(i);
    if (cu == 0x20 || cu == 0x5F || cu == 0x2D) {
      if (i > segStart) parts.add(clean.substring(segStart, i));
      segStart = i + 1;
    }
  }
  if (segStart < clean.length) {
    parts.add(clean.substring(segStart));
  }
  if (parts.length >= 2) {
    final lastToken = parts.last;
    if (lastToken.isNotEmpty && lastToken.length <= maxLen) {
      return lastToken;
    }
  }
  final firstToken = parts.isNotEmpty ? parts.first : clean;
  if (firstToken.length <= maxLen) return firstToken;
  return maxLen > 1
      ? '${firstToken.substring(0, maxLen - 1)}…'
      : firstToken.substring(0, maxLen);
}

/// Studio-Grade Bi-Directional DAW Piano Roll, Multi-Track Ghost Note Overlay,
/// Interactive Piano Keyboard, Polyrhythm Ruler & Expression Lane (`VS.6.3`).
///
/// Uses Rust's dynamically computed `scalePitches` and `chromaticPitches` from
/// `TonaDocumentLens` (`activeRowPitches`) with zero hardcoded pitch tables.
class PianoRollTouchStudio extends StatefulWidget {
  const PianoRollTouchStudio({
    required this.controller,
    this.ghostTrackNotes = const <PianoRollPitch>[],
    super.key,
  });

  final TonaStudioController controller;
  final List<PianoRollPitch> ghostTrackNotes;

  static const String _canonicalPitchCsv = 'C,C#,D,Eb,E,F,F#,G,Ab,A,Bb,B';
  static const String _sharpPitchCsv = 'C,C#,D,D#,E,F,F#,G,G#,A,A#,B';
  static final List<String> _canonicalPitchNames = _canonicalPitchCsv.split(
    ',',
  );
  static final List<String> _sharpPitchNames = _sharpPitchCsv.split(',');
  static const Set<String> _sharpMajorRoots = <String>{'G', 'D', 'A', 'E', 'B'};
  static const Set<String> _sharpQualitySet = <String>{
    '',
    'maj',
    'major',
    'maj7',
    'maj9',
    '7',
    'dom7',
    '9',
    'dom9',
    'aug',
    'sus2',
    'sus4',
  };

  /// Formats an FL-style pitch glide / slide note AST token (`"C3->C4"`).
  static String formatSlideNoteToken(String fromNote, String toNote) =>
      '${fromNote.trim()}->${toNote.trim()}';

  /// Resolves a chord stamp (`rootNote = "D3"`, `chordQuality = "m9"` or `"Dm9"`) into a
  /// polyphonic Tona chord cluster token (`"<D3 F3 A3 C4 E4>"`).
  static String stampChordToken(String rootNote, String chordQuality) {
    final parsed = _parsePianoRollPitchAndOctave(rootNote.trim());
    final rootPitchName = parsed?.$1 ?? 'C';
    final rootMidi =
        ((parsed?.$2 ?? 3) + 1) * 12 +
        _extractRootMidiPitchClass(rootPitchName);
    var q = chordQuality.trim().toLowerCase();
    final rootLower = rootPitchName.toLowerCase();
    if (q.startsWith(rootLower)) {
      final rest = q.substring(rootLower.length);
      final hasAccidentalTail =
          rootLower.length == 1 &&
          (rest.startsWith('#') || rest.startsWith('b'));
      if (!hasAccidentalTail) {
        q = rest.trim();
      }
    }
    final intervals = switch (q) {
      'm9' || 'min9' => const <int>[0, 3, 7, 10, 14],
      '9' || 'dom9' => const <int>[0, 4, 7, 10, 14],
      'maj9' => const <int>[0, 4, 7, 11, 14],
      'm7' || 'min7' => const <int>[0, 3, 7, 10],
      '7' || 'dom7' => const <int>[0, 4, 7, 10],
      'maj7' => const <int>[0, 4, 7, 11],
      'm' || 'min' => const <int>[0, 3, 7],
      'dim' => const <int>[0, 3, 6],
      'aug' => const <int>[0, 4, 8],
      'sus4' => const <int>[0, 5, 7],
      'sus2' => const <int>[0, 2, 7],
      _ => const <int>[0, 4, 7],
    };
    final useSharpSpelling =
        rootPitchName.contains('#') ||
        (!rootPitchName.contains('b') &&
            _sharpMajorRoots.contains(rootPitchName) &&
            _sharpQualitySet.contains(q));
    final pitchNames =
        useSharpSpelling ? _sharpPitchNames : _canonicalPitchNames;
    final tokens = intervals
        .map((int semi) {
          final midi = (rootMidi + semi).clamp(12, 115);
          return '${pitchNames[midi % 12]}${(midi ~/ 12) - 1}';
        })
        .join(' ');
    return '<$tokens>';
  }

  static String formatCleanScaleLabel(
    String rawRoot,
    String rawScale, {
    required bool scaleLocked,
    bool compact = false,
  }) => _PianoRollTouchStudioState.formatCleanScaleLabel(
    rawRoot,
    rawScale,
    scaleLocked: scaleLocked,
    compact: compact,
  );

  @override
  State<PianoRollTouchStudio> createState() => _PianoRollTouchStudioState();
}

final class _PianoRollVsyncPlayheadNotifier extends ChangeNotifier {
  _PianoRollVsyncPlayheadNotifier({
    required this.controller,
    required TickerProvider vsync,
  }) {
    _ticker = vsync.createTicker(_onTick);
    _syncAnchor();
    controller.transport.addListener(_onSourceChanged);
    controller.telemetryNotifier.addListener(_onSourceChanged);
  }

  static const Duration _kMaxExtrapolationWindow = Duration(milliseconds: 180);

  final TonaStudioController controller;
  late final Ticker _ticker;
  double _anchorBeat = 0.0;
  double _interpolatedBeat = 0.0;
  Duration? _anchorTickElapsed;
  Duration _lastTickElapsed = Duration.zero;
  bool _disposed = false;

  double get currentBeat => _interpolatedBeat;

  double _readAuthoritativeBeat() {
    final teleBeat = math.max(
      controller.telemetryNotifier.value.currentBeat,
      controller.telemetry.currentBeat,
    );
    return (controller.isPlaying || controller.transport.playheadBeat <= 0.0)
        ? math.max(controller.transport.playheadBeat, teleBeat)
        : controller.transport.playheadBeat;
  }

  void _syncAnchor() {
    _anchorBeat = _readAuthoritativeBeat();
    _interpolatedBeat = _anchorBeat;
    _anchorTickElapsed = _ticker.isActive ? _lastTickElapsed : null;
    if (controller.isPlaying) {
      if (!_ticker.isActive) {
        _ticker.start();
      }
    } else if (_ticker.isActive) {
      _ticker.stop();
    }
  }

  void _onSourceChanged() {
    if (_disposed) return;
    _syncAnchor();
    notifyListeners();
  }

  void _onTick(Duration elapsed) {
    if (_disposed) return;
    _lastTickElapsed = elapsed;
    if (!controller.isPlaying) {
      _ticker.stop();
      return;
    }
    final anchorElapsed = _anchorTickElapsed ??= elapsed;
    final dt = elapsed - anchorElapsed;
    if (dt >= _kMaxExtrapolationWindow) {
      _ticker.stop();
      return;
    }
    final rawBpm =
        controller.lens.bpm > 0.0
            ? controller.lens.bpm
            : controller.transport.bpm;
    final bpm = (rawBpm > 0.0 ? rawBpm : 120.0).clamp(20.0, 300.0);
    double nextBeat =
        _anchorBeat + (dt.inMicroseconds / 1000000.0) * (bpm / 60.0);
    if (controller.transport.loopEnabled) {
      final lStart = controller.transport.loopStartBeat;
      final lEnd = controller.transport.loopEndBeat;
      if (lEnd > lStart + 0.01 && nextBeat >= lEnd) {
        nextBeat = lStart + ((nextBeat - lStart) % (lEnd - lStart));
      }
    }
    if ((nextBeat - _interpolatedBeat).abs() > 1e-6) {
      _interpolatedBeat = nextBeat;
      notifyListeners();
    }
  }

  @override
  void dispose() {
    _disposed = true;
    controller.transport.removeListener(_onSourceChanged);
    controller.telemetryNotifier.removeListener(_onSourceChanged);
    _ticker.dispose();
    super.dispose();
  }
}

class _PianoRollTouchStudioState extends State<PianoRollTouchStudio>
    with TickerProviderStateMixin {
  static const double _kVelocityDrawerAutoShowMinHeight = 220.0;

  bool _showGhostNotes = true;
  bool _foldToScale = false;
  bool _foldToActiveNotes = false;
  bool _liveKeysDeckOpen = false;
  bool _liveRecordArmed = false;
  bool _showDrumMatrixInCompactMode = false;
  bool _showSamplerInCompactMode = false;
  bool _freeOffGridDrag = false;
  bool _showExpressiveTools = false;
  bool? _velocityDrawerOverride;
  final bool _followPlayhead = false;
  PianoRollStrumDirection _strumDirection = PianoRollStrumDirection.up;
  int _humanizeSeedCounter = 0;
  StudioWorkbenchTab? _lastObservedTab;
  String? _lastObservedInstrumentId;
  double _horizontalZoom = 1.0;
  double _verticalZoom = 1.0;
  double _pinchBaseHZoom = 1.0;
  double _pinchBaseVZoom = 1.0;
  double _lastMatrixGridWidth = 320.0;
  double _lastMatrixViewportHeight = 200.0;
  double _lastMatrixRowHeight = 26.0;
  double? _rulerZoomAnchorX;
  bool _phoneZoomFitRequested = false;
  _PianoRollVerticalZoomAnchor? _pendingVerticalZoomAnchor;
  _PianoRollNoteDrawSession? _activeNoteDraw;
  final Set<String> _selectedNoteKeys = <String>{};
  final Map<String, double> _mutedNoteVelocityCache = <String, double>{};
  final FocusNode _pianoRollFocusNode = FocusNode(
    debugLabel: 'piano_roll_shortcuts',
  );
  late _PianoRollVsyncPlayheadNotifier _vsyncPlayhead;
  Offset? _marqueeStart;
  Rect? _marqueeRect;
  final Set<String> _brushPaintedCells = <String>{};
  final List<({int seqIndex, int stepIndex, PianoRollPitch pitch})>
  _pendingBrushStrokeCells =
      <({int seqIndex, int stepIndex, PianoRollPitch pitch})>[];
  List<
    ({
      int relStep,
      int midi,
      String noteName,
      double velocity,
      double durationSteps,
      int ratchet,
      double nudgeBeats,
      String? paramLocks,
    })
  >
  _copiedNotes =
      const <
        ({
          int relStep,
          int midi,
          String noteName,
          double velocity,
          double durationSteps,
          int ratchet,
          double nudgeBeats,
          String? paramLocks,
        })
      >[];
  ScrollController? _pitchScrollController;
  final ScrollController _rulerHorizontalScroll = ScrollController();
  final ScrollController _gridHorizontalScroll = ScrollController();
  final ScrollController _velocityHorizontalScroll = ScrollController();
  final ValueNotifier<PianoRollNoteDragPreview?> _noteDragPreviewNotifier =
      ValueNotifier<PianoRollNoteDragPreview?>(null);
  Timer? _pendingPreviewClearTimer;
  final Map<String, OptimisticPianoRollNoteOverride> _optimisticNoteOverrides =
      <String, OptimisticPianoRollNoteOverride>{};
  bool _isSyncingHorizontalScroll = false;
  String _lastScrollSignature = '';

  String _sequenceLensSig(MelodicSequenceLens seq) {
    final buf = StringBuffer('${seq.sequenceIndex}:${seq.steps.length}:');
    for (final st in seq.steps) {
      if (st.isRest) {
        buf.write('_');
      } else if (st.isTie) {
        buf.write('-');
      } else {
        for (final p in st.pitches) {
          buf.write(
            '${p.midi}@${(p.velocity ?? st.velocity).toStringAsFixed(2)}:${(p.durationSteps ?? st.durationSteps).toStringAsFixed(2)}~${(p.nudgeBeats ?? 0.0).toStringAsFixed(2)},',
          );
        }
      }
      buf.write('|');
    }
    return buf.toString();
  }

  void _updateNoteDragPreview(
    MelodicSequenceLens seq,
    PianoRollNoteDragPreview? rawPreview, {
    required bool isSelected,
  }) {
    _pendingPreviewClearTimer?.cancel();
    _pendingPreviewClearTimer = null;
    if (rawPreview == null) {
      _noteDragPreviewNotifier.value = null;
      return;
    }
    final peers = <PianoRollDragPeerNote>[];
    final explicitGrid = isSequentialExplicitDurationGrid(seq.steps);
    if (isSelected && _selectedNoteKeys.length > 1) {
      for (final st in seq.steps) {
        if (st.isRest || st.isTie) continue;
        final poly = _resolveStepPolyPitches(seq, st);
        for (final spec in poly) {
          final key = '${seq.sequenceIndex}_${st.stepIndex}_${spec.noteName}';
          if (!_selectedNoteKeys.contains(key)) continue;
          peers.add(
            PianoRollDragPeerNote(
              stepIndex: st.stepIndex,
              midi: spec.midi,
              pitchName: spec.noteName,
              spanSteps:
                  explicitGrid
                      ? 1
                      : spec.durationSteps.round().clamp(1, seq.steps.length),
              velocity: spec.velocity,
              isChordNote: st.pitches.length > 1,
            ),
          );
        }
      }
    }
    final sig = _sequenceLensSig(seq);
    _noteDragPreviewNotifier.value = rawPreview.copyWith(
      sourceLensSignature: sig,
      groupPeers: peers,
    );
    if (rawPreview.isPendingCommit) {
      _pendingPreviewClearTimer = Timer(const Duration(milliseconds: 600), () {
        final cur = _noteDragPreviewNotifier.value;
        if (mounted && cur != null && cur.isPendingCommit) {
          _noteDragPreviewNotifier.value = null;
        }
      });
    }
  }

  void _reconcileOptimisticOverridesWithLens() {
    final sequences = widget.controller.lens.melodicSequences;
    final pending = _noteDragPreviewNotifier.value;
    if (pending != null && pending.isPendingCommit) {
      if (pending.seqIndex < 0 || pending.seqIndex >= sequences.length) {
        _pendingPreviewClearTimer?.cancel();
        _noteDragPreviewNotifier.value = null;
      } else if (_sequenceLensSig(sequences[pending.seqIndex]) !=
          pending.sourceLensSignature) {
        _pendingPreviewClearTimer?.cancel();
        _noteDragPreviewNotifier.value = null;
      }
    }
    if (_optimisticNoteOverrides.isNotEmpty) {
      _optimisticNoteOverrides.removeWhere((
        _,
        OptimisticPianoRollNoteOverride o,
      ) {
        if (o.seqIndex < 0 || o.seqIndex >= sequences.length) return true;
        return _sequenceLensSig(sequences[o.seqIndex]) != o.sourceLensSignature;
      });
    }
  }

  void _syncCompactModeFromSelection() {
    final selId = widget.controller.selectedInstrumentId;
    if (selId != null && selId != _lastObservedInstrumentId) {
      final seqs = widget.controller.lens.melodicSequences;
      if (widget.controller.activeMelodicSequence?.instrumentId != selId) {
        final rawEditSec =
            (_followPlayhead && widget.controller.isPlaying)
                ? (widget.controller.telemetryNotifier.value.activeSection ??
                    '')
                : (widget.controller.currentEditingSectionName ?? '');
        final activeSec = rawEditSec.replaceFirst('#', '').trim().toLowerCase();
        int matchIdx =
            activeSec.isEmpty
                ? -1
                : seqs.indexWhere(
                  (m) =>
                      m.instrumentId == selId &&
                      m.sectionName
                              .replaceFirst('#', '')
                              .trim()
                              .toLowerCase() ==
                          activeSec,
                );
        if (matchIdx < 0) {
          matchIdx = seqs.indexWhere((m) => m.instrumentId == selId);
        }
        if (matchIdx >= 0 &&
            matchIdx != widget.controller.selectedMelodicSequenceIndex) {
          final phase = SchedulerBinding.instance.schedulerPhase;
          if (phase == SchedulerPhase.persistentCallbacks ||
              phase == SchedulerPhase.midFrameMicrotasks) {
            final targetIdx = matchIdx;
            SchedulerBinding.instance.addPostFrameCallback((_) {
              if (!mounted) return;
              if (widget.controller.selectedInstrumentId == selId &&
                  targetIdx < widget.controller.lens.melodicSequences.length &&
                  targetIdx != widget.controller.selectedMelodicSequenceIndex) {
                widget.controller.selectMelodicSequence(
                  targetIdx,
                  focusScript: false,
                  syncClipSelection: false,
                );
              }
            });
          } else {
            widget.controller.selectMelodicSequence(
              matchIdx,
              focusScript: false,
              syncClipSelection: false,
            );
          }
        }
      }
    }
    if (widget.controller.activeTab == StudioWorkbenchTab.pianoRoll) {
      _showDrumMatrixInCompactMode = false;
      _showSamplerInCompactMode = false;
      _lastObservedInstrumentId = selId;
      return;
    }
    if (selId != null && selId != _lastObservedInstrumentId) {
      _lastObservedInstrumentId = selId;
      if (widget.controller.sampleChops.any((c) => c.instrumentId == selId)) {
        _showSamplerInCompactMode = true;
        _showDrumMatrixInCompactMode = false;
        return;
      }
      if (widget.controller.lens.drumPatterns.any(
        (d) => d.instrumentId == selId,
      )) {
        _showDrumMatrixInCompactMode = true;
        _showSamplerInCompactMode = false;
        return;
      }
      if (widget.controller.lens.melodicSequences.any(
        (m) => m.instrumentId == selId,
      )) {
        _showDrumMatrixInCompactMode = false;
        _showSamplerInCompactMode = false;
        return;
      }
    }
  }

  void _onControllerChanged() {
    if (!mounted) return;
    _reconcileOptimisticOverridesWithLens();
    _syncCompactModeFromSelection();
    final currentTab = widget.controller.activeTab;
    if (currentTab != _lastObservedTab) {
      _lastObservedTab = currentTab;
      if (currentTab == StudioWorkbenchTab.samplerChops) {
        _showSamplerInCompactMode = true;
        _showDrumMatrixInCompactMode = false;
      } else if (currentTab == StudioWorkbenchTab.drumMatrix) {
        _showDrumMatrixInCompactMode = true;
        _showSamplerInCompactMode = false;
      } else if (currentTab == StudioWorkbenchTab.pianoRoll) {
        _showDrumMatrixInCompactMode = false;
        _showSamplerInCompactMode = false;
      }
    }
    setState(() {});
  }

  void _onTelemetryTick() {
    // Smooth playhead rendering is handled directly by an isolated RepaintBoundary
    // CustomPainter subscribed to controller.transport.playheadBeatNotifier, avoiding
    // full widget-tree rebuilds or unexpected pattern switches while editing.
    if (!mounted) return;
    final c = widget.controller;
    if (!c.isPlaying || !_followPlayhead) return;
    final tele = c.telemetryNotifier.value;
    final liveBeat = tele.currentBeat > 0.0 ? tele.currentBeat : c.currentBeat;
    String rawSec = (tele.activeSection ?? '').trim();
    if (rawSec.isEmpty && c.lens.sections.isNotEmpty) {
      double totalBeats = 0.0;
      for (final sec in c.lens.sections) {
        final end = sec.startBeat + sec.durationBeats;
        if (end > totalBeats) totalBeats = end;
      }
      final wrapped = totalBeats > 0.0 ? (liveBeat % totalBeats) : liveBeat;
      for (final sec in c.lens.sections) {
        if (wrapped >= sec.startBeat &&
            wrapped < sec.startBeat + math.max(1.0, sec.durationBeats)) {
          rawSec = sec.name;
          break;
        }
      }
    }
    final activeSecClean = rawSec.replaceFirst('#', '').trim().toLowerCase();
    final activeSeq = c.activeMelodicSequence;
    if (activeSecClean.isNotEmpty &&
        activeSeq != null &&
        activeSeq.sectionName.replaceFirst('#', '').trim().toLowerCase() !=
            activeSecClean) {
      final seqs = c.lens.melodicSequences;
      final matchIdx = seqs.indexWhere(
        (MelodicSequenceLens m) =>
            m.instrumentId == activeSeq.instrumentId &&
            m.sectionName.replaceFirst('#', '').trim().toLowerCase() ==
                activeSecClean,
      );
      if (matchIdx >= 0 && matchIdx != c.selectedMelodicSequenceIndex) {
        c.selectMelodicSequence(matchIdx, focusScript: false);
      }
    }
  }

  void _attachController(TonaStudioController ctrl, {required bool attach}) {
    if (attach) {
      ctrl.addListener(_onControllerChanged);
      ctrl.detailEditor.addListener(_onControllerChanged);
      ctrl.themeManager.addListener(_onControllerChanged);
      ctrl.telemetryNotifier.addListener(_onTelemetryTick);
    } else {
      ctrl.removeListener(_onControllerChanged);
      ctrl.detailEditor.removeListener(_onControllerChanged);
      ctrl.themeManager.removeListener(_onControllerChanged);
      ctrl.telemetryNotifier.removeListener(_onTelemetryTick);
    }
  }

  @override
  void initState() {
    super.initState();
    _vsyncPlayhead = _PianoRollVsyncPlayheadNotifier(
      controller: widget.controller,
      vsync: this,
    );
    _syncCompactModeFromSelection();
    _attachController(widget.controller, attach: true);
    for (final s in <ScrollController>[
      _rulerHorizontalScroll,
      _gridHorizontalScroll,
      _velocityHorizontalScroll,
    ]) {
      s.addListener(() => _syncHorizontalScroll(s));
    }
  }

  @override
  void didUpdateWidget(covariant PianoRollTouchStudio oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      _attachController(oldWidget.controller, attach: false);
      _vsyncPlayhead.dispose();
      _vsyncPlayhead = _PianoRollVsyncPlayheadNotifier(
        controller: widget.controller,
        vsync: this,
      );
      _attachController(widget.controller, attach: true);
    }
  }

  void _syncHorizontalScroll(ScrollController source) {
    if (_isSyncingHorizontalScroll || !source.hasClients) return;
    _isSyncingHorizontalScroll = true;
    final offset = source.offset;
    for (final ctrl in <ScrollController>[
      _rulerHorizontalScroll,
      _gridHorizontalScroll,
      _velocityHorizontalScroll,
    ]) {
      if (!identical(ctrl, source) && ctrl.hasClients) {
        final clamped = offset.clamp(0.0, ctrl.position.maxScrollExtent);
        if ((ctrl.offset - clamped).abs() > 0.5) ctrl.jumpTo(clamped);
      }
    }
    _isSyncingHorizontalScroll = false;
  }

  @override
  void dispose() {
    _attachController(widget.controller, attach: false);
    _pendingPreviewClearTimer?.cancel();
    _noteDragPreviewNotifier.dispose();
    _vsyncPlayhead.dispose();
    _pianoRollFocusNode.dispose();
    _pitchScrollController?.dispose();
    _rulerHorizontalScroll.dispose();
    _gridHorizontalScroll.dispose();
    _velocityHorizontalScroll.dispose();
    super.dispose();
  }

  TonaStudioController get controller => widget.controller;

  StudioThemeData _effectivePianoRollTheme(BuildContext context) =>
      StudioThemeScope.resolveEffective(
        context,
        explicit: controller.themeManager.theme,
      );

  static String _stripOctaveSuffix(String rawRoot) {
    final t = rawRoot.trim();
    int end = t.length;
    while (end > 1 &&
        ((t.codeUnitAt(end - 1) >= 0x30 && t.codeUnitAt(end - 1) <= 0x39) ||
            t.codeUnitAt(end - 1) == 0x2D)) {
      end--;
    }
    return t.substring(0, end);
  }

  static String _titleCaseWord(String raw) => raw
      .replaceAll('#', '')
      .replaceAll('_', ' ')
      .trim()
      .split(' ')
      .where((String w) => w.isNotEmpty)
      .map((String w) => '${w[0].toUpperCase()}${w.substring(1).toLowerCase()}')
      .join(' ');

  static String formatCleanScaleLabel(
    String rawRoot,
    String rawScale, {
    required bool scaleLocked,
    bool compact = false,
  }) {
    final cleanRoot = _stripOctaveSuffix(rawRoot);
    if (!scaleLocked) return compact ? 'Chr' : 'Chromatic';
    if (compact) {
      final low =
          rawScale
              .replaceAll('#', '')
              .replaceAll('_', ' ')
              .trim()
              .toLowerCase();
      if (low.isEmpty) return cleanRoot;
      final short = switch (low) {
        'minor' || 'natural minor' || 'aeolian' => 'min',
        'major' || 'ionian' => 'maj',
        'dorian' => 'dor',
        'phrygian' => 'phr',
        'lydian' => 'lyd',
        'mixolydian' => 'mix',
        'pentatonic' || 'minor pentatonic' => 'pent',
        'harmonic minor' => 'harm',
        _ => low.length <= 4 ? low : low.substring(0, 3),
      };
      return '$cleanRoot $short';
    }
    final cleanScale = _titleCaseWord(rawScale);
    return cleanScale.isEmpty ? cleanRoot : '$cleanRoot $cleanScale';
  }

  void _refreshPianoRollState(VoidCallback fn) {
    if (mounted) setState(fn);
  }

  int _resolveSelectedStepIndex(MelodicSequenceLens activeSeq) {
    final raw =
        _selectedNoteKeys.isNotEmpty
            ? (int.tryParse(
                  _selectedNoteKeys.first.split('_').elementAtOrNull(1) ?? '0',
                ) ??
                controller.selectedPianoRollStepIndex)
            : controller.selectedPianoRollStepIndex;
    return raw.clamp(0, math.max(0, activeSeq.steps.length - 1));
  }

  void _stampChordOnSelectedStep(
    MelodicSequenceLens activeSeq,
    String quality,
  ) {
    final stepIdx = _resolveSelectedStepIndex(activeSeq);
    String rootNote = controller.lens.root;
    if (_selectedNoteKeys.isNotEmpty && stepIdx < activeSeq.steps.length) {
      final prefix = '${activeSeq.sequenceIndex}_${stepIdx}_';
      final selectedNames = <String>[
        for (final k in _selectedNoteKeys)
          if (k.startsWith(prefix)) k.substring(prefix.length),
      ];
      if (selectedNames.isNotEmpty) {
        selectedNames.sort(
          (String a, String b) =>
              _noteNameToSortableMidi(a).compareTo(_noteNameToSortableMidi(b)),
        );
        rootNote = selectedNames.first;
      }
    } else if (stepIdx < activeSeq.steps.length) {
      final step = activeSeq.steps[stepIdx];
      if (!step.isRest && !step.isTie && step.pitches.isNotEmpty) {
        final lowest = step.pitches.reduce(
          (PianoRollPitch a, PianoRollPitch b) => a.midi <= b.midi ? a : b,
        );
        if (lowest.noteName.trim().isNotEmpty) {
          rootNote = lowest.noteName;
        }
      }
    }
    controller.stampChordAtStep(
      seqIndex: activeSeq.sequenceIndex,
      stepIndex: stepIdx,
      rootNote: rootNote,
      chordQuality: quality,
    );
  }

  static int _noteNameToSortableMidi(String raw) {
    final parsed = _parsePianoRollPitchAndOctave(raw.trim());
    if (parsed == null) return 60;
    return (parsed.$2 + 1) * 12 + _extractRootMidiPitchClass(parsed.$1);
  }

  void _applySlideToSelectedStep(MelodicSequenceLens activeSeq) {
    if (activeSeq.steps.isEmpty) return;
    final stepIdx = _resolveSelectedStepIndex(activeSeq);
    final step = activeSeq.steps[stepIdx];
    final fromNote =
        step.pitches.isNotEmpty
            ? step.pitches.first.noteName
            : (step.noteNames.isNotEmpty
                ? step.noteNames.first.split('->').first.split('(').first
                : controller.lens.root);
    String? toNote;
    for (int i = stepIdx + 1; i < activeSeq.steps.length; i++) {
      final c = activeSeq.steps[i];
      if (!c.isRest &&
          !c.isTie &&
          c.pitches.isNotEmpty &&
          c.pitches.first.noteName != fromNote) {
        toNote = c.pitches.first.noteName;
        break;
      }
    }
    if (toNote == null) {
      final parsed = _parsePianoRollPitchAndOctave(fromNote);
      toNote =
          parsed != null ? '${parsed.$1}${(parsed.$2 + 1).clamp(1, 7)}' : 'C5';
    }
    controller.writeSlideNoteAtStep(
      seqIndex: activeSeq.sequenceIndex,
      stepIndex: stepIdx,
      fromNote: fromNote,
      toNote: toNote,
    );
  }

  bool _isVelocityDrawerVisible(BoxConstraints rootBox) =>
      _velocityDrawerOverride ??
      (!rootBox.maxHeight.isFinite ||
          rootBox.maxHeight >= _kVelocityDrawerAutoShowMinHeight);

  double _computeVelocityLaneHeight(
    BoxConstraints box,
    MelodicSequenceLens activeSeq,
    List<PianoRollPitch> rowPitches,
  ) {
    if (_velocityDrawerOverride == true) {
      final available = math.max(0.0, box.maxHeight - 52.0);
      return (box.maxHeight * 0.44).clamp(64.0, 84.0).clamp(0.0, available);
    }
    final maxAllowed = (box.maxHeight - 2.0).clamp(0.0, 72.0);
    final minLane =
        box.maxHeight >= 155.0
            ? 36.0
            : (box.maxHeight >= 90.0
                ? 30.0
                : (box.maxHeight * 0.28).clamp(0.0, 30.0));
    final spanRows =
        _computeSequenceRowSpan(activeSeq, rowPitches).noteSpanRows;
    final rem = box.maxHeight - spanRows * 9.5 - AppConstants.dividerThickness;
    if (_liveKeysDeckOpen && box.maxHeight < 120.0) return 0.0;
    final double raw =
        _liveKeysDeckOpen
            ? (box.maxHeight * 0.28).clamp(30.0, 42.0)
            : (box.maxHeight < 215.0 && spanRows >= 10 && spanRows <= 16
                ? (rem >= 28.0
                    ? rem.clamp(28.0, minLane)
                    : (box.maxHeight < 150.0
                        ? (box.maxHeight * 0.24).clamp(minLane, 36.0)
                        : 0.0))
                : (box.maxHeight < 155.0
                    ? (box.maxHeight * 0.24).clamp(minLane, 36.0)
                    : (box.maxHeight * 0.30).clamp(minLane, 72.0)));
    return raw.clamp(0.0, maxAllowed);
  }

  void _setPianoRollZoom(
    double hZoom,
    double vZoom, {
    bool fitToView = false,
  }) => _applyPianoRollZoom(
    nextHZoom: hZoom,
    nextVZoom: vZoom,
    fitToView: fitToView,
  );

  @override
  Widget build(BuildContext context) {
    _syncCompactModeFromSelection();
    final sequences = controller.lens.melodicSequences;
    final activeSeq = controller.activeMelodicSequence;
    final basePitches = computePianoRollEffectivePitches(
      foldToScale: _foldToScale,
      foldToActiveNotes: _foldToActiveNotes,
      sequence: activeSeq,
      scalePitches: controller.lens.scalePitches,
      chromaticPitches: controller.lens.chromaticPitches,
    );
    final rowPitchByMidi = <int, PianoRollPitch>{
      for (final rp in basePitches) rp.midi: rp,
    };
    if (activeSeq != null) {
      for (final step in activeSeq.steps) {
        if (step.isRest || step.isTie) continue;
        for (final p in step.pitches) {
          if (p.midi >= 12 && p.midi <= 108) rowPitchByMidi[p.midi] = p;
        }
      }
    }
    final rowPitches = rowPitchByMidi.values.toList(growable: false)
      ..sort((PianoRollPitch a, PianoRollPitch b) => b.midi.compareTo(a.midi));
    final scalePitchMidis = <int>{
      for (final p in controller.lens.scalePitches) p.midi % 12,
    };
    final ghostSequences =
        activeSeq == null
            ? const <MelodicSequenceLens>[]
            : sequences
                .where(
                  (MelodicSequenceLens s) =>
                      s.sectionName == activeSeq.sectionName &&
                      s.sequenceIndex != activeSeq.sequenceIndex,
                )
                .toList(growable: false);

    final scopedThemeMgr = StudioThemeScope.maybeOf(context)?.themeManager;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        controller.themeManager,
        scopedThemeMgr,
      ]),
      builder: (BuildContext context, _) {
        final theme = _effectivePianoRollTheme(context);
        return StudioThemeScope(
          theme: theme,
          themeManager: scopedThemeMgr ?? controller.themeManager,
          child: Focus(
            focusNode: _pianoRollFocusNode,
            onKeyEvent:
                (FocusNode node, KeyEvent event) =>
                    _handlePianoRollShortcutKey(node, event, activeSeq),
            child: Listener(
              behavior: HitTestBehavior.translucent,
              onPointerDown: (_) {
                if (!_pianoRollFocusNode.hasFocus &&
                    !TextFocusPolicy.isTextInputFocused()) {
                  _pianoRollFocusNode.requestFocus();
                }
              },
              child: Container(
                key: const Key('piano_roll_touch_studio_root'),
                color: theme.background,
                child: LayoutBuilder(
                  builder: (BuildContext context, BoxConstraints rootBox) {
                    final compactVerticalTray =
                        rootBox.maxHeight.isFinite && rootBox.maxHeight < 250.0;
                    final showVelocityDrawer = _isVelocityDrawerVisible(
                      rootBox,
                    );
                    return Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: <Widget>[
                        _buildSequenceHeaderBar(
                          sequences,
                          activeSeq,
                          ghostSequences.length,
                          compactVerticalTray: compactVerticalTray,
                          showVelocityDrawer: showVelocityDrawer,
                          onToggleVelocityDrawer:
                              () => _refreshPianoRollState(
                                () =>
                                    _velocityDrawerOverride =
                                        !showVelocityDrawer,
                              ),
                        ),
                        Divider(
                          height: AppConstants.dividerThickness,
                          thickness: AppConstants.dividerThickness,
                          color: theme.divider,
                        ),
                        if (_showSamplerInCompactMode)
                          Expanded(
                            child: SamplerChopStudioPanel(
                              controller: controller,
                            ),
                          )
                        else if (_showDrumMatrixInCompactMode)
                          Expanded(
                            child: DrumMatrixTouchStudio(
                              controller: controller,
                            ),
                          )
                        else if (activeSeq == null)
                          Expanded(
                            child: _buildEmptyMelodicClipState(context, theme),
                          )
                        else ...<Widget>[
                          Expanded(
                            child: EditorZoomSurface(
                              key: const Key('piano_roll_zoom_surface'),
                              leftGutterWidth: kPianoKeyboardColumnWidth,
                              onHorizontalZoom:
                                  _zoomPianoRollHorizontalAtCursor,
                              onVerticalZoom: _zoomPianoRollVerticalAtCursor,
                              onHorizontalPan: _panPianoRollHorizontal,
                              onVerticalPan: _panPianoRollVertical,
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.stretch,
                                children: <Widget>[
                                  _buildTimelineBeatRuler(
                                    activeSeq,
                                    compactVerticalTray: compactVerticalTray,
                                  ),
                                  Divider(
                                    height: AppConstants.dividerThickness,
                                    thickness: AppConstants.dividerThickness,
                                    color: theme.divider,
                                  ),
                                  Expanded(
                                    child: LayoutBuilder(
                                      builder: (
                                        BuildContext context,
                                        BoxConstraints box,
                                      ) {
                                        final laneHeight =
                                            showVelocityDrawer
                                                ? _computeVelocityLaneHeight(
                                                  box,
                                                  activeSeq,
                                                  rowPitches,
                                                )
                                                : 0.0;
                                        return Column(
                                          crossAxisAlignment:
                                              CrossAxisAlignment.stretch,
                                          children: <Widget>[
                                            Expanded(
                                              child: _buildPitchStepMatrix(
                                                activeSeq,
                                                rowPitches,
                                                scalePitchMidis,
                                                ghostSequences,
                                              ),
                                            ),
                                            if (laneHeight >= 28.0) ...<Widget>[
                                              Divider(
                                                height:
                                                    AppConstants
                                                        .dividerThickness,
                                                thickness:
                                                    AppConstants
                                                        .dividerThickness,
                                                color: theme.divider,
                                              ),
                                              SizedBox(
                                                height: laneHeight,
                                                child: ClipRect(
                                                  child: Padding(
                                                    padding:
                                                        const EdgeInsets.only(
                                                          bottom: 2.0,
                                                        ),
                                                    child: DawVelocityAndArticulationLane(
                                                      seq: activeSeq,
                                                      controller: controller,
                                                      horizontalScrollController:
                                                          _velocityHorizontalScroll,
                                                      horizontalZoom:
                                                          _resolveEffectiveHorizontalZoom(
                                                            context,
                                                            math.max(
                                                              80.0,
                                                              box.maxWidth -
                                                                  kPianoKeyboardColumnWidth,
                                                            ),
                                                            activeSeq
                                                                .steps
                                                                .length,
                                                          ),
                                                    ),
                                                  ),
                                                ),
                                              ),
                                            ],
                                          ],
                                        );
                                      },
                                    ),
                                  ),
                                ],
                              ),
                            ),
                          ),
                          if (_liveKeysDeckOpen)
                            PianoRollLiveKeyboardAndSynthDeck(
                              controller: controller,
                              sequence: activeSeq,
                              recordArmed: _liveRecordArmed,
                              onToggleRecordArm:
                                  () => setState(
                                    () => _liveRecordArmed = !_liveRecordArmed,
                                  ),
                            ),
                        ],
                      ],
                    );
                  },
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}
