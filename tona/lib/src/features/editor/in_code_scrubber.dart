import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../../core/constants/app_constants.dart';
import '../preferences/theme_manager.dart';

/// Supported numerical unit types in Tona.
enum TonaNumberUnit {
  hz('hz', 'Frequency (Hz)', 20.0, 20000.0, 1.0),
  khz('khz', 'Frequency (kHz)', 0.02, 20.0, 0.01),
  bpm('bpm', 'Tempo (BPM)', 20.0, 300.0, 0.5),
  db('db', 'Decibels (dB)', -60.0, 12.0, 0.1),
  ms('ms', 'Milliseconds (ms)', 0.1, 5000.0, 1.0),
  beats('beats', 'Rhythmic Beats', 0.125, 64.0, 0.25),
  bars('bars', 'Musical Bars', 1.0, 128.0, 1.0),
  semitones('st', 'Semitones (Pitch)', -48.0, 48.0, 1.0),
  cents('cents', 'Cents (Fine Pitch)', -100.0, 100.0, 1.0),
  normalized('', 'Normalized Scalar', 0.0, 1.0, 0.01);

  const TonaNumberUnit(
    this.suffix,
    this.description,
    this.minValue,
    this.maxValue,
    this.stepSize,
  );

  final String suffix;
  final String description;
  final double minValue;
  final double maxValue;
  final double stepSize;

  static const List<TonaNumberUnit> _orderedBySuffixLengthDesc =
      <TonaNumberUnit>[
        TonaNumberUnit.beats,
        TonaNumberUnit.cents,
        TonaNumberUnit.bars,
        TonaNumberUnit.khz,
        TonaNumberUnit.bpm,
        TonaNumberUnit.hz,
        TonaNumberUnit.db,
        TonaNumberUnit.ms,
        TonaNumberUnit.semitones,
      ];

  static bool _isAsciiDigit(int codeUnit) =>
      codeUnit >= 0x30 && codeUnit <= 0x39;

  /// Parses the unit suffix from a string token (e.g. "2.4khz" -> khz, "1420hz" -> hz).
  static TonaNumberUnit fromToken(String text) {
    final lower = text.toLowerCase().trim();
    for (final unit in _orderedBySuffixLengthDesc) {
      final sfx = unit.suffix;
      if (sfx.isEmpty) continue;
      final dotSfx = '.$sfx';
      if (lower.endsWith(dotSfx)) {
        final prevIdx = lower.length - dotSfx.length - 1;
        if (prevIdx >= 0 && _isAsciiDigit(lower.codeUnitAt(prevIdx))) {
          return unit;
        }
      } else if (lower.endsWith(sfx)) {
        final prevIdx = lower.length - sfx.length - 1;
        if (prevIdx >= 0 && _isAsciiDigit(lower.codeUnitAt(prevIdx))) {
          return unit;
        }
      }
    }
    return TonaNumberUnit.normalized;
  }
}

/// Token location metadata in the Tona AST.
@immutable
class InCodeTokenSpan {
  const InCodeTokenSpan({
    required this.lineIndex,
    required this.startChar,
    required this.endChar,
    required this.rawValue,
    required this.unit,
    required this.targetParamName,
    this.isMacro = false,
    this.isRemotePeerTouching = false,
    this.peerColor,
  });

  final int lineIndex;
  final int startChar;
  final int endChar;
  final double rawValue;
  final TonaNumberUnit unit;
  final String targetParamName;
  final bool isMacro;
  final bool isRemotePeerTouching;
  final Color? peerColor;

  /// Returns `true` when this token span renders an always-visible inline pill slider (`M20.2`).
  bool get showsInlinePillSlider =>
      isMacro || unit == TonaNumberUnit.normalized;
}

/// Interactive In-Code Numeric Parameter Scrubber pill allowing real-time drag tweaking.
class InCodeScrubberWidget extends StatefulWidget {
  const InCodeScrubberWidget({
    super.key,
    required this.tokenSpan,
    required this.onValueChanged,
    required this.onScrubEnd,
    this.onLiveValueChanged,
    this.defaultValue,
    this.isGuiHighlightActive = false,
    this.compact = false,
  });

  final InCodeTokenSpan tokenSpan;
  final ValueChanged<double> onValueChanged;
  final ValueChanged<double>? onLiveValueChanged;
  final double? defaultValue;
  final VoidCallback onScrubEnd;
  final bool isGuiHighlightActive;
  final bool compact;

  /// Computes the updated parameter value for a horizontal drag delta (`deltaX` in px).
  ///
  /// Uses logarithmic scaling across `[unit.minValue, unit.maxValue]` for frequency
  /// units (`hz`, `khz`) so low-frequency sub/filter cutoffs scrub smoothly without
  /// jumping into the kilohertz range on small drags.
  static double scrubValueForDelta({
    required double currentValue,
    required TonaNumberUnit unit,
    required double deltaX,
  }) {
    if ((unit == TonaNumberUnit.hz || unit == TonaNumberUnit.khz) &&
        unit.minValue > 0.0 &&
        unit.maxValue > unit.minValue) {
      final safeCur = currentValue.clamp(unit.minValue, unit.maxValue);
      final logSpan = math.log(unit.maxValue / unit.minValue);
      final normLog = (math.log(safeCur / unit.minValue) / logSpan).clamp(
        0.0,
        1.0,
      );
      final nextNorm = (normLog + deltaX / 300.0).clamp(0.0, 1.0);
      return (unit.minValue * math.exp(nextNorm * logSpan)).clamp(
        unit.minValue,
        unit.maxValue,
      );
    }
    final sensitivity = (unit.maxValue - unit.minValue) / 300.0;
    return (currentValue + deltaX * sensitivity).clamp(
      unit.minValue,
      unit.maxValue,
    );
  }

  @override
  State<InCodeScrubberWidget> createState() => _InCodeScrubberWidgetState();
}

class _InCodeScrubberWidgetState extends State<InCodeScrubberWidget> {
  late final double _initialRawValue;
  late double _currentValue;
  bool _isHorizontalDragging = false;
  bool _isVerticalDragging = false;

  bool get _isDragging => _isHorizontalDragging || _isVerticalDragging;

  @override
  void initState() {
    super.initState();
    _initialRawValue = widget.tokenSpan.rawValue;
    _currentValue = widget.tokenSpan.rawValue;
  }

  @override
  void didUpdateWidget(covariant InCodeScrubberWidget oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!_isDragging) {
      _currentValue = widget.tokenSpan.rawValue;
    }
  }

  StudioThemeData? _resolveScrubberTheme(StudioThemeScope? scoped) {
    if (scoped == null) return null;
    final mgrTheme = scoped.themeManager?.theme;
    if (mgrTheme != null &&
        (mgrTheme.mode == StudioThemeMode.abletonLight ||
            mgrTheme.background.computeLuminance() > 0.45 ||
            scoped.theme.background.computeLuminance() <= 0.45)) {
      return mgrTheme;
    }
    return scoped.theme;
  }

  @override
  Widget build(BuildContext context) {
    final scoped = StudioThemeScope.maybeOf(context);
    final themeManager = scoped?.themeManager;
    if (themeManager != null) {
      return ListenableBuilder(
        listenable: themeManager,
        builder: (BuildContext context, _) => _buildScrubberContent(scoped),
      );
    }
    return _buildScrubberContent(scoped);
  }

  Widget _buildScrubberContent(StudioThemeScope? scoped) {
    final unit = widget.tokenSpan.unit;
    final isHighlighted = widget.isGuiHighlightActive || _isDragging;
    final isPeerTouching = widget.tokenSpan.isRemotePeerTouching;
    final studioTheme = _resolveScrubberTheme(scoped);
    final scaffoldBg =
        Scaffold.maybeOf(context)?.widget.backgroundColor ??
        Theme.of(context).scaffoldBackgroundColor;
    final isLightMode =
        studioTheme != null
            ? (studioTheme.mode == StudioThemeMode.abletonLight ||
                studioTheme.background.computeLuminance() > 0.45)
            : scaffoldBg.computeLuminance() > 0.45;
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final effectivePeerColor =
        (isLightMode &&
                widget.tokenSpan.peerColor != null &&
                widget.tokenSpan.peerColor!.computeLuminance() > 0.35)
            ? Color.lerp(
              widget.tokenSpan.peerColor!,
              const Color(0xFF0F172A),
              0.42,
            )!
            : widget.tokenSpan.peerColor;

    return RepaintBoundary(
      child: MouseRegion(
        cursor: SystemMouseCursors.resizeLeftRight,
        child: GestureDetector(
          onHorizontalDragStart:
              (_) => setState(() => _isHorizontalDragging = true),
          onHorizontalDragUpdate: (DragUpdateDetails details) {
            final updated = InCodeScrubberWidget.scrubValueForDelta(
              currentValue: _currentValue,
              unit: unit,
              deltaX: details.delta.dx,
            );

            setState(() => _currentValue = updated);
            (widget.onLiveValueChanged ?? widget.onValueChanged)(updated);
          },
          onHorizontalDragEnd: (_) {
            if (!_isHorizontalDragging) return;
            setState(() => _isHorizontalDragging = false);
            if (widget.onLiveValueChanged != null) {
              widget.onValueChanged(_currentValue);
            }
            widget.onScrubEnd();
          },
          onHorizontalDragCancel: () {
            if (!_isHorizontalDragging) return;
            setState(() => _isHorizontalDragging = false);
            if (widget.onLiveValueChanged != null) {
              widget.onValueChanged(_currentValue);
            }
            widget.onScrubEnd();
          },
          onVerticalDragStart:
              (_) => setState(() => _isVerticalDragging = true),
          onVerticalDragUpdate: (DragUpdateDetails details) {
            final updated = InCodeScrubberWidget.scrubValueForDelta(
              currentValue: _currentValue,
              unit: unit,
              deltaX: -details.delta.dy,
            );

            setState(() => _currentValue = updated);
            (widget.onLiveValueChanged ?? widget.onValueChanged)(updated);
          },
          onVerticalDragEnd: (_) {
            if (!_isVerticalDragging) return;
            setState(() => _isVerticalDragging = false);
            if (widget.onLiveValueChanged != null) {
              widget.onValueChanged(_currentValue);
            }
            widget.onScrubEnd();
          },
          onVerticalDragCancel: () {
            if (!_isVerticalDragging) return;
            setState(() => _isVerticalDragging = false);
            if (widget.onLiveValueChanged != null) {
              widget.onValueChanged(_currentValue);
            }
            widget.onScrubEnd();
          },
          onDoubleTap: () {
            final resetVal = (widget.defaultValue ?? _initialRawValue).clamp(
              unit.minValue,
              unit.maxValue,
            );
            setState(() => _currentValue = resetVal);
            (widget.onLiveValueChanged ?? widget.onValueChanged)(resetVal);
            widget.onValueChanged(resetVal);
            widget.onScrubEnd();
          },
          child: AnimatedContainer(
            key: Key(
              'in_code_scrubber_${widget.tokenSpan.targetParamName}_${widget.tokenSpan.lineIndex}',
            ),
            duration: const Duration(milliseconds: 100),
            height: 22.0,
            padding: EdgeInsets.symmetric(
              horizontal: widget.compact ? 4.0 : 6.0,
            ),
            decoration: BoxDecoration(
              color:
                  isPeerTouching
                      ? (effectivePeerColor?.withValues(alpha: 0.25) ??
                          (isLightMode
                              ? const Color(0xFFE0F2FE)
                              : const Color(0xFF1E3A5F)))
                      : (studioTheme != null
                          ? (isHighlighted
                              ? studioTheme.card
                              : studioTheme.interactiveSurface)
                          : (isHighlighted
                              ? (isLightMode
                                  ? Colors.white
                                  : const Color(0xFF1E3A5F))
                              : (isLightMode
                                  ? const Color(0xFFF1F5F9)
                                  : const Color(0xFF141A28)))),
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(
                color:
                    isPeerTouching
                        ? (effectivePeerColor ??
                            (isLightMode
                                ? const Color(0xFFB45309)
                                : AppConstants.accentAmber))
                        : (isHighlighted
                            ? activeCyan
                            : (studioTheme?.divider ??
                                (isLightMode
                                    ? const Color(0xFFCBD5E1)
                                    : const Color(0xFF263248)))),
                width: 0.8,
              ),
              boxShadow:
                  isHighlighted
                      ? <BoxShadow>[
                        BoxShadow(
                          color: activeCyan.withValues(alpha: 0.35),
                          blurRadius: 6,
                          spreadRadius: 1,
                        ),
                      ]
                      : null,
            ),
            child: Center(
              widthFactor: 1.0,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  if (widget.tokenSpan.targetParamName.trim().isNotEmpty)
                    Container(
                      key: Key(
                        'in_code_scrubber_label_badge_${widget.tokenSpan.targetParamName}_${widget.tokenSpan.lineIndex}',
                      ),
                      height: 16.0,
                      padding: EdgeInsets.symmetric(
                        horizontal: widget.compact ? 2.0 : 4.5,
                      ),
                      margin: EdgeInsets.only(
                        right: widget.compact ? 2.5 : 4.0,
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
                          widget.tokenSpan.targetParamName.trim(),
                          style: TextStyle(
                            fontSize: 10.0,
                            height: 1.0,
                            fontFamily: AppConstants.monoFontFamily,
                            fontWeight: FontWeight.w600,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color:
                                studioTheme?.secondaryText ??
                                (isLightMode
                                    ? const Color(0xFF475569)
                                    : AppConstants.secondaryText),
                          ),
                        ),
                      ),
                    ),
                  if (widget.tokenSpan.showsInlinePillSlider)
                    _buildInlinePillSlider(
                      unit: unit,
                      studioTheme: studioTheme,
                      isLightMode: isLightMode,
                      isHighlighted: isHighlighted,
                      isPeerTouching: isPeerTouching,
                      activeCyan: activeCyan,
                      effectivePeerColor: effectivePeerColor,
                    ),
                  Container(
                    key: Key(
                      'in_code_scrubber_value_badge_${widget.tokenSpan.targetParamName}_${widget.tokenSpan.lineIndex}',
                    ),
                    constraints:
                        widget.tokenSpan.showsInlinePillSlider
                            ? const BoxConstraints(minWidth: 34.0)
                            : null,
                    height: 16.0,
                    padding: EdgeInsets.symmetric(
                      horizontal:
                          widget.tokenSpan.showsInlinePillSlider
                              ? 2.0
                              : (widget.compact ? 2.0 : 4.5),
                    ),
                    decoration: BoxDecoration(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                      border: Border.all(color: Colors.transparent, width: 0.8),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          Text(
                            _formatValue(_currentValue, unit),
                            maxLines: 1,
                            softWrap: false,
                            style: TextStyle(
                              fontSize: 10.5,
                              height: 1.0,
                              fontFamily: AppConstants.monoFontFamily,
                              fontWeight: FontWeight.w700,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                              color:
                                  isLightMode
                                      ? activeCyan
                                      : (isHighlighted
                                          ? activeCyan
                                          : const Color(0xFF60A5FA)),
                            ),
                          ),
                          if (_formatSuffix(_currentValue, unit).isNotEmpty)
                            Text(
                              _formatSuffix(_currentValue, unit),
                              maxLines: 1,
                              softWrap: false,
                              style: TextStyle(
                                fontSize: 10.0,
                                height: 1.0,
                                fontFamily: AppConstants.monoFontFamily,
                                fontWeight: FontWeight.w500,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color:
                                    studioTheme?.secondaryText ??
                                    (isLightMode
                                        ? const Color(0xFF475569)
                                        : AppConstants.secondaryText),
                              ),
                            ),
                        ],
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildInlinePillSlider({
    required TonaNumberUnit unit,
    required StudioThemeData? studioTheme,
    required bool isLightMode,
    required bool isHighlighted,
    required bool isPeerTouching,
    required Color activeCyan,
    required Color? effectivePeerColor,
  }) {
    final span = (unit.maxValue - unit.minValue).abs();
    final normFill =
        span > 1e-9
            ? ((_currentValue - unit.minValue) / span).clamp(0.0, 1.0)
            : 0.0;
    final fillColor =
        isPeerTouching ? (effectivePeerColor ?? activeCyan) : activeCyan;
    final trackBorderColor =
        studioTheme?.divider ??
        (isLightMode ? const Color(0xFFCBD5E1) : const Color(0xFF263248));
    final trackBgColor =
        isLightMode ? const Color(0xFFE2E8F0) : const Color(0xFF0F172A);
    final keySuffix =
        '${widget.tokenSpan.targetParamName}_${widget.tokenSpan.lineIndex}';

    return Padding(
      padding: const EdgeInsets.only(right: 4.0),
      child: Container(
        key: Key('in_code_scrubber_inline_slider_$keySuffix'),
        width: 44.0,
        height: 8.0,
        decoration: BoxDecoration(
          color: trackBgColor,
          borderRadius: BorderRadius.circular(5.0),
          border: Border.all(color: trackBorderColor, width: 0.8),
        ),
        child: Stack(
          alignment: Alignment.centerLeft,
          children: <Widget>[
            FractionallySizedBox(
              key: Key('in_code_scrubber_inline_slider_fill_$keySuffix'),
              widthFactor: normFill,
              heightFactor: 1.0,
              child: Container(
                decoration: BoxDecoration(
                  color: fillColor.withValues(
                    alpha: isHighlighted ? 0.85 : 0.65,
                  ),
                  borderRadius: BorderRadius.circular(5.0),
                ),
              ),
            ),
            Align(
              alignment: Alignment(normFill * 2.0 - 1.0, 0.0),
              child: Container(
                key: Key('in_code_scrubber_inline_slider_thumb_$keySuffix'),
                width: 6.0,
                height: 6.0,
                decoration: BoxDecoration(
                  color: isLightMode ? Colors.white : fillColor,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(color: fillColor, width: 0.8),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  String _formatSuffix(double val, TonaNumberUnit unit) {
    if (unit == TonaNumberUnit.hz && val >= 1000.0) {
      return 'khz';
    }
    return unit.suffix.isNotEmpty ? unit.suffix : '';
  }

  String _formatValue(double val, TonaNumberUnit unit) {
    if (unit == TonaNumberUnit.hz && val >= 1000.0) {
      return (val / 1000.0).toStringAsFixed(widget.compact ? 1 : 2);
    }
    if (unit == TonaNumberUnit.hz &&
        val >= 10.0 &&
        (val - val.roundToDouble()).abs() < 1e-4) {
      return val.round().toString();
    }
    if (unit == TonaNumberUnit.semitones || unit == TonaNumberUnit.bars) {
      return val.toInt().toString();
    }
    if (unit == TonaNumberUnit.normalized || unit == TonaNumberUnit.db) {
      return val.toStringAsFixed(2);
    }
    return val.toStringAsFixed(1);
  }
}
