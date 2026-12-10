part of 'tactile_rotary_knob.dart';

extension _TactileRotaryKnobEntryExt on _TactileRotaryKnobState {
  KeyEventResult _handleEditKeyEvent(FocusNode node, KeyEvent event) {
    if (event is KeyDownEvent &&
        event.logicalKey == LogicalKeyboardKey.escape) {
      _cancelDirectEntry();
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  void _handleFocusChanged() {
    if (_focusNode.hasFocus) {
      _hadFocus = true;
    } else if (_hadFocus && _isEditing) {
      _hadFocus = false;
      _submitDirectInput(_textController.text);
    }
  }

  void _startDirectEntry() {
    final baseline = _liveDragValue ?? widget.value;
    _preEditValue = baseline;
    _hadFocus = false;
    _refreshKnobState(() {
      _isEditing = true;
      final currentDisplay = _formatReadout(baseline);
      _textController.text = currentDisplay;
      _textController.selection = TextSelection(
        baseOffset: 0,
        extentOffset: currentDisplay.length,
      );
    });
    _focusNode.requestFocus();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && _isEditing && !_focusNode.hasFocus) {
        _focusNode.requestFocus();
      }
    });
  }

  void _submitDirectInput(String text) {
    if (!_isEditing) {
      return;
    }
    _isEditing = false;
    _hadFocus = false;
    _preEditValue = null;
    try {
      final parsed = TactileRotaryKnob.parseUnitValueInput(
        text,
        min: widget.min,
        max: widget.max,
        targetUnit: widget.unit,
        bpm: widget.bpm,
      );
      widget.onChanged(parsed);
      widget.onChangeEnd?.call(parsed);
      _notifyMidiTarget(parsed);
      _emitHoverInfo(parsed);
    } on FormatException catch (e) {
      debugPrint('TactileRotaryKnob parseUnitValueInput failed: $e');
    } finally {
      if (mounted) {
        _refreshKnobState();
      }
    }
  }

  void _cancelDirectEntry() {
    if (!_isEditing) {
      return;
    }
    final restored = _preEditValue ?? widget.value;
    _isEditing = false;
    _hadFocus = false;
    _preEditValue = null;
    _liveDragValue = null;
    _emitHoverInfo(restored);
    if (mounted) {
      _refreshKnobState();
    }
  }

  String _formatReadout(double val) {
    final matchesWidgetValue = (val - widget.value).abs() < 1e-6;
    if (matchesWidgetValue && widget.formattedValue != null) {
      return widget.formattedValue!;
    }
    if (matchesWidgetValue && widget.displayValue != null) {
      return widget.displayValue!;
    }
    final parsedUnit = TonaUnit.parse(widget.unit);
    if (parsedUnit == TonaUnit.hz) {
      if (val >= TonaUnit.hzToKhzThreshold &&
          (widget.formattedValue?.contains(TonaUnit.khz.symbol) ?? false)) {
        return '${(val * TonaUnit.hzToKhzScale).toStringAsFixed(val >= 10000.0 ? 1 : 2)} ${TonaUnit.khz.symbol}';
      }
      return '${val.toStringAsFixed(0)} ${TonaUnit.hz.symbol}';
    }
    if (parsedUnit == TonaUnit.db) {
      return TonaUnit.db.formatValue(val);
    }
    if (parsedUnit == TonaUnit.semitones &&
        val.abs() > 1e-4 &&
        val.abs() < 1.0) {
      final cents = (val * TonaUnit.semitoneToCentsScale).round();
      return '${cents > 0 ? '+' : ''}$cents ct';
    }
    if (parsedUnit != TonaUnit.normalized) {
      return '${val.toStringAsFixed(val.truncateToDouble() == val ? 0 : 2)} ${widget.unit}';
    }
    return val.toStringAsFixed(2);
  }

  void _emitHoverInfo(double val) {
    final text =
        '${widget.label}: ${_formatReadout(val)} (Shift: Fine 10x | Alt: Mod Depth | Double-tap: Reset)';
    widget.onHoverInfo?.call(text);
    widget.onHoverInfoChanged?.call(text);
  }

  Widget _buildValueReadout(String effectiveDisplay) {
    final readoutKey = Key('knob_value_readout_${widget.label}');
    final studioTheme = _resolveTactileKnobTheme(context);
    final isLightTheme =
        studioTheme != null &&
        (studioTheme.mode == StudioThemeMode.abletonLight ||
            studioTheme.background.computeLuminance() > 0.45);
    final textAccent =
        (isLightTheme && widget.accentColor.computeLuminance() > 0.22)
            ? Color.lerp(widget.accentColor, const Color(0xFF0F172A), 0.58)!
            : widget.accentColor;

    if (_isEditing) {
      return StudioTextInputRegion(
        child: SizedBox(
          width: math.max(widget.size + 12.0, 58.0),
          height: 18.0,
          child: Focus(
            onKeyEvent: (FocusNode node, KeyEvent event) {
              if (event is KeyDownEvent &&
                  event.logicalKey == LogicalKeyboardKey.escape) {
                _cancelDirectEntry();
                return KeyEventResult.handled;
              }
              return KeyEventResult.ignored;
            },
            child: TextField(
              key: readoutKey,
              controller: _textController,
              focusNode: _focusNode,
              selectionControls: EmptyTextSelectionControls(),
              autofocus: true,
              textAlign: TextAlign.center,
              style: TextStyle(
                fontSize: 10.0,
                height: 1.0,
                color: textAccent,
                fontFamily: AppConstants.monoFontFamily,
                fontWeight: FontWeight.w600,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
              cursorColor: textAccent,
              decoration: InputDecoration(
                isDense: true,
                contentPadding: const EdgeInsets.symmetric(
                  horizontal: 2,
                  vertical: 1,
                ),
                filled: true,
                fillColor:
                    isLightTheme ? studioTheme.card : const Color(0xFF1E2430),
                border: OutlineInputBorder(
                  borderRadius: BorderRadius.circular(5.0),
                  borderSide: BorderSide(color: textAccent, width: 0.8),
                ),
                enabledBorder: OutlineInputBorder(
                  borderRadius: BorderRadius.circular(5.0),
                  borderSide: BorderSide(
                    color: textAccent.withValues(alpha: 0.7),
                    width: 0.8,
                  ),
                ),
                focusedBorder: OutlineInputBorder(
                  borderRadius: BorderRadius.circular(5.0),
                  borderSide: BorderSide(color: textAccent, width: 0.8),
                ),
              ),
              textInputAction: TextInputAction.done,
              onSubmitted: _submitDirectInput,
            ),
          ),
        ),
      );
    }

    return TonaZeroLatencyTap(
      gestureKey: readoutKey,
      behavior: HitTestBehavior.opaque,
      onTap: _startDirectEntry,
      onDoubleTap: _handleDoubleTap,
      child: MouseRegion(
        cursor: SystemMouseCursors.click,
        child: Container(
          key: Key('tactile_knob_value_badge_${widget.label}'),
          height: 18.0,
          padding: const EdgeInsets.symmetric(horizontal: 5.0),
          decoration: BoxDecoration(
            color: textAccent.withValues(alpha: _isHovered ? 0.18 : 0.10),
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(
              color: textAccent.withValues(alpha: _isHovered ? 0.65 : 0.40),
              width: 0.8,
            ),
          ),
          child: Center(
            widthFactor: 1.0,
            child: Text(
              effectiveDisplay,
              style: TextStyle(
                fontSize: 10.0,
                height: 1.0,
                color: textAccent,
                fontFamily: AppConstants.monoFontFamily,
                fontWeight: FontWeight.w500,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class KnobVectorPainter extends CustomPainter {
  KnobVectorPainter({
    required this.normalizedValue,
    required this.accentColor,
    required this.modDepth,
    required this.modTelemetry,
    required this.isHovered,
    required this.isBipolar,
    this.isLightTheme = false,
    this.remoteTouchColor,
    this.trackColor = const Color(0xFF202632),
    this.bodyColor = const Color(0xFF151922),
    this.borderColor = const Color(0xFF2E384D),
    this.needleColor = AppConstants.primaryText,
  });

  final double normalizedValue;
  final Color accentColor;
  final double modDepth;
  final double modTelemetry;
  final bool isHovered;
  final bool isBipolar;
  final bool isLightTheme;
  final Color? remoteTouchColor;
  final Color trackColor;
  final Color bodyColor;
  final Color borderColor;
  final Color needleColor;

  Color get effectiveAccentColor =>
      (isLightTheme && accentColor.computeLuminance() > 0.35)
          ? Color.lerp(accentColor, const Color(0xFF0F172A), 0.38)!
          : accentColor;

  Color? get effectiveRemoteTouchColor =>
      remoteTouchColor == null
          ? null
          : ((isLightTheme && remoteTouchColor!.computeLuminance() > 0.35)
              ? Color.lerp(remoteTouchColor!, const Color(0xFF0F172A), 0.38)!
              : remoteTouchColor);

  Color get effectiveTrackColor =>
      (isLightTheme && trackColor.computeLuminance() < 0.25)
          ? const Color(0xFFE2E8F0)
          : trackColor;

  Color get effectiveBodyColor =>
      (isLightTheme && bodyColor.computeLuminance() < 0.25)
          ? Colors.white
          : bodyColor;

  Color get effectiveBorderColor =>
      (isLightTheme && borderColor.computeLuminance() < 0.30)
          ? const Color(0xFFCBD5E1)
          : borderColor;

  Color get effectiveNeedleColor =>
      (isLightTheme && needleColor.computeLuminance() > 0.50)
          ? const Color(0xFF0F172A)
          : needleColor;

  static const double _startAngle = 0.75 * math.pi; // 135 deg
  static const double _sweepAngle = 1.50 * math.pi; // 270 deg

  @override
  void paint(Canvas canvas, Size size) {
    final resolvedAccent = effectiveAccentColor;
    final resolvedRemoteTouch = effectiveRemoteTouchColor;
    final center = Offset(size.width / 2, size.height / 2);
    final radius = size.width / 2 - 4.0;

    // 1. Remote peer touch halo
    if (resolvedRemoteTouch != null) {
      final haloPaint =
          Paint()
            ..color = resolvedRemoteTouch.withValues(alpha: 0.35)
            ..style = PaintingStyle.stroke
            ..strokeWidth = 4.0;
      canvas.drawCircle(center, radius + 2.0, haloPaint);
    }

    // 2. Background track arc
    final trackPaint =
        Paint()
          ..color = effectiveTrackColor
          ..style = PaintingStyle.stroke
          ..strokeWidth = 3.5
          ..strokeCap = StrokeCap.round;

    canvas.drawArc(
      Rect.fromCircle(center: center, radius: radius),
      _startAngle,
      _sweepAngle,
      false,
      trackPaint,
    );

    // 3. Modulation Range Band (Bitwig Style)
    if (modDepth.abs() > 0.001) {
      final modStart = _startAngle + normalizedValue * _sweepAngle;
      final modSweep = modDepth * _sweepAngle;
      final modPaint =
          Paint()
            ..color = (isLightTheme
                    ? const Color(0xFF6D28D9)
                    : AppConstants.accentLavender)
                .withValues(alpha: 0.55)
            ..style = PaintingStyle.stroke
            ..strokeWidth = 4.5
            ..strokeCap = StrokeCap.round;

      canvas.drawArc(
        Rect.fromCircle(center: center, radius: radius),
        modStart,
        modSweep,
        false,
        modPaint,
      );
    }

    // 4. Value Arc (+ restrained backlit phosphor halo in dark studio themes)
    final arcRect = Rect.fromCircle(center: center, radius: radius);
    final arcStart = isBipolar ? (_startAngle + _sweepAngle / 2) : _startAngle;
    final arcSweep =
        isBipolar
            ? (normalizedValue - 0.5) * _sweepAngle
            : normalizedValue * _sweepAngle;
    if (!isLightTheme && arcSweep.abs() > 0.01) {
      final glowPaint =
          Paint()
            ..color = resolvedAccent.withValues(alpha: isHovered ? 0.30 : 0.16)
            ..style = PaintingStyle.stroke
            ..strokeWidth = isHovered ? 6.5 : 5.2
            ..strokeCap = StrokeCap.round
            ..maskFilter = MaskFilter.blur(
              BlurStyle.normal,
              isHovered ? 5.5 : 3.2,
            );
      canvas.drawArc(arcRect, arcStart, arcSweep, false, glowPaint);
    }

    final valuePaint =
        Paint()
          ..color =
              isHovered
                  ? resolvedAccent
                  : resolvedAccent.withValues(alpha: 0.90)
          ..style = PaintingStyle.stroke
          ..strokeWidth = 3.5
          ..strokeCap = StrokeCap.round;
    canvas.drawArc(arcRect, arcStart, arcSweep, false, valuePaint);

    if (modDepth.abs() > 0.001) {
      final modDotCenter = computeModTelemetryDotOffset(size);
      canvas.drawCircle(
        modDotCenter,
        2.5,
        Paint()
          ..color =
              isLightTheme ? const Color(0xFF0369A1) : AppConstants.accentCyan,
      );
    }

    // 5. Center Dial Body (subtle concave matte well shading in dark mode)
    final innerRadius = radius - 5.0;
    final bodyPaint = Paint()..style = PaintingStyle.fill;
    if (!isLightTheme && innerRadius > 2.0) {
      final rimColor =
          Color.lerp(effectiveBodyColor, Colors.white, 0.07) ??
          effectiveBodyColor;
      final wellColor =
          Color.lerp(effectiveBodyColor, Colors.black, 0.32) ??
          effectiveBodyColor;
      bodyPaint.shader = RadialGradient(
        center: const Alignment(-0.25, -0.25),
        radius: 1.05,
        colors: <Color>[wellColor, effectiveBodyColor, rimColor],
        stops: const <double>[0.0, 0.68, 1.0],
      ).createShader(Rect.fromCircle(center: center, radius: innerRadius));
    } else {
      bodyPaint.color = effectiveBodyColor;
    }
    canvas.drawCircle(center, innerRadius, bodyPaint);

    final borderPaint =
        Paint()
          ..color = effectiveBorderColor
          ..style = PaintingStyle.stroke
          ..strokeWidth = 0.8;
    canvas.drawCircle(center, innerRadius, borderPaint);

    // 6. Pointer Needle
    final currentAngle = _startAngle + normalizedValue * _sweepAngle;
    final needleStart =
        center +
        Offset(
          math.cos(currentAngle) * (innerRadius * 0.35),
          math.sin(currentAngle) * (innerRadius * 0.35),
        );
    final needleEnd =
        center +
        Offset(
          math.cos(currentAngle) * (innerRadius * 0.85),
          math.sin(currentAngle) * (innerRadius * 0.85),
        );

    final needlePaint =
        Paint()
          ..color = effectiveNeedleColor
          ..style = PaintingStyle.stroke
          ..strokeWidth = 2.0
          ..strokeCap = StrokeCap.round;
    canvas.drawLine(needleStart, needleEnd, needlePaint);
  }

  Offset computeModTelemetryDotOffset(Size size) =>
      TactileRotaryKnob.computeModTelemetryDotOffset(
        size: size,
        normalizedValue: normalizedValue,
        modDepth: modDepth,
        modTelemetry: modTelemetry,
      );

  @override
  bool shouldRepaint(covariant KnobVectorPainter oldDelegate) {
    return oldDelegate.normalizedValue != normalizedValue ||
        oldDelegate.accentColor != accentColor ||
        oldDelegate.modDepth != modDepth ||
        oldDelegate.modTelemetry != modTelemetry ||
        oldDelegate.isHovered != isHovered ||
        oldDelegate.isBipolar != isBipolar ||
        oldDelegate.isLightTheme != isLightTheme ||
        oldDelegate.remoteTouchColor != remoteTouchColor ||
        oldDelegate.trackColor != trackColor ||
        oldDelegate.bodyColor != bodyColor ||
        oldDelegate.borderColor != borderColor ||
        oldDelegate.needleColor != needleColor;
  }
}

typedef _KnobVectorPainter = KnobVectorPainter;
