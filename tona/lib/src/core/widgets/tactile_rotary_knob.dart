import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/gestures.dart'
    show
        GestureBinding,
        PointerScrollEvent,
        PointerSignalEvent,
        kPrimaryMouseButton;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../features/midi/midi.dart';
import '../models/tona_unit.dart';
import '../../features/preferences/theme_manager.dart';
import '../constants/app_constants.dart';
import '../models/studio_collab_models.dart';
import '../models/studio_preferences_models.dart';
import 'tona_scroll_behavior.dart'
    show shouldYieldPointerScrollToHorizontalShelf;
import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

part 'tactile_rotary_knob_painter_part.dart';

const double _kKnobSemanticsStepNorm = 0.05;
const String _kKnobMidiTargetPrefix = 'knob:';
const String _kKnobMidiCategory = 'Rotary Knob';

StudioThemeData? _resolveTactileKnobTheme(BuildContext context) {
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

/// Tactile hardware-grade vector rotary knob with modulation rings,
/// multiplayer touch halo feedback, double-click reset, and inline text entry.
class TactileRotaryKnob extends StatefulWidget {
  const TactileRotaryKnob({
    super.key,
    required this.label,
    required this.value,
    required this.onChanged,
    this.onChangeEnd,
    this.min = 0.0,
    this.max = 1.0,
    this.defaultValue = 0.5,
    this.unit = '',
    this.bpm,
    this.formattedValue,
    this.displayValue,
    this.size = 54.0,
    this.accentColor = AppConstants.accentCyan,
    this.modDepth = 0.0,
    this.modTelemetryValue = 0.0,
    this.onModDepthChanged,
    this.onModulationDepthChanged,
    this.onModDepthChangeEnd,
    this.remoteTouch,
    this.onHoverInfo,
    this.onHoverInfoChanged,
    this.isBipolar = false,
    this.isLogarithmic = false,
    this.midiTargetId,
    this.midiLearnTarget,
    this.learnManager,
    this.dragMode,
    this.doubleClickResetToDefault,
    this.showLabelAndValue = true,
    this.gestureKey,
    this.onRequestExternalEdit,
  });

  /// Active global knob drag mode synced from [DisplayInputPreferences].
  static KnobDragMode activeDefaultDragMode = KnobDragMode.verticalLinear;

  /// Active global double-click reset toggle synced from [DisplayInputPreferences].
  static bool activeDefaultDoubleClickReset = true;

  /// Vertical pixel distance for a full `0.0 -> 1.0` normal parameter sweep.
  static const double normalSweepPixels = 150.0;

  /// Vertical pixel distance for a `10x` fine `Shift` parameter sweep (`1500.0 px`).
  static const double fineSweepPixels = 1500.0;

  /// Scroll-wheel delta pixels for a full `0.0 -> 1.0` normal sweep.
  static const double normalWheelSweepPixels = 2000.0;

  /// Scroll-wheel delta pixels for a `10x` fine `Shift` sweep (`20000.0 px`).
  static const double fineWheelSweepPixels = 20000.0;

  static const Duration _wheelCommitDebounce = Duration(milliseconds: 120);

  static double valueToNormalized(
    double value,
    double min,
    double max, {
    bool isLogarithmic = false,
  }) {
    if (max <= min) return 0.0;
    final clamped = value.clamp(min, max);
    if (isLogarithmic && min > 0.0 && max / min > 1.0) {
      return (math.log(clamped / min) / math.log(max / min)).clamp(0.0, 1.0);
    }
    return ((clamped - min) / (max - min)).clamp(0.0, 1.0);
  }

  static double normalizedToValue(
    double norm,
    double min,
    double max, {
    bool isLogarithmic = false,
  }) {
    if (max <= min) return min;
    final clampedNorm = norm.clamp(0.0, 1.0);
    if (isLogarithmic && min > 0.0 && max / min > 1.0) {
      return (min * math.pow(max / min, clampedNorm)).toDouble().clamp(
        min,
        max,
      );
    }
    return (min + clampedNorm * (max - min)).clamp(min, max);
  }

  /// Computes the canvas offset for the live modulation telemetry indicator dot on the outer modulation ring.
  static Offset computeModTelemetryDotOffset({
    required Size size,
    required double normalizedValue,
    required double modDepth,
    required double modTelemetry,
  }) {
    final center = Offset(size.width / 2.0, size.height / 2.0);
    final radius = size.width / 2.0 - 4.0;
    final modLiveNorm = (normalizedValue +
            modDepth * modTelemetry.clamp(-1.0, 1.0))
        .clamp(0.0, 1.0);
    final modLiveAngle =
        _KnobVectorPainter._startAngle +
        modLiveNorm * _KnobVectorPainter._sweepAngle;
    return center +
        Offset(
          math.cos(modLiveAngle) * radius,
          math.sin(modLiveAngle) * radius,
        );
  }

  final String label;
  final double value;
  final ValueChanged<double> onChanged;
  final ValueChanged<double>? onChangeEnd;
  final double min;
  final double max;
  final double defaultValue;
  final String unit;
  final double? bpm;
  final String? formattedValue;
  final String? displayValue;
  final double size;
  final Color accentColor;
  final double modDepth; // -1.0 .. 1.0 modulation range
  final double modTelemetryValue; // Current animated modulation position
  final ValueChanged<double>? onModDepthChanged;
  final ValueChanged<double>? onModulationDepthChanged;
  final ValueChanged<double>? onModDepthChangeEnd;
  final RemoteSliderSlidieState?
  remoteTouch; // Peer halo when another producer touches it
  final void Function(String info)? onHoverInfo;
  final void Function(String info)? onHoverInfoChanged;
  final bool isBipolar;
  final bool isLogarithmic;
  final String? midiTargetId;
  final MidiLearnTarget? midiLearnTarget;
  final MidiLearnManager? learnManager;
  final KnobDragMode? dragMode;
  final bool? doubleClickResetToDefault;
  final bool showLabelAndValue;
  final Key? gestureKey;
  final VoidCallback? onRequestExternalEdit;

  static double? _parseTempoDivisionToTargetUnit(
    String clean, {
    required String targetUnit,
    required double bpm,
    required double max,
  }) {
    final slashIdx = clean.indexOf('/');
    if (slashIdx <= 0 || clean.lastIndexOf('/') != slashIdx) {
      return null;
    }
    final lhs = clean.substring(0, slashIdx).trim();
    var rhs = clean.substring(slashIdx + 1).trim();
    if (lhs.isEmpty || rhs.isEmpty) {
      return null;
    }
    double divisionFactor = 1.0;
    if (rhs.endsWith('triplet')) {
      divisionFactor = 2.0 / 3.0;
      rhs = rhs.substring(0, rhs.length - 7).trim();
    } else if (rhs.endsWith('trip')) {
      divisionFactor = 2.0 / 3.0;
      rhs = rhs.substring(0, rhs.length - 4).trim();
    } else if (rhs.endsWith('t')) {
      divisionFactor = 2.0 / 3.0;
      rhs = rhs.substring(0, rhs.length - 1).trim();
    } else if (rhs.endsWith('dotted')) {
      divisionFactor = 1.5;
      rhs = rhs.substring(0, rhs.length - 6).trim();
    } else if (rhs.endsWith('dot')) {
      divisionFactor = 1.5;
      rhs = rhs.substring(0, rhs.length - 3).trim();
    } else if (rhs.endsWith('d') || rhs.endsWith('.')) {
      divisionFactor = 1.5;
      rhs = rhs.substring(0, rhs.length - 1).trim();
    }
    final numerator = double.tryParse(lhs);
    final denominator = double.tryParse(rhs);
    if (numerator == null ||
        numerator <= 0.0 ||
        denominator == null ||
        denominator <= 0.0) {
      return null;
    }
    final safeBpm = bpm.isFinite && bpm > 0.0 ? bpm.clamp(20.0, 400.0) : 120.0;
    final beats = (numerator / denominator) * 4.0 * divisionFactor;
    final seconds = beats * (60.0 / safeBpm);
    return switch (targetUnit) {
      'ms' || 'msec' => seconds * 1000.0,
      's' || 'sec' || 'secs' => seconds,
      'hz' => seconds > 1e-9 ? (1.0 / seconds) : max,
      'khz' => seconds > 1e-9 ? (0.001 / seconds) : max,
      'beat' || 'beats' => beats,
      _ => (max.isFinite && max >= 50.0) ? seconds * 1000.0 : seconds,
    };
  }

  static (String, String) _splitNumericAndUnitSuffix(String clean) {
    const orderedSuffixes = <(String, String)>[
      ('semitones', 'st'),
      ('semitone', 'st'),
      ('cents', 'ct'),
      ('cent', 'ct'),
      ('msec', 'ms'),
      ('secs', 's'),
      ('khz', 'khz'),
      ('bpm', 'bpm'),
      ('sec', 's'),
      ('hz', 'hz'),
      ('db', 'db'),
      ('ct', 'ct'),
      ('st', 'st'),
      ('ms', 'ms'),
      ('k', 'k'),
      ('s', 's'),
      ('%', '%'),
    ];
    for (final (String rawSuffix, String canonical) in orderedSuffixes) {
      if (clean.endsWith(rawSuffix)) {
        final head = clean.substring(0, clean.length - rawSuffix.length).trim();
        return (head, canonical);
      }
    }
    return (clean, '');
  }

  /// Parses an inline numeric unit entry string (`"1.2khz"`, `"1.2k"`, `"1200hz"`,
  /// `"0.5s"`, `"45ms"`, `"50ct"`, `"-6db"`, `"-inf"`, `"50%"`, `"1/8t"`, `"1/16d"`)
  /// into [targetUnit] without `RegExp`, clamping the result to `[min .. max]`.
  static double parseUnitValueInput(
    String input, {
    double min = double.negativeInfinity,
    double max = double.infinity,
    String? targetUnit,
    double? bpm,
  }) {
    final clean = input.trim().toLowerCase();
    if (clean.isEmpty) {
      throw const FormatException('Empty unit value input');
    }
    final effTarget = (targetUnit ?? '').trim().toLowerCase().replaceFirst(
      '.',
      '',
    );
    if (clean == '-inf' ||
        clean == '-infinity' ||
        clean == '-inf db' ||
        clean == '-infdb') {
      return (min.isFinite ? min : -60.0).clamp(min, max);
    }

    final divisionVal = _parseTempoDivisionToTargetUnit(
      clean,
      targetUnit: effTarget,
      bpm: bpm ?? 120.0,
      max: max,
    );
    if (divisionVal != null) {
      return divisionVal.clamp(min, max);
    }

    var (String numericPart, String sourceUnit) = _splitNumericAndUnitSuffix(
      clean,
    );
    if (numericPart.endsWith('.')) {
      numericPart = numericPart.substring(0, numericPart.length - 1);
    }
    final parsed = double.tryParse(numericPart);
    if (parsed == null) {
      throw FormatException('Invalid numeric unit input: "$input"');
    }

    final parsedSourceUnit = TonaUnit.parse(sourceUnit);
    final parsedTargetUnit = TonaUnit.parse(effTarget);
    final double converted = switch (parsedSourceUnit) {
      TonaUnit.khz =>
        parsedTargetUnit == TonaUnit.khz
            ? parsed
            : parsed * TonaUnit.khzToHzScale,
      TonaUnit.hz =>
        parsedTargetUnit == TonaUnit.khz
            ? parsed * TonaUnit.hzToKhzScale
            : parsed,
      TonaUnit.ms =>
        (parsedTargetUnit == TonaUnit.seconds ||
                (parsedTargetUnit == TonaUnit.normalized &&
                    max.isFinite &&
                    max <= TonaUnit.secondsMaxBoundForMsHeuristic))
            ? parsed * TonaUnit.msToSecondsScale
            : parsed,
      TonaUnit.seconds =>
        (parsedTargetUnit == TonaUnit.ms ||
                (parsedTargetUnit == TonaUnit.normalized &&
                    max.isFinite &&
                    max >= 50.0))
            ? parsed * TonaUnit.secondsToMsScale
            : parsed,
      TonaUnit.cents =>
        parsedTargetUnit == TonaUnit.cents
            ? parsed
            : parsed * TonaUnit.centsToSemitoneScale,
      TonaUnit.semitones =>
        parsedTargetUnit == TonaUnit.cents
            ? parsed * TonaUnit.semitoneToCentsScale
            : parsed,
      TonaUnit.percent =>
        (max.isFinite && max <= 2.0001)
            ? parsed * TonaUnit.percentToUnitScale
            : parsed,
      _ => parsed,
    };

    return converted.clamp(min, max);
  }

  @override
  State<TactileRotaryKnob> createState() => _TactileRotaryKnobState();
}

class _TactileRotaryKnobState extends State<TactileRotaryKnob> {
  double _dragStartX = 0.0;
  double _dragStartY = 0.0;
  Offset _lastDragLocalPos = Offset.zero;
  double _dragStartVal = 0.0;
  double _dragStartModDepth = 0.0;
  bool _hasPointerOrigin = false;
  bool _ctrlClickPending = false;
  bool _isHovered = false;
  bool _isDragging = false;
  bool _isModDepthDragging = false;
  double? _liveDragValue;
  double? _liveModDepth;
  Timer? _wheelCommitTimer;
  double? _pendingWheelValue;
  double? _pendingWheelModDepth;
  double? _preEditValue;
  bool _isEditing = false;
  bool _hadFocus = false;
  Duration? _lastPointerDownTimestamp;
  Offset _lastPointerDownPosition = Offset.zero;

  KnobDragMode get _effectiveDragMode =>
      widget.dragMode ?? TactileRotaryKnob.activeDefaultDragMode;
  bool get _effectiveDoubleClickReset =>
      widget.doubleClickResetToDefault ??
      TactileRotaryKnob.activeDefaultDoubleClickReset;

  late final TextEditingController _textController;
  late final FocusNode _focusNode;

  @override
  void initState() {
    super.initState();
    _textController = TextEditingController();
    _focusNode = FocusNode(onKeyEvent: _handleEditKeyEvent)
      ..addListener(_handleFocusChanged);
  }

  @override
  void didUpdateWidget(TactileRotaryKnob oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.value != widget.value &&
        !_isDragging &&
        _pendingWheelValue == null) {
      _liveDragValue = null;
    }
    if (oldWidget.modDepth != widget.modDepth &&
        !_isModDepthDragging &&
        _pendingWheelModDepth == null) {
      _liveModDepth = null;
    }
  }

  @override
  void dispose() {
    _wheelCommitTimer?.cancel();
    _wheelCommitTimer = null;
    _focusNode.removeListener(_handleFocusChanged);
    _focusNode.dispose();
    _textController.dispose();
    super.dispose();
  }

  void _flushWheelCommit() {
    _wheelCommitTimer?.cancel();
    _wheelCommitTimer = null;
    final pendingVal = _pendingWheelValue;
    final pendingMod = _pendingWheelModDepth;
    _pendingWheelValue = null;
    _pendingWheelModDepth = null;
    if (pendingMod != null) {
      if (mounted) {
        setState(() => _liveModDepth = null);
      }
      widget.onModDepthChangeEnd?.call(pendingMod);
    }
    if (pendingVal != null) {
      if (mounted) {
        setState(() => _liveDragValue = null);
      }
      widget.onChangeEnd?.call(pendingVal);
    }
  }

  void _handlePointerSignal(PointerSignalEvent event) {
    if (event is! PointerScrollEvent || _isEditing) {
      return;
    }
    if (shouldYieldPointerScrollToHorizontalShelf(context, event)) {
      return;
    }
    GestureBinding.instance.pointerSignalResolver.register(event, (
      PointerSignalEvent resolved,
    ) {
      if (!mounted || resolved is! PointerScrollEvent) {
        return;
      }
      final rawDelta =
          resolved.scrollDelta.dy != 0.0
              ? resolved.scrollDelta.dy
              : resolved.scrollDelta.dx;
      if (rawDelta.abs() < 1e-6) {
        return;
      }
      final isShift = HardwareKeyboard.instance.isShiftPressed;
      final isAlt = HardwareKeyboard.instance.isAltPressed;
      final sweepPx =
          isShift
              ? TactileRotaryKnob.fineWheelSweepPixels
              : TactileRotaryKnob.normalWheelSweepPixels;
      final normStep = -rawDelta / sweepPx;

      if (isAlt &&
          (widget.onModDepthChanged != null ||
              widget.onModulationDepthChanged != null)) {
        final baseDepth = _liveModDepth ?? widget.modDepth;
        final nextDepth = (baseDepth + normStep).clamp(-1.0, 1.0);
        setState(() => _liveModDepth = nextDepth);
        _pendingWheelModDepth = nextDepth;
        widget.onModDepthChanged?.call(nextDepth);
        widget.onModulationDepthChanged?.call(nextDepth);
        _emitHoverInfo(_liveDragValue ?? widget.value);
        _wheelCommitTimer?.cancel();
        _wheelCommitTimer = Timer(
          TactileRotaryKnob._wheelCommitDebounce,
          _flushWheelCommit,
        );
        return;
      }

      final baseVal = _liveDragValue ?? widget.value;
      final baseNorm = TactileRotaryKnob.valueToNormalized(
        baseVal,
        widget.min,
        widget.max,
        isLogarithmic: widget.isLogarithmic,
      );
      final nextVal = TactileRotaryKnob.normalizedToValue(
        (baseNorm + normStep).clamp(0.0, 1.0),
        widget.min,
        widget.max,
        isLogarithmic: widget.isLogarithmic,
      );
      setState(() => _liveDragValue = nextVal);
      _pendingWheelValue = nextVal;
      widget.onChanged(nextVal);
      _notifyMidiTarget(nextVal);
      _emitHoverInfo(nextVal);
      _wheelCommitTimer?.cancel();
      _wheelCommitTimer = Timer(
        TactileRotaryKnob._wheelCommitDebounce,
        _flushWheelCommit,
      );
    });
  }

  void _refreshKnobState([VoidCallback? fn]) => setState(fn ?? () {});

  void _handlePointerDown(PointerDownEvent event) {
    _flushWheelCommit();
    if (event.buttons != 0 && (event.buttons & kPrimaryMouseButton) == 0) {
      _ctrlClickPending = false;
      _hasPointerOrigin = false;
      return;
    }
    if (HardwareKeyboard.instance.isControlPressed) {
      _ctrlClickPending = true;
      _dragStartX = event.localPosition.dx;
      _dragStartY = event.localPosition.dy;
      _hasPointerOrigin = true;
      _lastPointerDownTimestamp = null;
      return;
    }
    _ctrlClickPending = false;
    _dragStartX = event.localPosition.dx;
    _dragStartY = event.localPosition.dy;
    _lastDragLocalPos = event.localPosition;
    _dragStartVal = widget.value;
    _dragStartModDepth = _liveModDepth ?? widget.modDepth;
    _hasPointerOrigin = true;
    _emitHoverInfo(widget.value);

    // Zero-latency double-click / double-tap reset without GestureArena tap delay
    final prevStamp = _lastPointerDownTimestamp;
    final posDelta = (event.localPosition - _lastPointerDownPosition).distance;
    _lastPointerDownPosition = event.localPosition;
    if (prevStamp != null) {
      final timeDelta = event.timeStamp - prevStamp;
      if (timeDelta >= Duration.zero &&
          timeDelta <= TonaZeroLatencyTap.doubleTapTimeout &&
          posDelta < 18.0) {
        _lastPointerDownTimestamp = null;
        _handleDoubleTap();
        return;
      }
    }
    _lastPointerDownTimestamp = event.timeStamp;
  }

  void _handlePointerUp(PointerUpEvent event) {
    final movedDist =
        (event.localPosition - Offset(_dragStartX, _dragStartY)).distance;
    if (_ctrlClickPending && movedDist <= 4.0) {
      _ctrlClickPending = false;
      _hasPointerOrigin = false;
      _isDragging = false;
      _liveDragValue = null;
      if (widget.onRequestExternalEdit != null) {
        widget.onRequestExternalEdit!();
      } else {
        _startDirectEntry();
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (mounted && _isEditing && !_focusNode.hasFocus) {
            _focusNode.requestFocus();
          }
        });
      }
      return;
    }
    _ctrlClickPending = false;
  }

  void _handleDragStart(DragStartDetails details) {
    if (_ctrlClickPending) {
      return;
    }
    _flushWheelCommit();
    if (!_hasPointerOrigin) {
      _dragStartX = details.localPosition.dx;
      _dragStartY = details.localPosition.dy;
      _lastDragLocalPos = details.localPosition;
      _dragStartVal = widget.value;
      _dragStartModDepth = _liveModDepth ?? widget.modDepth;
    }
    setState(() {
      _isDragging = true;
      _isModDepthDragging = false;
      _liveDragValue = widget.value;
    });
  }

  String get _resolvedMidiTargetId =>
      widget.midiLearnTarget?.id ??
      widget.midiTargetId ??
      '$_kKnobMidiTargetPrefix${widget.label.toLowerCase().replaceAll(' ', '_')}';

  void _notifyMidiTarget(double val) {
    (widget.learnManager ?? MidiLearnManager.instance).sendFeedbackForTarget(
      _resolvedMidiTargetId,
      val,
    );
  }

  void _handleDragUpdate(DragUpdateDetails details) {
    if (_ctrlClickPending) {
      final dist =
          (details.localPosition - Offset(_dragStartX, _dragStartY)).distance;
      if (dist <= 4.0) {
        return;
      }
      _ctrlClickPending = false;
      _isDragging = true;
      _liveDragValue = widget.value;
    }
    final isShiftPressed = HardwareKeyboard.instance.isShiftPressed;
    final isAltPressed = HardwareKeyboard.instance.isAltPressed;
    final deltaY = _dragStartY - details.localPosition.dy;
    final deltaX = details.localPosition.dx - _dragStartX;

    if (isAltPressed &&
        (widget.onModDepthChanged != null ||
            widget.onModulationDepthChanged != null)) {
      final modSweep =
          isShiftPressed
              ? TactileRotaryKnob.fineSweepPixels
              : TactileRotaryKnob.normalSweepPixels;
      final newDepth = (_dragStartModDepth + (deltaY / modSweep)).clamp(
        -1.0,
        1.0,
      );
      setState(() {
        _isModDepthDragging = true;
        _liveModDepth = newDepth;
      });
      widget.onModDepthChanged?.call(newDepth);
      widget.onModulationDepthChanged?.call(newDepth);
      final targetId =
          widget.midiLearnTarget?.id ??
          widget.midiTargetId ??
          'knob:${widget.label.toLowerCase().replaceAll(' ', '_')}';
      (widget.learnManager ?? MidiLearnManager.instance).sendFeedbackForTarget(
        '$targetId.mod_depth',
        ((newDepth + 1.0) * 0.5).clamp(0.0, 1.0),
      );
      _emitHoverInfo(widget.value);
      return;
    }

    final sweepPixels =
        isShiftPressed
            ? TactileRotaryKnob.fineSweepPixels
            : TactileRotaryKnob.normalSweepPixels;
    final range = widget.max - widget.min;
    final startNorm = TactileRotaryKnob.valueToNormalized(
      _dragStartVal,
      widget.min,
      widget.max,
      isLogarithmic: widget.isLogarithmic,
    );
    double newVal;
    switch (_effectiveDragMode) {
      case KnobDragMode.verticalLinear:
        final nextNorm = (startNorm + deltaY / sweepPixels).clamp(0.0, 1.0);
        newVal =
            widget.isLogarithmic
                ? TactileRotaryKnob.normalizedToValue(
                  nextNorm,
                  widget.min,
                  widget.max,
                  isLogarithmic: true,
                )
                : (_dragStartVal + (deltaY / sweepPixels) * range).clamp(
                  widget.min,
                  widget.max,
                );
      case KnobDragMode.horizontalLinear:
        final combinedDelta = deltaX + deltaY;
        final nextNorm = (startNorm + combinedDelta / sweepPixels).clamp(
          0.0,
          1.0,
        );
        newVal =
            widget.isLogarithmic
                ? TactileRotaryKnob.normalizedToValue(
                  nextNorm,
                  widget.min,
                  widget.max,
                  isLogarithmic: true,
                )
                : (_dragStartVal + (combinedDelta / sweepPixels) * range).clamp(
                  widget.min,
                  widget.max,
                );
      case KnobDragMode.circular:
        final center = Offset(widget.size / 2.0, widget.size / 2.0);
        final prevVec = _lastDragLocalPos - center;
        final curVec = details.localPosition - center;
        _lastDragLocalPos = details.localPosition;
        final prevAngle = math.atan2(prevVec.dy, prevVec.dx);
        final curAngle = math.atan2(curVec.dy, curVec.dx);
        double dAngle = curAngle - prevAngle;
        while (dAngle > math.pi) {
          dAngle -= 2.0 * math.pi;
        }
        while (dAngle < -math.pi) {
          dAngle += 2.0 * math.pi;
        }
        final fullArcRadians = isShiftPressed ? 15.0 * math.pi : 1.5 * math.pi;
        final baseVal = _liveDragValue ?? _dragStartVal;
        if (widget.isLogarithmic) {
          final baseNorm = TactileRotaryKnob.valueToNormalized(
            baseVal,
            widget.min,
            widget.max,
            isLogarithmic: true,
          );
          newVal = TactileRotaryKnob.normalizedToValue(
            (baseNorm + dAngle / fullArcRadians).clamp(0.0, 1.0),
            widget.min,
            widget.max,
            isLogarithmic: true,
          );
        } else {
          newVal = (baseVal + (dAngle / fullArcRadians) * range).clamp(
            widget.min,
            widget.max,
          );
        }
    }
    setState(() {
      _liveDragValue = newVal;
    });
    widget.onChanged(newVal);
    _notifyMidiTarget(newVal);
    _emitHoverInfo(newVal);
  }

  void _handleDragEnd(DragEndDetails _) {
    if (_ctrlClickPending || !_isDragging) {
      _hasPointerOrigin = false;
      return;
    }
    _hasPointerOrigin = false;
    if (_isModDepthDragging) {
      final committedMod = _liveModDepth ?? widget.modDepth;
      setState(() {
        _isDragging = false;
        _isModDepthDragging = false;
        _liveDragValue = null;
        _liveModDepth = null;
      });
      widget.onModDepthChangeEnd?.call(committedMod);
      return;
    }
    final committed = _liveDragValue ?? widget.value;
    setState(() {
      _isDragging = false;
      _liveDragValue = null;
    });
    widget.onChangeEnd?.call(committed);
  }

  void _handleDragCancel() {
    final restoreVal = _dragStartVal;
    final restoreMod = _dragStartModDepth;
    _hasPointerOrigin = false;
    final wasDragging = _isDragging;
    final wasModDragging = _isModDepthDragging;
    setState(() {
      _isDragging = false;
      _isModDepthDragging = false;
      _liveDragValue = null;
      _liveModDepth = null;
    });
    if (wasModDragging) {
      widget.onModDepthChanged?.call(restoreMod);
      widget.onModulationDepthChanged?.call(restoreMod);
    } else if (wasDragging) {
      widget.onChanged(restoreVal);
    }
  }

  void _handleDoubleTap() {
    _flushWheelCommit();
    _hasPointerOrigin = false;
    if (!_effectiveDoubleClickReset) {
      return;
    }
    setState(() {
      _isDragging = false;
      _isModDepthDragging = false;
      _liveDragValue = null;
      _liveModDepth = null;
    });
    if (HardwareKeyboard.instance.isAltPressed &&
        (widget.onModDepthChanged != null ||
            widget.onModulationDepthChanged != null)) {
      widget.onModDepthChanged?.call(0.0);
      widget.onModulationDepthChanged?.call(0.0);
      widget.onModDepthChangeEnd?.call(0.0);
      final targetId =
          widget.midiLearnTarget?.id ??
          widget.midiTargetId ??
          'knob:${widget.label.toLowerCase().replaceAll(' ', '_')}';
      (widget.learnManager ?? MidiLearnManager.instance).sendFeedbackForTarget(
        '$targetId.mod_depth',
        0.5,
      );
      _emitHoverInfo(widget.value);
      return;
    }
    widget.onChanged(widget.defaultValue);
    widget.onChangeEnd?.call(widget.defaultValue);
    _notifyMidiTarget(widget.defaultValue);
    _emitHoverInfo(widget.defaultValue);
  }

  @override
  Widget build(BuildContext context) {
    final themeListener =
        StudioThemeScope.maybeOf(context)?.themeManager ??
        Listenable.merge(const <Listenable?>[]);
    return ListenableBuilder(
      listenable: themeListener,
      builder: (BuildContext context, _) {
        final studioTheme = _resolveTactileKnobTheme(context);
        final isLightTheme =
            studioTheme != null &&
            (studioTheme.mode == StudioThemeMode.abletonLight ||
                studioTheme.background.computeLuminance() > 0.45);
        final effectiveAccent =
            (isLightTheme && widget.accentColor.computeLuminance() > 0.22)
                ? Color.lerp(widget.accentColor, const Color(0xFF0F172A), 0.58)!
                : widget.accentColor;
        final effectiveDisplay = _formatReadout(_liveDragValue ?? widget.value);
        final remoteTouch = widget.remoteTouch;
        final rawRemoteColor = remoteTouch?.peerColor;
        final remoteColor =
            (isLightTheme &&
                    rawRemoteColor != null &&
                    rawRemoteColor.computeLuminance() > 0.35)
                ? Color.lerp(rawRemoteColor, const Color(0xFF0F172A), 0.45)!
                : rawRemoteColor;
        final displayValueForPainter = _liveDragValue ?? widget.value;
        final normalized = TactileRotaryKnob.valueToNormalized(
          displayValueForPainter,
          widget.min,
          widget.max,
          isLogarithmic: widget.isLogarithmic,
        );

        final resolvedKnobKey =
            widget.gestureKey ??
            ((widget.key == Key('knob_${widget.label}'))
                ? null
                : Key('knob_${widget.label}'));

        final effectiveMidiTarget =
            widget.midiLearnTarget ??
            MidiLearnTarget(
              id: _resolvedMidiTargetId,
              label: widget.label,
              category: _kKnobMidiCategory,
              minValue: widget.min,
              maxValue: widget.max,
              defaultValue: widget.defaultValue,
              currentValueGetter: () => widget.value,
              normalizedToValueMapper:
                  widget.isLogarithmic
                      ? (double n) => TactileRotaryKnob.normalizedToValue(
                        n,
                        widget.min,
                        widget.max,
                        isLogarithmic: true,
                      )
                      : null,
              valueToNormalizedMapper:
                  widget.isLogarithmic
                      ? (double v) => TactileRotaryKnob.valueToNormalized(
                        v,
                        widget.min,
                        widget.max,
                        isLogarithmic: true,
                      )
                      : null,
              onValueChanged: (double v) {
                widget.onChanged(v);
                widget.onChangeEnd?.call(v);
              },
            );

        final knobWidget = MouseRegion(
          cursor: SystemMouseCursors.resizeUpDown,
          onEnter: (_) {
            setState(() => _isHovered = true);
            _emitHoverInfo(displayValueForPainter);
          },
          onExit: (_) {
            _flushWheelCommit();
            setState(() => _isHovered = false);
          },
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Listener(
                onPointerDown: _handlePointerDown,
                onPointerUp: _handlePointerUp,
                onPointerCancel: (_) => _ctrlClickPending = false,
                onPointerSignal: _handlePointerSignal,
                child: GestureDetector(
                  key: resolvedKnobKey,
                  behavior: HitTestBehavior.opaque,
                  onSecondaryTapUp: (_) {
                    final mgr =
                        widget.learnManager ?? MidiLearnManager.instance;
                    if (!mgr.isLearnModeActive) {
                      _flushWheelCommit();
                      if (widget.onRequestExternalEdit != null) {
                        widget.onRequestExternalEdit!();
                      } else {
                        _startDirectEntry();
                      }
                    }
                  },
                  onVerticalDragStart:
                      _effectiveDragMode == KnobDragMode.verticalLinear
                          ? _handleDragStart
                          : null,
                  onVerticalDragUpdate:
                      _effectiveDragMode == KnobDragMode.verticalLinear
                          ? _handleDragUpdate
                          : null,
                  onVerticalDragEnd:
                      _effectiveDragMode == KnobDragMode.verticalLinear
                          ? _handleDragEnd
                          : null,
                  onVerticalDragCancel:
                      _effectiveDragMode == KnobDragMode.verticalLinear
                          ? _handleDragCancel
                          : null,
                  onPanStart:
                      _effectiveDragMode != KnobDragMode.verticalLinear
                          ? _handleDragStart
                          : null,
                  onPanUpdate:
                      _effectiveDragMode != KnobDragMode.verticalLinear
                          ? _handleDragUpdate
                          : null,
                  onPanEnd:
                      _effectiveDragMode != KnobDragMode.verticalLinear
                          ? _handleDragEnd
                          : null,
                  onPanCancel:
                      _effectiveDragMode != KnobDragMode.verticalLinear
                          ? _handleDragCancel
                          : null,
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      SizedBox(
                        width: widget.size,
                        height: widget.size,
                        child: Stack(
                          alignment: Alignment.center,
                          children: <Widget>[
                            CustomPaint(
                              size: Size(widget.size, widget.size),
                              painter: _KnobVectorPainter(
                                normalizedValue: normalized,
                                accentColor: effectiveAccent,
                                modDepth: _liveModDepth ?? widget.modDepth,
                                modTelemetry: widget.modTelemetryValue,
                                isHovered: _isHovered,
                                isBipolar: widget.isBipolar,
                                isLightTheme: isLightTheme,
                                remoteTouchColor: remoteColor,
                                trackColor:
                                    isLightTheme
                                        ? (studioTheme.faderTrack
                                                    .computeLuminance() <=
                                                0.45
                                            ? studioTheme.interactiveSurface
                                            : studioTheme.faderTrack)
                                        : const Color(0xFF202632),
                                bodyColor:
                                    isLightTheme
                                        ? (studioTheme.knobBody
                                                    .computeLuminance() <=
                                                0.45
                                            ? studioTheme.card
                                            : studioTheme.knobBody)
                                        : (_isHovered
                                            ? const Color(0xFF1E2430)
                                            : const Color(0xFF151922)),
                                borderColor:
                                    isLightTheme
                                        ? studioTheme.divider
                                        : const Color(0xFF2E384D),
                                needleColor:
                                    isLightTheme
                                        ? studioTheme.primaryText
                                        : (_isHovered
                                            ? Colors.white
                                            : AppConstants.primaryText),
                              ),
                            ),
                            if (remoteTouch != null && remoteColor != null)
                              Positioned(
                                top: 0,
                                right: 0,
                                child: GestureDetector(
                                  behavior: HitTestBehavior.opaque,
                                  onDoubleTap: _handleDoubleTap,
                                  child: Container(
                                    key: Key(
                                      'knob_peer_touch_badge_${widget.label}',
                                    ),
                                    height: 18.0,
                                    padding: const EdgeInsets.symmetric(
                                      horizontal: 5.0,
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
                                        remoteTouch.displayName
                                            .split(' ')
                                            .first,
                                        style: TextStyle(
                                          fontFamily:
                                              AppConstants.monoFontFamily,
                                          fontSize: 10.0,
                                          height: 1.0,
                                          fontWeight: FontWeight.bold,
                                          color: remoteColor,
                                          fontFeatures: const <FontFeature>[
                                            FontFeature.tabularFigures(),
                                          ],
                                        ),
                                      ),
                                    ),
                                  ),
                                ),
                              ),
                          ],
                        ),
                      ),
                      if (widget.showLabelAndValue || _isEditing) ...<Widget>[
                        const SizedBox(height: 2),
                        Container(
                          key: Key('tactile_knob_label_badge_${widget.label}'),
                          height: 14.0,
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
                              widget.label,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                fontWeight: FontWeight.w600,
                                color:
                                    isLightTheme
                                        ? (_isHovered
                                            ? studioTheme.primaryText
                                            : studioTheme.secondaryText)
                                        : (_isHovered
                                            ? AppConstants.primaryText
                                            : AppConstants.secondaryText),
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                              ),
                            ),
                          ),
                        ),
                      ],
                    ],
                  ),
                ),
              ),
              if (widget.showLabelAndValue || _isEditing) ...<Widget>[
                const SizedBox(height: 2),
                _buildValueReadout(effectiveDisplay),
              ] else
                const SizedBox(height: 36.0),
            ],
          ),
        );

        void stepNormalized(double deltaNorm) {
          final nextNorm = (normalized + deltaNorm).clamp(0.0, 1.0);
          final nextVal = TactileRotaryKnob.normalizedToValue(
            nextNorm,
            widget.min,
            widget.max,
            isLogarithmic: widget.isLogarithmic,
          );
          widget.onChanged(nextVal);
          widget.onChangeEnd?.call(nextVal);
          _notifyMidiTarget(nextVal);
          _emitHoverInfo(nextVal);
        }

        final incVal = TactileRotaryKnob.normalizedToValue(
          (normalized + _kKnobSemanticsStepNorm).clamp(0.0, 1.0),
          widget.min,
          widget.max,
          isLogarithmic: widget.isLogarithmic,
        );
        final decVal = TactileRotaryKnob.normalizedToValue(
          (normalized - _kKnobSemanticsStepNorm).clamp(0.0, 1.0),
          widget.min,
          widget.max,
          isLogarithmic: widget.isLogarithmic,
        );

        String fmtVal(double v) =>
            widget.unit.isNotEmpty
                ? '${v.toStringAsFixed(2)} ${widget.unit}'
                : v.toStringAsFixed(2);

        final content = RepaintBoundary(
          child: MidiLearnTargetWidget(
            target: effectiveMidiTarget,
            learnManager: widget.learnManager,
            child: knobWidget,
          ),
        );
        if (_isEditing) {
          return content;
        }
        return Semantics(
          slider: true,
          label: widget.label,
          value: effectiveDisplay,
          increasedValue: fmtVal(incVal),
          decreasedValue: fmtVal(decVal),
          onIncrease: () => stepNormalized(_kKnobSemanticsStepNorm),
          onDecrease: () => stepNormalized(-_kKnobSemanticsStepNorm),
          child: content,
        );
      },
    );
  }
}
