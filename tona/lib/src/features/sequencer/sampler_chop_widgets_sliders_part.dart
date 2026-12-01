part of 'sampler_chop_widgets.dart';

/// Compact studio parameter slider used inside [SamplerChopStudioPanel].
class SamplerCompactParameterSlider extends StatefulWidget {
  const SamplerCompactParameterSlider({
    required this.sliderKey,
    required this.label,
    required this.valueLabel,
    required this.value,
    required this.min,
    required this.max,
    required this.accentColor,
    required this.onChanged,
    this.onLiveChanged,
    this.defaultValue,
    this.isLogarithmic = false,
    this.compact = false,
    this.width = 158.0,
    super.key,
  });

  final Key sliderKey;
  final String label;
  final String valueLabel;
  final double value;
  final double min;
  final double max;
  final Color accentColor;
  final ValueChanged<double> onChanged;
  final ValueChanged<double>? onLiveChanged;
  final double? defaultValue;
  final bool isLogarithmic;
  final bool compact;
  final double width;

  @override
  State<SamplerCompactParameterSlider> createState() =>
      _SamplerCompactParameterSliderState();
}

class _SamplerCompactParameterSliderState
    extends State<SamplerCompactParameterSlider> {
  double? _dragDomainValue;
  bool _isDragging = false;

  double _sliderToDomain(double v, bool useLog) {
    if (useLog) {
      final norm = ((v - widget.min) / (widget.max - widget.min)).clamp(
        0.0,
        1.0,
      );
      return (widget.min * math.pow(widget.max / widget.min, norm))
          .toDouble()
          .clamp(widget.min, widget.max);
    }
    return v;
  }

  void _resetToDefault(double defVal) {
    if (mounted) setState(() => _dragDomainValue = null);
    widget.onLiveChanged?.call(defVal);
    widget.onChanged(defVal);
  }

  @override
  Widget build(BuildContext context) {
    final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
    if (scope?.themeManager != null) {
      return ListenableBuilder(
        listenable: scope!.themeManager!,
        builder: (BuildContext ctx, Widget? _) => _buildSliderContent(ctx),
      );
    }
    return _buildSliderContent(context);
  }

  Widget _buildSliderContent(BuildContext context) {
    final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
    final StudioThemeData? scoped = scope?.theme;
    final StudioThemeData? mgrTheme = scope?.themeManager?.theme;
    final StudioThemeData? studioTheme =
        (mgrTheme != null &&
                (mgrTheme.mode == StudioThemeMode.abletonLight ||
                    mgrTheme.background.computeLuminance() > 0.45))
            ? mgrTheme
            : ((scoped != null &&
                    (scoped.mode == StudioThemeMode.abletonLight ||
                        scoped.background.computeLuminance() > 0.45))
                ? scoped
                : (mgrTheme ?? scoped));
    final bool isLightMode =
        studioTheme != null
            ? (studioTheme.mode == StudioThemeMode.abletonLight ||
                studioTheme.background.computeLuminance() > 0.45)
            : (Scaffold.maybeOf(context)?.widget.backgroundColor ??
                        Theme.of(context).scaffoldBackgroundColor)
                    .computeLuminance() >
                0.45;
    final Color effectiveAccent =
        (isLightMode && widget.accentColor.computeLuminance() > 0.25)
            ? (widget.accentColor == AppConstants.accentCyan
                ? const Color(0xFF007799)
                : Color.lerp(
                  widget.accentColor,
                  const Color(0xFF0F172A),
                  0.58,
                )!)
            : widget.accentColor;
    final bool useLog =
        widget.isLogarithmic && widget.min > 0.0 && widget.max > widget.min;
    final double effectiveVal = _dragDomainValue ?? widget.value;
    final double sliderVal =
        useLog
            ? (widget.min +
                    ((math.log(
                                  effectiveVal.clamp(widget.min, widget.max) /
                                      widget.min,
                                ) /
                                math.log(widget.max / widget.min))
                            .clamp(0.0, 1.0)) *
                        (widget.max - widget.min))
                .clamp(widget.min, widget.max)
            : effectiveVal.clamp(widget.min, widget.max);
    final double badgeH = widget.compact ? 14.0 : 16.0;
    final double sliderH = widget.compact ? 14.0 : 18.0;
    final Widget labelBadge = Container(
      key: Key('sampler_param_label_badge_${widget.label}'),
      height: badgeH,
      padding: EdgeInsets.symmetric(horizontal: widget.compact ? 3.0 : 5.0),
      decoration: _samplerTransparentBadgeDecoration(),
      child: Center(
        widthFactor: 1.0,
        child: Text(
          widget.label,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: TextStyle(
            fontSize: 10.0,
            height: 1.0,
            fontWeight: FontWeight.w700,
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            color:
                studioTheme?.secondaryText ??
                (isLightMode
                    ? const Color(0xFF475569)
                    : AppConstants.secondaryText),
          ),
        ),
      ),
    );
    final Widget valueBadge = Container(
      key: Key('sampler_param_badge_${widget.label}'),
      height: badgeH,
      padding: EdgeInsets.symmetric(horizontal: widget.compact ? 3.0 : 5.0),
      decoration: _samplerTransparentBadgeDecoration(),
      child: Center(
        widthFactor: 1.0,
        child: Text(
          widget.valueLabel,
          key: Key('sampler_param_value_badge_${widget.label}'),
          style: TextStyle(
            fontFamily: AppConstants.monoFontFamily,
            fontSize: 10.0,
            height: 1.0,
            fontWeight: FontWeight.w700,
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            color: effectiveAccent,
          ),
        ),
      ),
    );
    return SizedBox(
      width: widget.width,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          Row(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            children: <Widget>[
              Flexible(
                child:
                    widget.defaultValue != null
                        ? GestureDetector(
                          behavior: HitTestBehavior.opaque,
                          onDoubleTap:
                              () => _resetToDefault(widget.defaultValue!),
                          child: labelBadge,
                        )
                        : labelBadge,
              ),
              const SizedBox(width: 4.0),
              if (widget.defaultValue != null)
                GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: () => _resetToDefault(widget.defaultValue!),
                  child: valueBadge,
                )
              else
                valueBadge,
            ],
          ),
          ClipRect(
            child: SizedBox(
              height: sliderH,
              child: SliderTheme(
                data: SliderTheme.of(context).copyWith(
                  trackHeight: 2.5,
                  thumbShape: RoundSliderThumbShape(
                    enabledThumbRadius: widget.compact ? 4.2 : 5.0,
                  ),
                  overlayShape: SliderComponentShape.noOverlay,
                  activeTrackColor: effectiveAccent,
                  inactiveTrackColor:
                      studioTheme?.divider ??
                      (isLightMode
                          ? const Color(0xFFCBD5E1)
                          : AppConstants.interactiveSurface),
                  thumbColor: effectiveAccent,
                ),
                child: Slider(
                  key: widget.sliderKey,
                  value: sliderVal,
                  min: widget.min,
                  max: widget.max,
                  onChangeStart: (double v) {
                    if (mounted) {
                      setState(() {
                        _isDragging = true;
                        _dragDomainValue = _sliderToDomain(v, useLog);
                      });
                    }
                  },
                  onChanged: (double v) {
                    final dom = _sliderToDomain(v, useLog);
                    if (mounted) setState(() => _dragDomainValue = dom);
                    if (_isDragging) {
                      widget.onLiveChanged?.call(dom);
                    } else {
                      widget.onChanged(dom);
                    }
                  },
                  onChangeEnd: (double v) {
                    final wasDrag = _isDragging;
                    final dom = _sliderToDomain(v, useLog);
                    if (mounted) {
                      setState(() {
                        _isDragging = false;
                        _dragDomainValue = null;
                      });
                    }
                    if (wasDrag) {
                      widget.onChanged(dom);
                    }
                  },
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}
