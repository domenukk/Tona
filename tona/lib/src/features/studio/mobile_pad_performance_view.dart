import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../../core/bridge/tona_studio_controller.dart';
import '../../core/constants/app_constants.dart';
import '../../core/icons/tona_icons.dart';
import '../arranger/in_place_arrangement_mixer.dart';
import '../preferences/theme_manager.dart';
import 'adaptive_studio_viewport.dart';

import 'package:tona/src/core/widgets/horizontal_edge_fade_mask.dart';
import 'package:tona/src/core/widgets/tona_scroll_behavior.dart';
import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

part 'mobile_pad_animated_art_part.dart';
part 'mobile_pad_bank_and_gauge_part.dart';
part 'mobile_pad_performance_controls_part.dart';

/// Descriptor for a single pad in the 16-pad mobile performance launchpad.
@immutable
class PerformancePadData {
  const PerformancePadData({
    required this.index,
    required this.name,
    required this.noteNumber,
    required this.color,
    required this.sampleName,
    this.isMuted = false,
  });

  final int index;
  final String name;
  final int noteNumber;
  final Color color;
  final String sampleName;
  final bool isMuted;

  TonaIcon get icon {
    final lower = name.toLowerCase();
    if (lower.contains('kick') ||
        lower.contains('sub boom') ||
        lower.contains('808')) {
      return TonaIcon.drumKick;
    }
    if (lower.contains('snare') || lower.contains('rim')) {
      return TonaIcon.drumSnare;
    }
    if (lower.contains('clap') || lower.contains('stab')) {
      return TonaIcon.drumClap;
    }
    if (lower.contains('hat') ||
        lower.contains('pedal') ||
        lower.contains('crash') ||
        lower.contains('ride')) {
      return TonaIcon.drumHat;
    }
    if (lower.contains('tom') ||
        lower.contains('conga') ||
        lower.contains('bongo')) {
      return TonaIcon.drum;
    }
    if (lower.contains('sub') || lower.contains('sine')) {
      return TonaIcon.waveSine;
    }
    if (lower.contains('acid') || lower.contains('pluck')) {
      return TonaIcon.waveSaw;
    }
    if (lower.contains('chord')) return TonaIcon.piano;
    if (lower.contains('vocal') || lower.contains('vox')) return TonaIcon.mic;
    if (lower.contains('rise') || lower.contains('zap')) {
      return TonaIcon.fxSpinUp;
    }
    if (lower.contains('drop')) return TonaIcon.fxSubDrop;
    return TonaIcon.waveform;
  }

  static const List<PerformancePadData> defaultBankA = <PerformancePadData>[
    PerformancePadData(
      index: 0,
      name: 'Kick',
      noteNumber: 36,
      color: Color(0xFFEF4444),
      sampleName: '909_kick.wav',
    ),
    PerformancePadData(
      index: 1,
      name: 'Snare',
      noteNumber: 38,
      color: Color(0xFFFBBF24),
      sampleName: 'fat_snare.wav',
    ),
    PerformancePadData(
      index: 2,
      name: 'Clap',
      noteNumber: 39,
      color: Color(0xFFF59E0B),
      sampleName: 'analog_clap.wav',
    ),
    PerformancePadData(
      index: 3,
      name: 'Rim',
      noteNumber: 37,
      color: Color(0xFFD97706),
      sampleName: 'wood_rim.wav',
    ),
    PerformancePadData(
      index: 4,
      name: 'CHat',
      noteNumber: 42,
      color: Color(0xFF38BDF8),
      sampleName: 'tight_hat.wav',
    ),
    PerformancePadData(
      index: 5,
      name: 'OHat',
      noteNumber: 46,
      color: Color(0xFF0284C7),
      sampleName: 'open_hat.wav',
    ),
    PerformancePadData(
      index: 6,
      name: 'Pedal',
      noteNumber: 44,
      color: Color(0xFF0369A1),
      sampleName: 'pedal_hat.wav',
    ),
    PerformancePadData(
      index: 7,
      name: 'Crash',
      noteNumber: 49,
      color: Color(0xFF06B6D4),
      sampleName: 'dark_crash.wav',
    ),
    PerformancePadData(
      index: 8,
      name: 'Tom Low',
      noteNumber: 41,
      color: Color(0xFF10B981),
      sampleName: '808_tom_lo.wav',
    ),
    PerformancePadData(
      index: 9,
      name: 'Tom Mid',
      noteNumber: 45,
      color: Color(0xFF059669),
      sampleName: '808_tom_mid.wav',
    ),
    PerformancePadData(
      index: 10,
      name: 'Tom Hi',
      noteNumber: 48,
      color: Color(0xFF047857),
      sampleName: '808_tom_hi.wav',
    ),
    PerformancePadData(
      index: 11,
      name: 'Ride',
      noteNumber: 51,
      color: Color(0xFF2DD4BF),
      sampleName: 'sweet_ride.wav',
    ),
    PerformancePadData(
      index: 12,
      name: 'Sub Stab',
      noteNumber: 33,
      color: Color(0xFFA78BFA),
      sampleName: 'reese_sub.wav',
    ),
    PerformancePadData(
      index: 13,
      name: 'Chord 1',
      noteNumber: 60,
      color: Color(0xFF8B5CF6),
      sampleName: 'house_chord_c.wav',
    ),
    PerformancePadData(
      index: 14,
      name: 'Chord 2',
      noteNumber: 63,
      color: Color(0xFF7C3AED),
      sampleName: 'house_chord_eb.wav',
    ),
    PerformancePadData(
      index: 15,
      name: 'Vocal Chop',
      noteNumber: 72,
      color: Color(0xFFFB7185),
      sampleName: 'vocal_chant.wav',
    ),
  ];

  static const List<PerformancePadData> defaultBankB = <PerformancePadData>[
    PerformancePadData(
      index: 0,
      name: 'Sub Boom',
      noteNumber: 24,
      color: Color(0xFF8B5CF6),
      sampleName: 'sub_808.wav',
    ),
    PerformancePadData(
      index: 1,
      name: 'Deep Sine',
      noteNumber: 26,
      color: Color(0xFF7C3AED),
      sampleName: 'deep_sine.wav',
    ),
    PerformancePadData(
      index: 2,
      name: 'Acid Bass',
      noteNumber: 48,
      color: Color(0xFF06B6D4),
      sampleName: 'acid_303.wav',
    ),
    PerformancePadData(
      index: 3,
      name: 'Pluck',
      noteNumber: 52,
      color: Color(0xFF38BDF8),
      sampleName: 'pluck_seq.wav',
    ),
    PerformancePadData(
      index: 4,
      name: 'Rave Stab',
      noteNumber: 55,
      color: Color(0xFF0284C7),
      sampleName: 'rave_stab.wav',
    ),
    PerformancePadData(
      index: 5,
      name: 'FX Rise',
      noteNumber: 60,
      color: Color(0xFFF59E0B),
      sampleName: 'uplifter.wav',
    ),
    PerformancePadData(
      index: 6,
      name: 'FX Drop',
      noteNumber: 62,
      color: Color(0xFFFBBF24),
      sampleName: 'downlifter.wav',
    ),
    PerformancePadData(
      index: 7,
      name: 'Noise',
      noteNumber: 64,
      color: Color(0xFFD97706),
      sampleName: 'white_noise.wav',
    ),
    PerformancePadData(
      index: 8,
      name: 'Shaker',
      noteNumber: 70,
      color: Color(0xFF10B981),
      sampleName: 'shaker_loop.wav',
    ),
    PerformancePadData(
      index: 9,
      name: 'Tambourine',
      noteNumber: 54,
      color: Color(0xFF059669),
      sampleName: 'tambourine.wav',
    ),
    PerformancePadData(
      index: 10,
      name: 'Conga Lo',
      noteNumber: 64,
      color: Color(0xFF047857),
      sampleName: 'conga_lo.wav',
    ),
    PerformancePadData(
      index: 11,
      name: 'Conga Hi',
      noteNumber: 62,
      color: Color(0xFF2DD4BF),
      sampleName: 'conga_hi.wav',
    ),
    PerformancePadData(
      index: 12,
      name: 'Cowbell',
      noteNumber: 56,
      color: Color(0xFFA78BFA),
      sampleName: '808_cowbell.wav',
    ),
    PerformancePadData(
      index: 13,
      name: 'Clave',
      noteNumber: 75,
      color: Color(0xFFC084FC),
      sampleName: 'wood_clave.wav',
    ),
    PerformancePadData(
      index: 14,
      name: 'Bongo',
      noteNumber: 60,
      color: Color(0xFFE879F9),
      sampleName: 'bongo_high.wav',
    ),
    PerformancePadData(
      index: 15,
      name: 'Zap',
      noteNumber: 72,
      color: Color(0xFFFB7185),
      sampleName: 'laser_zap.wav',
    ),
  ];
}

/// Quantized roll repeat rate / note-repeat division (`Track AD.2`).
enum NoteRepeatDivision {
  off('Off', 0, 0.0),
  rate1_4('1/4', 4, 1.0),
  rate1_8('1/8', 8, 0.5),
  rate1_16('1/16', 16, 0.25),
  rate1_16T('1/16T', 24, 1.0 / 6.0),
  rate1_32('1/32', 32, 0.125),
  rate1_64('1/64', 64, 0.0625);

  const NoteRepeatDivision(this.label, this.subdivision, this.stepBeats);
  final String label;
  final int subdivision;
  final double stepBeats;

  /// Canonical aliases for common division names.
  static const NoteRepeatDivision div1_4 = NoteRepeatDivision.rate1_4;
  static const NoteRepeatDivision div1_8 = NoteRepeatDivision.rate1_8;
  static const NoteRepeatDivision div1_16 = NoteRepeatDivision.rate1_16;
  static const NoteRepeatDivision div1_16T = NoteRepeatDivision.rate1_16T;
  static const NoteRepeatDivision div1_32 = NoteRepeatDivision.rate1_32;
  static const NoteRepeatDivision div1_64 = NoteRepeatDivision.rate1_64;
  static const NoteRepeatDivision oneSixteenth = NoteRepeatDivision.rate1_16;
  static const NoteRepeatDivision sixteenth = NoteRepeatDivision.rate1_16;
}

typedef RollRepeatRate = NoteRepeatDivision;

/// Mobile 16-Pad Performance Matrix with vertical velocity mapping and roll repeat.
class MobilePadPerformanceView extends StatefulWidget {
  const MobilePadPerformanceView({
    super.key,
    required this.onPadTriggered,
    required this.onOpenDeviceDrawer,
    this.controller,
    this.pads,
    this.initialRollRate = NoteRepeatDivision.off,
  });

  final void Function(int padIndex, int noteNumber, double velocity)
  onPadTriggered;
  final VoidCallback onOpenDeviceDrawer;
  final TonaStudioController? controller;
  final List<PerformancePadData>? pads;
  final NoteRepeatDivision initialRollRate;

  /// Formats a filter cutoff frequency cleanly in `Hz` (`< 1000 Hz`) or `kHz` (`>= 1000 Hz`).
  static String formatCutoffReadout(double hz) {
    final clamped = hz.isFinite ? hz.clamp(20.0, 20000.0) : 1000.0;
    if (clamped >= 1000.0) {
      return '${(clamped / 1000.0).toStringAsFixed(1)} kHz';
    }
    return '${clamped.round()} Hz';
  }

  /// Computes exact sample-accurate musical beat offsets for a held pad under [division]
  /// across [holdBeats] (e.g. `4` `NoteOn` triggers at `[0.0, 0.25, 0.5, 0.75]` for `1.0` beat at `1/16`).
  static List<double> computeNoteRepeatBeatOffsets(
    double holdBeats,
    NoteRepeatDivision division,
  ) {
    if (holdBeats <= 0.0) {
      return const <double>[];
    }
    if (division == NoteRepeatDivision.off || division.stepBeats <= 0.0) {
      return const <double>[0.0];
    }
    final count = math.max(
      1,
      ((holdBeats + 1e-9) / division.stepBeats).floor(),
    );
    return List<double>.generate(
      count,
      (int i) => i * division.stepBeats,
      growable: false,
    );
  }

  @override
  State<MobilePadPerformanceView> createState() =>
      _MobilePadPerformanceViewState();
}

class _MobilePadPerformanceViewState extends State<MobilePadPerformanceView> {
  int _activeBankIndex = 0; // 0 = Bank A, 1 = Bank B
  late NoteRepeatDivision _rollRate;
  final Set<int> _activePointers = <int>{};
  final Map<int, Set<int>> _padActivePointers = <int, Set<int>>{};
  final Map<int, double> _padFlashState = <int, double>{};
  final Map<int, int> _padTriggerCounts = <int, int>{};
  final Map<int, Timer> _padRollTimers = <int, Timer>{};
  final Map<String, Timer> _pendingDoubleTapTimers = <String, Timer>{};
  String? _draggingThumbTrackId;

  VoidCallback _bindTapWithDoubleTap(
    String tapId, {
    required VoidCallback onTap,
    required VoidCallback onDoubleTap,
  }) => () {
    final existing = _pendingDoubleTapTimers.remove(tapId);
    if (existing != null && existing.isActive) {
      existing.cancel();
      onDoubleTap();
      return;
    }
    _pendingDoubleTapTimers[tapId] = Timer(
      const Duration(milliseconds: 280),
      () => _pendingDoubleTapTimers.remove(tapId),
    );
    onTap();
  };

  void _refreshPadState(VoidCallback fn) {
    if (mounted) setState(fn);
  }

  void _cancelAllPadRolls() {
    for (final timer in _padRollTimers.values) {
      timer.cancel();
    }
    _padRollTimers.clear();
    _padFlashState.clear();
    _activePointers.clear();
    _padActivePointers.clear();
  }

  @override
  void initState() {
    super.initState();
    _rollRate = widget.initialRollRate;
  }

  @override
  void didUpdateWidget(covariant MobilePadPerformanceView oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.initialRollRate != widget.initialRollRate) {
      _rollRate = widget.initialRollRate;
    }
  }

  @override
  void dispose() {
    for (final timer in _pendingDoubleTapTimers.values) {
      timer.cancel();
    }
    _pendingDoubleTapTimers.clear();
    _cancelAllPadRolls();
    super.dispose();
  }

  StudioThemeData get _studioTheme => StudioThemeScope.resolveEffective(
    context,
    explicit: widget.controller?.themeManager.theme,
  );

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        widget.controller,
        widget.controller?.themeManager,
        StudioThemeScope.maybeOf(context)?.themeManager,
      ]),
      builder: (BuildContext context, _) {
        final padList =
            widget.pads ??
            (_activeBankIndex == 0
                ? PerformancePadData.defaultBankA
                : PerformancePadData.defaultBankB);

        return StudioThemeScope(
          theme: _studioTheme,
          themeManager:
              widget.controller?.themeManager ??
              StudioThemeScope.maybeOf(context)?.themeManager,
          child: Container(
            color: _studioTheme.background,
            padding: EdgeInsets.symmetric(
              horizontal: MediaQuery.sizeOf(context).width < 430.0 ? 6.0 : 10.0,
              vertical: 4.0,
            ),
            child: Column(
              children: <Widget>[
                _buildPerformanceHeader(),
                const SizedBox(height: 4),
                _buildMacroPerformanceKnobRow(),
                const SizedBox(height: 4),
                _buildAuroraThumbMixerStrip(),
                const SizedBox(height: 4),
                Expanded(child: _build4x4PadGrid(padList)),
                const SizedBox(height: 4),
                _buildBottomActionTray(),
              ],
            ),
          ),
        );
      },
    );
  }

  Widget _build4x4PadGrid(List<PerformancePadData> padList) {
    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints gridBox) {
        final cellW = ((gridBox.maxWidth - 21.0) / 4.0).clamp(44.0, 400.0);
        final cellH = ((gridBox.maxHeight - 21.0) / 4.0).clamp(44.0, 240.0);
        final aspect = (cellW / cellH).clamp(0.75, 4.0);
        return TonaNoScrollbar(
          child: GridView.builder(
            physics: const NeverScrollableScrollPhysics(),
            gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
              crossAxisCount: 4,
              crossAxisSpacing: 7,
              mainAxisSpacing: 7,
              childAspectRatio: aspect,
            ),
            itemCount: 16,
            itemBuilder: (BuildContext context, int index) {
              final pad = padList[index];
              return _buildSinglePad(pad);
            },
          ),
        );
      },
    );
  }

  Widget _buildSinglePad(PerformancePadData pad) {
    final isTriggered = _padFlashState[pad.index] != null;
    final trigCount = _padTriggerCounts[pad.index] ?? 0;
    final beatPhase =
        ((widget.controller?.telemetry.currentBeat ?? 0.0) * 0.25) % 1.0;
    final isLightMode =
        _studioTheme.mode == StudioThemeMode.abletonLight ||
        _studioTheme.background.computeLuminance() > 0.45;
    final effectivePadColor =
        (isLightMode && pad.color.computeLuminance() > 0.35)
            ? Color.lerp(pad.color, const Color(0xFF0F172A), 0.42)!
            : pad.color;
    final triggeredFg =
        effectivePadColor.computeLuminance() < 0.38
            ? Colors.white
            : Colors.black;

    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints constraints) {
        return Listener(
          onPointerDown: (PointerDownEvent event) {
            _activePointers.add(event.pointer);
            _padActivePointers
                .putIfAbsent(pad.index, () => <int>{})
                .add(event.pointer);
            final maxH =
                constraints.maxHeight > 0 ? constraints.maxHeight : 1.0;
            final localY = event.localPosition.dy.clamp(0.0, maxH);
            final velocity = (0.40 + 0.60 * (1.0 - (localY / maxH))).clamp(
              0.1,
              1.0,
            );

            setState(() {
              _padFlashState[pad.index] = velocity;
              _padTriggerCounts[pad.index] = trigCount + 1;
            });

            final String? targetInstId =
                widget.controller?.selectedInstrumentId ??
                widget.controller?.selectedArrangementTrackId ??
                widget.controller?.lens.instruments.firstOrNull?.instrumentId;
            widget.onPadTriggered(pad.index, pad.noteNumber, velocity);
            final bool isDrumBankPad = _activeBankIndex == 0 && pad.index < 12;
            if (!isDrumBankPad) {
              widget.controller?.auditionNote(
                pitch: pad.noteNumber,
                instrumentId: targetInstId,
                velocity: velocity,
                durationMs: 250,
              );
            }

            if (_rollRate != NoteRepeatDivision.off) {
              _padRollTimers[pad.index]?.cancel();
              final bpm = widget.controller?.transport.bpm ?? 120.0;
              final intervalMs =
                  ((_rollRate.stepBeats * (60.0 / bpm)) * 1000)
                      .clamp(40.0, 2000.0)
                      .round();
              _padRollTimers[pad.index] = Timer.periodic(
                Duration(milliseconds: intervalMs),
                (_) {
                  if (mounted &&
                      (_padActivePointers[pad.index]?.isNotEmpty ?? false)) {
                    final String? rollInstId =
                        widget.controller?.selectedInstrumentId ??
                        widget.controller?.selectedArrangementTrackId ??
                        widget
                            .controller
                            ?.lens
                            .instruments
                            .firstOrNull
                            ?.instrumentId;
                    setState(() {
                      _padTriggerCounts[pad.index] =
                          (_padTriggerCounts[pad.index] ?? 0) + 1;
                    });
                    widget.onPadTriggered(pad.index, pad.noteNumber, velocity);
                    if (_activeBankIndex != 0 || pad.index >= 12) {
                      widget.controller?.auditionNote(
                        pitch: pad.noteNumber,
                        instrumentId: rollInstId,
                        velocity: velocity,
                        durationMs: 250,
                      );
                    }
                  }
                },
              );
            }
          },
          onPointerUp: (PointerUpEvent event) {
            _activePointers.remove(event.pointer);
            final padPointers = _padActivePointers[pad.index];
            padPointers?.remove(event.pointer);
            if (padPointers == null || padPointers.isEmpty) {
              _padActivePointers.remove(pad.index);
              _padRollTimers.remove(pad.index)?.cancel();
              setState(() {
                _padFlashState.remove(pad.index);
              });
            }
          },
          onPointerCancel: (PointerCancelEvent event) {
            _activePointers.remove(event.pointer);
            final padPointers = _padActivePointers[pad.index];
            padPointers?.remove(event.pointer);
            if (padPointers == null || padPointers.isEmpty) {
              _padActivePointers.remove(pad.index);
              _padRollTimers.remove(pad.index)?.cancel();
              setState(() {
                _padFlashState.remove(pad.index);
              });
            }
          },
          child: AnimatedContainer(
            key: Key('mobile_pad_${pad.index}'),
            duration: const Duration(milliseconds: 50),
            decoration: BoxDecoration(
              color: isTriggered ? null : _studioTheme.card,
              gradient:
                  isTriggered
                      ? LinearGradient(
                        begin: Alignment.topLeft,
                        end: Alignment.bottomRight,
                        colors: <Color>[
                          effectivePadColor,
                          effectivePadColor.withValues(
                            alpha: isLightMode ? 0.85 : 0.78,
                          ),
                        ],
                      )
                      : null,
              borderRadius: BorderRadius.circular(5.0),
              boxShadow:
                  isTriggered
                      ? <BoxShadow>[
                        BoxShadow(
                          color: effectivePadColor.withValues(
                            alpha: isLightMode ? 0.38 : 0.60,
                          ),
                          blurRadius: 12,
                          spreadRadius: 2,
                        ),
                      ]
                      : null,
            ),
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 5),
              child: Stack(
                children: <Widget>[
                  Positioned(
                    top: 0,
                    right: 0,
                    child: Container(
                      width: 6,
                      height: 6,
                      decoration: BoxDecoration(
                        color:
                            isTriggered
                                ? triggeredFg
                                : _studioTheme.secondaryText.withValues(
                                  alpha: 0.42,
                                ),
                        shape: BoxShape.circle,
                      ),
                    ),
                  ),
                  Column(
                    mainAxisAlignment: MainAxisAlignment.center,
                    children: <Widget>[
                      Expanded(
                        child: LayoutBuilder(
                          builder: (BuildContext context, BoxConstraints box) {
                            final artSize = math.min(
                              36.0,
                              math.max(
                                14.0,
                                math.min(box.maxWidth, box.maxHeight) - 2.0,
                              ),
                            );
                            return Center(
                              child:
                                  widget.controller != null
                                      ? ListenableBuilder(
                                        listenable:
                                            widget
                                                .controller!
                                                .telemetryNotifier,
                                        builder: (
                                          BuildContext context,
                                          Widget? _,
                                        ) {
                                          final curBeat =
                                              widget
                                                  .controller!
                                                  .telemetryNotifier
                                                  .value
                                                  .currentBeat;
                                          return AnimatedPadInstrumentArtwork(
                                            key: Key(
                                              'mobile_pad_art_${pad.index}',
                                            ),
                                            pad: pad,
                                            colorOverride:
                                                isTriggered
                                                    ? effectivePadColor
                                                    : _studioTheme
                                                        .secondaryText,
                                            isLightMode: isLightMode,
                                            isTriggered: isTriggered,
                                            triggerCount: trigCount,
                                            beatPhase: (curBeat * 0.5) % 1.0,
                                            size: artSize,
                                          );
                                        },
                                      )
                                      : AnimatedPadInstrumentArtwork(
                                        key: Key('mobile_pad_art_${pad.index}'),
                                        pad: pad,
                                        colorOverride:
                                            isTriggered
                                                ? effectivePadColor
                                                : _studioTheme.secondaryText,
                                        isLightMode: isLightMode,
                                        isTriggered: isTriggered,
                                        triggerCount: trigCount,
                                        beatPhase: beatPhase,
                                        size: artSize,
                                      ),
                            );
                          },
                        ),
                      ),
                      const SizedBox(height: 2.0),
                      GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap: () {
                          _refreshPadState(() {
                            _rollRate = NoteRepeatDivision.off;
                            _cancelAllPadRolls();
                          });
                        },
                        child: Container(
                          key: Key('mobile_pad_label_badge_${pad.index}'),
                          height: 15.0,
                          padding: const EdgeInsets.symmetric(horizontal: 4.0),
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
                              pad.name,
                              maxLines: 1,
                              softWrap: false,
                              overflow: TextOverflow.clip,
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                letterSpacing: -0.35,
                                fontWeight: FontWeight.w700,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color:
                                    isTriggered
                                        ? triggeredFg
                                        : _studioTheme.secondaryText,
                              ),
                            ),
                          ),
                        ),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }

  static const double _kMobileMinTouchTarget = 40.0;

  Widget _buildBottomActionTray() {
    return Container(
      key: const Key('mobile_pad_bottom_action_tray'),
      height: _kMobileMinTouchTarget,
      padding: const EdgeInsets.symmetric(horizontal: 6),
      child: Row(
        mainAxisAlignment: MainAxisAlignment.spaceBetween,
        children: <Widget>[
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: () {
              _refreshPadState(() {
                _rollRate = NoteRepeatDivision.off;
                _cancelAllPadRolls();
              });
            },
            child: ConstrainedBox(
              constraints: const BoxConstraints(
                minWidth: _kMobileMinTouchTarget,
                minHeight: _kMobileMinTouchTarget,
              ),
              child: Center(
                widthFactor: 1.0,
                child: Container(
                  key: const Key('mobile_pad_velocity_y_badge'),
                  height: 24.0,
                  padding: const EdgeInsets.symmetric(horizontal: 8.0),
                  child: Center(
                    widthFactor: 1.0,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        TonaSvgIcon(
                          TonaIcon.touchApp,
                          size: 13,
                          color: _studioTheme.secondaryText,
                        ),
                        const SizedBox(width: 5),
                        Text(
                          'Velocity Y',
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            fontWeight: FontWeight.w600,
                            color: _studioTheme.secondaryText,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ),
          GestureDetector(
            key: const Key('mobile_open_device_rack_btn'),
            behavior: HitTestBehavior.opaque,
            onTap: _bindTapWithDoubleTap(
              'open_device_rack_btn',
              onTap: widget.onOpenDeviceDrawer,
              onDoubleTap: () {
                _refreshPadState(() {
                  _activeBankIndex = 0;
                  _rollRate = NoteRepeatDivision.off;
                  _cancelAllPadRolls();
                });
                widget.controller?.resetMobileSynthParameters();
              },
            ),
            child: ConstrainedBox(
              constraints: const BoxConstraints(
                minWidth: _kMobileMinTouchTarget,
                minHeight: _kMobileMinTouchTarget,
              ),
              child: Center(
                widthFactor: 1.0,
                child: Container(
                  key: const Key('mobile_open_device_rack_badge'),
                  height: 28.0,
                  padding: const EdgeInsets.symmetric(horizontal: 10.0),
                  decoration: BoxDecoration(
                    color: _studioTheme.interactiveSurface,
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        TonaSvgIcon(
                          TonaIcon.sliders,
                          size: 13.5,
                          color: _studioTheme.secondaryText,
                        ),
                        const SizedBox(width: 6),
                        Text(
                          'Device Rack',
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            fontWeight: FontWeight.w700,
                            color: _studioTheme.primaryText,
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
    );
  }
}
