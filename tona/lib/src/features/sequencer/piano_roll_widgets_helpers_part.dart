part of 'piano_roll_widgets.dart';

/// Vertical piano keyboard column that supports slide-to-play (glissando) while
/// holding a mouse button or touch pointer across pitch rows.
class PianoRollKeyboardGlissandoColumn extends StatefulWidget {
  const PianoRollKeyboardGlissandoColumn({
    required this.controller,
    required this.instrumentId,
    required this.rowPitches,
    required this.rowHeight,
    required this.child,
    super.key,
  });

  final TonaStudioController controller;
  final String instrumentId;
  final List<PianoRollPitch> rowPitches;
  final double rowHeight;
  final Widget child;

  @override
  State<PianoRollKeyboardGlissandoColumn> createState() =>
      _PianoRollKeyboardGlissandoColumnState();
}

class _PianoRollKeyboardGlissandoColumnState
    extends State<PianoRollKeyboardGlissandoColumn> {
  final Map<int, String> _activeNoteByPointer = <int, String>{};

  String? _pitchAtLocalY(double dy) {
    final pitches = widget.rowPitches;
    if (pitches.isEmpty || widget.rowHeight <= 0.0) return null;
    final row = (dy / widget.rowHeight).floor().clamp(0, pitches.length - 1);
    return pitches[row].noteName;
  }

  void _triggerForPointer(
    int pointer,
    double dy, {
    required bool isInitialDown,
  }) {
    final nextNote = _pitchAtLocalY(dy);
    if (nextNote == null) return;
    final prevNote = _activeNoteByPointer[pointer];
    if (!isInitialDown && prevNote == nextNote) return;
    _activeNoteByPointer[pointer] = nextNote;
    if (prevNote != null &&
        prevNote != nextNote &&
        !_activeNoteByPointer.containsValue(prevNote)) {
      widget.controller.webAudio.noteOff(prevNote);
    }
    widget.controller.auditionNote(
      instrumentId: widget.instrumentId,
      noteName: nextNote,
    );
  }

  void _releasePointer(int pointer) {
    final prevNote = _activeNoteByPointer.remove(pointer);
    if (prevNote != null && !_activeNoteByPointer.containsValue(prevNote)) {
      widget.controller.webAudio.noteOff(prevNote);
    }
  }

  @override
  void dispose() {
    for (final note in _activeNoteByPointer.values.toSet()) {
      widget.controller.webAudio.noteOff(note);
    }
    _activeNoteByPointer.clear();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return Listener(
      behavior: HitTestBehavior.translucent,
      onPointerDown:
          (PointerDownEvent e) => _triggerForPointer(
            e.pointer,
            e.localPosition.dy,
            isInitialDown: true,
          ),
      onPointerMove: (PointerMoveEvent e) {
        if (e.down && _activeNoteByPointer.containsKey(e.pointer)) {
          _triggerForPointer(
            e.pointer,
            e.localPosition.dy,
            isInitialDown: false,
          );
        }
      },
      onPointerUp: (PointerUpEvent e) => _releasePointer(e.pointer),
      onPointerCancel: (PointerCancelEvent e) => _releasePointer(e.pointer),
      child: widget.child,
    );
  }
}

/// Sustained note continuation tail bar (`──▶ Note`) for `:dur > 1` or `-` ties.
class DawSustainedTailBar extends StatelessWidget {
  const DawSustainedTailBar({required this.pitchName, super.key});

  final String pitchName;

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
        final tealColor =
            isLight ? const Color(0xFF0F766E) : AppConstants.accentTeal;
        return Container(
          margin: const EdgeInsets.only(right: 2.0),
          decoration: BoxDecoration(
            color: tealColor.withValues(alpha: isLight ? 0.18 : 0.30),
            borderRadius: const BorderRadius.only(
              topRight: Radius.circular(4.0),
              bottomRight: Radius.circular(4.0),
            ),
            border: Border.all(color: tealColor, width: 0.8),
          ),
          child: Center(
            widthFactor: 1.0,
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                TonaSvgIcon(
                  TonaIcon.followPlayhead,
                  size: 10.0,
                  color: tealColor,
                ),
                const SizedBox(width: 2.0),
                Flexible(
                  child: OverflowBox(
                    minHeight: 0.0,
                    maxHeight: 20.0,
                    alignment: Alignment.center,
                    child: Text(
                      pitchName,
                      maxLines: 1,
                      overflow: TextOverflow.visible,
                      textHeightBehavior: const TextHeightBehavior(
                        applyHeightToFirstAscent: false,
                        applyHeightToLastDescent: false,
                      ),
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        height: 1.0,
                        fontWeight: FontWeight.w700,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                        color: tealColor,
                      ),
                    ),
                  ),
                ),
              ],
            ),
          ),
        );
      },
    );
  }
}

/// Multi-track sibling ghost note overlay pill (`lead·C5`, `sub·C2`).
class DawGhostNotePill extends StatelessWidget {
  const DawGhostNotePill({
    required this.instrumentId,
    required this.pitchName,
    super.key,
  });

  final String instrumentId;
  final String pitchName;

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
        final ghostColor = (isLight
                ? const Color(0xFF6D28D9)
                : AppConstants.accentLavender)
            .withValues(alpha: 0.85);
        return LayoutBuilder(
          builder: (BuildContext context, BoxConstraints box) {
            final bool isNarrow = box.maxWidth < 54.0;
            final String firstToken =
                instrumentId.contains('_')
                    ? instrumentId.split('_').first
                    : instrumentId;
            final String compactInst =
                box.maxWidth < 96.0
                    ? (firstToken.length > 4
                        ? firstToken.substring(0, 4)
                        : firstToken)
                    : (instrumentId.length > 7 ? firstToken : instrumentId);
            final String label =
                isNarrow ? compactInst : '$compactInst·$pitchName';
            return Align(
              alignment: Alignment.centerLeft,
              widthFactor: 1.0,
              heightFactor: 1.0,
              child: Container(
                key: Key(
                  'piano_roll_ghost_note_badge_${instrumentId}_$pitchName',
                ),
                height: 18.0,
                decoration: BoxDecoration(
                  color: Colors.transparent,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(color: Colors.transparent, width: 0.8),
                ),
                padding: EdgeInsets.symmetric(horizontal: isNarrow ? 2.5 : 4.0),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    label,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w600,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color: ghostColor,
                    ),
                  ),
                ),
              ),
            );
          },
        );
      },
    );
  }
}

const List<String> _kPitchClassNames = <String>[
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

/// Generates the canonical full C0–C8 pitch range (MIDI 108 down to 12 inclusive, 97 notes).
List<PianoRollPitch> generateC0ToC8PitchRange() {
  return <PianoRollPitch>[
    for (int midi = 108; midi >= 12; midi--)
      PianoRollPitch(
        noteName: '${_kPitchClassNames[midi % 12]}${(midi ~/ 12) - 1}',
        midi: midi,
        freqHz: (440.0 * math.pow(2.0, (midi - 69) / 12.0)).toDouble(),
      ),
  ];
}

/// Computes the effective list of row pitches to display in the Piano Roll,
/// respecting [foldToScale], [foldToActiveNotes], and full C0–C8 (MIDI 12–108).
List<PianoRollPitch> computePianoRollEffectivePitches({
  required bool foldToScale,
  required bool foldToActiveNotes,
  required MelodicSequenceLens? sequence,
  required List<PianoRollPitch> scalePitches,
  required List<PianoRollPitch> chromaticPitches,
}) {
  if (foldToActiveNotes && sequence != null) {
    final activeMap = <int, PianoRollPitch>{};
    for (final step in sequence.steps) {
      if (step.isRest || step.isTie) continue;
      for (final p in step.pitches) {
        if (p.midi >= 12 && p.midi <= 108) activeMap[p.midi] = p;
      }
    }
    if (activeMap.isNotEmpty) {
      return activeMap.values.toList(
        growable: false,
      )..sort((PianoRollPitch a, PianoRollPitch b) => b.midi.compareTo(a.midi));
    }
  }
  if (foldToScale) {
    final filtered = scalePitches
        .where((PianoRollPitch p) => p.midi >= 12 && p.midi <= 108)
        .toList(growable: false)
      ..sort((PianoRollPitch a, PianoRollPitch b) => b.midi.compareTo(a.midi));
    if (filtered.isNotEmpty) return filtered;
  }
  final chrom = chromaticPitches
      .where((PianoRollPitch p) => p.midi >= 12 && p.midi <= 108)
      .toList(growable: false)
    ..sort((PianoRollPitch a, PianoRollPitch b) => b.midi.compareTo(a.midi));
  return chrom.length >= 97 ? chrom : generateC0ToC8PitchRange();
}

/// Computes an initial vertical scroll offset centering the active sequence's
/// note register within [viewportHeight].
double computePianoRollInitialScrollOffset({
  required MelodicSequenceLens seq,
  required List<PianoRollPitch> rowPitches,
  required double rowHeight,
  required double viewportHeight,
}) {
  if (rowPitches.isEmpty || viewportHeight <= 0.0) return 0.0;
  final maxScroll = math.max(
    0.0,
    rowPitches.length * rowHeight - viewportHeight,
  );
  int minIdx = rowPitches.length;
  int maxIdx = -1;
  for (final step in seq.steps) {
    if (step.isRest || step.isTie) continue;
    for (final p in step.pitches) {
      final idx = rowPitches.indexWhere(
        (PianoRollPitch rp) => rp.midi == p.midi,
      );
      if (idx >= 0) {
        if (idx < minIdx) minIdx = idx;
        if (idx > maxIdx) maxIdx = idx;
      }
    }
  }
  if (maxIdx < minIdx) {
    final instLower = seq.instrumentId.toLowerCase();
    final isBassRegister =
        instLower.contains('bass') ||
        instLower.contains('sub') ||
        instLower.contains('808');
    final targetMidi = isBassRegister ? 45 : 60;
    final anchorIdx = rowPitches.indexWhere(
      (PianoRollPitch rp) => rp.midi <= targetMidi,
    );
    if (anchorIdx < 0) return 0.0;
    minIdx = anchorIdx;
    maxIdx = anchorIdx;
  }
  final centerY = ((minIdx + maxIdx) * 0.5 + 0.5) * rowHeight;
  final raw = (centerY - viewportHeight * 0.5).clamp(0.0, maxScroll);
  if (rowHeight > 0.0 && maxIdx > minIdx) {
    final visibleRows = (viewportHeight / rowHeight).floor();
    if (maxIdx - minIdx + 1 <= visibleRows) {
      return (minIdx * rowHeight).clamp(0.0, maxScroll);
    }
  }
  return raw;
}

/// Transposes a pitch name by [semitones], clamped to MIDI 12..108.
String transposePitchName(String noteName, int semitones) {
  final clean = _stripParentheses(noteName).trim();
  if (clean.length < 2) return clean;
  final c0 = clean.codeUnitAt(0);
  final upper = (c0 >= 0x61 && c0 <= 0x67) ? (c0 - 32) : c0;
  if (upper < 0x41 || upper > 0x47) return clean;
  final hasAcc = clean.codeUnitAt(1) == 0x23 || clean.codeUnitAt(1) == 0x62;
  final octStr = clean.substring(hasAcc ? 2 : 1);
  final oct = int.tryParse(octStr);
  if (oct == null) return clean;
  final pcStr = '${String.fromCharCode(upper)}${hasAcc ? clean[1] : ''}';
  final pc = switch (pcStr) {
    'C#' || 'Db' => 1,
    'D' => 2,
    'D#' || 'Eb' => 3,
    'E' => 4,
    'F' => 5,
    'F#' || 'Gb' => 6,
    'G' => 7,
    'G#' || 'Ab' => 8,
    'A' => 9,
    'A#' || 'Bb' => 10,
    'B' => 11,
    _ => 0,
  };
  final newMidi = ((oct + 1) * 12 + pc + semitones).clamp(12, 108);
  return '${_kPitchClassNames[newMidi % 12]}${(newMidi ~/ 12) - 1}';
}
