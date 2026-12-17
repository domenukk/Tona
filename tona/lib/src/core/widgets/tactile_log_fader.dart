import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/gestures.dart'
    show
        GestureBinding,
        PointerDeviceKind,
        PointerScrollEvent,
        PointerSignalEvent,
        kPrimaryMouseButton;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../features/midi/midi.dart';
import '../../features/preferences/theme_manager.dart';
import '../constants/app_constants.dart';
import '../models/studio_collab_models.dart';
import '../models/studio_preferences_models.dart';
import 'tona_scroll_behavior.dart'
    show shouldYieldPointerScrollToHorizontalShelf;
import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

const double _kFaderSemanticsStepDb = 1.0;
const String _kFaderMidiTargetPrefix = 'fader:';
const String _kFaderMidiCategory = 'Mixer Fader';

StudioThemeData? _resolveTactileFaderTheme(BuildContext context) {
  final scope = StudioThemeScope.maybeOf(context);
  final scoped = scope?.theme;
  final mgrTheme = scope?.themeManager?.theme;
  if (scoped != null &&
      (scoped.mode == StudioThemeMode.abletonLight ||
          scoped.background.computeLuminance() > 0.45 ||
          (mgrTheme != null && scoped.mode != mgrTheme.mode)) &&
      (mgrTheme == null ||
          (mgrTheme.mode != StudioThemeMode.abletonLight &&
              mgrTheme.background.computeLuminance() <= 0.45))) {
    return scoped;
  }
  return mgrTheme ?? scoped;
}

TextStyle _faderMonoStyle(
  Color color, {
  FontWeight fontWeight = FontWeight.w700,
  double letterSpacing = 0.0,
}) => TextStyle(
  fontFamily: AppConstants.monoFontFamily,
  fontSize: 10.0,
  height: 1.0,
  letterSpacing: letterSpacing,
  fontWeight: fontWeight,
  color: color,
  fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
);

BoxDecoration _faderClearDeco() => BoxDecoration(
  color: Colors.transparent,
  borderRadius: BorderRadius.circular(5.0),
  border: Border.all(color: Colors.transparent, width: 0.8),
);

/// Imperative handle allowing a [TactileLogFader] or external badge to open
/// inline dB numeric text entry.
final class TactileLogFaderEntryController {
  VoidCallback? _openDirectEntry;

  /// Binds [callback] as the active inline dB entry opener.
  void bind(VoidCallback callback) => _openDirectEntry = callback;

  /// Unbinds [callback] if it is still the active opener.
  void unbind(VoidCallback callback) {
    if (_openDirectEntry == callback) _openDirectEntry = null;
  }

  /// Opens inline dB text entry on the attached fader or badge.
  void startDirectEntry() => _openDirectEntry?.call();
}

/// Hardware-Physics Logarithmic Channel Fader (`Track Z.1`, `M41.2`).
class TactileLogFader extends StatefulWidget {
  const TactileLogFader({
    super.key,
    required this.label,
    required this.volumeDb,
    required this.onChanged,
    this.onChangeEnd,
    this.minDb = -60.0,
    this.maxDb = 6.0,
    this.unityDb = 0.0,
    this.peakLevelL = 0.0,
    this.peakLevelR = 0.0,
    this.rmsLevelL = 0.0,
    this.rmsLevelR = 0.0,
    this.height = 140.0,
    this.width = 44.0,
    this.accentColor = AppConstants.accentCyan,
    this.showDbReadout = true,
    this.remoteTouch,
    this.onHoverInfoChanged,
    this.doubleClickResetToDefault,
    this.enableTouchGestures,
    this.clipLatched,
    this.onResetClipAndPeak,
    this.entryController,
    this.onRequestExternalDbEdit,
    this.midiTargetId,
  });

  static bool activeDefaultDoubleClickReset = true;
  static bool activeDefaultEnableTouchGestures = true;
  static const double normalWheelSweepPixels = 2000.0;
  static const double fineWheelSweepPixels = 20000.0;
  static const double minScaleHeightPx = 48.0;
  static const double minMinus12TickHeightPx = 112.0;
  static const double minMinus6TickHeightPx = 148.0;
  static const double minScaleTickSeparationPx = 14.0;
  static const Duration _wheelCommitDebounce = Duration(milliseconds: 120);

  final String label;
  final double volumeDb, minDb, maxDb, unityDb;
  final double peakLevelL, peakLevelR, rmsLevelL, rmsLevelR, height, width;
  final ValueChanged<double> onChanged;
  final ValueChanged<double>? onChangeEnd;
  final Color accentColor;
  final bool showDbReadout;
  final RemoteSliderSlidieState? remoteTouch;
  final ValueChanged<String>? onHoverInfoChanged;
  final bool? doubleClickResetToDefault, enableTouchGestures, clipLatched;
  final void Function({required bool altPressed})? onResetClipAndPeak;
  final TactileLogFaderEntryController? entryController;
  final VoidCallback? onRequestExternalDbEdit;
  final String? midiTargetId;

  /// Converts a dB value in `[minDb, maxDb]` to normalized travel `[0.0, 1.0]`
  /// where `0.0 dB` sits at `0.78` of vertical travel.
  static double dbToNormalizedTravel(
    double db, {
    double minDb = -60.0,
    double maxDb = 6.0,
  }) {
    final clamped = db.clamp(minDb, maxDb);
    if (clamped >= 0.0) {
      return 0.78 + 0.22 * (clamped / maxDb.clamp(0.1, 24.0));
    }
    return (((clamped - minDb) / (0.0 - minDb).clamp(1.0, 120.0)) * 0.78).clamp(
      0.0,
      0.78,
    );
  }

  /// Converts normalized travel `[0.0, 1.0]` back to dB in `[minDb, maxDb]`.
  static double normalizedTravelToDb(
    double norm, {
    double minDb = -60.0,
    double maxDb = 6.0,
  }) {
    final c = norm.clamp(0.0, 1.0);
    return c >= 0.78
        ? ((c - 0.78) / 0.22) * maxDb
        : minDb + (c / 0.78) * (0.0 - minDb);
  }

  /// Converts linear amplitude (`1.0 == 0.0 dBFS`) to dBFS in `[minDb, maxDb]`.
  static double linearAmplitudeToDb(
    double linearAmplitude, {
    double minDb = -60.0,
    double maxDb = 6.0,
  }) {
    if (!linearAmplitude.isFinite || linearAmplitude <= 1e-4) return minDb;
    return (20.0 * math.log(linearAmplitude) / math.ln10).clamp(minDb, maxDb);
  }

  /// Maps linear amplitude (`0 dBFS -> 0.78`, `-6 dBFS -> 0.702`, `-24 dBFS -> 0.468`)
  /// onto logarithmic fader travel `[0.0, 1.0]`.
  static double linearAmplitudeToMeterTravel(
    double linearAmplitude, {
    double minDb = -60.0,
    double maxDb = 6.0,
  }) {
    if (!linearAmplitude.isFinite || linearAmplitude <= 1e-4) return 0.0;
    return dbToNormalizedTravel(
      linearAmplitudeToDb(linearAmplitude, minDb: minDb, maxDb: maxDb),
      minDb: minDb,
      maxDb: maxDb,
    );
  }

  /// Resolves height-adaptive `(db, topPx)` scale tick marks for a fader track of [heightPx],
  /// omitting `-6 dB` when `< 148px`, omitting `-12 dB` when `< 112px`, and enforcing
  /// `>= 14px` vertical separation between every adjacent tick label (`M41.12`).
  static List<(double, double)> resolveVisibleScaleTicks({
    required double heightPx,
    double maxDb = 6.0,
  }) {
    if (!heightPx.isFinite || heightPx < minScaleHeightPx) {
      return const <(double, double)>[];
    }
    final candidates = <double>[
      maxDb,
      0.0,
      -48.0,
      -24.0,
      if (heightPx >= minMinus12TickHeightPx) -12.0,
      if (heightPx >= minMinus6TickHeightPx) -6.0,
    ];
    final accepted = <(double, double)>[];
    final travelSpan = heightPx - 14.0;
    final maxTop = math.max(0.0, heightPx - 10.0);
    for (final double db in candidates) {
      final double top =
          ((1.0 - dbToNormalizedTravel(db, maxDb: maxDb)) * travelSpan)
              .clamp(0.0, maxTop)
              .toDouble();
      if (accepted.every(
        ((double, double) prev) =>
            (prev.$2 - top).abs() >= minScaleTickSeparationPx,
      )) {
        accepted.add((db, top));
      }
    }
    accepted.sort(
      ((double, double) a, (double, double) b) => b.$1.compareTo(a.$1),
    );
    return accepted;
  }

  /// Parses an inline dB text entry (`"-6db"`, `"-12.5"`, `"0"`, `"-inf"`) without `RegExp`.
  static double parseDbValueInput(
    String input, {
    double minDb = -60.0,
    double maxDb = 6.0,
  }) {
    final clean = input.trim().toLowerCase();
    if (clean.isEmpty) throw const FormatException('Empty dB value input');
    if (const <String>{
      '-inf',
      '-infinity',
      '-inf db',
      '-infdb',
      'mute',
      'off',
    }.contains(clean)) {
      return minDb;
    }
    var numStr =
        clean.endsWith('db')
            ? clean.substring(0, clean.length - 2).trim()
            : clean;
    if (numStr.endsWith('.')) numStr = numStr.substring(0, numStr.length - 1);
    final parsed = double.tryParse(numStr);
    if (parsed == null) {
      throw FormatException('Invalid dB value input: "$input"');
    }
    return parsed.clamp(minDb, maxDb);
  }

  @override
  State<TactileLogFader> createState() => _TactileLogFaderState();
}

class _TactileLogFaderState extends State<TactileLogFader> {
  double _dragStartY = 0.0, _dragStartTravel = 0.78;
  double? _dragVolumeDb, _pendingWheelDb;
  bool _hasClipped = false, _hasMoved = false, _ctrlClickPending = false;
  bool _primaryDragActive = false;
  bool _isEditing = false, _hadFocus = false;
  Duration? _lastTapTimestamp;
  Offset _lastTapLocalPos = Offset.zero;
  Timer? _wheelCommitTimer;
  late final TextEditingController _textController;
  late final FocusNode _focusNode;

  @override
  void initState() {
    super.initState();
    _hasClipped = widget.peakLevelL > 1.0 || widget.peakLevelR > 1.0;
    _textController = TextEditingController();
    _focusNode = FocusNode(onKeyEvent: _handleEditKeyEvent)
      ..addListener(_handleFocusChanged);
    widget.entryController?.bind(_startDirectEntry);
  }

  @override
  void didUpdateWidget(covariant TactileLogFader oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.entryController != widget.entryController) {
      oldWidget.entryController?.unbind(_startDirectEntry);
      widget.entryController?.bind(_startDirectEntry);
    }
    if (widget.peakLevelL > 1.0 || widget.peakLevelR > 1.0) {
      _hasClipped = true;
    } else if (widget.clipLatched == false) {
      _hasClipped = false;
    }
    if (oldWidget.volumeDb != widget.volumeDb &&
        !_hasMoved &&
        _pendingWheelDb == null) {
      _dragVolumeDb = null;
    }
  }

  @override
  void dispose() {
    _wheelCommitTimer?.cancel();
    widget.entryController?.unbind(_startDirectEntry);
    _focusNode.removeListener(_handleFocusChanged);
    _focusNode.dispose();
    _textController.dispose();
    super.dispose();
  }

  KeyEventResult _handleEditKeyEvent(FocusNode node, KeyEvent event) {
    if (event is KeyDownEvent &&
        event.logicalKey == LogicalKeyboardKey.escape) {
      _isEditing = false;
      _hadFocus = false;
      if (mounted) setState(() {});
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  void _handleFocusChanged() {
    if (_focusNode.hasFocus) {
      _hadFocus = true;
    } else if (_hadFocus && _isEditing) {
      _hadFocus = false;
      _submitDirectDb(_textController.text);
    }
  }

  void _openDirectOrExternalDbEntry() {
    _flushWheelCommit();
    if (widget.onRequestExternalDbEdit != null) {
      widget.onRequestExternalDbEdit!();
      return;
    }
    _startDirectEntry();
  }

  void _startDirectEntry() {
    _flushWheelCommit();
    final seed = _formatDb(_dragVolumeDb ?? widget.volumeDb, compact: true);
    _hadFocus = false;
    setState(() {
      _isEditing = true;
      _textController.text = seed;
      _textController.selection = TextSelection(
        baseOffset: 0,
        extentOffset: seed.length,
      );
    });
    _focusNode.requestFocus();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && _isEditing && !_focusNode.hasFocus) {
        _focusNode.requestFocus();
      }
    });
  }

  void _submitDirectDb(String rawText) {
    if (!_isEditing) return;
    _isEditing = false;
    _hadFocus = false;
    try {
      final parsed = TactileLogFader.parseDbValueInput(
        rawText,
        minDb: widget.minDb,
        maxDb: widget.maxDb,
      );
      widget.onChanged(parsed);
      widget.onChangeEnd?.call(parsed);
      _notifyFaderMidi(parsed);
      _emitHover(parsed);
    } on FormatException catch (e) {
      debugPrint('TactileLogFader parseDbValueInput failed: $e');
    } finally {
      if (mounted) setState(() {});
    }
  }

  void _flushWheelCommit() {
    _wheelCommitTimer?.cancel();
    _wheelCommitTimer = null;
    final pending = _pendingWheelDb;
    _pendingWheelDb = null;
    if (pending != null) {
      if (mounted) setState(() => _dragVolumeDb = null);
      widget.onChangeEnd?.call(pending);
    }
  }

  void _handlePointerSignal(PointerSignalEvent event) {
    if (event is! PointerScrollEvent || _isEditing) return;
    if (shouldYieldPointerScrollToHorizontalShelf(context, event)) return;
    GestureBinding.instance.pointerSignalResolver.register(event, (
      PointerSignalEvent resolved,
    ) {
      if (!mounted || resolved is! PointerScrollEvent) return;
      final rawDelta =
          resolved.scrollDelta.dy != 0.0
              ? resolved.scrollDelta.dy
              : resolved.scrollDelta.dx;
      if (rawDelta.abs() < 1e-6) return;
      final sweep =
          HardwareKeyboard.instance.isShiftPressed
              ? TactileLogFader.fineWheelSweepPixels
              : TactileLogFader.normalWheelSweepPixels;
      final curNorm = TactileLogFader.dbToNormalizedTravel(
        _dragVolumeDb ?? widget.volumeDb,
        minDb: widget.minDb,
        maxDb: widget.maxDb,
      );
      final nextDb = TactileLogFader.normalizedTravelToDb(
        (curNorm - rawDelta / sweep).clamp(0.0, 1.0),
        minDb: widget.minDb,
        maxDb: widget.maxDb,
      );
      setState(() => _dragVolumeDb = nextDb);
      _pendingWheelDb = nextDb;
      widget.onChanged(nextDb);
      _notifyFaderMidi(nextDb);
      _emitHover(nextDb);
      _wheelCommitTimer?.cancel();
      _wheelCommitTimer = Timer(
        TactileLogFader._wheelCommitDebounce,
        _flushWheelCommit,
      );
    });
  }

  String _formatDb(
    double db, {
    bool compact = false,
    bool ultraCompact = false,
  }) {
    if (db <= widget.minDb + 0.5) {
      return (compact || ultraCompact) ? '-inf' : '-inf dB';
    }
    final sign = db > 0.0 ? '+' : '';
    final dec = (compact || ultraCompact) && db.abs() >= 10.0 ? 0 : 1;
    return ultraCompact
        ? '$sign${db.toStringAsFixed(dec)}'
        : '$sign${db.toStringAsFixed(dec)} dB';
  }

  String get _resolvedMidiTargetId =>
      widget.midiTargetId ??
      '$_kFaderMidiTargetPrefix${widget.label.toLowerCase().replaceAll(' ', '_')}';

  void _notifyFaderMidi(double db) {
    MidiLearnManager.instance.sendFeedbackForTarget(_resolvedMidiTargetId, db);
  }

  void _emitHover(double db) {
    widget.onHoverInfoChanged?.call(
      '${widget.label} Fader: ${_formatDb(db)} (Ctrl/Tap: Direct Entry | Shift: Fine 10x | Double-tap: 0.0 dB)',
    );
  }

  Widget _buildInlineDbField(
    Color textAccent,
    StudioThemeData? studioTheme,
    bool isLightTheme,
  ) {
    final border = OutlineInputBorder(
      borderRadius: BorderRadius.circular(5.0),
      borderSide: BorderSide(color: textAccent, width: 0.8),
    );
    return StudioTextInputRegion(
      child: SizedBox(
        height: 18.0,
        child: Focus(
          onKeyEvent: (FocusNode node, KeyEvent event) {
            if (event is KeyDownEvent &&
                event.logicalKey == LogicalKeyboardKey.escape) {
              setState(() {
                _isEditing = false;
                _hadFocus = false;
              });
              return KeyEventResult.handled;
            }
            return KeyEventResult.ignored;
          },
          child: TextField(
            key: Key('fader_db_input_${widget.label}'),
            controller: _textController,
            focusNode: _focusNode,
            selectionControls: EmptyTextSelectionControls(),
            autofocus: true,
            textAlign: TextAlign.center,
            style: _faderMonoStyle(textAccent),
            cursorColor: textAccent,
            decoration: InputDecoration(
              isDense: true,
              contentPadding: const EdgeInsets.symmetric(
                horizontal: 2.0,
                vertical: 1.0,
              ),
              filled: true,
              fillColor:
                  isLightTheme ? studioTheme!.card : const Color(0xFF1E2430),
              border: border,
              enabledBorder: border,
              focusedBorder: border,
            ),
            textInputAction: TextInputAction.done,
            onSubmitted: _submitDirectDb,
          ),
        ),
      ),
    );
  }

  void _onPointerDown(
    PointerDownEvent event,
    double norm,
    double effectiveDb,
    bool allowTouch,
    VoidCallback resetToUnity,
  ) {
    if (!allowTouch && event.kind == PointerDeviceKind.touch) return;
    _flushWheelCommit();
    if (event.buttons != 0 && (event.buttons & kPrimaryMouseButton) == 0) {
      _primaryDragActive = false;
      _ctrlClickPending = false;
      _hasMoved = false;
      _dragVolumeDb = null;
      return;
    }
    // Ignore double-tap detection in the top 13px Clip LED strip so Clip LED taps stay isolated
    if (event.localPosition.dy > 13.0 &&
        !HardwareKeyboard.instance.isControlPressed) {
      final prevStamp = _lastTapTimestamp;
      final dist = (event.localPosition - _lastTapLocalPos).distance;
      _lastTapLocalPos = event.localPosition;
      if (prevStamp != null) {
        final dt = event.timeStamp - prevStamp;
        if (dt >= Duration.zero &&
            dt <= TonaZeroLatencyTap.doubleTapTimeout &&
            dist < 18.0) {
          _lastTapTimestamp = null;
          _primaryDragActive = false;
          resetToUnity();
          return;
        }
      }
      _lastTapTimestamp = event.timeStamp;
    }
    if ((event.buttons == 0 || (event.buttons & kPrimaryMouseButton) != 0) &&
        HardwareKeyboard.instance.isControlPressed) {
      _ctrlClickPending = true;
      _primaryDragActive = false;
      _hasMoved = false;
      _dragVolumeDb = null;
      return;
    }
    _ctrlClickPending = false;
    _primaryDragActive = true;
    _dragVolumeDb = widget.volumeDb;
    _dragStartY = event.localPosition.dy;
    _dragStartTravel = norm;
    _hasMoved = false;
    _emitHover(effectiveDb);
  }

  void _onPointerMove(PointerMoveEvent event, bool allowTouch) {
    if (_isEditing ||
        !_primaryDragActive ||
        (!allowTouch && event.kind == PointerDeviceKind.touch) ||
        (event.buttons != 0 && (event.buttons & kPrimaryMouseButton) == 0)) {
      return;
    }
    final dy = _dragStartY - event.localPosition.dy;
    if (!_hasMoved && dy.abs() < 0.5) return;
    _hasMoved = true;
    _lastTapTimestamp = null;
    final isFine = HardwareKeyboard.instance.isShiftPressed;
    final sweepPx = isFine ? widget.height * 10.0 : widget.height;
    final nextNorm = (_dragStartTravel + dy / sweepPx.clamp(40.0, 4000.0))
        .clamp(0.0, 1.0);
    var nextDb = TactileLogFader.normalizedTravelToDb(
      nextNorm,
      minDb: widget.minDb,
      maxDb: widget.maxDb,
    );
    if ((nextDb - widget.unityDb).abs() < 0.25 && !isFine) {
      nextDb = widget.unityDb;
    }
    setState(() => _dragVolumeDb = nextDb);
    widget.onChanged(nextDb);
    _notifyFaderMidi(nextDb);
    _emitHover(nextDb);
  }

  @override
  Widget build(BuildContext context) {
    final themeListener =
        StudioThemeScope.maybeOf(context)?.themeManager ??
        Listenable.merge(const <Listenable?>[]);
    return ListenableBuilder(
      listenable: themeListener,
      builder: (BuildContext context, _) {
        final effectiveDb = _dragVolumeDb ?? widget.volumeDb;
        final norm = TactileLogFader.dbToNormalizedTravel(
          effectiveDb,
          minDb: widget.minDb,
          maxDb: widget.maxDb,
        );
        final peerTouch = widget.remoteTouch;
        final isClip =
            (widget.clipLatched ?? _hasClipped) ||
            widget.peakLevelL > 1.0 ||
            widget.peakLevelR > 1.0;
        final studioTheme = _resolveTactileFaderTheme(context);
        final isLightTheme =
            studioTheme != null &&
            (studioTheme.mode == StudioThemeMode.abletonLight ||
                studioTheme.background.computeLuminance() > 0.45);
        final rawPeerColor = peerTouch?.peerColor;
        final peerColor =
            (isLightTheme &&
                    rawPeerColor != null &&
                    rawPeerColor.computeLuminance() > 0.35)
                ? Color.lerp(rawPeerColor, const Color(0xFF0F172A), 0.45)!
                : rawPeerColor;
        final wellBgColor =
            isLightTheme ? studioTheme.surface : const Color(0xFF0E121A);
        final wellBorderColor =
            peerColor ??
            (isLightTheme ? studioTheme.divider : const Color(0xFF232B3B));
        final unlitLedColor =
            isLightTheme ? studioTheme.card : const Color(0xFF1E2636);
        final unlitLedBorder =
            isLightTheme ? studioTheme.divider : const Color(0xFF2E384D);
        final textAccent =
            (isLightTheme && widget.accentColor.computeLuminance() > 0.22)
                ? Color.lerp(widget.accentColor, const Color(0xFF0F172A), 0.58)!
                : widget.accentColor;

        final allowReset =
            widget.doubleClickResetToDefault ??
            TactileLogFader.activeDefaultDoubleClickReset;
        final allowTouch =
            widget.enableTouchGestures ??
            TactileLogFader.activeDefaultEnableTouchGestures;

        void resetToUnity() {
          _flushWheelCommit();
          _primaryDragActive = false;
          if (!allowReset) return;
          setState(() {
            _dragVolumeDb = null;
            _hasMoved = false;
          });
          widget.onChanged(widget.unityDb);
          widget.onChangeEnd?.call(widget.unityDb);
          _notifyFaderMidi(widget.unityDb);
          _emitHover(widget.unityDb);
        }

        final faderTargetId = _resolvedMidiTargetId;

        void resetClipLed() {
          final isAlt = HardwareKeyboard.instance.isAltPressed;
          setState(() => _hasClipped = false);
          widget.onResetClipAndPeak?.call(altPressed: isAlt);
          MidiLearnManager.instance.sendFeedbackForTarget(
            '$faderTargetId.clip_led_reset',
            0.0,
          );
        }

        void stepByDb(double deltaDb) {
          final nextDb = (effectiveDb + deltaDb).clamp(
            widget.minDb,
            widget.maxDb,
          );
          setState(() => _dragVolumeDb = null);
          widget.onChanged(nextDb);
          widget.onChangeEnd?.call(nextDb);
          _notifyFaderMidi(nextDb);
          _emitHover(nextDb);
        }

        final dbSpacing =
            widget.width < 40.0
                ? -0.75
                : (widget.width < 56.0
                    ? -0.65
                    : (widget.width < 64.0 ? -0.3 : 0.0));
        final incDb = (effectiveDb + _kFaderSemanticsStepDb).clamp(
          widget.minDb,
          widget.maxDb,
        );
        final decDb = (effectiveDb - _kFaderSemanticsStepDb).clamp(
          widget.minDb,
          widget.maxDb,
        );

        return Semantics(
          slider: true,
          label: '${widget.label} fader',
          value: _formatDb(effectiveDb),
          increasedValue: _formatDb(incDb),
          decreasedValue: _formatDb(decDb),
          onIncrease: () => stepByDb(_kFaderSemanticsStepDb),
          onDecrease: () => stepByDb(-_kFaderSemanticsStepDb),
          child: MidiLearnTargetWidget(
            target: MidiLearnTarget(
              id: faderTargetId,
              label: '${widget.label} Volume',
              category: _kFaderMidiCategory,
              minValue: widget.minDb,
              maxValue: widget.maxDb,
              defaultValue: widget.unityDb,
              currentValueGetter: () => widget.volumeDb,
              normalizedToValueMapper:
                  (double n) => TactileLogFader.normalizedTravelToDb(
                    n,
                    minDb: widget.minDb,
                    maxDb: widget.maxDb,
                  ),
              valueToNormalizedMapper:
                  (double db) => TactileLogFader.dbToNormalizedTravel(
                    db,
                    minDb: widget.minDb,
                    maxDb: widget.maxDb,
                  ),
              onValueChanged: (double mappedDb) {
                final clamped = mappedDb.clamp(widget.minDb, widget.maxDb);
                widget.onChanged(clamped);
                widget.onChangeEnd?.call(clamped);
              },
            ),
            child: RepaintBoundary(
              child: MouseRegion(
                onEnter: (_) => _emitHover(effectiveDb),
                onExit: (_) => _flushWheelCommit(),
                child: Listener(
                  behavior: HitTestBehavior.opaque,
                  onPointerSignal: _handlePointerSignal,
                  onPointerDown:
                      (PointerDownEvent e) => _onPointerDown(
                        e,
                        norm,
                        effectiveDb,
                        allowTouch,
                        resetToUnity,
                      ),
                  onPointerMove:
                      (PointerMoveEvent e) => _onPointerMove(e, allowTouch),
                  onPointerUp: (_) {
                    _primaryDragActive = false;
                    if (_ctrlClickPending && !_hasMoved) {
                      _ctrlClickPending = false;
                      _openDirectOrExternalDbEntry();
                      return;
                    }
                    _ctrlClickPending = false;
                    if (_hasMoved) {
                      final endDb = _dragVolumeDb ?? widget.volumeDb;
                      setState(() {
                        _dragVolumeDb = null;
                        _hasMoved = false;
                      });
                      widget.onChangeEnd?.call(endDb);
                    } else {
                      _dragVolumeDb = null;
                    }
                  },
                  onPointerCancel: (_) {
                    _primaryDragActive = false;
                    _ctrlClickPending = false;
                    if (_hasMoved) {
                      final restoreDb = widget.volumeDb;
                      setState(() {
                        _dragVolumeDb = null;
                        _hasMoved = false;
                      });
                      widget.onChanged(restoreDb);
                    } else {
                      _dragVolumeDb = null;
                    }
                  },
                  child: GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onSecondaryTapUp: (_) {
                      if (!MidiLearnManager.instance.isLearnModeActive) {
                        _openDirectOrExternalDbEntry();
                      }
                    },
                    child: Container(
                      width: widget.width,
                      height: widget.height,
                      padding: const EdgeInsets.symmetric(
                        horizontal: 4,
                        vertical: 4,
                      ),
                      decoration: BoxDecoration(
                        color: wellBgColor,
                        borderRadius: BorderRadius.circular(5.0),
                        border: Border.all(color: wellBorderColor, width: 0.8),
                      ),
                      child: Column(
                        children: <Widget>[
                          TonaZeroLatencyTap(
                            gestureKey: Key('fader_clip_led_${widget.label}'),
                            behavior: HitTestBehavior.opaque,
                            onTap: resetClipLed,
                            onDoubleTap: resetClipLed,
                            child: Container(
                              key: Key('fader_clip_led_box_${widget.label}'),
                              height: 6,
                              width: double.infinity,
                              decoration: BoxDecoration(
                                color:
                                    isClip
                                        ? AppConstants.statusError
                                        : unlitLedColor,
                                borderRadius: BorderRadius.circular(2.0),
                                border: Border.all(
                                  color: (isClip
                                          ? AppConstants.statusError
                                          : unlitLedBorder)
                                      .withValues(alpha: 0.75),
                                  width: 0.8,
                                ),
                              ),
                            ),
                          ),
                          const SizedBox(height: 3),
                          if (peerTouch != null && peerColor != null)
                            GestureDetector(
                              behavior: HitTestBehavior.opaque,
                              onDoubleTap: resetToUnity,
                              child: Container(
                                key: Key('fader_peer_nametag_${widget.label}'),
                                height: 18.0,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 4.0,
                                ),
                                decoration: _faderClearDeco(),
                                child: Center(
                                  widthFactor: 1.0,
                                  child: Text(
                                    peerTouch.displayName.split(' ').first,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: _faderMonoStyle(
                                      peerColor,
                                      fontWeight: FontWeight.w800,
                                    ),
                                  ),
                                ),
                              ),
                            ),
                          Expanded(
                            child: _buildTrackStack(
                              norm: norm,
                              peerColor: peerColor,
                              textAccent: textAccent,
                              studioTheme: studioTheme,
                              isLightTheme: isLightTheme,
                            ),
                          ),
                          if (widget.showDbReadout ||
                              (_isEditing &&
                                  widget.onRequestExternalDbEdit ==
                                      null)) ...<Widget>[
                            const SizedBox(height: 2),
                            if (_isEditing)
                              _buildInlineDbField(
                                textAccent,
                                studioTheme,
                                isLightTheme,
                              )
                            else
                              TonaZeroLatencyTap(
                                behavior: HitTestBehavior.opaque,
                                onTap: _startDirectEntry,
                                onDoubleTap: resetToUnity,
                                onSecondaryTapUp: (_) {
                                  if (!MidiLearnManager
                                      .instance
                                      .isLearnModeActive) {
                                    _startDirectEntry();
                                  }
                                },
                                child: Container(
                                  key: Key('fader_db_badge_${widget.label}'),
                                  height: 15.0,
                                  padding: EdgeInsets.symmetric(
                                    horizontal: widget.width < 56.0 ? 0.0 : 2.5,
                                  ),
                                  decoration: _faderClearDeco(),
                                  child: Center(
                                    widthFactor: 1.0,
                                    child: Text(
                                      _formatDb(
                                        effectiveDb,
                                        compact: widget.width < 58.0,
                                        ultraCompact: widget.width < 46.0,
                                      ),
                                      key: Key(
                                        'fader_db_readout_${widget.label}',
                                      ),
                                      maxLines: 1,
                                      softWrap: false,
                                      textAlign: TextAlign.center,
                                      style: _faderMonoStyle(
                                        textAccent,
                                        letterSpacing: dbSpacing,
                                      ),
                                    ),
                                  ),
                                ),
                              ),
                          ],
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        );
      },
    );
  }

  Widget _buildTrackStack({
    required double norm,
    required Color? peerColor,
    required Color textAccent,
    required StudioThemeData? studioTheme,
    required bool isLightTheme,
  }) {
    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints constraints) {
        final trackH = constraints.maxHeight;
        final maxTravel = trackH > 14.0 ? trackH - 14.0 : 0.0;
        final capY = ((1.0 - norm) * maxTravel).clamp(0.0, maxTravel);
        final unityY = ((1.0 - 0.78) * maxTravel).clamp(0.0, maxTravel);
        return Stack(
          alignment: Alignment.center,
          children: <Widget>[
            Positioned(
              top: unityY + 6,
              left: 0,
              right: 0,
              child: Container(
                height: 1.2,
                color: (isLightTheme
                        ? const Color(0xFFB45309)
                        : AppConstants.accentAmber)
                    .withValues(alpha: 0.65),
              ),
            ),
            Row(
              mainAxisAlignment: MainAxisAlignment.center,
              children: <Widget>[
                _buildMeterColumn(
                  trackH,
                  widget.peakLevelL,
                  widget.rmsLevelL,
                  'L',
                  studioTheme,
                  isLightTheme,
                ),
                const SizedBox(width: 8),
                _buildMeterColumn(
                  trackH,
                  widget.peakLevelR,
                  widget.rmsLevelR,
                  'R',
                  studioTheme,
                  isLightTheme,
                ),
              ],
            ),
            Positioned(
              top: capY,
              left: 2,
              right: 2,
              child: Container(
                key: Key('fader_cap_${widget.label}'),
                height: 14,
                decoration: BoxDecoration(
                  color: peerColor ?? textAccent,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(color: Colors.white, width: 0.8),
                ),
                child: Center(
                  child: Container(
                    height: 1.5,
                    width: 14,
                    color: isLightTheme ? Colors.white : Colors.black,
                  ),
                ),
              ),
            ),
          ],
        );
      },
    );
  }

  Widget _buildMeterColumn(
    double maxH,
    double peakLevel,
    double rmsLevel,
    String channel,
    StudioThemeData? studioTheme,
    bool isLightTheme,
  ) {
    final peakDb = TactileLogFader.linearAmplitudeToDb(
      peakLevel,
      minDb: widget.minDb,
      maxDb: widget.maxDb,
    );
    final peakNorm = TactileLogFader.linearAmplitudeToMeterTravel(
      peakLevel,
      minDb: widget.minDb,
      maxDb: widget.maxDb,
    );
    final rmsNorm =
        rmsLevel > 1e-4
            ? math.min(
              peakNorm > 0.0 ? peakNorm : 1.0,
              TactileLogFader.linearAmplitudeToMeterTravel(
                rmsLevel,
                minDb: widget.minDb,
                maxDb: widget.maxDb,
              ),
            )
            : 0.0;
    final green =
        isLightTheme
            ? (studioTheme?.meterGreen ?? const Color(0xFF047857))
            : (studioTheme?.meterGreen ?? AppConstants.statusGreen);
    final yellow =
        isLightTheme
            ? (studioTheme?.meterYellow ?? const Color(0xFFB45309))
            : (studioTheme?.meterYellow ?? AppConstants.accentAmber);
    final warmOrange =
        isLightTheme ? const Color(0xFFC2410C) : const Color(0xFFF97316);
    final clipRed =
        isLightTheme
            ? (studioTheme?.meterRed ?? const Color(0xFFB91C1C))
            : (studioTheme?.meterRed ?? AppConstants.statusError);
    final meterColor =
        peakLevel > 1.0
            ? clipRed
            : (peakDb > -6.0 ? warmOrange : (peakDb > -18.0 ? yellow : green));
    final trackBg =
        isLightTheme && studioTheme != null
            ? studioTheme.card
            : (studioTheme?.faderTrack ?? const Color(0xFF090C12));
    final peakH = (maxH * peakNorm).clamp(0.0, maxH);
    final rmsH = (maxH * rmsNorm).clamp(0.0, peakH);
    final crestH = peakH > 0.0 ? math.min(2.0, peakH) : 0.0;
    final headroomGapH = math.max(0.0, peakH - rmsH - crestH);

    return Container(
      key: Key('fader_meter_col_${channel}_${widget.label}'),
      width: 5.0,
      height: maxH,
      decoration: BoxDecoration(
        color: trackBg,
        borderRadius: BorderRadius.circular(2.0),
      ),
      child: Stack(
        alignment: Alignment.bottomCenter,
        children: <Widget>[
          Container(
            key: Key('fader_meter_fill_${channel}_${widget.label}'),
            width: double.infinity,
            height: peakH,
            decoration: BoxDecoration(
              borderRadius: BorderRadius.circular(1.5),
              color: meterColor,
            ),
          ),
          if (rmsH > 0.0 && headroomGapH > 0.0)
            Positioned(
              left: 0.0,
              right: 0.0,
              bottom: rmsH,
              height: headroomGapH,
              child: ColoredBox(color: trackBg.withValues(alpha: 0.62)),
            ),
          if (rmsH > 0.0)
            Positioned(
              left: 0.0,
              right: 0.0,
              bottom: 0.0,
              height: rmsH,
              child: DecoratedBox(
                key: Key('fader_meter_rms_${channel}_${widget.label}'),
                decoration: BoxDecoration(
                  borderRadius: BorderRadius.circular(1.5),
                  color: meterColor,
                ),
              ),
            ),
          if (crestH > 0.0)
            Positioned(
              left: 0.0,
              right: 0.0,
              bottom: math.max(0.0, peakH - crestH),
              height: crestH,
              child: DecoratedBox(
                key: Key('fader_meter_peak_crest_${channel}_${widget.label}'),
                decoration: BoxDecoration(
                  borderRadius: BorderRadius.circular(1.0),
                  color:
                      peakLevel > 1.0
                          ? clipRed
                          : (isLightTheme ? meterColor : Colors.white),
                ),
              ),
            ),
        ],
      ),
    );
  }
}
