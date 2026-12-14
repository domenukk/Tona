import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../../core/constants/app_constants.dart';
import '../../../core/icons/tona_icons.dart';
import '../../preferences/theme_manager.dart';
import '../keyboard_midi_input_router.dart';
import '../midi_models.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

/// Interactive UI widget displaying the Computer Keyboard Musical Typing surface.
class MusicalTypingKeyboardWidget extends StatefulWidget {
  const MusicalTypingKeyboardWidget({
    super.key,
    required this.router,
    this.showOctaveControls = true,
    this.compact = false,
  });

  final KeyboardMidiInputRouter router;
  final bool showOctaveControls;
  final bool compact;

  @override
  State<MusicalTypingKeyboardWidget> createState() =>
      _MusicalTypingKeyboardWidgetState();
}

class _MusicalTypingKeyboardWidgetState
    extends State<MusicalTypingKeyboardWidget> {
  final FocusNode _focusNode = FocusNode(debugLabel: 'MusicalTypingKeyboard');
  Duration? _lastArmTapTimeStamp;

  @override
  void initState() {
    super.initState();
    widget.router.addListener(_onRouterChanged);
  }

  @override
  void didUpdateWidget(covariant MusicalTypingKeyboardWidget oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.router != widget.router) {
      oldWidget.router.removeListener(_onRouterChanged);
      widget.router.addListener(_onRouterChanged);
    }
  }

  @override
  void dispose() {
    widget.router.removeListener(_onRouterChanged);
    _focusNode.dispose();
    super.dispose();
  }

  void _onRouterChanged() {
    if (mounted) setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[scope?.themeManager]),
      builder: (BuildContext context, _) {
        final studioTheme =
            (scope?.themeManager != null &&
                    (scope!.themeManager!.theme.mode ==
                            StudioThemeMode.abletonLight ||
                        scope.themeManager!.theme.background
                                .computeLuminance() >
                            0.45 ||
                        scope.theme.background.computeLuminance() <= 0.45))
                ? scope.themeManager!.theme
                : scope?.theme;
        final isLightMode =
            studioTheme != null &&
            (studioTheme.mode == StudioThemeMode.abletonLight ||
                studioTheme.background.computeLuminance() > 0.45);
        final activeArmedBlue =
            isLightMode ? const Color(0xFF0369A1) : const Color(0xFF38BDF8);
        final router = widget.router;
        final armed = router.isArmed;
        final octave = router.currentOctave;
        final baseC = MidiNote.midiToNoteName((octave + 1) * 12);
        final topC = MidiNote.midiToNoteName((octave + 2) * 12);

        final armToggle = Listener(
          behavior: HitTestBehavior.translucent,
          onPointerUp: (PointerUpEvent event) {
            final prev = _lastArmTapTimeStamp;
            _lastArmTapTimeStamp = event.timeStamp;
            if (prev != null &&
                event.timeStamp >= prev &&
                (event.timeStamp - prev) <= const Duration(milliseconds: 300)) {
              _lastArmTapTimeStamp = null;
              router.releaseAllActiveKeys();
              router.resetOctave();
              if (!widget.compact) _focusNode.requestFocus();
            }
          },
          child: TonaZeroLatencyTap.ink(
            gestureKey: const Key('musical_typing_arm_toggle'),
            onTap: () {
              router.toggleArmed();
              if (!widget.compact) _focusNode.requestFocus();
            },
            onDoubleTap: () {
              router.releaseAllActiveKeys();
              router.resetOctave();
              if (!widget.compact) _focusNode.requestFocus();
            },
            borderRadius: BorderRadius.circular(5.0),
            child: Container(
              key: const Key('musical_typing_arm_badge'),
              height: 24.0,
              padding: const EdgeInsets.symmetric(horizontal: 8.0),
              decoration: BoxDecoration(
                color:
                    armed
                        ? activeArmedBlue.withValues(alpha: 0.2)
                        : (studioTheme?.interactiveSurface ??
                            const Color(0xFF1E222D)),
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(
                  color:
                      armed
                          ? activeArmedBlue
                          : (studioTheme?.divider ?? const Color(0xFF374151)),
                  width: 0.8,
                ),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    TonaSvgIcon(
                      TonaIcon.piano,
                      size: 14,
                      color:
                          armed
                              ? activeArmedBlue
                              : (studioTheme?.secondaryText ??
                                  const Color(0xFF9CA3AF)),
                    ),
                    const SizedBox(width: 5),
                    Text(
                      armed ? 'TYPING ARMED' : 'TYPING MUTED',
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.5,
                        height: 1.0,
                        fontWeight: FontWeight.w700,
                        color:
                            armed
                                ? activeArmedBlue
                                : (studioTheme?.secondaryText ??
                                    const Color(0xFF9CA3AF)),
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
        );

        final octaveLabel = Align(
          alignment: Alignment.centerLeft,
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: () {
              router.releaseAllActiveKeys();
              router.resetOctave();
              _focusNode.requestFocus();
            },
            child: Container(
              key: const Key('musical_typing_octave_badge'),
              height: 24.0,
              padding: const EdgeInsets.symmetric(horizontal: 8.0),
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: Colors.transparent, width: 0.8),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  'Range: $baseC - $topC (Octave $octave)',
                  key: const Key('musical_typing_octave_label'),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.5,
                    height: 1.0,
                    color: studioTheme?.primaryText ?? const Color(0xFFD1D5DB),
                    fontWeight: FontWeight.w600,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                ),
              ),
            ),
          ),
        );

        final octaveDownBtn = TonaZeroLatencyTap.ink(
          gestureKey: const Key('musical_typing_octave_down_btn'),
          onTap: () {
            router.octaveDown();
            if (!widget.compact) _focusNode.requestFocus();
          },
          onDoubleTap: () {
            router.releaseAllActiveKeys();
            router.resetOctave();
            if (!widget.compact) _focusNode.requestFocus();
          },
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            key: const Key('musical_typing_octave_down_badge'),
            height: 24.0,
            padding: const EdgeInsets.symmetric(horizontal: 8.0),
            decoration: BoxDecoration(
              color: studioTheme?.interactiveSurface ?? const Color(0xFF1F2937),
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(
                color: studioTheme?.divider ?? const Color(0xFF374151),
                width: 0.8,
              ),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Text(
                'Z [Oct -]',
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10,
                  height: 1.0,
                  fontWeight: FontWeight.w700,
                  color: studioTheme?.primaryText ?? const Color(0xFFE5E7EB),
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
              ),
            ),
          ),
        );

        final octaveUpBtn = TonaZeroLatencyTap.ink(
          gestureKey: const Key('musical_typing_octave_up_btn'),
          onTap: () {
            router.octaveUp();
            if (!widget.compact) _focusNode.requestFocus();
          },
          onDoubleTap: () {
            router.releaseAllActiveKeys();
            router.resetOctave();
            if (!widget.compact) _focusNode.requestFocus();
          },
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            key: const Key('musical_typing_octave_up_badge'),
            height: 24.0,
            padding: const EdgeInsets.symmetric(horizontal: 8.0),
            decoration: BoxDecoration(
              color: studioTheme?.interactiveSurface ?? const Color(0xFF1F2937),
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(
                color: studioTheme?.divider ?? const Color(0xFF374151),
                width: 0.8,
              ),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Text(
                'X [Oct +]',
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10,
                  height: 1.0,
                  fontWeight: FontWeight.w700,
                  color: studioTheme?.primaryText ?? const Color(0xFFE5E7EB),
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
              ),
            ),
          ),
        );

        return Focus(
          focusNode: _focusNode,
          autofocus: !widget.compact,
          onKeyEvent: (FocusNode node, KeyEvent event) {
            return router.handleKeyEvent(event, context);
          },
          child: Container(
            key: const Key('musical_typing_keyboard_card'),
            padding: EdgeInsets.symmetric(
              horizontal: 10,
              vertical: widget.compact ? 4 : 8,
            ),
            decoration: BoxDecoration(
              color: studioTheme?.surface ?? const Color(0xFF131722),
              borderRadius: BorderRadius.circular(widget.compact ? 0.0 : 5.0),
              border:
                  widget.compact
                      ? Border(
                        top: BorderSide(
                          color:
                              armed
                                  ? activeArmedBlue.withValues(alpha: 0.65)
                                  : (studioTheme?.divider ??
                                      const Color(0xFF262A36)),
                          width: 0.8,
                        ),
                      )
                      : Border.all(
                        color:
                            armed
                                ? activeArmedBlue
                                : (studioTheme?.divider ??
                                    const Color(0xFF262A36)),
                        width: 0.8,
                      ),
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                // Header bar: Arm toggle, octave range, octave +/- buttons
                LayoutBuilder(
                  builder: (
                    BuildContext context,
                    BoxConstraints headerConstraints,
                  ) {
                    if (headerConstraints.maxWidth >= 460.0) {
                      return Row(
                        children: <Widget>[
                          armToggle,
                          const SizedBox(width: 12),
                          Expanded(child: octaveLabel),
                          if (widget.showOctaveControls) ...<Widget>[
                            const SizedBox(width: 8.0),
                            octaveDownBtn,
                            const SizedBox(width: 6),
                            octaveUpBtn,
                          ],
                        ],
                      );
                    }
                    return Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: <Widget>[
                        Row(
                          children: <Widget>[
                            armToggle,
                            const Spacer(),
                            if (widget.showOctaveControls) ...<Widget>[
                              octaveDownBtn,
                              const SizedBox(width: 6),
                              octaveUpBtn,
                            ],
                          ],
                        ),
                        const SizedBox(height: 5.0),
                        octaveLabel,
                      ],
                    );
                  },
                ),
                SizedBox(height: widget.compact ? 4 : 10),
                // Piano keys visualization
                SizedBox(
                  height: widget.compact ? 54 : 84,
                  child: LayoutBuilder(
                    builder: (
                      BuildContext context,
                      BoxConstraints constraints,
                    ) {
                      return _buildPianoRollSurface(
                        router,
                        constraints.maxWidth,
                        isLightMode: isLightMode,
                        activeArmedBlue: activeArmedBlue,
                      );
                    },
                  ),
                ),
              ],
            ),
          ),
        );
      },
    );
  }

  static const List<_MusicalTypingKeySpec> _whiteKeySpecs =
      <_MusicalTypingKeySpec>[
        _MusicalTypingKeySpec(
          logicalKey: LogicalKeyboardKey.keyA,
          letter: 'A',
          semitoneOffset: 0,
        ),
        _MusicalTypingKeySpec(
          logicalKey: LogicalKeyboardKey.keyS,
          letter: 'S',
          semitoneOffset: 2,
        ),
        _MusicalTypingKeySpec(
          logicalKey: LogicalKeyboardKey.keyD,
          letter: 'D',
          semitoneOffset: 4,
        ),
        _MusicalTypingKeySpec(
          logicalKey: LogicalKeyboardKey.keyF,
          letter: 'F',
          semitoneOffset: 5,
        ),
        _MusicalTypingKeySpec(
          logicalKey: LogicalKeyboardKey.keyG,
          letter: 'G',
          semitoneOffset: 7,
        ),
        _MusicalTypingKeySpec(
          logicalKey: LogicalKeyboardKey.keyH,
          letter: 'H',
          semitoneOffset: 9,
        ),
        _MusicalTypingKeySpec(
          logicalKey: LogicalKeyboardKey.keyJ,
          letter: 'J',
          semitoneOffset: 11,
        ),
        _MusicalTypingKeySpec(
          logicalKey: LogicalKeyboardKey.keyK,
          letter: 'K',
          semitoneOffset: 12,
        ),
      ];

  static const List<_MusicalTypingKeySpec> _blackKeySpecs =
      <_MusicalTypingKeySpec>[
        _MusicalTypingKeySpec(
          logicalKey: LogicalKeyboardKey.keyW,
          letter: 'W',
          semitoneOffset: 1,
          leftSlot: 0.7,
        ),
        _MusicalTypingKeySpec(
          logicalKey: LogicalKeyboardKey.keyE,
          letter: 'E',
          semitoneOffset: 3,
          leftSlot: 1.7,
        ),
        _MusicalTypingKeySpec(
          logicalKey: LogicalKeyboardKey.keyT,
          letter: 'T',
          semitoneOffset: 6,
          leftSlot: 3.7,
        ),
        _MusicalTypingKeySpec(
          logicalKey: LogicalKeyboardKey.keyY,
          letter: 'Y',
          semitoneOffset: 8,
          leftSlot: 4.7,
        ),
        _MusicalTypingKeySpec(
          logicalKey: LogicalKeyboardKey.keyU,
          letter: 'U',
          semitoneOffset: 10,
          leftSlot: 5.7,
        ),
      ];

  Widget _buildPianoRollSurface(
    KeyboardMidiInputRouter router,
    double totalWidth, {
    required bool isLightMode,
    required Color activeArmedBlue,
  }) {
    final whiteKeyWidth = totalWidth / 8;
    final blackKeyWidth = whiteKeyWidth * 0.62;

    return Stack(
      children: <Widget>[
        // Layer 1: White keys
        Row(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children:
              _whiteKeySpecs.map((_MusicalTypingKeySpec k) {
                final logKey = k.logicalKey;
                final letter = k.letter;
                final semitone = k.semitoneOffset;
                final midi = (router.currentOctave + 1) * 12 + semitone;
                final isDown = router.activeKeyNotes.containsKey(logKey);

                return Expanded(
                  child: TonaZeroLatencyTap(
                    behavior: HitTestBehavior.opaque,
                    onTapDown: (_) {
                      _focusNode.requestFocus();
                      router.triggerPointerKeyDown(logKey);
                    },
                    onTapUp: (_) {
                      router.releasePointerKey(logKey);
                    },
                    onTapCancel: () {
                      router.releasePointerKey(logKey);
                    },
                    onDoubleTap: () {
                      router.releaseAllActiveKeys();
                      router.resetOctave();
                    },
                    child: Container(
                      key: Key('musical_typing_white_key_$letter'),
                      margin: const EdgeInsets.symmetric(horizontal: 1.0),
                      decoration: BoxDecoration(
                        color:
                            isDown
                                ? (isLightMode
                                    ? activeArmedBlue
                                    : const Color(0xFF38BDF8))
                                : (isLightMode
                                    ? Colors.white
                                    : const Color(0xFFF3F4F6)),
                        borderRadius: const BorderRadius.vertical(
                          bottom: Radius.circular(5.0),
                        ),
                        border: Border.all(
                          color:
                              isDown
                                  ? (isLightMode
                                      ? const Color(0xFF0284C7)
                                      : const Color(0xFF7DD3FC))
                                  : (isLightMode
                                      ? const Color(0xFFCBD5E1)
                                      : const Color(0xFF9CA3AF)),
                          width: 0.8,
                        ),
                        boxShadow: <BoxShadow>[
                          BoxShadow(
                            color: Colors.black.withValues(
                              alpha: isLightMode ? 0.10 : 0.35,
                            ),
                            blurRadius: 1,
                            offset: const Offset(0, 2),
                          ),
                        ],
                      ),
                      alignment: Alignment.bottomCenter,
                      padding: const EdgeInsets.only(bottom: 6),
                      child: Column(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          Container(
                            key: Key('musical_typing_note_badge_$letter'),
                            height: 14.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 3.5,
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
                                MidiNote.midiToNoteName(midi),
                                style: TextStyle(
                                  fontFamily: AppConstants.monoFontFamily,
                                  fontSize: 10.0,
                                  height: 1.0,
                                  fontWeight: FontWeight.w700,
                                  color:
                                      isDown
                                          ? Colors.white
                                          : const Color(0xFF4B5563),
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                ),
                              ),
                            ),
                          ),
                          const SizedBox(height: 1),
                          Container(
                            key: Key('musical_typing_key_badge_$letter'),
                            height: 16.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 4.0,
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
                                letter,
                                style: TextStyle(
                                  fontFamily: AppConstants.monoFontFamily,
                                  fontSize: 10,
                                  height: 1.0,
                                  fontWeight: FontWeight.w800,
                                  color: isDown ? Colors.white : Colors.black87,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                ),
                              ),
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                );
              }).toList(),
        ),

        // Layer 2: Black keys
        ..._blackKeySpecs.map((_MusicalTypingKeySpec bk) {
          final logKey = bk.logicalKey;
          final letter = bk.letter;
          final semitone = bk.semitoneOffset;
          final leftSlot = bk.leftSlot;
          final midi = (router.currentOctave + 1) * 12 + semitone;
          final isDown = router.activeKeyNotes.containsKey(logKey);
          final leftPos = leftSlot * whiteKeyWidth;

          return Positioned(
            left: leftPos,
            top: 0,
            width: blackKeyWidth,
            height: widget.compact ? 40 : 54,
            child: TonaZeroLatencyTap(
              behavior: HitTestBehavior.opaque,
              onTapDown: (_) {
                _focusNode.requestFocus();
                router.triggerPointerKeyDown(logKey);
              },
              onTapUp: (_) {
                router.releasePointerKey(logKey);
              },
              onTapCancel: () {
                router.releasePointerKey(logKey);
              },
              onDoubleTap: () {
                router.releaseAllActiveKeys();
                router.resetOctave();
              },
              child: Container(
                key: Key('musical_typing_black_key_$letter'),
                decoration: BoxDecoration(
                  color:
                      isDown
                          ? (isLightMode
                              ? const Color(0xFF4F46E5)
                              : const Color(0xFF818CF8))
                          : (isLightMode
                              ? const Color(0xFF1E293B)
                              : const Color(0xFF1E222D)),
                  borderRadius: const BorderRadius.vertical(
                    bottom: Radius.circular(5.0),
                  ),
                  border: Border.all(
                    color:
                        isDown
                            ? (isLightMode
                                ? const Color(0xFF4F46E5)
                                : const Color(0xFFC7D2FE))
                            : (isLightMode
                                ? const Color(0xFF334155)
                                : const Color(0xFF111827)),
                    width: 0.8,
                  ),
                  boxShadow: <BoxShadow>[
                    BoxShadow(
                      color: Colors.black.withValues(
                        alpha: isLightMode ? 0.18 : 0.54,
                      ),
                      blurRadius: 3,
                      offset: const Offset(0, 3),
                    ),
                  ],
                ),
                alignment: Alignment.bottomCenter,
                padding: const EdgeInsets.only(bottom: 4),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    Container(
                      key: Key('musical_typing_note_badge_$letter'),
                      height: 14.0,
                      padding: const EdgeInsets.symmetric(horizontal: 3.0),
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
                          MidiNote.midiToNoteName(midi),
                          style: const TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontWeight: FontWeight.w700,
                            color: Color(0xFFD1D5DB),
                            fontFeatures: <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(height: 1),
                    Container(
                      key: Key('musical_typing_key_badge_$letter'),
                      height: 16.0,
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
                          letter,
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontWeight: FontWeight.w800,
                            color:
                                isDown ? Colors.white : const Color(0xFF93C5FD),
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          );
        }),
      ],
    );
  }
}

@immutable
class _MusicalTypingKeySpec {
  const _MusicalTypingKeySpec({
    required this.logicalKey,
    required this.letter,
    required this.semitoneOffset,
    this.leftSlot = 0.0,
  });

  final LogicalKeyboardKey logicalKey;
  final String letter;
  final int semitoneOffset;
  final double leftSlot;
}
