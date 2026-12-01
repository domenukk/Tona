part of 'drum_and_euclidean_matrix_panel.dart';

/// Canonical 16-pad `DrumRack` specification (`C1`..`D#2`, MIDI `36..51`).
const List<({int midi, String noteName, String voiceName, int defaultChoke})>
kDrumRackPadSpecs =
    <({int midi, String noteName, String voiceName, int defaultChoke})>[
      (midi: 36, noteName: 'C1', voiceName: 'kick', defaultChoke: 0),
      (midi: 37, noteName: 'C#1', voiceName: 'rim', defaultChoke: 0),
      (midi: 38, noteName: 'D1', voiceName: 'snare', defaultChoke: 0),
      (midi: 39, noteName: 'D#1', voiceName: 'clap', defaultChoke: 0),
      (midi: 40, noteName: 'E1', voiceName: 'tom_lo', defaultChoke: 0),
      (midi: 41, noteName: 'F1', voiceName: 'tom_mid', defaultChoke: 0),
      (midi: 42, noteName: 'F#1', voiceName: 'hat_c', defaultChoke: 1),
      (midi: 43, noteName: 'G1', voiceName: 'tom_hi', defaultChoke: 0),
      (midi: 44, noteName: 'G#1', voiceName: 'shaker', defaultChoke: 1),
      (midi: 45, noteName: 'A1', voiceName: 'perc', defaultChoke: 0),
      (midi: 46, noteName: 'A#1', voiceName: 'hat_o', defaultChoke: 1),
      (midi: 47, noteName: 'B1', voiceName: 'conga_lo', defaultChoke: 0),
      (midi: 48, noteName: 'C2', voiceName: 'conga_hi', defaultChoke: 0),
      (midi: 49, noteName: 'C#2', voiceName: 'crash', defaultChoke: 0),
      (midi: 50, noteName: 'D2', voiceName: 'cowbell', defaultChoke: 0),
      (midi: 51, noteName: 'D#2', voiceName: 'ride', defaultChoke: 0),
    ];

/// Formats a raw `#groove_tag` (e.g. `'#straight'`, `'#swing62'`, `'#mpc_62'`)
/// into a clean, human-readable, brand-free label (`'Straight'`, `'Swing 62%'`) (`M40.8f`).
String formatGrooveTemplateLabel(String rawTag) {
  final clean = rawTag.trim().replaceFirst('#', '').toLowerCase();
  if (clean.isEmpty || clean == 'straight') return 'Straight';
  if (clean == 'swing62' || clean == 'mpc_62' || clean == 'mpc62') {
    return 'Swing 62%';
  }
  if (clean == 'arp16') return 'Arp 1/16';
  final words = clean
      .split('_')
      .where((String w) => w.isNotEmpty)
      .map(
        (String w) =>
            '${w[0].toUpperCase()}${w.length > 1 ? w.substring(1) : ''}',
      )
      .toList(growable: false);
  return words.isEmpty ? 'Straight' : words.join(' ');
}

/// Canonical `SPEC.md` §4 groove templates.
const List<String> kCanonicalGrooveTags = <String>[
  '#straight',
  '#vintage_swing',
  '#swing62',
  '#shuffle',
  '#funk',
  '#dilla',
  '#cumbia',
  '#french_touch',
  '#outrun',
  '#arp16',
  '#laidback',
];

/// Read-only UI projection of one pad inside a 16-pad `DrumRack` (`M39.8` / `M41.9`).
///
/// Projected directly from Rust `TonaDocumentLens.drumRacks` (`extract_drum_racks`).
@immutable
class DrumRackPadModel {
  const DrumRackPadModel({
    required this.padIndex,
    required this.midiNote,
    required this.noteName,
    required this.voiceName,
    this.samplePath,
    required this.chokeGroup,
    required this.gain,
    required this.pan,
    required this.tune,
    this.muted = false,
    this.soloed = false,
  });

  factory DrumRackPadModel.fromLens(DrumRackPadLens lens) => DrumRackPadModel(
    padIndex: lens.padIndex,
    midiNote: lens.midiNote,
    noteName: lens.noteName,
    voiceName: lens.voiceName,
    samplePath: lens.samplePath,
    chokeGroup: lens.chokeGroup,
    gain: lens.gain,
    pan: lens.pan,
    tune: lens.tune,
    muted: lens.muted,
    soloed: lens.soloed,
  );

  final int padIndex;
  final int midiNote;
  final String noteName;
  final String voiceName;
  final String? samplePath;
  final int chokeGroup;
  final double gain;
  final double pan;
  final double tune;
  final bool muted;
  final bool soloed;

  String get displayLabel {
    final sp = samplePath;
    if (sp != null && sp.isNotEmpty) {
      final base = sp.split('/').last;
      final dot = base.lastIndexOf('.');
      return dot > 0 ? base.substring(0, dot) : base;
    }
    return voiceName;
  }
}

/// Read-only UI projection of a single drum step (up to 8 bars / 128 steps, including flam).
@immutable
class ExtendedDrumStep {
  const ExtendedDrumStep({
    required this.stepIndex,
    required this.state,
    required this.velocity,
    required this.subdivision,
    required this.probability,
    required this.isFlam,
  });

  factory ExtendedDrumStep.fromCell(DrumStepCell cell) => ExtendedDrumStep(
    stepIndex: cell.stepIndex,
    state: cell.state,
    velocity: cell.velocity,
    subdivision: cell.subdivision,
    probability: cell.probability,
    isFlam: cell.isFlam,
  );

  final int stepIndex;
  final DrumStepState state;
  final double velocity;
  final int subdivision;
  final double probability;
  final bool isFlam;
}

/// Pure Rust-lens projection helpers for multi-bar drum patterns, flams, swing/groove,
/// and 16-pad `DrumRack` declarations (`M39.8` / `M41.9`). Zero `.vs` parsing or mutation in Dart.
abstract final class DrumSequencerCodec {
  /// Maps a canonical or alias drum voice name (e.g. `'snare'`, `'hat_o'`, `'kick'`) to its
  /// 16-pad `DrumRack` pad slot (`0..15`), or `null` if unknown (`M41.9`).
  static int? voiceNameToPadIndex(String rawVoice) {
    final clean = rawVoice.trim().replaceFirst('#', '').toLowerCase();
    return switch (clean) {
      'kick' || 'bd' => 0,
      'rim' || 'rimshot' => 1,
      'snare' || 'sd' => 2,
      'clap' || 'cp' => 3,
      'tom_lo' || 'tom_3' || 'tom3' || 'tom' => 4,
      'tom_mid' || 'tom_2' || 'tom2' => 5,
      'hat_c' || 'hat_closed' || 'closed_hat' || 'hats' || 'hat' || 'ch' => 6,
      'tom_hi' || 'tom_1' || 'tom1' => 7,
      'shaker' => 8,
      'perc' || 'percussion' => 9,
      'hat_o' || 'hat_open' || 'open_hat' || 'oh' => 10,
      'conga_lo' => 11,
      'conga_hi' || 'conga' => 12,
      'crash' => 13,
      'cowbell' || 'cb' || 'clave' => 14,
      'ride' => 15,
      _ => null,
    };
  }

  /// Resolves the active `DrumRack` identifier directly from Rust `TonaDocumentLens.drumRacks`.
  static String? resolveDrumRackId(
    TonaDocumentLens lens,
    String? selectedTrackId,
  ) {
    if (lens.drumRacks.isEmpty) return null;
    if (selectedTrackId != null && selectedTrackId.isNotEmpty) {
      final selLow = selectedTrackId.toLowerCase();
      for (final rack in lens.drumRacks) {
        if (rack.instrumentId.toLowerCase() == selLow) {
          return rack.instrumentId;
        }
      }
    }
    return lens.drumRacks.first.instrumentId;
  }

  /// Projects all 16 pads (`C1`..`D#2`) for [rackId] directly from Rust `TonaDocumentLens.drumRacks`.
  static List<DrumRackPadModel> drumRackPadsFromLens(
    TonaDocumentLens lens,
    String rackId,
  ) {
    final targetLow = rackId.trim().toLowerCase();
    for (final rack in lens.drumRacks) {
      if (rack.instrumentId.toLowerCase() == targetLow &&
          rack.pads.length == kDrumRackPadSpecs.length) {
        return rack.pads.map(DrumRackPadModel.fromLens).toList(growable: false);
      }
    }
    return <DrumRackPadModel>[
      for (int i = 0; i < kDrumRackPadSpecs.length; i++)
        DrumRackPadModel(
          padIndex: i,
          midiNote: kDrumRackPadSpecs[i].midi,
          noteName: kDrumRackPadSpecs[i].noteName,
          voiceName: kDrumRackPadSpecs[i].voiceName,
          chokeGroup: kDrumRackPadSpecs[i].defaultChoke,
          gain: 1.0,
          pan: 0.0,
          tune: 0.5,
        ),
    ];
  }

  /// Returns `true` when [pad] is audible given pad-level `muted` and `soloed` states across [allPads].
  static bool isPadAudible(
    DrumRackPadModel pad,
    List<DrumRackPadModel> allPads,
  ) {
    if (pad.muted) return false;
    final anySolo = allPads.any((DrumRackPadModel p) => p.soloed);
    return !anySolo || pad.soloed;
  }

  /// Projects all drum steps (up to 128 steps / 8 bars, including flams) directly from Rust `DrumPatternLens`.
  static List<ExtendedDrumStep> extendedStepsFromLens(
    DrumPatternLens pattern,
  ) => pattern.steps.map(ExtendedDrumStep.fromCell).toList(growable: false);

  /// Reads per-pattern `.swing(amt)` directly from Rust `DrumPatternLens`.
  static double patternSwingFromLens(DrumPatternLens pattern) =>
      (pattern.swing ?? 0.0).clamp(0.0, 1.0);

  /// Reads the active groove template tag directly from Rust `TonaDocumentLens`.
  static String grooveTemplateFromLens(
    TonaDocumentLens lens,
    DrumPatternLens? activePattern,
  ) {
    final patGroove = activePattern?.groove;
    if (patGroove != null && patGroove.isNotEmpty) return patGroove;
    for (final p in lens.drumPatterns) {
      if (p.groove != null && p.groove!.isNotEmpty) return p.groove!;
    }
    return '#straight';
  }

  /// Computes canonical Bjorklund Euclidean step cells matching Rust `generate_euclidean_rhythm` + `rotate_right` (`M41.10c`).
  static List<DrumStepCell> computeBjorklundSteps({
    required int hits,
    required int steps,
    int rotation = 0,
  }) {
    final n = steps.clamp(1, 64);
    final k = hits.clamp(0, n);
    final rot = ((rotation % n) + n) % n;
    bool baseHit(int i) => k >= n || (k > 0 && (i * k) % n < k);
    return List<DrumStepCell>.generate(n, (int idx) {
      final hit = baseHit(rot == 0 ? idx : (idx - rot + n) % n);
      return DrumStepCell(
        stepIndex: idx,
        state: hit ? DrumStepState.hit : DrumStepState.off,
        velocity: hit ? 0.85 : 0.0,
        subdivision: 1,
        probability: 1.0,
      );
    }, growable: false);
  }
}

final Expando<Map<String, (int, int, int)>> _liveEuclidScrubTupleExpando =
    Expando<Map<String, (int, int, int)>>('drumEuclidScrub');

/// Rust SSOT per-pad Mute (`M`) and Solo (`S`) dispatchers on [TonaStudioController] (`M41.9`).
extension TonaStudioControllerDrumRackPadMuteSoloExt on TonaStudioController {
  /// Updates per-pad `muted` and/or `soloed` state on `DrumRack` [rackId] via Rust `set_drum_rack_pad_mute_solo`.
  void setDrumRackPadMuteSolo({
    required String rackId,
    required int padIndex,
    bool? muted,
    bool? soloed,
  }) {
    if (rackId.trim().isEmpty || padIndex < 0 || padIndex >= 16) return;
    final pads = DrumSequencerCodec.drumRackPadsFromLens(lens, rackId);
    final cur = pads[padIndex];
    final nextMute = muted ?? cur.muted;
    final nextSolo = soloed ?? cur.soloed;
    detailEditor.dispatchCommand(<String, dynamic>{
      'cmd': 'bake_punch_in_fx',
      'target_id': rackId,
      'fx_method': 'set_drum_rack_pad_mute_solo',
      'args_code': 'pad_index=$padIndex,muted=$nextMute,soloed=$nextSolo',
    });
  }

  /// Toggles per-pad Mute (`M`) on `DrumRack` [rackId] pad [padIndex].
  void toggleDrumRackPadMute({required String rackId, required int padIndex}) {
    final pads = DrumSequencerCodec.drumRackPadsFromLens(lens, rackId);
    if (padIndex < 0 || padIndex >= pads.length) return;
    setDrumRackPadMuteSolo(
      rackId: rackId,
      padIndex: padIndex,
      muted: !pads[padIndex].muted,
    );
  }

  /// Toggles per-pad Solo (`S`) on `DrumRack` [rackId] pad [padIndex].
  void toggleDrumRackPadSolo({required String rackId, required int padIndex}) {
    final pads = DrumSequencerCodec.drumRackPadsFromLens(lens, rackId);
    if (padIndex < 0 || padIndex >= pads.length) return;
    setDrumRackPadMuteSolo(
      rackId: rackId,
      padIndex: padIndex,
      soloed: !pads[padIndex].soloed,
    );
  }

  /// Scrubs Drum Matrix Euclidean `(hits, steps, rotate)` live on integer tuple changes without mid-drag `.vs` commits (`M41.10c`).
  void scrubDrumEuclideanLive({
    required int patternIndex,
    required String instrumentId,
    String? sectionName,
    required int hits,
    required int steps,
    int rotate = 0,
  }) {
    final s = steps.clamp(1, 32);
    final h = hits.clamp(0, s);
    final r = rotate.clamp(0, s - 1);
    final map =
        _liveEuclidScrubTupleExpando[this] ??= <String, (int, int, int)>{};
    final key = '$patternIndex::$instrumentId::${sectionName ?? ''}';
    final nextTuple = (h, s, r);
    if (map[key] == nextTuple) return;
    map[key] = nextTuple;
    final cells = DrumSequencerCodec.computeBjorklundSteps(
      hits: h,
      steps: s,
      rotation: r,
    );
    final cleanSec = (sectionName ?? '').replaceAll('#', '').trim();
    DrumPatternLens buildLive(DrumPatternLens? p) => DrumPatternLens(
      patternIndex: p?.patternIndex ?? 0,
      instrumentId: p?.instrumentId ?? instrumentId.trim(),
      methodName: 'euclid',
      sectionName: p?.sectionName ?? (cleanSec.isEmpty ? 'global' : cleanSec),
      euclideanHits: h,
      euclideanSteps: s,
      swing: p?.swing,
      groove: p?.groove,
      callSpan:
          p?.callSpan ??
          const SourceByteSpan(startByte: 0, endByte: 0, line: 0, column: 0),
      steps: cells,
    );
    final updatedPatterns = <DrumPatternLens>[
      for (final p in lens.drumPatterns)
        p.patternIndex == patternIndex ? buildLive(p) : p,
      if (patternIndex < 0 && instrumentId.trim().isNotEmpty) buildLive(null),
    ];
    syncLiveLookaheadLensSchedule(
      lens.copyWith(drumPatterns: updatedPatterns),
      activeSection: cleanSec.isNotEmpty ? cleanSec : null,
    );
  }

  void clearDrumEuclideanLiveScrubCache({
    required int patternIndex,
    required String instrumentId,
    String? sectionName,
  }) {
    _liveEuclidScrubTupleExpando[this]?.remove(
      '$patternIndex::$instrumentId::${sectionName ?? ''}',
    );
  }
}

class _EuclideanDeferredCommitSlider extends StatefulWidget {
  const _EuclideanDeferredCommitSlider({
    required this.sliderKey,
    required this.min,
    required this.max,
    required this.divisions,
    required this.value,
    required this.activeColor,
    required this.inactiveColor,
    required this.onCommit,
    this.onScrub,
    this.onScrubEnd,
  });

  final Key sliderKey;
  final double min;
  final double max;
  final int? divisions;
  final double value;
  final Color activeColor;
  final Color inactiveColor;
  final ValueChanged<double>? onCommit;
  final ValueChanged<double>? onScrub;
  final VoidCallback? onScrubEnd;

  @override
  State<_EuclideanDeferredCommitSlider> createState() =>
      _EuclideanDeferredCommitSliderState();
}

class _EuclideanDeferredCommitSliderState
    extends State<_EuclideanDeferredCommitSlider> {
  double? _dragValue;
  bool _isDragging = false;

  @override
  Widget build(BuildContext context) {
    final cb = widget.onCommit;
    return Slider(
      key: widget.sliderKey,
      min: widget.min,
      max: widget.max,
      divisions: widget.divisions,
      value: (_dragValue ?? widget.value).clamp(widget.min, widget.max),
      activeColor: widget.activeColor,
      inactiveColor: widget.inactiveColor,
      onChangeStart:
          cb == null
              ? null
              : (double v) {
                if (mounted) {
                  setState(() {
                    _isDragging = true;
                    _dragValue = v;
                  });
                }
              },
      onChanged:
          cb == null
              ? null
              : (double v) {
                if (mounted) setState(() => _dragValue = v);
                if (_isDragging) {
                  widget.onScrub?.call(v);
                } else {
                  cb(v);
                }
              },
      onChangeEnd:
          cb == null
              ? null
              : (double v) {
                final wasDrag = _isDragging;
                if (mounted) {
                  setState(() {
                    _isDragging = false;
                    _dragValue = null;
                  });
                }
                widget.onScrubEnd?.call();
                if (wasDrag) cb(v);
              },
    );
  }
}

/// Shared fluid, borderless action pill button used across the Piano Roll and Drum Matrix toolbars.
class SequencerActionPillButton extends StatelessWidget {
  const SequencerActionPillButton({
    required this.label,
    required this.onTap,
    this.icon,
    this.accentColor,
    this.backgroundColor,
    this.tooltip,
    this.semanticLabel,
    this.fixedWidth,
    this.horizontalPadding,
    this.iconSize,
    super.key,
  });

  final String label;
  final VoidCallback onTap;
  final TonaIcon? icon;
  final Color? accentColor;
  final Color? backgroundColor;
  final String? tooltip;
  final String? semanticLabel;
  final double? fixedWidth;
  final double? horizontalPadding;
  final double? iconSize;

  @override
  Widget build(BuildContext context) {
    final scope = StudioThemeScope.maybeOf(context);
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[scope?.themeManager]),
      builder: (BuildContext context, _) {
        final studioTheme = StudioThemeScope.resolveEffective(context);
        final isLightMode =
            studioTheme.mode == StudioThemeMode.abletonLight ||
            studioTheme.background.computeLuminance() > 0.45;
        final isHighlighted =
            accentColor != null &&
            accentColor != AppConstants.secondaryText &&
            accentColor != AppConstants.mutedText;
        final rawTextColor =
            !isHighlighted ? studioTheme.secondaryText : accentColor!;
        final textColor =
            (isLightMode &&
                    isHighlighted &&
                    rawTextColor.computeLuminance() > 0.22)
                ? Color.lerp(rawTextColor, const Color(0xFF0F172A), 0.58)!
                : rawTextColor;
        final resolvedIcon =
            (icon == TonaIcon.refresh &&
                    (label == 'Euclid' || label == 'Steps'))
                ? TonaIcon.euclidRing
                : icon;
        final Widget button = Semantics(
          button: true,
          label:
              semanticLabel ??
              tooltip ??
              (label.isNotEmpty ? label : resolvedIcon?.semanticLabel),
          child: MouseRegion(
            cursor: SystemMouseCursors.click,
            child: Material(
              color: Colors.transparent,
              child: InkWell(
                mouseCursor: SystemMouseCursors.click,
                onTap: onTap,
                borderRadius: BorderRadius.circular(5.0),
                hoverColor: (isLightMode
                        ? const Color(0xFF0369A1)
                        : AppConstants.accentCyan)
                    .withValues(alpha: 0.15),
                child: Container(
                  key: Key('seq_action_pill_badge_$label'),
                  width: fixedWidth,
                  height: 24.0,
                  constraints: BoxConstraints(
                    minWidth: fixedWidth ?? 24.0,
                    minHeight: 24.0,
                  ),
                  padding: EdgeInsets.symmetric(
                    horizontal:
                        horizontalPadding ??
                        (fixedWidth != null
                            ? 3.0
                            : (label.isEmpty ? 5.0 : 6.0)),
                  ),
                  decoration: BoxDecoration(
                    color:
                        isHighlighted
                            ? textColor.withValues(alpha: 0.16)
                            : (backgroundColor ??
                                studioTheme.interactiveSurface),
                    borderRadius: BorderRadius.circular(5.0),
                    border:
                        isHighlighted
                            ? Border.all(
                              color: textColor.withValues(alpha: 0.65),
                              width: 0.8,
                            )
                            : null,
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        if (resolvedIcon != null) ...<Widget>[
                          TonaSvgIcon(
                            resolvedIcon,
                            size: iconSize ?? 12.0,
                            color: textColor,
                          ),
                          if (label.isNotEmpty) const SizedBox(width: 2.5),
                        ],
                        if (label.isNotEmpty)
                          Text(
                            label,
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              height: 1.0,
                              color: textColor,
                              fontWeight: FontWeight.w700,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                            ),
                          ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ),
        );
        return (tooltip != null && tooltip!.isNotEmpty)
            ? Tooltip(message: tooltip!, child: button)
            : button;
      },
    );
  }
}
