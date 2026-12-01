import 'dart:async';

import 'package:flutter/material.dart';

import '../../core/bridge/tona_studio_controller.dart';
import '../../core/constants/app_constants.dart';
import '../../core/icons/tona_icons.dart';
import '../../core/widgets/phosphor_primitives.dart';
import '../preferences/theme_manager.dart';
import 'chord_assist_engine.dart';
import 'keyboard_midi_input_router.dart';
import 'midi_models.dart';

/// Curated canonical generator expressions cycled by the 1-click Preset Shuffle button.
const List<String> kShuffleGeneratorPresets = <String>[
  'PolySynth(waveform: #tine_piano, cutoff: 4.5khz)',
  'PolySynth(waveform: #pad, unison: 0.72, attack: 90ms, cutoff: 2.8khz)',
  'PolySynth(waveform: #saw, unison: 0.65, cutoff: 2.4khz, res: 0.18)',
  'PolySynth(waveform: #pluck, decay: 260ms, sustain: 0.15, cutoff: 4.8khz)',
  'PolySynth(waveform: #strings, attack: 140ms, release: 420ms, cutoff: 3.6khz)',
  'Fm(algo: 3, index: 2.1, decay: 380ms)',
  'Synth(cutoff: 1.9khz, res: 0.24, hold: 30ms, decay: 260ms)',
  'PolySynth(waveform: #vibes, decay: 650ms, sustain: 0.12)',
  'PolySynth(waveform: #horns, attack: 55ms, cutoff: 3.2khz)',
];

/// Compact Orchid-inspired one-finger Chord-Assist performance bar with backlit matte keycaps,
/// recessed `#070707` OLED chord readout, dark charcoal 1-octave trigger bed with glowing split
/// rails, continuous `Voicing` bar, `Key Lock`, `Bass` split, and canonical `.tona` insertion.
class ChordAssistDockBar extends StatefulWidget {
  const ChordAssistDockBar({
    super.key,
    required this.controller,
    required this.studioTheme,
    required this.chordAssist,
  });

  final TonaStudioController controller;
  final StudioThemeData studioTheme;
  final ChordAssistController chordAssist;

  @override
  State<ChordAssistDockBar> createState() => _ChordAssistDockBarState();
}

class _ChordAssistDockBarState extends State<ChordAssistDockBar> {
  static const List<(String, int, bool)> _octaveKeys = <(String, int, bool)>[
    ('C', 0, false),
    ('C#', 1, true),
    ('D', 2, false),
    ('Eb', 3, true),
    ('E', 4, false),
    ('F', 5, false),
    ('F#', 6, true),
    ('G', 7, false),
    ('Ab', 8, true),
    ('A', 9, false),
    ('Bb', 10, true),
    ('B', 11, false),
  ];

  static const List<(String, double)> _bassVoicingPresets = <(String, double)>[
    ('-2o', -2.0),
    ('-1o', -1.0),
    ('/3', 0.7),
    ('/5', 1.6),
  ];

  int? _heldTouchSemitone;
  int? _activeTouchPointerId;
  List<int> _heldTouchNotes = const <int>[];

  bool get _isLightTheme =>
      widget.studioTheme.mode == StudioThemeMode.abletonLight ||
      widget.studioTheme.background.computeLuminance() > 0.45;

  String _bassVoicingLabel(double value) {
    if (value < -1.25) return '-2o';
    if (value <= 0.0) return '-1o';
    if (value < 1.05) return '/3';
    return '/5';
  }

  void _cycleBassVoicing(ChordAssistController ca) {
    final currentLabel = _bassVoicingLabel(ca.bassVoicing);
    final idx = _bassVoicingPresets.indexWhere(
      ((String, double) entry) => entry.$1 == currentLabel,
    );
    final next = _bassVoicingPresets[(idx + 1) % _bassVoicingPresets.length];
    ca.setBassVoicing(next.$2);
  }

  @override
  void didUpdateWidget(covariant ChordAssistDockBar oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      _releaseTouchChord(
        targetController: oldWidget.controller,
        fromDispose: true,
      );
    }
  }

  @override
  void dispose() {
    _releaseTouchChord(fromDispose: true);
    super.dispose();
  }

  void _triggerTouchChord(int semitone, int pointerId) {
    _releaseTouchChord();
    final ctrl = widget.controller;
    if (ctrl.lens.root.isNotEmpty) {
      widget.chordAssist.syncSongKey(ctrl.lens.root, ctrl.lens.scale);
    }
    final router = KeyboardMidiInputRouter.instance;
    final baseOctave = (router.currentOctave + 1).clamp(2, 6);
    final rootMidi = (baseOctave * 12 + semitone).clamp(0, 127);
    final resolved = widget.chordAssist.resolveTrigger(rootMidi);
    final notes = resolved.allMidiNotes;
    setState(() {
      _heldTouchSemitone = semitone;
      _activeTouchPointerId = pointerId;
      _heldTouchNotes = notes;
    });
    for (final midi in notes) {
      ctrl.playPreviewNote(
        pitch: midi,
        velocity: 0.85,
        noteName: MidiNote.midiToNoteName(midi),
        freqHz: MidiNote.midiToFrequency(midi),
      );
    }
  }

  void _releaseTouchChord({
    TonaStudioController? targetController,
    bool fromDispose = false,
  }) {
    if (_heldTouchNotes.isEmpty) return;
    final notes = _heldTouchNotes;
    final ctrl = targetController ?? widget.controller;
    _heldTouchNotes = const <int>[];
    _heldTouchSemitone = null;
    _activeTouchPointerId = null;
    if (fromDispose) {
      scheduleMicrotask(() {
        if (ctrl.isDisposed) return;
        for (final midi in notes) {
          ctrl.stopPreviewNote(
            pitch: midi,
            noteName: MidiNote.midiToNoteName(midi),
          );
        }
      });
      return;
    }
    for (final midi in notes) {
      ctrl.stopPreviewNote(
        pitch: midi,
        noteName: MidiNote.midiToNoteName(midi),
      );
    }
    if (mounted) {
      setState(() {});
    }
  }

  void _insertLastChordIntoPattern() {
    final resolved = widget.chordAssist.lastResolvedChord;
    if (resolved == null) return;
    final ctrl = widget.controller;
    final seqs = ctrl.lens.melodicSequences;
    if (seqs.isEmpty) return;
    final selectedInst = ctrl.selectedInstrumentId?.toLowerCase();
    var seqIdx = ctrl.selectedMelodicSequenceIndex;
    if (selectedInst != null) {
      final matching = seqs.indexWhere(
        (s) => s.instrumentId.toLowerCase() == selectedInst,
      );
      if (matching >= 0) {
        seqIdx = matching;
      }
    }
    seqIdx = seqIdx.clamp(0, seqs.length - 1);
    final stepCount = seqs[seqIdx].steps.length.clamp(1, 64);
    final stepIdx = ctrl.detailEditor.selectedPianoRollStepIndex.clamp(
      0,
      stepCount - 1,
    );
    ctrl.updatePianoRollStep(
      seqIndex: seqIdx,
      stepIndex: stepIdx,
      noteNames: <String>[resolved.symbol],
    );
    ctrl.detailEditor.selectPianoRollStep((stepIdx + 1) % stepCount);
  }

  Widget _buildKeycap({
    required Key key,
    required String label,
    required bool active,
    required Color activeColor,
    required VoidCallback onTap,
    String? shortcutHint,
  }) {
    final st = widget.studioTheme;
    final darkFill =
        active
            ? activeColor.withValues(alpha: 0.90)
            : (_isLightTheme ? st.interactiveSurface : const Color(0xFF1F1D19));
    final textColor =
        active
            ? const Color(0xFF121110)
            : (_isLightTheme ? st.primaryText : const Color(0xFFB5ADA0));
    return Tooltip(
      message: shortcutHint != null ? '$label ($shortcutHint)' : label,
      child: InkWell(
        key: key,
        borderRadius: BorderRadius.circular(5.0),
        onTap: onTap,
        child: Container(
          height: 24.0,
          padding: const EdgeInsets.symmetric(horizontal: 7.0),
          alignment: Alignment.center,
          decoration: BoxDecoration(
            color: darkFill,
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(
              color:
                  active
                      ? PhosphorStyle.phosphorAmberCore.withValues(alpha: 0.65)
                      : st.border.withValues(alpha: 0.55),
              width: 0.8,
            ),
            boxShadow: PhosphorStyle.backlitGlow(
              color: activeColor,
              active: active,
              isLightTheme: _isLightTheme,
              blurRadius: 10.0,
              alpha: 0.32,
            ),
          ),
          child: Text(
            label,
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 10.0,
              height: 1.0,
              fontWeight: active ? FontWeight.w800 : FontWeight.w600,
              color: textColor,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final st = widget.studioTheme;
    final ca = widget.chordAssist;
    return ListenableBuilder(
      listenable: ca,
      builder: (BuildContext context, Widget? child) {
        final normalizedVoicing = ((ca.voicing + 1.0) * 0.5).clamp(0.0, 1.0);
        return Container(
          key: const Key('chord_assist_dock_bar'),
          padding: const EdgeInsets.symmetric(horizontal: 8.0, vertical: 5.0),
          decoration: BoxDecoration(
            color: _isLightTheme ? st.surface : const Color(0xFF141311),
            border: Border(
              bottom: BorderSide(
                color: st.divider.withValues(alpha: 0.65),
                width: 0.8,
              ),
            ),
          ),
          child: SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                PhosphorOledWell(
                  key: const Key('chord_assist_oled_readout'),
                  text: ca.lastChordSymbol,
                  width: 72.0,
                  height: 24.0,
                  isActive: ca.lastChordSymbol != '—',
                ),
                const SizedBox(width: 8.0),
                for (final (idx, q)
                    in ChordAssistQuality.values.indexed) ...<Widget>[
                  _buildKeycap(
                    key: Key('chord_assist_quality_${q.name}'),
                    label: q.label,
                    active: ca.explicitQuality == q,
                    activeColor: PhosphorStyle.phosphorAmber,
                    shortcutHint: '${idx + 1}',
                    onTap: () => ca.toggleQuality(q),
                  ),
                  const SizedBox(width: 3.0),
                ],
                const SizedBox(width: 4.0),
                for (final (ext, hint)
                    in const <(ChordAssistExtension, String)>[
                      (ChordAssistExtension.sixth, 'Q'),
                      (ChordAssistExtension.minor7, 'R'),
                      (ChordAssistExtension.major7, 'V'),
                      (ChordAssistExtension.ninth, 'B'),
                    ]) ...<Widget>[
                  _buildKeycap(
                    key: Key('chord_assist_ext_${ext.name}'),
                    label: ext.label,
                    active: ca.extension == ext,
                    activeColor: PhosphorStyle.phosphorAmber,
                    shortcutHint: hint,
                    onTap: () => ca.toggleExtension(ext),
                  ),
                  const SizedBox(width: 3.0),
                ],
                const SizedBox(width: 6.0),
                _buildKeycap(
                  key: const Key('chord_assist_key_lock_btn'),
                  label: 'Key',
                  active: ca.keyLock,
                  activeColor: st.accentCyan,
                  shortcutHint: 'Diatonic Key Lock',
                  onTap: () => ca.setKeyLock(!ca.keyLock),
                ),
                const SizedBox(width: 3.0),
                _buildKeycap(
                  key: const Key('chord_assist_bass_split_btn'),
                  label: 'Bass',
                  active: ca.bassSplit,
                  activeColor: PhosphorStyle.phosphorCoral,
                  shortcutHint: 'Root-Following Bass Split',
                  onTap: () => ca.setBassSplit(!ca.bassSplit),
                ),
                if (ca.bassSplit) ...<Widget>[
                  const SizedBox(width: 3.0),
                  _buildKeycap(
                    key: const Key('chord_assist_bass_inv_btn'),
                    label: _bassVoicingLabel(ca.bassVoicing),
                    active: ca.bassVoicing > 0.0,
                    activeColor: PhosphorStyle.phosphorCoral,
                    shortcutHint: 'Cycle Bass Voicing / Slash Inversion',
                    onTap: () => _cycleBassVoicing(ca),
                  ),
                ],
                const SizedBox(width: 8.0),
                GestureDetector(
                  key: const Key('chord_assist_voicing_bar'),
                  behavior: HitTestBehavior.opaque,
                  onHorizontalDragUpdate: (DragUpdateDetails d) {
                    ca.setVoicing(ca.voicing + d.delta.dx / 42.0);
                  },
                  onDoubleTap: () => ca.setVoicing(0.0),
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      Text(
                        'VOICE ${(ca.voicing * 100).round()}%',
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight: FontWeight.w600,
                          color: st.mutedText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                      const SizedBox(height: 2.0),
                      SegmentedPhosphorBar(
                        normalizedValue: normalizedVoicing,
                        segments: 10,
                        width: 66.0,
                        height: 11.0,
                        axis: Axis.horizontal,
                        isLightTheme: _isLightTheme,
                      ),
                    ],
                  ),
                ),
                const SizedBox(width: 8.0),
                // Dark charcoal 1-octave touch trigger bed with glowing split rail
                Column(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        for (final (name, semi, isSharp) in _octaveKeys)
                          Listener(
                            key: Key('chord_assist_touch_key_$semi'),
                            onPointerDown:
                                (PointerDownEvent e) =>
                                    _triggerTouchChord(semi, e.pointer),
                            onPointerUp: (PointerUpEvent e) {
                              if (_activeTouchPointerId == e.pointer) {
                                _releaseTouchChord();
                              }
                            },
                            onPointerCancel: (PointerCancelEvent e) {
                              if (_activeTouchPointerId == e.pointer) {
                                _releaseTouchChord();
                              }
                            },
                            child: Container(
                              width: isSharp ? 20.0 : 22.0,
                              height: 21.0,
                              margin: const EdgeInsets.only(right: 1.5),
                              alignment: Alignment.center,
                              decoration: BoxDecoration(
                                color:
                                    _heldTouchSemitone == semi
                                        ? PhosphorStyle.phosphorAmber
                                        : (_isLightTheme
                                            ? (isSharp
                                                ? const Color(0xFF3A3A3A)
                                                : const Color(0xFFEDEDEB))
                                            : (isSharp
                                                ? const Color(0xFF0D0C0B)
                                                : const Color(0xFF1F1D1B))),
                                borderRadius: BorderRadius.circular(2.5),
                                border: Border.all(
                                  color: st.border.withValues(alpha: 0.45),
                                  width: 0.8,
                                ),
                              ),
                              child: Text(
                                name,
                                maxLines: 1,
                                softWrap: false,
                                overflow: TextOverflow.clip,
                                style: TextStyle(
                                  fontFamily: AppConstants.monoFontFamily,
                                  fontSize: 10.0,
                                  height: 1.0,
                                  fontWeight: FontWeight.w700,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                  color:
                                      _heldTouchSemitone == semi
                                          ? const Color(0xFF121110)
                                          : (_isLightTheme && !isSharp
                                              ? const Color(0xFF1E1E1E)
                                              : const Color(0xFFA8A093)),
                                ),
                              ),
                            ),
                          ),
                      ],
                    ),
                    const SizedBox(height: 2.0),
                    Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        Container(
                          width: 64.0,
                          height: 2.0,
                          decoration: BoxDecoration(
                            color:
                                ca.bassSplit
                                    ? PhosphorStyle.phosphorCoral
                                    : st.border.withValues(alpha: 0.35),
                            borderRadius: BorderRadius.circular(1.0),
                            boxShadow: PhosphorStyle.backlitGlow(
                              color: PhosphorStyle.phosphorCoral,
                              active: ca.bassSplit,
                              isLightTheme: _isLightTheme,
                              blurRadius: 5.0,
                              alpha: 0.55,
                            ),
                          ),
                        ),
                        const SizedBox(width: 4.0),
                        Container(
                          width: 202.5,
                          height: 2.0,
                          decoration: BoxDecoration(
                            color: PhosphorStyle.phosphorAmber,
                            borderRadius: BorderRadius.circular(1.0),
                            boxShadow: PhosphorStyle.backlitGlow(
                              color: PhosphorStyle.phosphorAmber,
                              active: true,
                              isLightTheme: _isLightTheme,
                              blurRadius: 5.0,
                              alpha: 0.45,
                            ),
                          ),
                        ),
                      ],
                    ),
                  ],
                ),
                const SizedBox(width: 8.0),
                _buildKeycap(
                  key: const Key('chord_assist_insert_btn'),
                  label: 'Insert',
                  active: ca.lastResolvedChord != null,
                  activeColor: st.accentEmerald,
                  shortcutHint:
                      'Write chord symbol into active .tona pattern step',
                  onTap: _insertLastChordIntoPattern,
                ),
              ],
            ),
          ),
        );
      },
    );
  }
}

/// Compact header action cluster (`Pin FX`, `Shuffle Preset`, `Chord` toggle) mounted in the
/// `HardwareDeviceRackStrip` header bar.
class RackPinShuffleChordControls extends StatelessWidget {
  const RackPinShuffleChordControls({
    super.key,
    required this.studioTheme,
    required this.isLightTheme,
    required this.pinFxOnShuffle,
    required this.chordAssistExpanded,
    required this.onTogglePinFx,
    required this.onShufflePreset,
    required this.onToggleChordAssist,
  });

  final StudioThemeData studioTheme;
  final bool isLightTheme;
  final bool pinFxOnShuffle;
  final bool chordAssistExpanded;
  final VoidCallback onTogglePinFx;
  final VoidCallback onShufflePreset;
  final VoidCallback onToggleChordAssist;

  @override
  Widget build(BuildContext context) {
    final activeAmber =
        isLightTheme ? studioTheme.accentAmber : PhosphorStyle.phosphorAmber;
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        const SizedBox(width: 4.0),
        Tooltip(
          message:
              pinFxOnShuffle
                  ? 'FX Chain Pinned (preserved when shuffling presets)'
                  : 'FX Chain Unpinned (replaced when shuffling presets)',
          child: InkWell(
            key: const Key('device_rack_pin_fx_btn'),
            borderRadius: BorderRadius.circular(5.0),
            onTap: onTogglePinFx,
            child: Container(
              height: 24.0,
              padding: const EdgeInsets.symmetric(horizontal: 6.0),
              alignment: Alignment.center,
              decoration: BoxDecoration(
                color:
                    pinFxOnShuffle
                        ? PhosphorStyle.phosphorAmber.withValues(alpha: 0.14)
                        : studioTheme.interactiveSurface.withValues(
                          alpha: 0.35,
                        ),
                borderRadius: BorderRadius.circular(5.0),
                boxShadow: PhosphorStyle.backlitGlow(
                  color: PhosphorStyle.phosphorAmber,
                  active: pinFxOnShuffle,
                  isLightTheme: isLightTheme,
                  blurRadius: 8.0,
                  alpha: 0.22,
                ),
              ),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  PhosphorLedPip(
                    active: pinFxOnShuffle,
                    isLightTheme: isLightTheme,
                  ),
                  const SizedBox(width: 4.0),
                  TonaSvgIcon(
                    TonaIcon.pin,
                    size: 11.0,
                    color:
                        pinFxOnShuffle
                            ? activeAmber
                            : studioTheme.secondaryText,
                  ),
                ],
              ),
            ),
          ),
        ),
        const SizedBox(width: 4.0),
        Tooltip(
          message:
              pinFxOnShuffle
                  ? 'Shuffle Generator Preset (keeping pinned FX chain)'
                  : 'Shuffle Full Preset (replacing FX chain)',
          child: InkWell(
            key: const Key('device_rack_shuffle_preset_btn'),
            borderRadius: BorderRadius.circular(5.0),
            onTap: onShufflePreset,
            child: Container(
              height: 24.0,
              padding: const EdgeInsets.symmetric(horizontal: 6.0),
              alignment: Alignment.center,
              decoration: BoxDecoration(
                color: studioTheme.interactiveSurface.withValues(alpha: 0.35),
                borderRadius: BorderRadius.circular(5.0),
              ),
              child: TonaSvgIcon(
                TonaIcon.dice,
                size: 12.0,
                color: studioTheme.secondaryText,
              ),
            ),
          ),
        ),
        const SizedBox(width: 4.0),
        Tooltip(
          message: 'Toggle One-Finger Chord-Assist & OLED Readout',
          child: InkWell(
            key: const Key('device_rack_chord_assist_btn'),
            borderRadius: BorderRadius.circular(5.0),
            onTap: onToggleChordAssist,
            child: Container(
              height: 24.0,
              padding: const EdgeInsets.symmetric(horizontal: 6.0),
              alignment: Alignment.center,
              decoration: BoxDecoration(
                color:
                    chordAssistExpanded
                        ? PhosphorStyle.phosphorAmber.withValues(alpha: 0.16)
                        : studioTheme.interactiveSurface.withValues(
                          alpha: 0.35,
                        ),
                borderRadius: BorderRadius.circular(5.0),
                boxShadow: PhosphorStyle.backlitGlow(
                  color: PhosphorStyle.phosphorAmber,
                  active: chordAssistExpanded,
                  isLightTheme: isLightTheme,
                  blurRadius: 9.0,
                  alpha: 0.25,
                ),
              ),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  PhosphorLedPip(
                    active: chordAssistExpanded,
                    isLightTheme: isLightTheme,
                  ),
                  const SizedBox(width: 4.0),
                  TonaSvgIcon(
                    TonaIcon.chordTriad,
                    size: 11.0,
                    color:
                        chordAssistExpanded
                            ? activeAmber
                            : studioTheme.secondaryText,
                  ),
                  const SizedBox(width: 3.0),
                  Text(
                    'Chord',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight:
                          chordAssistExpanded
                              ? FontWeight.w700
                              : FontWeight.w600,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color:
                          chordAssistExpanded
                              ? activeAmber
                              : studioTheme.secondaryText,
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ],
    );
  }
}
